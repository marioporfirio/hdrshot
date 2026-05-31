//! Native toast notification window.
//!
//! Displays a small popup in the bottom-right corner of the primary monitor,
//! above the taskbar, showing a thumbnail and capture result info.
//! Clicking opens the file in Explorer. Auto-dismisses after a timeout.

use std::mem;

use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

const TOAST_WIDTH: i32 = 340;
const TOAST_HEIGHT: i32 = 80;
const TOAST_MARGIN: i32 = 12;
const THUMB_SIZE: i32 = 56;
const THUMB_X: i32 = 12;
const THUMB_Y: i32 = 12;
const TEXT_X: i32 = THUMB_X + THUMB_SIZE + 12; // 80
const TIMER_DISMISS: usize = 1;
const TIMER_FADE: usize = 2;
const TIMER_HOVER: usize = 3;

pub struct ToastInfo {
    pub width: u32,
    pub height: u32,
    pub is_hdr: bool,
    pub filename: String,
    pub elapsed_ms: f64,
    pub copied: bool,
    pub file_path: String,
}

struct ToastState {
    info: ToastInfo,
    alpha: u8,
    fading: bool,
    thumbnail: Option<ThumbnailBitmap>,
    hovering: bool,
}

struct ThumbnailBitmap {
    hbitmap: HBITMAP,
    width: i32,
    height: i32,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn get_state(hwnd: HWND) -> *mut ToastState {
    GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ToastState
}

/// Load an image file and create a GDI HBITMAP thumbnail.
fn load_thumbnail(path: &str) -> Option<ThumbnailBitmap> {
    let img = image::open(path).ok()?;
    let img = img.thumbnail(THUMB_SIZE as u32, THUMB_SIZE as u32);
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();

    // Convert RGBA to BGRA for GDI
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for pixel in rgba.chunks_exact(4) {
        bgra.push(pixel[2]); // B
        bgra.push(pixel[1]); // G
        bgra.push(pixel[0]); // R
        bgra.push(pixel[3]); // A
    }

    // GDI DIBs are bottom-up, so flip rows
    let stride = (w * 4) as usize;
    let mut flipped = vec![0u8; bgra.len()];
    for row in 0..h as usize {
        let src = row * stride;
        let dst = (h as usize - 1 - row) * stride;
        flipped[dst..dst + stride].copy_from_slice(&bgra[src..src + stride]);
    }

    unsafe {
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: h as i32,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0, // BI_RGB
                ..Default::default()
            },
            ..Default::default()
        };

        let hdc = GetDC(None);
        let hbitmap = CreateDIBitmap(
            hdc,
            Some(&bi.bmiHeader),
            CBM_INIT as u32,
            Some(flipped.as_ptr() as *const std::ffi::c_void),
            Some(&bi),
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, hdc);

        if hbitmap.is_invalid() {
            return None;
        }

        Some(ThumbnailBitmap {
            hbitmap,
            width: w as i32,
            height: h as i32,
        })
    }
}

#[allow(unused_must_use)]
unsafe fn paint(hwnd: HWND, st: &ToastState) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);

    let mut rc = RECT::default();
    let _ = GetClientRect(hwnd, &mut rc);
    let w = rc.right;
    let h = rc.bottom;

    // Background — slightly lighter on hover
    let bg_color = if st.hovering { 0x00333333u32 } else { 0x00262626u32 };
    let bg = CreateSolidBrush(COLORREF(bg_color));
    FillRect(hdc, &rc, bg);
    let _ = DeleteObject(bg.into());

    // Left accent bar (cyan)
    let accent_rc = RECT { left: 0, top: 0, right: 4, bottom: h };
    let accent = CreateSolidBrush(COLORREF(0x00D3A722)); // cyan in BGR
    FillRect(hdc, &accent_rc, accent);
    let _ = DeleteObject(accent.into());

    // Border
    let border_color = if st.hovering { 0x00555555u32 } else { 0x00444444u32 };
    let border_pen = CreatePen(PS_SOLID, 1, COLORREF(border_color));
    let op = SelectObject(hdc, border_pen.into());
    let obr = SelectObject(hdc, GetStockObject(NULL_BRUSH));
    Rectangle(hdc, 0, 0, w, h);
    SelectObject(hdc, op);
    SelectObject(hdc, obr);
    let _ = DeleteObject(border_pen.into());

    // Thumbnail
    if let Some(ref thumb) = st.thumbnail {
        let mem_dc = CreateCompatibleDC(Some(hdc));
        let old = SelectObject(mem_dc, thumb.hbitmap.into());

        // Center thumbnail in the THUMB_SIZE box
        let tx = THUMB_X + (THUMB_SIZE - thumb.width) / 2;
        let ty = THUMB_Y + (THUMB_SIZE - thumb.height) / 2;

        StretchBlt(
            hdc, tx, ty, thumb.width, thumb.height,
            Some(mem_dc), 0, 0, thumb.width, thumb.height,
            SRCCOPY,
        );

        SelectObject(mem_dc, old);
        let _ = DeleteDC(mem_dc);

        // Thin border around thumbnail
        let tb_pen = CreatePen(PS_SOLID, 1, COLORREF(0x00444444));
        let op2 = SelectObject(hdc, tb_pen.into());
        let obr2 = SelectObject(hdc, GetStockObject(NULL_BRUSH));
        Rectangle(hdc, tx - 1, ty - 1, tx + thumb.width + 1, ty + thumb.height + 1);
        SelectObject(hdc, op2);
        SelectObject(hdc, obr2);
        let _ = DeleteObject(tb_pen.into());
    } else {
        // Placeholder box if no thumbnail loaded
        let ph_rc = RECT {
            left: THUMB_X,
            top: THUMB_Y,
            right: THUMB_X + THUMB_SIZE,
            bottom: THUMB_Y + THUMB_SIZE,
        };
        let ph = CreateSolidBrush(COLORREF(0x00333333));
        FillRect(hdc, &ph_rc, ph);
        let _ = DeleteObject(ph.into());
    }

    let face = wide("Segoe UI");
    SetBkMode(hdc, TRANSPARENT);

    // Title line: ✓ WxH [HDR] [copied]
    let mut title_parts = format!(
        "\u{2713}  {}×{}",
        st.info.width, st.info.height
    );
    if st.info.is_hdr {
        title_parts.push_str("  HDR");
    }
    if st.info.copied {
        title_parts.push_str("  \u{00B7} copied");
    }

    let font_title = CreateFontW(
        14, 0, 0, 0, 600, 0, 0, 0,
        FONT_CHARSET(1), FONT_OUTPUT_PRECISION(0),
        FONT_CLIP_PRECISION(0), FONT_QUALITY(5),
        0u32, PCWSTR(face.as_ptr()),
    );
    let of = SelectObject(hdc, font_title.into());
    SetTextColor(hdc, COLORREF(0x0044DD44));
    let tw = wide(&title_parts);
    TextOutW(hdc, TEXT_X, 12, &tw[..tw.len() - 1]);
    SelectObject(hdc, of);
    let _ = DeleteObject(font_title.into());

    // Filename line
    let font_small = CreateFontW(
        12, 0, 0, 0, 400, 0, 0, 0,
        FONT_CHARSET(1), FONT_OUTPUT_PRECISION(0),
        FONT_CLIP_PRECISION(0), FONT_QUALITY(5),
        0u32, PCWSTR(face.as_ptr()),
    );
    let of = SelectObject(hdc, font_small.into());
    SetTextColor(hdc, COLORREF(0x00999999));
    let fw = wide(&st.info.filename);
    TextOutW(hdc, TEXT_X, 32, &fw[..fw.len() - 1]);

    // Elapsed time + hover hint
    let sub = if st.hovering {
        format!("{:.0}ms \u{00B7} click to open", st.info.elapsed_ms)
    } else {
        format!("{:.0}ms", st.info.elapsed_ms)
    };
    let ew = wide(&sub);
    SetTextColor(hdc, COLORREF(if st.hovering { 0x00888888 } else { 0x00666666 }));
    TextOutW(hdc, TEXT_X, 50, &ew[..ew.len() - 1]);

    SelectObject(hdc, of);
    let _ = DeleteObject(font_small.into());

    let _ = EndPaint(hwnd, &ps);
}

/// Check if cursor is inside the window rect.
unsafe fn is_cursor_over(hwnd: HWND) -> bool {
    let mut pt = POINT::default();
    if GetCursorPos(&mut pt).is_ok() {
        let mut rc = RECT::default();
        let _ = GetWindowRect(hwnd, &mut rc);
        pt.x >= rc.left && pt.x < rc.right && pt.y >= rc.top && pt.y < rc.bottom
    } else {
        false
    }
}

unsafe extern "system" fn toast_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cs = lp.0 as *const CREATESTRUCTW;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*cs).lpCreateParams as isize);

            // Auto-dismiss after 4 seconds
            let _ = SetTimer(Some(hwnd), TIMER_DISMISS, 4000, None);
            LRESULT(0)
        }

        WM_TIMER => {
            let id = wp.0;
            if id == TIMER_DISMISS {
                let _ = KillTimer(Some(hwnd), TIMER_DISMISS);
                let s = get_state(hwnd);
                if !s.is_null() {
                    (*s).fading = true;
                    let _ = SetTimer(Some(hwnd), TIMER_FADE, 30, None);
                }
            } else if id == TIMER_FADE {
                let s = get_state(hwnd);
                if !s.is_null() {
                    let st = &mut *s;
                    if st.alpha <= 15 {
                        let _ = KillTimer(Some(hwnd), TIMER_FADE);
                        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    } else {
                        st.alpha -= 15;
                        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), st.alpha, LWA_ALPHA);
                    }
                }
            } else if id == TIMER_HOVER {
                // Check if mouse left the window
                let s = get_state(hwnd);
                if !s.is_null() {
                    let st = &mut *s;
                    if !is_cursor_over(hwnd) {
                        let _ = KillTimer(Some(hwnd), TIMER_HOVER);
                        st.hovering = false;
                        let _ = InvalidateRect(Some(hwnd), None, false);
                        // Restart dismiss timer (shorter after hover)
                        let _ = SetTimer(Some(hwnd), TIMER_DISMISS, 2000, None);
                    }
                }
            }
            LRESULT(0)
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
            if !s.is_null() {
                let st = &mut *s;
                if !st.hovering {
                    st.hovering = true;
                    // Pause dismiss/fade while hovering
                    let _ = KillTimer(Some(hwnd), TIMER_DISMISS);
                    if st.fading {
                        let _ = KillTimer(Some(hwnd), TIMER_FADE);
                        st.fading = false;
                        st.alpha = 245;
                        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), st.alpha, LWA_ALPHA);
                    }
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    // Start polling for mouse leave
                    let _ = SetTimer(Some(hwnd), TIMER_HOVER, 100, None);
                }
            }
            LRESULT(0)
        }

        WM_SETCURSOR => {
            // Show hand cursor over the toast
            let cursor = LoadCursorW(None, IDC_HAND).unwrap_or_default();
            SetCursor(Some(cursor));
            LRESULT(1)
        }

        WM_LBUTTONDOWN => {
            // Click to open the image with the default viewer
            let s = get_state(hwnd);
            if !s.is_null() {
                let st = &*s;
                let path = &st.info.file_path;
                if !path.is_empty() {
                    let _ = std::process::Command::new("cmd")
                        .args(["/C", "start", "", path])
                        .spawn();
                }
            }
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            LRESULT(0)
        }

        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }

        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Show a toast notification in the bottom-right corner of the primary monitor.
/// Runs its own message loop and auto-dismisses. Call from a background thread.
pub fn show_toast(info: ToastInfo) {
    std::thread::spawn(move || {
        unsafe { run_toast(info) };
    });
}

unsafe fn run_toast(info: ToastInfo) {
    // Load thumbnail from the captured file (on this thread, before creating window)
    let thumbnail = load_thumbnail(&info.file_path);

    let hmod = GetModuleHandleW(None).ok();
    let hmod = match hmod {
        Some(h) => h,
        None => return,
    };
    let hinst = HINSTANCE(hmod.0);

    let cls = wide("HDRShotToast");
    let _ = UnregisterClassW(PCWSTR(cls.as_ptr()), Some(hinst));

    let wc = WNDCLASSEXW {
        cbSize: mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(toast_wnd_proc),
        hInstance: hinst,
        hCursor: HCURSOR::default(), // handled via WM_SETCURSOR
        hbrBackground: HBRUSH::default(),
        lpszClassName: PCWSTR(cls.as_ptr()),
        ..Default::default()
    };
    RegisterClassExW(&wc);

    // Get work area of primary monitor (excludes taskbar)
    let mut work_area = RECT::default();
    let _ = SystemParametersInfoW(
        SPI_GETWORKAREA,
        0,
        Some(&mut work_area as *mut RECT as *mut std::ffi::c_void),
        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
    );

    let x = work_area.right - TOAST_WIDTH - TOAST_MARGIN;
    let y = work_area.bottom - TOAST_HEIGHT - TOAST_MARGIN;

    let state = Box::new(ToastState {
        info,
        alpha: 255,
        fading: false,
        thumbnail,
        hovering: false,
    });
    let state_ptr = Box::into_raw(state);

    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE,
        PCWSTR(cls.as_ptr()),
        PCWSTR::null(),
        WS_POPUP | WS_VISIBLE,
        x,
        y,
        TOAST_WIDTH,
        TOAST_HEIGHT,
        None,
        None,
        Some(hinst),
        Some(state_ptr as *const std::ffi::c_void),
    );

    let hwnd = match hwnd {
        Ok(h) => h,
        Err(_) => {
            let _ = Box::from_raw(state_ptr);
            let _ = UnregisterClassW(PCWSTR(cls.as_ptr()), Some(hinst));
            return;
        }
    };

    // Set initial opacity
    let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 245, LWA_ALPHA);

    // Show without stealing focus
    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    // Cleanup
    let state = Box::from_raw(state_ptr);
    if let Some(ref thumb) = state.thumbnail {
        let _ = DeleteObject(thumb.hbitmap.into());
    }
    let _ = UnregisterClassW(PCWSTR(cls.as_ptr()), Some(hinst));
}
