const en: Record<string, string> = {
  // Main view - sections
  "section.monitors": "Monitors",
  "section.capture": "Capture",
  "section.output": "Output",

  // Monitor info
  "monitor.none_detected": "No monitors detected",
  "monitor.none_hint": "Try restarting the app or check your display settings",
  "monitor.primary": "Primary",

  // Capture buttons
  "capture.full_screen": "Full Screen",
  "capture.capturing": "Capturing...",
  "capture.capturing_in": "Capturing in {0}s...",
  "capture.window": "Window",
  "capture.region": "Region",
  "capture.control": "Control",
  "capture.scroll": "Scroll",
  "capture.pick_element": "Pick element",
  "capture.auto_scroll": "Auto-scroll",

  // Delay
  "delay.label": "Delay",
  "delay.off": "Off",
  "delay.seconds": "{0}s delay",

  // Output summary
  "output.algorithm": "Algorithm",
  "output.exposure": "Exposure",
  "output.format": "Format",
  "output.directory": "Directory",
  "output.clipboard": "Clipboard",
  "output.on": "On",
  "output.off": "Off",

  // Open folder
  "action.open_screenshots_folder": "Open screenshots folder",

  // Toast - success
  "toast.copied": "copied",
  "toast.show": "Show",

  // Toast - error
  "toast.capture_failed": "Capture failed",

  // Window picker
  "window_picker.title": "Window Capture",
  "window_picker.loading": "Loading windows...",
  "window_picker.no_windows": "No capturable windows found",
  "window_picker.refresh": "Refresh",

  // Settings view
  "settings.title": "Settings",
  "settings.tone_mapping": "Tone Mapping",
  "settings.exposure": "Exposure",
  "settings.format": "Format",
  "settings.quality": "Quality",
  "settings.output_dir": "Output Directory",
  "settings.browse": "Browse",
  "settings.copy_clipboard": "Copy to clipboard",
  "settings.launch_startup": "Launch at startup",
  "settings.close_tray": "Close to tray",
  "settings.crosshair": "Crosshair",
  "settings.magnifier": "Magnifier",
  "settings.hotkeys": "Hotkeys",
  "settings.hotkeys_updated": "Hotkeys updated",
  "settings.save": "Save",
  "settings.language": "Language",

  // Hotkey labels
  "hotkey.full_screen": "Full Screen",
  "hotkey.window": "Window",
  "hotkey.region": "Region",
  "hotkey.control": "Control",
  "hotkey.scroll": "Scroll",
  "hotkey.press": "Press...",
  "hotkey.none": "None",
  "hotkey.clear": "Clear hotkey",

  // Magnifier shapes
  "magnifier.square": "Square",
  "magnifier.circle": "Circle",

  // Algorithm options
  "algo.auto": "Auto (Intelligent)",
  "algo.reinhard": "Reinhard Extended",
  "algo.shoulder": "Shoulder",
  "algo.hable": "Hable (Uncharted 2)",
  "algo.aces": "ACES Filmic",
  "algo.agx": "AgX (Blender)",
  "algo.lilium": "Lilium BT.2446a (ITU)",
  "algo.linear": "Linear Clip (debug)",

  // Format options
  "format.png": "PNG",
  "format.jpeg": "JPEG",
  "format.webp_lossless": "WebP (lossless)",
  "format.webp_lossy": "WebP (lossy)",
  "format.bmp": "BMP",
  "format.tiff": "TIFF",
  "format.exr": "EXR (HDR)",
  "format.jxr": "JPEG XR (HDR)",

  // Editor
  "editor.title": "Editor",
  "editor.algorithm": "Algorithm",
  "editor.exposure": "Exposure",
  "editor.saturation": "Saturation",
  "editor.rotate": "Rotate",
  "editor.flip_h": "Flip H",
  "editor.flip_v": "Flip V",
  "editor.crop": "Crop",
  "editor.reset": "Reset",
  "editor.export": "Export",
  "editor.compare": "Compare",
  "editor.close": "Close",
  "editor.loading": "Rendering...",
  "editor.histogram": "Histogram",
  "editor.format": "Format",
  "editor.quality": "Quality",

  // Capture destination
  "settings.destination": "Capture Destination",
  "destination.file": "File",
  "destination.editor": "Editor",
  "destination.file_editor": "File + Editor",

  // Toast edit button
  "toast.edit": "Edit",

  // Error messages
  "error.capture_failed": "Capture failed: {0}",
  "error.window_capture_failed": "Window capture failed: {0}",
  "error.region_capture_failed": "Region capture failed: {0}",
  "error.control_capture_failed": "Control capture failed: {0}",
  "error.scroll_capture_failed": "Scroll capture failed: {0}",
  "error.settings_save_failed": "Settings save failed: {0}",

  // Accessibility
  "a11y.settings_button": "Open settings",
  "a11y.back_button": "Go back",
  "a11y.refresh_button": "Refresh window list",
  "a11y.monitor_select": "Select monitor {0}",
  "a11y.monitor_selected": "Monitor {0} selected",
  "a11y.capture_delay": "Set capture delay to {0}",
  "a11y.capture_fullscreen": "Capture full screen",
  "a11y.capture_window": "Open window picker",
  "a11y.capture_region": "Capture region",
  "a11y.capture_control": "Capture UI control",
  "a11y.capture_scroll": "Capture with scroll",
  "a11y.capture_preset": "Capture preset {0}",
  "a11y.delete_preset": "Delete preset {0}",
  "a11y.open_folder": "Open screenshots folder",
  "a11y.toast_dismiss": "Dismiss notification",
  "a11y.toast_show_file": "Show file in explorer",
  "a11y.tone_mapping_select": "Select tone mapping algorithm",
  "a11y.exposure_slider": "Exposure adjustment",
  "a11y.format_select": "Select output format",
  "a11y.quality_slider": "Output quality",
  "a11y.crosshair_slider": "Crosshair thickness",
  "a11y.magnifier_shape": "Select magnifier shape: {0}",
  "a11y.output_dir_input": "Output directory path",
  "a11y.browse_folder": "Browse for output folder",
  "a11y.preset_name_input": "Name for region preset",
  "a11y.save_preset": "Save region preset",
  "a11y.skip_preset": "Skip saving preset",
  "a11y.language_select": "Select language",
  "a11y.high_contrast_toggle": "Toggle high contrast mode",
  "a11y.capture_result": "Captured {0}x{1} image saved to {2}",
  "a11y.section_monitors": "Monitors section",
  "a11y.section_capture": "Capture section",
  "a11y.section_output": "Output settings section",
  "a11y.section_saved_regions": "Saved regions section",
  "a11y.hotkey_record": "Record hotkey for {0}",
  "a11y.hotkey_clear": "Clear hotkey for {0}",
  "settings.high_contrast": "High contrast",
};

export default en;
