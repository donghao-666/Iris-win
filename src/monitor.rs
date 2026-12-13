//! Monitor enumeration via `EnumDisplayMonitors` + `GetMonitorInfoW`.

use windows_sys::Win32::Foundation::{BOOL, LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW};
use windows_sys::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;

#[derive(Clone)]
pub struct Monitor {
    pub index: usize,
    /// Win32 device name, e.g. `\\.\DISPLAY1` (used to obtain a per-monitor DC for gamma).
    pub device: String,
    /// Kept for display identification; not currently read by the UI.
    #[allow(dead_code)]
    pub is_primary: bool,
    pub width: i32,
    pub height: i32,
}

pub fn enumerate() -> Vec<Monitor> {
    let mut list: Vec<Monitor> = Vec::new();
    let ptr = &mut list as *mut Vec<Monitor> as LPARAM;
    unsafe {
        EnumDisplayMonitors(core::ptr::null_mut(), core::ptr::null(), Some(enum_proc), ptr);
    }
    for (i, m) in list.iter_mut().enumerate() {
        m.index = i;
    }
    list
}

unsafe extern "system" fn enum_proc(
    hmon: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let list = &mut *(lparam as *mut Vec<Monitor>);
    let mut info: MONITORINFOEXW = core::mem::zeroed();
    info.monitorInfo.cbSize = core::mem::size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmon, &mut info as *mut _ as *mut _) != 0 {
        let device = wide_to_string(&info.szDevice);
        let is_primary = (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0;
        let r = &info.monitorInfo.rcMonitor;
        list.push(Monitor {
            index: 0,
            device,
            is_primary,
            width: r.right - r.left,
            height: r.bottom - r.top,
        });
    }
    1
}

fn wide_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// Display label shown in the UI ("Display N").
pub fn display_label(m: &Monitor) -> String {
    format!("Display {}", m.index + 1)
}
