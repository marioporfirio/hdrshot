//! Native Win32 region selection overlay.
//!
//! Displays a full-screen popup window covering the entire virtual desktop
//! with a captured screenshot bitmap. The user selects a rectangular region
//! with mouse or keyboard, then the selection coordinates are returned.
//! Blocks the calling thread until selection is complete or cancelled.

use std::mem;
use std::ptr;

use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Coordinates of the selected region, relative to the overlay window origin.
#[derive(Debug, Clone)]
pub struct RegionSelection {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Internal state attached to the overlay window via GWLP_USERDATA.
struct OverlayState {
    bmp_normal: HBITMAP,
    bmp_dimmed: HBITMAP,
    width: i32,
    height: i32,

    // Current cursor position (mouse or keyboard-driven)
    cursor_x: i32,
    cursor_y: i32,

    // Selection state
    dragging: bool,
    sel_sx: i32,
    sel_sy: i32,
    sel_ex: i32,
    sel_ey: i32,

    // Magnifier zoom level (2..16)
    mag_zoom: i32,
    // Crosshair line thickness
    cross_thick: i32,
    // Magnifier shape: false = square, true = circle
    mag_circle: bool,

    // Result — set before closing the window
    result: Option<RegionSelection>,
}

impl OverlayState {
    fn sel_rect(&self) -> (i32, i32, i32, i32) {
        let x = self.sel_sx.min(self.sel_ex);
        let y = self.sel_sy.min(self.sel_ey);
        let w = (self.sel_ex - self.sel_sx).abs();
        let h = (self.sel_ey - self.sel_sy).abs();
        (x, y, w, h)
    }

    fn has_sel(&self) -> bool {
        if !self.dragging {
            return false;
        }
        let (_, _, w, h) = self.sel_rect();
        w > 0 || h > 0
    }
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Show the region overlay and block until the user selects a region or cancels.
///
/// - `rgba`: RGBA pixel data for the virtual desktop screenshot
/// - `width`, `height`: dimensions of the screenshot
/// - `virt_x`, `virt_y`: top-left corner of the virtual desktop in screen coords
/// - `cross_thick`: thickness of the crosshair guide lines
///
/// Returns `Some(RegionSelection)` on success, `None` if cancelled.
pub fn show_region_overlay(
    rgba: &[u8],
    width: u32,
    height: u32,
    virt_x: i32,
    virt_y: i32,
    cross_thick: f32,
    mag_circle: bool,
) -> Option<RegionSelection> {
    unsafe { run_overlay(rgba, width, height, virt_x, virt_y, cross_thick, mag_circle) }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Encode a Rust string as a null-terminated wide (UTF-16) string.
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Recover the OverlayState pointer stored in GWLP_USERDATA.
unsafe fn get_state(hwnd: HWND) -> *mut OverlayState {
    GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut OverlayState
}

// ---------------------------------------------------------------------------
// DIB creation (RGBA → BGRA, optional dimming)
// ---------------------------------------------------------------------------

unsafe fn make_dib(dc: HDC, w: i32, h: i32, rgba: &[u8], dim: bool) -> HBITMAP {
    let mut hdr = BITMAPINFOHEADER::default();
    hdr.biSize = mem::size_of::<BITMAPINFOHEADER>() as u32;
    hdr.biWidth = w;
    hdr.biHeight = -h; // top-down
    hdr.biPlanes = 1;
    hdr.biBitCount = 32;

    let mut bmi = BITMAPINFO::default();
    bmi.bmiHeader = hdr;

    let mut bits: *mut std::ffi::c_void = ptr::null_mut();
    let bmp = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        .expect("CreateDIBSection failed");

    let n = (w * h) as usize;
    let dst = std::slice::from_raw_parts_mut(bits as *mut u8, n * 4);
    for i in 0..n {
        let s = i * 4;
        let (r, g, b, a) = (
            rgba[s] as u16,
            rgba[s + 1] as u16,
            rgba[s + 2] as u16,
            rgba[s + 3],
        );
        if dim {
            dst[s] = (b * 55 / 100) as u8;
            dst[s + 1] = (g * 55 / 100) as u8;
            dst[s + 2] = (r * 55 / 100) as u8;
        } else {
            dst[s] = b as u8;
            dst[s + 1] = g as u8;
            dst[s + 2] = r as u8;
        }
        dst[s + 3] = a;
    }
    bmp
}

// ---------------------------------------------------------------------------
// Painting
// ---------------------------------------------------------------------------

#[allow(unused_must_use)]
unsafe fn paint(hwnd: HWND, st: &OverlayState) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);

    // --- back buffer ---
    let bdc = CreateCompatibleDC(Some(hdc));
    let back_bmp = CreateCompatibleBitmap(hdc, st.width, st.height);
    let ob = SelectObject(bdc, back_bmp.into());

    // --- bitmap DCs ---
    let ddc = CreateCompatibleDC(Some(hdc));
    let od = SelectObject(ddc, st.bmp_dimmed.into());

    let ndc = CreateCompatibleDC(Some(hdc));
    let on = SelectObject(ndc, st.bmp_normal.into());

    // Base: dimmed image everywhere
    let _ = BitBlt(bdc, 0, 0, st.width, st.height, Some(ddc), 0, 0, SRCCOPY);

    // Selection: normal image inside, cyan border
    if st.has_sel() {
        let (rx, ry, rw, rh) = st.sel_rect();
        let _ = BitBlt(bdc, rx, ry, rw, rh, Some(ndc), rx, ry, SRCCOPY);

        // Cyan border
        let cyan = COLORREF(0x00EED322);
        let pen = CreatePen(PS_SOLID, 2, cyan);
        let op = SelectObject(bdc, pen.into());
        let obr = SelectObject(bdc, GetStockObject(NULL_BRUSH));
        Rectangle(bdc, rx, ry, rx + rw, ry + rh);
        SelectObject(bdc, op);
        SelectObject(bdc, obr);
        let _ = DeleteObject(pen.into());

        // Dimension label above selection
        let label = format!("{} \u{00D7} {} px", rw, rh);
        draw_label(bdc, rx, (ry - 22).max(2), &label, 13, true);
    }

    // Crosshair guide lines (with gap around cursor)
    let cyan = COLORREF(0x00EED322);
    let pen = CreatePen(PS_SOLID, st.cross_thick, cyan);
    let op = SelectObject(bdc, pen.into());
    let gap = 12;
    MoveToEx(bdc, st.cursor_x, 0, None);
    LineTo(bdc, st.cursor_x, st.cursor_y - gap);
    MoveToEx(bdc, st.cursor_x, st.cursor_y + gap, None);
    LineTo(bdc, st.cursor_x, st.height);
    MoveToEx(bdc, 0, st.cursor_y, None);
    LineTo(bdc, st.cursor_x - gap, st.cursor_y);
    MoveToEx(bdc, st.cursor_x + gap, st.cursor_y, None);
    LineTo(bdc, st.width, st.cursor_y);
    SelectObject(bdc, op);
    let _ = DeleteObject(pen.into());

    // Small crosshair at cursor center
    let cp = CreatePen(PS_SOLID, 2, cyan);
    let ocp = SelectObject(bdc, cp.into());
    MoveToEx(bdc, st.cursor_x, st.cursor_y - 10, None);
    LineTo(bdc, st.cursor_x, st.cursor_y - 3);
    MoveToEx(bdc, st.cursor_x, st.cursor_y + 3, None);
    LineTo(bdc, st.cursor_x, st.cursor_y + 10);
    MoveToEx(bdc, st.cursor_x - 10, st.cursor_y, None);
    LineTo(bdc, st.cursor_x - 3, st.cursor_y);
    MoveToEx(bdc, st.cursor_x + 3, st.cursor_y, None);
    LineTo(bdc, st.cursor_x + 10, st.cursor_y);
    SelectObject(bdc, ocp);
    let _ = DeleteObject(cp.into());

    // Magnifier
    draw_magnifier(bdc, ndc, st);

    // Hint text (only when idle)
    if !st.dragging && !st.has_sel() {
        draw_centered(bdc, st.width / 2, st.height / 2 - 12,
            "Drag to select a region", 18, 0x00FFFFFF);
        draw_centered(bdc, st.width / 2, st.height / 2 + 12,
            "Esc / right-click cancel \u{00B7} Scroll zoom", 13, 0x00999999);
    }

    // Blit back buffer to screen
    let _ = BitBlt(hdc, 0, 0, st.width, st.height, Some(bdc), 0, 0, SRCCOPY);

    // Cleanup — restore old objects, delete DCs and bitmap
    SelectObject(ndc, on);
    SelectObject(ddc, od);
    SelectObject(bdc, ob);
    let _ = DeleteObject(back_bmp.into());
    let _ = DeleteDC(ndc);
    let _ = DeleteDC(ddc);
    let _ = DeleteDC(bdc);

    EndPaint(hwnd, &ps);
}

/// Draw a small text label with a dark background.
#[allow(unused_must_use)]
unsafe fn draw_label(hdc: HDC, x: i32, y: i32, text: &str, size: i32, mono: bool) {
    let tw = wide(text);
    let slice = &tw[..tw.len() - 1];

    let face = if mono { wide("Consolas") } else { wide("Segoe UI") };
    let font = CreateFontW(
        size, 0, 0, 0,
        600,                        // weight (semibold)
        0, 0, 0,
        FONT_CHARSET(1),            // DEFAULT_CHARSET
        FONT_OUTPUT_PRECISION(0),   // OUT_DEFAULT_PRECIS
        FONT_CLIP_PRECISION(0),     // CLIP_DEFAULT_PRECIS
        FONT_QUALITY(5),            // CLEARTYPE_QUALITY
        if mono { 49u32 } else { 0u32 }, // pitch and family
        PCWSTR(face.as_ptr()),
    );
    let of = SelectObject(hdc, font.into());

    let mut sz = SIZE::default();
    GetTextExtentPoint32W(hdc, slice, &mut sz);

    let bg = RECT {
        left: x,
        top: y,
        right: x + sz.cx + 12,
        bottom: y + sz.cy + 4,
    };
    let brush = CreateSolidBrush(COLORREF(0x00202020));
    FillRect(hdc, &bg, brush);
    let _ = DeleteObject(brush.into());

    SetBkMode(hdc, TRANSPARENT);
    SetTextColor(hdc, COLORREF(0x00EED322));
    TextOutW(hdc, x + 6, y + 2, slice);

    SelectObject(hdc, of);
    let _ = DeleteObject(font.into());
}

/// Draw centered text without background.
#[allow(unused_must_use)]
unsafe fn draw_centered(hdc: HDC, cx: i32, cy: i32, text: &str, size: i32, color: u32) {
    let tw = wide(text);
    let slice = &tw[..tw.len() - 1];
    let face = wide("Segoe UI");
    let font = CreateFontW(
        size, 0, 0, 0,
        400,                        // weight (normal)
        0, 0, 0,
        FONT_CHARSET(1),            // DEFAULT_CHARSET
        FONT_OUTPUT_PRECISION(0),   // OUT_DEFAULT_PRECIS
        FONT_CLIP_PRECISION(0),     // CLIP_DEFAULT_PRECIS
        FONT_QUALITY(5),            // CLEARTYPE_QUALITY
        0u32,                       // pitch and family
        PCWSTR(face.as_ptr()),
    );
    let of = SelectObject(hdc, font.into());
    let mut sz = SIZE::default();
    GetTextExtentPoint32W(hdc, slice, &mut sz);
    SetBkMode(hdc, TRANSPARENT);
    SetTextColor(hdc, COLORREF(color));
    TextOutW(hdc, cx - sz.cx / 2, cy - sz.cy / 2, slice);
    SelectObject(hdc, of);
    let _ = DeleteObject(font.into());
}

/// Draw the magnifier (zoomed region near the cursor).
#[allow(unused_must_use)]
unsafe fn draw_magnifier(bdc: HDC, ndc: HDC, st: &OverlayState) {
    let sq = 160i32; // square magnifier side length
    // Circle diameter = diagonal of the square (sq * √2) so the circular
    // magnifier shows roughly the same area as the square one.
    let ms = if st.mag_circle { (sq as f64 * std::f64::consts::SQRT_2) as i32 } else { sq };
    let ss = ms / st.mag_zoom; // source sample size

    // Position: offset from cursor, flip at edges
    let off = 30;
    let mx = if st.cursor_x + off + ms > st.width {
        st.cursor_x - ms - off
    } else {
        st.cursor_x + off
    };
    let my = if st.cursor_y + off + ms > st.height {
        st.cursor_y - ms - off
    } else {
        st.cursor_y + off
    };

    let src_x = st.cursor_x - ss / 2;
    let src_y = st.cursor_y - ss / 2;

    let cyan = COLORREF(0x00EED322);

    if st.mag_circle {
        // Circular magnifier: clip the zoomed image to an ellipse
        let rgn = CreateEllipticRgn(mx, my, mx + ms, my + ms);
        SelectClipRgn(bdc, Some(rgn));

        SetStretchBltMode(bdc, COLORONCOLOR);
        let _ = StretchBlt(bdc, mx, my, ms, ms, Some(ndc), src_x, src_y, ss, ss, SRCCOPY);

        // Crosshair inside magnifier (clipped to circle)
        let cp = CreatePen(PS_SOLID, 1, cyan);
        let ocp = SelectObject(bdc, cp.into());
        let mcx = mx + ms / 2;
        let mcy = my + ms / 2;
        MoveToEx(bdc, mcx, my, None);
        LineTo(bdc, mcx, my + ms);
        MoveToEx(bdc, mx, mcy, None);
        LineTo(bdc, mx + ms, mcy);
        SelectObject(bdc, ocp);
        let _ = DeleteObject(cp.into());

        // Remove clip region
        SelectClipRgn(bdc, None);
        let _ = DeleteObject(rgn.into());

        // Ellipse border
        let pen = CreatePen(PS_SOLID, 2, cyan);
        let op = SelectObject(bdc, pen.into());
        let obr = SelectObject(bdc, GetStockObject(NULL_BRUSH));
        Ellipse(bdc, mx, my, mx + ms, my + ms);
        SelectObject(bdc, op);
        SelectObject(bdc, obr);
        let _ = DeleteObject(pen.into());

        // Zoom label below magnifier
        let mcx = mx + ms / 2;
        draw_label(bdc, mcx - 15, my + ms + 4, &format!("{}x", st.mag_zoom), 12, true);
    } else {
        // Square magnifier (original)
        SetStretchBltMode(bdc, COLORONCOLOR);
        let _ = StretchBlt(bdc, mx, my, ms, ms, Some(ndc), src_x, src_y, ss, ss, SRCCOPY);

        // Border
        let pen = CreatePen(PS_SOLID, 2, cyan);
        let op = SelectObject(bdc, pen.into());
        let obr = SelectObject(bdc, GetStockObject(NULL_BRUSH));
        Rectangle(bdc, mx, my, mx + ms, my + ms);
        SelectObject(bdc, op);
        SelectObject(bdc, obr);
        let _ = DeleteObject(pen.into());

        // Crosshair inside magnifier
        let cp = CreatePen(PS_SOLID, 1, cyan);
        let ocp = SelectObject(bdc, cp.into());
        let mcx = mx + ms / 2;
        let mcy = my + ms / 2;
        MoveToEx(bdc, mcx, my, None);
        LineTo(bdc, mcx, my + ms);
        MoveToEx(bdc, mx, mcy, None);
        LineTo(bdc, mx + ms, mcy);
        SelectObject(bdc, ocp);
        let _ = DeleteObject(cp.into());

        // Zoom label below magnifier
        draw_label(bdc, mcx - 15, my + ms + 4, &format!("{}x", st.mag_zoom), 12, true);
    }
}

// ---------------------------------------------------------------------------
// Window procedure
// ---------------------------------------------------------------------------

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cs = lp.0 as *const CREATESTRUCTW;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*cs).lpCreateParams as isize);
            LRESULT(0)
        }

        WM_ERASEBKGND => LRESULT(1), // suppress to avoid flicker

        WM_SETCURSOR => {
            let _ = SetCursor(None); // hide system cursor
            LRESULT(1)
        }

        WM_PAINT => {
            let s = get_state(hwnd);
            if s.is_null() {
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            paint(hwnd, &*s);
            LRESULT(0)
        }

        WM_MOUSEMOVE => {
            let s = get_state(hwnd);
            if s.is_null() {
                return LRESULT(0);
            }
            let st = &mut *s;
            st.cursor_x = (lp.0 & 0xFFFF) as i16 as i32;
            st.cursor_y = ((lp.0 >> 16) & 0xFFFF) as i16 as i32;
            if st.dragging {
                st.sel_ex = st.cursor_x;
                st.sel_ey = st.cursor_y;
            }
            let _ = InvalidateRect(Some(hwnd), None, false);
            LRESULT(0)
        }

        WM_LBUTTONDOWN => {
            let s = get_state(hwnd);
            if s.is_null() {
                return LRESULT(0);
            }
            let st = &mut *s;
            st.dragging = true;
            st.sel_sx = st.cursor_x;
            st.sel_sy = st.cursor_y;
            st.sel_ex = st.cursor_x;
            st.sel_ey = st.cursor_y;
            SetCapture(hwnd);
            let _ = InvalidateRect(Some(hwnd), None, false);
            LRESULT(0)
        }

        WM_LBUTTONUP => {
            let s = get_state(hwnd);
            if s.is_null() {
                return LRESULT(0);
            }
            let st = &mut *s;
            if st.dragging {
                st.dragging = false;
                let _ = ReleaseCapture();
                let (x, y, w, h) = st.sel_rect();
                if w >= 5 && h >= 5 {
                    st.result = Some(RegionSelection {
                        x,
                        y,
                        width: w as u32,
                        height: h as u32,
                    });
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                } else {
                    // Too small — reset and keep going
                    st.sel_sx = 0;
                    st.sel_sy = 0;
                    st.sel_ex = 0;
                    st.sel_ey = 0;
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }

        WM_RBUTTONDOWN => {
            let s = get_state(hwnd);
            if !s.is_null() {
                let st = &mut *s;
                if st.dragging {
                    // Cancel current selection
                    st.dragging = false;
                    let _ = ReleaseCapture();
                    st.sel_sx = 0;
                    st.sel_sy = 0;
                    st.sel_ex = 0;
                    st.sel_ey = 0;
                    let _ = InvalidateRect(Some(hwnd), None, false);
                } else {
                    // Cancel overlay
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            LRESULT(0)
        }

        WM_KEYDOWN => {
            let s = get_state(hwnd);
            if s.is_null() {
                return LRESULT(0);
            }
            let st = &mut *s;
            let vk = VIRTUAL_KEY(wp.0 as u16);

            match vk {
                VK_ESCAPE => {
                    if st.dragging {
                        st.dragging = false;
                        let _ = ReleaseCapture();
                        st.sel_sx = 0;
                        st.sel_sy = 0;
                        st.sel_ex = 0;
                        st.sel_ey = 0;
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    } else {
                        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                }
                VK_RETURN | VK_SPACE => {
                    if !st.dragging {
                        // Start selection at keyboard cursor
                        st.dragging = true;
                        st.sel_sx = st.cursor_x;
                        st.sel_sy = st.cursor_y;
                        st.sel_ex = st.cursor_x;
                        st.sel_ey = st.cursor_y;
                    } else {
                        // Finish selection
                        st.dragging = false;
                        let (x, y, w, h) = st.sel_rect();
                        if w >= 5 && h >= 5 {
                            st.result = Some(RegionSelection {
                                x,
                                y,
                                width: w as u32,
                                height: h as u32,
                            });
                            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                        }
                    }
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN => {
                    let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
                    let step = if shift { 10 } else { 1 };
                    let (dx, dy) = match vk {
                        VK_LEFT => (-step, 0),
                        VK_RIGHT => (step, 0),
                        VK_UP => (0, -step),
                        VK_DOWN => (0, step),
                        _ => (0, 0),
                    };
                    if st.dragging {
                        st.sel_ex += dx;
                        st.sel_ey += dy;
                        st.cursor_x = st.sel_ex;
                        st.cursor_y = st.sel_ey;
                    } else {
                        st.cursor_x = (st.cursor_x + dx).clamp(0, st.width - 1);
                        st.cursor_y = (st.cursor_y + dy).clamp(0, st.height - 1);
                    }
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                _ => {}
            }
            LRESULT(0)
        }

        WM_MOUSEWHEEL => {
            let s = get_state(hwnd);
            if !s.is_null() {
                let st = &mut *s;
                let delta = ((wp.0 >> 16) & 0xFFFF) as i16;
                if delta > 0 {
                    st.mag_zoom = (st.mag_zoom + 1).min(16);
                } else {
                    st.mag_zoom = (st.mag_zoom - 1).max(2);
                }
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }

        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }

        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

// ---------------------------------------------------------------------------
// Entry point — creates the window, runs the message loop, returns result
// ---------------------------------------------------------------------------

unsafe fn run_overlay(
    rgba: &[u8],
    width: u32,
    height: u32,
    vx: i32,
    vy: i32,
    cross_thick: f32,
    mag_circle: bool,
) -> Option<RegionSelection> {
    let w = width as i32;
    let h = height as i32;

    let hmod = GetModuleHandleW(None).ok()?;
    let hinst = HINSTANCE(hmod.0);

    let cls = wide("HDRShotRegionOverlay");

    // Clean up any leftover registration from a previous call
    let _ = UnregisterClassW(PCWSTR(cls.as_ptr()), Some(hinst));

    let wc = WNDCLASSEXW {
        cbSize: mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(overlay_wnd_proc),
        hInstance: hinst,
        hCursor: HCURSOR::default(),
        hbrBackground: HBRUSH::default(),
        lpszClassName: PCWSTR(cls.as_ptr()),
        ..Default::default()
    };
    RegisterClassExW(&wc);

    // Create two DIB bitmaps: normal brightness + dimmed (55%)
    let sdc = GetDC(None);
    let bmp_normal = make_dib(sdc, w, h, rgba, false);
    let bmp_dimmed = make_dib(sdc, w, h, rgba, true);
    ReleaseDC(None, sdc);

    let state = Box::new(OverlayState {
        bmp_normal,
        bmp_dimmed,
        width: w,
        height: h,
        cursor_x: w / 2,
        cursor_y: h / 2,
        dragging: false,
        sel_sx: 0,
        sel_sy: 0,
        sel_ex: 0,
        sel_ey: 0,
        mag_zoom: 6,
        cross_thick: (cross_thick as i32).max(1),
        mag_circle,
        result: None,
    });
    let state_ptr = Box::into_raw(state);

    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        PCWSTR(cls.as_ptr()),
        PCWSTR::null(),
        WS_POPUP | WS_VISIBLE,
        vx,
        vy,
        w,
        h,
        None,
        None,
        Some(hinst),
        Some(state_ptr as *const std::ffi::c_void),
    );

    let hwnd = match hwnd {
        Ok(h) => h,
        Err(e) => {
            tracing::error!("CreateWindowExW failed: {e}");
            let st = Box::from_raw(state_ptr);
            let _ = DeleteObject(st.bmp_normal.into());
            let _ = DeleteObject(st.bmp_dimmed.into());
            let _ = UnregisterClassW(PCWSTR(cls.as_ptr()), Some(hinst));
            return None;
        }
    };

    let _ = SetForegroundWindow(hwnd);

    // Message loop — blocks until PostQuitMessage(0) is called
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    // Recover state and extract result
    let state = Box::from_raw(state_ptr);
    let result = state.result.clone();

    // Cleanup GDI objects
    let _ = DeleteObject(state.bmp_normal.into());
    let _ = DeleteObject(state.bmp_dimmed.into());
    let _ = UnregisterClassW(PCWSTR(cls.as_ptr()), Some(hinst));

    result
}
