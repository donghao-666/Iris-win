//! System-tray + popup window UI for Iris on Windows.
//!
//! Left-click the tray icon to toggle a borderless topmost popup that holds one
//! card per monitor (color-temp slider + presets + brightness + resolution).
//! Right-click the tray for a system-styled "Quit Iris" menu.

use windows_sys::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{COLOR_3DFACE, CreateFontW};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemServices::{SS_LEFT, SS_RIGHT};
use windows_sys::Win32::UI::Controls::{
    ICC_BAR_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, TBM_SETPOS, TBM_SETRANGE,
    TBS_AUTOTICKS, TBS_HORZ,
};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::gamma_control;
use crate::monitor::display_label;
use crate::{brightness, monitor};
use crate::monitor::Monitor;

const CARD_W: i32 = 230;
const CARD_H: i32 = 150;
const INNER_X: i32 = 15;
const INNER_Y: i32 = 10;
const COLOR_TEMP_MIN: i32 = 2500;
const COLOR_TEMP_MAX: i32 = 6500;
const TRAY_MSG: u32 = WM_APP + 1;
const IDM_QUIT: usize = 1000;
const PRESETS: [(u16, &str); 3] = [(6500, "Sun"), (4500, "Dusk"), (3000, "Moon")];

// windows-sys 0.59 does not expose these two constants.
const TBM_GETPOS: u32 = 0x0400; // WM_USER
const VK_ESCAPE: u16 = 0x1B;

type H = *mut core::ffi::c_void; // HWND / HFONT / HMENU / HICON / ...

struct State {
    hinst: H,
    popup_hwnd: H,
    fonts: Fonts,
    monitors: Vec<Monitor>,
    cards: Vec<CardControls>,
    has_brightness: bool,
}
struct Fonts {
    bold: H,
    normal: H,
    small: H,
}
struct CardControls {
    device: String,
    color_slider: H,
    temp_label: H,
    bright_slider: H, // null if absent
    bright_label: H,
    presets: [H; 3],
}

static mut STATE: *mut State = core::ptr::null_mut();

pub fn run() {
    unsafe {
        init_common_controls();
        let hinst = GetModuleHandleW(core::ptr::null());
        let fonts = create_fonts();
        register_tray_class(hinst);
        register_popup_class(hinst);
        let tray_hwnd = create_tray_window(hinst);
        let popup_hwnd = create_popup_window(hinst);
        add_tray_icon(tray_hwnd);
        let state = Box::new(State {
            hinst,
            popup_hwnd,
            fonts,
            monitors: vec![],
            cards: vec![],
            has_brightness: false,
        });
        STATE = Box::into_raw(state);
        let mut msg: MSG = core::mem::zeroed();
        while GetMessageW(&mut msg, core::ptr::null_mut(), 0, 0) > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn temp_from_value(v: i32) -> u16 {
    ((6500 - (v / 100 * 100)) + 2500) as u16
}
fn value_from_temp(temp: u16) -> i32 {
    9000 - temp as i32
}

unsafe fn init_common_controls() {
    let mut icc: INITCOMMONCONTROLSEX = core::mem::zeroed();
    icc.dwSize = core::mem::size_of::<INITCOMMONCONTROLSEX>() as u32;
    icc.dwICC = ICC_BAR_CLASSES;
    InitCommonControlsEx(&icc);
}

unsafe fn create_fonts() -> Fonts {
    let seg = wstr("Segoe UI");
    let bold = CreateFontW(15, 0, 0, 0, 700, 0, 0, 0, 1, 0, 0, 0, 0, seg.as_ptr());
    let normal = CreateFontW(13, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 0, 0, seg.as_ptr());
    let small = CreateFontW(11, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 0, 0, seg.as_ptr());
    Fonts { bold, normal, small }
}

unsafe fn register_tray_class(hinst: H) {
    let name = wstr("IrisTray");
    let mut wc: WNDCLASSEXW = core::mem::zeroed();
    wc.cbSize = core::mem::size_of::<WNDCLASSEXW>() as u32;
    wc.lpfnWndProc = Some(tray_proc);
    wc.hInstance = hinst;
    wc.lpszClassName = name.as_ptr();
    RegisterClassExW(&wc);
}

unsafe fn register_popup_class(hinst: H) {
    let name = wstr("IrisPopup");
    let mut wc: WNDCLASSEXW = core::mem::zeroed();
    wc.cbSize = core::mem::size_of::<WNDCLASSEXW>() as u32;
    wc.lpfnWndProc = Some(popup_proc);
    wc.hInstance = hinst;
    wc.hCursor = LoadCursorW(core::ptr::null_mut(), IDC_ARROW);
    wc.hbrBackground = ((COLOR_3DFACE + 1) as usize) as *mut core::ffi::c_void;
    wc.lpszClassName = name.as_ptr();
    RegisterClassExW(&wc);
}

unsafe fn create_tray_window(hinst: H) -> H {
    CreateWindowExW(
        0,
        wstr("IrisTray").as_ptr(),
        wstr("Iris").as_ptr(),
        0,
        0,
        0,
        0,
        0,
        core::ptr::null_mut(),
        core::ptr::null_mut(),
        hinst,
        core::ptr::null_mut(),
    )
}

unsafe fn create_popup_window(hinst: H) -> H {
    let ex = (WS_EX_TOPMOST | WS_EX_TOOLWINDOW) as u32;
    CreateWindowExW(
        ex,
        wstr("IrisPopup").as_ptr(),
        core::ptr::null(),
        WS_POPUP as u32,
        0,
        0,
        0,
        0,
        core::ptr::null_mut(),
        core::ptr::null_mut(),
        hinst,
        core::ptr::null_mut(),
    )
}

unsafe fn add_tray_icon(tray_hwnd: H) {
    let mut n: NOTIFYICONDATAW = core::mem::zeroed();
    n.cbSize = core::mem::size_of::<NOTIFYICONDATAW>() as u32;
    n.hWnd = tray_hwnd;
    n.uID = 1;
    n.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    n.uCallbackMessage = TRAY_MSG;
    n.hIcon = LoadIconW(core::ptr::null_mut(), IDI_APPLICATION);
    let tip = wstr("Iris");
    for (i, c) in tip.iter().take(127).enumerate() {
        n.szTip[i] = *c;
    }
    Shell_NotifyIconW(NIM_ADD, &n);
}

unsafe extern "system" fn tray_proc(hwnd: H, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        TRAY_MSG => {
            let mouse = (lparam as u32) & 0xffff;
            match mouse {
                WM_LBUTTONUP => toggle_popup(),
                WM_RBUTTONUP => show_context_menu(hwnd),
                _ => {}
            }
            1
        }
        WM_COMMAND => {
            let id = (wparam & 0xffff) as usize;
            if id == IDM_QUIT {
                PostQuitMessage(0);
            }
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn toggle_popup() {
    let visible = IsWindowVisible((*STATE).popup_hwnd) != 0;
    if visible {
        ShowWindow((*STATE).popup_hwnd, SW_HIDE);
    } else {
        open_popup();
    }
}

unsafe fn open_popup() {
    let s = &mut *STATE;
    EnumChildWindows(s.popup_hwnd, Some(destroy_child_proc), 0);
    s.cards.clear();
    s.monitors = monitor::enumerate();
    s.has_brightness = brightness::supported();
    let count = s.monitors.len();
    if count == 0 {
        return;
    }
    let cols = if count >= 2 { 2 } else { 1 };
    let rows = ((count + cols - 1) / cols) as i32;
    let w = cols as i32 * CARD_W;
    let h = rows * CARD_H;
    let monitors = s.monitors.clone();
    for (i, mon) in monitors.iter().enumerate() {
        let col = (i % cols) as i32;
        let row = (i / cols) as i32;
        create_card_controls(s, i, mon, col * CARD_W, row * CARD_H);
    }
    let mut pt: POINT = core::mem::zeroed();
    GetCursorPos(&mut pt);
    let mut x = pt.x - w;
    let mut y = pt.y - h;
    if x < 0 {
        x = 0;
    }
    if y < 0 {
        y = 0;
    }
    MoveWindow(s.popup_hwnd, x, y, w, h, 1);
    ShowWindow(s.popup_hwnd, SW_SHOWNOACTIVATE);
    SetForegroundWindow(s.popup_hwnd);
}

unsafe extern "system" fn destroy_child_proc(hwnd: H, _lparam: LPARAM) -> i32 {
    DestroyWindow(hwnd);
    1
}

unsafe fn show_context_menu(hwnd: H) {
    let menu = CreateMenu();
    let label = wstr("Quit Iris");
    AppendMenuW(menu, MF_STRING, IDM_QUIT, label.as_ptr());
    let mut pt: POINT = core::mem::zeroed();
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    TrackPopupMenuEx(menu, TPM_RIGHTBUTTON, pt.x, pt.y, hwnd, core::ptr::null());
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);
}

unsafe extern "system" fn popup_proc(hwnd: H, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_HSCROLL => {
            let trackbar = lparam as H;
            if !trackbar.is_null() {
                handle_hscroll(trackbar);
            }
            0
        }
        WM_COMMAND => {
            let child = lparam as H;
            if !child.is_null() {
                handle_button(child);
            }
            0
        }
        WM_ACTIVATE => {
            if (wparam & 0xffff) == 0 {
                ShowWindow(hwnd, SW_HIDE);
            }
            0
        }
        WM_KEYDOWN => {
            if (wparam as u16) == VK_ESCAPE {
                ShowWindow(hwnd, SW_HIDE);
            }
            0
        }
        WM_CLOSE => {
            ShowWindow(hwnd, SW_HIDE);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn handle_hscroll(trackbar: H) {
    let (i, is_bright, pos) = {
        let s = &*STATE;
        let mut found: Option<usize> = None;
        let mut is_bright = false;
        for (i, card) in s.cards.iter().enumerate() {
            if card.color_slider == trackbar {
                found = Some(i);
                is_bright = false;
                break;
            }
            if card.bright_slider == trackbar {
                found = Some(i);
                is_bright = true;
                break;
            }
        }
        let i = match found {
            Some(x) => x,
            None => return,
        };
        let pos = SendMessageW(trackbar, TBM_GETPOS, 0, 0) as i32;
        (i, is_bright, pos)
    };
    let s = &mut *STATE;
    if is_bright {
        let label = s.cards[i].bright_label;
        let f = s.fonts.small;
        set_text(label, &format!("{}%", pos), f);
        brightness::set(pos as u8);
    } else {
        let temp = temp_from_value(pos);
        let label = s.cards[i].temp_label;
        let f = s.fonts.normal;
        let device = s.cards[i].device.clone();
        set_text(label, &format!("{}K", temp), f);
        gamma_control::set_gamma(&device, temp);
    }
}

unsafe fn handle_button(button: H) {
    let target: Option<(usize, u16)> = {
        let s = &*STATE;
        let mut t = None;
        'outer: for (i, card) in s.cards.iter().enumerate() {
            for (j, b) in card.presets.iter().enumerate() {
                if *b == button {
                    t = Some((i, PRESETS[j].0));
                    break 'outer;
                }
            }
        }
        t
    };
    if let Some((i, temp)) = target {
        let s = &mut *STATE;
        let value = value_from_temp(temp);
        let slider = s.cards[i].color_slider;
        let label = s.cards[i].temp_label;
        let f = s.fonts.normal;
        let device = s.cards[i].device.clone();
        SendMessageW(slider, TBM_SETPOS, 1, value as isize);
        set_text(label, &format!("{}K", temp), f);
        gamma_control::set_gamma(&device, temp);
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn create_card_controls(s: &mut State, _idx: usize, mon: &Monitor, cx: i32, cy: i32) {
    let parent = s.popup_hwnd;
    let hinst = s.hinst;
    let fb = s.fonts.bold;
    let fn_ = s.fonts.normal;
    let fs = s.fonts.small;
    let has_bright = s.has_brightness && mon.is_primary;

    let _name = create_static(parent, hinst, cx + INNER_X + 10, cy + INNER_Y + 6, 120, 18, &display_label(mon), fb, false);
    let temp_label = create_static(parent, hinst, cx + INNER_X + 130, cy + INNER_Y + 6, 70, 18, "6500K", fn_, true);
    let res = format!("{} × {}", mon.width, mon.height);
    let _res = create_static(parent, hinst, cx + INNER_X + 10, cy + INNER_Y + 26, 180, 14, &res, fs, false);
    let color_slider = create_trackbar(
        parent, hinst, cx + INNER_X + 10, cy + INNER_Y + 48, 180, 22,
        COLOR_TEMP_MIN, COLOR_TEMP_MAX, COLOR_TEMP_MIN,
    );
    let mut presets: [H; 3] = [core::ptr::null_mut(); 3];
    for (j, (_, title)) in PRESETS.iter().enumerate() {
        let bx = cx + INNER_X + 10 + j as i32 * 62;
        presets[j] = create_button(parent, hinst, bx, cy + INNER_Y + 78, 56, 22, title, fn_);
    }
    let (bright_slider, bright_label) = if has_bright {
        let _lux = create_static(parent, hinst, cx + INNER_X + 10, cy + INNER_Y + 108, 24, 16, "Lux", fn_, false);
        let bright_label = create_static(parent, hinst, cx + INNER_X + 162, cy + INNER_Y + 108, 28, 16, "80%", fs, true);
        let bright_slider = create_trackbar(parent, hinst, cx + INNER_X + 38, cy + INNER_Y + 108, 122, 16, 0, 100, 80);
        if let Some(b) = brightness::get() {
            SendMessageW(bright_slider, TBM_SETPOS, 1, b as isize);
            set_text(bright_label, &format!("{}%", b), fs);
        }
        (bright_slider, bright_label)
    } else {
        (core::ptr::null_mut(), core::ptr::null_mut())
    };
    s.cards.push(CardControls {
        device: mon.device.clone(),
        color_slider,
        temp_label,
        bright_slider,
        bright_label,
        presets,
    });
}

#[allow(clippy::too_many_arguments)]
unsafe fn create_static(parent: H, hinst: H, x: i32, y: i32, w: i32, h: i32, text: &str, font: H, right: bool) -> H {
    let style = (WS_CHILD | WS_VISIBLE) as u32 | if right { SS_RIGHT } else { SS_LEFT };
    let t = wstr(text);
    let hwnd = CreateWindowExW(
        0, wstr("STATIC").as_ptr(), t.as_ptr(), style, x, y, w, h, parent, core::ptr::null_mut(), hinst, core::ptr::null_mut(),
    );
    SendMessageW(hwnd, WM_SETFONT, font as usize, 1);
    hwnd
}

#[allow(clippy::too_many_arguments)]
unsafe fn create_button(parent: H, hinst: H, x: i32, y: i32, w: i32, h: i32, text: &str, font: H) -> H {
    let style = (WS_CHILD | WS_VISIBLE) as u32;
    let t = wstr(text);
    let hwnd = CreateWindowExW(
        0, wstr("BUTTON").as_ptr(), t.as_ptr(), style, x, y, w, h, parent, core::ptr::null_mut(), hinst, core::ptr::null_mut(),
    );
    SendMessageW(hwnd, WM_SETFONT, font as usize, 1);
    hwnd
}

#[allow(clippy::too_many_arguments)]
unsafe fn create_trackbar(parent: H, hinst: H, x: i32, y: i32, w: i32, h: i32, min: i32, max: i32, init: i32) -> H {
    let style = (WS_CHILD | WS_VISIBLE) as u32 | TBS_HORZ | TBS_AUTOTICKS;
    let hwnd = CreateWindowExW(
        0, wstr("msctls_trackbar32").as_ptr(), core::ptr::null(), style, x, y, w, h, parent, core::ptr::null_mut(), hinst, core::ptr::null_mut(),
    );
    let lparam = ((min as u32) & 0xffff) | (((max as u32) & 0xffff) << 16);
    SendMessageW(hwnd, TBM_SETRANGE, 1, lparam as isize);
    SendMessageW(hwnd, TBM_SETPOS, 1, init as isize);
    hwnd
}

unsafe fn set_text(hwnd: H, text: &str, _font: H) {
    let t = wstr(text);
    SendMessageW(hwnd, WM_SETTEXT, 0, t.as_ptr() as isize);
}

fn wstr(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(core::iter::once(0)).collect()
}
