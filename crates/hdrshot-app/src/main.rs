#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::Mutex;

use base64::Engine as _;
use hdrshot_core::capture::{capture_monitor_by_info, capture_window as core_capture_window, window_monitor_info, CaptureFrame, PixelFormat};
use hdrshot_core::hdr::{ToneMapAlgorithm, ToneMapParams, tone_map_frame};
use hdrshot_core::monitor::{detect_monitors, MonitorInfo, MonitorRect};
use hdrshot_core::output::{save_image, OutputFormat, SaveParams};
use hdrshot_core::window::{enumerate_window_zones, enumerate_windows, WindowInfo};
use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager, State};
use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut};

mod capture_feedback;
mod control_overlay;
mod region_overlay;
mod scroll_capture;
mod toast_window;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct HotkeyConfig {
    fullscreen: String,
    window: String,
    region: String,
    #[serde(default)]
    control: String,
    #[serde(default)]
    scroll: String,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            fullscreen: "PrintScreen".to_string(),
            window: "Alt+PrintScreen".to_string(),
            region: "Ctrl+Shift+PrintScreen".to_string(),
            control: String::new(),
            scroll: String::new(),
        }
    }
}

/// Parse a hotkey string like "Ctrl+Shift+PrintScreen" into a Shortcut.
fn parse_hotkey(s: &str) -> Result<Shortcut, String> {
    let parts: Vec<&str> = s.split('+').collect();
    let mut mods: Option<Modifiers> = None;
    let key_str = parts.last().ok_or("Empty hotkey")?;

    for &part in &parts[..parts.len() - 1] {
        let m = match part.to_lowercase().as_str() {
            "ctrl" | "control" => Modifiers::CONTROL,
            "alt" => Modifiers::ALT,
            "shift" => Modifiers::SHIFT,
            "super" | "win" | "meta" => Modifiers::SUPER,
            _ => return Err(format!("Unknown modifier: {part}")),
        };
        mods = Some(mods.map_or(m, |existing| existing | m));
    }

    let code = parse_key_code(key_str)
        .ok_or_else(|| format!("Unknown key: {key_str}"))?;

    Ok(Shortcut::new(mods, code))
}

fn parse_key_code(s: &str) -> Option<Code> {
    match s.to_lowercase().as_str() {
        "printscreen" | "prtsc" | "print" => Some(Code::PrintScreen),
        "f1" => Some(Code::F1),
        "f2" => Some(Code::F2),
        "f3" => Some(Code::F3),
        "f4" => Some(Code::F4),
        "f5" => Some(Code::F5),
        "f6" => Some(Code::F6),
        "f7" => Some(Code::F7),
        "f8" => Some(Code::F8),
        "f9" => Some(Code::F9),
        "f10" => Some(Code::F10),
        "f11" => Some(Code::F11),
        "f12" => Some(Code::F12),
        "a" => Some(Code::KeyA),
        "b" => Some(Code::KeyB),
        "c" => Some(Code::KeyC),
        "d" => Some(Code::KeyD),
        "e" => Some(Code::KeyE),
        "f" => Some(Code::KeyF),
        "g" => Some(Code::KeyG),
        "h" => Some(Code::KeyH),
        "i" => Some(Code::KeyI),
        "j" => Some(Code::KeyJ),
        "k" => Some(Code::KeyK),
        "l" => Some(Code::KeyL),
        "m" => Some(Code::KeyM),
        "n" => Some(Code::KeyN),
        "o" => Some(Code::KeyO),
        "p" => Some(Code::KeyP),
        "q" => Some(Code::KeyQ),
        "r" => Some(Code::KeyR),
        "s" => Some(Code::KeyS),
        "t" => Some(Code::KeyT),
        "u" => Some(Code::KeyU),
        "v" => Some(Code::KeyV),
        "w" => Some(Code::KeyW),
        "x" => Some(Code::KeyX),
        "y" => Some(Code::KeyY),
        "z" => Some(Code::KeyZ),
        "0" | "digit0" => Some(Code::Digit0),
        "1" | "digit1" => Some(Code::Digit1),
        "2" | "digit2" => Some(Code::Digit2),
        "3" | "digit3" => Some(Code::Digit3),
        "4" | "digit4" => Some(Code::Digit4),
        "5" | "digit5" => Some(Code::Digit5),
        "6" | "digit6" => Some(Code::Digit6),
        "7" | "digit7" => Some(Code::Digit7),
        "8" | "digit8" => Some(Code::Digit8),
        "9" | "digit9" => Some(Code::Digit9),
        "space" => Some(Code::Space),
        "enter" | "return" => Some(Code::Enter),
        "escape" | "esc" => Some(Code::Escape),
        "tab" => Some(Code::Tab),
        "backspace" => Some(Code::Backspace),
        "delete" => Some(Code::Delete),
        "insert" => Some(Code::Insert),
        "home" => Some(Code::Home),
        "end" => Some(Code::End),
        "pageup" => Some(Code::PageUp),
        "pagedown" => Some(Code::PageDown),
        "arrowup" | "up" => Some(Code::ArrowUp),
        "arrowdown" | "down" => Some(Code::ArrowDown),
        "arrowleft" | "left" => Some(Code::ArrowLeft),
        "arrowright" | "right" => Some(Code::ArrowRight),
        "numpad0" => Some(Code::Numpad0),
        "numpad1" => Some(Code::Numpad1),
        "numpad2" => Some(Code::Numpad2),
        "numpad3" => Some(Code::Numpad3),
        "numpad4" => Some(Code::Numpad4),
        "numpad5" => Some(Code::Numpad5),
        "numpad6" => Some(Code::Numpad6),
        "numpad7" => Some(Code::Numpad7),
        "numpad8" => Some(Code::Numpad8),
        "numpad9" => Some(Code::Numpad9),
        "scrolllock" => Some(Code::ScrollLock),
        "pause" => Some(Code::Pause),
        _ => None,
    }
}

/// Detect which monitor the cursor is currently on, returning its index
/// in the list from `detect_monitors()`. Falls back to None (primary) on error.
fn get_cursor_monitor_index() -> Option<usize> {
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    use windows::Win32::Foundation::POINT;

    let mut pt = POINT { x: 0, y: 0 };
    let ok = unsafe { GetCursorPos(&mut pt) };
    if !ok.is_ok() {
        return None;
    }

    let monitors = detect_monitors().ok()?;
    // Find the monitor that contains the cursor position
    for (i, m) in monitors.iter().enumerate() {
        let r = &m.rect;
        if pt.x >= r.x && pt.x < r.x + r.width as i32
            && pt.y >= r.y && pt.y < r.y + r.height as i32
        {
            return Some(i);
        }
    }

    None // Fallback to primary
}

/// Status of a single hotkey registration attempt, returned to the frontend.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct HotkeyStatus {
    action: String,
    hotkey: String,
    registered: bool,
    error: Option<String>,
}

/// Registered hotkey state — maps each Shortcut to its action.
#[derive(Debug, Clone)]
enum HotkeyAction {
    Fullscreen,
    Window,
    Region,
    Control,
    Scroll,
}

struct RegisteredHotkeys {
    mappings: Vec<(Shortcut, HotkeyAction)>,
    statuses: Vec<HotkeyStatus>,
}

impl Default for RegisteredHotkeys {
    fn default() -> Self {
        Self {
            mappings: Vec::new(),
            statuses: Vec::new(),
        }
    }
}

// ─── Editor State ───────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CropRegion {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

struct EditorState {
    /// The raw captured frame being edited (None if editor not active)
    frame: Option<CaptureFrame>,
    /// SDR white nits detected for this frame
    sdr_white_nits: Option<f32>,
    /// Current crop region (None = full frame)
    crop: Option<CropRegion>,
    /// Rotation in 90-degree increments (0, 90, 180, 270)
    rotation: u16,
    /// Horizontal flip
    flip_h: bool,
    /// Vertical flip
    flip_v: bool,
}

impl Default for EditorState {
    fn default() -> Self {
        Self {
            frame: None,
            sdr_white_nits: None,
            crop: None,
            rotation: 0,
            flip_h: false,
            flip_v: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EditorPreviewParams {
    algorithm: ToneMapAlgorithm,
    exposure: f32,
    saturation: f32,
    /// Max dimension for preview (resize to fit, for speed)
    max_preview_size: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EditorExportParams {
    format: OutputFormat,
    quality: u8,
    algorithm: ToneMapAlgorithm,
    exposure: f32,
    saturation: f32,
}

#[derive(Debug, Clone, Serialize)]
struct EditorInfo {
    width: u32,
    height: u32,
    is_hdr: bool,
    sdr_white_nits: Option<f32>,
}

#[derive(Debug, Clone, Serialize)]
struct HistogramData {
    /// 256 bins for R, G, B channels
    r: Vec<u32>,
    g: Vec<u32>,
    b: Vec<u32>,
    /// Luminance histogram (256 bins)
    lum: Vec<u32>,
}

// ─── Region Presets ─────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RegionPreset {
    name: String,
    /// Absolute screen coordinates (virtual desktop)
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AppSettings {
    output_dir: String,
    algorithm: ToneMapAlgorithm,
    exposure: f32,
    auto_copy_clipboard: bool,
    #[serde(default = "default_crosshair_thickness")]
    crosshair_thickness: f32,
    #[serde(default = "default_magnifier_shape")]
    magnifier_shape: String,
    #[serde(default)]
    hotkeys: HotkeyConfig,
    #[serde(default)]
    launch_at_startup: bool,
    #[serde(default = "default_true")]
    close_to_tray: bool,
    #[serde(default)]
    output_format: OutputFormat,
    #[serde(default = "default_jpeg_quality")]
    jpeg_quality: u8,
    #[serde(default)]
    region_presets: Vec<RegionPreset>,
    #[serde(default = "default_language")]
    language: String,
    #[serde(default = "default_capture_destination")]
    capture_destination: String,
    #[serde(default)]
    high_contrast: bool,
}

fn default_capture_destination() -> String { "file".to_string() }
fn default_crosshair_thickness() -> f32 { 1.0 }
fn default_magnifier_shape() -> String { "square".to_string() }
fn default_true() -> bool { true }
fn default_jpeg_quality() -> u8 { 90 }
fn default_language() -> String { "en".to_string() }

impl Default for AppSettings {
    fn default() -> Self {
        let pictures = dirs_next::picture_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("HDRShot");
        Self {
            output_dir: pictures.to_string_lossy().to_string(),
            algorithm: ToneMapAlgorithm::ReinhardExtended,
            exposure: 0.0,
            auto_copy_clipboard: false,
            crosshair_thickness: 1.0,
            magnifier_shape: "square".to_string(),
            hotkeys: HotkeyConfig::default(),
            launch_at_startup: false,
            close_to_tray: true,
            output_format: OutputFormat::Png,
            jpeg_quality: 90,
            region_presets: Vec::new(),
            language: "en".to_string(),
            capture_destination: "file".to_string(),
            high_contrast: false,
        }
    }
}

impl AppSettings {
    fn config_path() -> PathBuf {
        dirs_next::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("hdrshot")
            .join("settings.json")
    }

    fn load() -> Self {
        let path = Self::config_path();
        match std::fs::read_to_string(&path) {
            Ok(json) => serde_json::from_str(&json).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    fn save(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(&path, json);
        }
    }
}

/// Set or remove HDRShot from Windows startup (HKCU\Software\Microsoft\Windows\CurrentVersion\Run)
fn set_windows_startup(enable: bool) {
    use windows::Win32::System::Registry::{
        RegOpenKeyExW, RegSetValueExW, RegDeleteValueW, RegCloseKey,
        HKEY_CURRENT_USER, KEY_WRITE, REG_SZ,
    };
    use windows::core::PCWSTR;

    let sub_key: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Run\0"
        .encode_utf16().collect();
    let value_name: Vec<u16> = "HDRShot\0".encode_utf16().collect();

    unsafe {
        let mut hkey = windows::Win32::System::Registry::HKEY::default();
        let result = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_key.as_ptr()),
            None,
            KEY_WRITE,
            &mut hkey,
        );
        if result.is_err() {
            tracing::error!("Failed to open startup registry key: {:?}", result);
            return;
        }

        if enable {
            // Get current exe path
            let exe_path = std::env::current_exe().unwrap_or_default();
            let exe_str = format!("\"{}\" --minimized\0", exe_path.display());
            let exe_wide: Vec<u16> = exe_str.encode_utf16().collect();
            let _ = RegSetValueExW(
                hkey,
                PCWSTR(value_name.as_ptr()),
                None,
                REG_SZ,
                Some(std::slice::from_raw_parts(
                    exe_wide.as_ptr() as *const u8,
                    exe_wide.len() * 2,
                )),
            );
            tracing::info!("Added HDRShot to Windows startup");
        } else {
            let _ = RegDeleteValueW(hkey, PCWSTR(value_name.as_ptr()));
            tracing::info!("Removed HDRShot from Windows startup");
        }

        let _ = RegCloseKey(hkey);
    }
}

#[derive(Debug, Clone, Serialize)]
struct CaptureResult {
    path: String,
    width: u32,
    height: u32,
    is_hdr: bool,
    sdr_white_nits: Option<f32>,
    elapsed_ms: f64,
}


/// Build the output filename with the correct extension for the selected format.
fn make_output_filename(settings: &AppSettings, prefix: &str) -> String {
    let ext = settings.output_format.extension();
    format!(
        "{}_{}.{}",
        prefix,
        chrono::Local::now().format("%Y%m%d_%H%M%S"),
        ext,
    )
}

/// Save a capture frame using the user's configured format and quality.
///
/// Returns the path of the main *viewable* file (for toast / clipboard).
/// When an HDR format (EXR/HDR) is selected:
///   • SDR capture → saves as PNG instead (HDR formats have no benefit for SDR).
///   • HDR capture → saves the HDR file **and** a tone-mapped PNG companion.
fn save_capture(
    frame: &CaptureFrame,
    path: &std::path::Path,
    settings: &AppSettings,
    sdr_white_nits: Option<f32>,
) -> Result<std::path::PathBuf, String> {
    let tone_params = ToneMapParams {
        algorithm: settings.algorithm,
        exposure: settings.exposure,
        sdr_white_nits: sdr_white_nits.unwrap_or(0.0),
        ..Default::default()
    };

    // HDR format handling (EXR / Radiance HDR)
    if settings.output_format.is_hdr_format() {
        let fmt_name = settings.output_format.extension().to_uppercase();

        if frame.is_hdr() {
            // HDR capture → save raw HDR file + tone-mapped PNG companion
            let hdr_params = SaveParams {
                format: settings.output_format,
                tone_map: Some(&tone_params),
                quality: settings.jpeg_quality,
            };
            save_image(frame, path, &hdr_params).map_err(|e| e.to_string())?;
            tracing::info!("Saved HDR {} → {}", fmt_name, path.display());

            let png_path = path.with_extension("png");
            let png_params = SaveParams {
                format: OutputFormat::Png,
                tone_map: Some(&tone_params),
                quality: settings.jpeg_quality,
            };
            save_image(frame, &png_path, &png_params).map_err(|e| e.to_string())?;
            tracing::info!("Saved tone-mapped companion → {}", png_path.display());

            return Ok(png_path);
        } else {
            // SDR capture → save as PNG (HDR format is useless for SDR data)
            let png_path = path.with_extension("png");
            let png_params = SaveParams {
                format: OutputFormat::Png,
                tone_map: Some(&tone_params),
                quality: settings.jpeg_quality,
            };
            save_image(frame, &png_path, &png_params).map_err(|e| e.to_string())?;
            tracing::info!("SDR capture with {} selected → saved as PNG: {}", fmt_name, png_path.display());
            return Ok(png_path);
        }
    }

    // Normal format
    let save_params = SaveParams {
        format: settings.output_format,
        tone_map: Some(&tone_params),
        quality: settings.jpeg_quality,
    };
    save_image(frame, path, &save_params).map_err(|e| e.to_string())?;
    Ok(path.to_path_buf())
}

/// Send capture feedback: sound, flash, and native toast notification.
fn send_capture_feedback(result: &CaptureResult, copied: bool) {
    capture_feedback::play_capture_sound();
    capture_feedback::flash_screen();

    let filename = result
        .path
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(&result.path)
        .to_string();

    toast_window::show_toast(toast_window::ToastInfo {
        width: result.width,
        height: result.height,
        is_hdr: result.is_hdr,
        filename,
        elapsed_ms: result.elapsed_ms,
        copied,
        file_path: result.path.clone(),
    });
}

#[tauri::command]
fn list_monitors() -> Result<Vec<MonitorInfo>, String> {
    detect_monitors().map_err(|e| e.to_string())
}

fn do_capture(
    monitor_index: Option<usize>,
    settings: &AppSettings,
    editor_state: Option<&Mutex<EditorState>>,
) -> Result<CaptureResult, String> {
    let monitors = detect_monitors().map_err(|e| e.to_string())?;

    let idx = match monitor_index {
        Some(i) => {
            if i >= monitors.len() {
                return Err(format!(
                    "Monitor index {} out of range (have {})",
                    i,
                    monitors.len()
                ));
            }
            i
        }
        None => monitors.iter().position(|m| m.is_primary).unwrap_or(0),
    };

    let monitor = &monitors[idx];
    let sdr_white_nits = monitor.sdr_white_scrgb.map(|s| s * 80.0);

    let start = std::time::Instant::now();
    let frame = capture_monitor_by_info(monitor).map_err(|e| e.to_string())?;

    // Capture metadata before potential move
    let frame_width = frame.width;
    let frame_height = frame.height;
    let frame_is_hdr = frame.is_hdr();

    let dest = &settings.capture_destination;
    let save_to_file = dest == "file" || dest == "file+editor" || dest.is_empty();

    // Save to file first (uses reference)
    let viewable_path = if save_to_file {
        let out_dir = PathBuf::from(&settings.output_dir);
        std::fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;

        let filename = make_output_filename(settings, "HDRShot");
        let path = out_dir.join(&filename);

        let vp = save_capture(&frame, &path, settings, sdr_white_nits)?;

        if settings.auto_copy_clipboard {
            copy_to_clipboard(&vp);
        }
        vp
    } else {
        PathBuf::from("")
    };

    // Always store in editor so the "Edit" button in toast works
    if let Some(es) = editor_state {
        store_frame_in_editor(frame, sdr_white_nits, es);
    }

    let total_ms = start.elapsed().as_secs_f64() * 1000.0;

    tracing::info!(
        "Captured {}x{} -> {} in {:.0}ms",
        frame_width,
        frame_height,
        viewable_path.display(),
        total_ms,
    );

    Ok(CaptureResult {
        path: viewable_path.to_string_lossy().to_string(),
        width: frame_width,
        height: frame_height,
        is_hdr: frame_is_hdr,
        sdr_white_nits,
        elapsed_ms: total_ms,
    })
}

fn copy_to_clipboard(path: &std::path::Path) {
    match image::open(path) {
        Ok(img) => {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            let img_data = arboard::ImageData {
                width: w as usize,
                height: h as usize,
                bytes: rgba.into_raw().into(),
            };
            match arboard::Clipboard::new() {
                Ok(mut clipboard) => {
                    if let Err(e) = clipboard.set_image(img_data) {
                        tracing::warn!("Failed to copy to clipboard: {e}");
                    } else {
                        tracing::info!("Copied to clipboard");
                    }
                }
                Err(e) => tracing::warn!("Failed to open clipboard: {e}"),
            }
        }
        Err(e) => tracing::warn!("Failed to read image for clipboard: {e}"),
    }
}

#[tauri::command]
fn capture_screen(
    monitor_index: Option<usize>,
    settings: State<'_, Mutex<AppSettings>>,
    editor_state: State<'_, Mutex<EditorState>>,
) -> Result<CaptureResult, String> {
    let settings = settings.lock().unwrap().clone();
    let result = do_capture(monitor_index, &settings, Some(&editor_state))?;
    send_capture_feedback(&result, settings.auto_copy_clipboard);
    Ok(result)
}

#[tauri::command]
fn get_settings(settings: State<'_, Mutex<AppSettings>>) -> AppSettings {
    settings.lock().unwrap().clone()
}

#[tauri::command]
fn update_settings(
    new_settings: AppSettings,
    settings: State<'_, Mutex<AppSettings>>,
) -> Result<(), String> {
    // Validate output directory
    if new_settings.output_dir.trim().is_empty() {
        return Err("Output directory cannot be empty".to_string());
    }

    // Try to create output dir early so the user gets feedback now, not at capture time
    let out_dir = PathBuf::from(&new_settings.output_dir);
    if let Err(e) = std::fs::create_dir_all(&out_dir) {
        return Err(format!("Cannot create output directory: {e}"));
    }

    // Check if launch_at_startup changed
    let old_startup = {
        let s = settings.lock().unwrap();
        s.launch_at_startup
    };
    if new_settings.launch_at_startup != old_startup {
        set_windows_startup(new_settings.launch_at_startup);
    }

    new_settings.save();
    let mut s = settings.lock().unwrap();
    *s = new_settings;
    Ok(())
}

#[tauri::command]
fn list_windows() -> Result<Vec<WindowInfo>, String> {
    enumerate_windows().map_err(|e| e.to_string())
}

#[tauri::command]
fn capture_window_cmd(
    hwnd: usize,
    settings: State<'_, Mutex<AppSettings>>,
    editor_state: State<'_, Mutex<EditorState>>,
) -> Result<CaptureResult, String> {
    let settings = settings.lock().unwrap().clone();
    let result = do_capture_window(hwnd, &settings, Some(&editor_state))?;
    send_capture_feedback(&result, settings.auto_copy_clipboard);
    Ok(result)
}

fn do_capture_window(hwnd: usize, settings: &AppSettings, editor_state: Option<&Mutex<EditorState>>) -> Result<CaptureResult, String> {
    let window_info = WindowInfo::from_hwnd(hwnd);

    let monitor = window_monitor_info(&window_info);
    let sdr_white_nits = monitor
        .as_ref()
        .and_then(|m| m.sdr_white_scrgb.map(|s| s * 80.0));

    let start = std::time::Instant::now();
    let frame = core_capture_window(&window_info).map_err(|e| e.to_string())?;

    // Capture metadata before potential move
    let frame_width = frame.width;
    let frame_height = frame.height;
    let frame_is_hdr = frame.is_hdr();

    let out_dir = PathBuf::from(&settings.output_dir);
    std::fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;

    let filename = make_output_filename(settings, "HDRShot");
    let path = out_dir.join(&filename);

    let viewable_path = save_capture(&frame, &path, settings, sdr_white_nits)?;
    let total_ms = start.elapsed().as_secs_f64() * 1000.0;

    if settings.auto_copy_clipboard {
        copy_to_clipboard(&viewable_path);
    }

    // Always store in editor so the "Edit" button works
    if let Some(es) = editor_state {
        store_frame_in_editor(frame, sdr_white_nits, es);
    }

    tracing::info!(
        "Window captured {}x{} -> {} in {:.0}ms",
        frame_width,
        frame_height,
        viewable_path.display(),
        total_ms,
    );

    Ok(CaptureResult {
        path: viewable_path.to_string_lossy().to_string(),
        width: frame_width,
        height: frame_height,
        is_hdr: frame_is_hdr,
        sdr_white_nits,
        elapsed_ms: total_ms,
    })
}

/// Per-monitor captured frame and metadata
struct MonitorCapture {
    frame: CaptureFrame,
    sdr_white_nits: Option<f32>,
    rect: MonitorRect,
}


/// Perform a native region capture using a Win32 popup overlay.
/// Returns Ok(Some(result)) on success, Ok(None) if cancelled, Err on failure.
fn do_native_region_capture(app: &tauri::AppHandle) -> Result<Option<CaptureResult>, String> {
    let settings = app.state::<Mutex<AppSettings>>().lock().unwrap().clone();

    let start = std::time::Instant::now();

    // Capture all monitors (don't hide the app window — user may want to capture it)
    let monitors = detect_monitors().map_err(|e| e.to_string())?;
    if monitors.is_empty() {
        return Err("No monitors detected".into());
    }

    let mut captures: Vec<MonitorCapture> = Vec::new();
    for monitor in &monitors {
        let frame = capture_monitor_by_info(monitor).map_err(|e| {
            format!("Failed to capture {}: {}", monitor.device_name, e)
        })?;
        let sdr_white_nits = monitor.sdr_white_scrgb.map(|s| s * 80.0);
        captures.push(MonitorCapture {
            frame,
            sdr_white_nits,
            rect: monitor.rect.clone(),
        });
    }

    // Virtual desktop bounds (union of all monitors)
    let vl = captures.iter().map(|c| c.rect.x).min().unwrap();
    let vt = captures.iter().map(|c| c.rect.y).min().unwrap();
    let vr = captures.iter().map(|c| c.rect.x + c.rect.width as i32).max().unwrap();
    let vb = captures.iter().map(|c| c.rect.y + c.rect.height as i32).max().unwrap();
    let vw = (vr - vl) as u32;
    let vh = (vb - vt) as u32;

    tracing::info!(
        "Region overlay: virtual desktop ({},{}) {}x{}, {} monitors",
        vl, vt, vw, vh, captures.len()
    );

    // Compose RGBA canvas (tone-map HDR frames for the overlay preview)
    let mut canvas = vec![0u8; (vw * vh * 4) as usize];
    for cap in &captures {
        let sdr_pixels = if cap.frame.is_hdr() {
            let params = ToneMapParams {
                algorithm: settings.algorithm,
                exposure: settings.exposure,
                sdr_white_nits: cap.sdr_white_nits.unwrap_or(203.0),
                ..Default::default()
            };
            tone_map_frame(&cap.frame, &params).ok_or("Tone-map failed")?
        } else {
            cap.frame.pixels_u8.clone()
        };

        let ox = (cap.rect.x - vl) as u32;
        let oy = (cap.rect.y - vt) as u32;
        let mw = cap.frame.width;
        let mh = cap.frame.height;

        for row in 0..mh {
            let ss = (row * mw * 4) as usize;
            let se = ss + (mw * 4) as usize;
            if se > sdr_pixels.len() { break; }
            let dy = oy + row;
            let dx = ox;
            if dy >= vh || dx >= vw { continue; }
            let cw = mw.min(vw - dx);
            let ds = ((dy * vw + dx) * 4) as usize;
            let de = ds + (cw * 4) as usize;
            let sce = ss + (cw * 4) as usize;
            if de <= canvas.len() && sce <= sdr_pixels.len() {
                canvas[ds..de].copy_from_slice(&sdr_pixels[ss..sce]);
            }
        }
    }

    // Show the native Win32 overlay — blocks until selection or cancel
    let mag_circle = settings.magnifier_shape == "circle";
    let selection = region_overlay::show_region_overlay(
        &canvas, vw, vh, vl, vt, settings.crosshair_thickness, mag_circle,
    );

    let Some(sel) = selection else {
        return Ok(None); // User cancelled
    };

    // Selection coordinates are relative to the overlay (= virtual desktop origin)
    let crop_x = sel.x as u32;
    let crop_y = sel.y as u32;
    let crop_w = sel.width;
    let crop_h = sel.height;

    if crop_w < 2 || crop_h < 2 {
        return Err("Selected region too small".into());
    }

    // Check if the selection fits entirely within a single monitor.
    // If so, crop from the raw capture frame (preserves HDR data).
    // Otherwise, crop from the composited RGBA canvas (SDR, but spans all monitors).
    let sx = sel.x + vl;
    let sy = sel.y + vt;
    let sr = sx + crop_w as i32;
    let sb = sy + crop_h as i32;

    // Emit region coordinates so the frontend can offer to save as a preset
    let _ = app.emit("region-captured-coords", RegionCapturedCoords {
        x: sx,
        y: sy,
        width: crop_w,
        height: crop_h,
    });

    let single_monitor = captures.iter().find(|cap| {
        let m = &cap.rect;
        sx >= m.x
            && sy >= m.y
            && sr <= m.x + m.width as i32
            && sb <= m.y + m.height as i32
    });

    let (cropped, sdr_white_nits, is_hdr) = if let Some(mon) = single_monitor {
        // Selection fits in one monitor — crop raw frame for HDR fidelity
        let local_x = (sx - mon.rect.x) as u32;
        let local_y = (sy - mon.rect.y) as u32;
        let frame = crop_frame(&mon.frame, local_x, local_y, crop_w, crop_h);
        let is_hdr = frame.is_hdr();
        (frame, mon.sdr_white_nits, is_hdr)
    } else {
        // Selection spans multiple monitors — crop from composited RGBA canvas
        let mut pixels = Vec::with_capacity((crop_w * crop_h * 4) as usize);
        for row in crop_y..(crop_y + crop_h) {
            let s = ((row * vw + crop_x) * 4) as usize;
            let e = s + (crop_w * 4) as usize;
            if e <= canvas.len() {
                pixels.extend_from_slice(&canvas[s..e]);
            }
        }
        let frame = CaptureFrame::new(
            crop_w,
            crop_h,
            hdrshot_core::capture::PixelFormat::Bgra8,
            pixels,
            None,
        );
        (frame, None, false)
    };

    let out_dir = PathBuf::from(&settings.output_dir);
    std::fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
    let filename = make_output_filename(&settings, "HDRShot");
    let path = out_dir.join(&filename);

    let viewable_path = save_capture(&cropped, &path, &settings, sdr_white_nits)?;
    let total_ms = start.elapsed().as_secs_f64() * 1000.0;

    if settings.auto_copy_clipboard {
        copy_to_clipboard(&viewable_path);
    }

    // Store in editor for the "Edit" button
    let editor_state = app.state::<Mutex<EditorState>>();
    store_frame_in_editor(cropped, sdr_white_nits, &editor_state);

    tracing::info!(
        "Region captured {}x{} → {} in {:.0}ms (multi-mon: {})",
        crop_w, crop_h, viewable_path.display(), total_ms, single_monitor.is_none(),
    );

    Ok(Some(CaptureResult {
        path: viewable_path.to_string_lossy().to_string(),
        width: crop_w,
        height: crop_h,
        is_hdr,
        sdr_white_nits,
        elapsed_ms: total_ms,
    }))
}

#[derive(Debug, Clone, Serialize)]
struct RegionCapturedCoords {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

#[tauri::command]
fn region_capture_native(
    app: tauri::AppHandle,
) -> Result<Option<CaptureResult>, String> {
    let result = do_native_region_capture(&app)?;
    if let Some(ref r) = result {
        let copied = app.state::<Mutex<AppSettings>>().lock().unwrap().auto_copy_clipboard;
        send_capture_feedback(r, copied);
    }
    Ok(result)
}

#[tauri::command]
fn save_region_preset(
    name: String,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    settings: State<'_, Mutex<AppSettings>>,
) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("Preset name cannot be empty".to_string());
    }
    let mut s = settings.lock().unwrap();
    // Remove existing preset with the same name (overwrite)
    s.region_presets.retain(|p| p.name != name);
    s.region_presets.push(RegionPreset { name, x, y, width, height });
    s.save();
    Ok(())
}

#[tauri::command]
fn delete_region_preset(
    name: String,
    settings: State<'_, Mutex<AppSettings>>,
) -> Result<(), String> {
    let mut s = settings.lock().unwrap();
    s.region_presets.retain(|p| p.name != name);
    s.save();
    Ok(())
}

#[tauri::command]
fn capture_region_preset(
    name: String,
    app: tauri::AppHandle,
) -> Result<CaptureResult, String> {
    let settings = app.state::<Mutex<AppSettings>>().lock().unwrap().clone();

    let preset = settings.region_presets.iter()
        .find(|p| p.name == name)
        .cloned()
        .ok_or_else(|| format!("Region preset '{}' not found", name))?;

    let start = std::time::Instant::now();

    // Capture all monitors
    let monitors = detect_monitors().map_err(|e| e.to_string())?;
    if monitors.is_empty() {
        return Err("No monitors detected".into());
    }

    let mut captures: Vec<MonitorCapture> = Vec::new();
    for monitor in &monitors {
        let frame = capture_monitor_by_info(monitor).map_err(|e| {
            format!("Failed to capture {}: {}", monitor.device_name, e)
        })?;
        let sdr_white_nits = monitor.sdr_white_scrgb.map(|s| s * 80.0);
        captures.push(MonitorCapture {
            frame,
            sdr_white_nits,
            rect: monitor.rect.clone(),
        });
    }

    let sx = preset.x;
    let sy = preset.y;
    let crop_w = preset.width;
    let crop_h = preset.height;
    let sr = sx + crop_w as i32;
    let sb = sy + crop_h as i32;

    // Check if the region fits entirely within a single monitor
    let single_monitor = captures.iter().find(|cap| {
        let m = &cap.rect;
        sx >= m.x
            && sy >= m.y
            && sr <= m.x + m.width as i32
            && sb <= m.y + m.height as i32
    });

    let (cropped, sdr_white_nits, is_hdr) = if let Some(mon) = single_monitor {
        let local_x = (sx - mon.rect.x) as u32;
        let local_y = (sy - mon.rect.y) as u32;
        let frame = crop_frame(&mon.frame, local_x, local_y, crop_w, crop_h);
        let is_hdr = frame.is_hdr();
        (frame, mon.sdr_white_nits, is_hdr)
    } else {
        // Region spans multiple monitors — composite an RGBA canvas and crop
        let vl = captures.iter().map(|c| c.rect.x).min().unwrap();
        let vt = captures.iter().map(|c| c.rect.y).min().unwrap();
        let vr = captures.iter().map(|c| c.rect.x + c.rect.width as i32).max().unwrap();
        let vb = captures.iter().map(|c| c.rect.y + c.rect.height as i32).max().unwrap();
        let vw = (vr - vl) as u32;
        let vh = (vb - vt) as u32;

        let mut canvas = vec![0u8; (vw * vh * 4) as usize];
        for cap in &captures {
            let sdr_pixels = if cap.frame.is_hdr() {
                let params = ToneMapParams {
                    algorithm: settings.algorithm,
                    exposure: settings.exposure,
                    sdr_white_nits: cap.sdr_white_nits.unwrap_or(203.0),
                    ..Default::default()
                };
                tone_map_frame(&cap.frame, &params).ok_or("Tone-map failed")?
            } else {
                cap.frame.pixels_u8.clone()
            };

            let ox = (cap.rect.x - vl) as u32;
            let oy = (cap.rect.y - vt) as u32;
            let mw = cap.frame.width;
            let mh = cap.frame.height;

            for row in 0..mh {
                let ss = (row * mw * 4) as usize;
                let se = ss + (mw * 4) as usize;
                if se > sdr_pixels.len() { break; }
                let dy = oy + row;
                let dx = ox;
                if dy >= vh || dx >= vw { continue; }
                let cw = mw.min(vw - dx);
                let ds = ((dy * vw + dx) * 4) as usize;
                let de = ds + (cw * 4) as usize;
                let sce = ss + (cw * 4) as usize;
                if de <= canvas.len() && sce <= sdr_pixels.len() {
                    canvas[ds..de].copy_from_slice(&sdr_pixels[ss..sce]);
                }
            }
        }

        let crop_x = (sx - vl) as u32;
        let crop_y = (sy - vt) as u32;
        let mut pixels = Vec::with_capacity((crop_w * crop_h * 4) as usize);
        for row in crop_y..(crop_y + crop_h) {
            let s = ((row * vw + crop_x) * 4) as usize;
            let e = s + (crop_w * 4) as usize;
            if e <= canvas.len() {
                pixels.extend_from_slice(&canvas[s..e]);
            }
        }
        let frame = CaptureFrame::new(crop_w, crop_h, PixelFormat::Bgra8, pixels, None);
        (frame, None, false)
    };

    let out_dir = PathBuf::from(&settings.output_dir);
    std::fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
    let filename = make_output_filename(&settings, "HDRShot");
    let path = out_dir.join(&filename);

    let viewable_path = save_capture(&cropped, &path, &settings, sdr_white_nits)?;
    let total_ms = start.elapsed().as_secs_f64() * 1000.0;

    if settings.auto_copy_clipboard {
        copy_to_clipboard(&viewable_path);
    }

    tracing::info!(
        "Preset '{}' captured {}x{} → {} in {:.0}ms",
        preset.name, crop_w, crop_h, viewable_path.display(), total_ms,
    );

    let result = CaptureResult {
        path: viewable_path.to_string_lossy().to_string(),
        width: crop_w,
        height: crop_h,
        is_hdr,
        sdr_white_nits,
        elapsed_ms: total_ms,
    };

    send_capture_feedback(&result, settings.auto_copy_clipboard);

    Ok(result)
}

fn do_native_control_capture(app: &tauri::AppHandle) -> Result<Option<CaptureResult>, String> {
    let settings = app.state::<Mutex<AppSettings>>().lock().unwrap().clone();

    let start = std::time::Instant::now();

    let monitors = detect_monitors().map_err(|e| e.to_string())?;
    if monitors.is_empty() {
        return Err("No monitors detected".into());
    }

    let mut captures: Vec<MonitorCapture> = Vec::new();
    for monitor in &monitors {
        let frame = capture_monitor_by_info(monitor).map_err(|e| {
            format!("Failed to capture {}: {}", monitor.device_name, e)
        })?;
        let sdr_white_nits = monitor.sdr_white_scrgb.map(|s| s * 80.0);
        captures.push(MonitorCapture {
            frame,
            sdr_white_nits,
            rect: monitor.rect.clone(),
        });
    }

    let zones = enumerate_window_zones().map_err(|e| e.to_string())?;

    let vl = captures.iter().map(|c| c.rect.x).min().unwrap();
    let vt = captures.iter().map(|c| c.rect.y).min().unwrap();
    let vr = captures.iter().map(|c| c.rect.x + c.rect.width as i32).max().unwrap();
    let vb = captures.iter().map(|c| c.rect.y + c.rect.height as i32).max().unwrap();
    let vw = (vr - vl) as u32;
    let vh = (vb - vt) as u32;

    let mut canvas = vec![0u8; (vw * vh * 4) as usize];
    for cap in &captures {
        let sdr_pixels = if cap.frame.is_hdr() {
            let params = ToneMapParams {
                algorithm: settings.algorithm,
                exposure: settings.exposure,
                sdr_white_nits: cap.sdr_white_nits.unwrap_or(203.0),
                ..Default::default()
            };
            tone_map_frame(&cap.frame, &params).ok_or("Tone-map failed")?
        } else {
            cap.frame.pixels_u8.clone()
        };

        let ox = (cap.rect.x - vl) as u32;
        let oy = (cap.rect.y - vt) as u32;
        let mw = cap.frame.width;
        let mh = cap.frame.height;

        for row in 0..mh {
            let ss = (row * mw * 4) as usize;
            let se = ss + (mw * 4) as usize;
            if se > sdr_pixels.len() { break; }
            let dy = oy + row;
            let dx = ox;
            if dy >= vh || dx >= vw { continue; }
            let cw = mw.min(vw - dx);
            let ds = ((dy * vw + dx) * 4) as usize;
            let de = ds + (cw * 4) as usize;
            let sce = ss + (cw * 4) as usize;
            if de <= canvas.len() && sce <= sdr_pixels.len() {
                canvas[ds..de].copy_from_slice(&sdr_pixels[ss..sce]);
            }
        }
    }

    let overlay_controls: Vec<control_overlay::ControlRect> = zones
        .iter()
        .map(|z| control_overlay::ControlRect {
            x: z.rect.x - vl,
            y: z.rect.y - vt,
            width: z.rect.width as i32,
            height: z.rect.height as i32,
            label: if z.label.len() > 40 {
                format!("{}...", &z.label[..37])
            } else {
                z.label.clone()
            },
            depth: z.depth,
            parent_hwnd: z.parent_hwnd,
        })
        .collect();

    let selection = control_overlay::show_control_overlay(
        &canvas, vw, vh, vl, vt, overlay_controls,
    );

    let Some(sel) = selection else {
        return Ok(None);
    };

    let crop_x = sel.x as u32;
    let crop_y = sel.y as u32;
    let crop_w = sel.width;
    let crop_h = sel.height;

    if crop_w < 2 || crop_h < 2 {
        return Err("Selected region too small".into());
    }

    let sx = sel.x + vl;
    let sy = sel.y + vt;
    let sr = sx + crop_w as i32;
    let sb = sy + crop_h as i32;

    let single_monitor = captures.iter().find(|cap| {
        let m = &cap.rect;
        sx >= m.x
            && sy >= m.y
            && sr <= m.x + m.width as i32
            && sb <= m.y + m.height as i32
    });

    let (cropped, sdr_white_nits, is_hdr) = if let Some(mon) = single_monitor {
        let local_x = (sx - mon.rect.x) as u32;
        let local_y = (sy - mon.rect.y) as u32;
        let frame = crop_frame(&mon.frame, local_x, local_y, crop_w, crop_h);
        let is_hdr = frame.is_hdr();
        (frame, mon.sdr_white_nits, is_hdr)
    } else {
        let mut pixels = Vec::with_capacity((crop_w * crop_h * 4) as usize);
        for row in crop_y..(crop_y + crop_h) {
            let s = ((row * vw + crop_x) * 4) as usize;
            let e = s + (crop_w * 4) as usize;
            if e <= canvas.len() {
                pixels.extend_from_slice(&canvas[s..e]);
            }
        }
        let frame = CaptureFrame::new(crop_w, crop_h, PixelFormat::Bgra8, pixels, None);
        (frame, None, false)
    };

    let out_dir = PathBuf::from(&settings.output_dir);
    std::fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
    let filename = make_output_filename(&settings, "HDRShot");
    let path = out_dir.join(&filename);

    let viewable_path = save_capture(&cropped, &path, &settings, sdr_white_nits)?;
    let total_ms = start.elapsed().as_secs_f64() * 1000.0;

    if settings.auto_copy_clipboard {
        copy_to_clipboard(&viewable_path);
    }

    // Store in editor for the "Edit" button
    let editor_state = app.state::<Mutex<EditorState>>();
    store_frame_in_editor(cropped, sdr_white_nits, &editor_state);

    tracing::info!(
        "Control captured {}x{} → {} in {:.0}ms",
        crop_w, crop_h, viewable_path.display(), total_ms,
    );

    Ok(Some(CaptureResult {
        path: viewable_path.to_string_lossy().to_string(),
        width: crop_w,
        height: crop_h,
        is_hdr,
        sdr_white_nits,
        elapsed_ms: total_ms,
    }))
}

#[tauri::command]
fn control_capture_native(
    app: tauri::AppHandle,
) -> Result<Option<CaptureResult>, String> {
    let result = do_native_control_capture(&app)?;
    if let Some(ref r) = result {
        let copied = app.state::<Mutex<AppSettings>>().lock().unwrap().auto_copy_clipboard;
        send_capture_feedback(r, copied);
    }
    Ok(result)
}

fn do_native_scroll_capture(app: &tauri::AppHandle) -> Result<Option<CaptureResult>, String> {
    let settings = app.state::<Mutex<AppSettings>>().lock().unwrap().clone();

    let start = std::time::Instant::now();

    let monitors = detect_monitors().map_err(|e| e.to_string())?;
    if monitors.is_empty() {
        return Err("No monitors detected".into());
    }

    let mut captures: Vec<MonitorCapture> = Vec::new();
    for monitor in &monitors {
        let frame = capture_monitor_by_info(monitor).map_err(|e| {
            format!("Failed to capture {}: {}", monitor.device_name, e)
        })?;
        let sdr_white_nits = monitor.sdr_white_scrgb.map(|s| s * 80.0);
        captures.push(MonitorCapture {
            frame,
            sdr_white_nits,
            rect: monitor.rect.clone(),
        });
    }

    let vl = captures.iter().map(|c| c.rect.x).min().unwrap();
    let vt = captures.iter().map(|c| c.rect.y).min().unwrap();
    let vr = captures.iter().map(|c| c.rect.x + c.rect.width as i32).max().unwrap();
    let vb = captures.iter().map(|c| c.rect.y + c.rect.height as i32).max().unwrap();
    let vw = (vr - vl) as u32;
    let vh = (vb - vt) as u32;

    let mut canvas = vec![0u8; (vw * vh * 4) as usize];
    for cap in &captures {
        let sdr_pixels = if cap.frame.is_hdr() {
            let params = ToneMapParams {
                algorithm: settings.algorithm,
                exposure: settings.exposure,
                sdr_white_nits: cap.sdr_white_nits.unwrap_or(203.0),
                ..Default::default()
            };
            tone_map_frame(&cap.frame, &params).ok_or("Tone-map failed")?
        } else {
            cap.frame.pixels_u8.clone()
        };

        let ox = (cap.rect.x - vl) as u32;
        let oy = (cap.rect.y - vt) as u32;
        let mw = cap.frame.width;
        let mh = cap.frame.height;

        for row in 0..mh {
            let ss = (row * mw * 4) as usize;
            let se = ss + (mw * 4) as usize;
            if se > sdr_pixels.len() { break; }
            let dy = oy + row;
            let dx = ox;
            if dy >= vh || dx >= vw { continue; }
            let cw = mw.min(vw - dx);
            let ds = ((dy * vw + dx) * 4) as usize;
            let de = ds + (cw * 4) as usize;
            let sce = ss + (cw * 4) as usize;
            if de <= canvas.len() && sce <= sdr_pixels.len() {
                canvas[ds..de].copy_from_slice(&sdr_pixels[ss..sce]);
            }
        }
    }

    let mag_circle = settings.magnifier_shape == "circle";
    let selection = region_overlay::show_region_overlay(
        &canvas, vw, vh, vl, vt, settings.crosshair_thickness, mag_circle,
    );

    let Some(sel) = selection else {
        return Ok(None);
    };

    if sel.width < 10 || sel.height < 10 {
        return Err("Selected region too small for scroll capture".into());
    }

    let screen_x = sel.x + vl;
    let screen_y = sel.y + vt;

    let result = scroll_capture::do_scroll_capture(
        screen_x, screen_y, sel.width, sel.height,
    )?;

    let out_dir = PathBuf::from(&settings.output_dir);
    std::fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
    let filename = make_output_filename(&settings, "HDRShot_scroll");
    let path = out_dir.join(&filename);

    let frame = CaptureFrame::new(
        result.width,
        result.height,
        PixelFormat::Bgra8,
        result.pixels,
        None,
    );

    let viewable_path = save_capture(&frame, &path, &settings, None)?;
    let total_ms = start.elapsed().as_secs_f64() * 1000.0;

    if settings.auto_copy_clipboard {
        copy_to_clipboard(&viewable_path);
    }

    // Store in editor for the "Edit" button
    let frame_w = result.width;
    let frame_h = result.height;
    let n_scrolls = result.num_scrolls;
    let editor_state = app.state::<Mutex<EditorState>>();
    store_frame_in_editor(frame, None, &editor_state);

    tracing::info!(
        "Scroll captured {}x{} ({} scrolls) → {} in {:.0}ms",
        frame_w, frame_h, n_scrolls, viewable_path.display(), total_ms,
    );

    Ok(Some(CaptureResult {
        path: viewable_path.to_string_lossy().to_string(),
        width: frame_w,
        height: frame_h,
        is_hdr: false,
        sdr_white_nits: None,
        elapsed_ms: total_ms,
    }))
}

#[tauri::command]
fn scroll_capture_native(
    app: tauri::AppHandle,
) -> Result<Option<CaptureResult>, String> {
    let result = do_native_scroll_capture(&app)?;
    if let Some(ref r) = result {
        let copied = app.state::<Mutex<AppSettings>>().lock().unwrap().auto_copy_clipboard;
        send_capture_feedback(r, copied);
    }
    Ok(result)
}

fn crop_frame(frame: &CaptureFrame, x: u32, y: u32, w: u32, h: u32) -> CaptureFrame {
    let bpp_u8: u32 = 4; // pixels_u8 is always RGBA8 (4 bytes/pixel)
    let src_stride = frame.width * bpp_u8;
    let mut pixels_u8 = Vec::with_capacity((w * h * 4) as usize);
    for row in y..(y + h) {
        let start = (row * src_stride + x * bpp_u8) as usize;
        let end = start + (w * bpp_u8) as usize;
        if end <= frame.pixels_u8.len() {
            pixels_u8.extend_from_slice(&frame.pixels_u8[start..end]);
        }
    }

    let pixels_f32 = frame.pixels_f32.as_ref().map(|f32_data| {
        let src_stride_f32 = (frame.width * 4) as usize;
        let mut cropped = Vec::with_capacity((w * h * 4) as usize);
        for row in y..(y + h) {
            let start = row as usize * src_stride_f32 + (x * 4) as usize;
            let end = start + (w * 4) as usize;
            if end <= f32_data.len() {
                cropped.extend_from_slice(&f32_data[start..end]);
            }
        }
        cropped
    });

    CaptureFrame::new(w, h, frame.format, pixels_u8, pixels_f32)
}

#[tauri::command]
fn resize_window(app: tauri::AppHandle, width: f64, height: f64) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_size(tauri::LogicalSize::new(width, height));
    }
}

#[tauri::command]
fn open_in_explorer(path: String) -> Result<(), String> {
    let p = std::path::Path::new(&path);
    if p.is_dir() {
        // Open the folder itself
        std::process::Command::new("explorer.exe")
            .arg(&path)
            .spawn()
            .map_err(|e| e.to_string())?;
    } else {
        // Highlight the file in its folder
        std::process::Command::new("explorer.exe")
            .arg("/select,")
            .arg(&path)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
fn pick_folder(initial_dir: Option<String>) -> Result<Option<String>, String> {
    use windows::Win32::System::Com::{
        CoInitializeEx, CoCreateInstance, CoUninitialize,
        COINIT_APARTMENTTHREADED, CLSCTX_INPROC_SERVER,
    };
    use windows::Win32::UI::Shell::{
        IFileDialog, FileOpenDialog, FOS_PICKFOLDERS, FOS_FORCEFILESYSTEM,
    };
    use windows::core::PCWSTR;

    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);

        let dialog: IFileDialog = CoCreateInstance(
            &FileOpenDialog,
            None,
            CLSCTX_INPROC_SERVER,
        ).map_err(|e| format!("Failed to create folder dialog: {e}"))?;

        // Set folder picker mode
        let mut options = dialog.GetOptions().map_err(|e| e.to_string())?;
        options |= FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM;
        dialog.SetOptions(options).map_err(|e| e.to_string())?;

        // Set initial directory if provided
        if let Some(ref dir) = initial_dir {
            use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName};

            let wide: Vec<u16> = dir.encode_utf16().chain(std::iter::once(0)).collect();
            if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(
                PCWSTR(wide.as_ptr()),
                None::<&windows::Win32::System::Com::IBindCtx>,
            ) {
                let _ = dialog.SetFolder::<&IShellItem>(&item);
            }
        }

        // Show — returns error if user cancels
        let result = dialog.Show(None);
        if result.is_err() {
            CoUninitialize();
            return Ok(None); // User cancelled
        }

        let item = dialog.GetResult().map_err(|e| e.to_string())?;
        let path = item.GetDisplayName(
            windows::Win32::UI::Shell::SIGDN_FILESYSPATH,
        ).map_err(|e| e.to_string())?;

        let path_str = path.to_string().map_err(|e| e.to_string())?;
        windows::Win32::System::Com::CoTaskMemFree(Some(path.as_ptr() as *const _));

        CoUninitialize();
        Ok(Some(path_str))
    }
}

/// Register hotkeys from config, unregistering any previously registered ones.
/// Returns a Vec<HotkeyStatus> describing the result of each registration attempt.
fn register_hotkeys_from_config(
    app: &tauri::AppHandle,
    config: &HotkeyConfig,
    registered: &mut RegisteredHotkeys,
) -> Vec<HotkeyStatus> {
    use tauri_plugin_global_shortcut::GlobalShortcutExt;

    // Unregister all previously registered hotkeys
    for (shortcut, _) in &registered.mappings {
        let _ = app.global_shortcut().unregister(shortcut.clone());
    }
    registered.mappings.clear();

    let mut statuses = Vec::new();

    let entries: Vec<(&str, &str, HotkeyAction)> = vec![
        ("fullscreen", &config.fullscreen, HotkeyAction::Fullscreen),
        ("window", &config.window, HotkeyAction::Window),
        ("region", &config.region, HotkeyAction::Region),
        ("control", &config.control, HotkeyAction::Control),
        ("scroll", &config.scroll, HotkeyAction::Scroll),
    ];

    for (action_name, hotkey_str, action) in entries {
        if hotkey_str.is_empty() {
            continue;
        }
        match parse_hotkey(hotkey_str) {
            Ok(shortcut) => {
                match app.global_shortcut().register(shortcut.clone()) {
                    Ok(()) => {
                        tracing::info!("Registered hotkey: {} → {} capture", hotkey_str, action_name);
                        registered.mappings.push((shortcut, action));
                        statuses.push(HotkeyStatus {
                            action: action_name.to_string(),
                            hotkey: hotkey_str.to_string(),
                            registered: true,
                            error: None,
                        });
                    }
                    Err(e) => {
                        let err_msg = format!("{e}");
                        tracing::warn!("Could not register {} hotkey: {e}", hotkey_str);
                        statuses.push(HotkeyStatus {
                            action: action_name.to_string(),
                            hotkey: hotkey_str.to_string(),
                            registered: false,
                            error: Some(err_msg),
                        });
                    }
                }
            }
            Err(e) => {
                tracing::warn!("Invalid {} hotkey '{}': {e}", action_name, hotkey_str);
                statuses.push(HotkeyStatus {
                    action: action_name.to_string(),
                    hotkey: hotkey_str.to_string(),
                    registered: false,
                    error: Some(e),
                });
            }
        }
    }

    registered.statuses = statuses.clone();
    statuses
}

#[tauri::command]
fn get_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[tauri::command]
fn update_hotkeys(
    app: tauri::AppHandle,
    new_hotkeys: HotkeyConfig,
    settings_state: State<'_, Mutex<AppSettings>>,
    registered_state: State<'_, Mutex<RegisteredHotkeys>>,
) -> Result<Vec<HotkeyStatus>, String> {
    // Update and persist settings
    {
        let mut settings = settings_state.lock().unwrap();
        settings.hotkeys = new_hotkeys.clone();
        settings.save();
    }

    // Re-register hotkeys
    let mut registered = registered_state.lock().unwrap();
    let statuses = register_hotkeys_from_config(&app, &new_hotkeys, &mut registered);

    Ok(statuses)
}

#[tauri::command]
fn get_hotkey_status(
    registered_state: State<'_, Mutex<RegisteredHotkeys>>,
) -> Vec<HotkeyStatus> {
    let registered = registered_state.lock().unwrap();
    registered.statuses.clone()
}

#[tauri::command]
fn check_hotkey_conflicts(
    app: tauri::AppHandle,
    hotkeys: HotkeyConfig,
) -> Vec<HotkeyStatus> {
    use tauri_plugin_global_shortcut::GlobalShortcutExt;

    let mut statuses = Vec::new();

    let entries: Vec<(&str, &str)> = vec![
        ("fullscreen", &hotkeys.fullscreen),
        ("window", &hotkeys.window),
        ("region", &hotkeys.region),
        ("control", &hotkeys.control),
        ("scroll", &hotkeys.scroll),
    ];

    for (action_name, hotkey_str) in entries {
        if hotkey_str.is_empty() {
            continue;
        }
        match parse_hotkey(hotkey_str) {
            Ok(shortcut) => {
                // Try to register, then immediately unregister to test availability
                match app.global_shortcut().register(shortcut.clone()) {
                    Ok(()) => {
                        let _ = app.global_shortcut().unregister(shortcut);
                        statuses.push(HotkeyStatus {
                            action: action_name.to_string(),
                            hotkey: hotkey_str.to_string(),
                            registered: true,
                            error: None,
                        });
                    }
                    Err(e) => {
                        statuses.push(HotkeyStatus {
                            action: action_name.to_string(),
                            hotkey: hotkey_str.to_string(),
                            registered: false,
                            error: Some(format!("{e}")),
                        });
                    }
                }
            }
            Err(e) => {
                statuses.push(HotkeyStatus {
                    action: action_name.to_string(),
                    hotkey: hotkey_str.to_string(),
                    registered: false,
                    error: Some(e),
                });
            }
        }
    }

    statuses
}

// ─── Editor Commands ────────────────────────────────────────────────────────

/// Open a capture result in the editor (loads from EditorState, which is set during capture)
#[tauri::command]
fn editor_open(
    editor_state: State<'_, Mutex<EditorState>>,
) -> Result<EditorInfo, String> {
    let state = editor_state.lock().unwrap();
    let frame = state.frame.as_ref().ok_or("No frame in editor")?;
    Ok(EditorInfo {
        width: frame.width,
        height: frame.height,
        is_hdr: frame.is_hdr(),
        sdr_white_nits: state.sdr_white_nits,
    })
}

/// Helper: apply crop, rotation, flip transforms to produce processed pixels
fn editor_apply_transforms(state: &EditorState) -> Result<(Vec<u8>, Option<Vec<f32>>, u32, u32, PixelFormat), String> {
    let frame = state.frame.as_ref().ok_or("No frame in editor")?;

    // Step 1: Crop
    let (pixels_u8, pixels_f32, w, h, format) = if let Some(ref crop) = state.crop {
        let cropped = crop_frame(frame, crop.x, crop.y, crop.width, crop.height);
        (cropped.pixels_u8, cropped.pixels_f32, cropped.width, cropped.height, cropped.format)
    } else {
        (frame.pixels_u8.clone(), frame.pixels_f32.clone(), frame.width, frame.height, frame.format)
    };

    // Step 2: Rotation
    let (pixels_u8, pixels_f32, w, h) = apply_rotation_u8(
        &pixels_u8, pixels_f32.as_deref(), w, h, state.rotation, format,
    );

    // Step 3: Flip
    let (pixels_u8, pixels_f32) = apply_flip(
        &pixels_u8, pixels_f32.as_deref(), w, h, state.flip_h, state.flip_v, format,
    );

    Ok((pixels_u8, pixels_f32, w, h, format))
}

/// Apply rotation to pixel data (90-degree increments)
fn apply_rotation_u8(
    pixels_u8: &[u8],
    pixels_f32: Option<&[f32]>,
    w: u32,
    h: u32,
    rotation: u16,
    _format: PixelFormat,
) -> (Vec<u8>, Option<Vec<f32>>, u32, u32) {
    if rotation == 0 {
        return (pixels_u8.to_vec(), pixels_f32.map(|p| p.to_vec()), w, h);
    }

    // pixels_u8 is always 4 bytes/pixel (RGBA8) regardless of capture format
    let bpp: u32 = 4;
    let steps = (rotation / 90) % 4;

    let (new_w, new_h) = if steps % 2 == 0 { (w, h) } else { (h, w) };

    let mut out_u8 = vec![0u8; (new_w * new_h * bpp) as usize];
    for row in 0..h {
        for col in 0..w {
            let (dst_col, dst_row) = match steps {
                1 => (h - 1 - row, col),    // 90 CW
                2 => (w - 1 - col, h - 1 - row), // 180
                3 => (row, w - 1 - col),    // 270 CW
                _ => (col, row),
            };
            let src_idx = ((row * w + col) * bpp) as usize;
            let dst_idx = ((dst_row * new_w + dst_col) * bpp) as usize;
            out_u8[dst_idx..dst_idx + bpp as usize]
                .copy_from_slice(&pixels_u8[src_idx..src_idx + bpp as usize]);
        }
    }

    let out_f32 = pixels_f32.map(|f32_data| {
        let mut out = vec![0.0f32; (new_w * new_h * 4) as usize];
        for row in 0..h {
            for col in 0..w {
                let (dst_col, dst_row) = match steps {
                    1 => (h - 1 - row, col),
                    2 => (w - 1 - col, h - 1 - row),
                    3 => (row, w - 1 - col),
                    _ => (col, row),
                };
                let src_idx = ((row * w + col) * 4) as usize;
                let dst_idx = ((dst_row * new_w + dst_col) * 4) as usize;
                out[dst_idx..dst_idx + 4].copy_from_slice(&f32_data[src_idx..src_idx + 4]);
            }
        }
        out
    });

    (out_u8, out_f32, new_w, new_h)
}

/// Apply horizontal/vertical flip
fn apply_flip(
    pixels_u8: &[u8],
    pixels_f32: Option<&[f32]>,
    w: u32,
    h: u32,
    flip_h: bool,
    flip_v: bool,
    _format: PixelFormat,
) -> (Vec<u8>, Option<Vec<f32>>) {
    if !flip_h && !flip_v {
        return (pixels_u8.to_vec(), pixels_f32.map(|p| p.to_vec()));
    }

    // pixels_u8 is always 4 bytes/pixel (RGBA8) regardless of capture format
    let bpp: u32 = 4;
    let mut out_u8 = vec![0u8; pixels_u8.len()];

    for row in 0..h {
        for col in 0..w {
            let src_row = if flip_v { h - 1 - row } else { row };
            let src_col = if flip_h { w - 1 - col } else { col };
            let src_idx = ((src_row * w + src_col) * bpp) as usize;
            let dst_idx = ((row * w + col) * bpp) as usize;
            out_u8[dst_idx..dst_idx + bpp as usize]
                .copy_from_slice(&pixels_u8[src_idx..src_idx + bpp as usize]);
        }
    }

    let out_f32 = pixels_f32.map(|f32_data| {
        let mut out = vec![0.0f32; f32_data.len()];
        for row in 0..h {
            for col in 0..w {
                let src_row = if flip_v { h - 1 - row } else { row };
                let src_col = if flip_h { w - 1 - col } else { col };
                let src_idx = ((src_row * w + src_col) * 4) as usize;
                let dst_idx = ((row * w + col) * 4) as usize;
                out[dst_idx..dst_idx + 4].copy_from_slice(&f32_data[src_idx..src_idx + 4]);
            }
        }
        out
    });

    (out_u8, out_f32)
}

/// Resize RGBA8 pixels to fit within max_size (maintaining aspect ratio)
fn resize_pixels_u8(pixels: &[u8], w: u32, h: u32, max_size: u32) -> (Vec<u8>, u32, u32) {
    if w <= max_size && h <= max_size {
        return (pixels.to_vec(), w, h);
    }

    let scale = (max_size as f64 / w as f64).min(max_size as f64 / h as f64);
    let new_w = ((w as f64 * scale) as u32).max(1);
    let new_h = ((h as f64 * scale) as u32).max(1);

    let mut out = vec![0u8; (new_w * new_h * 4) as usize];
    for dst_y in 0..new_h {
        for dst_x in 0..new_w {
            let src_x = ((dst_x as f64 / scale) as u32).min(w - 1);
            let src_y = ((dst_y as f64 / scale) as u32).min(h - 1);
            let src_idx = ((src_y * w + src_x) * 4) as usize;
            let dst_idx = ((dst_y * new_w + dst_x) * 4) as usize;
            out[dst_idx..dst_idx + 4].copy_from_slice(&pixels[src_idx..src_idx + 4]);
        }
    }

    (out, new_w, new_h)
}

/// Apply saturation adjustment to SDR RGBA8 pixels
fn apply_saturation_sdr(pixels: &[u8], saturation: f32) -> Vec<u8> {
    if (saturation - 1.0).abs() < 0.01 {
        return pixels.to_vec();
    }
    let mut out = pixels.to_vec();
    for chunk in out.chunks_exact_mut(4) {
        let r = chunk[0] as f32 / 255.0;
        let g = chunk[1] as f32 / 255.0;
        let b = chunk[2] as f32 / 255.0;
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let nr = (luma + (r - luma) * saturation).clamp(0.0, 1.0);
        let ng = (luma + (g - luma) * saturation).clamp(0.0, 1.0);
        let nb = (luma + (b - luma) * saturation).clamp(0.0, 1.0);
        chunk[0] = (nr * 255.0 + 0.5) as u8;
        chunk[1] = (ng * 255.0 + 0.5) as u8;
        chunk[2] = (nb * 255.0 + 0.5) as u8;
    }
    out
}

/// Get a tone-mapped preview as base64 PNG data URL
#[tauri::command]
fn editor_preview(
    params: EditorPreviewParams,
    editor_state: State<'_, Mutex<EditorState>>,
) -> Result<String, String> {
    tracing::debug!("editor_preview: algorithm={:?}, exposure={}, sat={}", params.algorithm, params.exposure, params.saturation);
    let state = editor_state.lock().unwrap();
    let (pixels_u8, pixels_f32, w, h, format) = editor_apply_transforms(&state)?;

    let sdr_white_nits = state.sdr_white_nits.unwrap_or(0.0);
    drop(state);

    // Build a temporary frame for tone mapping
    let temp_frame = CaptureFrame::new(w, h, format, pixels_u8.clone(), pixels_f32);

    // Tone-map if HDR, otherwise apply saturation to SDR pixels
    let sdr_pixels = if temp_frame.is_hdr() {
        let tone_params = ToneMapParams {
            algorithm: params.algorithm,
            exposure: params.exposure,
            sdr_white_nits,
            saturation: params.saturation,
        };
        tone_map_frame(&temp_frame, &tone_params)
            .ok_or("Tone mapping failed")?
    } else {
        apply_saturation_sdr(&pixels_u8, params.saturation)
    };

    // Resize for preview speed
    let (resized, pw, ph) = resize_pixels_u8(&sdr_pixels, w, h, params.max_preview_size);

    // Encode as PNG
    let png_data = encode_rgba_to_png(&resized, pw, ph)?;

    // Return as data URL
    let b64 = base64::engine::general_purpose::STANDARD.encode(&png_data);
    Ok(format!("data:image/png;base64,{}", b64))
}

/// Apply crop to the editor state
#[tauri::command]
fn editor_crop(
    region: CropRegion,
    editor_state: State<'_, Mutex<EditorState>>,
) -> Result<(), String> {
    let mut state = editor_state.lock().unwrap();
    let frame = state.frame.as_ref().ok_or("No frame in editor")?;

    // Validate crop region
    if region.x + region.width > frame.width || region.y + region.height > frame.height {
        return Err("Crop region exceeds frame bounds".to_string());
    }
    if region.width < 2 || region.height < 2 {
        return Err("Crop region too small".to_string());
    }

    state.crop = Some(region);
    Ok(())
}

/// Rotate 90 degrees clockwise
#[tauri::command]
fn editor_rotate(
    editor_state: State<'_, Mutex<EditorState>>,
) -> Result<(), String> {
    let mut state = editor_state.lock().unwrap();
    if state.frame.is_none() {
        return Err("No frame in editor".to_string());
    }
    state.rotation = (state.rotation + 90) % 360;
    Ok(())
}

/// Flip horizontal or vertical
#[tauri::command]
fn editor_flip(
    direction: String,
    editor_state: State<'_, Mutex<EditorState>>,
) -> Result<(), String> {
    let mut state = editor_state.lock().unwrap();
    if state.frame.is_none() {
        return Err("No frame in editor".to_string());
    }
    match direction.as_str() {
        "horizontal" | "h" => state.flip_h = !state.flip_h,
        "vertical" | "v" => state.flip_v = !state.flip_v,
        _ => return Err(format!("Invalid flip direction: {}", direction)),
    }
    Ok(())
}

/// Reset all edits (crop, rotation, flip)
#[tauri::command]
fn editor_reset(
    editor_state: State<'_, Mutex<EditorState>>,
) -> Result<(), String> {
    let mut state = editor_state.lock().unwrap();
    if state.frame.is_none() {
        return Err("No frame in editor".to_string());
    }
    state.crop = None;
    state.rotation = 0;
    state.flip_h = false;
    state.flip_v = false;
    Ok(())
}

/// Export with current edits applied
#[tauri::command]
fn editor_export(
    params: EditorExportParams,
    editor_state: State<'_, Mutex<EditorState>>,
    settings: State<'_, Mutex<AppSettings>>,
) -> Result<String, String> {
    let state = editor_state.lock().unwrap();
    let (pixels_u8, pixels_f32, w, h, format) = editor_apply_transforms(&state)?;
    let sdr_white_nits = state.sdr_white_nits.unwrap_or(0.0);
    drop(state);

    let settings = settings.lock().unwrap().clone();

    // Build final frame
    let final_frame = CaptureFrame::new(w, h, format, pixels_u8, pixels_f32);

    let tone_params = ToneMapParams {
        algorithm: params.algorithm,
        exposure: params.exposure,
        sdr_white_nits,
        saturation: params.saturation,
    };

    let out_dir = PathBuf::from(&settings.output_dir);
    std::fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;

    let ext = params.format.extension();
    let filename = format!(
        "HDRShot_edit_{}.{}",
        chrono::Local::now().format("%Y%m%d_%H%M%S"),
        ext,
    );
    let path = out_dir.join(&filename);

    let save_params = SaveParams {
        format: params.format,
        tone_map: Some(&tone_params),
        quality: params.quality,
    };
    save_image(&final_frame, &path, &save_params).map_err(|e| e.to_string())?;

    tracing::info!("Editor export: {}x{} -> {}", w, h, path.display());

    Ok(path.to_string_lossy().to_string())
}

/// Get histogram data for current frame with given tone map params
#[tauri::command]
fn editor_histogram(
    params: EditorPreviewParams,
    editor_state: State<'_, Mutex<EditorState>>,
) -> Result<HistogramData, String> {
    let state = editor_state.lock().unwrap();
    let (pixels_u8, pixels_f32, w, h, format) = editor_apply_transforms(&state)?;
    let sdr_white_nits = state.sdr_white_nits.unwrap_or(0.0);
    drop(state);

    // Tone-map if HDR
    let temp_frame = CaptureFrame::new(w, h, format, pixels_u8.clone(), pixels_f32);
    let sdr_pixels = if temp_frame.is_hdr() {
        let tone_params = ToneMapParams {
            algorithm: params.algorithm,
            exposure: params.exposure,
            sdr_white_nits,
            saturation: params.saturation,
        };
        tone_map_frame(&temp_frame, &tone_params)
            .ok_or("Tone mapping failed")?
    } else {
        pixels_u8
    };

    // Compute histogram
    let mut r_hist = vec![0u32; 256];
    let mut g_hist = vec![0u32; 256];
    let mut b_hist = vec![0u32; 256];
    let mut lum_hist = vec![0u32; 256];

    let pixel_count = (w * h) as usize;
    for i in 0..pixel_count {
        let idx = i * 4;
        if idx + 3 >= sdr_pixels.len() { break; }
        let r = sdr_pixels[idx] as usize;
        let g = sdr_pixels[idx + 1] as usize;
        let b = sdr_pixels[idx + 2] as usize;

        r_hist[r] += 1;
        g_hist[g] += 1;
        b_hist[b] += 1;

        // Luminance: 0.2126*R + 0.7152*G + 0.0722*B
        let lum = (0.2126 * r as f64 + 0.7152 * g as f64 + 0.0722 * b as f64) as usize;
        let lum = lum.min(255);
        lum_hist[lum] += 1;
    }

    Ok(HistogramData {
        r: r_hist,
        g: g_hist,
        b: b_hist,
        lum: lum_hist,
    })
}

/// Close editor, release frame memory
#[tauri::command]
fn editor_close(
    editor_state: State<'_, Mutex<EditorState>>,
) -> Result<(), String> {
    let mut state = editor_state.lock().unwrap();
    *state = EditorState::default();
    tracing::info!("Editor closed, frame memory released");
    Ok(())
}

/// Store a frame in the editor state (called internally during capture flow)
fn store_frame_in_editor(
    frame: CaptureFrame,
    sdr_white_nits: Option<f32>,
    editor_state: &Mutex<EditorState>,
) {
    let mut state = editor_state.lock().unwrap();
    state.frame = Some(frame);
    state.sdr_white_nits = sdr_white_nits;
    state.crop = None;
    state.rotation = 0;
    state.flip_h = false;
    state.flip_v = false;
}

/// Encode RGBA pixels to PNG bytes using the image crate
fn encode_rgba_to_png(pixels: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    use image::{ImageBuffer, Rgba, ImageEncoder};
    use image::codecs::png::PngEncoder;

    let img: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(width, height, pixels.to_vec())
        .ok_or("Failed to create image buffer")?;

    let mut buf = Vec::new();
    let encoder = PngEncoder::new(std::io::Cursor::new(&mut buf));
    encoder.write_image(
        img.as_raw(),
        width,
        height,
        image::ExtendedColorType::Rgba8,
    ).map_err(|e| e.to_string())?;

    Ok(buf)
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::from_default_env()
                .add_directive(tracing::Level::INFO.into()),
        )
        .init();

    let initial_settings = AppSettings::load();

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.show();
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_shell::init())
        .plugin({
            use tauri_plugin_global_shortcut::ShortcutState;

            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, shortcut, event| {
                    if event.state() != ShortcutState::Pressed {
                        return;
                    }

                    // Look up what action this shortcut maps to
                    let registered = app.state::<Mutex<RegisteredHotkeys>>();
                    let action = {
                        let reg = registered.lock().unwrap();
                        reg.mappings.iter()
                            .find(|(s, _)| s == shortcut)
                            .map(|(_, a)| a.clone())
                    };

                    let Some(action) = action else { return };

                    let settings = app.state::<Mutex<AppSettings>>();
                    let settings = settings.lock().unwrap().clone();
                    let editor_state = app.state::<Mutex<EditorState>>();

                    match action {
                        HotkeyAction::Fullscreen => {
                            let monitor_idx = get_cursor_monitor_index();
                            match do_capture(monitor_idx, &settings, Some(&editor_state)) {
                                Ok(result) => {
                                    send_capture_feedback(&result, settings.auto_copy_clipboard);
                                    let _ = app.emit("capture-result", &result);
                                }
                                Err(e) => tracing::error!("Hotkey capture failed: {e}"),
                            }
                        }
                        HotkeyAction::Window => {
                            let hwnd = unsafe {
                                windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow()
                            };
                            if !hwnd.is_invalid() {
                                match do_capture_window(hwnd.0 as usize, &settings, Some(&editor_state)) {
                                    Ok(result) => {
                                        send_capture_feedback(&result, settings.auto_copy_clipboard);
                                        let _ = app.emit("capture-result", &result);
                                    }
                                    Err(e) => tracing::error!("Window hotkey capture failed: {e}"),
                                }
                            }
                        }
                        HotkeyAction::Region => {
                            let app_handle = app.clone();
                            std::thread::spawn(move || {
                                match do_native_region_capture(&app_handle) {
                                    Ok(Some(result)) => {
                                        let copied = app_handle.state::<Mutex<AppSettings>>().lock().unwrap().auto_copy_clipboard;
                                        send_capture_feedback(&result, copied);
                                        let _ = app_handle.emit("capture-result", &result);
                                    }
                                    Ok(None) => {}
                                    Err(e) => tracing::error!("Region hotkey capture failed: {e}"),
                                }
                            });
                        }
                        HotkeyAction::Control => {
                            let app_handle = app.clone();
                            std::thread::spawn(move || {
                                match do_native_control_capture(&app_handle) {
                                    Ok(Some(result)) => {
                                        let copied = app_handle.state::<Mutex<AppSettings>>().lock().unwrap().auto_copy_clipboard;
                                        send_capture_feedback(&result, copied);
                                        let _ = app_handle.emit("capture-result", &result);
                                    }
                                    Ok(None) => {}
                                    Err(e) => tracing::error!("Control hotkey capture failed: {e}"),
                                }
                            });
                        }
                        HotkeyAction::Scroll => {
                            let app_handle = app.clone();
                            std::thread::spawn(move || {
                                match do_native_scroll_capture(&app_handle) {
                                    Ok(Some(result)) => {
                                        let copied = app_handle.state::<Mutex<AppSettings>>().lock().unwrap().auto_copy_clipboard;
                                        send_capture_feedback(&result, copied);
                                        let _ = app_handle.emit("capture-result", &result);
                                    }
                                    Ok(None) => {}
                                    Err(e) => tracing::error!("Scroll hotkey capture failed: {e}"),
                                }
                            });
                        }
                    }
                })
                .build()
        })
        .setup(|app| {
            use tauri::menu::{Menu, MenuItem};
            use tauri::tray::TrayIconBuilder;

            // If launched with --minimized (e.g. Windows startup), hide main window
            if std::env::args().any(|a| a == "--minimized") {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.hide();
                }
            }

            // Register hotkeys from saved config
            let hotkey_config = {
                let settings_state = app.state::<Mutex<AppSettings>>();
                let settings = settings_state.lock().unwrap();
                settings.hotkeys.clone()
            };
            {
                let registered_state = app.state::<Mutex<RegisteredHotkeys>>();
                let mut registered = registered_state.lock().unwrap();
                register_hotkeys_from_config(&app.handle(), &hotkey_config, &mut registered);
            }

            // System tray
            let capture_item =
                MenuItem::with_id(app, "capture", "Capture Full Screen", true, None::<&str>)?;
            let window_item =
                MenuItem::with_id(app, "capture_window", "Capture Window", true, None::<&str>)?;
            let region_item =
                MenuItem::with_id(app, "capture_region", "Capture Region", true, None::<&str>)?;
            let control_item =
                MenuItem::with_id(app, "capture_control", "Capture Control", true, None::<&str>)?;
            let scroll_item =
                MenuItem::with_id(app, "capture_scroll", "Scroll Capture", true, None::<&str>)?;
            let show_item = MenuItem::with_id(app, "show", "Show Window", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(
                app,
                &[&capture_item, &window_item, &region_item, &control_item, &scroll_item, &show_item, &quit_item],
            )?;

            TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .tooltip("HDRShot")
                .menu(&menu)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "capture" => {
                        let settings = app.state::<Mutex<AppSettings>>();
                        let settings = settings.lock().unwrap().clone();
                        let editor_state = app.state::<Mutex<EditorState>>();
                        let monitor_idx = get_cursor_monitor_index();
                        match do_capture(monitor_idx, &settings, Some(&editor_state)) {
                            Ok(result) => {
                                let _ = app.emit("capture-result", &result);
                            }
                            Err(e) => tracing::error!("Tray capture failed: {e}"),
                        }
                    }
                    "capture_window" => {
                        let hwnd = unsafe {
                            windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow()
                        };
                        if !hwnd.is_invalid() {
                            let settings = app.state::<Mutex<AppSettings>>();
                            let settings = settings.lock().unwrap().clone();
                            let editor_state = app.state::<Mutex<EditorState>>();
                            match do_capture_window(hwnd.0 as usize, &settings, Some(&editor_state)) {
                                Ok(result) => {
                                    let _ = app.emit("capture-result", &result);
                                }
                                Err(e) => tracing::error!("Tray window capture failed: {e}"),
                            }
                        }
                    }
                    "capture_region" => {
                        let app_handle = app.clone();
                        std::thread::spawn(move || {
                            match do_native_region_capture(&app_handle) {
                                Ok(Some(result)) => {
                                    let _ = app_handle.emit("capture-result", &result);
                                }
                                Ok(None) => {}
                                Err(e) => tracing::error!("Tray region capture failed: {e}"),
                            }
                        });
                    }
                    "capture_control" => {
                        let app_handle = app.clone();
                        std::thread::spawn(move || {
                            match do_native_control_capture(&app_handle) {
                                Ok(Some(result)) => {
                                    let _ = app_handle.emit("capture-result", &result);
                                }
                                Ok(None) => {}
                                Err(e) => tracing::error!("Tray control capture failed: {e}"),
                            }
                        });
                    }
                    "capture_scroll" => {
                        let app_handle = app.clone();
                        std::thread::spawn(move || {
                            match do_native_scroll_capture(&app_handle) {
                                Ok(Some(result)) => {
                                    let _ = app_handle.emit("capture-result", &result);
                                }
                                Ok(None) => {}
                                Err(e) => tracing::error!("Tray scroll capture failed: {e}"),
                            }
                        });
                    }
                    "show" => {
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.show();
                            let _ = w.unminimize();
                            let _ = w.set_focus();
                        }
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let app = tray.app_handle();
                        if let Some(w) = app.get_webview_window("main") {
                            if w.is_visible().unwrap_or(false) {
                                let _ = w.hide();
                            } else {
                                let _ = w.show();
                                let _ = w.unminimize();
                                let _ = w.set_focus();
                            }
                        }
                    }
                })
                .build(app)?;

            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    let close_to_tray = window.app_handle()
                        .try_state::<Mutex<AppSettings>>()
                        .map(|s| s.lock().unwrap().close_to_tray)
                        .unwrap_or(true);
                    if close_to_tray {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                }
            }
        })
        .manage(Mutex::new(initial_settings))
        .manage(Mutex::new(RegisteredHotkeys::default()))
        .manage(Mutex::new(EditorState::default()))
        .invoke_handler(tauri::generate_handler![
            list_monitors,
            list_windows,
            capture_screen,
            capture_window_cmd,
            get_settings,
            update_settings,
            update_hotkeys,
            get_hotkey_status,
            check_hotkey_conflicts,
            resize_window,
            open_in_explorer,
            pick_folder,
            region_capture_native,
            control_capture_native,
            scroll_capture_native,
            save_region_preset,
            delete_region_preset,
            capture_region_preset,
            get_version,
            editor_open,
            editor_preview,
            editor_crop,
            editor_rotate,
            editor_flip,
            editor_reset,
            editor_export,
            editor_histogram,
            editor_close,
        ])
        .run(tauri::generate_context!())
        .expect("Failed to run HDRShot");
}
