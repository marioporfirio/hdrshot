//! DXGI Desktop Duplication capture — fallback when WGC is unavailable.
//!
//! Uses `IDXGIOutputDuplication` to grab the composited desktop image.
//! Works on Windows 8+ and captures whatever the DWM composites, including
//! HDR content on HDR-enabled outputs (R16G16B16A16_FLOAT).
//!
//! Limitations compared to WGC:
//! - Monitor-only (no individual window capture)
//! - Requires the caller to be on the interactive desktop
//! - Cannot capture across UAC prompts or lock screen

use anyhow::{bail, Context, Result};
use windows::core::Interface;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11Texture2D, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput, IDXGIOutput1,
    IDXGIOutputDuplication, DXGI_OUTDUPL_FRAME_INFO,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16G16B16A16_FLOAT;
use windows::Win32::Graphics::Gdi::HMONITOR;

use super::wgc::CaptureFrame;

/// Capture a monitor using DXGI Desktop Duplication API.
///
/// This is the fallback path when Windows Graphics Capture is unavailable
/// (e.g. older Windows versions, DRM-protected content, some fullscreen
/// exclusive apps, or remote desktop scenarios where WGC fails).
pub fn capture_monitor(hmonitor: HMONITOR, hdr: bool) -> Result<CaptureFrame> {
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }
        .context("Failed to create DXGI factory")?;

    // Find adapter + output index matching this HMONITOR
    let (adapter, output_idx) = find_output_for_monitor(&factory, hmonitor)
        .context("Could not find DXGI output for monitor")?;

    // Create D3D11 device on the same adapter as the target output
    let (device, context) = create_device_on_adapter(&adapter)?;

    // Get the target output
    let output: IDXGIOutput = unsafe { adapter.EnumOutputs(output_idx) }
        .context("Failed to re-enumerate target output")?;

    // Duplicate the desktop output
    let duplication = duplicate_output(&output, &device, hdr)?;

    // Acquire a desktop frame
    let texture = acquire_frame(&duplication)?;

    // Inspect the texture format to determine if we got HDR data
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { texture.GetDesc(&mut desc) };
    let got_hdr = desc.Format == DXGI_FORMAT_R16G16B16A16_FLOAT;

    tracing::debug!(
        "DXGI capture: {}x{} format={:?} hdr_requested={} hdr_got={}",
        desc.Width,
        desc.Height,
        desc.Format,
        hdr,
        got_hdr,
    );

    // CPU readback via staging texture
    let staging = create_staging_texture(&device, &desc)?;
    unsafe { context.CopyResource(&staging, &texture) };

    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .context("Failed to map DXGI staging texture")?;
    }

    let result = if got_hdr {
        super::wgc::read_hdr_pixels(&mapped, desc.Width, desc.Height)
    } else {
        super::wgc::read_sdr_pixels(&mapped, desc.Width, desc.Height)
    };

    unsafe { context.Unmap(&staging, 0) };
    unsafe { duplication.ReleaseFrame() }.ok();

    result
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

/// Enumerate adapters and outputs to find which one matches the target HMONITOR.
/// Returns (adapter, output_index_on_that_adapter).
fn find_output_for_monitor(
    factory: &IDXGIFactory1,
    target: HMONITOR,
) -> Result<(IDXGIAdapter1, u32)> {
    let mut adapter_idx = 0u32;
    loop {
        let adapter = match unsafe { factory.EnumAdapters1(adapter_idx) } {
            Ok(a) => a,
            Err(_) => break, // no more adapters
        };

        let mut output_idx = 0u32;
        loop {
            let output = match unsafe { adapter.EnumOutputs(output_idx) } {
                Ok(o) => o,
                Err(_) => break, // no more outputs on this adapter
            };

            if let Ok(out_desc) = unsafe { output.GetDesc() } {
                if out_desc.Monitor == target {
                    return Ok((adapter, output_idx));
                }
            }

            output_idx += 1;
        }

        adapter_idx += 1;
    }

    bail!("No DXGI output found for HMONITOR {:?}", target.0)
}

/// Create a D3D11 device bound to a specific adapter.
fn create_device_on_adapter(
    adapter: &IDXGIAdapter1,
) -> Result<(ID3D11Device, windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext)> {
    let mut device = None;
    let mut context = None;
    unsafe {
        D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN, // must be UNKNOWN when pAdapter is provided
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,  // default feature levels
            7,     // SDK version
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .context("Failed to create D3D11 device on adapter")?;
    }

    Ok((
        device.context("D3D11 device is None")?,
        context.context("D3D11 context is None")?,
    ))
}

/// Duplicate the output, preferring IDXGIOutput5::DuplicateOutput1 for HDR
/// format selection, falling back to IDXGIOutput1::DuplicateOutput.
fn duplicate_output(
    output: &IDXGIOutput,
    device: &ID3D11Device,
    hdr: bool,
) -> Result<IDXGIOutputDuplication> {
    // For HDR, try IDXGIOutput5::DuplicateOutput1 which lets us request
    // R16G16B16A16_FLOAT explicitly (Windows 10 1703+).
    if hdr {
        if let Ok(output5) =
            output.cast::<windows::Win32::Graphics::Dxgi::IDXGIOutput5>()
        {
            let formats = [DXGI_FORMAT_R16G16B16A16_FLOAT];
            match unsafe { output5.DuplicateOutput1(device, 0, &formats) } {
                Ok(dup) => {
                    tracing::info!("DXGI: using Output5 HDR duplication (R16G16B16A16_Float)");
                    return Ok(dup);
                }
                Err(e) => {
                    tracing::warn!("DuplicateOutput1 failed, falling back to Output1: {e}");
                }
            }
        }
    }

    // Fallback: IDXGIOutput1::DuplicateOutput — uses whatever format the
    // DWM compositor is using (B8G8R8A8 for SDR, R16G16B16A16_FLOAT for HDR).
    let output1: IDXGIOutput1 = output
        .cast()
        .context("Failed to cast to IDXGIOutput1 — Windows 8+ required")?;

    let dup = unsafe { output1.DuplicateOutput(device) }
        .context("DuplicateOutput failed")?;

    tracing::info!("DXGI: using Output1 duplication");
    Ok(dup)
}

/// Acquire a single desktop frame, retrying on timeout.
fn acquire_frame(duplication: &IDXGIOutputDuplication) -> Result<ID3D11Texture2D> {
    let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
    let mut resource = None;

    // Retry loop — the first call after DuplicateOutput may need the desktop
    // to repaint before a frame becomes available.
    for attempt in 0..10 {
        match unsafe {
            duplication.AcquireNextFrame(500, &mut frame_info, &mut resource)
        } {
            Ok(()) if resource.is_some() => {
                let texture: ID3D11Texture2D = resource
                    .unwrap()
                    .cast()
                    .context("Failed to cast DXGI resource to ID3D11Texture2D")?;
                return Ok(texture);
            }
            Ok(()) => {
                // Got OK but no resource — try again
                tracing::trace!(
                    "DXGI AcquireNextFrame: OK but no resource (attempt {attempt})"
                );
            }
            Err(e) => {
                // DXGI_ERROR_WAIT_TIMEOUT (0x887A0027) — no new frame yet
                let hr = e.code().0 as u32;
                if hr == 0x887A0027 {
                    tracing::trace!("DXGI AcquireNextFrame: timeout (attempt {attempt})");
                    continue;
                }
                return Err(e).context("AcquireNextFrame failed");
            }
        }
    }

    bail!("DXGI Desktop Duplication: no frame acquired after 10 attempts (5s)")
}

/// Create a staging texture matching the source for CPU readback.
fn create_staging_texture(
    device: &ID3D11Device,
    source_desc: &D3D11_TEXTURE2D_DESC,
) -> Result<ID3D11Texture2D> {
    let staging_desc = D3D11_TEXTURE2D_DESC {
        Width: source_desc.Width,
        Height: source_desc.Height,
        MipLevels: 1,
        ArraySize: 1,
        Format: source_desc.Format,
        SampleDesc: source_desc.SampleDesc,
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: Default::default(),
    };

    let mut staging: Option<ID3D11Texture2D> = None;
    unsafe {
        device
            .CreateTexture2D(&staging_desc, None, Some(&mut staging))
            .context("Failed to create DXGI staging texture")?;
    }

    staging.context("DXGI staging texture is None")
}
