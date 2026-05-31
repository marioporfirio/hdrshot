//! Native Win32 control picker overlay.
//!
//! Displays a full-screen popup window covering the entire virtual desktop
//! with a captured screenshot bitmap. As the user moves the mouse, the
//! window zone under the cursor is highlighted. Zones are organised into
//! three depth levels:
//!   0 — full window
//!   1 — structural bands (title bar / toolbar / content)
//!   2 — individual child controls
//!
//! Scroll-wheel changes the active depth level.
//! Ctrl+click toggles zones in/out of a multi-selection.
//! Regular click captures the hovered zone (or the combined selection).
//! The final result is the bounding rectangle of all selected zones.

use std::mem;
use std::ptr;

use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::region_overlay::RegionSelection;

#[derive(Debug, Clone)]
pub struct ControlRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub label: String,
    pub depth: u32,
    /// The top-level window this zone belongs to.
    pub parent_hwnd: usize,
}

struct OverlayState {
    bmp_normal: HBITMAP,
    bmp_dimmed: HBITMAP,
    width: i32,
    height: i32,

    cursor_x: i32,
    cursor_y: i32,

    controls: Vec<ControlRect>,
    /// Current depth level: 0 = full windows, 1 = bands, 2 = children
    depth: u32,
    hovered: Option<usize>,
    /// Indices of zones toggled into the multi-selection via Ctrl+click
    selected: Vec<usize>,

    result: Option<RegionSelection>,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn get_state(hwnd: HWND) -> *mut OverlayState {
    GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut OverlayState
}

unsafe fn make_dib(dc: HDC, w: i32, h: i32, rgba: &[u8], dim: bool) -> HBITMAP {
    let mut hdr = BITMAPINFOHEADER::default();
    hdr.biSize = mem::size_of::<BITMAPINFOHEADER>() as u32;
    hdr.biWidth = w;
    hdr.biHeight = -h;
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
            dst[s] = (b * 45 / 100) as u8;
            dst[s + 1] = (g * 45 / 100) as u8;
            dst[s + 2] = (r * 45 / 100) as u8;
        } else {
            dst[s] = b as u8;
            dst[s + 1] = g as u8;
            dst[s + 2] = r as u8;
        }
        dst[s + 3] = a;
    }
    bmp
}

/// Find which top-level window (depth 0) the cursor is over using Z-order
/// (the first depth-0 zone in the list is the topmost window, because
/// `EnumWindows` returns windows front-to-back), then find the smallest
/// zone at the current depth *within that window*.
fn find_hovered(st: &OverlayState) -> Option<usize> {
    // Step 1: find the FIRST (topmost in Z-order) depth-0 zone under cursor.
    // Zones are ordered by the enumeration order which follows Z-order.
    let mut top_window_idx: Option<usize> = None;
    for (i, c) in st.controls.iter().enumerate() {
        if c.depth != 0 {
            continue;
        }
        if st.cursor_x >= c.x
            && st.cursor_x < c.x + c.width
            && st.cursor_y >= c.y
            && st.cursor_y < c.y + c.height
        {
            top_window_idx = Some(i);
            break; // first match = topmost in Z-order
        }
    }

    let top_idx = top_window_idx?;
    let active_parent = st.controls[top_idx].parent_hwnd;

    // If at depth 0, just return the window itself
    if st.depth == 0 {
        return Some(top_idx);
    }

    // Step 2: find the smallest zone at current depth that belongs to this window
    let mut best: Option<(usize, u64)> = None;
    for (i, c) in st.controls.iter().enumerate() {
        if c.depth != st.depth || c.parent_hwnd != active_parent {
            continue;
        }
        if st.cursor_x >= c.x
            && st.cursor_x < c.x + c.width
            && st.cursor_y >= c.y
            && st.cursor_y < c.y + c.height
        {
            let area = c.width as u64 * c.height as u64;
            if best.is_none() || area < best.unwrap().1 {
                best = Some((i, area));
            }
        }
    }
    best.map(|(i, _)| i)
}

/// Compute the bounding box of all selected zones.
fn selection_bbox(st: &OverlayState) -> Option<(i32, i32, i32, i32)> {
    if st.selected.is_empty() {
        return None;
    }
    let mut x0 = i32::MAX;
    let mut y0 = i32::MAX;
    let mut x1 = i32::MIN;
    let mut y1 = i32::MIN;
    for &idx in &st.selected {
        let c = &st.controls[idx];
        x0 = x0.min(c.x);
        y0 = y0.min(c.y);
        x1 = x1.max(c.x + c.width);
        y1 = y1.max(c.y + c.height);
    }
    Some((x0, y0, x1, y1))
}

fn depth_label(d: u32) -> &'static str {
    match d {
        0 => "Windows",
        1 => "Sections",
        _ => "Controls",
    }
}

/// Maximum depth that has at least one zone.
fn max_depth(controls: &[ControlRect]) -> u32 {
    controls.iter().map(|c| c.depth).max().unwrap_or(0)
}

#[allow(unused_must_use)]
unsafe fn paint(hwnd: HWND, st: &OverlayState) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);

    let bdc = CreateCompatibleDC(Some(hdc));
    let back_bmp = CreateCompatibleBitmap(hdc, st.width, st.height);
    let ob = SelectObject(bdc, back_bmp.into());

    let ddc = CreateCompatibleDC(Some(hdc));
    let od = SelectObject(ddc, st.bmp_dimmed.into());

    let ndc = CreateCompatibleDC(Some(hdc));
    let on = SelectObject(ndc, st.bmp_normal.into());

    // Start with the dimmed background
    let _ = BitBlt(bdc, 0, 0, st.width, st.height, Some(ddc), 0, 0, SRCCOPY);

    // Draw selected zones (bright, with green border)
    for &idx in &st.selected {
        let c = &st.controls[idx];
        let _ = BitBlt(bdc, c.x, c.y, c.width, c.height, Some(ndc), c.x, c.y, SRCCOPY);

        let green = COLORREF(0x0044DD44);
        let pen = CreatePen(PS_SOLID, 2, green);
        let op = SelectObject(bdc, pen.into());
        let obr = SelectObject(bdc, GetStockObject(NULL_BRUSH));
        Rectangle(bdc, c.x, c.y, c.x + c.width, c.y + c.height);
        SelectObject(bdc, op);
        SelectObject(bdc, obr);
        let _ = DeleteObject(pen.into());
    }

    // Draw the hovered zone (bright, with cyan border)
    if let Some(idx) = st.hovered {
        let c = &st.controls[idx];
        let _ = BitBlt(bdc, c.x, c.y, c.width, c.height, Some(ndc), c.x, c.y, SRCCOPY);

        let cyan = COLORREF(0x00EED322);
        let pen = CreatePen(PS_SOLID, 3, cyan);
        let op = SelectObject(bdc, pen.into());
        let obr = SelectObject(bdc, GetStockObject(NULL_BRUSH));
        Rectangle(bdc, c.x, c.y, c.x + c.width, c.y + c.height);
        SelectObject(bdc, op);
        SelectObject(bdc, obr);
        let _ = DeleteObject(pen.into());

        // Label inside the zone at bottom-left
        let label = format!("{} · {} × {}", c.label, c.width, c.height);
        let label_y = (c.y + c.height - 20).max(c.y + 2);
        draw_label(bdc, c.x + 4, label_y, &label, 14);
    }

    // If there's a multi-selection, draw the bounding box with dashed cyan
    if let Some((x0, y0, x1, y1)) = selection_bbox(st) {
        if st.selected.len() > 1 {
            let cyan = COLORREF(0x00EED322);
            let pen = CreatePen(PS_DASH, 1, cyan);
            let op = SelectObject(bdc, pen.into());
            let obr = SelectObject(bdc, GetStockObject(NULL_BRUSH));
            Rectangle(bdc, x0, y0, x1, y1);
            SelectObject(bdc, op);
            SelectObject(bdc, obr);
            let _ = DeleteObject(pen.into());
        }

        // Show combined size above the bounding box
        let sel_w = x1 - x0;
        let sel_h = y1 - y0;
        let count = st.selected.len();
        let info = format!("{} selected · {} × {}", count, sel_w, sel_h);
        draw_label(bdc, x0 + 4, (y0 - 24).max(2), &info, 14);
    }

    // HUD: depth indicator top-left
    let depth_text = format!(
        "Level: {} (scroll ↕)  |  Ctrl+click: multi-select  |  Enter/click: capture",
        depth_label(st.depth),
    );
    draw_hud(bdc, 10, 10, &depth_text, 14);

    // Help text when nothing is selected/hovered
    if st.hovered.is_none() && st.selected.is_empty() {
        draw_centered(bdc, st.width / 2, st.height / 2 - 12,
            "Hover over a zone to highlight — scroll to change level", 18, 0x00FFFFFF);
        draw_centered(bdc, st.width / 2, st.height / 2 + 16,
            "Esc / right-click cancel", 13, 0x00999999);
    }

    // Draw crosshair cursor
    draw_crosshair(bdc, st.cursor_x, st.cursor_y, st.width, st.height);

    let _ = BitBlt(hdc, 0, 0, st.width, st.height, Some(bdc), 0, 0, SRCCOPY);

    SelectObject(ndc, on);
    SelectObject(ddc, od);
    SelectObject(bdc, ob);
    let _ = DeleteObject(back_bmp.into());
    let _ = DeleteDC(ndc);
    let _ = DeleteDC(ddc);
    let _ = DeleteDC(bdc);

    EndPaint(hwnd, &ps);
}

#[allow(unused_must_use)]
unsafe fn draw_crosshair(hdc: HDC, cx: i32, cy: i32, w: i32, h: i32) {
    let white = COLORREF(0x00FFFFFF);
    let pen = CreatePen(PS_SOLID, 1, white);
    let op = SelectObject(hdc, pen.into());

    // Horizontal line
    MoveToEx(hdc, 0, cy, None);
    LineTo(hdc, cx - 12, cy);
    MoveToEx(hdc, cx + 12, cy, None);
    LineTo(hdc, w, cy);

    // Vertical line
    MoveToEx(hdc, cx, 0, None);
    LineTo(hdc, cx, cy - 12);
    MoveToEx(hdc, cx, cy + 12, None);
    LineTo(hdc, cx, h);

    SelectObject(hdc, op);
    let _ = DeleteObject(pen.into());
}

#[allow(unused_must_use)]
unsafe fn draw_label(hdc: HDC, x: i32, y: i32, text: &str, size: i32) {
    let tw = wide(text);
    let slice = &tw[..tw.len() - 1];

    let face = wide("Segoe UI");
    let font = CreateFontW(
        size, 0, 0, 0, 600, 0, 0, 0,
        FONT_CHARSET(1), FONT_OUTPUT_PRECISION(0),
        FONT_CLIP_PRECISION(0), FONT_QUALITY(5),
        0u32, PCWSTR(face.as_ptr()),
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

#[allow(unused_must_use)]
unsafe fn draw_hud(hdc: HDC, x: i32, y: i32, text: &str, size: i32) {
    let tw = wide(text);
    let slice = &tw[..tw.len() - 1];
    let face = wide("Segoe UI");
    let font = CreateFontW(
        size, 0, 0, 0, 600, 0, 0, 0,
        FONT_CHARSET(1), FONT_OUTPUT_PRECISION(0),
        FONT_CLIP_PRECISION(0), FONT_QUALITY(5),
        0u32, PCWSTR(face.as_ptr()),
    );
    let of = SelectObject(hdc, font.into());
    let mut sz = SIZE::default();
    GetTextExtentPoint32W(hdc, slice, &mut sz);

    let bg = RECT {
        left: x - 4,
        top: y - 2,
        right: x + sz.cx + 16,
        bottom: y + sz.cy + 6,
    };
    let brush = CreateSolidBrush(COLORREF(0x00181818));
    FillRect(hdc, &bg, brush);
    let _ = DeleteObject(brush.into());

    SetBkMode(hdc, TRANSPARENT);
    SetTextColor(hdc, COLORREF(0x00CCCCCC));
    TextOutW(hdc, x + 6, y + 2, slice);
    SelectObject(hdc, of);
    let _ = DeleteObject(font.into());
}

#[allow(unused_must_use)]
unsafe fn draw_centered(hdc: HDC, cx: i32, cy: i32, text: &str, size: i32, color: u32) {
    let tw = wide(text);
    let slice = &tw[..tw.len() - 1];
    let face = wide("Segoe UI");
    let font = CreateFontW(
        size, 0, 0, 0, 400, 0, 0, 0,
        FONT_CHARSET(1), FONT_OUTPUT_PRECISION(0),
        FONT_CLIP_PRECISION(0), FONT_QUALITY(5),
        0u32, PCWSTR(face.as_ptr()),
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

        WM_ERASEBKGND => LRESULT(1),

        WM_SETCURSOR => {
            // Hide the system cursor — we draw our own crosshair
            let _ = SetCursor(None);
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
            let new_hovered = find_hovered(st);
            // Always repaint because the crosshair follows the cursor
            if new_hovered != st.hovered {
                st.hovered = new_hovered;
            }
            let _ = InvalidateRect(Some(hwnd), None, false);
            LRESULT(0)
        }

        WM_MOUSEWHEEL => {
            let s = get_state(hwnd);
            if s.is_null() {
                return LRESULT(0);
            }
            let st = &mut *s;
            let delta = (wp.0 >> 16) as i16;
            let md = max_depth(&st.controls);
            if delta > 0 && st.depth > 0 {
                st.depth -= 1;
                st.selected.clear();
            } else if delta < 0 && st.depth < md {
                st.depth += 1;
                st.selected.clear();
            }
            st.hovered = find_hovered(st);
            let _ = InvalidateRect(Some(hwnd), None, false);
            LRESULT(0)
        }

        WM_LBUTTONDOWN => {
            let s = get_state(hwnd);
            if s.is_null() {
                return LRESULT(0);
            }
            let st = &mut *s;

            let ctrl_held = (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;

            if ctrl_held {
                // Toggle zone in/out of selection
                if let Some(idx) = st.hovered {
                    if let Some(pos) = st.selected.iter().position(|&s| s == idx) {
                        st.selected.remove(pos);
                    } else {
                        st.selected.push(idx);
                    }
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            } else if !st.selected.is_empty() {
                // Capture the combined selection
                let (x0, y0, x1, y1) = selection_bbox(st).unwrap();
                st.result = Some(RegionSelection {
                    x: x0,
                    y: y0,
                    width: (x1 - x0) as u32,
                    height: (y1 - y0) as u32,
                });
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            } else if let Some(idx) = st.hovered {
                // Single click = capture just this zone
                let c = &st.controls[idx];
                st.result = Some(RegionSelection {
                    x: c.x,
                    y: c.y,
                    width: c.width as u32,
                    height: c.height as u32,
                });
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }

        WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            LRESULT(0)
        }

        WM_KEYDOWN => {
            let vk = VIRTUAL_KEY(wp.0 as u16);
            if vk == VK_ESCAPE {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            } else if vk == VK_RETURN {
                // Enter: confirm selection (either multi-select or hovered)
                let s = get_state(hwnd);
                if !s.is_null() {
                    let st = &mut *s;
                    if !st.selected.is_empty() {
                        let (x0, y0, x1, y1) = selection_bbox(st).unwrap();
                        st.result = Some(RegionSelection {
                            x: x0,
                            y: y0,
                            width: (x1 - x0) as u32,
                            height: (y1 - y0) as u32,
                        });
                        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    } else if let Some(idx) = st.hovered {
                        let c = &st.controls[idx];
                        st.result = Some(RegionSelection {
                            x: c.x,
                            y: c.y,
                            width: c.width as u32,
                            height: c.height as u32,
                        });
                        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                }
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

pub fn show_control_overlay(
    rgba: &[u8],
    width: u32,
    height: u32,
    virt_x: i32,
    virt_y: i32,
    controls: Vec<ControlRect>,
) -> Option<RegionSelection> {
    unsafe { run_overlay(rgba, width, height, virt_x, virt_y, controls) }
}

unsafe fn run_overlay(
    rgba: &[u8],
    width: u32,
    height: u32,
    vx: i32,
    vy: i32,
    controls: Vec<ControlRect>,
) -> Option<RegionSelection> {
    let w = width as i32;
    let h = height as i32;

    let hmod = GetModuleHandleW(None).ok()?;
    let hinst = HINSTANCE(hmod.0);

    let cls = wide("HDRShotControlOverlay");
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

    let sdc = GetDC(None);
    let bmp_normal = make_dib(sdc, w, h, rgba, false);
    let bmp_dimmed = make_dib(sdc, w, h, rgba, true);
    ReleaseDC(None, sdc);

    // Start at depth 1 (structural bands) since that's the most useful default
    let initial_depth = if controls.iter().any(|c| c.depth == 1) { 1 } else { 0 };

    let state = Box::new(OverlayState {
        bmp_normal,
        bmp_dimmed,
        width: w,
        height: h,
        cursor_x: w / 2,
        cursor_y: h / 2,
        controls,
        depth: initial_depth,
        hovered: None,
        selected: Vec::new(),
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

    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    let state = Box::from_raw(state_ptr);
    let result = state.result.clone();

    let _ = DeleteObject(state.bmp_normal.into());
    let _ = DeleteObject(state.bmp_dimmed.into());
    let _ = UnregisterClassW(PCWSTR(cls.as_ptr()), Some(hinst));

    result
}
