# Iris (Windows)

[中文](README.zh-CN.md)

A Windows port of [Iris](../Iris) - a system-tray app for adjusting **color
temperature (2500K–6500K)** and **brightness** on a per-display basis. Left-click
the tray icon to open a borderless popup with one card per monitor; right-click
for a system-styled **Quit Iris** menu.

## Features

- Per-display color-temperature slider (2500K–6500K) with a live Kelvin readout
- Quick presets: `Sun` (6500K) / `Dusk` (4500K) / `Moon` (3000K)
- Brightness slider for the internal panel (`\\.\LCD` IOCTL); hidden automatically
  on displays that don't expose brightness
- Adaptive layout: single column for one display, two-column grid for two or more
- Re-enumerates monitors each time the popup opens, so hot-plugged displays appear
  on the next open

## Requirements

- Windows 10+ (x86_64)
- Rust (stable, `x86_64-pc-windows-msvc` target)

## Build

```bash
cargo run --release            # run directly
cargo build --release          # build the binary
```

There is no installer packaging yet; build and run from source.

## How It Works

- **Color temperature**: mapped to an RGB white point via a black-body radiation
  table (1000K–10100K), then written to each display's 256-entry gamma ramp with
  `SetDeviceGammaRamp` (a per-monitor DC obtained via `CreateDCW` on the device
  name from `MONITORINFOEXW`).
- **Monitors**: `EnumDisplayMonitors` + `GetMonitorInfoW`.
- **Brightness**: `DeviceIoControl` with `IOCTL_VIDEO_*` on `\\.\LCD`.

## Notes / Limitations

- `SetDeviceGammaRamp` is per-DC; on some GPU/driver combinations it may apply
  globally instead of per-monitor.
- Brightness via `\\.\LCD` works for internal panels; external monitors usually
  don't expose it (the row is hidden).
- The tray icon currently uses the system default icon.

This is a sibling project of the macOS [Iris](../Iris); the color physics
(`gamma_color.rs`) is shared verbatim.
