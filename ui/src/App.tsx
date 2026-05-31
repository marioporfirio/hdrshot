import { useState, useEffect, useCallback, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { t, setLocale, getLocale, onLocaleChange, type Locale } from "./i18n";
const VIEW_SIZES: Record<string, [number, number]> = {
  main: [540, 750],
  settings: [540, 850],
  "window-picker": [540, 600],
  editor: [900, 700],
};

function resizeToView(view: string) {
  const [w, h] = VIEW_SIZES[view] ?? VIEW_SIZES.main;
  invoke("resize_window", { width: w, height: h });
}

interface MonitorInfo {
  name: string;
  device_name: string;
  rect: { x: number; y: number; width: number; height: number };
  is_primary: boolean;
  color_mode: "Sdr" | "Hdr";
  bits_per_color: number;
  max_luminance: number;
  min_luminance: number;
  dpi: number;
  sdr_white_scrgb: number | null;
}

interface CaptureResult {
  path: string;
  width: number;
  height: number;
  is_hdr: boolean;
  sdr_white_nits: number | null;
  elapsed_ms: number;
}

interface WindowInfo {
  hwnd: number;
  title: string;
  class_name: string;
  rect: { x: number; y: number; width: number; height: number };
}

interface HotkeyConfig {
  fullscreen: string;
  window: string;
  region: string;
  control: string;
  scroll: string;
}

interface HotkeyStatus {
  action: string;
  hotkey: string;
  registered: boolean;
  error: string | null;
}

interface AppSettings {
  output_dir: string;
  algorithm:
    | "Auto"
    | "Shoulder"
    | "AcesFilmic"
    | "Hable"
    | "ReinhardExtended"
    | "AgX"
    | "Lilium"
    | "LinearClip";
  exposure: number;
  auto_copy_clipboard: boolean;
  crosshair_thickness: number;
  magnifier_shape: string;
  hotkeys: HotkeyConfig;
  launch_at_startup: boolean;
  close_to_tray: boolean;
  output_format: "Png" | "Jpeg" | "WebPLossless" | "WebPLossy" | "Bmp" | "Tiff" | "Exr" | "Jxr";
  jpeg_quality: number;
  language: string;
  region_presets: RegionPreset[];
  high_contrast: boolean;
  capture_destination: string;
}

interface RegionPreset {
  name: string;
  x: number;
  y: number;
  width: number;
  height: number;
}


type View = "main" | "settings" | "window-picker" | "editor";

/** Hook to re-render when locale changes */
function useLocale() {
  const [, setTick] = useState(0);
  useEffect(() => {
    return onLocaleChange(() => setTick((n) => n + 1));
  }, []);
  return getLocale();
}

function App() {
  const [monitors, setMonitors] = useState<MonitorInfo[]>([]);
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [capturing, setCapturing] = useState(false);
  const [toast, setToast] = useState<CaptureResult | null>(null);
  const [errorToast, setErrorToast] = useState<string | null>(null);
  const [view, setView] = useState<View>("main");
  const [selectedMonitor, setSelectedMonitor] = useState<number | null>(null);
  const [captureDelay, setCaptureDelay] = useState(0); // 0, 3, 5, 10
  const [countdown, setCountdown] = useState<number | null>(null);
  const [lastCapturedRegion, setLastCapturedRegion] = useState<{x: number; y: number; width: number; height: number} | null>(null);
  const [presetNameInput, setPresetNameInput] = useState("");
  const [showSavePreset, setShowSavePreset] = useState(false);

  const captureButtonRef = useRef<HTMLButtonElement>(null);

  // Subscribe to locale changes for re-rendering
  useLocale();

  // Escape key: return to main view
  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && view !== "main") {
        setView("main");
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [view]);

  useEffect(() => {
    invoke<MonitorInfo[]>("list_monitors").then(setMonitors);
    invoke<AppSettings>("get_settings").then((s) => {
      setSettings(s);
      // Initialize locale from persisted settings
      if (s.language === "pt-BR" || s.language === "en") {
        setLocale(s.language as Locale);
      }
    });

    const unlisten = listen<CaptureResult>("capture-result", (event) => {
      setToast(event.payload);
      setCapturing(false);
    });

    const unlistenRegion = listen<{x: number; y: number; width: number; height: number}>("region-captured-coords", (event) => {
      setLastCapturedRegion(event.payload);
      setShowSavePreset(true);
      setPresetNameInput("");
    });

    return () => {
      unlisten.then((f) => f());
      unlistenRegion.then((f) => f());
    };
  }, []);

  // Resize window when switching views
  useEffect(() => {
    resizeToView(view);
  }, [view]);

  useEffect(() => {
    if (toast) {
      const timer = setTimeout(() => setToast(null), 8000);
      return () => clearTimeout(timer);
    }
  }, [toast]);

  useEffect(() => {
    if (errorToast) {
      const timer = setTimeout(() => setErrorToast(null), 6000);
      return () => clearTimeout(timer);
    }
  }, [errorToast]);

  const showError = useCallback((msg: string) => {
    // Clean up Rust error strings for user display
    const clean = String(msg).replace(/^Error: /, "");
    setErrorToast(clean);
  }, []);

  const doCapture = useCallback(async () => {
    try {
      const result = await invoke<CaptureResult>("capture_screen", {
        monitorIndex: selectedMonitor,
      });
      setToast(result);
      const dest = settings?.capture_destination ?? "file";
      if (dest === "editor" || dest === "file+editor") {
        setView("editor");
      }
    } catch (e) {
      showError(t("error.capture_failed", String(e)));
    } finally {
      setCapturing(false);
      setCountdown(null);
    }
  }, [selectedMonitor, showError, settings]);

  const handleCapture = useCallback(async () => {
    if (capturing) return;
    setCapturing(true);
    if (captureDelay > 0) {
      // Start countdown, then capture
      let remaining = captureDelay;
      setCountdown(remaining);
      const timer = setInterval(() => {
        remaining -= 1;
        if (remaining <= 0) {
          clearInterval(timer);
          setCountdown(null);
          doCapture();
        } else {
          setCountdown(remaining);
        }
      }, 1000);
    } else {
      doCapture();
    }
  }, [capturing, captureDelay, doCapture]);

  const handleWindowCapture = useCallback(async (hwnd: number) => {
    if (capturing) return;
    setCapturing(true);
    try {
      const result = await invoke<CaptureResult>("capture_window_cmd", { hwnd });
      setToast(result);
      const dest = settings?.capture_destination ?? "file";
      if (dest === "editor" || dest === "file+editor") {
        setView("editor");
      } else {
        setView("main");
      }
    } catch (e) {
      showError(t("error.window_capture_failed", String(e)));
      setView("main");
    } finally {
      setCapturing(false);
    }
  }, [capturing, showError, settings]);

  const handleRegionCapture = useCallback(async () => {
    if (capturing) return;
    setCapturing(true);
    try {
      const result = await invoke<CaptureResult | null>("region_capture_native");
      if (result) {
        setToast(result);
        const dest = settings?.capture_destination ?? "file";
        if (dest === "editor" || dest === "file+editor") {
          setView("editor");
        }
      }
    } catch (e) {
      showError(t("error.region_capture_failed", String(e)));
    } finally {
      setCapturing(false);
    }
  }, [capturing, showError, settings]);

  const handleControlCapture = useCallback(async () => {
    if (capturing) return;
    setCapturing(true);
    try {
      const result = await invoke<CaptureResult | null>("control_capture_native");
      if (result) {
        setToast(result);
        const dest = settings?.capture_destination ?? "file";
        if (dest === "editor" || dest === "file+editor") {
          setView("editor");
        }
      }
    } catch (e) {
      showError(t("error.control_capture_failed", String(e)));
    } finally {
      setCapturing(false);
    }
  }, [capturing, showError, settings]);

  const handleScrollCapture = useCallback(async () => {
    if (capturing) return;
    setCapturing(true);
    try {
      const result = await invoke<CaptureResult | null>("scroll_capture_native");
      if (result) {
        setToast(result);
        const dest = settings?.capture_destination ?? "file";
        if (dest === "editor" || dest === "file+editor") {
          setView("editor");
        }
      }
    } catch (e) {
      showError(t("error.scroll_capture_failed", String(e)));
    } finally {
      setCapturing(false);
    }
  }, [capturing, showError, settings]);

  const handleSavePreset = useCallback(async () => {
    if (!lastCapturedRegion || !presetNameInput.trim()) return;
    try {
      await invoke("save_region_preset", {
        name: presetNameInput.trim(),
        x: lastCapturedRegion.x,
        y: lastCapturedRegion.y,
        width: lastCapturedRegion.width,
        height: lastCapturedRegion.height,
      });
      // Refresh settings to get updated presets list
      const updated = await invoke<AppSettings>("get_settings");
      setSettings(updated);
      setShowSavePreset(false);
      setLastCapturedRegion(null);
    } catch (e) {
      showError(`Save preset failed: ${e}`);
    }
  }, [lastCapturedRegion, presetNameInput, showError]);

  const handleDeletePreset = useCallback(async (name: string) => {
    try {
      await invoke("delete_region_preset", { name });
      const updated = await invoke<AppSettings>("get_settings");
      setSettings(updated);
    } catch (e) {
      showError(`Delete preset failed: ${e}`);
    }
  }, [showError]);

  const handleCapturePreset = useCallback(async (name: string) => {
    if (capturing) return;
    setCapturing(true);
    try {
      const result = await invoke<CaptureResult>("capture_region_preset", { name });
      setToast(result);
    } catch (e) {
      showError(`Preset capture failed: ${e}`);
    } finally {
      setCapturing(false);
    }
  }, [capturing, showError]);

  const openInExplorer = useCallback((path: string) => {
    invoke("open_in_explorer", { path });
  }, []);


  if (view === "settings" && settings) {
    return (
      <SettingsView
        settings={settings}
        onSave={async (s) => {
          try {
            await invoke("update_settings", { newSettings: s });
            setSettings(s);
            setView("main");
          } catch (e) {
            showError(t("error.settings_save_failed", String(e)));
          }
        }}
        onBack={() => setView("main")}
      />
    );
  }

  if (view === "window-picker") {
    return (
      <WindowPickerView
        onCapture={handleWindowCapture}
        onBack={() => setView("main")}
        capturing={capturing}
      />
    );
  }

  if (view === "editor") {
    return (
      <EditorView
        settings={settings}
        onClose={() => {
          invoke("editor_close");
          setView("main");
        }}
      />
    );
  }

  return (
    <div className={`flex flex-col h-screen bg-zinc-950 text-zinc-100${settings?.high_contrast ? " high-contrast" : ""}`} aria-busy={capturing}>
      {/* Screen reader live region for capture results */}
      <div className="sr-only" role="status" aria-live="polite" aria-atomic="true">
        {toast ? t("a11y.capture_result", String(toast.width), String(toast.height), toast.path) : ""}
      </div>

      <header className="flex items-center justify-between px-5 pt-5 pb-3 shrink-0">
        <div>
          <h1 className="text-2xl font-bold tracking-tight">
            <span style={{ color: "var(--color-accent)" }}>HDR</span>Shot
          </h1>
        </div>
        <button
          onClick={() => setView("settings")}
          aria-label={t("a11y.settings_button")}
          className="text-zinc-400 hover:text-zinc-100 transition-colors p-1.5 rounded-md hover:bg-zinc-800 focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
          title={t("settings.title")}
        >
          <svg
            width="18"
            height="18"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            strokeWidth="2"
            aria-hidden="true"
          >
            <path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z" />
            <circle cx="12" cy="12" r="3" />
          </svg>
        </button>
      </header>

      <div className="flex-1 px-5 pb-5 flex flex-col gap-5 overflow-y-auto">
        {/* Monitors */}
        <section role="region" aria-label={t("a11y.section_monitors")}>
          <h2 className="text-xs font-semibold uppercase tracking-wider text-zinc-500 mb-2">
            {t("section.monitors")}
          </h2>
          <div className="grid gap-2" role="listbox" aria-label={t("section.monitors")}>
            {monitors.length === 0 && (
              <div className="rounded-lg border border-zinc-800 bg-zinc-900 px-4 py-6 text-center">
                <p className="text-sm text-zinc-400">{t("monitor.none_detected")}</p>
                <p className="text-[10px] text-zinc-600 mt-1">
                  {t("monitor.none_hint")}
                </p>
              </div>
            )}
            {monitors.map((m, i) => (
              <button
                key={i}
                role="option"
                aria-selected={selectedMonitor === i}
                aria-label={selectedMonitor === i ? t("a11y.monitor_selected", m.name || m.device_name) : t("a11y.monitor_select", m.name || m.device_name)}
                onClick={() =>
                  setSelectedMonitor(selectedMonitor === i ? null : i)
                }
                className={`flex items-center justify-between rounded-lg border px-4 py-3 transition-colors text-left focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900 ${
                  selectedMonitor === i
                    ? "border-cyan-700 bg-cyan-950/30"
                    : "border-zinc-800 bg-zinc-900 hover:border-zinc-700"
                }`}
              >
                <div className="flex items-center gap-2 min-w-0">
                  <span className="font-medium text-sm truncate">
                    {m.name || m.device_name}
                  </span>
                  <span className="text-zinc-500 text-xs shrink-0">
                    {m.rect.width}&times;{m.rect.height}
                  </span>
                  {m.is_primary && (
                    <span className="text-[10px] bg-zinc-800 text-zinc-400 px-1.5 py-0.5 rounded shrink-0">
                      {t("monitor.primary")}
                    </span>
                  )}
                </div>
                <div className="flex items-center gap-2">
                  {m.sdr_white_scrgb && (
                    <span className="text-xs text-zinc-500">
                      SDR {(m.sdr_white_scrgb * 80).toFixed(0)}cd
                    </span>
                  )}
                  <span className="text-xs text-zinc-400">
                    {m.max_luminance.toFixed(0)}cd
                  </span>
                  <span
                    className={`text-[10px] font-semibold px-1.5 py-0.5 rounded ${
                      m.color_mode === "Hdr"
                        ? "bg-cyan-900/50 text-cyan-400"
                        : "bg-zinc-800 text-zinc-400"
                    }`}
                  >
                    {m.color_mode === "Hdr" ? "HDR" : "SDR"}
                  </span>
                </div>
              </button>
            ))}
          </div>
        </section>

        {/* Capture */}
        <section role="region" aria-label={t("a11y.section_capture")}>
          <div className="flex items-center justify-between mb-2">
            <h2 className="text-xs font-semibold uppercase tracking-wider text-zinc-500">
              {t("section.capture")}
            </h2>
            {/* Delay selector */}
            <div className="flex items-center gap-1" role="radiogroup" aria-label={t("delay.label")}>
              <span className="text-[10px] text-zinc-600 mr-1">{t("delay.label")}</span>
              {[0, 3, 5, 10].map((d) => (
                <button
                  key={d}
                  role="radio"
                  aria-checked={captureDelay === d}
                  aria-label={t("a11y.capture_delay", d === 0 ? t("delay.off") : `${d}s`)}
                  onClick={() => setCaptureDelay(d)}
                  className={`text-[10px] px-1.5 py-0.5 rounded transition-colors focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900 ${
                    captureDelay === d
                      ? "bg-cyan-800 text-cyan-200"
                      : "bg-zinc-800 text-zinc-500 hover:text-zinc-300"
                  }`}
                >
                  {d === 0 ? t("delay.off") : `${d}s`}
                </button>
              ))}
            </div>
          </div>
          <div className="grid grid-cols-2 gap-2">
            <button
              ref={captureButtonRef}
              onClick={handleCapture}
              disabled={capturing}
              aria-label={t("a11y.capture_fullscreen")}
              className="flex flex-col items-center justify-center gap-1 rounded-lg border border-zinc-800 bg-zinc-900 px-4 py-4 hover:border-cyan-800 hover:bg-zinc-800/80 transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-wait col-span-2 focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
            >
              <span className="font-medium text-sm">
                {countdown !== null
                  ? t("capture.capturing_in", countdown)
                  : capturing
                  ? t("capture.capturing")
                  : t("capture.full_screen")}
              </span>
              <span className="text-[10px] text-zinc-500">
                {settings ? formatHotkey(settings.hotkeys.fullscreen) : ""}
                {captureDelay > 0 && !capturing ? ` · ${t("delay.seconds", captureDelay)}` : ""}
              </span>
            </button>
            <button
              onClick={() => setView("window-picker")}
              disabled={capturing}
              aria-label={t("a11y.capture_window")}
              className="flex flex-col items-center justify-center gap-1 rounded-lg border border-zinc-800 bg-zinc-900 px-4 py-4 hover:border-cyan-800 hover:bg-zinc-800/80 transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-wait focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
            >
              <span className="font-medium text-sm">{t("capture.window")}</span>
              <span className="text-[10px] text-zinc-500">{settings ? formatHotkey(settings.hotkeys.window) : ""}</span>
            </button>
            <button
              onClick={handleRegionCapture}
              disabled={capturing}
              aria-label={t("a11y.capture_region")}
              className="flex flex-col items-center justify-center gap-1 rounded-lg border border-zinc-800 bg-zinc-900 px-4 py-4 hover:border-cyan-800 hover:bg-zinc-800/80 transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-wait focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
            >
              <span className="font-medium text-sm">{t("capture.region")}</span>
              <span className="text-[10px] text-zinc-500">{settings ? formatHotkey(settings.hotkeys.region) : ""}</span>
            </button>
            <button
              onClick={handleControlCapture}
              disabled={capturing}
              aria-label={t("a11y.capture_control")}
              className="flex flex-col items-center justify-center gap-1 rounded-lg border border-zinc-800 bg-zinc-900 px-4 py-4 hover:border-cyan-800 hover:bg-zinc-800/80 transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-wait focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
            >
              <span className="font-medium text-sm">{t("capture.control")}</span>
              <span className="text-[10px] text-zinc-500">{settings?.hotkeys.control ? formatHotkey(settings.hotkeys.control) : t("capture.pick_element")}</span>
            </button>
            <button
              onClick={handleScrollCapture}
              disabled={capturing}
              aria-label={t("a11y.capture_scroll")}
              className="flex flex-col items-center justify-center gap-1 rounded-lg border border-zinc-800 bg-zinc-900 px-4 py-4 hover:border-cyan-800 hover:bg-zinc-800/80 transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-wait focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
            >
              <span className="font-medium text-sm">{t("capture.scroll")}</span>
              <span className="text-[10px] text-zinc-500">{settings?.hotkeys.scroll ? formatHotkey(settings.hotkeys.scroll) : t("capture.auto_scroll")}</span>
            </button>
          </div>
        </section>

        {/* Saved Regions */}
        {settings && settings.region_presets && settings.region_presets.length > 0 && (
          <section role="region" aria-label={t("a11y.section_saved_regions")}>
            <h2 className="text-xs font-semibold uppercase tracking-wider text-zinc-500 mb-2">
              Saved Regions
            </h2>
            <div className="grid gap-1.5">
              {settings.region_presets.map((preset) => (
                <div
                  key={preset.name}
                  className="flex items-center justify-between rounded-lg border border-zinc-800 bg-zinc-900 px-3 py-2"
                >
                  <div className="min-w-0">
                    <span className="text-sm font-medium text-zinc-200 truncate block">{preset.name}</span>
                    <span className="text-[10px] text-zinc-500">
                      {preset.width}&times;{preset.height} at ({preset.x}, {preset.y})
                    </span>
                  </div>
                  <div className="flex gap-1.5 shrink-0 ml-2">
                    <button
                      onClick={() => handleCapturePreset(preset.name)}
                      disabled={capturing}
                      aria-label={t("a11y.capture_preset", preset.name)}
                      className="text-[11px] bg-cyan-800 hover:bg-cyan-700 text-cyan-100 px-2.5 py-1 rounded transition-colors disabled:opacity-50 focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
                    >
                      Capture
                    </button>
                    <button
                      onClick={() => handleDeletePreset(preset.name)}
                      aria-label={t("a11y.delete_preset", preset.name)}
                      className="text-[11px] text-zinc-500 hover:text-red-400 px-1.5 py-1 rounded transition-colors focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
                      title="Delete preset"
                    >
                      <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
                        <path d="M18 6L6 18M6 6l12 12" />
                      </svg>
                    </button>
                  </div>
                </div>
              ))}
            </div>
          </section>
        )}

        {/* Save region preset prompt */}
        {showSavePreset && lastCapturedRegion && (
          <section role="dialog" aria-label={t("a11y.save_preset")}>
            <div className="rounded-lg border border-cyan-800/50 bg-cyan-950/20 px-3 py-2.5">
              <div className="text-xs text-cyan-300 mb-1.5">
                Save this region? ({lastCapturedRegion.width}&times;{lastCapturedRegion.height})
              </div>
              <div className="flex gap-2">
                <input
                  type="text"
                  placeholder="Preset name..."
                  aria-label={t("a11y.preset_name_input")}
                  value={presetNameInput}
                  onChange={(e) => setPresetNameInput(e.target.value)}
                  onKeyDown={(e) => { if (e.key === "Enter") handleSavePreset(); if (e.key === "Escape") setShowSavePreset(false); }}
                  className="flex-1 bg-zinc-900 border border-zinc-700 rounded px-2 py-1 text-xs text-zinc-200 focus:border-cyan-600 focus:outline-none min-w-0 focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
                  autoFocus
                />
                <button
                  onClick={handleSavePreset}
                  disabled={!presetNameInput.trim()}
                  aria-label={t("a11y.save_preset")}
                  className="text-[11px] bg-cyan-700 hover:bg-cyan-600 text-white px-2.5 py-1 rounded transition-colors disabled:opacity-40 focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
                >
                  Save
                </button>
                <button
                  onClick={() => setShowSavePreset(false)}
                  aria-label={t("a11y.skip_preset")}
                  className="text-[11px] text-zinc-500 hover:text-zinc-300 px-1.5 py-1 rounded transition-colors focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
                >
                  Skip
                </button>
              </div>
            </div>
          </section>
        )}

        {/* Settings summary */}
        {settings && (
          <section role="region" aria-label={t("a11y.section_output")}>
            <h2 className="text-xs font-semibold uppercase tracking-wider text-zinc-500 mb-2">
              {t("section.output")}
            </h2>
            <div className="rounded-lg border border-zinc-800 bg-zinc-900 px-4 py-3 text-xs text-zinc-400 space-y-1">
              <div className="flex justify-between">
                <span>{t("output.algorithm")}</span>
                <span className="text-zinc-300">
                  {algorithmLabel(settings.algorithm)}
                </span>
              </div>
              <div className="flex justify-between">
                <span>{t("output.exposure")}</span>
                <span className="text-zinc-300">
                  {settings.exposure >= 0 ? "+" : ""}
                  {settings.exposure.toFixed(1)} EV
                </span>
              </div>
              <div className="flex justify-between">
                <span>{t("output.format")}</span>
                <span className="text-zinc-300">
                  {formatLabel(settings.output_format)}
                </span>
              </div>
              <div className="flex justify-between">
                <span>{t("output.directory")}</span>
                <span
                  className="text-zinc-300 truncate ml-4 max-w-[240px]"
                  title={settings.output_dir}
                >
                  {settings.output_dir}
                </span>
              </div>
              <div className="flex justify-between">
                <span>{t("output.clipboard")}</span>
                <span className="text-zinc-300">
                  {settings.auto_copy_clipboard ? t("output.on") : t("output.off")}
                </span>
              </div>
            </div>
          </section>
        )}

        {/* Open screenshots folder */}
        {settings && (
          <button
            onClick={() => openInExplorer(settings.output_dir)}
            aria-label={t("a11y.open_folder")}
            className="w-full flex items-center justify-center gap-2 text-sm text-zinc-400 hover:text-cyan-400 transition-colors py-2 focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900 rounded-md"
          >
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
              <path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z" />
            </svg>
            {t("action.open_screenshots_folder")}
          </button>
        )}
      </div>

      {/* Success Toast */}
      {toast && (
        <div className="fixed bottom-4 right-4 left-4 animate-slide-up z-50" role="alert" aria-live="polite">
          <div className="bg-zinc-800 border border-zinc-700 rounded-lg p-3 shadow-xl flex items-start gap-3">
            <div className="flex-1 min-w-0">
              <div className="text-sm font-medium text-zinc-100 flex items-center gap-1.5">
                <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="#22c55e" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round" className="shrink-0" aria-hidden="true">
                  <path d="M20 6L9 17l-5-5" />
                </svg>
                {toast.width}&times;{toast.height}
                {toast.is_hdr && (
                  <span className="text-[10px] bg-cyan-900/50 text-cyan-400 px-1.5 py-0.5 rounded">
                    HDR
                  </span>
                )}
                {settings?.auto_copy_clipboard && (
                  <span className="text-[10px] text-zinc-500">
                    · {t("toast.copied")}
                  </span>
                )}
              </div>
              <div className="text-xs text-zinc-400 truncate mt-0.5">
                {extractFilename(toast.path)}
              </div>
              <div className="text-[10px] text-zinc-500 mt-0.5">
                {toast.elapsed_ms.toFixed(0)}ms
                {toast.sdr_white_nits &&
                  ` · SDR white ${toast.sdr_white_nits.toFixed(0)}cd`}
              </div>
            </div>
            <div className="flex gap-1.5 shrink-0">
              <button
                onClick={() => openInExplorer(toast.path)}
                aria-label={t("a11y.toast_show_file")}
                className="text-xs bg-zinc-700 hover:bg-zinc-600 text-zinc-200 px-2.5 py-1.5 rounded transition-colors focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
              >
                {t("toast.show")}
              </button>
              <button
                onClick={() => {
                  setToast(null);
                  setView("editor");
                }}
                className="text-xs bg-cyan-800 hover:bg-cyan-700 text-cyan-100 px-2.5 py-1.5 rounded transition-colors focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
              >
                {t("toast.edit")}
              </button>
              <button
                onClick={() => setToast(null)}
                aria-label={t("a11y.toast_dismiss")}
                className="text-xs text-zinc-500 hover:text-zinc-300 px-1.5 py-1.5 rounded transition-colors focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
              >
                ✕
              </button>
            </div>
          </div>
        </div>
      )}

      {/* Error Toast */}
      {errorToast && (
        <div className="fixed bottom-4 right-4 left-4 animate-slide-up z-50" role="alert" aria-live="assertive">
          <div className="bg-red-950/90 border border-red-800/60 rounded-lg p-3 shadow-xl flex items-start gap-3">
            <div className="flex-1 min-w-0">
              <div className="text-sm font-medium text-red-200 flex items-center gap-1.5">
                <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="#f87171" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round" className="shrink-0" aria-hidden="true">
                  <circle cx="12" cy="12" r="10" />
                  <path d="M12 8v4M12 16h.01" />
                </svg>
                {t("toast.capture_failed")}
              </div>
              <div className="text-xs text-red-300/70 mt-0.5">
                {errorToast}
              </div>
            </div>
            <button
              onClick={() => setErrorToast(null)}
              aria-label={t("a11y.toast_dismiss")}
              className="text-xs text-red-400/60 hover:text-red-300 px-1.5 py-1.5 rounded transition-colors shrink-0 focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
            >
              ✕
            </button>
          </div>
        </div>
      )}
    </div>
  );
}

function WindowPickerView({
  onCapture,
  onBack,
  capturing,
}: {
  onCapture: (hwnd: number) => void;
  onBack: () => void;
  capturing: boolean;
}) {
  const [windows, setWindows] = useState<WindowInfo[]>([]);
  const [loading, setLoading] = useState(true);

  const refresh = useCallback(() => {
    setLoading(true);
    invoke<WindowInfo[]>("list_windows").then((w) => {
      setWindows(w);
      setLoading(false);
    });
  }, []);

  useEffect(() => {
    refresh();
  }, [refresh]);

  return (
    <div className="flex flex-col min-h-screen bg-zinc-950 text-zinc-100">
      <header className="flex items-center gap-3 px-5 pt-5 pb-3 shrink-0">
        <button
          onClick={onBack}
          aria-label={t("a11y.back_button")}
          className="text-zinc-400 hover:text-zinc-100 transition-colors p-1 rounded-md hover:bg-zinc-800 focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
        >
          <svg
            width="18"
            height="18"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            strokeWidth="2"
            aria-hidden="true"
          >
            <path d="M19 12H5M12 19l-7-7 7-7" />
          </svg>
        </button>
        <h1 className="text-lg font-semibold flex-1">{t("window_picker.title")}</h1>
        <button
          onClick={refresh}
          aria-label={t("a11y.refresh_button")}
          className="text-zinc-400 hover:text-zinc-100 transition-colors p-1.5 rounded-md hover:bg-zinc-800 focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
          title={t("window_picker.refresh")}
        >
          <svg
            width="16"
            height="16"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            strokeWidth="2"
            aria-hidden="true"
          >
            <path d="M21 12a9 9 0 1 1-3.15-6.85" />
            <path d="M21 3v6h-6" />
          </svg>
        </button>
      </header>

      <div className="flex-1 px-5 pb-5 overflow-y-auto" aria-busy={loading}>
        {loading ? (
          <div className="text-zinc-500 text-sm text-center py-8" role="status">
            {t("window_picker.loading")}
          </div>
        ) : windows.length === 0 ? (
          <div className="text-zinc-500 text-sm text-center py-8" role="status">
            {t("window_picker.no_windows")}
          </div>
        ) : (
          <div className="grid gap-1.5" role="list" aria-label={t("window_picker.title")}>
            {windows.map((w) => (
              <button
                key={w.hwnd}
                role="listitem"
                onClick={() => onCapture(w.hwnd)}
                disabled={capturing}
                aria-label={`${w.title} - ${w.rect.width}x${w.rect.height}`}
                className="flex items-center justify-between rounded-lg border border-zinc-800 bg-zinc-900 px-4 py-2.5 text-left hover:border-cyan-800 hover:bg-zinc-800/80 transition-colors disabled:opacity-50 disabled:cursor-wait focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
              >
                <div className="min-w-0">
                  <div className="text-sm font-medium truncate">
                    {w.title}
                  </div>
                  <div className="text-[10px] text-zinc-500 mt-0.5">
                    {w.rect.width}&times;{w.rect.height} · {w.class_name}
                  </div>
                </div>
              </button>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

// ─── Editor View ────────────────────────────────────────────────────────────

interface EditorInfo {
  width: number;
  height: number;
  is_hdr: boolean;
  sdr_white_nits: number | null;
}

interface HistogramData {
  r: number[];
  g: number[];
  b: number[];
  lum: number[];
}

function EditorView({
  settings,
  onClose,
}: {
  settings: AppSettings | null;
  onClose: () => void;
}) {
  useLocale();
  const [info, setInfo] = useState<EditorInfo | null>(null);
  const [previewUrl, setPreviewUrl] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [histogram, setHistogram] = useState<HistogramData | null>(null);
  const [error, setError] = useState<string | null>(null);

  // Tone mapping controls
  const [algorithm, setAlgorithm] = useState<AppSettings["algorithm"]>(
    settings?.algorithm ?? "ReinhardExtended"
  );
  const [exposure, setExposure] = useState(settings?.exposure ?? 0);
  const [saturation, setSaturation] = useState(1.0);

  // Compare mode
  const [compareMode, setCompareMode] = useState(false);
  const [compareAlgorithm, setCompareAlgorithm] = useState<AppSettings["algorithm"]>("Shoulder");
  const [comparePreviewUrl, setComparePreviewUrl] = useState<string | null>(null);

  // Export controls
  const [exportFormat, setExportFormat] = useState<AppSettings["output_format"]>(
    settings?.output_format ?? "Png"
  );
  const [exportQuality, setExportQuality] = useState(settings?.jpeg_quality ?? 90);
  const [exporting, setExporting] = useState(false);

  // Debounce timer ref
  const debounceRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  // Open editor on mount
  useEffect(() => {
    invoke<EditorInfo>("editor_open")
      .then((editorInfo) => {
        setInfo(editorInfo);
      })
      .catch((e) => {
        setError(`Failed to open editor: ${e}`);
      });

    return () => {
      if (debounceRef.current) clearTimeout(debounceRef.current);
    };
  }, []);

  // Request preview when params change
  const requestPreview = useCallback(
    (alg: string, exp: number, sat: number) => {
      if (debounceRef.current) clearTimeout(debounceRef.current);
      debounceRef.current = setTimeout(async () => {
        setLoading(true);
        try {
          const params = {
            algorithm: alg,
            exposure: exp,
            saturation: sat,
            max_preview_size: 1920,
          };
          const [url, hist] = await Promise.all([
            invoke<string>("editor_preview", { params }),
            invoke<HistogramData>("editor_histogram", { params }),
          ]);
          setPreviewUrl(url);
          setHistogram(hist);
          setError(null);
        } catch (e) {
          setError(`Preview failed: ${e}`);
        } finally {
          setLoading(false);
        }
      }, 200);
    },
    []
  );

  // Request compare preview (full resolution for detail comparison)
  const [compareLoading, setCompareLoading] = useState(false);
  const requestComparePreview = useCallback(
    (alg: string, exp: number, sat: number) => {
      setCompareLoading(true);
      invoke<string>("editor_preview", {
        params: {
          algorithm: alg,
          exposure: exp,
          saturation: sat,
          max_preview_size: 1920,
        },
      })
        .then((url) => {
          setComparePreviewUrl(url);
          setCompareLoading(false);
        })
        .catch((e) => {
          console.error("Compare preview failed:", e);
          setCompareLoading(false);
        });
    },
    []
  );

  // Trigger preview on param changes
  useEffect(() => {
    if (info) {
      requestPreview(algorithm, exposure, saturation);
    }
  }, [algorithm, exposure, saturation, info, requestPreview]);

  // Trigger compare preview on param changes
  useEffect(() => {
    if (compareMode && info) {
      requestComparePreview(compareAlgorithm, exposure, saturation);
    }
  }, [compareMode, compareAlgorithm, exposure, saturation, info, requestComparePreview]);

  const handleRotate = useCallback(async () => {
    try {
      await invoke("editor_rotate");
      requestPreview(algorithm, exposure, saturation);
    } catch (e) {
      setError(`Rotate failed: ${e}`);
    }
  }, [algorithm, exposure, saturation, requestPreview]);

  const handleFlip = useCallback(
    async (direction: string) => {
      try {
        await invoke("editor_flip", { direction });
        requestPreview(algorithm, exposure, saturation);
      } catch (e) {
        setError(`Flip failed: ${e}`);
      }
    },
    [algorithm, exposure, saturation, requestPreview]
  );

  const handleReset = useCallback(async () => {
    try {
      await invoke("editor_reset");
      setExposure(settings?.exposure ?? 0);
      setSaturation(1.0);
      setAlgorithm(settings?.algorithm ?? "ReinhardExtended");
      requestPreview(
        settings?.algorithm ?? "ReinhardExtended",
        settings?.exposure ?? 0,
        1.0
      );
    } catch (e) {
      setError(`Reset failed: ${e}`);
    }
  }, [settings, requestPreview]);

  const handleExport = useCallback(async () => {
    setExporting(true);
    try {
      const path = await invoke<string>("editor_export", {
        params: {
          format: exportFormat,
          quality: exportQuality,
          algorithm,
          exposure,
          saturation,
        },
      });
      // Open in explorer after export
      invoke("open_in_explorer", { path });
    } catch (e) {
      setError(`Export failed: ${e}`);
    } finally {
      setExporting(false);
    }
  }, [exportFormat, exportQuality, algorithm, exposure, saturation]);

  if (error && !info) {
    return (
      <div className="flex flex-col h-screen bg-zinc-950 text-zinc-100 items-center justify-center">
        <p className="text-red-400 text-sm mb-4">{error}</p>
        <button
          onClick={onClose}
          className="bg-zinc-800 hover:bg-zinc-700 text-zinc-200 px-4 py-2 rounded-lg text-sm transition-colors"
        >
          {t("editor.close")}
        </button>
      </div>
    );
  }

  return (
    <div className="flex flex-col h-screen bg-zinc-950 text-zinc-100">
      {/* Header */}
      <header className="flex items-center gap-3 px-4 pt-3 pb-2 shrink-0 border-b border-zinc-800">
        <button
          onClick={onClose}
          className="text-zinc-400 hover:text-zinc-100 transition-colors p-1 rounded-md hover:bg-zinc-800"
        >
          <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2">
            <path d="M19 12H5M12 19l-7-7 7-7" />
          </svg>
        </button>
        <h1 className="text-lg font-semibold flex-1">{t("editor.title")}</h1>
        {info && (
          <span className="text-xs text-zinc-500">
            {info.width}&times;{info.height}
            {info.is_hdr && (
              <span className="ml-1.5 text-[10px] bg-cyan-900/50 text-cyan-400 px-1.5 py-0.5 rounded">
                HDR
              </span>
            )}
          </span>
        )}
      </header>

      {/* Main content: preview + controls */}
      <div className="flex flex-1 overflow-hidden">
        {/* Left: Preview */}
        <div className="flex-1 flex flex-col p-3 min-w-0 relative overflow-hidden">
          {loading && (
            <div className="absolute inset-0 flex items-center justify-center bg-zinc-950/60 z-10">
              <span className="text-xs text-zinc-400 animate-pulse">{t("editor.loading")}</span>
            </div>
          )}
          {compareMode ? (
            <div className="grid grid-rows-[1fr_1px_1fr] w-full h-full min-h-0">
              {/* Top image */}
              <div className="flex flex-col items-center justify-center min-h-0 overflow-hidden">
                <span className="text-[10px] text-zinc-500 shrink-0 mb-1">{algorithmLabel(algorithm)}</span>
                {previewUrl && (
                  <img
                    src={previewUrl}
                    className="max-w-full max-h-full object-contain rounded"
                    alt="Preview"
                    draggable={false}
                  />
                )}
              </div>
              {/* Separator */}
              <div className="w-full bg-zinc-700" />
              {/* Bottom image */}
              <div className="flex flex-col items-center justify-center min-h-0 overflow-hidden relative">
                <span className="text-[10px] text-zinc-500 shrink-0 mb-1">{algorithmLabel(compareAlgorithm)}</span>
                {compareLoading && (
                  <div className="absolute inset-0 flex items-center justify-center bg-zinc-950/60 z-10">
                    <span className="text-xs text-zinc-400 animate-pulse">{t("editor.loading")}</span>
                  </div>
                )}
                {comparePreviewUrl ? (
                  <img
                    src={comparePreviewUrl}
                    className="max-w-full max-h-full object-contain rounded"
                    alt="Compare"
                    draggable={false}
                  />
                ) : (
                  <span className="text-xs text-zinc-500 animate-pulse">{t("editor.loading")}</span>
                )}
              </div>
            </div>
          ) : (
            <div className="flex-1 flex items-center justify-center min-h-0">
              {previewUrl && (
                <img
                  src={previewUrl}
                  className="max-w-full max-h-full object-contain rounded"
                  alt="Preview"
                  draggable={false}
                  onContextMenu={(e) => e.preventDefault()}
                />
              )}
            </div>
          )}

          {/* Histogram - hidden in compare mode */}
          {!compareMode && histogram && (
            <div className="w-full mt-2 px-2 shrink-0">
              <HistogramChart data={histogram} />
            </div>
          )}
        </div>

        {/* Right: Controls */}
        <div className="w-[260px] shrink-0 border-l border-zinc-800 px-3 py-3 flex flex-col gap-3 overflow-y-auto">
          {/* Algorithm - only for HDR captures */}
          {info?.is_hdr && (
            <label className="flex flex-col gap-1">
              <span className="text-[10px] font-semibold uppercase tracking-wider text-zinc-500">
                {t("editor.algorithm")}
              </span>
              <select
                value={algorithm}
                onChange={(e) => setAlgorithm(e.target.value as AppSettings["algorithm"])}
                className="bg-zinc-900 border border-zinc-800 rounded px-2 py-1.5 text-xs text-zinc-200 focus:border-cyan-700 focus:outline-none"
              >
                <option value="ReinhardExtended">{t("algo.reinhard")}</option>
                <option value="Shoulder">{t("algo.shoulder")}</option>
                <option value="Hable">{t("algo.hable")}</option>
                <option value="AcesFilmic">{t("algo.aces")}</option>
                <option value="AgX">{t("algo.agx")}</option>
                <option value="Lilium">{t("algo.lilium")}</option>
                <option value="LinearClip">{t("algo.linear")}</option>
              </select>
            </label>
          )}

          {/* Exposure - only for HDR captures */}
          {info?.is_hdr && (
            <label className="flex flex-col gap-1">
              <span className="text-[10px] font-semibold uppercase tracking-wider text-zinc-500">
                {t("editor.exposure")} ({exposure >= 0 ? "+" : ""}{exposure.toFixed(1)} EV)
              </span>
              <input
                type="range"
                min="-3"
                max="3"
                step="0.1"
                value={exposure}
                onChange={(e) => setExposure(parseFloat(e.target.value))}
                className="accent-cyan-500"
              />
            </label>
          )}

          {/* Saturation */}
          <label className="flex flex-col gap-1">
            <span className="text-[10px] font-semibold uppercase tracking-wider text-zinc-500">
              {t("editor.saturation")} ({saturation.toFixed(2)})
            </span>
            <input
              type="range"
              min="0"
              max="2"
              step="0.05"
              value={saturation}
              onChange={(e) => setSaturation(parseFloat(e.target.value))}
              className="accent-cyan-500"
            />
          </label>

          {/* Reset */}
          <button
            onClick={handleReset}
            className="text-xs text-zinc-400 hover:text-zinc-100 bg-zinc-900 border border-zinc-800 hover:border-zinc-700 rounded px-3 py-1.5 transition-colors"
          >
            {t("editor.reset")}
          </button>

          {/* Separator */}
          <div className="border-t border-zinc-800" />

          {/* Transforms */}
          <div>
            <span className="text-[10px] font-semibold uppercase tracking-wider text-zinc-500 block mb-1.5">
              Transform
            </span>
            <div className="grid grid-cols-3 gap-1.5">
              <button
                onClick={handleRotate}
                className="text-[11px] bg-zinc-900 border border-zinc-800 hover:border-zinc-700 text-zinc-300 hover:text-zinc-100 rounded px-2 py-1.5 transition-colors"
              >
                {t("editor.rotate")}
              </button>
              <button
                onClick={() => handleFlip("h")}
                className="text-[11px] bg-zinc-900 border border-zinc-800 hover:border-zinc-700 text-zinc-300 hover:text-zinc-100 rounded px-2 py-1.5 transition-colors"
              >
                {t("editor.flip_h")}
              </button>
              <button
                onClick={() => handleFlip("v")}
                className="text-[11px] bg-zinc-900 border border-zinc-800 hover:border-zinc-700 text-zinc-300 hover:text-zinc-100 rounded px-2 py-1.5 transition-colors"
              >
                {t("editor.flip_v")}
              </button>
            </div>
          </div>

          {/* Separator */}
          <div className="border-t border-zinc-800" />

          {/* Compare mode - only for HDR captures */}
          {info?.is_hdr && (
            <div>
              <button
                onClick={() => setCompareMode(!compareMode)}
                className={`text-[11px] w-full rounded px-3 py-1.5 transition-colors border ${
                  compareMode
                    ? "bg-cyan-900/40 border-cyan-700 text-cyan-300"
                    : "bg-zinc-900 border-zinc-800 text-zinc-400 hover:border-zinc-700 hover:text-zinc-200"
                }`}
              >
                {t("editor.compare")}
              </button>
              {compareMode && (
                <select
                  value={compareAlgorithm}
                  onChange={(e) => setCompareAlgorithm(e.target.value as AppSettings["algorithm"])}
                  className="mt-1.5 w-full bg-zinc-900 border border-zinc-800 rounded px-2 py-1.5 text-xs text-zinc-200 focus:border-cyan-700 focus:outline-none"
                >
                  <option value="ReinhardExtended">{t("algo.reinhard")}</option>
                  <option value="Shoulder">{t("algo.shoulder")}</option>
                  <option value="Hable">{t("algo.hable")}</option>
                  <option value="AcesFilmic">{t("algo.aces")}</option>
                  <option value="AgX">{t("algo.agx")}</option>
                  <option value="Lilium">{t("algo.lilium")}</option>
                  <option value="LinearClip">{t("algo.linear")}</option>
                </select>
              )}
            </div>
          )}

          {/* Separator */}
          <div className="border-t border-zinc-800" />

          {/* Export */}
          <div className="flex flex-col gap-2">
            <span className="text-[10px] font-semibold uppercase tracking-wider text-zinc-500">
              {t("editor.export")}
            </span>
            <select
              value={exportFormat}
              onChange={(e) => setExportFormat(e.target.value as AppSettings["output_format"])}
              className="bg-zinc-900 border border-zinc-800 rounded px-2 py-1.5 text-xs text-zinc-200 focus:border-cyan-700 focus:outline-none"
            >
              <option value="Png">{t("format.png")}</option>
              <option value="Jpeg">{t("format.jpeg")}</option>
              <option value="WebPLossless">{t("format.webp_lossless")}</option>
              <option value="WebPLossy">{t("format.webp_lossy")}</option>
              <option value="Bmp">{t("format.bmp")}</option>
              <option value="Tiff">{t("format.tiff")}</option>
              {info?.is_hdr && <option value="Exr">{t("format.exr")}</option>}
              {info?.is_hdr && <option value="Jxr">{t("format.jxr")}</option>}
            </select>
            {(exportFormat === "Jpeg" || exportFormat === "WebPLossy") && (
              <label className="flex flex-col gap-1">
                <span className="text-[10px] text-zinc-500">
                  {t("editor.quality")} ({exportQuality}%)
                </span>
                <input
                  type="range"
                  min="50"
                  max="100"
                  step="1"
                  value={exportQuality}
                  onChange={(e) => setExportQuality(parseInt(e.target.value))}
                  className="accent-cyan-500"
                />
              </label>
            )}
            <button
              onClick={handleExport}
              disabled={exporting}
              className="bg-cyan-700 hover:bg-cyan-600 text-white text-xs font-medium py-2 rounded transition-colors disabled:opacity-50"
            >
              {exporting ? t("editor.loading") : t("editor.export")}
            </button>
          </div>

          {/* Spacer */}
          <div className="flex-1" />

          {/* Close */}
          <button
            onClick={onClose}
            className="text-xs text-zinc-400 hover:text-zinc-100 bg-zinc-900 border border-zinc-800 hover:border-zinc-700 rounded px-3 py-2 transition-colors"
          >
            {t("editor.close")}
          </button>

          {/* Error display */}
          {error && (
            <div className="text-[10px] text-red-400 bg-red-950/30 border border-red-800/30 rounded px-2 py-1.5">
              {error}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

/** Mini histogram chart rendered as an SVG overlay */
function HistogramChart({ data }: { data: HistogramData }) {
  const width = 256;
  const height = 60;

  // Find max value for normalization (ignore first and last bin — often outliers)
  const maxVal = Math.max(
    ...data.r.slice(1, 255),
    ...data.g.slice(1, 255),
    ...data.b.slice(1, 255),
    1
  );

  const makePath = (bins: number[]) => {
    return bins
      .map((val, i) => {
        const x = i;
        const y = height - Math.min((val / maxVal) * height, height);
        return `${i === 0 ? "M" : "L"}${x},${y}`;
      })
      .join(" ") + ` L${width - 1},${height} L0,${height} Z`;
  };

  return (
    <div className="w-full bg-zinc-900/50 rounded overflow-hidden border border-zinc-800/50">
      <svg
        viewBox={`0 0 ${width} ${height}`}
        className="w-full"
        style={{ height: 60 }}
        preserveAspectRatio="none"
      >
        <path d={makePath(data.r)} fill="rgba(239,68,68,0.25)" />
        <path d={makePath(data.g)} fill="rgba(34,197,94,0.25)" />
        <path d={makePath(data.b)} fill="rgba(59,130,246,0.25)" />
        <path d={makePath(data.lum)} fill="none" stroke="rgba(255,255,255,0.4)" strokeWidth="0.5" />
      </svg>
    </div>
  );
}

/** Convert a KeyboardEvent into a hotkey string like "Ctrl+Shift+PrintScreen" */
function keyEventToHotkeyString(e: KeyboardEvent): string | null {
  // Map event.code to our key name
  const codeMap: Record<string, string> = {
    PrintScreen: "PrintScreen",
    F1: "F1", F2: "F2", F3: "F3", F4: "F4", F5: "F5", F6: "F6",
    F7: "F7", F8: "F8", F9: "F9", F10: "F10", F11: "F11", F12: "F12",
    KeyA: "A", KeyB: "B", KeyC: "C", KeyD: "D", KeyE: "E", KeyF: "F",
    KeyG: "G", KeyH: "H", KeyI: "I", KeyJ: "J", KeyK: "K", KeyL: "L",
    KeyM: "M", KeyN: "N", KeyO: "O", KeyP: "P", KeyQ: "Q", KeyR: "R",
    KeyS: "S", KeyT: "T", KeyU: "U", KeyV: "V", KeyW: "W", KeyX: "X",
    KeyY: "Y", KeyZ: "Z",
    Digit0: "0", Digit1: "1", Digit2: "2", Digit3: "3", Digit4: "4",
    Digit5: "5", Digit6: "6", Digit7: "7", Digit8: "8", Digit9: "9",
    Space: "Space", Enter: "Enter", Escape: "Escape", Tab: "Tab",
    Backspace: "Backspace", Delete: "Delete", Insert: "Insert",
    Home: "Home", End: "End", PageUp: "PageUp", PageDown: "PageDown",
    ArrowUp: "Up", ArrowDown: "Down", ArrowLeft: "Left", ArrowRight: "Right",
    Numpad0: "Numpad0", Numpad1: "Numpad1", Numpad2: "Numpad2",
    Numpad3: "Numpad3", Numpad4: "Numpad4", Numpad5: "Numpad5",
    Numpad6: "Numpad6", Numpad7: "Numpad7", Numpad8: "Numpad8",
    Numpad9: "Numpad9", ScrollLock: "ScrollLock", Pause: "Pause",
  };

  const key = codeMap[e.code];
  if (!key) return null; // Ignore modifier-only presses

  const parts: string[] = [];
  if (e.ctrlKey) parts.push("Ctrl");
  if (e.altKey) parts.push("Alt");
  if (e.shiftKey) parts.push("Shift");
  if (e.metaKey) parts.push("Super");
  parts.push(key);

  return parts.join("+");
}

/** Format a hotkey string for display */
function formatHotkey(s: string): string {
  if (!s) return t("hotkey.none");
  return s
    .replace(/\+/g, " + ")
    .replace("PrintScreen", "PrtSc");
}

function HotkeyInput({
  label,
  value,
  onChange,
  conflict,
}: {
  label: string;
  value: string;
  onChange: (v: string) => void;
  conflict?: string;
}) {
  const [recording, setRecording] = useState(false);
  const inputRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (!recording) return;

    const handler = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();

      // Escape cancels recording
      if (e.code === "Escape") {
        setRecording(false);
        return;
      }

      // Ignore modifier-only key presses
      if (["Control", "Alt", "Shift", "Meta"].includes(e.key)) return;

      const hotkey = keyEventToHotkeyString(e);
      if (hotkey) {
        onChange(hotkey);
        setRecording(false);
      }
    };

    window.addEventListener("keydown", handler, true);
    return () => window.removeEventListener("keydown", handler, true);
  }, [recording, onChange]);

  return (
    <div className={`flex flex-col gap-1 rounded-lg border px-3 py-2 ${
      conflict
        ? "border-amber-700/60 bg-amber-950/20"
        : "border-zinc-800 bg-zinc-900"
    }`}>
      <span className="text-[10px] text-zinc-500">{label}</span>
      <div className="flex items-center gap-1">
        <button
          ref={inputRef}
          onClick={() => setRecording(true)}
          aria-label={t("a11y.hotkey_record", label)}
          className={`flex-1 px-2 py-1 rounded text-[11px] font-mono transition-colors text-center focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900 ${
            recording
              ? "bg-cyan-900/50 border border-cyan-500 text-cyan-300 animate-pulse"
              : conflict
              ? "bg-amber-950/30 border border-amber-700/50 text-amber-300 hover:border-amber-600"
              : "bg-zinc-800 border border-zinc-700 text-zinc-300 hover:border-zinc-600"
          }`}
        >
          {recording ? t("hotkey.press") : formatHotkey(value)}
        </button>
        {value && (
          <button
            onClick={() => onChange("")}
            aria-label={t("a11y.hotkey_clear", label)}
            className="text-zinc-500 hover:text-zinc-300 transition-colors p-0.5 focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
            title={t("hotkey.clear")}
          >
            <svg width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" aria-hidden="true">
              <path d="M18 6L6 18M6 6l12 12" />
            </svg>
          </button>
        )}
      </div>
      {conflict && (
        <span className="text-[9px] text-amber-400/80 leading-tight" title={conflict}>
          Already in use by another application
        </span>
      )}
    </div>
  );
}

function SettingsView({
  settings,
  onSave,
  onBack,
}: {
  settings: AppSettings;
  onSave: (s: AppSettings) => void;
  onBack: () => void;
}) {
  useLocale();
  const [draft, setDraft] = useState<AppSettings>({ ...settings });
  const [hotkeyDraft, setHotkeyDraft] = useState<HotkeyConfig>({ ...settings.hotkeys });
  const [hotkeyStatus, setHotkeyStatus] = useState<string | null>(null);
  const [hotkeyConflicts, setHotkeyConflicts] = useState<Record<string, string>>({});
  const [appVersion, setAppVersion] = useState<string>("");

  useEffect(() => {
    invoke<string>("get_version").then(setAppVersion).catch(() => {});
    // Load initial hotkey registration status
    invoke<HotkeyStatus[]>("get_hotkey_status").then((statuses) => {
      const conflicts: Record<string, string> = {};
      for (const s of statuses) {
        if (!s.registered && s.error) {
          conflicts[s.action] = s.error;
        }
      }
      setHotkeyConflicts(conflicts);
    }).catch(() => {});
  }, []);

  const saveHotkeys = useCallback(async (newHotkeys: HotkeyConfig) => {
    try {
      const statuses = await invoke<HotkeyStatus[]>("update_hotkeys", { newHotkeys });
      const conflicts: Record<string, string> = {};
      let hasConflict = false;
      for (const s of statuses) {
        if (!s.registered && s.error) {
          conflicts[s.action] = s.error;
          hasConflict = true;
        }
      }
      setHotkeyConflicts(conflicts);
      if (hasConflict) {
        setHotkeyStatus("Some hotkeys could not be registered"); // shown as-is (technical)
      } else {
        setHotkeyStatus(t("settings.hotkeys_updated"));
      }
      setTimeout(() => setHotkeyStatus(null), 3000);
    } catch (e) {
      setHotkeyStatus(`Error: ${e}`);
      setTimeout(() => setHotkeyStatus(null), 4000);
    }
  }, []);

  const updateHotkey = useCallback((field: keyof HotkeyConfig, value: string) => {
    const updated = { ...hotkeyDraft, [field]: value };
    setHotkeyDraft(updated);
    setDraft((d) => ({ ...d, hotkeys: updated }));
    saveHotkeys(updated);
  }, [hotkeyDraft, saveHotkeys]);

  return (
    <div className={`flex flex-col h-screen bg-zinc-950 text-zinc-100${draft.high_contrast ? " high-contrast" : ""}`}>
      <header className="flex items-center gap-3 px-5 pt-5 pb-3 shrink-0">
        <button
          onClick={onBack}
          aria-label={t("a11y.back_button")}
          className="text-zinc-400 hover:text-zinc-100 transition-colors p-1 rounded-md hover:bg-zinc-800 focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
        >
          <svg
            width="18"
            height="18"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            strokeWidth="2"
            aria-hidden="true"
          >
            <path d="M19 12H5M12 19l-7-7 7-7" />
          </svg>
        </button>
        <h1 className="text-lg font-semibold flex-1">{t("settings.title")}</h1>
        <div className="flex items-center gap-2 text-zinc-500">
          <span className="text-[10px]">
            <span style={{ color: "var(--color-accent)" }}>HDR</span>Shot
            {appVersion && <span className="ml-1">v{appVersion}</span>}
          </span>
          <a
            href="https://github.com/marioferpa/hdrshot"
            target="_blank"
            rel="noopener noreferrer"
            className="hover:text-cyan-400 transition-colors"
            title="GitHub"
          >
            <svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor">
              <path d="M12 0C5.37 0 0 5.37 0 12c0 5.31 3.435 9.795 8.205 11.385.6.105.825-.255.825-.57 0-.285-.015-1.23-.015-2.235-3.015.555-3.795-.735-4.035-1.41-.135-.345-.72-1.41-1.23-1.695-.42-.225-1.02-.78-.015-.795.945-.015 1.62.87 1.845 1.23 1.08 1.815 2.805 1.305 3.495.99.105-.78.42-1.305.765-1.605-2.67-.3-5.46-1.335-5.46-5.925 0-1.305.465-2.385 1.23-3.225-.12-.3-.54-1.53.12-3.18 0 0 1.005-.315 3.3 1.23.96-.27 1.98-.405 3-.405s2.04.135 3 .405c2.295-1.56 3.3-1.23 3.3-1.23.66 1.65.24 2.88.12 3.18.765.84 1.23 1.905 1.23 3.225 0 4.605-2.805 5.625-5.475 5.925.435.375.81 1.095.81 2.22 0 1.605-.015 2.895-.015 3.3 0 .315.225.69.825.57A12.02 12.02 0 0 0 24 12c0-6.63-5.37-12-12-12z" />
            </svg>
          </a>
        </div>
      </header>

      <div className="flex-1 px-5 pb-5 flex flex-col gap-3.5">
        {/* Tone mapping + Exposure — side by side */}
        <div className="grid grid-cols-2 gap-3">
          <label className="flex flex-col gap-1">
            <span className="text-xs font-semibold uppercase tracking-wider text-zinc-500">
              {t("settings.tone_mapping")}
            </span>
            <select
              value={draft.algorithm}
              onChange={(e) =>
                setDraft({
                  ...draft,
                  algorithm: e.target.value as AppSettings["algorithm"],
                })
              }
              aria-label={t("a11y.tone_mapping_select")}
              className="bg-zinc-900 border border-zinc-800 rounded-lg px-3 py-2 text-sm text-zinc-200 focus:border-cyan-700 focus:outline-none focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
            >
              <option value="Auto">{t("algo.auto")}</option>
              <option value="ReinhardExtended">{t("algo.reinhard")}</option>
              <option value="Shoulder">{t("algo.shoulder")}</option>
              <option value="Hable">{t("algo.hable")}</option>
              <option value="AcesFilmic">{t("algo.aces")}</option>
              <option value="AgX">{t("algo.agx")}</option>
              <option value="Lilium">{t("algo.lilium")}</option>
              <option value="LinearClip">{t("algo.linear")}</option>
            </select>
          </label>

          <label className="flex flex-col gap-1">
            <span className="text-xs font-semibold uppercase tracking-wider text-zinc-500">
              {t("settings.exposure")} ({draft.exposure >= 0 ? "+" : ""}
              {draft.exposure.toFixed(1)} EV)
            </span>
            <input
              type="range"
              min="-3"
              max="3"
              step="0.1"
              value={draft.exposure}
              aria-label={t("a11y.exposure_slider")}
              aria-valuemin={-3}
              aria-valuemax={3}
              aria-valuenow={draft.exposure}
              onChange={(e) =>
                setDraft({ ...draft, exposure: parseFloat(e.target.value) })
              }
              className="accent-cyan-500 mt-1.5"
            />
          </label>
        </div>

        {/* Format + Quality */}
        <div className="grid grid-cols-2 gap-3">
          <label className="flex flex-col gap-1">
            <span className="text-xs font-semibold uppercase tracking-wider text-zinc-500">
              {t("settings.format")}
            </span>
            <select
              value={draft.output_format}
              onChange={(e) =>
                setDraft({
                  ...draft,
                  output_format: e.target.value as AppSettings["output_format"],
                })
              }
              aria-label={t("a11y.format_select")}
              className="bg-zinc-900 border border-zinc-800 rounded-lg px-3 py-2 text-sm text-zinc-200 focus:border-cyan-700 focus:outline-none focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
            >
              <option value="Png">{t("format.png")}</option>
              <option value="Jpeg">{t("format.jpeg")}</option>
              <option value="WebPLossless">{t("format.webp_lossless")}</option>
              <option value="WebPLossy">{t("format.webp_lossy")}</option>
              <option value="Bmp">{t("format.bmp")}</option>
              <option value="Tiff">{t("format.tiff")}</option>
              <option value="Exr">{t("format.exr")}</option>
              <option value="Jxr">{t("format.jxr")}</option>
            </select>
          </label>

          <label className="flex flex-col gap-1">
            <span className={`text-xs font-semibold uppercase tracking-wider ${draft.output_format === "Jpeg" || draft.output_format === "WebPLossy" ? "text-zinc-500" : "text-zinc-700"}`}>
              {t("settings.quality")} ({draft.jpeg_quality}%)
            </span>
            <input
              type="range"
              min="50"
              max="100"
              step="1"
              value={draft.jpeg_quality}
              disabled={draft.output_format !== "Jpeg" && draft.output_format !== "WebPLossy"}
              aria-label={t("a11y.quality_slider")}
              aria-valuemin={50}
              aria-valuemax={100}
              aria-valuenow={draft.jpeg_quality}
              onChange={(e) =>
                setDraft({ ...draft, jpeg_quality: parseInt(e.target.value) })
              }
              className="accent-cyan-500 mt-1.5 disabled:opacity-30"
            />
          </label>
        </div>

        {/* Output dir */}
        <div className="flex flex-col gap-1">
          <span className="text-xs font-semibold uppercase tracking-wider text-zinc-500">
            {t("settings.output_dir")}
          </span>
          <div className="flex gap-2">
            <input
              type="text"
              value={draft.output_dir}
              aria-label={t("a11y.output_dir_input")}
              onChange={(e) =>
                setDraft({ ...draft, output_dir: e.target.value })
              }
              className="flex-1 bg-zinc-900 border border-zinc-800 rounded-lg px-3 py-2 text-sm text-zinc-200 focus:border-cyan-700 focus:outline-none min-w-0 focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
            />
            <button
              type="button"
              aria-label={t("a11y.browse_folder")}
              onClick={async () => {
                try {
                  const picked = await invoke<string | null>("pick_folder", {
                    initialDir: draft.output_dir,
                  });
                  if (picked) {
                    setDraft({ ...draft, output_dir: picked });
                  }
                } catch (e) {
                  console.error("Folder picker failed:", e);
                }
              }}
              className="bg-zinc-800 border border-zinc-700 hover:border-zinc-600 text-zinc-300 hover:text-zinc-100 px-3 py-2 rounded-lg text-sm transition-colors shrink-0 focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
            >
              {t("settings.browse")}
            </button>
          </div>
        </div>

        {/* Toggles — compact grid */}
        <div className="grid grid-cols-3 gap-2">
          <label className="flex items-center gap-2 rounded-lg border border-zinc-800 bg-zinc-900 px-3 py-2.5 cursor-pointer">
            <input
              type="checkbox"
              checked={draft.auto_copy_clipboard}
              onChange={(e) =>
                setDraft({ ...draft, auto_copy_clipboard: e.target.checked })
              }
              className="accent-cyan-500 w-3.5 h-3.5 shrink-0"
            />
            <span className="text-xs text-zinc-300">{t("settings.copy_clipboard")}</span>
          </label>

          <label className="flex items-center gap-2 rounded-lg border border-zinc-800 bg-zinc-900 px-3 py-2.5 cursor-pointer">
            <input
              type="checkbox"
              checked={draft.launch_at_startup}
              onChange={(e) =>
                setDraft({ ...draft, launch_at_startup: e.target.checked })
              }
              className="accent-cyan-500 w-3.5 h-3.5 shrink-0"
            />
            <span className="text-xs text-zinc-300">{t("settings.launch_startup")}</span>
          </label>

          <label className="flex items-center gap-2 rounded-lg border border-zinc-800 bg-zinc-900 px-3 py-2.5 cursor-pointer">
            <input
              type="checkbox"
              checked={draft.close_to_tray}
              onChange={(e) =>
                setDraft({ ...draft, close_to_tray: e.target.checked })
              }
              className="accent-cyan-500 w-3.5 h-3.5 shrink-0"
            />
            <span className="text-xs text-zinc-300">{t("settings.close_tray")}</span>
          </label>
        </div>

        {/* Region overlay — crosshair + magnifier side by side */}
        <div className="grid grid-cols-2 gap-3">
          <label className="flex flex-col gap-1">
            <span className="text-xs font-semibold uppercase tracking-wider text-zinc-500">
              {t("settings.crosshair")} ({draft.crosshair_thickness.toFixed(0)}px)
            </span>
            <input
              type="range"
              min="1"
              max="5"
              step="1"
              value={draft.crosshair_thickness}
              aria-label={t("a11y.crosshair_slider")}
              aria-valuemin={1}
              aria-valuemax={5}
              aria-valuenow={draft.crosshair_thickness}
              onChange={(e) =>
                setDraft({ ...draft, crosshair_thickness: parseFloat(e.target.value) })
              }
              className="accent-cyan-500"
            />
          </label>

          <div className="flex flex-col gap-1">
            <span className="text-xs font-semibold uppercase tracking-wider text-zinc-500">
              {t("settings.magnifier")}
            </span>
            <div className="flex gap-1.5">
              {(["square", "circle"] as const).map((shape) => (
                <button
                  key={shape}
                  type="button"
                  onClick={() => setDraft({ ...draft, magnifier_shape: shape })}
                  aria-label={t("a11y.magnifier_shape", t(`magnifier.${shape}`))}
                  aria-pressed={draft.magnifier_shape === shape}
                  className={`flex-1 flex items-center justify-center gap-1.5 rounded-lg border px-2 py-1.5 text-xs transition-colors focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900 ${
                    draft.magnifier_shape === shape
                      ? "border-cyan-700 bg-cyan-950/30 text-cyan-300"
                      : "border-zinc-800 bg-zinc-900 text-zinc-400 hover:border-zinc-700 hover:text-zinc-300"
                  }`}
                >
                  {shape === "square" ? (
                    <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5">
                      <rect x="2" y="2" width="12" height="12" rx="1" />
                    </svg>
                  ) : (
                    <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5">
                      <circle cx="8" cy="8" r="6" />
                    </svg>
                  )}
                  <span>{t(`magnifier.${shape}`)}</span>
                </button>
              ))}
            </div>
          </div>
        </div>

        {/* Hotkeys — compact rows */}
        <div className="flex flex-col gap-1.5">
          <div className="flex items-center justify-between">
            <span className="text-xs font-semibold uppercase tracking-wider text-zinc-500">
              {t("settings.hotkeys")}
            </span>
            {hotkeyStatus && (
              <span className={`text-[10px] ${
                hotkeyStatus.startsWith("Error") ? "text-red-400"
                : hotkeyStatus.startsWith("Some") ? "text-amber-400"
                : "text-cyan-400"
              }`}>
                {hotkeyStatus}
              </span>
            )}
          </div>
          <div className="grid grid-cols-3 gap-2">
            <HotkeyInput
              label={t("hotkey.full_screen")}
              value={hotkeyDraft.fullscreen}
              onChange={(v) => updateHotkey("fullscreen", v)}
              conflict={hotkeyConflicts["fullscreen"]}
            />
            <HotkeyInput
              label={t("hotkey.window")}
              value={hotkeyDraft.window}
              onChange={(v) => updateHotkey("window", v)}
              conflict={hotkeyConflicts["window"]}
            />
            <HotkeyInput
              label={t("hotkey.region")}
              value={hotkeyDraft.region}
              onChange={(v) => updateHotkey("region", v)}
              conflict={hotkeyConflicts["region"]}
            />
          </div>
          <div className="grid grid-cols-2 gap-2 mt-1.5">
            <HotkeyInput
              label={t("hotkey.control")}
              value={hotkeyDraft.control}
              onChange={(v) => updateHotkey("control", v)}
              conflict={hotkeyConflicts["control"]}
            />
            <HotkeyInput
              label={t("hotkey.scroll")}
              value={hotkeyDraft.scroll}
              onChange={(v) => updateHotkey("scroll", v)}
              conflict={hotkeyConflicts["scroll"]}
            />
          </div>
        </div>

        {/* Capture Destination + Language — side by side */}
        <div className="grid grid-cols-2 gap-3">
          <label className="flex flex-col gap-1">
            <span className="text-xs font-semibold uppercase tracking-wider text-zinc-500">
              {t("settings.destination")}
            </span>
            <select
              value={draft.capture_destination || "file"}
              onChange={(e) =>
                setDraft({ ...draft, capture_destination: e.target.value })
              }
              className="bg-zinc-900 border border-zinc-800 rounded-lg px-3 py-2 text-sm text-zinc-200 focus:border-cyan-700 focus:outline-none focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
            >
              <option value="file">{t("destination.file")}</option>
              <option value="file+editor">{t("destination.file_editor")}</option>
              <option value="editor">{t("destination.editor")}</option>
            </select>
          </label>

          <label className="flex flex-col gap-1">
            <span className="text-xs font-semibold uppercase tracking-wider text-zinc-500">
              {t("settings.language")}
            </span>
            <select
              value={draft.language}
              aria-label={t("a11y.language_select")}
              onChange={(e) => {
                const lang = e.target.value;
                setDraft({ ...draft, language: lang });
                if (lang === "pt-BR" || lang === "en") {
                  setLocale(lang as Locale);
                }
              }}
              className="bg-zinc-900 border border-zinc-800 rounded-lg px-3 py-2 text-sm text-zinc-200 focus:border-cyan-700 focus:outline-none focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
            >
              <option value="en">English</option>
              <option value="pt-BR">Portugu&#234;s (Brasil)</option>
            </select>
          </label>
        </div>

        {/* High Contrast toggle */}
        <label className="flex items-center gap-2 rounded-lg border border-zinc-800 bg-zinc-900 px-3 py-2.5 cursor-pointer">
          <input
            type="checkbox"
            checked={draft.high_contrast}
            onChange={(e) =>
              setDraft({ ...draft, high_contrast: e.target.checked })
            }
            aria-label={t("a11y.high_contrast_toggle")}
            className="accent-cyan-500 w-3.5 h-3.5 shrink-0"
          />
          <span className="text-xs text-zinc-300">{t("settings.high_contrast")}</span>
        </label>

        <div className="flex-1" />

        {/* Save */}
        <button
          onClick={() => onSave(draft)}
          aria-label={t("settings.save")}
          className="w-full bg-cyan-700 hover:bg-cyan-600 text-white font-medium py-2.5 rounded-lg transition-colors focus-visible:ring-2 focus-visible:ring-cyan-400 focus-visible:ring-offset-2 focus-visible:ring-offset-zinc-900"
        >
          {t("settings.save")}
        </button>
      </div>
    </div>
  );
}

/** Extract just the filename from a full path */
function extractFilename(path: string): string {
  const sep = path.lastIndexOf("\\");
  const sep2 = path.lastIndexOf("/");
  const lastSep = Math.max(sep, sep2);
  return lastSep >= 0 ? path.substring(lastSep + 1) : path;
}

function algorithmLabel(alg: AppSettings["algorithm"]): string {
  switch (alg) {
    case "Auto":
      return "Auto";
    case "ReinhardExtended":
      return "Reinhard";
    case "Shoulder":
      return "Shoulder";
    case "Hable":
      return "Hable";
    case "AcesFilmic":
      return "ACES";
    case "AgX":
      return "AgX";
    case "Lilium":
      return "Lilium BT.2446a";
    case "LinearClip":
      return "Linear";
  }
}

function formatLabel(fmt: AppSettings["output_format"]): string {
  switch (fmt) {
    case "Png":
      return "PNG";
    case "Jpeg":
      return "JPEG";
    case "WebPLossless":
      return "WebP";
    case "WebPLossy":
      return "WebP (lossy)";
    case "Bmp":
      return "BMP";
    case "Tiff":
      return "TIFF";
    case "Exr":
      return "EXR (HDR)";
    case "Jxr":
      return "JXR (HDR)";
    default:
      return "PNG";
  }
}

export default App;
