use anyhow::{Context, Result};
use serde::Serialize;
use std::collections::HashMap;
use windows::core::{Interface, BOOL};
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
    DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SDR_WHITE_LEVEL, DISPLAYCONFIG_SOURCE_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS,
};
use windows::Win32::Foundation::{LPARAM, RECT, WIN32_ERROR};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput, IDXGIOutput6,
    DXGI_OUTPUT_DESC1,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};

#[derive(Debug, Clone, Serialize)]
pub enum ColorMode {
    Sdr,
    Hdr,
}

#[derive(Debug, Clone, Serialize)]
pub struct MonitorInfo {
    pub name: String,
    pub device_name: String,
    pub rect: MonitorRect,
    pub is_primary: bool,
    pub color_mode: ColorMode,
    pub bits_per_color: u32,
    pub max_luminance: f32,
    pub min_luminance: f32,
    pub dpi: u32,
    /// SDR white level in scRGB units (1.0 = 80 nits).
    /// Queried from Windows DisplayConfig API. None if unavailable.
    pub sdr_white_scrgb: Option<f32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MonitorRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

pub fn detect_monitors() -> Result<Vec<MonitorInfo>> {
    let gdi_monitors = enumerate_gdi_monitors()?;
    let dxgi_info = enumerate_dxgi_outputs()?;
    let sdr_white_levels = query_sdr_white_levels();

    let mut monitors = Vec::new();

    for (hmonitor, monitor_info_ex) in &gdi_monitors {
        let device_name = device_name_from_info(monitor_info_ex);
        let rect = &monitor_info_ex.monitorInfo.rcMonitor;
        let is_primary = (monitor_info_ex.monitorInfo.dwFlags & 1) != 0;

        let dpi = get_monitor_dpi(*hmonitor);

        let (color_mode, bits_per_color, max_lum, min_lum) =
            match dxgi_info.get(&device_name) {
                Some(desc) => {
                    let hdr = desc.ColorSpace
                        == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
                    (
                        if hdr { ColorMode::Hdr } else { ColorMode::Sdr },
                        desc.BitsPerColor,
                        desc.MaxLuminance,
                        desc.MinLuminance,
                    )
                }
                None => (ColorMode::Sdr, 8, 270.0, 0.5),
            };

        let sdr_white_scrgb = sdr_white_levels.get(&device_name).copied();

        let friendly_name = dxgi_info
            .get(&device_name)
            .map(|d| {
                let raw = d.DesktopCoordinates;
                format!(
                    "{}x{} @ ({},{})",
                    raw.right - raw.left,
                    raw.bottom - raw.top,
                    raw.left,
                    raw.top
                )
            })
            .unwrap_or_else(|| device_name.clone());

        monitors.push(MonitorInfo {
            name: friendly_name,
            device_name,
            rect: MonitorRect {
                x: rect.left,
                y: rect.top,
                width: (rect.right - rect.left) as u32,
                height: (rect.bottom - rect.top) as u32,
            },
            is_primary,
            color_mode,
            bits_per_color,
            max_luminance: max_lum,
            min_luminance: min_lum,
            dpi,
            sdr_white_scrgb,
        });
    }

    Ok(monitors)
}

fn enumerate_gdi_monitors() -> Result<Vec<(HMONITOR, MONITORINFOEXW)>> {
    let mut monitors: Vec<(HMONITOR, MONITORINFOEXW)> = Vec::new();

    unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(enum_monitor_callback),
            LPARAM(&mut monitors as *mut _ as isize),
        )
        .ok()
        .context("EnumDisplayMonitors failed")?;
    }

    Ok(monitors)
}

unsafe extern "system" fn enum_monitor_callback(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let monitors =
        unsafe { &mut *(lparam.0 as *mut Vec<(HMONITOR, MONITORINFOEXW)>) };

    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;

    if unsafe { GetMonitorInfoW(hmonitor, &mut info.monitorInfo) }.as_bool() {
        monitors.push((hmonitor, info));
    }

    BOOL(1)
}

fn enumerate_dxgi_outputs() -> Result<HashMap<String, DXGI_OUTPUT_DESC1>> {
    let mut map = HashMap::new();

    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()
            .context("Failed to create DXGI factory")?;

        let mut adapter_idx = 0u32;
        while let Ok(adapter) = factory.EnumAdapters1(adapter_idx) {
            let adapter: IDXGIAdapter1 = adapter;
            let mut output_idx = 0u32;
            while let Ok(output) = adapter.EnumOutputs(output_idx) {
                let output: IDXGIOutput = output;
                if let Ok(output6) = output.cast::<IDXGIOutput6>() {
                    if let Ok(desc1) = output6.GetDesc1() {
                        let name = wchar_to_string(&desc1.DeviceName);
                        map.insert(name, desc1);
                    }
                }
                output_idx += 1;
            }
            adapter_idx += 1;
        }
    }

    Ok(map)
}

fn device_name_from_info(info: &MONITORINFOEXW) -> String {
    wchar_to_string(&info.szDevice)
}

fn wchar_to_string(s: &[u16]) -> String {
    let len = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..len])
}

pub(crate) fn find_hmonitor_by_name(target: &str) -> anyhow::Result<HMONITOR> {
    let gdi_monitors = enumerate_gdi_monitors()?;
    for (hmonitor, info) in &gdi_monitors {
        let name = device_name_from_info(info);
        if name == target {
            return Ok(*hmonitor);
        }
    }
    anyhow::bail!("Monitor '{}' not found", target)
}

/// Query SDR white levels for all active display paths via DisplayConfig API.
/// Returns a map of GDI device name → SDR white level in scRGB units.
fn query_sdr_white_levels() -> HashMap<String, f32> {
    let mut result = HashMap::new();

    unsafe {
        let mut num_paths = 0u32;
        let mut num_modes = 0u32;
        let err = GetDisplayConfigBufferSizes(
            QDC_ONLY_ACTIVE_PATHS,
            &mut num_paths,
            &mut num_modes,
        );
        if err != WIN32_ERROR(0) {
            return result;
        }

        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); num_paths as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); num_modes as usize];
        let err = QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut num_paths,
            paths.as_mut_ptr(),
            &mut num_modes,
            modes.as_mut_ptr(),
            None,
        );
        if err != WIN32_ERROR(0) {
            return result;
        }
        paths.truncate(num_paths as usize);

        for path in &paths {
            // Get the GDI device name for this path's source
            let mut source_name = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            source_name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            source_name.header.size =
                std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            source_name.header.adapterId = path.sourceInfo.adapterId;
            source_name.header.id = path.sourceInfo.id;

            if DisplayConfigGetDeviceInfo(
                &mut source_name.header as *mut _,
            ) != 0
            {
                continue;
            }

            let device_name = wchar_to_string(&source_name.viewGdiDeviceName);

            // Query SDR white level for this path's target
            let mut sdr_white = DISPLAYCONFIG_SDR_WHITE_LEVEL::default();
            sdr_white.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL;
            sdr_white.header.size =
                std::mem::size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>() as u32;
            sdr_white.header.adapterId = path.targetInfo.adapterId;
            sdr_white.header.id = path.targetInfo.id;

            if DisplayConfigGetDeviceInfo(
                &mut sdr_white.header as *mut _,
            ) != 0
            {
                continue;
            }

            // SDRWhiteLevel is in units where 1000 = 80 nits
            // Convert to scRGB: nits / 80 = SDRWhiteLevel / 1000
            let scrgb = sdr_white.SDRWhiteLevel as f32 / 1000.0;
            if scrgb > 0.0 {
                result.insert(device_name, scrgb);
            }
        }
    }

    result
}

fn get_monitor_dpi(hmonitor: HMONITOR) -> u32 {
    let mut dpi_x = 0u32;
    let mut dpi_y = 0u32;
    unsafe {
        let _ = GetDpiForMonitor(hmonitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
    }
    if dpi_x > 0 { dpi_x } else { 96 }
}
