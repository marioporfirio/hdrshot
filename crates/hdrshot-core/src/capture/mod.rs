mod dxgi;
mod wgc;

use anyhow::{Context, Result};
pub use wgc::{CaptureFrame, PixelFormat};

use crate::monitor::{find_hmonitor_by_name, ColorMode, MonitorInfo};
use crate::window::WindowInfo;

pub fn capture_monitor_by_name(device_name: &str) -> Result<CaptureFrame> {
    let monitors = crate::monitor::detect_monitors()?;
    let monitor = monitors
        .iter()
        .find(|m| m.device_name == device_name)
        .cloned();

    let is_hdr = monitor
        .as_ref()
        .map(|m| matches!(m.color_mode, ColorMode::Hdr))
        .unwrap_or(false);

    let hmonitor = find_hmonitor_by_name(device_name)?;

    // For HDR captures, try to use the GPU tone mapper's device for zero-copy
    if is_hdr {
        if let Some(device) = crate::hdr::gpu::gpu_device() {
            match wgc::capture_monitor_on_device(hmonitor, &device, true) {
                Ok(frame) => return Ok(frame),
                Err(e) => tracing::warn!("GPU-device capture failed, trying WGC: {e}"),
            }
        }
    }

    // Primary path: Windows Graphics Capture
    match wgc::capture_monitor(hmonitor, is_hdr) {
        Ok(frame) => return Ok(frame),
        Err(e) => tracing::warn!("WGC capture failed, trying DXGI fallback: {e}"),
    }

    // Fallback: DXGI Desktop Duplication
    dxgi::capture_monitor(hmonitor, is_hdr).context("DXGI fallback capture failed")
}

pub fn capture_monitor_by_info(monitor: &MonitorInfo) -> Result<CaptureFrame> {
    let is_hdr = matches!(monitor.color_mode, ColorMode::Hdr);
    let hmonitor = find_hmonitor_by_name(&monitor.device_name)?;

    // For HDR captures, try to use the GPU tone mapper's device for zero-copy
    if is_hdr {
        if let Some(device) = crate::hdr::gpu::gpu_device() {
            match wgc::capture_monitor_on_device(hmonitor, &device, true) {
                Ok(frame) => return Ok(frame),
                Err(e) => tracing::warn!("GPU-device capture failed, trying WGC: {e}"),
            }
        }
    }

    // Primary path: Windows Graphics Capture
    match wgc::capture_monitor(hmonitor, is_hdr) {
        Ok(frame) => return Ok(frame),
        Err(e) => tracing::warn!("WGC capture failed, trying DXGI fallback: {e}"),
    }

    // Fallback: DXGI Desktop Duplication
    dxgi::capture_monitor(hmonitor, is_hdr).context("DXGI fallback capture failed")
}

pub fn capture_window(window: &WindowInfo) -> Result<CaptureFrame> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST};

    let hwnd = HWND(window.hwnd as *mut _);

    let hmonitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let monitors = crate::monitor::detect_monitors().unwrap_or_default();
    let monitor = monitors.iter().find(|m| {
        crate::monitor::find_hmonitor_by_name(&m.device_name)
            .map(|h| h == hmonitor)
            .unwrap_or(false)
    });
    let is_hdr = monitor
        .map(|m| matches!(m.color_mode, ColorMode::Hdr))
        .unwrap_or(false);

    wgc::capture_window(hwnd, is_hdr).context("WGC window capture failed")
}

pub fn window_monitor_info(window: &WindowInfo) -> Option<MonitorInfo> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST};

    let hwnd = HWND(window.hwnd as *mut _);
    let hmonitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let monitors = crate::monitor::detect_monitors().ok()?;
    monitors.into_iter().find(|m| {
        crate::monitor::find_hmonitor_by_name(&m.device_name)
            .map(|h| h == hmonitor)
            .unwrap_or(false)
    })
}
