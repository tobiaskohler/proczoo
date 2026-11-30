//! The live zoo in the terminal: real processes as creatures, with
//! selection, a detail card, a compact list and search.
//!
//! Three rhythms: the probe thread reads processes (cheap partial refresh
//! every second, full refresh every few seconds), the zoo regroups when a
//! new reading arrives, and the scene animates at `TICK_HZ`.

use std::sync::mpsc::TryRecvError;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use crossterm::event::{self, Event as TermEvent, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use proczoo_assets::landscape::Landscape;
use proczoo_assets::{Assets, Enclosure};
use proczoo_core::{ProcId, ProcessSnapshot};
use proczoo_motion::TICK_HZ;
use proczoo_motion::live::LiveScene;
use proczoo_probe::Probe;
use proczoo_probe::kill::{
    Answer, Guard, KillFlow, Os, Outcome, Signaller, Step, SystemSignaller, Target,
};
use proczoo_render::halfblock::{ColorMode, TermColor, color_table};
use proczoo_render::{Framebuffer, Palette};
use proczoo_zoo::narrator::{Captions, Narrator, species_title};
use proczoo_zoo::zoodex::Zoodex;
use proczoo_zoo::{Creature, Mood, RANKS, Rules, Zoo, ZooState};
use ratatui::DefaultTerminal;
use ratatui::layout::{Constraint, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph, Row, Table, TableState};
use unicode_width::UnicodeWidthStr;

use crate::screen::{Canvas as Frame, Grid, Screen};
use proczoo_stage::{self as stage, Drawn};

use proczoo_probe::reader::{self, Reading};

#[derive(Debug, Clone, PartialEq)]
enum Mode {
    Zoo,
    Detail,
    /// Ending a process: the confirmation flow (see `proczoo_probe::kill`).
    Kill(KillFlow),
    List {
        state: TableState,
    },
    Search {
        query: String,
        back_to_list: bool,
    },
}

/// The light of the zoo: by the clock, or hot when the machine works hard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weather {
    Day = 0,
    Night = 1,
    Heat = 2,
}

struct App<'a> {
    assets: &'a Assets,
    /// Terminal colours for day, night and heat.
    colors: [Vec<Option<TermColor>>; 3],
    /// `--time`: a fixed weather instead of clock and load.
    forced: Option<Weather>,
    weather: Weather,
    cpu_avg: f32,
    seed: u32,
    zoo: Zoo,
    state: ZooState,
    have_reading: bool,
    enc: Enclosure,
    scene: LiveScene,
    background: Option<(i32, Framebuffer)>,
    drawn: Vec<Drawn>,
    selected: Option<ProcId>,
    mode: Mode,
    paused: bool,
    visible_pids: Arc<Mutex<Vec<u32>>>,
    own_pid: Option<u32>,
    /// Something besides the pixels changed (keys, a new reading, a resize).
    dirty: bool,
    narrator: Narrator,
    caption: Option<String>,
    captions_on: bool,
    /// TV mode: just the stage and the subtitles.
    tv: bool,
    /// Animation ticks while not paused: the zoo's clock (captions, story).
    ticks: u64,
    /// The latest raw reading (for the processes behind a creature).
    snap: ProcessSnapshot,
    guard: Guard,
    signaller: Option<SystemSignaller>,
    /// A short notice in the status line, and the tick it expires at.
    notice: Option<(String, u64)>,
    /// The Zoodex (live zoo only: the demo's made-up computer earns nothing).
    zoodex: Option<Zoodex>,
    /// `--share`: species instead of names.
    share: bool,
    /// `--screensaver`: any key ends it.
    screensaver: bool,
}

fn mood_title(m: Mood) -> &'static str {
    match m {
        Mood::Awake => "awake",
        Mood::Asleep => "asleep",
        Mood::Zombie => "zombie (finished, parent never collected it)",
        Mood::Frozen => "frozen (stopped)",
        Mood::Stuck => "stuck in the mud (waiting for the disk)",
    }
}

/// Wall clock in milliseconds (for the kill grace time).
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or_default()
}

/// A signaller that sends nothing (demo, or the OS gave us none).
struct NoSignals;

impl Signaller for NoSignals {
    fn alive(&mut self, _: ProcId) -> bool {
        false
    }
    fn send(&mut self, _: ProcId, _: proczoo_probe::kill::Signal) -> bool {
        false
    }
}

/// Night by the local clock: from 8 pm to 6 am.
fn is_night() -> bool {
    let hour = jiff::ZonedDateTime::now().hour();
    !(6..20).contains(&hour)
}

/// Breaks a caption into at most `max_lines` lines of at most `width`
/// columns at spaces; what does not fit ends in "…".
fn wrap_caption(text: &str, width: usize, max_lines: usize) -> Vec<String> {
    let width = width.max(8);
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        let candidate = if cur.is_empty() {
            word.to_string()
        } else {
            format!("{cur} {word}")
        };
        if candidate.width() <= width {
            cur = candidate;
            continue;
        }
        if !cur.is_empty() {
            lines.push(std::mem::take(&mut cur));
        }
        cur = word.to_string();
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        let last = lines.last_mut().expect("max_lines > 0");
        last.push('…');
    }
    for l in &mut lines {
        if l.width() > width {
            let mut cut = String::new();
            for ch in l.chars() {
                if cut.width() + 2 > width {
                    break;
                }
                cut.push(ch);
            }
            cut.push('…');
            *l = cut;
        }
    }
    lines
}

/// "6.1 GB", "412 MB", "880 KB".
pub fn bytes(b: u64) -> String {
    let mb = b as f64 / 1_048_576.0;
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else if mb >= 1.0 {
        format!("{mb:.0} MB")
    } else {
        format!("{} KB", b / 1024)
    }
}

fn age(start_time: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default();
    let s = now.saturating_sub(start_time);
    match s {
        0..=119 => format!("{s} s"),
        120..=7199 => format!("{} min", s / 60),
        7200..=172_799 => format!("{} h", s / 3600),
        _ => format!("{} days", s / 86_400),
    }
}

fn plural(n: usize, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}

impl<'a> App<'a> {
    fn new(
        assets: &'a Assets,
        colors: [Vec<Option<TermColor>>; 3],
        forced: Option<Weather>,
        seed: u32,
        landscape: &'static Landscape,
        size: (u16, u16),
        tv: bool,
    ) -> Self {
        let (enc, scene) = Self::stage_for(seed, landscape, size, tv);
        App {
            assets,
            colors,
            forced,
            weather: forced.unwrap_or(Weather::Day),
            cpu_avg: 0.0,
            seed,
            zoo: Zoo::new(Rules::builtin()),
            state: ZooState::default(),
            have_reading: false,
            enc,
            scene,
            background: None,
            drawn: Vec::new(),
            selected: None,
            mode: Mode::Zoo,
            paused: false,
            visible_pids: Arc::new(Mutex::new(Vec::new())),
            own_pid: None,
            dirty: true,
            narrator: Narrator::new(Captions::builtin(), seed),
            caption: None,
            captions_on: true,
            tv,
            ticks: 0,
            snap: ProcessSnapshot::default(),
            guard: Guard {
                read_only: false,
                demo: false,
                os: Os::current(),
                protected: Vec::new(),
            },
            signaller: None,
            notice: None,
            zoodex: None,
            share: false,
            screensaver: false,
        }
    }

    fn secs(&self) -> u64 {
        self.ticks / u64::from(TICK_HZ)
    }

    /// Polls the narrator; marks the screen dirty when the caption changes.
    fn update_caption(&mut self) {
        let now = self.secs();
        let c = self.narrator.current(now).map(str::to_string);
        if c != self.caption {
            self.caption = c;
            self.dirty = true;
        }
    }

    /// Tells the zoo how many creatures fit side by side on this stage.
    fn tell_zoo_the_stage(&mut self) {
        const WIDTHS: [u32; 5] = [16, 24, 32, 52, 72];
        let steps = stage::step_down(self.enc.height);
        let widths = std::array::from_fn(|r| WIDTHS[r.saturating_sub(steps)]);
        self.zoo.set_stage(self.enc.width as u32, widths);
    }

    fn stage_for(
        seed: u32,
        landscape: &'static Landscape,
        (cols, rows): (u16, u16),
        tv: bool,
    ) -> (Enclosure, LiveScene) {
        // One row is kept for the status line (not in TV mode); a cell row
        // is two pixel rows.
        let width = usize::from(cols).max(32);
        let height = (usize::from(rows).saturating_sub(usize::from(!tv)) * 2).max(24);
        let enc = Enclosure::with(width, height, landscape).varied(seed);
        let scene = LiveScene::new(seed, width, enc.walk_band());
        (enc, scene)
    }

    fn resize(&mut self, size: (u16, u16)) {
        let (enc, scene) = Self::stage_for(self.seed, self.enc.landscape, size, self.tv);
        self.enc = enc;
        self.scene = scene;
        self.background = None;
        self.dirty = true;
        self.tell_zoo_the_stage();
        self.scene.sync(&self.state);
    }

    fn max_visible(&self) -> usize {
        (self.enc.width / 22).clamp(3, 30)
    }

    fn take_reading(&mut self, (snap, ev): Reading) {
        self.zoo.pin(self.selected);
        self.state = self.zoo.update(&snap, &ev, self.max_visible());
        if self.share {
            let seed = self.seed;
            self.state
                .anonymize(|name| proczoo_motion::live::name_hash(seed, name));
        }
        self.snap = snap;
        self.have_reading = true;
        // Heat needs sustained load (about half a minute), not one spike.
        self.cpu_avg = self.cpu_avg * 0.95 + self.state.global_cpu_percent * 0.05;
        let weather = self.forced.unwrap_or_else(|| {
            if self.cpu_avg >= 70.0 {
                Weather::Heat
            } else if is_night() {
                Weather::Night
            } else {
                Weather::Day
            }
        });
        if weather != self.weather {
            self.weather = weather;
            self.dirty = true;
        }
        self.dirty = true;
        if let Some(sel) = self.selected
            && !self.state.visible.iter().any(|c| c.id == sel)
        {
            self.selected = None;
        }
        if let Ok(mut v) = self.visible_pids.lock() {
            *v = self
                .state
                .visible
                .iter()
                .flat_map(|c| c.members.iter().map(|m| m.pid))
                .collect();
        }
        self.scene.sync(&self.state);
        let epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or_default();
        self.narrator.observe(&self.state, self.secs(), epoch);
        let secs = self.secs();
        if let Some(dex) = &mut self.zoodex {
            for e in dex.observe(&self.state, epoch) {
                self.narrator.zoodex(e.title, e.tier.name(), secs);
            }
            let _ = dex.save();
        }
        // Events are told once; a resize must not replay them.
        self.state.events.clear();
    }

    fn creature(&self, id: ProcId) -> Option<&Creature> {
        self.state
            .visible
            .iter()
            .chain(&self.state.hidden)
            .find(|c| c.id == id)
    }

    /// Every creature, heaviest first (the list view).
    fn all_sorted(&self) -> Vec<&Creature> {
        let mut all: Vec<&Creature> = self
            .state
            .visible
            .iter()
            .chain(&self.state.hidden)
            .collect();
        all.sort_by(|a, b| b.rss_bytes.cmp(&a.rss_bytes).then(a.id.cmp(&b.id)));
        all
    }

    fn matches(&self, query: &str) -> Vec<&Creature> {
        let q = query.to_lowercase();
        self.all_sorted()
            .into_iter()
            .filter(|c| {
                c.label.as_str().to_lowercase().contains(&q)
                    || species_title(&c.species).to_lowercase().contains(&q)
            })
            .collect()
    }

    fn select(&mut self, id: ProcId) {
        self.selected = Some(id);
        self.zoo.pin(Some(id));
        if !self.state.visible.iter().any(|c| c.id == id)
            && let Some(pos) = self.state.hidden.iter().position(|c| c.id == id)
        {
            // Bring it on stage right away instead of waiting for the next reading.
            let c = self.state.hidden.remove(pos);
            self.state.visible.push(c);
            self.scene.sync(&self.state);
        }
    }

    /// Starts ending the creature `id` (its processes from the latest reading).
    fn start_kill(&mut self, id: ProcId) {
        let Some(c) = self.creature(id).cloned() else {
            return;
        };
        let target = |pid: ProcId| {
            self.snap
                .processes
                .iter()
                .find(|p| p.id == pid)
                .map(|p| Target {
                    id: p.id,
                    name: p.name.clone(),
                    rss_bytes: p.rss_bytes,
                    own_user: p.is_own_user,
                    zombie: p.state == proczoo_core::ProcState::Zombie,
                })
        };
        let mut members: Vec<Target> = target(c.id).into_iter().collect();
        members.extend(
            c.members
                .iter()
                .filter(|&&m| m != c.id)
                .filter_map(|&m| target(m)),
        );
        // proczoo itself and every process it runs inside are protected.
        let mut protected = Vec::new();
        let mut cur = self.own_pid;
        while let Some(pid) = cur {
            if protected.contains(&pid) || protected.len() > 64 {
                break;
            }
            protected.push(pid);
            cur = self
                .snap
                .processes
                .iter()
                .find(|p| p.id.pid == pid)
                .and_then(|p| p.parent);
        }
        self.guard.protected = protected;
        if let Some(flow) = KillFlow::start(&self.guard, members, c.species == "hydra") {
            self.mode = Mode::Kill(flow);
        }
    }

    /// Advances a kill in progress; shows how it ended.
    fn kill_tick(&mut self) {
        let Mode::Kill(flow) = &mut self.mode else {
            return;
        };
        if let Some(sig) = self.signaller.as_mut() {
            flow.tick(sig, now_ms());
        }
        if let Step::Done(outcome) = flow.step {
            let name = flow.one.name.as_str().to_string();
            let text = match outcome {
                Outcome::Cancelled => None,
                Outcome::Ended => Some(format!("{name} ended.")),
                Outcome::Forced => Some(format!("{name} was forced to end.")),
                Outcome::AlreadyGone => Some(format!("{name} was already gone.")),
                Outcome::Failed => Some(format!("The system did not allow ending {name}.")),
            };
            self.notice = text.map(|t| (t, self.ticks + 5 * u64::from(TICK_HZ)));
            self.mode = Mode::Zoo;
            self.dirty = true;
        }
    }

    /// Visible creatures from left to right (for ←/→).
    fn left_to_right(&self) -> Vec<ProcId> {
        let mut v: Vec<(i32, ProcId)> = self
            .drawn
            .iter()
            .filter_map(|d| d.id.map(|id| (d.left + d.width / 2, id)))
            .collect();
        v.sort();
        v.into_iter().map(|(_, id)| id).collect()
    }

    fn cycle(&mut self, forward: bool) {
        let order = self.left_to_right();
        if order.is_empty() {
            return;
        }
        let next = match self
            .selected
            .and_then(|s| order.iter().position(|&id| id == s))
        {
            None => {
                if forward {
                    0
                } else {
                    order.len() - 1
                }
            }
            Some(i) if forward => (i + 1) % order.len(),
            Some(i) => (i + order.len() - 1) % order.len(),
        };
        self.select(order[next]);
    }

    /// Handles a key; returns false to quit.
    fn key(&mut self, k: KeyEvent) -> bool {
        self.dirty = true;
        let ctrl_c = k.code == KeyCode::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl_c || self.screensaver {
            return false;
        }
        if let Mode::Kill(flow) = &mut self.mode {
            let answer = match k.code {
                KeyCode::Char('y' | 'Y') => Answer::Yes,
                KeyCode::Char('a' | 'A') => Answer::WholeApp,
                // Everything else is "no", Enter included.
                _ => Answer::No,
            };
            match self.signaller.as_mut() {
                Some(sig) => flow.answer(&self.guard, sig, answer, now_ms()),
                None => flow.answer(&self.guard, &mut NoSignals, answer, now_ms()),
            }
            self.kill_tick();
            return true;
        }
        match &mut self.mode {
            Mode::Kill(_) => {}
            Mode::Search {
                query,
                back_to_list,
            } => match k.code {
                KeyCode::Esc => {
                    self.mode = if *back_to_list {
                        Mode::List {
                            state: TableState::default().with_selected(0),
                        }
                    } else {
                        Mode::Zoo
                    };
                }
                KeyCode::Enter => {
                    let q = query.clone();
                    if let Some(id) = self.matches(&q).first().map(|c| c.id) {
                        self.select(id);
                    }
                    self.mode = Mode::Zoo;
                }
                KeyCode::Backspace => {
                    query.pop();
                }
                KeyCode::Char(c) if !c.is_control() && query.chars().count() < 40 => query.push(c),
                _ => {}
            },
            Mode::List { state } => match k.code {
                KeyCode::Esc | KeyCode::Char('l') => self.mode = Mode::Zoo,
                KeyCode::Char('q') => return false,
                KeyCode::Down | KeyCode::Char('j') => state.select_next(),
                KeyCode::Up => state.select_previous(),
                KeyCode::Char('k') => {
                    let i = state.selected().unwrap_or(0);
                    if let Some(id) = self.all_sorted().get(i).map(|c| c.id) {
                        self.select(id);
                        self.start_kill(id);
                    }
                }
                KeyCode::PageDown => state.scroll_down_by(10),
                KeyCode::PageUp => state.scroll_up_by(10),
                KeyCode::Home => state.select_first(),
                KeyCode::End => state.select_last(),
                KeyCode::Char('/') => {
                    self.mode = Mode::Search {
                        query: String::new(),
                        back_to_list: true,
                    }
                }
                KeyCode::Enter => {
                    let i = state.selected().unwrap_or(0);
                    if let Some(id) = self.all_sorted().get(i).map(|c| c.id) {
                        self.select(id);
                        self.mode = Mode::Detail;
                    }
                }
                _ => {}
            },
            Mode::Detail => match k.code {
                KeyCode::Char('q') => return false,
                KeyCode::Char('k') => {
                    if let Some(id) = self.selected {
                        self.start_kill(id);
                    }
                }
                KeyCode::Left | KeyCode::BackTab => self.cycle(false),
                KeyCode::Right | KeyCode::Tab => self.cycle(true),
                _ => self.mode = Mode::Zoo,
            },
            Mode::Zoo => match k.code {
                KeyCode::Char('q') => return false,
                KeyCode::Char('k') => match self.selected {
                    Some(id) => self.start_kill(id),
                    None => {
                        self.notice = Some((
                            "Select a creature first (←→), then press k.".into(),
                            self.ticks + 4 * u64::from(TICK_HZ),
                        ));
                    }
                },
                KeyCode::Esc => {
                    if self.selected.is_some() {
                        self.selected = None;
                        self.zoo.pin(None);
                    } else {
                        return false;
                    }
                }
                KeyCode::Left | KeyCode::BackTab => self.cycle(false),
                KeyCode::Right | KeyCode::Tab => self.cycle(true),
                KeyCode::Enter => {
                    if self.selected.is_none() {
                        self.cycle(true);
                    }
                    if self.selected.is_some() {
                        self.mode = Mode::Detail;
                    }
                }
                KeyCode::Char('l') => {
                    self.mode = Mode::List {
                        state: TableState::default().with_selected(0),
                    }
                }
                KeyCode::Char('/') => {
                    self.mode = Mode::Search {
                        query: String::new(),
                        back_to_list: false,
                    }
                }
                KeyCode::Char(' ') => self.paused = !self.paused,
                KeyCode::Char('c') => self.captions_on = !self.captions_on,
                _ => {}
            },
        }
        true
    }

    fn step(&mut self) {
        if !self.paused {
            self.scene.step();
            self.ticks += 1;
        }
    }

    fn frame(&mut self) -> Framebuffer {
        let drift = stage::cloud_drift(self.scene.tick());
        if self.background.as_ref().is_none_or(|(d, _)| *d != drift) {
            self.background = Some((
                drift,
                stage::render_background(self.assets, &self.enc, drift),
            ));
        }
        let bg = self
            .background
            .as_ref()
            .map(|(_, b)| b.clone())
            .unwrap_or_default();
        let placements = self.scene.placements();
        let (fb, drawn) = stage::draw_live(
            self.assets,
            &self.enc,
            &placements,
            self.selected,
            self.scene.tick(),
            bg,
        );
        self.drawn = drawn;
        let mut fb = stage::shaken(&fb, self.scene.shake());
        if self.state.swapping {
            stage::draw_rain(&mut fb, self.assets, self.scene.tick());
        }
        fb
    }

    fn draw(&mut self, f: &mut Frame<'_>, fb: &Framebuffer) {
        let area = f.area();
        let stage_area = Rect {
            height: area.height.saturating_sub(u16::from(!self.tv)),
            ..area
        };
        f.grid
            .paint_pixels(fb, &self.colors[self.weather as usize], stage_area.height);
        self.draw_label(f, stage_area);
        if !self.tv {
            let status = Rect {
                y: area.y + area.height.saturating_sub(1),
                height: 1,
                ..area
            };
            f.render_widget(Paragraph::new(self.status_line(status.width)), status);
        }
        self.draw_caption(f, stage_area);
        match &self.mode {
            Mode::Detail => self.draw_detail(f, stage_area),
            Mode::Kill(flow) => self.draw_kill(f, stage_area, &flow.clone()),
            Mode::List { .. } => self.draw_list(f, stage_area),
            Mode::Search { query, .. } => self.draw_search(f, stage_area, &query.clone()),
            Mode::Zoo => {}
        }
    }

    fn draw_kill(&self, f: &mut Frame<'_>, area: Rect, flow: &KillFlow) {
        let dim = Style::new().fg(Color::DarkGray);
        let warn = Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD);
        let name = flow.one.name.as_str().to_string();
        let mut lines: Vec<Line> = Vec::new();
        let (title, keys): (&str, &str) = match &flow.step {
            Step::Refused(r) => {
                lines.push(Line::from(vec![
                    Span::raw(name).bold(),
                    Span::raw(" can't be ended:"),
                ]));
                lines.push(Line::raw(r.to_string()));
                (" not possible ", "any key closes")
            }
            Step::AskTerm { whole_app: false } => {
                lines.push(Line::from(vec![
                    Span::raw("End "),
                    Span::raw(name).bold(),
                    Span::raw("?"),
                ]));
                lines.push(Line::styled(
                    format!("pid {} · {}", flow.one.id.pid, bytes(flow.one.rss_bytes)),
                    dim,
                ));
                lines.push(Line::raw("It is asked politely to finish (SIGTERM)."));
                if flow.app.len() > 1 {
                    lines.push(Line::raw(format!(
                        "This is one head of an app with {} processes.",
                        flow.app.len()
                    )));
                    (
                        " end a process ",
                        "y = end this head · a = the whole app · any other key = no",
                    )
                } else {
                    (" end a process ", "y = yes · any other key = no")
                }
            }
            Step::AskTerm { whole_app: true } => {
                let targets = flow.targets(&self.guard);
                lines.push(Line::from(vec![
                    Span::raw("End the whole app, "),
                    Span::raw(format!("{} processes", targets.len())).bold(),
                    Span::raw("?"),
                ]));
                for t in targets.iter().take(8) {
                    lines.push(Line::styled(
                        format!(
                            "  {} · pid {} · {}",
                            t.name.as_str(),
                            t.id.pid,
                            bytes(t.rss_bytes)
                        ),
                        dim,
                    ));
                }
                if targets.len() > 8 {
                    lines.push(Line::styled(
                        format!("  … and {} more", targets.len() - 8),
                        dim,
                    ));
                }
                (
                    " end the whole app ",
                    "y = end all of them · any other key = no",
                )
            }
            Step::Waiting { .. } => {
                lines.push(Line::raw(format!("Asked {name} to finish …")));
                lines.push(Line::styled("waiting up to 3 seconds", dim));
                (" ending ", "any key = stop waiting")
            }
            Step::AskKill => {
                lines.push(Line::from(vec![
                    Span::raw(name).bold(),
                    Span::raw(" is still there."),
                ]));
                lines.push(Line::styled("Force it to end now (SIGKILL)?", warn));
                lines.push(Line::raw("Unsaved work in it will be lost."));
                (" force? ", "y = force · any other key = no")
            }
            Step::Done(_) => return,
        };
        lines.push(Line::raw(""));
        lines.push(Line::styled(keys, dim));
        let w = (lines.iter().map(Line::width).max().unwrap_or(20) as u16 + 4)
            .max(30)
            .min(area.width);
        let h = (lines.len() as u16 + 2).min(area.height);
        let rect = Rect {
            x: area.x + area.width.saturating_sub(w) / 2,
            y: area.y + area.height.saturating_sub(h) / 2,
            width: w,
            height: h,
        };
        f.render_widget(Clear, rect);
        f.render_widget(
            Paragraph::new(lines).block(
                Block::bordered()
                    .border_type(BorderType::Rounded)
                    .border_style(Style::new().fg(Color::Yellow))
                    .title(title),
            ),
            rect,
        );
    }

    /// The narrator's subtitle, centred at the bottom of the stage.
    fn draw_caption(&self, f: &mut Frame<'_>, area: Rect) {
        let Some(text) = self.caption.as_deref().filter(|_| self.captions_on) else {
            return;
        };
        if area.height < 4 || area.width < 20 {
            return;
        }
        let lines = wrap_caption(text, usize::from(area.width).saturating_sub(4), 2);
        let bottom = area.y + area.height - 1 - u16::from(!self.tv && area.height > 8);
        let n = lines.len() as u16;
        for (k, line) in lines.into_iter().enumerate() {
            let line = format!(" {line} ");
            let w = (line.width() as u16).min(area.width);
            let rect = Rect {
                x: area.x + (area.width - w) / 2,
                y: bottom + 1 + k as u16 - n,
                width: w,
                height: 1,
            };
            f.render_widget(Clear, rect);
            f.render_widget(
                Paragraph::new(line).style(
                    Style::new()
                        .fg(Color::White)
                        .bg(Color::Black)
                        .add_modifier(Modifier::ITALIC),
                ),
                rect,
            );
        }
    }

    /// The selected creature's name, just above its marker.
    fn draw_label(&self, f: &mut Frame<'_>, area: Rect) {
        let Some(sel) = self.selected else { return };
        let (Some(c), Some(d)) = (
            self.creature(sel),
            self.drawn.iter().find(|d| d.id == Some(sel)),
        ) else {
            return;
        };
        let text = format!(" {} ", c.label.as_str());
        let w = text.chars().count().min(usize::from(area.width)) as u16;
        let cx = (d.left + d.width / 2).clamp(0, i32::from(area.width)) as u16;
        let x = cx.saturating_sub(w / 2).min(area.width.saturating_sub(w));
        // Marker sits ~6 px above the sprite: three cell rows above its top.
        let row = ((d.top - 8).max(0) / 2) as u16;
        let rect = Rect {
            x: area.x + x,
            y: area.y + row.min(area.height.saturating_sub(1)),
            width: w,
            height: 1,
        };
        f.render_widget(Clear, rect);
        f.render_widget(
            Paragraph::new(text).style(
                Style::new()
                    .fg(Color::Black)
                    .bg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            ),
            rect,
        );
    }

    fn status_line(&self, width: u16) -> Line<'static> {
        let keys = match self.mode {
            Mode::Zoo => {
                "←→ select · enter details · l list · / search · c captions · space pause · q quit"
            }
            Mode::Detail => "←→ next · k end · any key closes · q quit",
            Mode::Kill(_) => "answer the question · anything but y means no",
            Mode::List { .. } => "↑↓ move · enter details · k end · / search · esc back",
            Mode::Search { .. } => "type a name · enter go · esc cancel",
        };
        let notice = self
            .notice
            .as_ref()
            .filter(|(_, until)| self.ticks < *until)
            .map(|(t, _)| t.clone());
        let left = if let Some(n) = notice {
            format!("proczoo · {n}")
        } else if !self.have_reading {
            "counting the animals …".to_string()
        } else {
            let s = &self.state;
            let creatures = s.visible.len() + s.hidden.len();
            let mut parts = vec![
                format!("{} processes", s.total_processes),
                plural(creatures, "creature"),
            ];
            if s.zombies > 0 {
                parts.push(plural(s.zombies, "zombie"));
            }
            let mut herds: Vec<_> = s.herds.iter().collect();
            herds.sort_by_key(|h| std::cmp::Reverse(h.count));
            if let Some(h) = herds.first() {
                let name = species_title(&h.species).to_lowercase();
                parts.push(format!("{} offstage", plural(h.count, &name)));
            }
            if self.paused {
                parts.push("paused".into());
            }
            format!("proczoo · {}", parts.join(" · "))
        };
        let w = usize::from(width);
        let gap = w.saturating_sub(left.chars().count() + keys.chars().count());
        let line = if gap >= 2 {
            format!("{left}{}{keys}", " ".repeat(gap))
        } else {
            left.chars().take(w).collect()
        };
        Line::from(Span::raw(line)).style(Style::new().fg(Color::Gray).bg(Color::Black))
    }

    fn detail_lines(&self, c: &Creature) -> Vec<Line<'static>> {
        let label = Style::new().fg(Color::DarkGray);
        let row = |k: &str, v: String| {
            Line::from(vec![Span::styled(format!("{k:<9}"), label), Span::raw(v)])
        };
        let species = if c.mood == Mood::Zombie {
            "zombie"
        } else {
            c.species.as_str()
        };
        let mut lines = vec![
            Line::from(vec![
                Span::raw(c.label.as_str().to_string()).bold(),
                Span::raw(" — "),
                Span::raw(species_title(species).to_string()).fg(Color::Yellow),
            ]),
            Line::raw(""),
            row("state", mood_title(c.mood).to_string()),
            row(
                "memory",
                format!("{}  (size {})", bytes(c.rss_bytes), RANKS[c.rank.min(4)]),
            ),
            row("cpu", format!("{:.0} %", c.cpu_percent)),
        ];
        if c.species == "hydra" {
            lines.push(row("heads", format!("{} processes", c.members.len())));
        } else if c.helpers > 0 {
            lines.push(row("helpers", c.helpers.to_string()));
        } else if c.members.len() > 1 {
            lines.push(row("processes", c.members.len().to_string()));
        }
        let me = if self.own_pid == Some(c.id.pid) {
            "  (that's me, proczoo)"
        } else {
            ""
        };
        lines.push(row("pid", format!("{}{me}", c.id.pid)));
        lines.push(row("age", age(c.id.start_time)));
        lines.push(row(
            "owner",
            if c.own_user {
                "you".into()
            } else {
                "another user / the system".into()
            },
        ));
        if c.orphan {
            lines.push(Line::raw("An orphan: Grandma Init just took it in.").italic());
        }
        lines
    }

    fn draw_detail(&self, f: &mut Frame<'_>, area: Rect) {
        let Some(c) = self.selected.and_then(|s| self.creature(s)) else {
            return;
        };
        let lines = self.detail_lines(c);
        let w =
            (lines.iter().map(Line::width).max().unwrap_or(20) as u16 + 4).clamp(30, area.width);
        let h = (lines.len() as u16 + 2).min(area.height);
        let rect = Rect {
            x: area.x + area.width.saturating_sub(w) / 2,
            y: area.y + area.height.saturating_sub(h) / 2,
            width: w,
            height: h,
        };
        f.render_widget(Clear, rect);
        f.render_widget(
            Paragraph::new(lines).block(
                Block::bordered()
                    .border_type(BorderType::Rounded)
                    .title(" creature "),
            ),
            rect,
        );
    }

    fn draw_list(&mut self, f: &mut Frame<'_>, area: Rect) {
        let rows: Vec<Row> = self
            .all_sorted()
            .iter()
            .map(|c| {
                let species = if c.mood == Mood::Zombie {
                    "zombie"
                } else {
                    c.species.as_str()
                };
                let count = if c.species == "hydra" {
                    format!("{} heads", c.members.len())
                } else if c.helpers > 0 {
                    format!("{} helpers", c.helpers)
                } else {
                    String::new()
                };
                let mood = match c.mood {
                    Mood::Awake => "awake",
                    Mood::Asleep => "asleep",
                    Mood::Zombie => "zombie",
                    Mood::Frozen => "frozen",
                    Mood::Stuck => "stuck",
                };
                Row::new(vec![
                    species_title(species).to_string(),
                    c.label.as_str().to_string(),
                    count,
                    bytes(c.rss_bytes),
                    format!("{:.0} %", c.cpu_percent),
                    mood.to_string(),
                ])
            })
            .collect();
        let n = rows.len();
        let table = Table::new(
            rows,
            [
                Constraint::Length(13),
                Constraint::Fill(1),
                Constraint::Length(10),
                Constraint::Length(9),
                Constraint::Length(6),
                Constraint::Length(7),
            ],
        )
        .header(
            Row::new(["species", "name", "", "memory", "cpu", "state"])
                .style(Style::new().fg(Color::DarkGray)),
        )
        .row_highlight_style(Style::new().bg(Color::Yellow).fg(Color::Black))
        .block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .title(format!(" all creatures ({n}) ")),
        );
        let w = area.width.saturating_sub(4).min(90);
        let h = area.height.saturating_sub(2);
        let rect = Rect {
            x: area.x + (area.width - w) / 2,
            y: area.y + 1,
            width: w,
            height: h,
        };
        f.render_widget(Clear, rect);
        if let Mode::List { state } = &mut self.mode {
            f.render_stateful_widget(table, rect, state);
        }
    }

    fn draw_search(&self, f: &mut Frame<'_>, area: Rect, query: &str) {
        let hits = if query.is_empty() {
            Vec::new()
        } else {
            self.matches(query)
        };
        let mut lines = vec![Line::from(vec![
            Span::raw("/ "),
            Span::raw(query.to_string()).bold(),
            Span::raw("▏"),
        ])];
        for c in hits.iter().take(5) {
            lines.push(Line::raw(format!(
                "  {} — {}",
                c.label.as_str(),
                species_title(&c.species)
            )));
        }
        if !query.is_empty() && hits.is_empty() {
            lines.push(Line::raw("  nobody by that name").italic());
        }
        let w = area.width.min(50);
        let h = (lines.len() as u16 + 2).min(area.height);
        let rect = Rect {
            x: area.x + (area.width - w) / 2,
            y: area.y + 1,
            width: w,
            height: h,
        };
        f.render_widget(Clear, rect);
        f.render_widget(
            Paragraph::new(lines).block(
                Block::bordered()
                    .border_type(BorderType::Rounded)
                    .title(" search "),
            ),
            rect,
        );
    }
}

/// One still frame of the live zoo (`proczoo --snapshot out.png`): reads
/// the processes, lets the zoo settle and animates `ticks` ticks.
pub fn still(
    assets: &Assets,
    seed: u32,
    landscape: &'static Landscape,
    size: (usize, usize),
    ticks: u32,
) -> Result<Framebuffer> {
    let mut probe = Probe::new()?;
    std::thread::sleep(Duration::from_millis(300));
    let snap = probe.snapshot();
    let enc = Enclosure::with(size.0, size.1, landscape).varied(seed);
    let mut zoo = Zoo::new(Rules::builtin());
    let max = (enc.width / 22).clamp(3, 30);
    let mut state = ZooState::default();
    for _ in 0..6 {
        state = zoo.update(&snap, &[], max);
    }
    let mut scene = LiveScene::new(seed, enc.width, enc.walk_band());
    scene.sync(&state);
    for _ in 0..ticks {
        scene.step();
    }
    let bg = stage::render_background(assets, &enc, stage::cloud_drift(scene.tick()));
    let (fb, _) = stage::draw_live(assets, &enc, &scene.placements(), None, scene.tick(), bg);
    Ok(fb)
}

/// Where the processes come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// This computer.
    Probe,
    /// The demo story: a made-up computer (see `story`).
    Story,
}

/// What `--cpu-report` measures. CPU time is read from the OS (the only
/// clock that counts CPU, not waiting), split into time running and time
/// paused: paused, almost nothing is drawn, so that share is reading alone.
#[derive(Debug, Default)]
struct Costs {
    /// (CPU ms, wall s) while running and while paused.
    running: (u64, f64),
    paused: (u64, f64),
    mark: Option<(u64, Instant)>,
    frames_drawn: u64,
    ticks: u64,
    size: (u16, u16),
    max_rss: u64,
}

impl Costs {
    /// Books the CPU time since the last mark to the state we were in.
    fn book(&mut self, was_paused: bool) {
        let (Some(cpu), now) = (own_cpu_ms(), Instant::now()) else {
            return;
        };
        if let Some((c0, t0)) = self.mark {
            let slot = if was_paused {
                &mut self.paused
            } else {
                &mut self.running
            };
            slot.0 += cpu.saturating_sub(c0);
            slot.1 += now.duration_since(t0).as_secs_f64();
        }
        self.mark = Some((cpu, now));
        self.max_rss = self.max_rss.max(own_rss().unwrap_or(0));
    }
}

/// Runs the live zoo until the user quits. With `cpu_report`, prints how
/// much CPU and memory proczoo itself used (for checking the budget).
/// How to run the zoo.
#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// `--time`: a fixed weather instead of clock and load.
    pub forced: Option<Weather>,
    pub mode: ColorMode,
    pub seed: u32,
    /// The landscape the zoo stands in.
    pub landscape: &'static Landscape,
    pub cpu_report: bool,
    pub tv: bool,
    /// `--share`: species instead of names, everywhere on screen.
    pub share: bool,
    /// `--screensaver`: the stage only, any key ends it.
    pub screensaver: bool,
    pub source: Source,
    /// `--read-only`: never end processes.
    pub read_only: bool,
}

pub fn run(assets: &Assets, palettes: &[Palette; 3], opts: Options) -> Result<()> {
    let Options {
        forced,
        mode,
        seed,
        landscape,
        cpu_report,
        tv,
        share,
        screensaver,
        source,
        read_only,
    } = opts;
    // The zoo needs a real terminal; piped or without one, say so instead
    // of failing in the middle of setting the screen up.
    {
        use std::io::IsTerminal;
        if !std::io::stdout().is_terminal() || !std::io::stdin().is_terminal() {
            anyhow::bail!(
                "the zoo needs an interactive terminal. Without one, try `proczoo census` \
                 (text) or `proczoo export --gif zoo.gif` (a film)"
            );
        }
    }
    let mut costs = Costs::default();
    let mut terminal = ratatui::try_init().context("setting up the terminal")?;
    let result = run_inner(
        &mut terminal,
        assets,
        palettes,
        forced,
        mode,
        seed,
        landscape,
        tv || screensaver,
        source,
        read_only || screensaver,
        &mut costs,
        (share || screensaver, screensaver),
    );
    ratatui::restore();
    if cpu_report {
        let pct = |(ms, s): (u64, f64)| if s > 0.0 { ms as f64 / 10.0 / s } else { 0.0 };
        let total = (
            costs.running.0 + costs.paused.0,
            costs.running.1 + costs.paused.1,
        );
        println!(
            "proczoo used {:.1} % CPU on average over {:.0} s (100 % = one core)",
            pct(total),
            total.1
        );
        println!(
            "  running: {:.1} % over {:.0} s · paused (reading only): {:.1} % over {:.0} s",
            pct(costs.running),
            costs.running.1,
            pct(costs.paused),
            costs.paused.1
        );
        println!(
            "  window {}×{} cells · colours: {} · memory up to {:.1} MB · {} of {} ticks drawn",
            costs.size.0,
            costs.size.1,
            match mode {
                ColorMode::TrueColor => "24-bit",
                ColorMode::Ansi256 => "256",
            },
            costs.max_rss as f64 / 1_048_576.0,
            costs.frames_drawn,
            costs.ticks
        );
    }
    result
}

/// Resident memory of this process, in bytes.
fn own_rss() -> Option<u64> {
    let pid = sysinfo::get_current_pid().ok()?;
    let mut sys = sysinfo::System::new().ok()?;
    sys.refresh_processes_specifics(
        sysinfo::ProcessesToUpdate::Some(&[pid]),
        false,
        sysinfo::ProcessRefreshKind::nothing().with_memory(),
    );
    sys.process(pid).map(sysinfo::Process::memory)
}

/// CPU time this process has used so far, in milliseconds.
fn own_cpu_ms() -> Option<u64> {
    let pid = sysinfo::get_current_pid().ok()?;
    let mut sys = sysinfo::System::new().ok()?;
    sys.refresh_processes_specifics(
        sysinfo::ProcessesToUpdate::Some(&[pid]),
        false,
        sysinfo::ProcessRefreshKind::nothing().with_cpu(),
    );
    sys.process(pid).map(sysinfo::Process::accumulated_cpu_time)
}

#[allow(clippy::too_many_arguments)]
fn run_inner(
    terminal: &mut DefaultTerminal,
    assets: &Assets,
    palettes: &[Palette; 3],
    forced: Option<Weather>,
    mode: ColorMode,
    seed: u32,
    landscape: &'static Landscape,
    tv: bool,
    source: Source,
    read_only: bool,
    costs: &mut Costs,
    (share, screensaver): (bool, bool),
) -> Result<()> {
    let size = terminal.size()?;
    let mut app = App::new(
        assets,
        palettes.each_ref().map(|p| color_table(p, mode)),
        forced,
        seed,
        landscape,
        (size.width, size.height),
        tv,
    );
    app.tell_zoo_the_stage();
    app.share = share;
    app.screensaver = screensaver;
    app.guard.read_only = read_only;
    app.guard.demo = source == Source::Story;
    if source == Source::Probe {
        app.zoo.set_seed(seed);
        app.zoodex = Some(Zoodex::load(
            proczoo_core::data_dir().map(|d| Zoodex::file(&d)),
        ));
    }
    if source == Source::Probe && !read_only {
        app.signaller = SystemSignaller::new();
    }
    let rx = match source {
        Source::Probe => {
            let (rx, own) = reader::spawn(app.visible_pids.clone())?;
            app.own_pid = own;
            Some(rx)
        }
        Source::Story => {
            app.take_reading(proczoo_stage::story::reading(0));
            None
        }
    };
    costs.size = (size.width, size.height);
    costs.book(false);
    let tick_len = Duration::from_millis(1000 / u64::from(TICK_HZ));
    let mut next = Instant::now();
    let mut last: Option<Framebuffer> = None;
    let mut screen = Screen::default();
    let mut out = std::io::BufWriter::with_capacity(1 << 16, std::io::stdout().lock());
    let (mut cols, mut rows) = (size.width, size.height);
    loop {
        if let Some(rx) = &rx {
            match rx.try_recv() {
                Ok(reading) => app.take_reading(reading),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => anyhow::bail!("the process reader stopped"),
            }
        }
        let wait = next.saturating_duration_since(Instant::now());
        if event::poll(wait)? {
            match event::read()? {
                TermEvent::Key(k) if k.kind == KeyEventKind::Press => {
                    let was_paused = app.paused;
                    let go_on = app.key(k);
                    if !go_on || app.paused != was_paused {
                        costs.book(was_paused);
                    }
                    if !go_on {
                        return Ok(());
                    }
                }
                TermEvent::Resize(w, h) => {
                    app.resize((w, h));
                    (cols, rows) = (w, h);
                    costs.size = (w, h);
                    terminal.clear()?;
                    screen.invalidate();
                    last = None;
                }
                _ => {}
            }
            continue;
        }
        next += tick_len;
        if Instant::now() > next + tick_len * 10 {
            next = Instant::now() + tick_len;
        }
        costs.ticks += 1;
        let before = app.ticks;
        app.step();
        // The story advances one second every TICK_HZ ticks of zoo time.
        if source == Source::Story
            && app.ticks != before
            && app.ticks.is_multiple_of(u64::from(TICK_HZ))
        {
            app.take_reading(proczoo_stage::story::reading(
                (app.ticks / u64::from(TICK_HZ)) as u32,
            ));
        }
        app.kill_tick();
        app.update_caption();
        let fb = app.frame();
        // Nothing moved and nothing else changed: leave the terminal alone.
        if !app.dirty && last.as_ref() == Some(&fb) {
            continue;
        }
        let mut grid = Grid::new(cols, rows);
        app.draw(&mut Frame { grid: &mut grid }, &fb);
        screen.present(&grid, &mut out)?;
        costs.frames_drawn += 1;
        app.dirty = false;
        last = Some(fb);
    }
}

#[cfg(test)]
mod tests {
    use super::wrap_caption;
    use unicode_width::UnicodeWidthStr;

    #[test]
    fn captions_wrap_to_two_lines() {
        let t = "A newborn screencapture hatches. It looks around, unimpressed.";
        let l = wrap_caption(t, 40, 2);
        assert_eq!(l.len(), 2);
        assert!(l.iter().all(|x| x.width() <= 40), "{l:?}");
        assert_eq!(l.join(" "), t);
        let l = wrap_caption(t, 20, 2);
        assert!(
            l[1].ends_with('…') && l.iter().all(|x| x.width() <= 20),
            "{l:?}"
        );
        assert!(wrap_caption("Supercalifragilisticexpialidocious", 10, 2)[0].width() <= 10);
    }
}

#[cfg(test)]
mod story_film {
    use super::*;
    use proczoo_render::png_out;

    /// Writes story.png to the temp directory (one frame every 4 s of the demo story) and
    /// prints the captions, for looking at.
    #[test]
    #[ignore]
    fn story_contact_sheet() {
        let assets = Assets::load().unwrap();
        let palette = assets.palette.render_palette(None).unwrap();
        let colors = color_table(&palette, ColorMode::TrueColor);
        let mut app = App::new(
            &assets,
            [colors.clone(), colors.clone(), colors],
            Some(Weather::Day),
            42,
            &proczoo_assets::landscape::MEADOW,
            (200, 56),
            true,
        );
        app.tell_zoo_the_stage();
        app.take_reading(proczoo_stage::story::reading(0));
        let mut frames = Vec::new();
        let mut last_caption = None;
        for _ in 0..(64 * TICK_HZ) {
            let before = app.ticks;
            app.step();
            if app.ticks.is_multiple_of(u64::from(TICK_HZ)) && app.ticks != before {
                app.take_reading(proczoo_stage::story::reading(
                    (app.ticks / u64::from(TICK_HZ)) as u32,
                ));
            }
            app.update_caption();
            if app.caption != last_caption {
                eprintln!(
                    "{:>3}s  {}",
                    app.secs(),
                    app.caption.clone().unwrap_or_default()
                );
                last_caption = app.caption.clone();
            }
            if app.ticks % (4 * u64::from(TICK_HZ)) == 10 {
                frames.push(app.frame());
            }
        }
        let (w, h) = (frames[0].width(), frames[0].height());
        let mut sheet = Framebuffer::new(w * 2, h * frames.len().div_ceil(2));
        for (i, f) in frames.iter().enumerate() {
            sheet.blit(f, ((i % 2) * w) as i32, ((i / 2) * h) as i32);
        }
        std::fs::write(
            std::env::temp_dir().join("story.png"),
            png_out::encode(&sheet, &palette, 2, None).unwrap(),
        )
        .unwrap();
    }
}
