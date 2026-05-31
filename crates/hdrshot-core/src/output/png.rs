use anyhow::{Context, Result};
use image::{ImageBuffer, Rgba};
use std::path::Path;

use crate::capture::CaptureFrame;
use crate::hdr::{ToneMapParams, tone_map_frame};

pub fn save_png(frame: &CaptureFrame, path: &Path, params: Option<&ToneMapParams>) -> Result<()> {
    let pixels = if frame.is_hdr() {
        let params = params.cloned().unwrap_or_default();
        tone_map_frame(frame, &params)
            .context("Failed to tone map HDR frame")?
    } else {
        frame.sdr_pixels().to_vec()
    };

    let img: ImageBuffer<Rgba<u8>, _> =
        ImageBuffer::from_raw(frame.width, frame.height, pixels)
            .context("Failed to create image buffer from capture data")?;

    img.save(path)
        .with_context(|| format!("Failed to save PNG to {}", path.display()))?;

    Ok(())
}
