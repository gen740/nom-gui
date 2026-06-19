//! The live build model. Fed by [`NixEvent`]s, read by the UI.

use std::collections::{BTreeMap, VecDeque};
use std::time::Instant;

use crate::nix_log::{act, drv_to_name, lvl, res, FieldsExt, NixEvent};

/// Cap on retained log lines per build. Old lines are dropped from the front so
/// a single noisy builder can't grow without bound. The UI virtualises display,
/// so this only bounds memory, not rendering cost.
const MAX_LOG_LINES: usize = 8192;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildState {
    Running,
    Done,
    Failed,
}

#[derive(Debug)]
pub struct Build {
    pub id: u64,
    pub name: String,
    pub phase: Option<String>,
    pub state: BuildState,
    pub log: VecDeque<String>,
    pub started: Instant,
    pub finished: Option<Instant>,
}

impl Build {
    pub fn elapsed_secs(&self, now: Instant) -> u64 {
        let end = self.finished.unwrap_or(now);
        end.saturating_duration_since(self.started).as_secs()
    }

    fn push_log(&mut self, line: String) {
        if self.log.len() >= MAX_LOG_LINES {
            self.log.pop_front();
        }
        self.log.push_back(line);
    }
}

pub struct Model {
    /// All builds we've seen, keyed by Nix activity id.
    pub builds: BTreeMap<u64, Build>,
    /// Build ids in the order they started (drives the tree ordering).
    pub order: Vec<u64>,
    /// Fixed display slots — one per concurrent job. `Some(id)` means that pane
    /// currently shows a running build; `None` means the pane is idle/empty.
    pub slots: Vec<Option<u64>>,
    /// Total builds Nix expects to perform (running + queued + done).
    pub expected: u64,
    /// Recent error / warning messages not tied to a single build.
    pub messages: VecDeque<String>,
    pub start: Instant,
    pub finished: bool,
    pub success: Option<bool>,
}

/// Aggregate counts for the status line.
pub struct Counts {
    pub running: usize,
    pub done: usize,
    pub failed: usize,
    pub waiting: usize,
}

impl Model {
    pub fn new(slot_count: usize) -> Self {
        Self {
            builds: BTreeMap::new(),
            order: Vec::new(),
            slots: vec![None; slot_count.max(1)],
            expected: 0,
            messages: VecDeque::new(),
            start: Instant::now(),
            finished: false,
            success: None,
        }
    }

    pub fn counts(&self) -> Counts {
        let mut running = 0;
        let mut done = 0;
        let mut failed = 0;
        for b in self.builds.values() {
            match b.state {
                BuildState::Running => running += 1,
                BuildState::Done => done += 1,
                BuildState::Failed => failed += 1,
            }
        }
        let started = (running + done + failed) as u64;
        let waiting = self.expected.saturating_sub(started) as usize;
        Counts { running, done, failed, waiting }
    }

    /// Builds currently shown in a pane, in slot order. `None` = idle pane.
    pub fn slot_builds(&self) -> Vec<Option<&Build>> {
        self.slots
            .iter()
            .map(|s| s.and_then(|id| self.builds.get(&id)))
            .collect()
    }

    fn assign_slot(&mut self, id: u64) {
        if let Some(free) = self.slots.iter_mut().find(|s| s.is_none()) {
            *free = Some(id);
        }
    }

    fn free_slot(&mut self, id: u64) {
        for s in self.slots.iter_mut() {
            if *s == Some(id) {
                *s = None;
            }
        }
    }

    pub fn apply(&mut self, ev: NixEvent) {
        match ev {
            NixEvent::Start { id, typ, text, fields, .. } if typ == act::BUILD => {
                let name = fields
                    .str_at(0)
                    .map(drv_to_name)
                    .unwrap_or_else(|| strip_building(&text));
                self.builds.entry(id).or_insert_with(|| {
                    self.order.push(id);
                    Build {
                        id,
                        name,
                        phase: None,
                        state: BuildState::Running,
                        log: VecDeque::new(),
                        started: Instant::now(),
                        finished: None,
                    }
                });
                self.assign_slot(id);
            }

            NixEvent::Result { id, typ, fields } => match typ {
                res::BUILD_LOG_LINE | res::POST_BUILD_LOG_LINE => {
                    if let (Some(b), Some(line)) =
                        (self.builds.get_mut(&id), fields.str_at(0))
                    {
                        b.push_log(line.to_string());
                    }
                }
                res::SET_PHASE => {
                    if let (Some(b), Some(phase)) =
                        (self.builds.get_mut(&id), fields.str_at(0))
                    {
                        b.phase = Some(phase.to_string());
                    }
                }
                res::SET_EXPECTED => {
                    // fields = [activityType, count]
                    if fields.u64_at(0) == Some(act::BUILD) {
                        if let Some(n) = fields.u64_at(1) {
                            self.expected = n;
                        }
                    }
                }
                _ => {}
            },

            NixEvent::Stop { id } => {
                if let Some(b) = self.builds.get_mut(&id) {
                    if b.state == BuildState::Running {
                        b.state = BuildState::Done;
                        b.finished = Some(Instant::now());
                    }
                    self.free_slot(id);
                }
            }

            NixEvent::Msg { level, msg } if level <= lvl::WARN => {
                // Try to attribute a builder failure to its build.
                if msg.contains("failed") {
                    if let Some(b) = self
                        .builds
                        .values_mut()
                        .find(|b| b.state == BuildState::Running && msg.contains(&b.name))
                    {
                        b.state = BuildState::Failed;
                        b.finished = Some(Instant::now());
                        let bid = b.id;
                        self.free_slot(bid);
                    }
                }
                if level <= lvl::ERROR {
                    if self.messages.len() >= 200 {
                        self.messages.pop_front();
                    }
                    self.messages.push_back(msg);
                }
            }

            _ => {}
        }
    }

    /// Called when the `nix` process exits.
    pub fn finish(&mut self, success: bool) {
        self.finished = true;
        self.success = Some(success);
        if !success {
            // Anything still "running" never completed — mark it failed.
            let ids: Vec<u64> = self
                .builds
                .values()
                .filter(|b| b.state == BuildState::Running)
                .map(|b| b.id)
                .collect();
            for id in ids {
                if let Some(b) = self.builds.get_mut(&id) {
                    b.state = BuildState::Failed;
                    b.finished = Some(Instant::now());
                }
                self.free_slot(id);
            }
        }
    }
}

fn strip_building(text: &str) -> String {
    // text looks like: building '/nix/store/..-name.drv'
    if let Some(start) = text.find('\'') {
        if let Some(end) = text.rfind('\'') {
            if end > start {
                return drv_to_name(&text[start + 1..end]);
            }
        }
    }
    text.to_string()
}

/// `868` -> `14m28s`, `45` -> `45s`, `3661` -> `1h1m1s`.
pub fn fmt_duration(total_secs: u64) -> String {
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    if h > 0 {
        format!("{h}h{m}m{s}s")
    } else if m > 0 {
        format!("{m}m{s}s")
    } else {
        format!("{s}s")
    }
}
