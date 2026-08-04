# Iris (Windows)

[English](README.md)

[Iris](../Iris) 的 Windows 版——系统托盘应用，逐显示器调节**屏幕色温
（2500K–6500K）**与**亮度**。左键托盘图标弹出无边框窗口，每个显示器一张卡片；
右键弹出系统样式的 **Quit Iris** 菜单。

## 功能

- 逐显示器色温滑块（2500K–6500K），实时显示开尔文数值
- 快速预设：`Sun`(6500K) / `Dusk`(4500K) / `Moon`(3000K)
- 内置面板亮度滑块（`\\.\LCD` IOCTL）；不支持亮度的显示器自动隐藏亮度行
- 自适应布局：单显示器单列，两台及以上两列网格
- 每次打开弹窗时重新枚举显示器，热插拔后重新打开即生效

## 环境要求

- Windows 10+（x86_64）
- Rust（stable，`x86_64-pc-windows-msvc` target）

## 构建

```bash
cargo run --release            # 直接运行
cargo build --release          # 编译二进制
```

暂无安装包打包，从源码构建运行。

## 原理

- **色温**：通过黑体辐射表（1000K–10100K）映射为 RGB 白点，再用
  `SetDeviceGammaRamp` 写入每个显示器的 256 项 gamma 查找表（用
  `CreateDCW` 按设备名取每屏 DC）。
- **显示器**：`EnumDisplayMonitors` + `GetMonitorInfoW`。
- **亮度**：`DeviceIoControl` 对 `\\.\LCD` 发 `IOCTL_VIDEO_*`。

## 注意 / 局限

- `SetDeviceGammaRamp` 按 DC 生效；某些显卡/驱动下可能全局生效而非每屏。
- `\\.\LCD` 亮度仅内置面板可用；外接显示器通常不支持（亮度行自动隐藏）。
- 托盘图标暂用系统默认图标。

与 macOS 版 [Iris](../Iris) 是姊妹项目，色温物理（`gamma_color.rs`）完全共用。
