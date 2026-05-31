use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use hdrshot_core::monitor::{detect_monitors, ColorMode};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "hdrshot", version, about = "HDR screenshot tool for Windows")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// List connected monitors and their HDR/SDR state
    Monitors,

    /// Capture a fullscreen screenshot
    Capture {
        /// Monitor index (0-based, from 'monitors' command). Default: primary monitor.
        #[arg(short, long)]
        monitor: Option<usize>,

        /// Output file path. Default: ./capture.png
        #[arg(short, long, default_value = "capture.png")]
        output: PathBuf,

        /// Tone mapping algorithm for HDR captures
        #[arg(short, long, value_enum, default_value = "reinhard")]
        tonemap: ToneMapArg,

        /// Exposure adjustment in EV
        #[arg(short, long, default_value = "0.0", allow_negative_numbers = true)]
        exposure: f32,
    },

    /// Listen for global hotkeys and capture on trigger (Ctrl+C to stop)
    Listen {
        /// Output directory for captures
        #[arg(short, long, default_value = ".")]
        dir: PathBuf,

        /// Tone mapping algorithm for HDR captures
        #[arg(short, long, value_enum, default_value = "reinhard")]
        tonemap: ToneMapArg,
    },
}

#[derive(Debug, Clone, ValueEnum)]
enum ToneMapArg {
    Auto,
    Shoulder,
    Aces,
    Hable,
    Reinhard,
    Linear,
}

impl ToneMapArg {
    fn to_algorithm(&self) -> hdrshot_core::hdr::ToneMapAlgorithm {
        use hdrshot_core::hdr::ToneMapAlgorithm;
        match self {
            ToneMapArg::Auto => ToneMapAlgorithm::Auto,
            ToneMapArg::Shoulder => ToneMapAlgorithm::Shoulder,
            ToneMapArg::Aces => ToneMapAlgorithm::AcesFilmic,
            ToneMapArg::Hable => ToneMapAlgorithm::Hable,
            ToneMapArg::Reinhard => ToneMapAlgorithm::ReinhardExtended,
            ToneMapArg::Linear => ToneMapAlgorithm::LinearClip,
        }
    }
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::from_default_env()
                .add_directive(tracing::Level::INFO.into()),
        )
        .init();

    let cli = Cli::parse();

    match cli.command {
        Commands::Monitors => cmd_monitors(),
        Commands::Capture {
            monitor,
            output,
            tonemap,
            exposure,
        } => cmd_capture(monitor, output, tonemap, exposure),
        Commands::Listen { dir, tonemap } => cmd_listen(dir, tonemap),
    }
}

fn cmd_monitors() -> Result<()> {
    let monitors = detect_monitors()?;

    if monitors.is_empty() {
        println!("No monitors detected.");
        return Ok(());
    }

    for (i, m) in monitors.iter().enumerate() {
        let hdr_label = match m.color_mode {
            ColorMode::Hdr => "HDR",
            ColorMode::Sdr => "SDR",
        };
        let primary = if m.is_primary { " [PRIMARY]" } else { "" };

        let sdr_white = m
            .sdr_white_scrgb
            .map(|s| format!(" — SDR white: {:.0} nits", s * 80.0))
            .unwrap_or_default();

        println!(
            "[{}] {} — {}x{} @ ({},{}) — {} {}-bit — {:.0}/{:.1} nits — {}dpi{}{}",
            i,
            m.device_name,
            m.rect.width,
            m.rect.height,
            m.rect.x,
            m.rect.y,
            hdr_label,
            m.bits_per_color,
            m.max_luminance,
            m.min_luminance,
            m.dpi,
            sdr_white,
            primary,
        );
    }

    Ok(())
}

fn cmd_capture(
    monitor_idx: Option<usize>,
    output: PathBuf,
    tonemap: ToneMapArg,
    exposure: f32,
) -> Result<()> {
    use hdrshot_core::capture::capture_monitor_by_info;
    use hdrshot_core::hdr::ToneMapParams;
    use hdrshot_core::output::save_png;

    let monitors = detect_monitors()?;

    let idx = match monitor_idx {
        Some(i) => {
            if i >= monitors.len() {
                anyhow::bail!(
                    "Monitor index {} out of range (have {} monitors)",
                    i,
                    monitors.len()
                );
            }
            i
        }
        None => monitors
            .iter()
            .position(|m| m.is_primary)
            .unwrap_or(0),
    };

    let monitor = &monitors[idx];
    let is_hdr = matches!(monitor.color_mode, ColorMode::Hdr);
    tracing::info!(
        "Capturing monitor [{}] {} ({}x{}) [{}]",
        idx,
        monitor.device_name,
        monitor.rect.width,
        monitor.rect.height,
        if is_hdr { "HDR" } else { "SDR" },
    );

    let start = std::time::Instant::now();
    let frame = capture_monitor_by_info(monitor)?;
    let capture_time = start.elapsed();

    tracing::info!(
        "Captured {}x{} ({}) in {:.1}ms",
        frame.width,
        frame.height,
        if frame.is_hdr() { "HDR float16" } else { "SDR 8-bit" },
        capture_time.as_secs_f64() * 1000.0,
    );

    let sdr_white_nits = monitor
        .sdr_white_scrgb
        .map(|s| s * 80.0)
        .unwrap_or(0.0);

    if let Some(scrgb) = monitor.sdr_white_scrgb {
        tracing::info!(
            "SDR white level from Windows API: {:.0} nits ({:.2} scRGB)",
            scrgb * 80.0,
            scrgb,
        );
    }

    let params = ToneMapParams {
        algorithm: tonemap.to_algorithm(),
        exposure,
        sdr_white_nits,
        ..Default::default()
    };

    if frame.is_hdr() {
        tracing::info!(
            "Tone mapping with {:?} (exposure: {:+.1} EV)",
            params.algorithm,
            params.exposure,
        );
    }

    let tm_start = std::time::Instant::now();
    save_png(&frame, &output, Some(&params))?;
    let tm_time = tm_start.elapsed();

    tracing::info!("Saved in {:.1}ms", tm_time.as_secs_f64() * 1000.0);
    println!("Saved to {}", output.display());

    Ok(())
}

fn cmd_listen(dir: PathBuf, tonemap: ToneMapArg) -> Result<()> {
    use hdrshot_core::capture::capture_monitor_by_info;
    use hdrshot_core::hdr::ToneMapParams;
    use hdrshot_core::hotkey::{default_bindings, CaptureAction, HotkeyManager};
    use hdrshot_core::output::save_png;

    let bindings = default_bindings();
    let manager = HotkeyManager::new(&bindings)?;

    println!("Listening for hotkeys (Ctrl+C to stop):");
    println!("  PrintScreen         → Full screen capture");
    println!("  Ctrl+PrintScreen    → Region capture (not yet)");
    println!("  Alt+PrintScreen     → Window capture (not yet)");
    println!("  Shift+PrintScreen   → Active monitor capture");
    println!();

    let _ = manager.registered_actions();
    let mut counter = 0u32;

    loop {
        if let Some(action) = manager.recv() {
            match action {
                CaptureAction::FullScreen | CaptureAction::ActiveMonitor => {
                    let monitors = detect_monitors()?;
                    let primary = monitors
                        .iter()
                        .find(|m| m.is_primary)
                        .or(monitors.first())
                        .context("No monitors found")?;

                    let sdr_white_nits = primary
                        .sdr_white_scrgb
                        .map(|s| s * 80.0)
                        .unwrap_or(0.0);

                    let params = ToneMapParams {
                        algorithm: tonemap.to_algorithm(),
                        sdr_white_nits,
                        ..Default::default()
                    };

                    let start = std::time::Instant::now();
                    let frame = capture_monitor_by_info(primary)?;
                    let elapsed = start.elapsed();

                    counter += 1;
                    let filename = format!(
                        "HDRShot_{}.png",
                        chrono::Local::now().format("%Y%m%d_%H%M%S")
                    );
                    let path = dir.join(&filename);
                    save_png(&frame, &path, Some(&params))?;

                    println!(
                        "[{}] {:?} → {}x{} in {:.0}ms → {}",
                        counter,
                        action,
                        frame.width,
                        frame.height,
                        elapsed.as_secs_f64() * 1000.0,
                        path.display()
                    );
                }
                other => {
                    println!("[!] {:?} — not yet implemented", other);
                }
            }
        }
    }
}
