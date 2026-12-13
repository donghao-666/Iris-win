//! Per-display color temperature via the Win32 gamma ramp.

use windows_sys::Win32::Graphics::Gdi::{CreateDCW, DeleteDC};

use crate::gamma_color::fill_ramp;

#[repr(C)]
struct GammaRamp {
    red: [u16; 256],
    green: [u16; 256],
    blue: [u16; 256],
}

// SetDeviceGammaRamp lives in gdi32. Declared locally to avoid the windows-sys
// GAMMA_RAMP feature split; the layout matches `GAMMA_RAMP` exactly.
#[link(name = "gdi32")]
extern "system" {
    fn SetDeviceGammaRamp(hdc: *mut core::ffi::c_void, lpramp: *mut GammaRamp) -> i32;
}

/// Run `f` with a DC for the monitor identified by `device` (e.g. `\\.\DISPLAY1`).
unsafe fn with_monitor_dc(device: &str, f: impl FnOnce(*mut core::ffi::c_void)) {
    let dev: Vec<u16> = device.encode_utf16().chain(core::iter::once(0)).collect();
    // CreateDC(NULL, szDevice, NULL, NULL) -> a DC for that specific monitor.
    let hdc = CreateDCW(core::ptr::null(), dev.as_ptr(), core::ptr::null(), core::ptr::null());
    if hdc.is_null() {
        return;
    }
    f(hdc);
    DeleteDC(hdc);
}

/// Apply `temp` (Kelvin) to the display identified by `device` (e.g. `\\.\DISPLAY1`).
pub fn set_gamma(device: &str, temp: u16) {
    unsafe {
        let mut ramp: GammaRamp = core::mem::zeroed();
        fill_ramp(&mut ramp.red, &mut ramp.green, &mut ramp.blue, temp);
        with_monitor_dc(device, |hdc| {
            SetDeviceGammaRamp(hdc, &mut ramp);
        });
    }
}

/// Restore the display's gamma ramp to the linear (identity) default,
/// undoing any color-temperature adjustment. Called on quit.
pub fn reset_gamma(device: &str) {
    unsafe {
        let mut ramp: GammaRamp = core::mem::zeroed();
        for i in 0..256u16 {
            let v = (i as u32 * 65535 / 255) as u16;
            ramp.red[i as usize] = v;
            ramp.green[i as usize] = v;
            ramp.blue[i as usize] = v;
        }
        with_monitor_dc(device, |hdc| {
            SetDeviceGammaRamp(hdc, &mut ramp);
        });
    }
}
