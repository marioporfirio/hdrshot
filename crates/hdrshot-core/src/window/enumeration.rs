use anyhow::{Context, Result};
use serde::Serialize;
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetClassNameW, GetClientRect, GetWindowLongPtrW,
    GetWindowRect, GetWindowTextLengthW, GetWindowTextW, IsIconic, IsWindowVisible,
    GWL_EXSTYLE, GWL_STYLE, WS_DISABLED, WS_EX_TOOLWINDOW,
};

#[derive(Debug, Clone, Serialize)]
pub struct WindowInfo {
    pub hwnd: usize,
    pub title: String,
    pub class_name: String,
    pub rect: WindowRect,
}

#[derive(Debug, Clone, Serialize)]
pub struct WindowRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl WindowInfo {
    pub fn from_hwnd(hwnd: usize) -> Self {
        let h = HWND(hwnd as *mut _);
        let title_len = unsafe { GetWindowTextLengthW(h) };
        let title = if title_len > 0 {
            let mut buf = vec![0u16; (title_len + 1) as usize];
            let len = unsafe { GetWindowTextW(h, &mut buf) } as usize;
            String::from_utf16_lossy(&buf[..len])
        } else {
            String::new()
        };

        let mut class_buf = [0u16; 256];
        let class_len = unsafe { GetClassNameW(h, &mut class_buf) } as usize;
        let class_name = String::from_utf16_lossy(&class_buf[..class_len]);

        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(h, &mut r) };

        Self {
            hwnd,
            title,
            class_name,
            rect: WindowRect {
                x: r.left,
                y: r.top,
                width: (r.right - r.left).max(0) as u32,
                height: (r.bottom - r.top).max(0) as u32,
            },
        }
    }
}

pub fn enumerate_windows() -> Result<Vec<WindowInfo>> {
    let mut windows: Vec<WindowInfo> = Vec::new();

    unsafe {
        EnumWindows(Some(enum_window_callback), LPARAM(&mut windows as *mut _ as isize))
            .ok()
            .context("EnumWindows failed")?;
    }

    Ok(windows)
}

unsafe extern "system" fn enum_window_callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let windows = unsafe { &mut *(lparam.0 as *mut Vec<WindowInfo>) };

    if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return BOOL(1);
    }

    let title_len = unsafe { GetWindowTextLengthW(hwnd) };
    if title_len == 0 {
        return BOOL(1);
    }

    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    if (style & WS_DISABLED.0) != 0 {
        return BOOL(1);
    }

    let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    if (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
        return BOOL(1);
    }

    if is_cloaked(hwnd) {
        return BOOL(1);
    }

    if unsafe { IsIconic(hwnd) }.as_bool() {
        return BOOL(1);
    }

    let mut title_buf = vec![0u16; (title_len + 1) as usize];
    let len = unsafe { GetWindowTextW(hwnd, &mut title_buf) } as usize;
    let title = String::from_utf16_lossy(&title_buf[..len]);

    if should_skip_window(&title) {
        return BOOL(1);
    }

    let mut class_buf = [0u16; 256];
    let class_len = unsafe { GetClassNameW(hwnd, &mut class_buf) } as usize;
    let class_name = String::from_utf16_lossy(&class_buf[..class_len]);

    if should_skip_class(&class_name) {
        return BOOL(1);
    }

    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) }.is_ok() {
        let width = (rect.right - rect.left) as u32;
        let height = (rect.bottom - rect.top) as u32;
        if width > 0 && height > 0 {
            windows.push(WindowInfo {
                hwnd: hwnd.0 as usize,
                title,
                class_name,
                rect: WindowRect {
                    x: rect.left,
                    y: rect.top,
                    width,
                    height,
                },
            });
        }
    }

    BOOL(1)
}

fn should_skip_window(title: &str) -> bool {
    matches!(
        title,
        "Program Manager" | "Windows Input Experience" | "MSCTFIME UI"
    )
}

fn should_skip_class(class: &str) -> bool {
    matches!(
        class,
        "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Progman"
            | "WorkerW"
    )
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    let ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut std::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        )
    };
    ok.is_ok() && cloaked != 0
}

#[derive(Debug, Clone, Serialize)]
pub struct ControlInfo {
    pub hwnd: usize,
    pub label: String,
    pub class_name: String,
    pub rect: WindowRect,
}

pub fn get_client_rect_screen(hwnd: usize) -> Option<WindowRect> {
    let h = HWND(hwnd as *mut _);

    let mut cr = RECT::default();
    if unsafe { GetClientRect(h, &mut cr) }.is_err() {
        return None;
    }

    let client_w = (cr.right - cr.left).max(0) as u32;
    let client_h = (cr.bottom - cr.top).max(0) as u32;
    if client_w == 0 || client_h == 0 {
        return None;
    }

    let mut wr = RECT::default();
    if unsafe { GetWindowRect(h, &mut wr) }.is_err() {
        return None;
    }

    let win_w = (wr.right - wr.left) as u32;
    let win_h = (wr.bottom - wr.top) as u32;

    if client_w == win_w && client_h == win_h {
        return None;
    }

    let border = (win_w as i32 - client_w as i32) / 2;
    let title = win_h as i32 - client_h as i32 - border;

    Some(WindowRect {
        x: wr.left + border,
        y: wr.top + title.max(0),
        width: client_w,
        height: client_h,
    })
}

pub fn enumerate_all_controls() -> Result<Vec<ControlInfo>> {
    let windows = enumerate_windows()?;
    let mut controls = Vec::new();

    for win in &windows {
        controls.push(ControlInfo {
            hwnd: win.hwnd,
            label: win.title.clone(),
            class_name: win.class_name.clone(),
            rect: win.rect.clone(),
        });

        if let Some(cr) = get_client_rect_screen(win.hwnd) {
            if cr.x != win.rect.x
                || cr.y != win.rect.y
                || cr.width != win.rect.width
                || cr.height != win.rect.height
            {
                controls.push(ControlInfo {
                    hwnd: win.hwnd,
                    label: format!("{} [client]", win.title),
                    class_name: win.class_name.clone(),
                    rect: cr,
                });
            }
        }

        unsafe {
            let _ = EnumChildWindows(
                Some(HWND(win.hwnd as *mut _)),
                Some(enum_child_callback),
                LPARAM(&mut controls as *mut _ as isize),
            );
        }
    }

    controls.sort_by_key(|c| c.rect.width as u64 * c.rect.height as u64);
    Ok(controls)
}

/// A zone within a window, organized into depth levels for hierarchical selection.
/// Level 0 = full window, level 1 = titlebar / client / toolbar bands,
/// level 2 = direct child controls.
#[derive(Debug, Clone, Serialize)]
pub struct WindowZone {
    pub hwnd: usize,
    /// The top-level window this zone belongs to (same as hwnd for depth 0).
    pub parent_hwnd: usize,
    pub label: String,
    pub rect: WindowRect,
    pub depth: u32,
}

/// Build a hierarchical list of zones for all visible windows, including the
/// taskbar. Each zone carries `parent_hwnd` so the overlay can filter zones
/// to only the window the cursor is over.
///
/// Depth 0: the full window rectangle.
/// Depth 1: structural sub-regions — title bar, toolbar band, client area.
///          For windows where the client rect equals the window rect (borderless /
///          UWP), we split into horizontal bands using first-level child positions.
/// Depth 2: individual first-level child windows (not recursed further).
pub fn enumerate_window_zones() -> Result<Vec<WindowZone>> {
    let mut windows = enumerate_windows()?;

    // Also include the taskbar (Shell_TrayWnd) which enumerate_windows skips
    unsafe {
        let mut taskbar_windows: Vec<WindowInfo> = Vec::new();
        let _ = EnumWindows(
            Some(enum_taskbar_callback),
            LPARAM(&mut taskbar_windows as *mut _ as isize),
        );
        windows.extend(taskbar_windows);
    }

    let mut zones = Vec::new();

    for win in &windows {
        let parent = win.hwnd;

        // Depth 0: full window
        zones.push(WindowZone {
            hwnd: win.hwnd,
            parent_hwnd: parent,
            label: win.title.clone(),
            rect: win.rect.clone(),
            depth: 0,
        });

        let h = HWND(win.hwnd as *mut _);

        // Collect direct children for this window
        let mut children: Vec<ControlInfo> = Vec::new();
        unsafe {
            let _ = EnumChildWindows(
                Some(h),
                Some(enum_direct_child_callback),
                LPARAM(&mut children as *mut _ as isize),
            );
        }

        // Clamp children to parent bounds
        for child in &mut children {
            let cl = child.rect.x.max(win.rect.x);
            let ct = child.rect.y.max(win.rect.y);
            let cr = (child.rect.x + child.rect.width as i32)
                .min(win.rect.x + win.rect.width as i32);
            let cb = (child.rect.y + child.rect.height as i32)
                .min(win.rect.y + win.rect.height as i32);
            child.rect.x = cl;
            child.rect.y = ct;
            child.rect.width = (cr - cl).max(0) as u32;
            child.rect.height = (cb - ct).max(0) as u32;
        }
        children.retain(|c| c.rect.width >= 10 && c.rect.height >= 10);

        // Depth 1: structural bands
        if let Some(cr) = get_client_rect_screen(win.hwnd) {
            let has_titlebar = cr.y > win.rect.y;
            let titlebar_height = cr.y - win.rect.y;

            if has_titlebar && titlebar_height > 4 {
                zones.push(WindowZone {
                    hwnd: win.hwnd,
                    parent_hwnd: parent,
                    label: "Title bar".into(),
                    rect: WindowRect {
                        x: win.rect.x,
                        y: win.rect.y,
                        width: win.rect.width,
                        height: titlebar_height as u32,
                    },
                    depth: 1,
                });
            }

            if cr.width > 0 && cr.height > 0
                && (cr.x != win.rect.x || cr.y != win.rect.y
                    || cr.width != win.rect.width || cr.height != win.rect.height)
            {
                let toolbar_bottom = detect_toolbar_bottom(&children, &cr);

                if toolbar_bottom > cr.y && (toolbar_bottom - cr.y) > 8 {
                    let tb_h = (toolbar_bottom - cr.y) as u32;
                    zones.push(WindowZone {
                        hwnd: win.hwnd,
                        parent_hwnd: parent,
                        label: "Toolbar".into(),
                        rect: WindowRect {
                            x: cr.x,
                            y: cr.y,
                            width: cr.width,
                            height: tb_h,
                        },
                        depth: 1,
                    });

                    let content_h = cr.height.saturating_sub(tb_h);
                    if content_h > 10 {
                        zones.push(WindowZone {
                            hwnd: win.hwnd,
                            parent_hwnd: parent,
                            label: "Content".into(),
                            rect: WindowRect {
                                x: cr.x,
                                y: toolbar_bottom,
                                width: cr.width,
                                height: content_h,
                            },
                            depth: 1,
                        });
                    }
                } else {
                    zones.push(WindowZone {
                        hwnd: win.hwnd,
                        parent_hwnd: parent,
                        label: "Client area".into(),
                        rect: cr,
                        depth: 1,
                    });
                }
            }
        } else {
            let toolbar_bottom = detect_toolbar_bottom_borderless(&children, &win.rect);
            if toolbar_bottom > win.rect.y && (toolbar_bottom - win.rect.y) > 8 {
                let tb_h = (toolbar_bottom - win.rect.y) as u32;
                zones.push(WindowZone {
                    hwnd: win.hwnd,
                    parent_hwnd: parent,
                    label: "Toolbar".into(),
                    rect: WindowRect {
                        x: win.rect.x,
                        y: win.rect.y,
                        width: win.rect.width,
                        height: tb_h,
                    },
                    depth: 1,
                });
                let content_h = win.rect.height.saturating_sub(tb_h);
                if content_h > 10 {
                    zones.push(WindowZone {
                        hwnd: win.hwnd,
                        parent_hwnd: parent,
                        label: "Content".into(),
                        rect: WindowRect {
                            x: win.rect.x,
                            y: toolbar_bottom,
                            width: win.rect.width,
                            height: content_h,
                        },
                        depth: 1,
                    });
                }
            }
        }

        // Depth 2: individual child controls (only sizable ones)
        for child in &children {
            zones.push(WindowZone {
                hwnd: child.hwnd,
                parent_hwnd: parent,
                label: child.label.clone(),
                rect: child.rect.clone(),
                depth: 2,
            });
        }
    }

    Ok(zones)
}

/// Callback that only picks up taskbar windows (Shell_TrayWnd / Shell_SecondaryTrayWnd).
unsafe extern "system" fn enum_taskbar_callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let windows = unsafe { &mut *(lparam.0 as *mut Vec<WindowInfo>) };

    if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return BOOL(1);
    }

    let mut class_buf = [0u16; 256];
    let class_len = unsafe { GetClassNameW(hwnd, &mut class_buf) } as usize;
    let class_name = String::from_utf16_lossy(&class_buf[..class_len]);

    if class_name != "Shell_TrayWnd" && class_name != "Shell_SecondaryTrayWnd" {
        return BOOL(1);
    }

    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) }.is_ok() {
        let width = (rect.right - rect.left).max(0) as u32;
        let height = (rect.bottom - rect.top).max(0) as u32;
        if width > 0 && height > 0 {
            windows.push(WindowInfo {
                hwnd: hwnd.0 as usize,
                title: "Taskbar".into(),
                class_name,
                rect: WindowRect {
                    x: rect.left,
                    y: rect.top,
                    width,
                    height,
                },
            });
        }
    }

    BOOL(1)
}

/// Detect the bottom edge of a "toolbar" region at the top of the client area.
/// Looks for children that are horizontally wide and positioned at the top.
fn detect_toolbar_bottom(children: &[ControlInfo], client: &WindowRect) -> i32 {
    let client_w = client.width as i32;
    let min_toolbar_w = client_w * 60 / 100; // child must span at least 60% of width

    // Find children near the top of the client area that look like toolbar rows
    let mut band_bottom = client.y;
    let scan_limit = client.y + (client.height as i32) / 3; // only scan top third

    for child in children {
        let cy_top = child.rect.y;
        let cy_bottom = child.rect.y + child.rect.height as i32;
        let cw = child.rect.width as i32;

        // Child must be near the current band bottom (within 5px gap)
        // and span a good portion of the width
        if cy_top <= band_bottom + 5 && cy_top < scan_limit && cw >= min_toolbar_w {
            band_bottom = band_bottom.max(cy_bottom);
        }
    }

    // Also check for clusters of small children in a horizontal row near the top
    // (like individual toolbar buttons)
    let row_threshold = client.y + 80; // look within first 80px of client
    let mut max_cluster_bottom = band_bottom;
    for child in children {
        let cy_top = child.rect.y;
        let cy_bottom = child.rect.y + child.rect.height as i32;
        let ch = child.rect.height;
        if cy_top < row_threshold && ch < 60 && cy_bottom > max_cluster_bottom {
            // Count how many siblings share roughly the same Y position
            let same_row = children.iter().filter(|c| {
                (c.rect.y - cy_top).abs() < 8 && c.rect.height < 60
            }).count();
            if same_row >= 2 {
                max_cluster_bottom = cy_bottom;
            }
        }
    }

    max_cluster_bottom
}

/// Same heuristic for borderless windows where client rect == window rect.
fn detect_toolbar_bottom_borderless(children: &[ControlInfo], win: &WindowRect) -> i32 {
    let win_w = win.width as i32;
    let min_toolbar_w = win_w * 60 / 100;

    let mut band_bottom = win.y;
    let scan_limit = win.y + (win.height as i32) / 3;

    for child in children {
        let cy_top = child.rect.y;
        let cy_bottom = child.rect.y + child.rect.height as i32;
        let cw = child.rect.width as i32;

        if cy_top <= band_bottom + 5 && cy_top < scan_limit && cw >= min_toolbar_w {
            band_bottom = band_bottom.max(cy_bottom);
        }
    }

    let row_threshold = win.y + 80;
    let mut max_cluster_bottom = band_bottom;
    for child in children {
        let cy_top = child.rect.y;
        let cy_bottom = child.rect.y + child.rect.height as i32;
        let ch = child.rect.height;
        if cy_top < row_threshold && ch < 60 && cy_bottom > max_cluster_bottom {
            let same_row = children.iter().filter(|c| {
                (c.rect.y - cy_top).abs() < 8 && c.rect.height < 60
            }).count();
            if same_row >= 2 {
                max_cluster_bottom = cy_bottom;
            }
        }
    }

    max_cluster_bottom
}

unsafe extern "system" fn enum_child_callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let controls = unsafe { &mut *(lparam.0 as *mut Vec<ControlInfo>) };

    if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return BOOL(1);
    }

    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err() {
        return BOOL(1);
    }

    let width = (rect.right - rect.left).max(0) as u32;
    let height = (rect.bottom - rect.top).max(0) as u32;
    if width < 10 || height < 10 {
        return BOOL(1);
    }

    let title_len = unsafe { GetWindowTextLengthW(hwnd) };
    let title = if title_len > 0 {
        let mut buf = vec![0u16; (title_len + 1) as usize];
        let len = unsafe { GetWindowTextW(hwnd, &mut buf) } as usize;
        String::from_utf16_lossy(&buf[..len])
    } else {
        String::new()
    };

    let mut class_buf = [0u16; 256];
    let class_len = unsafe { GetClassNameW(hwnd, &mut class_buf) } as usize;
    let class_name = String::from_utf16_lossy(&class_buf[..class_len]);

    let label = if title.is_empty() {
        class_name.clone()
    } else {
        title
    };

    controls.push(ControlInfo {
        hwnd: hwnd.0 as usize,
        label,
        class_name,
        rect: WindowRect {
            x: rect.left,
            y: rect.top,
            width,
            height,
        },
    });

    BOOL(1)
}

/// Like `enum_child_callback` but only collects *direct* children of the parent.
/// `EnumChildWindows` iterates recursively, so we skip any hwnd whose
/// immediate parent differs from the window we started from.
///
/// We pass a `(parent_hwnd, &mut Vec)` pair as lparam.
unsafe extern "system" fn enum_direct_child_callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let pair = unsafe { &mut *(lparam.0 as *mut Vec<ControlInfo>) };

    if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return BOOL(1);
    }

    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err() {
        return BOOL(1);
    }

    let width = (rect.right - rect.left).max(0) as u32;
    let height = (rect.bottom - rect.top).max(0) as u32;
    if width < 30 || height < 20 {
        return BOOL(1);
    }

    let title_len = unsafe { GetWindowTextLengthW(hwnd) };
    let title = if title_len > 0 {
        let mut buf = vec![0u16; (title_len + 1) as usize];
        let len = unsafe { GetWindowTextW(hwnd, &mut buf) } as usize;
        String::from_utf16_lossy(&buf[..len])
    } else {
        String::new()
    };

    let mut class_buf = [0u16; 256];
    let class_len = unsafe { GetClassNameW(hwnd, &mut class_buf) } as usize;
    let class_name = String::from_utf16_lossy(&class_buf[..class_len]);

    let label = if title.is_empty() {
        class_name.clone()
    } else {
        title
    };

    pair.push(ControlInfo {
        hwnd: hwnd.0 as usize,
        label,
        class_name,
        rect: WindowRect {
            x: rect.left,
            y: rect.top,
            width,
            height,
        },
    });

    BOOL(1)
}
