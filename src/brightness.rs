//! Internal-panel brightness via the `\\.\LCD` device IOCTLs (external monitors
//! generally do not expose brightness this way and are hidden in the UI).

use std::ffi::c_void;

use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};

// CreateFileW / DeviceIoControl live in kernel32 (linked by default on Windows targets).
extern "system" {
    fn CreateFileW(
        lpfilename: *const u16,
        dwdesiredaccess: u32,
        dwsharemode: u32,
        lpsecurityattributes: *const c_void,
        dwcreationdisposition: u32,
        dwflagsandattributes: u32,
        htemplatefile: *mut c_void,
    ) -> *mut c_void;
    fn DeviceIoControl(
        hdevice: *mut c_void,
        dwiocontrolcode: u32,
        lpinbuffer: *const c_void,
        ninbuffersize: u32,
        lpoutbuffer: *mut c_void,
        noutbuffersize: u32,
        lpbytesreturned: *mut u32,
        lpoverlapped: *mut c_void,
    ) -> i32;
}

// CTL_CODE(FILE_DEVICE_VIDEO = 0x23, Function, METHOD_BUFFERED = 0, FILE_ANY_ACCESS = 0)
const IOCTL_VIDEO_QUERY_SUPPORTED_BRIGHTNESS: u32 = (0x23 << 16) | (0x0125 << 2);
const IOCTL_VIDEO_QUERY_DISPLAY_BRIGHTNESS: u32 = (0x23 << 16) | (0x0126 << 2);
const IOCTL_VIDEO_SET_DISPLAY_BRIGHTNESS: u32 = (0x23 << 16) | (0x0127 << 2);

const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;

fn open_lcd() -> *mut c_void {
    let name: Vec<u16> = "\\\\.\\LCD"
        .encode_utf16()
        .chain(core::iter::once(0))
        .collect();
    unsafe {
        CreateFileW(
            name.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            core::ptr::null(),
            OPEN_EXISTING,
            0,
            core::ptr::null_mut(),
        )
    }
}

/// Whether the internal panel exposes brightness control.
pub fn supported() -> bool {
    let h = open_lcd();
    if h == INVALID_HANDLE_VALUE {
        return false;
    }
    unsafe {
        let mut supported: u32 = 0;
        let mut bytes: u32 = 0;
        let ok = DeviceIoControl(
            h,
            IOCTL_VIDEO_QUERY_SUPPORTED_BRIGHTNESS,
            core::ptr::null(),
            0,
            &mut supported as *mut _ as *mut c_void,
            core::mem::size_of::<u32>() as u32,
            &mut bytes,
            core::ptr::null_mut(),
        );
        CloseHandle(h);
        ok != 0 && supported != 0
    }
}

/// Current brightness (0..=100). `None` if unavailable.
pub fn get() -> Option<u8> {
    let h = open_lcd();
    if h == INVALID_HANDLE_VALUE {
        return None;
    }
    unsafe {
        // DISPLAY_BRIGHTNESS { DisplayPolicy; ACBrightness; DCBrightness; }
        let mut buf: [u8; 3] = [0; 3];
        let mut bytes: u32 = 0;
        let ok = DeviceIoControl(
            h,
            IOCTL_VIDEO_QUERY_DISPLAY_BRIGHTNESS,
            core::ptr::null(),
            0,
            buf.as_mut_ptr() as *mut c_void,
            3,
            &mut bytes,
            core::ptr::null_mut(),
        );
        CloseHandle(h);
        if ok != 0 && bytes >= 2 {
            Some(buf[1]) // ACBrightness
        } else {
            None
        }
    }
}

/// Set brightness (0..=100).
pub fn set(value: u8) {
    let h = open_lcd();
    if h == INVALID_HANDLE_VALUE {
        return;
    }
    unsafe {
        // DISPLAYPOLICY_BOTH = 3 -> apply to both AC and DC.
        let buf: [u8; 3] = [3, value, value];
        let mut bytes: u32 = 0;
        DeviceIoControl(
            h,
            IOCTL_VIDEO_SET_DISPLAY_BRIGHTNESS,
            buf.as_ptr() as *const c_void,
            3,
            core::ptr::null_mut(),
            0,
            &mut bytes,
            core::ptr::null_mut(),
        );
        CloseHandle(h);
    }
}
