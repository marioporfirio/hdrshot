use serde::{Deserialize, Serialize};

use crate::capture::CaptureFrame;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ToneMapAlgorithm {
    /// Auto — analyzes frame histogram to choose optimal algorithm and exposure
    Auto,
    /// Shoulder — preserves SDR, compresses only true HDR highlights (recommended)
    Shoulder,
    /// ACES Filmic — cinematic look, adjusted for display-referred scRGB
    AcesFilmic,
    /// Hable/Uncharted 2 — deeper blacks, more contrast
    Hable,
    /// Reinhard Extended — simple, good baseline
    ReinhardExtended,
    /// Linear clip — no tone mapping, clamps to SDR (debug only)
    LinearClip,
    /// AgX — scene-referred with strong highlight desaturation (Blender-style)
    AgX,
    /// Lilium BT.2446a — ITU method A for HDR-to-SDR conversion
    Lilium,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToneMapParams {
    pub algorithm: ToneMapAlgorithm,
    /// Exposure adjustment in EV (-3.0 to +3.0)
    pub exposure: f32,
    /// SDR white level in nits. Windows boosts SDR content on HDR displays.
    /// 0 = auto-detect from frame data (recommended).
    /// Typical values: 200-300 nits depending on Windows HDR slider.
    pub sdr_white_nits: f32,
    /// Saturation multiplier (0.0-2.0, default 1.0)
    pub saturation: f32,
}

impl Default for ToneMapParams {
    fn default() -> Self {
        Self {
            algorithm: ToneMapAlgorithm::ReinhardExtended,
            exposure: 0.0,
            sdr_white_nits: 0.0, // auto-detect
            saturation: 1.0,
        }
    }
}

/// Apply tone mapping to an HDR capture frame, producing SDR 8-bit RGBA pixels.
/// Returns None if the frame is already SDR.
///
/// Tries GPU (D3D11 compute shader) first for massive parallelism, falling
/// back to the CPU loop if GPU is unavailable or fails.
pub fn tone_map_frame(frame: &CaptureFrame, params: &ToneMapParams) -> Option<Vec<u8>> {
    let hdr_pixels = frame.pixels_f32.as_ref()?;

    // Determine SDR white level in scRGB units
    let sdr_white = if params.sdr_white_nits > 0.0 {
        params.sdr_white_nits / 80.0
    } else {
        detect_sdr_white(hdr_pixels)
    };

    // Resolve Auto algorithm before anything else
    let (resolved_algorithm, auto_exposure_adj) = if params.algorithm == ToneMapAlgorithm::Auto {
        let (alg, exp_adj) = auto_select_algorithm(hdr_pixels, sdr_white);
        tracing::info!(
            "Auto tone mapping: chose {:?} with exposure adjustment {:+.2} EV",
            alg,
            exp_adj,
        );
        (alg, exp_adj)
    } else {
        (params.algorithm, 0.0)
    };

    let exposure_mul = 2.0f32.powf(params.exposure + auto_exposure_adj);

    // Find peak channel value (raw, before exposure)
    let raw_peak = find_peak_channel(hdr_pixels);

    tracing::info!(
        "Tone mapping: SDR white = {:.0} nits ({:.2} scRGB), peak = {:.2} scRGB, algorithm = {:?}",
        sdr_white * 80.0,
        sdr_white,
        raw_peak,
        resolved_algorithm,
    );

    // ── GPU path ──────────────────────────────────────────────────────────
    // Build resolved params for GPU (Auto must be resolved to a concrete algorithm)
    let resolved_params = if params.algorithm == ToneMapAlgorithm::Auto {
        ToneMapParams {
            algorithm: resolved_algorithm,
            exposure: params.exposure + auto_exposure_adj,
            sdr_white_nits: params.sdr_white_nits,
            saturation: params.saturation,
        }
    } else {
        params.clone()
    };

    let force_cpu = std::env::var("HDRSHOT_FORCE_CPU").is_ok();
    if !force_cpu {
        let start = std::time::Instant::now();
        if let Some(result) = try_gpu_tonemap(
            frame,
            &resolved_params,
            sdr_white,
            raw_peak,
        ) {
            let ms = start.elapsed().as_secs_f64() * 1000.0;
            tracing::info!(
                "GPU tone mapping: {:.1}ms ({}x{} = {} px)",
                ms,
                frame.width,
                frame.height,
                frame.width as u64 * frame.height as u64,
            );
            return Some(result);
        }
    }

    // ── CPU fallback ──────────────────────────────────────────────────────
    let start = std::time::Instant::now();
    let pixel_count = (frame.width * frame.height) as usize;
    let mut output = Vec::with_capacity(pixel_count * 4);

    let peak = raw_peak * exposure_mul;

    for i in (0..hdr_pixels.len()).step_by(4) {
        let r = hdr_pixels[i].max(0.0) * exposure_mul;
        let g = hdr_pixels[i + 1].max(0.0) * exposure_mul;
        let b = hdr_pixels[i + 2].max(0.0) * exposure_mul;
        let a = hdr_pixels[i + 3].clamp(0.0, 1.0);

        // Normalize by SDR white level (0-1 = SDR, >1 = HDR highlights)
        let nr = r / sdr_white;
        let ng = g / sdr_white;
        let nb = b / sdr_white;
        let norm_peak = peak / sdr_white;

        // Tone map
        let (tr, tg, tb) = match resolved_algorithm {
            ToneMapAlgorithm::Shoulder => shoulder_tonemap(nr, ng, nb, norm_peak),
            ToneMapAlgorithm::AcesFilmic => display_aces(nr, ng, nb),
            ToneMapAlgorithm::Hable => display_hable(nr, ng, nb, norm_peak),
            ToneMapAlgorithm::ReinhardExtended => display_reinhard(nr, ng, nb, norm_peak),
            ToneMapAlgorithm::LinearClip => (
                nr.clamp(0.0, 1.0),
                ng.clamp(0.0, 1.0),
                nb.clamp(0.0, 1.0),
            ),
            ToneMapAlgorithm::AgX => display_agx(nr, ng, nb),
            ToneMapAlgorithm::Lilium => display_lilium(nr, ng, nb, norm_peak),
            ToneMapAlgorithm::Auto => unreachable!(), // resolved before pixel loop
        };

        // Saturation
        let (mut fr, mut fg, mut fb) = (tr, tg, tb);
        if (params.saturation - 1.0).abs() > 0.01 {
            let lum = 0.2126 * fr + 0.7152 * fg + 0.0722 * fb;
            fr = (lum + (fr - lum) * params.saturation).max(0.0);
            fg = (lum + (fg - lum) * params.saturation).max(0.0);
            fb = (lum + (fb - lum) * params.saturation).max(0.0);
        }

        // Linear → sRGB OETF
        output.push(linear_to_srgb_u8(fr.clamp(0.0, 1.0)));
        output.push(linear_to_srgb_u8(fg.clamp(0.0, 1.0)));
        output.push(linear_to_srgb_u8(fb.clamp(0.0, 1.0)));
        output.push((a * 255.0) as u8);
    }

    let ms = start.elapsed().as_secs_f64() * 1000.0;
    tracing::info!(
        "CPU tone mapping: {:.1}ms ({}x{} = {} px)",
        ms,
        frame.width,
        frame.height,
        frame.width as u64 * frame.height as u64,
    );

    Some(output)
}

/// Try GPU-accelerated tone mapping. Returns None if GPU is unavailable or fails.
///
/// Prefers zero-copy path (texture already on GPU) when `frame.gpu_texture` is
/// set. Falls back to uploading `pixels_f32` if no GPU texture is available.
fn try_gpu_tonemap(
    frame: &CaptureFrame,
    params: &ToneMapParams,
    sdr_white: f32,
    peak: f32,
) -> Option<Vec<u8>> {
    use super::gpu::with_gpu_mapper;

    with_gpu_mapper(|mapper| {
        // Zero-copy path: texture is already on the GPU tone mapper's device
        if let Some(ref gpu_tex) = frame.gpu_texture {
            tracing::debug!("GPU tone mapping: zero-copy path (texture on GPU)");
            match mapper.tone_map_texture(gpu_tex, frame.width, frame.height, params, sdr_white, peak) {
                Ok(pixels) => return Some(pixels),
                Err(e) => tracing::warn!("GPU zero-copy tone mapping failed: {e}"),
            }
        }

        // Upload path: re-upload f32 pixels to GPU
        if let Some(ref pixels_f32) = frame.pixels_f32 {
            tracing::debug!("GPU tone mapping: upload path (f32 data)");
            match mapper.tone_map_f32(pixels_f32, frame.width, frame.height, params, sdr_white, peak) {
                Ok(pixels) => return Some(pixels),
                Err(e) => tracing::warn!("GPU upload tone mapping failed: {e}"),
            }
        }

        None
    })?
}

/// Analyze frame statistics and choose the best tone mapping algorithm + params.
/// Returns (algorithm, exposure_adjustment) for the given frame.
///
/// Samples every Nth pixel for speed — typically processes ~60k samples on 1440p
/// which is more than enough for reliable histogram analysis.
fn auto_select_algorithm(pixels: &[f32], sdr_white: f32) -> (ToneMapAlgorithm, f32) {
    // Sample every 32nd pixel for speed (still ~60k samples on 1440p)
    let step = 32;
    let sample_count = pixels.len() / (4 * step);
    if sample_count == 0 {
        return (ToneMapAlgorithm::ReinhardExtended, 0.0);
    }

    let mut luminances: Vec<f32> = Vec::with_capacity(sample_count);
    let mut sum_lum: f64 = 0.0;
    let mut sum_lum_sq: f64 = 0.0;
    let mut peak_lum: f32 = 0.0;
    let mut above_sdr_count: usize = 0;
    let mut sum_saturation: f64 = 0.0;

    for i in (0..pixels.len()).step_by(4 * step) {
        let r = pixels[i].max(0.0);
        let g = pixels[i + 1].max(0.0);
        let b = pixels[i + 2].max(0.0);
        let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;

        luminances.push(lum);
        sum_lum += lum as f64;
        sum_lum_sq += (lum as f64) * (lum as f64);

        if lum > peak_lum {
            peak_lum = lum;
        }

        if lum > sdr_white {
            above_sdr_count += 1;
        }

        // Compute saturation as max-min channel difference normalized by luminance
        let max_ch = r.max(g).max(b);
        let min_ch = r.min(g).min(b);
        if max_ch > 0.01 {
            sum_saturation += ((max_ch - min_ch) / max_ch) as f64;
        }
    }

    let n = luminances.len() as f64;
    let avg_lum = (sum_lum / n) as f32;
    let variance = (sum_lum_sq / n) - (sum_lum / n).powi(2);
    let std_dev = (variance.max(0.0).sqrt()) as f32;
    let avg_saturation = (sum_saturation / n) as f32;

    // Find median luminance
    luminances.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap());
    let median_lum = luminances[luminances.len() / 2];

    // Dynamic range ratio (peak to SDR white)
    let dynamic_range = peak_lum / sdr_white.max(0.01);

    // Percentage of pixels above SDR white
    let pct_above_sdr = above_sdr_count as f32 / luminances.len() as f32;

    // Normalized average (relative to SDR white)
    let avg_norm = avg_lum / sdr_white.max(0.01);
    let median_norm = median_lum / sdr_white.max(0.01);

    // Decision logic
    let algorithm = if dynamic_range < 2.0 {
        // Low dynamic range: Shoulder preserves most detail with gentle compression
        ToneMapAlgorithm::Shoulder
    } else if dynamic_range > 10.0 {
        // Very high dynamic range: Lilium ITU standard handles extremes best
        ToneMapAlgorithm::Lilium
    } else if dynamic_range > 6.0 && median_norm < 0.3 {
        // High range, mostly dark scene: Hable gives deeper blacks
        ToneMapAlgorithm::Hable
    } else if dynamic_range > 4.0 && avg_saturation > 0.4 {
        // High range, colorful content: AgX handles highlight desaturation well
        ToneMapAlgorithm::AgX
    } else if pct_above_sdr > 0.3 && std_dev < sdr_white * 0.5 {
        // Even distribution with many HDR pixels: cinematic ACES look
        ToneMapAlgorithm::AcesFilmic
    } else {
        // Medium range, general content: Reinhard Extended is a reliable default
        ToneMapAlgorithm::ReinhardExtended
    };

    // Exposure adjustment: nudge based on average luminance
    let exposure_adj = if avg_norm < 0.2 {
        // Very dark scene: boost exposure
        (0.2 - avg_norm).clamp(0.0, 1.0) * 2.5 // max +0.5 to +1.0 EV
    } else if avg_norm > 0.8 {
        // Very bright scene: reduce exposure
        -((avg_norm - 0.8).clamp(0.0, 1.0) * 2.5) // max -0.5 EV
    } else {
        0.0
    };

    // Clamp to safe range
    let exposure_adj = exposure_adj.clamp(-1.0, 1.0);

    tracing::debug!(
        "Auto analysis: dynamic_range={:.1}, pct_above_sdr={:.1}%, avg_norm={:.2}, median_norm={:.2}, std_dev={:.2}, avg_sat={:.2}",
        dynamic_range,
        pct_above_sdr * 100.0,
        avg_norm,
        median_norm,
        std_dev,
        avg_saturation,
    );

    (algorithm, exposure_adj)
}

/// Detect the SDR white level from the frame data.
///
/// Windows boosts SDR content on HDR displays. The boost level depends on the
/// user's "SDR content brightness" slider. For SDR content, the peak brightness
/// in the frame equals the SDR white level. For HDR content, the 90th percentile
/// of luminance approximates the SDR reference white.
fn detect_sdr_white(pixels: &[f32]) -> f32 {
    // Sample every 16th pixel for speed (still millions of samples on 1440p)
    let step = 16;
    let mut luminances: Vec<f32> = Vec::with_capacity(pixels.len() / (4 * step) + 1);

    for i in (0..pixels.len()).step_by(4 * step) {
        let r = pixels[i].max(0.0);
        let g = pixels[i + 1].max(0.0);
        let b = pixels[i + 2].max(0.0);
        let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        if lum > 0.01 { // skip near-black pixels
            luminances.push(lum);
        }
    }

    if luminances.is_empty() {
        return 2.5; // fallback: 200 nits
    }

    luminances.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap());

    // Use 99th percentile as SDR white estimate
    // For SDR content: this ≈ SDR white (the brightest "normal" pixels)
    // For HDR content: this ≈ SDR range (most pixels are SDR)
    let p99_idx = ((luminances.len() as f32) * 0.99) as usize;
    let p99 = luminances[p99_idx.min(luminances.len() - 1)];

    // Clamp to reasonable range: 100-400 nits (1.25-5.0 scRGB)
    p99.clamp(1.25, 5.0)
}

fn find_peak_channel(pixels: &[f32]) -> f32 {
    let mut peak: f32 = 0.0;
    for i in (0..pixels.len()).step_by(4) {
        let max_ch = pixels[i].max(pixels[i + 1]).max(pixels[i + 2]).max(0.0);
        if max_ch > peak {
            peak = max_ch;
        }
    }
    peak
}

#[inline]
fn linear_to_srgb_u8(x: f32) -> u8 {
    let s = if x <= 0.0031308 {
        x * 12.92
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    };
    (s.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

// =============================================================================
// Shoulder — pass-through SDR, gentle compression on HDR highlights only
// =============================================================================

fn shoulder_tonemap(r: f32, g: f32, b: f32, peak: f32) -> (f32, f32, f32) {
    // After SDR white normalization, SDR content is in [0, 1.0]
    // HDR highlights are in [1.0, peak/sdr_white]
    // Preserve [0, ~0.90] and compress [0.90, peak] → [0.90, 1.0]
    let t = 0.90;
    let max_chan = r.max(g).max(b);

    if max_chan <= t {
        return (r, g, b);
    }

    let compressed = shoulder_compress(max_chan, t, peak);
    let scale = if max_chan > 0.0 { compressed / max_chan } else { 0.0 };

    let mut or = r * scale;
    let mut og = g * scale;
    let mut ob = b * scale;

    // Desaturate highlights gently
    if max_chan > 1.0 {
        let desat_t = ((max_chan - 1.0) / (peak - 1.0).max(0.01)).clamp(0.0, 1.0);
        let desat = desat_t * desat_t * 0.3;
        let gray = 0.2126 * or + 0.7152 * og + 0.0722 * ob;
        or += (gray - or) * desat;
        og += (gray - og) * desat;
        ob += (gray - ob) * desat;
    }

    (or.clamp(0.0, 1.0), og.clamp(0.0, 1.0), ob.clamp(0.0, 1.0))
}

#[inline]
fn shoulder_compress(x: f32, threshold: f32, peak: f32) -> f32 {
    if x <= threshold {
        return x;
    }
    let excess = x - threshold;
    let max_in = (peak - threshold).max(0.001);
    let max_out = 1.0 - threshold;

    let norm = excess / max_in;
    let compressed = 1.0 - 1.0 / (1.0 + norm * 3.0);
    let f_at_one = 1.0 - 1.0 / (1.0 + 3.0);
    let normalized = compressed / f_at_one;

    threshold + normalized * max_out
}

// =============================================================================
// Gamut mapping — desaturate to fit in [0,1] instead of hard clamping
// =============================================================================

#[inline]
fn gamut_map(r: f32, g: f32, b: f32, lum: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    if max <= 1.0 && min >= 0.0 {
        return (r, g, b);
    }
    // Desaturate toward luminance until all channels are in [0, 1]
    let mut t = 1.0f32;
    if max > 1.0 && max > lum {
        t = t.min((1.0 - lum) / (max - lum));
    }
    if min < 0.0 && min < lum {
        t = t.min(lum / (lum - min));
    }
    let t = t.clamp(0.0, 1.0);
    (
        (lum + (r - lum) * t).clamp(0.0, 1.0),
        (lum + (g - lum) * t).clamp(0.0, 1.0),
        (lum + (b - lum) * t).clamp(0.0, 1.0),
    )
}

// =============================================================================
// Display-referred ACES — SDR-preserving via normalization
// =============================================================================

fn display_aces(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    if lum < 1e-6 {
        return (0.0, 0.0, 0.0);
    }

    let aces_one = aces_curve(1.0);
    let lum_aces = (aces_curve(lum) / aces_one).min(1.0);

    let t_low = 0.75;
    let t_high = 1.05;

    let lum_mapped = if lum <= t_low {
        lum
    } else if lum >= t_high {
        lum_aces
    } else {
        let t = (lum - t_low) / (t_high - t_low);
        let blend = t * t * (3.0 - 2.0 * t);
        lum + (lum_aces - lum) * blend
    };

    let scale = lum_mapped / lum;
    gamut_map(r * scale, g * scale, b * scale, lum_mapped)
}

#[inline]
fn aces_curve(x: f32) -> f32 {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    ((x * (a * x + b)) / (x * (c * x + d) + e)).max(0.0)
}

// =============================================================================
// Display-referred Hable
// =============================================================================

fn display_hable(r: f32, g: f32, b: f32, peak: f32) -> (f32, f32, f32) {
    let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    if lum < 1e-6 {
        return (0.0, 0.0, 0.0);
    }

    let w = peak.max(1.5);
    let hable_at_w = hable_partial(w);
    let hable_at_one = hable_partial(1.0);
    let norm = 1.0 / (hable_at_one / hable_at_w);

    let lum_hable = ((hable_partial(lum) / hable_at_w) * norm).min(1.0);

    let t_low = 0.75;
    let t_high = 1.05;

    let lum_mapped = if lum <= t_low {
        lum
    } else if lum >= t_high {
        lum_hable
    } else {
        let t = (lum - t_low) / (t_high - t_low);
        let blend = t * t * (3.0 - 2.0 * t);
        lum + (lum_hable - lum) * blend
    };

    let scale = lum_mapped / lum;
    gamut_map(r * scale, g * scale, b * scale, lum_mapped)
}

#[inline]
fn hable_partial(x: f32) -> f32 {
    let a = 0.15;
    let b = 0.50;
    let c = 0.10;
    let d = 0.20;
    let e = 0.02;
    let f = 0.30;
    ((x * (a * x + c * b) + d * e) / (x * (a * x + b) + d * f)) - e / f
}

// =============================================================================
// Display-referred Reinhard
// =============================================================================

fn display_reinhard(r: f32, g: f32, b: f32, peak: f32) -> (f32, f32, f32) {
    let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    if lum < 1e-6 {
        return (0.0, 0.0, 0.0);
    }

    let max_white = peak.max(1.5);
    let reinhard_at_one = reinhard_ext(1.0, max_white);
    let lum_reinhard = (reinhard_ext(lum, max_white) / reinhard_at_one).min(1.0);

    // Preserve SDR range linearly, blend to Reinhard near SDR white
    let t_low = 0.75;
    let t_high = 1.05;

    let lum_mapped = if lum <= t_low {
        lum
    } else if lum >= t_high {
        lum_reinhard
    } else {
        let t = (lum - t_low) / (t_high - t_low);
        let blend = t * t * (3.0 - 2.0 * t); // smoothstep
        lum + (lum_reinhard - lum) * blend
    };

    let scale = lum_mapped / lum;
    gamut_map(r * scale, g * scale, b * scale, lum_mapped)
}

#[inline]
fn reinhard_ext(x: f32, max_white: f32) -> f32 {
    x * (1.0 + x / (max_white * max_white)) / (1.0 + x)
}

// =============================================================================
// AgX — scene-referred, strong highlight desaturation (Blender-style)
// =============================================================================

fn display_agx(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    if lum < 1e-6 {
        return (0.0, 0.0, 0.0);
    }

    // Apply AgX curve per channel
    let ar = agx_curve(r);
    let ag = agx_curve(g);
    let ab = agx_curve(b);

    // Desaturate highlights toward luminance (blend factor 0.4 in highlights)
    let mapped_lum = agx_curve(lum);
    let highlight_t = ((lum - 1.0) / 2.0).clamp(0.0, 1.0);
    let desat = highlight_t * 0.4;
    let dr = ar + (mapped_lum - ar) * desat;
    let dg = ag + (mapped_lum - ag) * desat;
    let db = ab + (mapped_lum - ab) * desat;

    // SDR preservation: pass-through below threshold, smoothstep blend
    let t_low = 0.75;
    let t_high = 1.05;

    if lum <= t_low {
        return (r, g, b);
    }

    let (mr, mg, mb) = if lum >= t_high {
        (dr, dg, db)
    } else {
        let t = (lum - t_low) / (t_high - t_low);
        let blend = t * t * (3.0 - 2.0 * t);
        (
            r + (dr - r) * blend,
            g + (dg - g) * blend,
            b + (db - b) * blend,
        )
    };

    let out_lum = 0.2126 * mr + 0.7152 * mg + 0.0722 * mb;
    gamut_map(mr, mg, mb, out_lum)
}

/// AgX per-channel curve: log2 encoding → polynomial contrast curve
#[inline]
fn agx_curve(x: f32) -> f32 {
    // Log2 encoding with clamping to safe range
    let clamped = x.clamp(1e-6, 65.0);
    let log_val = clamped.log2();

    // Remap from [-12.47, 4.03] to [0, 1]
    let min_ev = -12.47;
    let max_ev = 4.03;
    let t = (log_val - min_ev) / (max_ev - min_ev);
    let t = t.clamp(0.0, 1.0);

    // 6th order polynomial approximation of AgX base contrast curve
    let t2 = t * t;
    let t3 = t2 * t;
    let t4 = t3 * t;
    let t5 = t4 * t;
    let t6 = t5 * t;

    let result = 15.5 * t6 - 40.14 * t5 + 31.96 * t4 - 6.868 * t3
        + 0.4298 * t2 + 0.1191 * t - 0.00232;

    result.clamp(0.0, 1.0)
}

// =============================================================================
// Lilium BT.2446a — ITU-R BT.2446 Method A for HDR-to-SDR conversion
// =============================================================================

fn display_lilium(r: f32, g: f32, b: f32, peak: f32) -> (f32, f32, f32) {
    // BT.2020 luminance (appropriate for BT.2446)
    let lum = 0.2627 * r + 0.6780 * g + 0.0593 * b;
    if lum < 1e-6 {
        return (0.0, 0.0, 0.0);
    }

    // BT.2446 spline tone mapping on luminance
    let lum_mapped = bt2446_spline(lum, peak);

    // SDR preservation: pass-through below threshold, smoothstep blend
    let t_low = 0.75;
    let t_high = 1.05;

    let final_lum = if lum <= t_low {
        lum
    } else if lum >= t_high {
        lum_mapped
    } else {
        let t = (lum - t_low) / (t_high - t_low);
        let blend = t * t * (3.0 - 2.0 * t);
        lum + (lum_mapped - lum) * blend
    };

    // Scale RGB by luminance ratio
    let scale = final_lum / lum;
    let (sr, sg, sb) = (r * scale, g * scale, b * scale);

    gamut_map(sr, sg, sb, final_lum)
}

/// BT.2446 Method A three-segment spline
///
/// Input: luminance normalized by SDR white (0-1 = SDR, >1 = HDR)
/// peak: peak luminance in SDR-white-normalized units
/// Output: compressed luminance in [0, 1]
#[inline]
fn bt2446_spline(y: f32, peak: f32) -> f32 {
    let max_lum = 1.0f32; // SDR target
    let source_max = peak.max(1.01); // Avoid degenerate case

    // Knot point: transition from linear to compressed
    let ks = 1.5 * max_lum - 0.5;

    // Normalize input by source peak
    let y_norm = (y / source_max).clamp(0.0, 1.0);
    let ks_norm = ks / source_max;

    if y_norm <= ks_norm {
        // Below knot: linear pass-through (scaled to output range)
        y_norm * source_max
    } else {
        // Above knot: hermite-based compression
        let t = (y_norm - ks_norm) / (1.0 - ks_norm);
        // Hermite interpolation from ks to max_lum
        // Using cubic hermite with:
        //   p0 = ks, p1 = max_lum
        //   m0 = 1.0 (matches linear slope), m1 = 0.0 (flattens at top)
        let t2 = t * t;
        let t3 = t2 * t;
        let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
        let h10 = t3 - 2.0 * t2 + t;
        let h01 = -2.0 * t3 + 3.0 * t2;
        // h11 = t3 - t2, but m1=0 so this term vanishes
        let m0 = (1.0 - ks_norm) * source_max; // derivative at knot in output space

        let result = h00 * ks + h10 * m0 * (1.0 - ks_norm) + h01 * max_lum;
        result.clamp(0.0, max_lum).min(1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shoulder_passes_through_sdr() {
        let (r, g, b) = shoulder_tonemap(0.5, 0.3, 0.1, 2.0);
        assert!((r - 0.5).abs() < 0.001, "r={}", r);
        assert!((g - 0.3).abs() < 0.001, "g={}", g);
        assert!((b - 0.1).abs() < 0.001, "b={}", b);
    }

    #[test]
    fn shoulder_compresses_hdr_highlights() {
        let (r, _, _) = shoulder_tonemap(2.0, 0.5, 0.3, 3.0);
        assert!(r <= 1.0, "should be ≤1.0, got {}", r);
        assert!(r > 0.85, "should still be bright, got {}", r);
    }

    #[test]
    fn display_aces_preserves_sdr_white() {
        let (r, g, b) = display_aces(1.0, 1.0, 1.0);
        assert!((r - 1.0).abs() < 0.02, "r={}", r);
        assert!((g - 1.0).abs() < 0.02, "g={}", g);
        assert!((b - 1.0).abs() < 0.02, "b={}", b);
    }

    #[test]
    fn display_hable_preserves_sdr_white() {
        let (r, g, b) = display_hable(1.0, 1.0, 1.0, 3.0);
        assert!((r - 1.0).abs() < 0.02, "r={}", r);
        assert!((g - 1.0).abs() < 0.02, "g={}", g);
        assert!((b - 1.0).abs() < 0.02, "b={}", b);
    }

    #[test]
    fn all_algorithms_clamp() {
        let p = 3.0;
        for (r, g, b) in [(3.0, 2.0, 1.5), (0.5, 0.3, 0.1), (1.0, 1.0, 1.0)] {
            let (or, og, ob) = shoulder_tonemap(r, g, b, p);
            assert!(or <= 1.0 && og <= 1.0 && ob <= 1.0);
            assert!(or >= 0.0 && og >= 0.0 && ob >= 0.0);

            let (or, og, ob) = display_aces(r, g, b);
            assert!(or <= 1.0 && og <= 1.0 && ob <= 1.0);

            let (or, og, ob) = display_hable(r, g, b, p);
            assert!(or <= 1.0 && og <= 1.0 && ob <= 1.0);

            let (or, og, ob) = display_reinhard(r, g, b, p);
            assert!(or <= 1.0 && og <= 1.0 && ob <= 1.0);

            let (or, og, ob) = display_agx(r, g, b);
            assert!(or <= 1.0 && og <= 1.0 && ob <= 1.0, "agx clamp failed: ({},{},{})", or, og, ob);
            assert!(or >= 0.0 && og >= 0.0 && ob >= 0.0, "agx negative: ({},{},{})", or, og, ob);

            let (or, og, ob) = display_lilium(r, g, b, p);
            assert!(or <= 1.0 && og <= 1.0 && ob <= 1.0, "lilium clamp failed: ({},{},{})", or, og, ob);
            assert!(or >= 0.0 && og >= 0.0 && ob >= 0.0, "lilium negative: ({},{},{})", or, og, ob);
        }
    }

    #[test]
    fn srgb_oetf_boundaries() {
        assert_eq!(linear_to_srgb_u8(0.0), 0);
        assert_eq!(linear_to_srgb_u8(1.0), 255);
        let mid = linear_to_srgb_u8(0.5);
        assert!(mid > 180 && mid < 200, "srgb(0.5) = {}", mid);
    }

    #[test]
    fn detect_sdr_white_reasonable() {
        // Simulate SDR content boosted to 2.5 scRGB (200 nits)
        let mut pixels = Vec::new();
        for _ in 0..1000 {
            // Most pixels at various SDR levels (0-2.5 scRGB)
            pixels.extend_from_slice(&[1.5, 1.2, 0.8, 1.0]);
        }
        for _ in 0..100 {
            // Some bright pixels at SDR white
            pixels.extend_from_slice(&[2.5, 2.5, 2.5, 1.0]);
        }
        let result = detect_sdr_white(&pixels);
        assert!(result > 1.5 && result < 3.0, "detected SDR white = {}", result);
    }

    #[test]
    fn agx_preserves_sdr() {
        // SDR content (below 0.75 threshold) should pass through unchanged
        let (r, g, b) = display_agx(0.5, 0.3, 0.1);
        assert!((r - 0.5).abs() < 0.001, "agx sdr r={}", r);
        assert!((g - 0.3).abs() < 0.001, "agx sdr g={}", g);
        assert!((b - 0.1).abs() < 0.001, "agx sdr b={}", b);
    }

    #[test]
    fn agx_compresses_hdr() {
        // HDR content should be compressed to [0,1]
        let (r, g, b) = display_agx(3.0, 2.0, 1.5);
        assert!(r <= 1.0 && r >= 0.0, "agx hdr r={}", r);
        assert!(g <= 1.0 && g >= 0.0, "agx hdr g={}", g);
        assert!(b <= 1.0 && b >= 0.0, "agx hdr b={}", b);
        // Should still be reasonably bright (not crushed to zero)
        assert!(r > 0.3, "agx should preserve brightness, r={}", r);
    }

    #[test]
    fn lilium_preserves_sdr() {
        // SDR content (below 0.75 threshold) should pass through unchanged
        let (r, g, b) = display_lilium(0.5, 0.3, 0.1, 3.0);
        assert!((r - 0.5).abs() < 0.001, "lilium sdr r={}", r);
        assert!((g - 0.3).abs() < 0.001, "lilium sdr g={}", g);
        assert!((b - 0.1).abs() < 0.001, "lilium sdr b={}", b);
    }

    #[test]
    fn lilium_compresses_hdr() {
        // HDR content should be compressed to [0,1]
        let (r, g, b) = display_lilium(3.0, 2.0, 1.5, 4.0);
        assert!(r <= 1.0 && r >= 0.0, "lilium hdr r={}", r);
        assert!(g <= 1.0 && g >= 0.0, "lilium hdr g={}", g);
        assert!(b <= 1.0 && b >= 0.0, "lilium hdr b={}", b);
        // Should still be reasonably bright
        assert!(r > 0.3, "lilium should preserve brightness, r={}", r);
    }

    #[test]
    fn auto_select_chooses_reasonable_algorithm() {
        // Create synthetic HDR data with high dynamic range
        let mut pixels = Vec::new();
        for _ in 0..500 {
            pixels.extend_from_slice(&[0.5, 0.3, 0.2, 1.0]); // SDR content
        }
        for _ in 0..100 {
            pixels.extend_from_slice(&[5.0, 3.0, 2.0, 1.0]); // HDR highlights
        }
        let (alg, _exp) = auto_select_algorithm(&pixels, 2.5);
        assert!(alg != ToneMapAlgorithm::LinearClip, "should not choose LinearClip");
        assert!(alg != ToneMapAlgorithm::Auto, "should not choose Auto");
    }

    #[test]
    fn auto_select_low_dynamic_range_chooses_shoulder() {
        // All pixels within SDR range — low DR should pick Shoulder
        let mut pixels = Vec::new();
        for _ in 0..1000 {
            pixels.extend_from_slice(&[1.0, 0.8, 0.6, 1.0]);
        }
        // Peak is only 1.0, sdr_white is 2.5, so dynamic_range = 1.0/2.5 < 2.0
        let (alg, _) = auto_select_algorithm(&pixels, 2.5);
        assert_eq!(alg, ToneMapAlgorithm::Shoulder);
    }

    #[test]
    fn auto_select_very_high_range_chooses_lilium() {
        // Very bright highlights (peak >> 10x SDR white)
        let mut pixels = Vec::new();
        for _ in 0..900 {
            pixels.extend_from_slice(&[1.0, 0.8, 0.6, 1.0]); // SDR
        }
        for _ in 0..100 {
            pixels.extend_from_slice(&[30.0, 25.0, 20.0, 1.0]); // Extreme HDR
        }
        let (alg, _) = auto_select_algorithm(&pixels, 2.5);
        assert_eq!(alg, ToneMapAlgorithm::Lilium);
    }

    #[test]
    fn auto_select_exposure_adjustment_bounded() {
        // Verify exposure stays within [-1.0, 1.0]
        let mut pixels = Vec::new();
        // Very dark scene
        for _ in 0..1000 {
            pixels.extend_from_slice(&[0.01, 0.01, 0.01, 1.0]);
        }
        let (_, exp) = auto_select_algorithm(&pixels, 2.5);
        assert!(exp >= -1.0 && exp <= 1.0, "exposure out of range: {}", exp);

        // Very bright scene
        let mut pixels = Vec::new();
        for _ in 0..1000 {
            pixels.extend_from_slice(&[4.0, 3.5, 3.0, 1.0]);
        }
        let (_, exp) = auto_select_algorithm(&pixels, 2.5);
        assert!(exp >= -1.0 && exp <= 1.0, "exposure out of range: {}", exp);
    }
}
