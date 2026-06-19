//! nom-gui — a native window for watching `nix build`.
//!
//! Usage:
//!     nom-gui build .             # wraps: nix build . --log-format internal-json -L
//!     nom-gui build .#foo -j4     # extra args are forwarded verbatim to nix
//!
//! The first argument is the nix subcommand (normally `build`); everything
//! after it is passed straight through. We add `--log-format internal-json -L`
//! so we get the machine-readable event stream plus build log lines.

mod app;
mod model;
mod nix_log;

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;

use app::{App, AppEvent};

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.is_empty() || args[0] == "-h" || args[0] == "--help" {
        eprintln!(
            "nom-gui — a native window for `nix build`\n\n\
             usage: nom-gui <nix-subcommand> [nix args...]\n\
             example: nom-gui build .\n\
                      nom-gui build .#hello -j8"
        );
        std::process::exit(if args.is_empty() { 2 } else { 0 });
    }

    let subcommand = args[0].clone();
    let nix_args = args[1..].to_vec();
    let slot_count = detect_max_jobs(&nix_args);

    let command_label = format!("nix {} {}", subcommand, nix_args.join(" "));
    let (tx, rx) = mpsc::channel::<AppEvent>();

    // Spawn nix and stream its internal-json events on a background thread.
    {
        let subcommand = subcommand.clone();
        let nix_args = nix_args.clone();
        thread::spawn(move || run_nix(subcommand, nix_args, tx));
    }

    let native_options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1400.0, 900.0])
            .with_title("nom-gui"),
        ..Default::default()
    };

    // `app::App` owns the receiver and pumps it each frame; the App requests
    // repaints on a steady cadence while the build is running, so freshly
    // arrived events are reflected promptly.
    eframe::run_native(
        "nom-gui",
        native_options,
        Box::new(move |cc| {
            cc.egui_ctx.request_repaint();
            Ok(Box::new(App::new(slot_count, rx, command_label)))
        }),
    )
}

/// Run `nix <sub> <args> --log-format internal-json -L`, parse stderr, and
/// forward events to the UI. Blocks until the process exits.
fn run_nix(subcommand: String, nix_args: Vec<String>, tx: mpsc::Sender<AppEvent>) {
    let mut cmd = Command::new("nix");
    cmd.arg(&subcommand)
        .args(&nix_args)
        .args(["--log-format", "internal-json", "-L"])
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("nom-gui: failed to spawn nix: {e}");
            let _ = tx.send(AppEvent::Finished(false));
            return;
        }
    };

    if let Some(stderr) = child.stderr.take() {
        let reader = BufReader::new(stderr);
        for line in reader.lines().map_while(Result::ok) {
            if let Some(ev) = nix_log::parse_line(&line) {
                if tx.send(AppEvent::Nix(ev)).is_err() {
                    break; // UI gone
                }
            }
        }
    }

    let success = child.wait().map(|s| s.success()).unwrap_or(false);
    let _ = tx.send(AppEvent::Finished(success));
}

/// Figure out how many concurrent build slots to display.
///
/// Priority: an explicit `-j/--max-jobs` on the command line, then Nix's
/// configured `max-jobs`, then the CPU count. Clamped to a UI-sane range so the
/// grid stays usable.
fn detect_max_jobs(nix_args: &[String]) -> usize {
    let from_args = nix_args.iter().enumerate().find_map(|(i, a)| {
        if a == "-j" || a == "--max-jobs" {
            nix_args.get(i + 1).and_then(|v| v.parse::<usize>().ok())
        } else if let Some(v) = a.strip_prefix("--max-jobs=") {
            v.parse::<usize>().ok()
        } else {
            None
        }
    });

    let jobs = from_args
        .or_else(nix_configured_max_jobs)
        .or_else(|| std::thread::available_parallelism().ok().map(|n| n.get()))
        .unwrap_or(4);

    jobs.clamp(1, 16)
}

fn nix_configured_max_jobs() -> Option<usize> {
    let out = Command::new("nix")
        .args(["config", "show", "max-jobs"])
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout);
    let s = s.trim();
    if s == "auto" {
        std::thread::available_parallelism().ok().map(|n| n.get())
    } else {
        s.parse::<usize>().ok()
    }
}
