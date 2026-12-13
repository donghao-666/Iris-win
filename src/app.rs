//! System-tray + popup window UI for Iris on Windows.
//!
//! Left-click the tray icon to toggle a borderless topmost popup that holds one
//! card per monitor (color-temp slider + presets) plus a brightness strip for
//! the internal panel. The popup is fully owner-drawn (dark theme); right-click
//! the tray for a system-styled "Quit Iris" menu.

use windows_sys::Win32::Foundation::{LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::gamma_control;
use crate::monitor::display_label;
use crate::monitor::Monitor;
use crate::{brightness, monitor};

// ---- Layout -------------------------------------------------------------

const CARD_W: i32 = 240;
const CARD_H: i32 = 128;
const BRIGHT_H: i32 = 56;
const OUTER: i32 = 12; // margin around the card grid
const GAP: i32 = 10; // gap between cards
const PAD: i32 = 16; // inner padding of a card
const BTN_GAP: i32 = 8; // gap between preset buttons

const COLOR_TEMP_MIN: i32 = 2500;
const COLOR_TEMP_MAX: i32 = 6500;
const TRAY_MSG: u32 = WM_APP + 1;
const IDM_CLOSE: usize = 999;
const IDM_QUIT: usize = 1000;
const PRESETS: [(u16, &str); 3] = [(6500, "Sun"), (4500, "Dusk"), (3000, "Moon")];

const VK_ESCAPE: u16 = 0x1B;

// ---- Palette (COLORREF = 0x00BBGGRR) ------------------------------------

const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}
const BG: u32 = rgb(30, 30, 34); // window background
const CARD_BG: u32 = rgb(43, 43, 49); // card / strip background
const TRACK_BG: u32 = rgb(58, 58, 68); // brightness track background
const BTN_BG: u32 = rgb(49, 49, 57); // preset button
const BTN_HOVER: u32 = rgb(70, 70, 80); // preset button hover
const TEXT: u32 = rgb(242, 242, 245);
const TEXT_DIM: u32 = rgb(150, 150, 162);
const ACCENT: u32 = rgb(245, 166, 35); // amber
const ACCENT_TEXT: u32 = rgb(26, 26, 30);
const THUMB: u32 = rgb(248, 248, 250);
const THUMB_RING: u32 = rgb(16, 16, 20);

type H = *mut core::ffi::c_void; // HWND / HFONT / HMENU / HICON / ...

#[derive(Clone, Copy)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}
impl Rect {
    fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
    /// Hit area taller than the visual track, for easy grabbing.
    fn hit_area(&self) -> Rect {
        Rect {
            x: self.x,
            y: self.y - 10,
            w: self.w,
            h: self.h + 20,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Track {
    Temp(usize),
    Bright,
}
#[derive(Clone, Copy, PartialEq)]
enum Hover {
    Button(usize, usize), // (card index, preset index)
    Track(Track),
}

struct Fonts {
    bold: H,
    normal: H,
    small: H,
}
struct CardUi {
    device: String,
    temp: u16,
    bounds: Rect,
    track: Rect,
    buttons: [Rect; 3],
}
struct State {
    tray_hwnd: H,
    popup_hwnd: H,
    icon: H,
    fonts: Fonts,
    monitors: Vec<Monitor>,
    cards: Vec<CardUi>,
    has_brightness: bool,
    /// Panel brightness captured at startup, restored on quit.
    initial_brightness: Option<u8>,
    bright: Option<u8>,
    bright_bounds: Option<Rect>,
    bright_track: Option<Rect>,
    /// Color temperatures last set per display device, remembered across popup opens.
    saved_temps: Vec<(String, u16)>,
    drag: Option<Track>,
    hover: Option<Hover>,
    tracking: bool,
}

static mut STATE: *mut State = core::ptr::null_mut();

// windows-sys places WM_MOUSELEAVE in the Controls module, which isn't imported here.
const WM_MOUSELEAVE: u32 = 0x02A3;

const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 38;
const DWMWCP_ROUND: i32 = 2;

pub fn run() {
    unsafe {
        let hinst = GetModuleHandleW(core::ptr::null());
        let fonts = create_fonts();
        register_tray_class(hinst);
        register_popup_class(hinst);
        let tray_hwnd = create_tray_window(hinst);
        let popup_hwnd = create_popup_window(hinst);
        enable_rounded_corners(popup_hwnd);
        let icon = create_tray_icon();
        add_tray_icon(tray_hwnd, icon);
        let state = Box::new(State {
            tray_hwnd,
            popup_hwnd,
            icon,
            fonts,
            monitors: vec![],
            cards: vec![],
            has_brightness: false,
            initial_brightness: brightness::get(),
            bright: None,
            bright_bounds: None,
            bright_track: None,
            saved_temps: vec![],
            drag: None,
            hover: None,
            tracking: false,
        });
        STATE = Box::into_raw(state);
        let mut msg: MSG = core::mem::zeroed();
        while GetMessageW(&mut msg, core::ptr::null_mut(), 0, 0) > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

// Slider position math (matches the original trackbar mapping:
// left = 6500K daylight, right = 2500K warm, quantized to 100K).
fn temp_from_fraction(f: f32) -> u16 {
    let v = COLOR_TEMP_MIN + (f.clamp(0.0, 1.0) * (COLOR_TEMP_MAX - COLOR_TEMP_MIN) as f32) as i32;
    ((COLOR_TEMP_MAX - (v / 100 * 100)) + COLOR_TEMP_MIN).clamp(COLOR_TEMP_MIN, COLOR_TEMP_MAX) as u16
}
fn fraction_from_temp(temp: u16) -> f32 {
    (COLOR_TEMP_MAX - temp as i32) as f32 / (COLOR_TEMP_MAX - COLOR_TEMP_MIN) as f32
}

unsafe fn create_fonts() -> Fonts {
    let seg = wstr("Segoe UI");
    let bold = CreateFontW(16, 0, 0, 0, 700, 0, 0, 0, 1, 0, 0, 0, 0, seg.as_ptr());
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
    wc.style = CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW;
    wc.lpfnWndProc = Some(popup_proc);
    wc.hInstance = hinst;
    wc.hCursor = LoadCursorW(core::ptr::null_mut(), IDC_ARROW);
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

unsafe fn enable_rounded_corners(hwnd: H) {
    // dwmapi is loaded at runtime: the rounded-corner preference only exists
    // on Windows 11, and this avoids an extra link-time dependency.
    let lib = LoadLibraryW(wstr("dwmapi.dll").as_ptr());
    if lib.is_null() {
        return;
    }
    let proc = GetProcAddress(lib, b"DwmSetWindowAttribute\0".as_ptr());
    if let Some(p) = proc {
        let f: unsafe extern "system" fn(H, u32, *const core::ffi::c_void, u32) -> i32 =
            core::mem::transmute(p);
        let pref = DWMWCP_ROUND;
        let _ = f(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &pref as *const i32 as *const core::ffi::c_void,
            core::mem::size_of::<i32>() as u32,
        );
    }
}

unsafe fn add_tray_icon(tray_hwnd: H, icon: H) {
    let mut n: NOTIFYICONDATAW = core::mem::zeroed();
    n.cbSize = core::mem::size_of::<NOTIFYICONDATAW>() as u32;
    n.hWnd = tray_hwnd;
    n.uID = 1;
    n.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    n.uCallbackMessage = TRAY_MSG;
    n.hIcon = icon;
    let tip = wstr("Iris");
    for (i, c) in tip.iter().take(127).enumerate() {
        n.szTip[i] = *c;
    }
    Shell_NotifyIconW(NIM_ADD, &n);
}

/// Draw the tray icon at runtime: a warm-amber eye ("iris") on a transparent
/// background, rendered at the system small-icon size so it stays crisp at
/// any DPI (no embedded .ico resource needed).
unsafe fn create_tray_icon() -> H {
    let screen = GetDC(core::ptr::null_mut());
    let size = GetSystemMetrics(SM_CXSMICON);
    let size = if size > 0 { size } else { 16 };

    let cdc = CreateCompatibleDC(screen);
    let mdc = CreateCompatibleDC(screen);
    let cbmp = CreateCompatibleBitmap(screen, size, size);
    let mbmp = CreateBitmap(size, size, 1, 1, core::ptr::null());
    let old_c = SelectObject(cdc, cbmp);
    let old_m = SelectObject(mdc, mbmp);

    let full = RECT {
        left: 0,
        top: 0,
        right: size,
        bottom: size,
    };
    // AND mask: white = transparent; the eye silhouette is painted black.
    let br = CreateSolidBrush(rgb(255, 255, 255));
    FillRect(mdc, &full, br);
    DeleteObject(br as H);
    let br = CreateSolidBrush(rgb(0, 0, 0));
    FillRect(cdc, &full, br);
    DeleteObject(br as H);

    // Design space is 32x32, scaled to the actual icon size.
    let k = size as f32 / 32.0;
    let sc = |v: i32| (v as f32 * k).round() as i32;

    // Mask silhouette: the dark eye outline.
    fill_ellipse(mdc, sc(1), sc(7), sc(31), sc(25), rgb(0, 0, 0));
    // Color: outline -> sclera -> amber iris -> dark pupil -> highlight glint.
    fill_ellipse(cdc, sc(1), sc(7), sc(31), sc(25), rgb(26, 26, 30));
    fill_ellipse(cdc, sc(3), sc(9), sc(29), sc(23), rgb(244, 244, 247));
    fill_ellipse(cdc, sc(9), sc(9), sc(23), sc(23), ACCENT);
    fill_ellipse(cdc, sc(13), sc(13), sc(19), sc(19), rgb(26, 26, 30));
    fill_ellipse(cdc, sc(14), sc(11), sc(17), sc(14), rgb(255, 255, 255));

    SelectObject(cdc, old_c);
    SelectObject(mdc, old_m);
    let mut info: ICONINFO = core::mem::zeroed();
    info.fIcon = 1;
    info.hbmMask = mbmp;
    info.hbmColor = cbmp;
    let icon = CreateIconIndirect(&mut info);

    DeleteObject(cbmp as H);
    DeleteObject(mbmp as H);
    DeleteDC(cdc);
    DeleteDC(mdc);
    ReleaseDC(core::ptr::null_mut(), screen);
    icon
}

unsafe fn fill_ellipse(hdc: H, x0: i32, y0: i32, x1: i32, y1: i32, color: u32) {
    let br = CreateSolidBrush(color);
    let old_br = SelectObject(hdc, br);
    let old_pen = SelectObject(hdc, GetStockObject(NULL_PEN));
    Ellipse(hdc, x0, y0, x1, y1);
    SelectObject(hdc, old_pen);
    SelectObject(hdc, old_br);
    DeleteObject(br as H);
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
            match id {
                IDM_CLOSE => {
                    ShowWindow((*STATE).popup_hwnd, SW_HIDE);
                }
                IDM_QUIT => {
                    shutdown();
                    PostQuitMessage(0);
                }
                _ => {}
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

/// Restore every display's gamma ramp to its linear default and the panel
/// brightness to its startup value before exiting, so adjustments don't
/// linger after the process is gone.
unsafe fn shutdown() {
    let s = &*STATE;
    for m in monitor::enumerate() {
        gamma_control::reset_gamma(&m.device);
    }
    if let Some(b) = s.initial_brightness {
        brightness::set(b);
    }
    let mut n: NOTIFYICONDATAW = core::mem::zeroed();
    n.cbSize = core::mem::size_of::<NOTIFYICONDATAW>() as u32;
    n.hWnd = s.tray_hwnd;
    n.uID = 1;
    Shell_NotifyIconW(NIM_DELETE, &n);
    DestroyIcon(s.icon);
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
    s.monitors = monitor::enumerate();
    s.has_brightness = brightness::supported();
    s.bright = brightness::get();
    s.cards.clear();
    s.drag = None;
    s.hover = None;
    s.tracking = false;
    let count = s.monitors.len();
    if count == 0 {
        return;
    }
    let cols = if count >= 2 { 2 } else { 1 };
    let rows = (count + cols - 1) / cols;
    let win_w = 2 * OUTER + cols as i32 * CARD_W + (cols as i32 - 1) * GAP;
    let grid_h = rows as i32 * CARD_H + (rows as i32 - 1) * GAP;
    let win_h = 2 * OUTER + grid_h + if s.has_brightness { GAP + BRIGHT_H } else { 0 };

    for (i, mon) in s.monitors.iter().enumerate() {
        let col = (i % cols) as i32;
        let row = (i / cols) as i32;
        let ox = OUTER + col * (CARD_W + GAP);
        let oy = OUTER + row * (CARD_H + GAP);
        let temp = s
            .saved_temps
            .iter()
            .find(|(d, _)| d == &mon.device)
            .map(|(_, t)| *t)
            .unwrap_or(COLOR_TEMP_MAX as u16);
        let track = Rect {
            x: ox + PAD,
            y: oy + 62,
            w: CARD_W - 2 * PAD,
            h: 6,
        };
        let bw = (CARD_W - 2 * PAD - 2 * BTN_GAP) / 3;
        let buttons = [0, 1, 2].map(|j| Rect {
            x: ox + PAD + j * (bw + BTN_GAP),
            y: oy + 88,
            w: bw,
            h: 26,
        });
        s.cards.push(CardUi {
            device: mon.device.clone(),
            temp,
            bounds: Rect {
                x: ox,
                y: oy,
                w: CARD_W,
                h: CARD_H,
            },
            track,
            buttons,
        });
    }

    if s.has_brightness {
        let sy = OUTER + grid_h + GAP;
        let sw = win_w - 2 * OUTER;
        s.bright_bounds = Some(Rect {
            x: OUTER,
            y: sy,
            w: sw,
            h: BRIGHT_H,
        });
        s.bright_track = Some(Rect {
            x: OUTER + PAD + 96,
            y: sy + BRIGHT_H / 2 - 3,
            w: sw - PAD - 96 - 64,
            h: 6,
        });
    } else {
        s.bright_bounds = None;
        s.bright_track = None;
    }

    let mut pt: POINT = core::mem::zeroed();
    GetCursorPos(&mut pt);
    let mut x = pt.x - win_w;
    let mut y = pt.y - win_h;
    if x < 0 {
        x = 0;
    }
    if y < 0 {
        y = 0;
    }
    MoveWindow(s.popup_hwnd, x, y, win_w, win_h, 1);
    ShowWindow(s.popup_hwnd, SW_SHOWNOACTIVATE);
    SetForegroundWindow(s.popup_hwnd);
    InvalidateRect(s.popup_hwnd, core::ptr::null(), 0);
}

unsafe fn show_context_menu(hwnd: H) {
    let menu = CreatePopupMenu();
    AppendMenuW(menu, MF_STRING, IDM_CLOSE, wstr("Close").as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, core::ptr::null());
    AppendMenuW(menu, MF_STRING, IDM_QUIT, wstr("Quit Iris").as_ptr());
    let mut pt: POINT = core::mem::zeroed();
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    TrackPopupMenuEx(menu, TPM_RIGHTBUTTON, pt.x, pt.y, hwnd, core::ptr::null());
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);
}

unsafe extern "system" fn popup_proc(hwnd: H, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint(hwnd);
            0
        }
        WM_ERASEBKGND => 1, // painted in WM_PAINT via double buffer
        WM_LBUTTONDOWN => {
            on_lbutton_down(hwnd, lparam);
            0
        }
        WM_MOUSEMOVE => {
            on_mouse_move(hwnd, lparam);
            0
        }
        WM_LBUTTONUP => {
            let s = &mut *STATE;
            if s.drag.take().is_some() {
                ReleaseCapture();
            }
            0
        }
        WM_MOUSELEAVE => {
            let s = &mut *STATE;
            s.hover = None;
            s.tracking = false;
            InvalidateRect(hwnd, core::ptr::null(), 0);
            0
        }
        WM_SETCURSOR => {
            if (lparam as u32 & 0xffff) == HTCLIENT as u32 {
                let s = &*STATE;
                if matches!(s.hover, Some(Hover::Button(..))) {
                    SetCursor(LoadCursorW(core::ptr::null_mut(), IDC_HAND));
                    return 0;
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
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

fn mouse_xy(lparam: LPARAM) -> (i32, i32) {
    let x = (lparam & 0xffff) as i16 as i32;
    let y = ((lparam >> 16) & 0xffff) as i16 as i32;
    (x, y)
}

fn hit_test(s: &State, x: i32, y: i32) -> Option<Hover> {
    for (i, c) in s.cards.iter().enumerate() {
        for (j, b) in c.buttons.iter().enumerate() {
            if b.contains(x, y) {
                return Some(Hover::Button(i, j));
            }
        }
        if c.track.hit_area().contains(x, y) {
            return Some(Hover::Track(Track::Temp(i)));
        }
    }
    if let Some(t) = s.bright_track {
        if t.hit_area().contains(x, y) {
            return Some(Hover::Track(Track::Bright));
        }
    }
    None
}

fn save_temp(s: &mut State, device: &str, temp: u16) {
    if let Some(e) = s.saved_temps.iter_mut().find(|(d, _)| d == device) {
        e.1 = temp;
    } else {
        s.saved_temps.push((device.to_string(), temp));
    }
}

unsafe fn on_lbutton_down(hwnd: H, lparam: LPARAM) {
    let (x, y) = mouse_xy(lparam);
    let hit = {
        let s = &*STATE;
        hit_test(s, x, y)
    };
    match hit {
        Some(Hover::Button(i, j)) => {
            let temp = PRESETS[j].0;
            let dev = {
                let s = &mut *STATE;
                let c = &mut s.cards[i];
                c.temp = temp;
                c.device.clone()
            };
            let s = &mut *STATE;
            save_temp(s, &dev, temp);
            gamma_control::set_gamma(&dev, temp);
        }
        Some(Hover::Track(t)) => {
            SetCapture(hwnd);
            let s = &mut *STATE;
            s.drag = Some(t);
            apply_drag(s, t, x);
        }
        None => {}
    }
    InvalidateRect(hwnd, core::ptr::null(), 0);
}

unsafe fn on_mouse_move(hwnd: H, lparam: LPARAM) {
    let (x, y) = mouse_xy(lparam);
    let s = &mut *STATE;
    if let Some(t) = s.drag {
        apply_drag(s, t, x);
        InvalidateRect(hwnd, core::ptr::null(), 0);
        return;
    }
    let h = hit_test(s, x, y);
    if h != s.hover {
        s.hover = h;
        InvalidateRect(hwnd, core::ptr::null(), 0);
    }
    if !s.tracking {
        let mut tme: TRACKMOUSEEVENT = core::mem::zeroed();
        tme.cbSize = core::mem::size_of::<TRACKMOUSEEVENT>() as u32;
        tme.dwFlags = TME_LEAVE;
        tme.hwndTrack = hwnd;
        TrackMouseEvent(&mut tme);
        s.tracking = true;
    }
}

unsafe fn apply_drag(s: &mut State, track: Track, x: i32) {
    match track {
        Track::Temp(i) => {
            let (temp, dev) = {
                let c = &mut s.cards[i];
                let f = (x - c.track.x) as f32 / c.track.w as f32;
                let temp = temp_from_fraction(f);
                c.temp = temp;
                (temp, c.device.clone())
            };
            save_temp(s, &dev, temp);
            gamma_control::set_gamma(&dev, temp);
        }
        Track::Bright => {
            if let Some(t) = s.bright_track {
                let f = ((x - t.x) as f32 / t.w as f32).clamp(0.0, 1.0);
                let b = (f * 100.0).round() as i32;
                let b = b.clamp(0, 100) as u8;
                s.bright = Some(b);
                brightness::set(b);
            }
        }
    }
}

// ---- Painting -----------------------------------------------------------

unsafe fn paint(hwnd: H) {
    let s = &*STATE;
    let mut ps: PAINTSTRUCT = core::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc: RECT = core::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let (w, h) = (rc.right, rc.bottom);

    // Double buffer: draw everything into a memory DC, then blit once.
    let mem = CreateCompatibleDC(hdc);
    let bmp = CreateCompatibleBitmap(hdc, w, h);
    let old = SelectObject(mem, bmp);
    fill_rect(mem, 0, 0, w, h, BG);

    for (i, c) in s.cards.iter().enumerate() {
        paint_card(mem, s, i, c);
    }
    if s.has_brightness {
        if let (Some(b), Some(t)) = (s.bright_bounds, s.bright_track) {
            paint_brightness(mem, s, b, t);
        }
    }

    BitBlt(hdc, 0, 0, w, h, mem, 0, 0, SRCCOPY);
    SelectObject(mem, old);
    DeleteObject(bmp as H);
    DeleteDC(mem);
    EndPaint(hwnd, &ps);
}

unsafe fn paint_card(hdc: H, s: &State, i: usize, c: &CardUi) {
    let m = &s.monitors[i];
    let b = c.bounds;
    round_fill(hdc, b.x, b.y, b.w, b.h, 10, CARD_BG);

    // Title + live Kelvin readout.
    draw_text(
        hdc,
        b.x + PAD,
        b.y + 8,
        b.w - 2 * PAD - 80,
        20,
        &display_label(m),
        s.fonts.bold,
        TEXT,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
    );
    draw_text(
        hdc,
        b.x + b.w - PAD - 80,
        b.y + 8,
        80,
        20,
        &format!("{}K", c.temp),
        s.fonts.bold,
        ACCENT,
        DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
    );
    // Resolution.
    draw_text(
        hdc,
        b.x + PAD,
        b.y + 32,
        b.w - 2 * PAD,
        16,
        &format!("{} × {}", m.width, m.height),
        s.fonts.small,
        TEXT_DIM,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
    );

    // Color-temperature track: cool-blue -> warm-amber gradient.
    draw_gradient_track(hdc, c.track);
    let f = fraction_from_temp(c.temp);
    draw_thumb(hdc, c.track.x + (f * c.track.w as f32) as i32, c.track.y + c.track.h / 2);

    // Preset buttons.
    for (j, br) in c.buttons.iter().enumerate() {
        let active = c.temp == PRESETS[j].0;
        let hovered = matches!(s.hover, Some(Hover::Button(hi, hj)) if hi == i && hj == j);
        let bg = if active {
            ACCENT
        } else if hovered {
            BTN_HOVER
        } else {
            BTN_BG
        };
        let fg = if active { ACCENT_TEXT } else { TEXT };
        round_fill(hdc, br.x, br.y, br.w, br.h, 6, bg);
        draw_text(
            hdc,
            br.x,
            br.y,
            br.w,
            br.h,
            PRESETS[j].1,
            s.fonts.normal,
            fg,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
    }
}

unsafe fn paint_brightness(hdc: H, s: &State, b: Rect, t: Rect) {
    let value = s.bright.unwrap_or(80);
    round_fill(hdc, b.x, b.y, b.w, b.h, 10, CARD_BG);
    draw_text(
        hdc,
        b.x + PAD,
        b.y,
        90,
        b.h,
        "Brightness",
        s.fonts.normal,
        TEXT,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
    );
    draw_text(
        hdc,
        b.x + b.w - PAD - 56,
        b.y,
        56,
        b.h,
        &format!("{}%", value),
        s.fonts.small,
        TEXT_DIM,
        DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
    );
    // Track + amber fill + thumb.
    round_fill(hdc, t.x, t.y, t.w, t.h, 3, TRACK_BG);
    let fw = (value as f32 / 100.0 * t.w as f32) as i32;
    if fw > 0 {
        round_fill(hdc, t.x, t.y, fw.max(t.h), t.h, 3, ACCENT);
    }
    draw_thumb(hdc, t.x + fw, t.y + t.h / 2);
}

/// Blue (cool, 6500K) -> neutral -> amber (warm, 2500K), drawn per-pixel column
/// and clipped to a rounded pill.
unsafe fn draw_gradient_track(hdc: H, t: Rect) {
    let rgn = CreateRoundRectRgn(t.x, t.y, t.x + t.w, t.y + t.h, t.h * 2, t.h * 2);
    SelectClipRgn(hdc, rgn);
    for px in 0..t.w {
        let f = px as f32 / (t.w - 1).max(1) as f32;
        fill_rect(hdc, t.x + px, t.y, 1, t.h, gradient_color(f));
    }
    SelectClipRgn(hdc, core::ptr::null_mut());
    DeleteObject(rgn as H);
}

fn gradient_color(f: f32) -> u32 {
    let cool = (110u8, 170u8, 255u8);
    let mid = (228u8, 228u8, 235u8);
    let warm = (255u8, 176u8, 84u8);
    let (a, b, t) = if f < 0.5 {
        (cool, mid, f * 2.0)
    } else {
        (mid, warm, (f - 0.5) * 2.0)
    };
    let lerp = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    rgb(lerp(a.0, b.0), lerp(a.1, b.1), lerp(a.2, b.2))
}

unsafe fn draw_thumb(hdc: H, cx: i32, cy: i32) {
    circle(hdc, cx, cy, 9, THUMB_RING);
    circle(hdc, cx, cy, 7, THUMB);
}

// ---- GDI helpers --------------------------------------------------------

unsafe fn fill_rect(hdc: H, x: i32, y: i32, w: i32, h: i32, color: u32) {
    let br = CreateSolidBrush(color);
    let rc = RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    FillRect(hdc, &rc, br);
    DeleteObject(br as H);
}

unsafe fn round_fill(hdc: H, x: i32, y: i32, w: i32, h: i32, r: i32, color: u32) {
    let rgn = CreateRoundRectRgn(x, y, x + w, y + h, r * 2, r * 2);
    let br = CreateSolidBrush(color);
    FillRgn(hdc, rgn, br);
    DeleteObject(br as H);
    DeleteObject(rgn as H);
}

unsafe fn circle(hdc: H, cx: i32, cy: i32, r: i32, color: u32) {
    let rgn = CreateEllipticRgn(cx - r, cy - r, cx + r + 1, cy + r + 1);
    let br = CreateSolidBrush(color);
    FillRgn(hdc, rgn, br);
    DeleteObject(br as H);
    DeleteObject(rgn as H);
}

unsafe fn draw_text(hdc: H, x: i32, y: i32, w: i32, h: i32, text: &str, font: H, color: u32, format: u32) {
    let t = wstr(text);
    SelectObject(hdc, font);
    SetTextColor(hdc, color);
    SetBkMode(hdc, TRANSPARENT as i32);
    let mut rc = RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    DrawTextW(hdc, t.as_ptr(), t.len() as i32 - 1, &mut rc, format);
}

fn wstr(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(core::iter::once(0)).collect()
}
