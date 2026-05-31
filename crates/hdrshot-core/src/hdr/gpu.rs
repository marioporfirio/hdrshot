//! GPU-accelerated tone mapping using D3D11 compute shaders.
//!
//! Replaces the CPU per-pixel tone mapping loop with a massively parallel
//! compute shader dispatch. On a typical GPU this is 10-50x faster than
//! the CPU path for 1440p+ captures.

use std::sync::{Mutex, OnceLock};

use anyhow::{bail, Context, Result};
use windows::core::PCSTR;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::hdr::{ToneMapAlgorithm, ToneMapParams};

const THREAD_GROUP_X: u32 = 16;
const THREAD_GROUP_Y: u32 = 16;

// ---------------------------------------------------------------------------
// HLSL compute shader — all 5 tone mapping algorithms in one dispatch
// ---------------------------------------------------------------------------

const TONEMAP_HLSL: &str = r"
// HDRShot GPU tone mapping compute shader
// Input:  HDR scRGB texture (float4 SRV — works with R16G16B16A16_Float or R32G32B32A32_Float)
// Output: SDR sRGB texture  (R8G8B8A8_UNorm UAV)

cbuffer ToneMapCB : register(b0)
{
    uint   g_Algorithm;    // 0=Shoulder 1=ACES 2=Hable 3=Reinhard 4=LinearClip 5=AgX 6=Lilium
    float  g_ExposureMul;  // 2^exposure
    float  g_SdrWhite;     // SDR white in scRGB units (nits / 80)
    float  g_Peak;         // Peak channel value scRGB (after exposure)
    float  g_Saturation;   // 1.0 = neutral
    uint   g_Width;
    uint   g_Height;
    uint   g_Pad;
};

Texture2D<float4>   InputHDR  : register(t0);
RWTexture2D<float4> OutputSDR : register(u0);

// ==========================================================================
// sRGB OETF
// ==========================================================================

float linear_to_srgb(float x)
{
    x = saturate(x);
    return (x <= 0.0031308) ? (x * 12.92) : (1.055 * pow(x, 1.0 / 2.4) - 0.055);
}

// ==========================================================================
// Gamut mapping: desaturate toward luminance to fit [0,1]
// ==========================================================================

float3 gamut_map(float3 rgb, float lum)
{
    float mx = max(rgb.r, max(rgb.g, rgb.b));
    float mn = min(rgb.r, min(rgb.g, rgb.b));

    if (mx <= 1.0 && mn >= 0.0)
        return rgb;

    float t = 1.0;
    if (mx > 1.0 && mx > lum)
        t = min(t, (1.0 - lum) / (mx - lum));
    if (mn < 0.0 && mn < lum)
        t = min(t, lum / (lum - mn));
    t = saturate(t);

    return saturate(float3(
        lum + (rgb.r - lum) * t,
        lum + (rgb.g - lum) * t,
        lum + (rgb.b - lum) * t
    ));
}

// ==========================================================================
// SDR preservation: linear pass-through below threshold, smoothstep blend
// ==========================================================================

float sdr_preserve(float lum, float mapped_lum)
{
    const float t_low  = 0.75;
    const float t_high = 1.05;

    if (lum <= t_low)  return lum;
    if (lum >= t_high) return mapped_lum;

    float t     = (lum - t_low) / (t_high - t_low);
    float blend = t * t * (3.0 - 2.0 * t);
    return lerp(lum, mapped_lum, blend);
}

// ==========================================================================
// 0 - Shoulder: per-channel SDR pass-through, gentle highlight compression
// ==========================================================================

float shoulder_compress(float x, float threshold, float peak_v)
{
    if (x <= threshold) return x;
    float excess   = x - threshold;
    float max_in   = max(peak_v - threshold, 0.001);
    float max_out  = 1.0 - threshold;
    float nv       = excess / max_in;
    float comp     = 1.0 - 1.0 / (1.0 + nv * 3.0);
    float f_at_one = 0.75;  // 1 - 1/(1+3)
    return threshold + (comp / f_at_one) * max_out;
}

float3 shoulder_tonemap(float3 rgb, float peak_v)
{
    const float thr = 0.90;
    float mc = max(rgb.r, max(rgb.g, rgb.b));

    if (mc <= thr)
        return rgb;

    float comp  = shoulder_compress(mc, thr, peak_v);
    float scale = (mc > 0.0) ? (comp / mc) : 0.0;
    float3 res  = rgb * scale;

    if (mc > 1.0)
    {
        float dt   = saturate((mc - 1.0) / max(peak_v - 1.0, 0.01));
        float damt = dt * dt * 0.3;
        float gray = dot(res, float3(0.2126, 0.7152, 0.0722));
        res = lerp(res, float3(gray, gray, gray), damt);
    }

    return saturate(res);
}

// ==========================================================================
// 1 - ACES Filmic (display-referred, SDR-preserving)
// ==========================================================================

float aces_curve(float x)
{
    return max((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), 0.0);
}

float3 display_aces(float3 rgb)
{
    float lum = dot(rgb, float3(0.2126, 0.7152, 0.0722));
    if (lum < 1e-6) return float3(0, 0, 0);

    float aces_one  = aces_curve(1.0);
    float lum_aces  = min(aces_curve(lum) / aces_one, 1.0);
    float lum_out   = sdr_preserve(lum, lum_aces);

    return gamut_map(rgb * (lum_out / lum), lum_out);
}

// ==========================================================================
// 2 - Hable / Uncharted 2 (display-referred, SDR-preserving)
// ==========================================================================

float hable_partial(float x)
{
    float A = 0.15, B = 0.50, C = 0.10, D = 0.20, E = 0.02, F = 0.30;
    return ((x * (A * x + C * B) + D * E) / (x * (A * x + B) + D * F)) - E / F;
}

float3 display_hable(float3 rgb, float peak_v)
{
    float lum = dot(rgb, float3(0.2126, 0.7152, 0.0722));
    if (lum < 1e-6) return float3(0, 0, 0);

    float w          = max(peak_v, 1.5);
    float hable_w    = hable_partial(w);
    float hable_one  = hable_partial(1.0);
    float norm_v     = 1.0 / (hable_one / hable_w);
    float lum_hable  = min((hable_partial(lum) / hable_w) * norm_v, 1.0);
    float lum_out    = sdr_preserve(lum, lum_hable);

    return gamut_map(rgb * (lum_out / lum), lum_out);
}

// ==========================================================================
// 3 - Reinhard Extended (display-referred, SDR-preserving)
// ==========================================================================

float reinhard_ext(float x, float max_white)
{
    return x * (1.0 + x / (max_white * max_white)) / (1.0 + x);
}

float3 display_reinhard(float3 rgb, float peak_v)
{
    float lum = dot(rgb, float3(0.2126, 0.7152, 0.0722));
    if (lum < 1e-6) return float3(0, 0, 0);

    float mw           = max(peak_v, 1.5);
    float reinhard_one = reinhard_ext(1.0, mw);
    float lum_rein     = min(reinhard_ext(lum, mw) / reinhard_one, 1.0);
    float lum_out      = sdr_preserve(lum, lum_rein);

    return gamut_map(rgb * (lum_out / lum), lum_out);
}

// ==========================================================================
// 5 - AgX: scene-referred, strong highlight desaturation (Blender-style)
// ==========================================================================

float agx_curve(float x)
{
    // Log2 encoding with clamping to safe range
    float clamped = clamp(x, 1e-6, 65.0);
    float log_val = log2(clamped);

    // Remap from [-12.47, 4.03] to [0, 1]
    float t = (log_val - (-12.47)) / (4.03 - (-12.47));
    t = saturate(t);

    // 6th order polynomial approximation of AgX base contrast curve
    float t2 = t * t;
    float t3 = t2 * t;
    float t4 = t3 * t;
    float t5 = t4 * t;
    float t6 = t5 * t;

    float result = 15.5 * t6 - 40.14 * t5 + 31.96 * t4 - 6.868 * t3
        + 0.4298 * t2 + 0.1191 * t - 0.00232;

    return saturate(result);
}

float3 display_agx(float3 rgb)
{
    float lum = dot(rgb, float3(0.2126, 0.7152, 0.0722));
    if (lum < 1e-6) return float3(0, 0, 0);

    // Apply AgX curve per channel
    float ar = agx_curve(rgb.r);
    float ag = agx_curve(rgb.g);
    float ab = agx_curve(rgb.b);

    // Desaturate highlights toward luminance (blend factor 0.4 in highlights)
    float mapped_lum = agx_curve(lum);
    float highlight_t = saturate((lum - 1.0) / 2.0);
    float desat = highlight_t * 0.4;
    float dr = ar + (mapped_lum - ar) * desat;
    float dg = ag + (mapped_lum - ag) * desat;
    float db = ab + (mapped_lum - ab) * desat;

    // SDR preservation
    const float t_low  = 0.75;
    const float t_high = 1.05;

    if (lum <= t_low) return rgb;

    float3 mapped;
    if (lum >= t_high)
    {
        mapped = float3(dr, dg, db);
    }
    else
    {
        float t     = (lum - t_low) / (t_high - t_low);
        float blend = t * t * (3.0 - 2.0 * t);
        mapped = float3(
            rgb.r + (dr - rgb.r) * blend,
            rgb.g + (dg - rgb.g) * blend,
            rgb.b + (db - rgb.b) * blend
        );
    }

    float out_lum = dot(mapped, float3(0.2126, 0.7152, 0.0722));
    return gamut_map(mapped, out_lum);
}

// ==========================================================================
// 6 - Lilium BT.2446a: ITU-R BT.2446 Method A for HDR-to-SDR
// ==========================================================================

float bt2446_spline(float y, float peak_v)
{
    float max_lum    = 1.0;
    float source_max = max(peak_v, 1.01);

    // Knot point
    float ks = 1.5 * max_lum - 0.5;

    // Normalize input by source peak
    float y_norm  = saturate(y / source_max);
    float ks_norm = ks / source_max;

    if (y_norm <= ks_norm)
    {
        return y_norm * source_max;
    }
    else
    {
        float t  = (y_norm - ks_norm) / (1.0 - ks_norm);
        float t2 = t * t;
        float t3 = t2 * t;
        float h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
        float h10 = t3 - 2.0 * t2 + t;
        float h01 = -2.0 * t3 + 3.0 * t2;
        float m0  = (1.0 - ks_norm) * source_max;

        float result = h00 * ks + h10 * m0 * (1.0 - ks_norm) + h01 * max_lum;
        return saturate(result);
    }
}

float3 display_lilium(float3 rgb, float peak_v)
{
    // BT.2020 luminance
    float lum = dot(rgb, float3(0.2627, 0.6780, 0.0593));
    if (lum < 1e-6) return float3(0, 0, 0);

    // BT.2446 spline on luminance
    float lum_mapped = bt2446_spline(lum, peak_v);

    // SDR preservation
    float final_lum = sdr_preserve(lum, lum_mapped);

    // Scale RGB by luminance ratio
    float scale = final_lum / lum;
    float3 scaled = rgb * scale;

    return gamut_map(scaled, final_lum);
}

// ==========================================================================
// Main entry point
// ==========================================================================

[numthreads(16, 16, 1)]
void CSMain(uint3 dtid : SV_DispatchThreadID)
{
    if (dtid.x >= g_Width || dtid.y >= g_Height)
        return;

    float4 hdr = InputHDR[dtid.xy];

    // Clamp negatives, apply exposure
    float3 rgb   = max(hdr.rgb, 0.0) * g_ExposureMul;
    float  alpha = saturate(hdr.a);

    // Normalize by SDR white level (0-1 = SDR, >1 = HDR)
    float3 n  = rgb / g_SdrWhite;
    float  np = g_Peak / g_SdrWhite;

    // Tone map
    float3 mapped;
    switch (g_Algorithm)
    {
        case 0:  mapped = shoulder_tonemap(n, np);    break;
        case 1:  mapped = display_aces(n);            break;
        case 2:  mapped = display_hable(n, np);       break;
        case 3:  mapped = display_reinhard(n, np);    break;
        case 5:  mapped = display_agx(n);             break;
        case 6:  mapped = display_lilium(n, np);      break;
        default: mapped = saturate(n);                break;
    }

    // Saturation
    if (abs(g_Saturation - 1.0) > 0.01)
    {
        float lum = dot(mapped, float3(0.2126, 0.7152, 0.0722));
        mapped = max(float3(
            lum + (mapped.r - lum) * g_Saturation,
            lum + (mapped.g - lum) * g_Saturation,
            lum + (mapped.b - lum) * g_Saturation
        ), 0.0);
    }

    // Linear -> sRGB
    float3 srgb = float3(
        linear_to_srgb(mapped.r),
        linear_to_srgb(mapped.g),
        linear_to_srgb(mapped.b)
    );

    OutputSDR[dtid.xy] = float4(srgb, alpha);
}
";

// ---------------------------------------------------------------------------
// Constant buffer layout — MUST match HLSL cbuffer ToneMapCB exactly
// ---------------------------------------------------------------------------

#[repr(C)]
struct ToneMapConstants {
    algorithm: u32,
    exposure_mul: f32,
    sdr_white: f32,
    peak: f32,
    saturation: f32,
    width: u32,
    height: u32,
    _pad: u32,
}

// ---------------------------------------------------------------------------
// GpuToneMapper — owns a D3D11 device, compiled compute shader, and CB
// ---------------------------------------------------------------------------

/// GPU-accelerated tone mapper using D3D11 compute shaders.
///
/// Create once and reuse across captures. The D3D11 device context is
/// **not** thread-safe — wrap in a `Mutex` if shared across threads.
pub struct GpuToneMapper {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    shader: ID3D11ComputeShader,
    cb: ID3D11Buffer,
}

impl GpuToneMapper {
    /// The D3D11 device used by this tone mapper. Thread-safe (COM free-threaded).
    pub fn device(&self) -> &ID3D11Device {
        &self.device
    }

    /// Initialize the GPU tone mapper. Creates a D3D11 device, compiles the
    /// HLSL compute shader, and allocates the constant buffer.
    pub fn new() -> Result<Self> {
        let (device, context) = create_device()?;
        let shader = compile_shader(&device)?;
        let cb = create_constant_buffer(&device)?;

        tracing::info!("GPU tone mapper initialized (D3D11 compute)");
        Ok(Self { device, context, shader, cb })
    }

    /// Tone map from CPU f32 pixel data (scRGB RGBA, 4 floats per pixel).
    ///
    /// Uploads to GPU as R32G32B32A32_FLOAT, runs the compute shader,
    /// and reads back SDR u8 RGBA pixels.
    pub fn tone_map_f32(
        &self,
        pixels_f32: &[f32],
        width: u32,
        height: u32,
        params: &ToneMapParams,
        sdr_white: f32,
        peak: f32,
    ) -> Result<Vec<u8>> {
        let input_tex = self.create_texture_from_f32(pixels_f32, width, height)?;
        let srv = self.create_srv(&input_tex, DXGI_FORMAT_R32G32B32A32_FLOAT)?;
        self.dispatch_and_readback(&srv, width, height, params, sdr_white, peak)
    }

    /// Tone map from a D3D11 texture already on this device (R16G16B16A16_FLOAT).
    ///
    /// The texture does NOT need `D3D11_BIND_SHADER_RESOURCE` — we copy it
    /// to an SRV-bindable texture internally.
    pub fn tone_map_texture(
        &self,
        texture: &ID3D11Texture2D,
        width: u32,
        height: u32,
        params: &ToneMapParams,
        sdr_white: f32,
        peak: f32,
    ) -> Result<Vec<u8>> {
        let srv_tex = self.create_srv_copy(texture, width, height)?;
        let srv = self.create_srv(&srv_tex, DXGI_FORMAT_R16G16B16A16_FLOAT)?;
        self.dispatch_and_readback(&srv, width, height, params, sdr_white, peak)
    }

    // -- internal pipeline ----------------------------------------------------

    fn dispatch_and_readback(
        &self,
        srv: &ID3D11ShaderResourceView,
        width: u32,
        height: u32,
        params: &ToneMapParams,
        sdr_white: f32,
        peak: f32,
    ) -> Result<Vec<u8>> {
        let exposure_mul = 2.0f32.powf(params.exposure);

        // Output texture + UAV
        let output_tex = self.create_output_texture(width, height)?;
        let uav = self.create_uav(&output_tex)?;

        // Update constant buffer
        let constants = ToneMapConstants {
            algorithm: algorithm_to_u32(params.algorithm),
            exposure_mul,
            sdr_white,
            peak: peak * exposure_mul,
            saturation: params.saturation,
            width,
            height,
            _pad: 0,
        };
        self.update_cb(&constants)?;

        // Dispatch compute shader
        unsafe {
            self.context.CSSetShader(Some(&self.shader), None);
            self.context
                .CSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            self.context
                .CSSetShaderResources(0, Some(&[Some(srv.clone())]));

            let uavs = [Some(uav.clone())];
            self.context.CSSetUnorderedAccessViews(
                0,
                1,
                Some(uavs.as_ptr()),
                None,
            );

            let gx = (width + THREAD_GROUP_X - 1) / THREAD_GROUP_X;
            let gy = (height + THREAD_GROUP_Y - 1) / THREAD_GROUP_Y;
            self.context.Dispatch(gx, gy, 1);

            // Unbind
            let no_srv: [Option<ID3D11ShaderResourceView>; 1] = [None];
            let no_uav: [Option<ID3D11UnorderedAccessView>; 1] = [None];
            self.context.CSSetShaderResources(0, Some(&no_srv));
            self.context
                .CSSetUnorderedAccessViews(0, 1, Some(no_uav.as_ptr()), None);
        }

        // Read back output pixels
        self.readback_rgba(&output_tex, width, height)
    }

    // -- texture helpers ------------------------------------------------------

    /// Upload f32 RGBA pixel data as a R32G32B32A32_FLOAT texture.
    fn create_texture_from_f32(
        &self,
        pixels: &[f32],
        width: u32,
        height: u32,
    ) -> Result<ID3D11Texture2D> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: Default::default(),
        };

        let init_data = D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr() as *const _,
            SysMemPitch: width * 4 * 4, // 4 channels * 4 bytes/float
            SysMemSlicePitch: 0,
        };

        let mut tex: Option<ID3D11Texture2D> = None;
        unsafe {
            self.device
                .CreateTexture2D(&desc, Some(&init_data), Some(&mut tex))
                .context("Failed to create input texture from f32 data")?;
        }
        tex.context("Input texture is None")
    }

    /// Copy a texture (possibly without SRV binding) to a new SRV-bindable one.
    fn create_srv_copy(
        &self,
        source: &ID3D11Texture2D,
        width: u32,
        height: u32,
    ) -> Result<ID3D11Texture2D> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: Default::default(),
        };

        let mut tex: Option<ID3D11Texture2D> = None;
        unsafe {
            self.device
                .CreateTexture2D(&desc, None, Some(&mut tex))
                .context("Failed to create SRV-copy texture")?;
        }
        let tex = tex.context("SRV-copy texture is None")?;

        unsafe { self.context.CopyResource(&tex, source) };
        Ok(tex)
    }

    /// Create the output R8G8B8A8_UNORM texture with UAV access.
    fn create_output_texture(&self, width: u32, height: u32) -> Result<ID3D11Texture2D> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_UNORDERED_ACCESS.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: Default::default(),
        };

        let mut tex: Option<ID3D11Texture2D> = None;
        unsafe {
            self.device
                .CreateTexture2D(&desc, None, Some(&mut tex))
                .context("Failed to create output texture")?;
        }
        tex.context("Output texture is None")
    }

    // -- view helpers ---------------------------------------------------------

    fn create_srv(
        &self,
        texture: &ID3D11Texture2D,
        format: DXGI_FORMAT,
    ) -> Result<ID3D11ShaderResourceView> {
        let desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: format,
            ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_SRV {
                    MostDetailedMip: 0,
                    MipLevels: 1,
                },
            },
        };

        let mut srv: Option<ID3D11ShaderResourceView> = None;
        unsafe {
            self.device
                .CreateShaderResourceView(texture, Some(&desc), Some(&mut srv))
                .context("Failed to create SRV")?;
        }
        srv.context("SRV is None")
    }

    fn create_uav(
        &self,
        texture: &ID3D11Texture2D,
    ) -> Result<ID3D11UnorderedAccessView> {
        let desc = D3D11_UNORDERED_ACCESS_VIEW_DESC {
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            ViewDimension: D3D11_UAV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_UNORDERED_ACCESS_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_UAV { MipSlice: 0 },
            },
        };

        let mut uav: Option<ID3D11UnorderedAccessView> = None;
        unsafe {
            self.device
                .CreateUnorderedAccessView(texture, Some(&desc), Some(&mut uav))
                .context("Failed to create UAV")?;
        }
        uav.context("UAV is None")
    }

    // -- constant buffer ------------------------------------------------------

    fn update_cb(&self, constants: &ToneMapConstants) -> Result<()> {
        unsafe {
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(&self.cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))
                .context("Failed to map constant buffer")?;

            std::ptr::copy_nonoverlapping(
                constants as *const ToneMapConstants as *const u8,
                mapped.pData as *mut u8,
                std::mem::size_of::<ToneMapConstants>(),
            );

            self.context.Unmap(&self.cb, 0);
        }
        Ok(())
    }

    // -- readback -------------------------------------------------------------

    fn readback_rgba(
        &self,
        texture: &ID3D11Texture2D,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>> {
        // Staging texture for CPU readback
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: Default::default(),
        };

        let mut staging: Option<ID3D11Texture2D> = None;
        unsafe {
            self.device
                .CreateTexture2D(&staging_desc, None, Some(&mut staging))
                .context("Failed to create staging texture for readback")?;
        }
        let staging = staging.context("Staging texture is None")?;

        unsafe { self.context.CopyResource(&staging, texture) };

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .context("Failed to map staging texture")?;
        }

        let row_pitch = mapped.RowPitch as usize;
        let row_bytes = (width * 4) as usize;
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);

        unsafe {
            let src = mapped.pData as *const u8;
            for row in 0..height as usize {
                let row_start = src.add(row * row_pitch);
                let row_data = std::slice::from_raw_parts(row_start, row_bytes);
                pixels.extend_from_slice(row_data);
            }
            self.context.Unmap(&staging, 0);
        }

        Ok(pixels)
    }
}

// ---------------------------------------------------------------------------
// Singleton: lazy-init GpuToneMapper, shared across captures
// ---------------------------------------------------------------------------

/// Global singleton. `OnceLock` for one-time init, `Mutex` because
/// `ID3D11DeviceContext` is not thread-safe.
static GPU_MAPPER: OnceLock<Mutex<Option<GpuToneMapper>>> = OnceLock::new();

fn init_gpu_mapper() -> &'static Mutex<Option<GpuToneMapper>> {
    GPU_MAPPER.get_or_init(|| {
        Mutex::new(match GpuToneMapper::new() {
            Ok(m) => {
                tracing::info!("GPU tone mapper ready (D3D11 compute)");
                Some(m)
            }
            Err(e) => {
                tracing::warn!("GPU tone mapper unavailable, will use CPU: {e}");
                None
            }
        })
    })
}

/// Get a clone of the shared D3D11 device used by the GPU tone mapper.
///
/// Initialises the GpuToneMapper on first call. Returns `None` if GPU
/// is unavailable. The device is thread-safe (free-threaded COM object).
pub fn gpu_device() -> Option<ID3D11Device> {
    let mutex = init_gpu_mapper();
    let guard = mutex.lock().ok()?;
    guard.as_ref().map(|m| m.device.clone())
}

/// Run a closure with the shared GpuToneMapper locked.
pub fn with_gpu_mapper<F, R>(f: F) -> Option<R>
where
    F: FnOnce(&GpuToneMapper) -> R,
{
    let mutex = init_gpu_mapper();
    let guard = mutex.lock().ok()?;
    let mapper = guard.as_ref()?;
    Some(f(mapper))
}

// ---------------------------------------------------------------------------
// Module-level helpers
// ---------------------------------------------------------------------------

fn create_device() -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let mut device = None;
    let mut context = None;
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            7, // SDK version
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .context("Failed to create D3D11 device for GPU tone mapping")?;
    }
    Ok((
        device.context("D3D11 device is None")?,
        context.context("D3D11 context is None")?,
    ))
}

fn compile_shader(device: &ID3D11Device) -> Result<ID3D11ComputeShader> {
    let source = TONEMAP_HLSL.as_bytes();
    let mut code: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;

    let result = unsafe {
        D3DCompile(
            source.as_ptr() as *const _,
            source.len(),
            None,                             // pSourceName
            None,                             // pDefines
            None,                             // pInclude
            PCSTR(b"CSMain\0".as_ptr()),      // entry point
            PCSTR(b"cs_5_0\0".as_ptr()),      // target profile
            0,                                // Flags1
            0,                                // Flags2
            &mut code,
            Some(&mut errors),
        )
    };

    if let Err(e) = result {
        let msg = errors
            .as_ref()
            .map(|blob| unsafe {
                let ptr = blob.GetBufferPointer() as *const u8;
                let len = blob.GetBufferSize();
                String::from_utf8_lossy(std::slice::from_raw_parts(ptr, len)).to_string()
            })
            .unwrap_or_else(|| "unknown".into());
        bail!("HLSL compilation failed: {msg} ({e})");
    }

    let code = code.context("D3DCompile produced no bytecode")?;

    let bytecode = unsafe {
        let ptr = code.GetBufferPointer() as *const u8;
        let len = code.GetBufferSize();
        std::slice::from_raw_parts(ptr, len)
    };

    let mut shader: Option<ID3D11ComputeShader> = None;
    unsafe {
        device
            .CreateComputeShader(bytecode, None, Some(&mut shader))
            .context("Failed to create ID3D11ComputeShader")?;
    }

    shader.context("Compute shader is None")
}

fn create_constant_buffer(device: &ID3D11Device) -> Result<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: std::mem::size_of::<ToneMapConstants>() as u32,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: Default::default(),
        StructureByteStride: 0,
    };

    let mut buf: Option<ID3D11Buffer> = None;
    unsafe {
        device
            .CreateBuffer(&desc, None, Some(&mut buf))
            .context("Failed to create constant buffer")?;
    }
    buf.context("Constant buffer is None")
}

fn algorithm_to_u32(alg: ToneMapAlgorithm) -> u32 {
    match alg {
        ToneMapAlgorithm::Auto => unreachable!(), // resolved before GPU dispatch
        ToneMapAlgorithm::Shoulder => 0,
        ToneMapAlgorithm::AcesFilmic => 1,
        ToneMapAlgorithm::Hable => 2,
        ToneMapAlgorithm::ReinhardExtended => 3,
        ToneMapAlgorithm::LinearClip => 4,
        ToneMapAlgorithm::AgX => 5,
        ToneMapAlgorithm::Lilium => 6,
    }
}
