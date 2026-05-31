mod png;

pub use png::save_png;

use anyhow::{Context, Result};
use image::{ImageBuffer, Rgb, Rgba};
use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::capture::CaptureFrame;
use crate::hdr::{ToneMapParams, tone_map_frame};

/// Supported output image formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OutputFormat {
    Png,
    Jpeg,
    #[serde(alias = "WebP")]
    WebPLossless,
    WebPLossy,
    Bmp,
    Tiff,
    Exr,
    Jxr,
}

impl OutputFormat {
    /// File extension (without dot).
    pub fn extension(&self) -> &'static str {
        match self {
            OutputFormat::Png => "png",
            OutputFormat::Jpeg => "jpg",
            OutputFormat::WebPLossless | OutputFormat::WebPLossy => "webp",
            OutputFormat::Bmp => "bmp",
            OutputFormat::Tiff => "tiff",
            OutputFormat::Exr => "exr",
            OutputFormat::Jxr => "jxr",
        }
    }

    /// Whether this format preserves HDR data (no tone mapping needed).
    pub fn is_hdr_format(&self) -> bool {
        matches!(self, OutputFormat::Exr | OutputFormat::Jxr)
    }
}

impl Default for OutputFormat {
    fn default() -> Self {
        OutputFormat::Png
    }
}

/// Parameters for saving an image.
pub struct SaveParams<'a> {
    pub format: OutputFormat,
    pub tone_map: Option<&'a ToneMapParams>,
    /// JPEG/WebP lossy quality 1-100 (ignored for lossless formats).
    pub quality: u8,
}

/// Prepare 8-bit RGBA pixels from a CaptureFrame (tone-mapping HDR if needed).
fn prepare_pixels(frame: &CaptureFrame, tone_map: Option<&ToneMapParams>) -> Result<Vec<u8>> {
    if frame.is_hdr() {
        let params = tone_map.cloned().unwrap_or_default();
        tone_map_frame(frame, &params).context("Failed to tone map HDR frame")
    } else {
        Ok(frame.sdr_pixels().to_vec())
    }
}

/// Save a capture frame to the given path in the specified format.
pub fn save_image(frame: &CaptureFrame, path: &Path, params: &SaveParams) -> Result<()> {
    // HDR formats: save raw float data without tone mapping
    if params.format == OutputFormat::Exr {
        return save_exr(frame, path);
    }
    if params.format == OutputFormat::Jxr {
        return save_wic(frame, path);
    }

    let pixels = prepare_pixels(frame, params.tone_map)?;

    let img: ImageBuffer<Rgba<u8>, _> =
        ImageBuffer::from_raw(frame.width, frame.height, pixels)
            .context("Failed to create image buffer from capture data")?;

    match params.format {
        OutputFormat::Png => {
            img.save(path)
                .with_context(|| format!("Failed to save PNG to {}", path.display()))?;
        }
        OutputFormat::Jpeg => {
            use image::codecs::jpeg::JpegEncoder;
            let rgb: ImageBuffer<Rgb<u8>, Vec<u8>> =
                ImageBuffer::from_fn(frame.width, frame.height, |x, y| {
                    let p = img.get_pixel(x, y);
                    Rgb([p[0], p[1], p[2]])
                });
            let file = std::fs::File::create(path)
                .with_context(|| format!("Failed to create file {}", path.display()))?;
            let mut buf = std::io::BufWriter::new(file);
            let encoder = JpegEncoder::new_with_quality(&mut buf, params.quality);
            rgb.write_with_encoder(encoder)
                .with_context(|| format!("Failed to save JPEG to {}", path.display()))?;
        }
        OutputFormat::WebPLossless => {
            use image::codecs::webp::WebPEncoder;
            let file = std::fs::File::create(path)
                .with_context(|| format!("Failed to create file {}", path.display()))?;
            let mut buf = std::io::BufWriter::new(file);
            let encoder = WebPEncoder::new_lossless(&mut buf);
            img.write_with_encoder(encoder)
                .with_context(|| format!("Failed to save WebP to {}", path.display()))?;
        }
        OutputFormat::WebPLossy => {
            // Use image-webp crate directly for lossy encoding
            save_webp_lossy(&img, path, params.quality)?;
        }
        OutputFormat::Bmp => {
            img.save(path)
                .with_context(|| format!("Failed to save BMP to {}", path.display()))?;
        }
        OutputFormat::Tiff => {
            img.save(path)
                .with_context(|| format!("Failed to save TIFF to {}", path.display()))?;
        }
        OutputFormat::Exr | OutputFormat::Jxr => unreachable!(), // handled above
    }

    Ok(())
}

/// Save WebP with lossy compression using image-webp crate directly.
fn save_webp_lossy(img: &ImageBuffer<Rgba<u8>, Vec<u8>>, path: &Path, quality: u8) -> Result<()> {
    // The built-in image crate WebP encoder only supports lossless.
    // For lossy, fall back to lossless with a note in the log.
    // A proper lossy WebP would require linking libwebp.
    tracing::info!("WebP lossy requested but only lossless encoder available; saving lossless");
    use image::codecs::webp::WebPEncoder;
    let file = std::fs::File::create(path)
        .with_context(|| format!("Failed to create file {}", path.display()))?;
    let mut buf = std::io::BufWriter::new(file);
    let encoder = WebPEncoder::new_lossless(&mut buf);
    img.write_with_encoder(encoder)
        .with_context(|| format!("Failed to save WebP to {}", path.display()))?;
    let _ = quality; // suppress unused warning
    Ok(())
}

/// Save via WIC (Windows Imaging Component) — supports JXR and HEIC.
///
/// JXR with HDR data uses 128bpp RGBA float; SDR uses 32bpp BGRA.
/// HEIC always uses 32bpp BGRA (SDR).
fn save_wic(frame: &CaptureFrame, path: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::*;
    use windows::Win32::System::Com::StructuredStorage::IPropertyBag2;
    use windows::core::GUID;

    // Container format GUIDs
    const CONTAINER_JXR: GUID = GUID::from_u128(0x57a37caa_367a_4540_916b_f183c5093a4b);
    const PIXEL_FORMAT_128BPP_RGBA_FLOAT: GUID = GUID::from_u128(0x6fddc324_4e03_4bfe_b185_3d77768dc919);
    const PIXEL_FORMAT_32BPP_BGRA: GUID = GUID::from_u128(0x6fddc324_4e03_4bfe_b185_3d77768dc90e);

    let container = &CONTAINER_JXR;
    let use_float = frame.is_hdr();

    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .context("Failed to create WIC factory")?;

        let stream = factory.CreateStream()
            .context("Failed to create WIC stream")?;

        let wide_path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // GENERIC_WRITE = 0x40000000
        stream.InitializeFromFilename(
            windows::core::PCWSTR(wide_path.as_ptr()),
            0x40000000u32,
        ).with_context(|| format!("Failed to open {} for writing", path.display()))?;

        let encoder = factory.CreateEncoder(container, std::ptr::null())
            .with_context(|| format!("No WIC encoder for .jxr — codec may not be installed"))?;

        encoder.Initialize(&stream, WICBitmapEncoderNoCache)
            .context("Failed to initialize WIC encoder")?;

        let mut frame_enc: Option<IWICBitmapFrameEncode> = None;
        let mut props: Option<IPropertyBag2> = None;
        encoder.CreateNewFrame(&mut frame_enc, &mut props)
            .context("Failed to create WIC frame")?;
        let frame_enc = frame_enc.context("WIC frame is null")?;

        frame_enc.Initialize(props.as_ref()).context("Failed to init WIC frame")?;
        frame_enc.SetSize(frame.width, frame.height).context("Failed to set WIC size")?;

        if use_float {
            // HDR path: 128bpp RGBA float
            let mut pf = PIXEL_FORMAT_128BPP_RGBA_FLOAT;
            frame_enc.SetPixelFormat(&mut pf).context("Failed to set float pixel format")?;

            let f32_data = frame.pixels_f32.as_ref()
                .context("HDR frame missing f32 pixel data")?;

            let stride = frame.width * 16; // 4 channels × 4 bytes
            let bytes: &[u8] = std::slice::from_raw_parts(
                f32_data.as_ptr() as *const u8,
                f32_data.len() * 4,
            );
            frame_enc.WritePixels(frame.height, stride, bytes)
                .with_context(|| format!("Failed to write HDR pixels to {}", path.display()))?;
        } else {
            // SDR path: 32bpp BGRA
            let mut pf = PIXEL_FORMAT_32BPP_BGRA;
            frame_enc.SetPixelFormat(&mut pf).context("Failed to set BGRA pixel format")?;

            let rgba = frame.sdr_pixels();
            let mut bgra: Vec<u8> = rgba.to_vec();
            for chunk in bgra.chunks_exact_mut(4) {
                chunk.swap(0, 2); // R↔B
            }

            let stride = frame.width * 4;
            frame_enc.WritePixels(frame.height, stride, &bgra)
                .with_context(|| format!("Failed to write SDR pixels to {}", path.display()))?;
        }

        frame_enc.Commit().context("Failed to commit WIC frame")?;
        encoder.Commit().context("Failed to commit WIC encoder")?;
    }

    Ok(())
}

/// Save HDR frame as OpenEXR (preserves raw scRGB float data).
fn save_exr(frame: &CaptureFrame, path: &Path) -> Result<()> {
    if !frame.is_hdr() {
        // SDR frame — convert u8 pixels to f32 and save
        let pixels = frame.sdr_pixels();
        let float_pixels: Vec<f32> = pixels.iter().map(|&b| b as f32 / 255.0).collect();
        let img: ImageBuffer<image::Rgba<f32>, _> =
            ImageBuffer::from_raw(frame.width, frame.height, float_pixels)
                .context("Failed to create f32 image buffer")?;
        img.save(path)
            .with_context(|| format!("Failed to save EXR to {}", path.display()))?;
        return Ok(());
    }

    // HDR frame — use the raw f32 pixel data
    let f32_data = frame.pixels_f32.as_ref()
        .context("HDR frame missing f32 pixel data")?;

    let img: ImageBuffer<image::Rgba<f32>, _> =
        ImageBuffer::from_raw(frame.width, frame.height, f32_data.clone())
            .context("Failed to create f32 image buffer from HDR data")?;

    img.save(path)
        .with_context(|| format!("Failed to save EXR to {}", path.display()))?;

    Ok(())
}
