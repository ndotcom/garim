// SPDX-License-Identifier: GPL-3.0-or-later
//! Spike only, branch `spike/menu-loop-passes`, never merged: counts the
//! window's passes while the tray menu (or a move, a resize, a minimise)
//! holds the user interface thread, and logs one line a second.
//!
//! `GARIM_SPIKE_MENU_LOOP`, read once: containing `fake`, the loop source is
//! [`FakeSource`] (no camera, no model, no driver); containing `ask`, a
//! thread asks the window for a repaint every 250 ms. Unset or empty: only
//! the counters and the log line. Nothing here logs a pixel or writes a
//! file.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use garim_core::StageError;
use garim_vcam::{ReaderCount, SessionState};

use crate::keeper::{KeeperPeek, LoopSignals, LoopSource, Started};
use crate::pipeline::{self, Pipeline};

/// Logic passes (`eframe::App::logic`).
pub static LOGIC: AtomicU64 = AtomicU64::new(0);
/// Drawn passes (`App::on_ui` of a window that is not hidden).
pub static DRAWN: AtomicU64 = AtomicU64::new(0);
/// Calls of `Keeper::shown`.
pub static SHOWN: AtomicU64 = AtomicU64::new(0);
/// `request_repaint` calls made by the asking thread.
pub static ASKED: AtomicU64 = AtomicU64::new(0);
/// Starts of [`FakeSource`].
pub static STARTS: AtomicU64 = AtomicU64::new(0);

/// The variable's value, read on the first call.
fn mode() -> &'static str {
    static MODE: OnceLock<String> = OnceLock::new();
    MODE.get_or_init(|| std::env::var("GARIM_SPIKE_MENU_LOOP").unwrap_or_default())
}

/// Whether the loop source is [`FakeSource`].
pub fn fake() -> bool {
    mode().contains("fake")
}

/// Whether the asking thread runs.
fn ask() -> bool {
    mode().contains("ask")
}

/// A source whose loop starts at once and stays running with no threads.
pub struct FakeSource;

impl LoopSource for FakeSource {
    fn start(&mut self, settings: pipeline::Settings) -> Result<Started, StageError> {
        STARTS.fetch_add(1, Ordering::Relaxed);
        Ok(Started {
            camera: Box::new(()),
            pipeline: Pipeline::spike_idle(settings),
            signals: Arc::new(FakeSignals),
            reopen: None,
            reopening: None,
        })
    }
}

struct FakeSignals;

impl LoopSignals for FakeSignals {
    fn readers(&self) -> ReaderCount {
        ReaderCount::Unknown
    }

    fn session(&self) -> SessionState {
        SessionState::NotStarted
    }

    fn keeps_loop(&self) -> bool {
        false
    }
}

/// Starts the asking thread (if asked for) and the logging thread. Both
/// live until the process ends.
pub fn start_threads(ctx: &egui::Context, peek: KeeperPeek) {
    if ask() {
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new()
            .name("garim-spike-ask".to_owned())
            .spawn(move || {
                loop {
                    std::thread::sleep(Duration::from_millis(250));
                    ctx.request_repaint();
                    ASKED.fetch_add(1, Ordering::Relaxed);
                }
            });
    }
    let _ = std::thread::Builder::new()
        .name("garim-spike-log".to_owned())
        .spawn(move || log_every_second(&peek));
}

fn log_every_second(peek: &KeeperPeek) {
    let began = Instant::now();
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let t = began.elapsed().as_secs_f32();
        let logic = LOGIC.swap(0, Ordering::Relaxed);
        let drawn = DRAWN.swap(0, Ordering::Relaxed);
        let shown = SHOWN.swap(0, Ordering::Relaxed);
        let asked = ASKED.swap(0, Ordering::Relaxed);
        let (phase, generation) = peek.phase_generation();
        let starts = if fake() {
            STARTS.load(Ordering::Relaxed).to_string()
        } else {
            "-1".to_owned()
        };
        tracing::info!(
            "spike t={t:.1} logic={logic} drawn={drawn} shown={shown} asked={asked} phase={phase:?} generation={generation} starts={starts}"
        );
    }
}
