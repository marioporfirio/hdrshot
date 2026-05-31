use anyhow::{Context, Result};
use windows::core::Interface;
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem};
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub enum PixelFormat {
    Bgra8,
    Rgba16Float,
}

// Manual Debug impl because ID3D11Texture2D doesn't implement Debug
impl std::fmt::Debug for CaptureFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CaptureFrame")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("format", &self.format)
            .field("has_gpu_texture", &self.gpu_texture.is_some())
            .finish()
    }
}

pub struct CaptureFrame {
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    /// For Bgra8: 4 bytes per pixel (u8 RGBA after swizzle).
    /// For Rgba16Float: 16 bytes per pixel (4x f32 RGBA, converted from f16).
    pub pixels_u8: Vec<u8>,
    /// HDR linear float data (scRGB). Only populated for Rgba16Float captures.
    /// 4 f32 per pixel in RGBA order. Values > 1.0 represent HDR content.
    pub pixels_f32: Option<Vec<f32>>,
    /// GPU texture for zero-copy tone mapping. When set, the texture is on the
    /// same D3D11 device as the GpuToneMapper, allowing direct compute shader
    /// dispatch without re-uploading pixel data.
    pub(crate) gpu_texture: Option<ID3D11Texture2D>,
}

impl CaptureFrame {
    /// Create a new CaptureFrame (no GPU texture attached).
    pub fn new(
        width: u32,
        height: u32,
        format: PixelFormat,
        pixels_u8: Vec<u8>,
        pixels_f32: Option<Vec<f32>>,
    ) -> Self {
        Self {
            width,
            height,
            format,
            pixels_u8,
            pixels_f32,
            gpu_texture: None,
        }
    }

    pub fn is_hdr(&self) -> bool {
        self.format == PixelFormat::Rgba16Float
    }

    /// Get the SDR 8-bit RGBA pixels (tone mapped or direct depending on source).
    pub fn sdr_pixels(&self) -> &[u8] {
        &self.pixels_u8
    }
}

pub fn capture_monitor(hmonitor: HMONITOR, hdr: bool) -> Result<CaptureFrame> {
    let interop = create_interop()?;
    let item: GraphicsCaptureItem =
        unsafe { interop.CreateForMonitor(hmonitor) }
            .context("Failed to create capture item for monitor")?;
    capture_item(item, hdr)
}

pub fn capture_window(hwnd: HWND, hdr: bool) -> Result<CaptureFrame> {
    let interop = create_interop()?;
    let item: GraphicsCaptureItem =
        unsafe { interop.CreateForWindow(hwnd) }
            .context("Failed to create capture item for window")?;
    capture_item(item, hdr)
}

/// Capture a monitor using an external D3D11 device (shared with GpuToneMapper).
///
/// The captured R16G16B16A16_FLOAT texture stays on the same device, enabling
/// zero-copy GPU tone mapping without re-uploading pixel data.
pub fn capture_monitor_on_device(
    hmonitor: HMONITOR,
    device: &ID3D11Device,
    hdr: bool,
) -> Result<CaptureFrame> {
    let interop = create_interop()?;
    let item: GraphicsCaptureItem =
        unsafe { interop.CreateForMonitor(hmonitor) }
            .context("Failed to create capture item for monitor")?;
    capture_item_on_device(item, device, hdr)
}

fn create_interop() -> Result<IGraphicsCaptureItemInterop> {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED).ok() };
    windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
        .context("Failed to get IGraphicsCaptureItemInterop")
}

/// Internal capture using an external D3D11 device. Keeps the GPU texture alive.
fn capture_item_on_device(
    item: GraphicsCaptureItem,
    d3d_device: &ID3D11Device,
    hdr: bool,
) -> Result<CaptureFrame> {
    let d3d_context = unsafe { d3d_device.GetImmediateContext() }
        .context("Failed to get immediate context")?;

    let dxgi_device: IDXGIDevice = d3d_device.cast()
        .context("Failed to get IDXGIDevice")?;
    let inspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device) }
        .context("Failed to create Direct3D device")?;
    let direct3d_device: IDirect3DDevice = inspectable.cast()
        .context("Failed to cast to IDirect3DDevice")?;

    let size = item.Size().context("Failed to get item size")?;
    let pixel_format = if hdr {
        DirectXPixelFormat::R16G16B16A16Float
    } else {
        DirectXPixelFormat::B8G8R8A8UIntNormalized
    };

    let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
        &direct3d_device,
        pixel_format,
        1,
        size,
    )
    .context("Failed to create frame pool")?;

    let session = frame_pool
        .CreateCaptureSession(&item)
        .context("Failed to create capture session")?;

    session
        .StartCapture()
        .context("Failed to start capture")?;

    let mut frame = None;
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        if let Ok(f) = frame_pool.TryGetNextFrame() {
            frame = Some(f);
            break;
        }
    }

    session.Close().ok();
    frame_pool.Close().ok();

    let frame = frame.context("Timeout waiting for capture frame")?;

    let surface = frame.Surface().context("Failed to get frame surface")?;
    let access: windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess =
        surface.cast().context("Failed to cast surface")?;
    let texture: ID3D11Texture2D =
        unsafe { access.GetInterface() }.context("Failed to get texture")?;

    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { texture.GetDesc(&mut desc) };

    // For HDR, keep the original texture on GPU for zero-copy tone mapping.
    // We still need a staging copy for CPU readback (stats + fallback).
    let gpu_texture = if hdr {
        // Create a bindable copy (SRV-capable) of the captured texture
        let srv_desc = D3D11_TEXTURE2D_DESC {
            Width: desc.Width,
            Height: desc.Height,
            MipLevels: 1,
            ArraySize: 1,
            Format: desc.Format,
            SampleDesc: desc.SampleDesc,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: Default::default(),
        };

        let mut srv_tex: Option<ID3D11Texture2D> = None;
        unsafe {
            d3d_device
                .CreateTexture2D(&srv_desc, None, Some(&mut srv_tex))
                .context("Failed to create SRV texture copy")?;
        }
        let srv_tex = srv_tex.context("SRV texture is None")?;
        unsafe { d3d_context.CopyResource(&srv_tex, &texture) };

        Some(srv_tex)
    } else {
        None
    };

    // CPU readback (staging texture)
    let staging_desc = D3D11_TEXTURE2D_DESC {
        Width: desc.Width,
        Height: desc.Height,
        MipLevels: 1,
        ArraySize: 1,
        Format: desc.Format,
        SampleDesc: desc.SampleDesc,
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: Default::default(),
    };

    let mut staging_texture: Option<ID3D11Texture2D> = None;
    unsafe {
        d3d_device
            .CreateTexture2D(&staging_desc, None, Some(&mut staging_texture))
            .context("Failed to create staging texture")?;
    }
    let staging_texture = staging_texture.context("Staging texture is None")?;

    unsafe { d3d_context.CopyResource(&staging_texture, &texture) };

    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        d3d_context
            .Map(&staging_texture, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .context("Failed to map staging texture")?;
    }

    let width = desc.Width;
    let height = desc.Height;

    let mut result = if hdr {
        read_hdr_pixels(&mapped, width, height)
    } else {
        read_sdr_pixels(&mapped, width, height)
    };

    unsafe { d3d_context.Unmap(&staging_texture, 0) };

    // Attach the GPU texture for zero-copy tone mapping
    if let Ok(ref mut frame) = result {
        frame.gpu_texture = gpu_texture;
    }

    result
}

fn capture_item(item: GraphicsCaptureItem, hdr: bool) -> Result<CaptureFrame> {
    let (d3d_device, d3d_context) = create_d3d11_device()?;
    let dxgi_device: IDXGIDevice = d3d_device.cast()
        .context("Failed to get IDXGIDevice")?;
    let inspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device) }
        .context("Failed to create Direct3D device")?;
    let direct3d_device: IDirect3DDevice = inspectable.cast()
        .context("Failed to cast to IDirect3DDevice")?;

    let size = item.Size().context("Failed to get item size")?;

    let pixel_format = if hdr {
        DirectXPixelFormat::R16G16B16A16Float
    } else {
        DirectXPixelFormat::B8G8R8A8UIntNormalized
    };

    let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
        &direct3d_device,
        pixel_format,
        1,
        size,
    )
    .context("Failed to create frame pool")?;

    let session = frame_pool
        .CreateCaptureSession(&item)
        .context("Failed to create capture session")?;

    session
        .StartCapture()
        .context("Failed to start capture")?;

    let mut frame = None;
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        if let Ok(f) = frame_pool.TryGetNextFrame() {
            frame = Some(f);
            break;
        }
    }

    session.Close().ok();
    frame_pool.Close().ok();

    let frame = frame.context("Timeout waiting for capture frame")?;

    let surface = frame.Surface().context("Failed to get frame surface")?;
    let access: windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess =
        surface.cast().context("Failed to cast surface")?;
    let texture: ID3D11Texture2D =
        unsafe { access.GetInterface() }.context("Failed to get texture")?;

    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { texture.GetDesc(&mut desc) };

    let staging_desc = D3D11_TEXTURE2D_DESC {
        Width: desc.Width,
        Height: desc.Height,
        MipLevels: 1,
        ArraySize: 1,
        Format: desc.Format,
        SampleDesc: desc.SampleDesc,
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: Default::default(),
    };

    let mut staging_texture: Option<ID3D11Texture2D> = None;
    unsafe {
        d3d_device
            .CreateTexture2D(&staging_desc, None, Some(&mut staging_texture))
            .context("Failed to create staging texture")?;
    }
    let staging_texture = staging_texture.context("Staging texture is None")?;

    unsafe {
        d3d_context.CopyResource(&staging_texture, &texture);
    }

    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        d3d_context
            .Map(&staging_texture, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .context("Failed to map staging texture")?;
    }

    let width = desc.Width;
    let height = desc.Height;

    let result = if hdr {
        read_hdr_pixels(&mapped, width, height)
    } else {
        read_sdr_pixels(&mapped, width, height)
    };

    unsafe { d3d_context.Unmap(&staging_texture, 0) };

    result
}

pub(super) fn read_sdr_pixels(
    mapped: &D3D11_MAPPED_SUBRESOURCE,
    width: u32,
    height: u32,
) -> Result<CaptureFrame> {
    let row_pitch = mapped.RowPitch as usize;
    let expected_pitch = (width as usize) * 4;
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);

    unsafe {
        let src = mapped.pData as *const u8;
        for row in 0..height as usize {
            let row_start = src.add(row * row_pitch);
            let row_data = std::slice::from_raw_parts(row_start, expected_pitch);
            for chunk in row_data.chunks_exact(4) {
                pixels.push(chunk[2]); // R (from B)
                pixels.push(chunk[1]); // G
                pixels.push(chunk[0]); // B (from R)
                pixels.push(chunk[3]); // A
            }
        }
    }

    Ok(CaptureFrame {
        width,
        height,
        format: PixelFormat::Bgra8,
        pixels_u8: pixels,
        pixels_f32: None,
        gpu_texture: None,
    })
}

pub(super) fn read_hdr_pixels(
    mapped: &D3D11_MAPPED_SUBRESOURCE,
    width: u32,
    height: u32,
) -> Result<CaptureFrame> {
    let row_pitch = mapped.RowPitch as usize;
    // R16G16B16A16_FLOAT = 8 bytes per pixel (4 channels x 2 bytes f16)
    let _expected_pitch = (width as usize) * 8;
    let pixel_count = (width * height) as usize;
    let mut pixels_f32 = Vec::with_capacity(pixel_count * 4);

    unsafe {
        let src = mapped.pData as *const u8;
        for row in 0..height as usize {
            let row_start = src.add(row * row_pitch);
            let row_data = std::slice::from_raw_parts(row_start as *const u16, width as usize * 4);
            for chunk in row_data.chunks_exact(4) {
                // scRGB linear: RGBA order already (not BGRA like 8-bit)
                pixels_f32.push(f16_to_f32(chunk[0]));
                pixels_f32.push(f16_to_f32(chunk[1]));
                pixels_f32.push(f16_to_f32(chunk[2]));
                pixels_f32.push(f16_to_f32(chunk[3]));
            }
        }
    }

    // Compute basic stats for logging
    let mut max_val: f32 = 0.0;
    for i in (0..pixels_f32.len()).step_by(4) {
        let r = pixels_f32[i];
        let g = pixels_f32[i + 1];
        let b = pixels_f32[i + 2];
        let luminance = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        if luminance > max_val {
            max_val = luminance;
        }
    }
    // scRGB 1.0 = 80 nits (SDR reference white)
    let max_nits = max_val * 80.0;
    tracing::info!(
        "HDR capture: max luminance {:.0} nits ({:.2} scRGB)",
        max_nits,
        max_val
    );

    // Generate a naive clamp-to-SDR preview for pixels_u8
    let mut pixels_u8 = Vec::with_capacity(pixel_count * 4);
    for i in (0..pixels_f32.len()).step_by(4) {
        pixels_u8.push(linear_to_srgb_u8(pixels_f32[i]));
        pixels_u8.push(linear_to_srgb_u8(pixels_f32[i + 1]));
        pixels_u8.push(linear_to_srgb_u8(pixels_f32[i + 2]));
        pixels_u8.push((pixels_f32[i + 3].clamp(0.0, 1.0) * 255.0) as u8);
    }

    Ok(CaptureFrame {
        width,
        height,
        format: PixelFormat::Rgba16Float,
        pixels_u8,
        pixels_f32: Some(pixels_f32),
        gpu_texture: None,
    })
}

#[inline]
fn f16_to_f32(bits: u16) -> f32 {
    let sign = ((bits >> 15) & 1) as u32;
    let exponent = ((bits >> 10) & 0x1F) as u32;
    let mantissa = (bits & 0x3FF) as u32;

    if exponent == 0 {
        if mantissa == 0 {
            return f32::from_bits(sign << 31);
        }
        // Denormalized
        let mut e = 1i32;
        let mut m = mantissa;
        while (m & 0x400) == 0 {
            m <<= 1;
            e -= 1;
        }
        m &= 0x3FF;
        let f32_exp = (127 - 15 + e) as u32;
        return f32::from_bits((sign << 31) | (f32_exp << 23) | (m << 13));
    }

    if exponent == 31 {
        if mantissa == 0 {
            return f32::from_bits((sign << 31) | (0xFF << 23));
        }
        return f32::from_bits((sign << 31) | (0xFF << 23) | (mantissa << 13));
    }

    let f32_exp = exponent + 127 - 15;
    f32::from_bits((sign << 31) | (f32_exp << 23) | (mantissa << 13))
}

#[inline]
fn linear_to_srgb_u8(linear: f32) -> u8 {
    let clamped = linear.clamp(0.0, 1.0);
    let srgb = if clamped <= 0.0031308 {
        clamped * 12.92
    } else {
        1.055 * clamped.powf(1.0 / 2.4) - 0.055
    };
    (srgb * 255.0 + 0.5) as u8
}

fn create_d3d11_device() -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let mut device = None;
    let mut context = None;
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            7,
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .context("Failed to create D3D11 device")?;
    }
    Ok((
        device.context("D3D11 device is None")?,
        context.context("D3D11 context is None")?,
    ))
}
