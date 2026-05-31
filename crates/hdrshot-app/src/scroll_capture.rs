//! Region-based scrolling screenshot capture.
//!
//! After the user selects a screen region via the overlay, this module finds
//! the window underneath, programmatically scrolls it, re-captures the region
//! after each scroll, and stitches all frames into a single tall image.

use std::mem;
use std::ptr;
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageW, WM_MOUSEWHEEL, WindowFromPoint,
};

pub struct ScrollResult {
    pub pixels: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub num_scrolls: u32,
}

pub fn do_scroll_capture(
    region_x: i32,
    region_y: i32,
    region_w: u32,
    region_h: u32,
) -> Result<ScrollResult, String> {
    let cx = region_x + region_w as i32 / 2;
    let cy = region_y + region_h as i32 / 2;
    let target = unsafe { WindowFromPoint(POINT { x: cx, y: cy }) };

    if target.is_invalid() {
        return Err("No window found under the selected region".into());
    }

    let mut frames: Vec<Vec<u8>> = Vec::new();
    let mut num_scrolls = 0u32;

    // Small delay before first capture to let any overlay fade
    std::thread::sleep(Duration::from_millis(200));

    let first = capture_screen_rect(region_x, region_y, region_w, region_h)?;
    frames.push(first);

    let max_scrolls = 100;

    for _ in 0..max_scrolls {
        send_scroll_down(target, cx, cy);
        std::thread::sleep(Duration::from_millis(500));

        let frame = capture_screen_rect(region_x, region_y, region_w, region_h)?;
        num_scrolls += 1;

        if frames_identical(&frame, frames.last().unwrap()) {
            break;
        }

        frames.push(frame);
    }

    let stitched = stitch_frames(&frames, region_w, region_h);
    let total_height = stitched.len() / (region_w as usize * 4);

    Ok(ScrollResult {
        pixels: stitched,
        width: region_w,
        height: total_height as u32,
        num_scrolls,
    })
}

/// Capture a screen rectangle using GDI. Returns pixels in RGBA format.
fn capture_screen_rect(x: i32, y: i32, w: u32, h: u32) -> Result<Vec<u8>, String> {
    unsafe {
        let hdc_screen = GetDC(None);
        let hdc_mem = CreateCompatibleDC(Some(hdc_screen));

        let mut hdr = BITMAPINFOHEADER::default();
        hdr.biSize = mem::size_of::<BITMAPINFOHEADER>() as u32;
        hdr.biWidth = w as i32;
        hdr.biHeight = -(h as i32);
        hdr.biPlanes = 1;
        hdr.biBitCount = 32;

        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader = hdr;

        let mut bits: *mut std::ffi::c_void = ptr::null_mut();
        let bmp = CreateDIBSection(Some(hdc_mem), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            .map_err(|e| format!("CreateDIBSection failed: {e}"))?;

        let old = SelectObject(hdc_mem, bmp.into());
        let _ = BitBlt(hdc_mem, 0, 0, w as i32, h as i32, Some(hdc_screen), x, y, SRCCOPY);

        let n = (w * h) as usize;
        let src = std::slice::from_raw_parts(bits as *const u8, n * 4);
        let mut pixels = vec![0u8; n * 4];

        // DIB is BGRA → convert to RGBA for save_png compatibility
        for i in 0..n {
            let s = i * 4;
            pixels[s] = src[s + 2];     // R ← from B position
            pixels[s + 1] = src[s + 1]; // G
            pixels[s + 2] = src[s];     // B ← from R position
            pixels[s + 3] = 255;        // A
        }

        SelectObject(hdc_mem, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(hdc_mem);
        ReleaseDC(None, hdc_screen);

        Ok(pixels)
    }
}

fn send_scroll_down(hwnd: HWND, screen_x: i32, screen_y: i32) {
    let lparam = LPARAM(((screen_y as u16 as u32) << 16 | (screen_x as u16 as u32)) as isize);
    // 3 notches per scroll (moderate speed, good overlap between frames)
    let delta: i16 = -(120 * 3);
    let wparam = WPARAM(((delta as u16 as u32) << 16) as usize);
    unsafe {
        let _ = SendMessageW(hwnd, WM_MOUSEWHEEL, Some(wparam), Some(lparam));
    }
}

fn frames_identical(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let n = a.len();
    if n == 0 {
        return true;
    }
    let step = (n / 5000).max(4) & !3;
    let mut diff: u64 = 0;
    let mut samples = 0u64;
    for i in (0..n).step_by(step) {
        diff += (a[i] as i64 - b[i] as i64).unsigned_abs();
        samples += 1;
    }
    if samples == 0 {
        return true;
    }
    diff / samples < 3
}

fn stitch_frames(frames: &[Vec<u8>], width: u32, height: u32) -> Vec<u8> {
    if frames.len() == 1 {
        return frames[0].clone();
    }

    let mut result = frames[0].clone();

    for i in 1..frames.len() {
        let overlap = find_overlap(&frames[i - 1], &frames[i], width, height);
        let rb = (width * 4) as usize;
        if overlap > 0 && overlap < height {
            let start = overlap as usize * rb;
            if start < frames[i].len() {
                result.extend_from_slice(&frames[i][start..]);
            }
        } else {
            result.extend_from_slice(&frames[i]);
        }
    }

    result
}

/// Find how many rows of `next` overlap with the bottom of `prev`.
///
/// Uses two reference rows from `prev` and searches the full height of `next`
/// to handle both small and large scroll amounts.
fn find_overlap(prev: &[u8], next: &[u8], width: u32, height: u32) -> u32 {
    let rb = (width * 4) as usize;
    let h = height as usize;
    if h < 40 {
        return 0;
    }

    let ref_positions: &[usize] = &[h * 4 / 5, h / 2];

    for &ref_row in ref_positions {
        if (ref_row + 1) * rb > prev.len() {
            continue;
        }
        let ref_data = &prev[ref_row * rb..(ref_row + 1) * rb];

        for row in 0..h {
            if (row + 1) * rb > next.len() {
                break;
            }
            let candidate = &next[row * rb..(row + 1) * rb];

            if !row_similar(ref_data, candidate, rb) {
                continue;
            }

            let overlap_rows = (h - ref_row) + row;
            if overlap_rows == 0 || overlap_rows >= h {
                continue;
            }

            let offsets: &[usize] = &[3, 8, 15, 25, 40];
            let mut verified = 0;
            let mut checked = 0;
            for &off in offsets {
                let Some(vr_prev) = ref_row.checked_sub(off) else { continue };
                let Some(vr_next) = row.checked_sub(off) else { continue };
                if (vr_prev + 1) * rb > prev.len() || (vr_next + 1) * rb > next.len() {
                    continue;
                }
                checked += 1;
                let vp = &prev[vr_prev * rb..(vr_prev + 1) * rb];
                let vn = &next[vr_next * rb..(vr_next + 1) * rb];
                if row_similar(vp, vn, rb) {
                    verified += 1;
                }
            }

            if checked >= 3 && verified >= 3 {
                return overlap_rows as u32;
            }
        }
    }

    0
}

fn row_similar(a: &[u8], b: &[u8], len: usize) -> bool {
    if len == 0 {
        return false;
    }
    let mut diff: u64 = 0;
    let step = (len / 500).max(4) & !3;
    let mut samples = 0u64;
    for i in (0..len).step_by(step) {
        diff += (a[i] as i64 - b[i] as i64).unsigned_abs();
        samples += 1;
    }
    if samples == 0 {
        return false;
    }
    diff / samples < 5
}
