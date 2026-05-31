<p align="center">
  <img src="crates/hdrshot-app/icons/icon.png" width="128" alt="HDRShot icon">
</p>

<h1 align="center">HDRShot</h1>

<p align="center">
  <strong>Open-source HDR screenshot tool for Windows</strong><br>
  Capture HDR screens. Get beautiful SDR images.
</p>

<p align="center">
  <a href="https://github.com/marioporfirio/hdrshot/releases/latest"><img src="https://img.shields.io/github/v/release/marioporfirio/hdrshot?style=flat-square" alt="Release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/marioporfirio/hdrshot?style=flat-square" alt="License"></a>
  <img src="https://img.shields.io/badge/platform-Windows%2010%2F11-blue?style=flat-square" alt="Platform">
</p>

---

Windows lacks a good tool to capture HDR screens and produce high-quality SDR images. Snipping Tool clips highlights, NVIDIA App is inconsistent, and most tools just ignore HDR data entirely. HDRShot fixes this with GPU-accelerated tone mapping that preserves details in both highlights and shadows.

## Features

- **HDR-aware capture** - captures the full dynamic range via Windows Graphics Capture API
- **7 tone mapping algorithms** - Shoulder, ACES Filmic, Hable, Reinhard Extended, AgX, Lilium BT.2446a, Linear Clip
- **Auto-intelligent mode** - analyzes each frame and picks the best algorithm + exposure automatically
- **GPU-accelerated** - D3D11 compute shader processes 3.7M pixels in ~4ms, with CPU fallback
- **SDR preservation** - content below SDR white passes through untouched, no unnecessary color shifts
- **Multiple capture modes** - full screen, region, window, UI control, scroll capture
- **Multi-monitor** - captures across monitors with correct HDR handling per display
- **Built-in editor** - adjust algorithm, exposure, saturation, crop, rotate, flip, and compare tone maps side-by-side
- **Saved region presets** - save and recall frequently used capture regions
- **Global hotkeys** - configurable shortcuts with conflict detection
- **HDR output** - export to EXR or JPEG XR to preserve the original HDR data
- **Lightweight** - single 14 MB executable, no background services

## Download

Grab the latest release from the [Releases page](https://github.com/marioporfirio/hdrshot/releases/latest):

| File | Description |
|------|-------------|
| `HDRShot_x64-setup.exe` | Installer (recommended) - installs per-user, no admin required |
| `HDRShot_portable_x64.zip` | Portable - extract and run, no installation |

**Requires:** Windows 10/11 with [WebView2 Runtime](https://developer.microsoft.com/en-us/microsoft-edge/webview2/) (pre-installed on most systems).

## Default Hotkeys

| Action | Shortcut |
|--------|----------|
| Full Screen | `Ctrl+F8` |
| Region | `F8` |
| Window | `Alt+F8` |
| Control | `Ctrl+Alt+F8` |
| Scroll | `Shift+F8` |

All hotkeys are customizable in Settings.

## Tone Mapping Algorithms

| Algorithm | Best for |
|-----------|----------|
| **Auto** | General use - analyzes each frame and picks the best option |
| **Shoulder** | Preserving SDR content while compressing HDR highlights |
| **ACES Filmic** | Cinematic look with rich contrast |
| **Hable** | Deeper blacks, game-style rendering |
| **Reinhard Extended** | Neutral baseline, good all-around |
| **AgX** | Strong highlight desaturation (Blender-style) |
| **Lilium BT.2446a** | ITU standard HDR-to-SDR conversion |
| **Linear Clip** | Debug only - raw clamp to SDR range |

## Building from Source

### Prerequisites

- [Rust](https://rustup.rs/) 1.75+
- [Node.js](https://nodejs.org/) 20+
- Windows 10/11 SDK

### Build

```bash
# Clone
git clone https://github.com/marioporfirio/hdrshot.git
cd hdrshot

# Install frontend dependencies
cd ui && npm install && cd ..

# Development (hot reload)
cd crates/hdrshot-app && cargo tauri dev

# Release build
cd ui && npm run build && cd ..
cd crates/hdrshot-app && cargo tauri build
```

The installer will be at `target/release/bundle/nsis/HDRShot_*_x64-setup.exe`.

## Architecture

```
hdrshot/
  crates/
    hdrshot-core/     # Capture, tone mapping, output (library)
    hdrshot-app/      # Tauri desktop app (GUI backend)
    hdrshot-cli/      # Command-line interface
  ui/                 # React + TypeScript + Tailwind frontend
```

- **Capture**: Windows Graphics Capture API (WGC) with DXGI fallback
- **Tone mapping**: HLSL compute shader on D3D11 GPU, with pure-Rust CPU fallback
- **Frontend**: React 19 + Tailwind CSS 4, communicates with Rust via Tauri IPC
- **Output**: PNG, JPEG, WebP, BMP, TIFF, EXR (HDR), JPEG XR (HDR via WIC)

## Languages

- English
- Portugues (Brasil)

## License

[MIT](LICENSE)
