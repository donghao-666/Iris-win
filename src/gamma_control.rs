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

/// Apply `temp` (Kelvin) to the display identified by `device` (e.g. `\\.\DISPLAY1`).
pub fn set_gamma(device: &str, temp: u16) {
    let dev: Vec<u16> = device.encode_utf16().chain(core::iter::once(0)).collect();
    unsafe {
        // CreateDC(NULL, szDevice, NULL, NULL) -> a DC for that specific monitor.
        let hdc = CreateDCW(core::ptr::null(), dev.as_ptr(), core::ptr::null(), core::ptr::null());
        if hdc.is_null() {
            return;
        }
        let mut ramp: GammaRamp = core::mem::zeroed();
        fill_ramp(&mut ramp.red, &mut ramp.green, &mut ramp.blue, temp);
        SetDeviceGammaRamp(hdc, &mut ramp);
        DeleteDC(hdc);
    }
}
