//! The window: fills the Slint Store from the meter link, programs and history, and answers callbacks.
//! Everything runs on the UI thread; the meter thread only sends events through a channel that a
//! 50 ms timer drains.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};
use slint::{Color, ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};

use crate::charts::{self, Limits, Scene};
use crate::config::{Direction, Settings};
use crate::cycle::{in_unit, judge, mean2, round2, Check, Cycle, Outcome};
use crate::frame;
use crate::history::{self, Record};
use crate::meter::{self, Event, Link, LinkConfig, PortInfo, Tone};
use crate::prog_forms::{self, ProgForm};
use crate::programs::{self, Program, Torque};
use crate::screens::{self, SettingsForm};
use crate::shift;
use crate::sn::{self, Entry, Problem};
use crate::units::{convert, Unit};
use crate::xmlout;

slint::include_modules!();

/// A finished cycle whose XML the writer thread has not answered for yet.
struct XmlWait {
    id: u64,
    rec: Record,
    text: String,
    detail: String,
    ok: bool,
    sn: String,
}

const HOLD: Duration = Duration::from_millis(300);
/// readings kept in the Torque Meter tab's list
const READS_KEEP: usize = 60;
const STREAM_QUIET: Duration = Duration::from_millis(700);
const RAW_KEEP: usize = 400;
/// the newest cycles of the station on Live's chart and in its CSV
const LIVE_CYCLES: usize = 30;

fn ss(s: impl AsRef<str>) -> SharedString {
    SharedString::from(s.as_ref())
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

fn col(rgb: u32) -> Color {
    Color::from_rgb_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

fn fact(name: &str, value: impl AsRef<str>, tone: &str) -> Fact {
    Fact { name: ss(name), value: ss(value), tone: ss(tone) }
}

fn ago(t: Instant) -> String {
    let s = t.elapsed().as_secs();
    if s < 60 {
        format!("{} s ago", s)
    } else if s < 3600 {
        format!("{} min ago", s / 60)
    } else {
        format!("{} h ago", s / 3600)
    }
}

/// The dialogs of Windows that ask for a file or a folder. In the tests nobody could answer them: there
/// the answer waits here before the click.
mod ask {
    use rfd::FileDialog;
    use std::path::PathBuf;

    #[cfg(not(test))]
    pub fn save(d: FileDialog) -> Option<PathBuf> { d.save_file() }
    #[cfg(not(test))]
    pub fn open(d: FileDialog) -> Option<PathBuf> { d.pick_file() }
    #[cfg(not(test))]
    pub fn folder(d: FileDialog) -> Option<PathBuf> { d.pick_folder() }

    #[cfg(test)]
    thread_local! {
        pub static ANSWER: std::cell::RefCell<Option<Option<PathBuf>>> = const { std::cell::RefCell::new(None) };
    }
    #[cfg(test)]
    pub fn save(_: FileDialog) -> Option<PathBuf> { ANSWER.take().expect("a file dialog nobody expected") }
    #[cfg(test)]
    pub use save as open;
    #[cfg(test)]
    pub use save as folder;
}

pub fn message_box(title: &str, text: &str) {
    let _ = rfd::MessageDialog::new().set_title(title).set_description(text).set_level(rfd::MessageLevel::Error).show();
}

fn to_chart(sc: Scene) -> ChartData {
    let band = sc.band;
    ChartData {
        grid: ss(sc.grid),
        band: band.is_some(),
        band_x: band.map(|b| b[0]).unwrap_or(0.0),
        band_y: band.map(|b| b[1]).unwrap_or(0.0),
        band_w: band.map(|b| b[2]).unwrap_or(0.0),
        band_h: band.map(|b| b[3]).unwrap_or(0.0),
        series: model(
            sc.strokes
                .into_iter()
                .filter(|s| !s.path.trim().is_empty())
                .map(|s| {
                    let [x, y, w, h] = s.bounds();
                    Series { path: ss(s.path), color: col(s.color), width: s.width, x, y, w, h }
                })
                .collect(),
        ),
        dots: model(sc.dots.into_iter().map(|(x, y, size, c)| Dot { x, y, size, color: col(c) }).collect()),
        bars: model(sc.bars.into_iter().map(|(r, c)| Bar { x: r[0], y: r[1], w: r[2], h: r[3], color: col(c) }).collect()),
        labels: model(
            sc.labels
                .into_iter()
                .map(|l| ChartLabel { x: l.x, y: l.y, text: ss(l.text), halign: l.halign, valign: l.valign, color: col(l.color), strong: l.strong })
                .collect(),
        ),
        empty: sc.empty.is_some(),
        note: ss(sc.empty.unwrap_or_default()),
    }
}

fn open_folder(p: &Path) {
    let _ = std::fs::create_dir_all(p);
    let _ = std::process::Command::new("explorer").arg(p).spawn();
}

#[derive(Clone)]
enum Confirm {
    DeleteProgram(usize),
    DeleteTicked,
    /// something typed on the Program form would be lost: open this program (None: an empty form)
    Discard(Option<usize>),
}

/// What one row of the Program tree stands for.
#[derive(Clone)]
enum Node {
    Bu(String),
    Model(String, String),
    Station(usize),
}

/// What the live display shows: the last value the meter sent.
#[derive(Default)]
struct Shown {
    /// "": nothing yet
    text: String,
    value: f64,
    /// a record of the meter's memory, by number
    record: Option<u32>,
}

struct Pending {
    at: Instant,
    value: f64,
    decimals: u8,
}

pub struct State {
    ui: slint::Weak<App>,
    cfg: Settings,
    programs: Vec<Program>,
    history: Vec<Record>,
    unsaved: Vec<Record>,
    // live selection
    bu: String,
    model: String,
    station: String,
    sel: Option<usize>,
    /// the program the running cycle was built from: an edit saved on the Program tab replaces
    /// `programs[sel]` before `resolve` runs, so the cycle is compared with this copy
    cycle_prog: Option<Program>,
    cycle: Cycle,
    /// the readings on screen, one list for each screwdriver; kept so that only a cell that fills moves
    lanes: Vec<Rc<VecModel<CellData>>>,
    /// the screwdriver the value on the display belongs to. It stays when the cycle goes on to the
    /// next one: that value must not be measured by the next one's limits
    judged: usize,
    /// a finished cycle's result: the reason and its tone, and the small print under it. Before
    /// that the line is worked out from the cycle and the SN boxes (`headline`)
    status: (String, String),
    detail: String,
    lamp: String,
    // meter
    link: Option<Link>,
    demo_centre: meter::Centre,
    tx: mpsc::Sender<Event>,
    rx: mpsc::Receiver<Event>,
    link_tone: Tone,
    link_text: String,
    link_port: String,
    pending: Option<Pending>,
    stream_until: Option<Instant>,
    stream_warned: bool,
    mem_count: usize,
    mem_last: Option<Instant>,
    last_live: Option<(Instant, String)>,
    frames: u64,
    shown: Shown,
    /// the cycle at the right end of Live's chart: station and time
    trend_last: Option<(String, DateTime<Local>)>,
    /// the screwdriver whose chart was asked for by hand; the next counted reading and another
    /// station go back to the one being measured
    trend_pick: Option<usize>,
    // screens
    /// width and height of each chart, and the rem they were told with
    sizes: HashMap<String, (f32, f32, f32)>,
    raw: VecDeque<LineData>,
    raw_dirty: bool,
    raw_log: Option<(String, File)>,
    toast_until: Option<Instant>,
    ports: Vec<PortInfo>,
    a_keys: Vec<String>,
    /// Analyse's station search: its list is open, and what it lists
    a_open: bool,
    a_hits: Vec<String>,
    a_key: String,
    /// the screwdriver Analyse shows, counted from 0
    a_driver: usize,
    confirm: Option<Confirm>,
    last_facts: Instant,
    // the screwdrivers' SNs taken on Live, one for each screwdriver of the program ("": not yet);
    // all of them are required before readings count
    sns: Vec<String>,
    // Torque Meter tab: what the meter sent (newest first), the mode its lines show, link off by hand
    reads: VecDeque<ReadRow>,
    mode_seen: String,
    link_stopped: bool,
    // XML writer thread (a slow share never freezes the window)
    xml_tx: mpsc::Sender<xmlout::Msg>,
    xml_done: mpsc::Receiver<xmlout::Done>,
    xml_wait: VecDeque<XmlWait>,
    xml_next_id: u64,
    /// the last cycle's file did not reach the XML folder ("": it did)
    xml_trouble: String,
    /// the status line shows this XML job's cycle (0: something else)
    status_id: u64,
    // the open search list on Live: level and the values it shows
    search_level: i32,
    search_hits: Vec<String>,
    // Program tree
    ticked: HashSet<usize>,
    collapsed: HashSet<String>,
    tree_filter: String,
    tree_nodes: Vec<Node>,
    /// what the Program and Dummy XML forms remember
    prog_memo: prog_forms::Memo,
}

type Shared = Rc<RefCell<State>>;

/// Runs `f` on the state now, or right after the current borrow ends (a callback fired while
/// Rust was already updating the window).
fn with(s: &Shared, f: impl FnOnce(&mut State) + 'static) {
    match s.try_borrow_mut() {
        Ok(mut st) => f(&mut st),
        Err(_) => {
            let s2 = s.clone();
            Timer::single_shot(Duration::ZERO, move || with(&s2, f));
        }
    }
}

impl State {
    fn ui(&self) -> Option<App> {
        self.ui.upgrade()
    }

    fn program(&self) -> Option<&Program> {
        self.sel.and_then(|i| self.programs.get(i))
    }

    /// How many SN boxes Live shows: one for each screwdriver of the program, one with no program.
    fn sn_need(&self) -> usize {
        self.program().map(|p| p.screwdrivers() as usize).unwrap_or(1)
    }

    /// "the screwdriver SN" when there is one box, else "screwdriver SN 2" for the box at `i`.
    fn sn_name(&self, i: usize) -> String {
        if self.sn_need() == 1 { "the screwdriver SN".into() } else { format!("screwdriver SN {}", i + 1) }
    }

    /// The demo meter sends peaks around the torque of the screwdriver whose turn it is.
    fn aim_demo(&self) {
        let set = self.program().map(|p| convert(p.torque(self.cycle.driver()).set, p.unit, self.cfg.meter_unit));
        self.demo_centre.set(set.unwrap_or(8.0));
    }

    fn toast(&mut self, text: impl AsRef<str>, tone: &str) {
        if let Some(ui) = self.ui() {
            let st = ui.global::<Store>();
            st.set_toast(ss(text));
            st.set_toast_tone(ss(tone));
        }
        self.toast_until = Some(Instant::now() + Duration::from_millis(if tone == "ng" { 7000 } else { 4200 }));
    }

    /// A finished cycle's result (`detail`: the small print under it).
    fn set_status(&mut self, text: impl Into<String>, tone: &str, detail: impl Into<String>) {
        self.status_id = 0;
        self.status = (text.into(), tone.into());
        self.detail = detail.into();
        self.show_live();
    }

    // ------------------------------------------------------------------ meter link

    fn start_link(&mut self) {
        self.link = None; // stops and joins the old thread first
        if self.link_stopped {
            self.link_tone = Tone::Wait;
            self.link_text = "Disconnected · press Connect on the Torque Meter tab".into();
            self.show_link();
            return;
        }
        self.aim_demo();
        let cfg = LinkConfig {
            port: self.cfg.port.clone(),
            auto_find: self.cfg.auto_port,
            serial: self.cfg.port_serial.clone(),
            demo: self.cfg.demo,
            demo_centre: self.demo_centre.clone(),
        };
        self.link_tone = Tone::Wait;
        self.link_text = if self.cfg.demo { "Demo meter".into() } else { format!("Opening {}", self.cfg.port) };
        self.link = Some(Link::start(cfg, self.tx.clone()));
        self.show_link();
    }

    fn show_link(&self) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        st.set_link_text(ss(&self.link_text));
        st.set_link_short(ss(link_short(self.link_tone, &self.link_text, &self.link_port)));
        st.set_link_tone(ss(match self.link_tone {
            Tone::Ok => "ok",
            Tone::Wait => "wait",
            Tone::Bad => "bad",
            Tone::Demo => "demo",
        }));
    }

    fn tick(&mut self) {
        let mut n = 0;
        while let Ok(ev) = self.rx.try_recv() {
            self.on_event(ev);
            n += 1;
            if n > 3000 {
                break;
            }
        }
        let now = Instant::now();
        // a live peak is counted once no second line followed it within HOLD (C-mode guard)
        if let Some(p) = &self.pending {
            if now.duration_since(p.at) >= HOLD {
                let p = self.pending.take().unwrap();
                self.commit(p.value, p.decimals);
            }
        }
        if let Some(until) = self.stream_until {
            if now > until {
                self.stream_until = None;
                self.stream_warned = false;
                self.lcd_mode("PP");
                self.lcd_note("");
            }
        }
        if let Some(t) = self.mem_last {
            if now.duration_since(t) > Duration::from_millis(1200) {
                self.mem_last = None;
                let n = std::mem::take(&mut self.mem_count);
                if let Some(ui) = self.ui() {
                    ui.global::<Store>().set_lcd_mem(false);
                }
                self.toast(format!("Meter memory output: {} records received · not counted (only live readings fill the boxes)", n), "info");
                self.note_read(format!("{} records", n), "Memory", "x");
            }
        }
        if let Some(t) = self.toast_until {
            if now > t {
                self.toast_until = None;
                if let Some(ui) = self.ui() {
                    ui.global::<Store>().set_toast(ss(""));
                }
            }
        }
        if self.raw_dirty {
            self.show_raw();
        }
        while let Ok(d) = self.xml_done.try_recv() {
            self.on_xml_done(d);
        }
        // an SN typed without Enter changes what the operator has to do next
        if let Some(ui) = self.ui() {
            let (st, (stage, _, text, _)) = (ui.global::<Store>(), self.headline());
            if st.get_stage() != stage || st.get_status_text() != text {
                self.show_live();
            }
        }
        if self.last_facts.elapsed() > Duration::from_secs(1) {
            self.last_facts = now;
            // the shift and the day change by the clock
            self.show_note();
            self.show_today();
            self.show_meter_page();
            if !self.unsaved.is_empty() {
                self.retry_history();
            }
        }
    }

    fn lcd_mode(&self, mode: &str) {
        if let Some(ui) = self.ui() {
            ui.global::<Store>().set_lcd_mode(ss(mode));
        }
    }

    fn on_event(&mut self, ev: Event) {
        match ev {
            Event::State { tone, text, port, serial } => {
                self.link_tone = tone;
                self.link_text = text;
                self.link_port = port.clone();
                // remember the meter's USB serial so a new COM number is followed
                if let (Tone::Ok, Some(sn)) = (tone, serial) {
                    if self.cfg.port_serial != sn || self.cfg.port != port {
                        self.cfg.port_serial = sn;
                        self.cfg.port = port;
                        let _ = self.cfg.save();
                        self.show_meter_page();
                    }
                }
                self.show_link();
                self.show_meter_page();
            }
            Event::Line { wall, at, text, bytes } => self.on_line(wall, at, &text, &bytes),
        }
    }

    fn on_line(&mut self, wall: DateTime<Local>, at: Instant, text: &str, bytes: &[u8]) {
        self.frames += 1;
        let parsed = frame::parse(text);
        let (kind, tone) = match parsed {
            Some(f) if f.record.is_some() => ("memory", "info"),
            Some(_) if self.stream_until.is_some_and(|u| at <= u) => ("stream", "wait"),
            Some(_) => ("live", "ok"),
            None => ("unknown", "ng"),
        };
        self.log_raw(wall, kind, tone, text, bytes);
        let Some(f) = parsed else { return };
        if f.record.is_some() {
            self.mem_count += 1;
            self.mem_last = Some(at);
            if let Some(ui) = self.ui() {
                ui.global::<Store>().set_lcd_mem(true);
            }
            self.show_value(&f);
            return;
        }
        // the display shows every live line, as the meter does
        self.show_value(&f);
        let streaming = self.stream_until.is_some_and(|u| at <= u);
        let close = self.pending.as_ref().is_some_and(|p| at.duration_since(p.at) < HOLD);
        if streaming || close {
            // C mode: lines a few ms apart. None of them count.
            self.pending = None;
            self.stream_until = Some(at + STREAM_QUIET);
            self.lcd_mode("C");
            if !self.stream_warned {
                self.stream_warned = true;
                self.mode_seen = "C".into();
                self.note_read("values every few ms".to_string(), "C stream", "ng");
                self.show_meter_page();
                self.lcd_note("Not counted · set the meter from C to PP");
                self.toast("Meter in C (stream) mode · set it to PP", "wait");
            }
            return;
        }
        if let Some(p) = self.pending.take() {
            // the window was busy (share, dialog) past the hold time: that reading still counts
            self.commit(p.value, p.decimals);
        }
        self.pending = Some(Pending { at, value: f.value, decimals: f.decimals });
        // the reading counted just now may have been the last one of its screwdriver
        self.judged = self.cycle.driver();
        self.show_judged();
    }

    fn log_raw(&mut self, wall: DateTime<Local>, kind: &str, tone: &str, text: &str, bytes: &[u8]) {
        let shown = frame::show(text);
        let hex = frame::hex(bytes);
        // the raw log file (one per day in the data folder)
        let day = wall.format("%Y-%m-%d").to_string();
        if self.raw_log.as_ref().map(|(d, _)| d != &day).unwrap_or(true) {
            let dir = self.cfg.data().join("logs");
            let _ = std::fs::create_dir_all(&dir);
            self.raw_log = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join(format!("raw_{}.log", day)))
                .ok()
                .map(|f| (day, f));
        }
        if let Some((_, f)) = &mut self.raw_log {
            let _ = writeln!(f, "{}  {:<7} {}  | {}", wall.format("%Y-%m-%d %H:%M:%S%.3f"), kind, shown, hex);
        }
        let paused = self.ui().map(|u| u.global::<Store>().get_raw_paused()).unwrap_or(false);
        if paused {
            return;
        }
        self.raw.push_front(LineData {
            time: ss(wall.format("%H:%M:%S%.3f").to_string()),
            kind: ss(kind),
            text: ss(shown),
            hex: ss(hex),
            tone: ss(tone),
        });
        self.raw.truncate(RAW_KEEP);
        self.raw_dirty = true;
    }

    fn show_raw(&mut self) {
        self.raw_dirty = false;
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        if !screens::raw_on_screen(st.get_page().as_str(), st.get_m_raw()) {
            return;
        }
        st.set_raw(model(self.raw.iter().cloned().collect()));
        st.set_raw_note(ss(format!(
            "{} · {} lines since start · log: {}",
            meter::FRAMING,
            self.frames,
            self.cfg.data().join("logs").display()
        )));
    }

    // ------------------------------------------------------------------ the cycle

    /// A live peak the meter sent (in the meter's unit, signed).
    fn commit(&mut self, raw: f64, decimals: u8) {
        let shown = format!("{:.*}", decimals as usize, raw);
        self.last_live = Some((Instant::now(), format!("{} {}", shown, self.cfg.meter_unit.label())));
        if self.mode_seen != "PP" {
            self.mode_seen = "PP".into();
            self.show_meter_page();
        }
        let shown_unit = format!("{} {}", shown, self.cfg.meter_unit.label());
        let Some(v) = self.cfg.direction.accept(raw) else {
            self.note_read(shown_unit.clone(), if raw < 0.0 { "CCW" } else { "CW" }, "x");
            self.toast(format!("Reading {} ignored · {} · {}", shown, if raw < 0.0 { "CCW" } else { "CW" }, self.cfg.direction.label()), "info");
            return;
        };
        let Some(p) = self.program().cloned() else {
            self.note_read(shown_unit.clone(), "No program", "x");
            self.lamp.clear();
            self.lcd_note("Not counted · pick a station first");
            self.show_live();
            return;
        };
        // the SNs are what the boxes show: typed (Enter not needed) or scanned
        let boxes = self.sn_boxes();
        if self.cycle.running() {
            // another SN typed mid-cycle (no Enter): this reading is not counted for either SN
            if let Some(i) = sn::changed(&boxes, &self.sns) {
                let one = self.sns.len() == 1;
                self.note_read(shown_unit.clone(), "SN changed", "x");
                self.lcd_note(&if one { "Not counted · SN changed mid-cycle".to_string() } else { format!("Not counted · SN {} changed mid-cycle", i + 1) });
                self.toast(format!("{} · reading {} not counted", self.sn_changed_text(i, &sn::clean(&boxes[i])), shown), "ng");
                self.set_sn_text(i, &self.sns[i]);
                self.focus_sn(i);
                return;
            }
        } else {
            match sn::check(&boxes, self.sn_need()) {
                Ok(sns) => {
                    self.take_sns(sns, &boxes);
                    if self.cycle.done.is_some() {
                        self.cycle.reset();
                    }
                }
                Err(problem) => {
                    self.sn_missing(problem, &boxes, shown_unit);
                    return;
                }
            }
        }
        self.lcd_note("");
        self.show_sns();
        let v = in_unit(v, self.cfg.meter_unit, p.unit);
        let t = p.torque(self.cycle.driver());
        let out = self.cycle.push(v);
        self.trend_pick = None;
        self.note_read(shown_unit, "Counted", "c");
        self.lamp = if judge(v, t.low, t.max) { "ok".into() } else { "ng".into() };
        match out {
            Some(o) => self.finish(&p, o),
            None => self.show_live(),
        }
        self.show_charts_live();
    }

    /// A reading came while the SN boxes are not in order: it is not counted, and the box that
    /// needs a scan is told and gets the cursor, unless an SN is being typed in another box.
    fn sn_missing(&mut self, problem: Problem, boxes: &[String], shown_unit: String) {
        let one = self.sn_need() == 1;
        let (slot, tag, lcd, want) = match problem {
            Problem::Missing(i) => (i, "No SN", format!("scan {}", self.sn_name(i)), format!("scan {} first", self.sn_name(i))),
            Problem::TooLong(i) => (
                i,
                "SN too long",
                if one { "SN too long".to_string() } else { format!("SN {} is too long", i + 1) },
                format!("{} is longer than {} characters · scan it again", self.sn_name(i), sn::MAX_LEN),
            ),
            Problem::Duplicate(a, b) => (b, "SN twice", format!("SN {} and {} are the same", a + 1, b + 1), format!("SN {} is in box {} and box {} · scan the other screwdriver", sn::clean(&boxes[b]), a + 1, b + 1)),
        };
        // an SN stays taken only while its box still shows it
        for (taken, shows) in self.sns.iter_mut().zip(boxes) {
            if *taken != sn::clean(shows) {
                taken.clear();
            }
        }
        self.note_read(shown_unit, tag, "x");
        self.lcd_note(&format!("Not counted · {}", lcd));
        // a finished cycle keeps its verdict and reason on screen; only the toast tells
        if self.cycle.done.is_none() {
            self.lamp.clear();
        }
        if self.ui().map(|u| u.global::<Store>().get_page() == "live").unwrap_or(false) {
            let mut want = want.chars();
            let mut want: String = want.next().into_iter().flat_map(char::to_uppercase).chain(want).collect();
            let cursor = self.ui().and_then(|u| usize::try_from(u.global::<Store>().get_sn_cursor()).ok());
            if sn::may_jump(boxes, &self.sns, cursor, slot) {
                self.focus_sn(slot);
            } else if matches!(problem, Problem::Missing(_)) {
                // the cursor stays with the SN typed but not taken yet
                want = format!("Press Enter, then scan SN {}", slot + 1);
            } else {
                want.push_str(&format!(" · press Enter, then scan SN {} again", slot + 1));
            }
            self.toast(format!("{} · this reading was not counted", want), "wait");
        }
        self.show_sns();
        self.show_live();
    }

    /// Why an SN typed in box `i` of a half done cycle is refused.
    fn sn_changed_text(&self, i: usize, typed: &str) -> String {
        let at = if self.sns.len() == 1 { String::new() } else { format!(" in box {}", i + 1) };
        format!("SN {}{} · finish or reset the cycle of {} first", typed, at, sn::join(&self.sns))
    }

    fn finish(&mut self, p: &Program, mut o: Outcome) {
        let (sh, sd) = self.cfg.shift.at(o.time);
        o.shift = sh;
        o.shift_date = sd;
        if let Some(done) = self.cycle.done.as_mut() {
            done.shift = o.shift.clone();
            done.shift_date = o.shift_date.clone();
        }
        self.lamp = if o.ok { "ok".into() } else { "ng".into() };
        let mut xml_name = String::new();
        let tone = if o.ok { "ok" } else { "ng" };
        let text = if o.ok { ok_text(&o) } else { ng_reason(&o) };
        let mut detail = format!("Shift {}", o.shift);
        let write = self.cfg.xml_enabled && (o.ok || !self.cfg.xml_ok_only);
        let mut job = None;
        if write {
            // written by the XML thread: a slow or missing share never freezes the window
            self.xml_next_id += 1;
            let id = self.xml_next_id;
            job = Some(xmlout::Job {
                id,
                dir: self.cfg.xml(),
                unsent: self.cfg.data().join("XMLFiles_unsent"),
                name: xmlout::station_file(p),
                fields: xmlout::fields(p, &o, &self.cfg.device, &self.sns),
            });
            xml_name = "saving".into();
        } else if !self.cfg.xml_enabled {
            detail.push_str(" · XML is off");
        } else {
            detail.push_str(" · no XML for an NG cycle");
        }
        let first = o.checks[0].clone();
        let rec = Record {
            time: o.time,
            bu: p.bu.clone(),
            model: p.model.clone(),
            station: p.station.clone(),
            unit: p.unit,
            set: p.set,
            max: p.max,
            low: p.low,
            count: p.count,
            values: first.values,
            ave: first.ave,
            more: o.checks[1..].to_vec(),
            ok: o.ok,
            xml: xml_name,
            sns: self.sns.clone(),
            shift: o.shift.clone(),
            shift_date: o.shift_date.clone(),
            jig: p.jig.clone(),
            drivers: p.screwdrivers(),
        };
        // the part is done: its SNs are cleared and the boxes are ready for the next scans
        let done = sn::join(&self.sns);
        self.clear_sns();
        if let Some(job) = job {
            let id = job.id;
            if self.xml_tx.send(xmlout::Msg::Write(job)).is_ok() {
                // the history row waits for the XML outcome (its XML column says where it went)
                self.set_status(format!("{}. {}", text, self.next_sn_text()), tone, format!("{} · saving the XML… · SN {}", detail, done));
                self.xml_wait.push_back(XmlWait { id, rec, text, detail, ok: o.ok, sn: done });
                self.status_id = id;
                return;
            }
            let mut rec = rec;
            rec.xml = "NOT SAVED (XML writer stopped)".into();
            self.xml_trouble = "XML not saved".into();
            self.save_history(rec);
            self.set_status(xml_lost_text(o.ok, false), "ng", format!("{} · XML writer stopped, start the app again · SN {}", detail, done));
        } else {
            self.save_history(rec);
            self.set_status(format!("{}. {}", text, self.next_sn_text()), tone, format!("{} · SN {}", detail, done));
        }
        self.show_analyse();
    }

    fn save_history(&mut self, rec: Record) {
        if let Err(e) = history::append(&self.cfg.data(), &rec) {
            self.unsaved.push(rec.clone());
            self.toast(format!("History file busy ({}) · will retry", e), "wait");
        }
        history::insert(&mut self.history, rec);
    }

    /// The XML thread finished a cycle's file (or kept it on this PC), or re-sent kept entries.
    fn on_xml_done(&mut self, d: xmlout::Done) {
        // (id, the history's XML column, what the small print says, kept on this PC when it failed)
        let (id, xml_name, extra, failed) = match d {
            xmlout::Done::Resent(n) => {
                self.toast(format!("XML folder back · {} result(s) kept on this PC were added", n), "ok");
                self.check_unsent();
                return;
            }
            xmlout::Done::Saved { id, path, resent } => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if resent > 0 {
                    self.toast(format!("XML folder back · {} result(s) kept on this PC went first", resent), "ok");
                }
                (id, name.clone(), format!("XML saved: {}", name), None)
            }
            xmlout::Done::Kept { id, error, kept } => {
                self.toast(format!("XML not saved to {} · {}", self.cfg.xml_dir, error), "ng");
                (id, format!("NOT SAVED ({})", error), error, Some(kept.is_some()))
            }
        };
        self.check_unsent();
        if failed == Some(false) {
            self.xml_trouble = "XML not saved".into();
        }
        let Some(pos) = self.xml_wait.iter().position(|w| w.id == id) else { return };
        let Some(w) = self.xml_wait.remove(pos) else { return };
        let mut rec = w.rec;
        rec.xml = xml_name;
        self.save_history(rec);
        if self.status_id == id {
            let detail = format!("{} · {} · SN {}", w.detail, extra, w.sn);
            match failed {
                Some(kept) => self.set_status(xml_lost_text(w.ok, kept), "ng", detail),
                None => self.set_status(format!("{}. {}", w.text, self.next_sn_text()), if w.ok { "ok" } else { "ng" }, detail),
            }
        } else {
            self.show_live();
        }
        self.show_charts_live();
        self.show_analyse();
    }

    /// Do results wait on this PC for the XML folder?
    fn check_unsent(&mut self) {
        let waiting = xmlout::any_waiting(&self.cfg.data().join("XMLFiles_unsent"));
        self.xml_trouble = if waiting { "XML waits on this PC".into() } else { String::new() };
    }

    /// Settings saved / start-up: what waits on this PC is offered to the XML folder at once.
    fn xml_retry(&self) {
        let _ = self.xml_tx.send(xmlout::Msg::Retry { dir: self.cfg.xml(), unsent: self.cfg.data().join("XMLFiles_unsent") });
    }

    /// Closing: cycles still being written get their history rows (up to 10 s for a slow share).
    fn finish_xml_at_exit(&mut self) {
        let until = Instant::now() + Duration::from_secs(10);
        while !self.xml_wait.is_empty() {
            let left = until.saturating_duration_since(Instant::now());
            match self.xml_done.recv_timeout(left) {
                Ok(d) => self.on_xml_done(d),
                Err(_) => break,
            }
        }
        // the share never answered: the rows are still kept, marked as such
        for w in std::mem::take(&mut self.xml_wait) {
            let mut rec = w.rec;
            rec.xml = "NOT CONFIRMED (closed while saving)".into();
            self.save_history(rec);
        }
        // the history file is still open in another program: its rows are kept beside it
        for r in std::mem::take(&mut self.unsaved) {
            let _ = history::append(&self.cfg.data(), &r).or_else(|_| history::append_beside(&self.cfg.data(), &r));
        }
    }

    /// What the SN boxes on screen hold now (only the boxes the program uses).
    fn sn_boxes(&self) -> Vec<String> {
        let Some(ui) = self.ui() else { return self.sns.clone() };
        let st = ui.global::<Store>();
        let all = [st.get_sn_text_1(), st.get_sn_text_2(), st.get_sn_text_3(), st.get_sn_text_4()];
        all.iter().take(self.sn_need()).map(|t| t.to_string()).collect()
    }

    fn set_sn_text(&self, i: usize, text: &str) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        match i {
            0 => st.set_sn_text_1(ss(text)),
            1 => st.set_sn_text_2(ss(text)),
            2 => st.set_sn_text_3(ss(text)),
            _ => st.set_sn_text_4(ss(text)),
        }
    }

    /// The number of boxes and the SN taken for each ("": none); a box says TAKEN while it shows that SN.
    fn show_sns(&self) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        let taken = |i: usize| ss(self.sns.get(i).map(String::as_str).unwrap_or(""));
        st.set_sn_count(self.sns.len() as i32);
        st.set_sn_taken_1(taken(0));
        st.set_sn_taken_2(taken(1));
        st.set_sn_taken_3(taken(2));
        st.set_sn_taken_4(taken(3));
    }

    /// All SNs are in: each box shows its SN as it is kept (typed without Enter it may have spaces).
    fn take_sns(&mut self, sns: Vec<String>, boxes: &[String]) {
        for (i, (sn, shows)) in sns.iter().zip(boxes).enumerate() {
            if sn != shows {
                self.set_sn_text(i, sn);
            }
        }
        self.sns = sns;
    }

    /// The end of a finished cycle's status line.
    fn next_sn_text(&self) -> String {
        match self.sn_need() {
            1 => "Scan the next SN".into(),
            n => format!("Scan the next {} SNs", n),
        }
    }

    /// Empties every box for the next part, cursor in the first.
    fn clear_sns(&mut self) {
        self.sns = vec![String::new(); self.sn_need()];
        for i in 0..programs::MAX_DRIVERS as usize {
            self.set_sn_text(i, "");
        }
        self.show_sns();
        self.focus_sn(0);
    }

    /// The boxes follow the program: one that disappears is emptied, so an SN nobody sees is never
    /// used; the others keep their text.
    fn fit_sns(&mut self) {
        let need = self.sn_need();
        self.sns.resize(need, String::new());
        for i in need..programs::MAX_DRIVERS as usize {
            self.set_sn_text(i, "");
        }
        self.show_sns();
    }

    /// Puts the cursor in SN box `i`, never while a dialog is open or another screen is shown.
    fn focus_sn(&self, i: usize) {
        if let Some(ui) = self.ui() {
            let st = ui.global::<Store>();
            if st.get_page() != "live" || st.get_login_open() || st.get_confirm_open() || st.get_copy_open() || st.get_search_level() >= 0 {
                return;
            }
            st.set_sn_focus_slot(i as i32);
            st.set_sn_focus(st.get_sn_focus() + 1);
        }
    }

    /// A scanned (or typed + Enter) SN in box `slot`. A different SN while a cycle is half done is
    /// refused. Only this box is written: what is typed in the others stays.
    fn sn_entered(&mut self, slot: i32, text: &str) {
        let (i, need) = (slot.max(0) as usize, self.sn_need());
        if i >= need {
            return;
        }
        let mut boxes = self.sn_boxes();
        boxes[i] = text.to_string();
        let running = self.cycle.running();
        let code = match sn::enter(&boxes, need, i, running.then_some(self.sns.as_slice())) {
            Entry::Empty => return,
            Entry::TooLong => {
                self.toast(format!("Screwdriver SN longer than {} characters · not taken", sn::MAX_LEN), "ng");
                self.set_sn_text(i, &self.sns[i]);
                self.focus_sn(i);
                return;
            }
            Entry::Changed => {
                self.toast(self.sn_changed_text(i, &sn::clean(text)), "ng");
                self.set_sn_text(i, &self.sns[i]);
                self.focus_sn(i);
                return;
            }
            Entry::Duplicate(j) => {
                self.toast(format!("SN {} is already in box {} · scan the other screwdriver", sn::clean(text), j + 1), "ng");
                self.sns[i].clear();
                self.set_sn_text(i, "");
                self.show_sns();
                self.focus_sn(i);
                self.show_live();
                return;
            }
            Entry::Taken(code) => code,
        };
        if self.cycle.done.is_some() {
            self.cycle.reset();
            self.lamp.clear();
        }
        self.set_sn_text(i, &code);
        boxes[i] = code.clone();
        self.sns[i] = code;
        self.lcd_note("");
        // the next box to scan, or one that is not in order; the last one in: those typed without
        // Enter are taken with it
        let focus = if running {
            i
        } else {
            match sn::check(&boxes, need) {
                Ok(sns) => {
                    self.take_sns(sns, &boxes);
                    i
                }
                Err(Problem::Missing(j) | Problem::TooLong(j) | Problem::Duplicate(_, j)) => j,
            }
        };
        self.show_sns();
        self.focus_sn(focus);
        self.show_live();
        self.show_charts_live();
    }

    fn retry_history(&mut self) {
        let data = self.cfg.data();
        let mut left = Vec::new();
        for r in std::mem::take(&mut self.unsaved) {
            if history::append(&data, &r).is_err() {
                left.push(r);
            }
        }
        if left.is_empty() {
            self.toast("History saved", "ok");
        }
        self.unsaved = left;
    }

    fn reset_cycle(&mut self) {
        self.cycle.reset();
        self.lamp.clear();
        self.lcd_note("");
        self.show_live();
        self.show_charts_live();
    }

    fn undo_box(&mut self) {
        if self.cycle.undo() {
            self.lamp.clear();
            self.show_live();
        } else if self.cycle.done.is_some() {
            self.toast("A finished cycle cannot be undone · Reset cycle starts again", "wait");
        }
    }

    // ------------------------------------------------------------------ selection

    fn lists(&self) -> (Vec<String>, Vec<String>, Vec<String>) {
        let eq = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());
        let bus = programs::distinct(self.programs.iter().map(|p| p.bu.as_str()));
        let models = programs::distinct(self.programs.iter().filter(|p| eq(&p.bu, &self.bu)).map(|p| p.model.as_str()));
        let stations = programs::distinct(
            self.programs.iter().filter(|p| eq(&p.bu, &self.bu) && eq(&p.model, &self.model)).map(|p| p.station.as_str()),
        );
        (bus, models, stations)
    }

    /// Re-resolves the program after a pick or a program change; one-choice lists pick themselves.
    fn resolve(&mut self, user: bool) {
        let bus = self.lists().0;
        if !bus.iter().any(|b| b.eq_ignore_ascii_case(&self.bu)) {
            self.bu.clear();
        }
        if self.bu.is_empty() && bus.len() == 1 {
            self.bu = bus[0].clone();
        }
        let models = self.lists().1;
        if !models.iter().any(|m| m.eq_ignore_ascii_case(&self.model)) {
            self.model.clear();
        }
        if self.model.is_empty() && models.len() == 1 {
            self.model = models[0].clone();
        }
        let stations = self.lists().2;
        if !stations.iter().any(|s| s.eq_ignore_ascii_case(&self.station)) {
            self.station.clear();
        }
        if self.station.is_empty() && stations.len() == 1 {
            self.station = stations[0].clone();
        }
        let eq = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());
        let new_sel = self
            .programs
            .iter()
            .position(|p| eq(&p.bu, &self.bu) && eq(&p.model, &self.model) && eq(&p.station, &self.station));
        let old = self.cycle_prog.clone();
        self.sel = new_sel;
        let new = self.program().cloned();
        self.fit_sns();
        let changed = match (&old, &new) {
            (Some(a), Some(b)) => a != b,
            (None, None) => false,
            _ => true,
        };
        if changed {
            let had = self.cycle.running();
            self.cycle_prog = new.clone();
            self.cycle = Cycle::new(new.as_ref().map_or(1, |p| p.count as usize), new.as_ref().map(Program::torques).unwrap_or_default());
            self.judged = 0;
            self.trend_pick = None;
            self.lamp.clear();
            // a reading still held back was made for the station before this one
            if let Some(held) = self.pending.take() {
                self.note_read(format!("{:.*} {}", held.decimals as usize, held.value, self.cfg.meter_unit.label()), "Station changed", "x");
                self.lcd_note("Not counted · the station changed");
            } else {
                // it may name a box that is gone
                self.lcd_note("");
            }
            if had {
                self.toast("Program changed · the unfinished cycle was cleared", "wait");
            }
            if self.cfg.demo && user {
                self.start_link();
            }
        }
        if user {
            self.cfg.last_bu = self.bu.clone();
            self.cfg.last_model = self.model.clone();
            self.cfg.last_station = self.station.clone();
            let _ = self.cfg.save();
        }
        self.show_selection();
        self.show_live();
        self.show_charts_live();
        if let Some(p) = &new {
            let key = p.title();
            if self.a_key != key {
                self.a_key = key;
                self.show_analyse();
            }
        }
    }

    fn pick_value(&mut self, level: i32, value: String) {
        match level {
            0 => {
                if !value.eq_ignore_ascii_case(&self.bu) {
                    self.bu = value;
                    self.model.clear();
                    self.station.clear();
                }
            }
            1 => {
                if !value.eq_ignore_ascii_case(&self.model) {
                    self.model = value;
                    self.station.clear();
                }
            }
            _ => self.station = value,
        }
        self.resolve(true);
        // the station is picked: the next scan goes to the first SN box still empty
        if self.program().is_some() {
            if let Some(i) = sn::next_empty(&self.sn_boxes(), self.sn_need()) {
                self.focus_sn(i);
            }
        }
    }

    fn show_selection(&self) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        st.set_bu_text(ss(&self.bu));
        st.set_model_text(ss(&self.model));
        st.set_station_text(ss(&self.station));
    }

    /// Opens (or narrows) the list under a picker: every word typed must be in the value.
    fn search(&mut self, level: i32, text: &str) {
        let (bus, models, stations) = self.lists();
        let all = match level {
            0 => bus,
            1 => models,
            _ => stations,
        };
        // the box still shows the current value when it was just opened: list everything
        let current = match level {
            0 => &self.bu,
            1 => &self.model,
            _ => &self.station,
        };
        let filter = if text.eq_ignore_ascii_case(current) { "" } else { text };
        self.search_hits = all.into_iter().filter(|v| programs::hit(v, filter)).collect();
        self.search_level = level;
        let note = match level {
            1 if self.bu.is_empty() => "Pick a BU first",
            2 if self.model.is_empty() => "Pick a Model first",
            _ if self.programs.is_empty() => "No programs yet · add them in the Program tab",
            _ => "No match",
        };
        if let Some(ui) = self.ui() {
            let st = ui.global::<Store>();
            st.set_search_items(model(self.search_hits.iter().map(ss).collect()));
            st.set_search_note(ss(note));
            st.set_search_level(level);
        }
    }

    fn search_pick(&mut self, level: i32, i: i32) {
        let Some(v) = self.search_hits.get(i.max(0) as usize).cloned() else { return };
        self.search_close();
        self.pick_value(level, v);
    }

    fn search_accept(&mut self, level: i32) {
        if self.search_level == level && !self.search_hits.is_empty() {
            self.search_pick(level, 0);
        } else {
            self.search_close();
        }
    }

    fn search_close(&mut self) {
        self.search_level = -1;
        self.search_hits.clear();
        if let Some(ui) = self.ui() {
            ui.global::<Store>().set_search_level(-1);
        }
        self.show_selection();
    }

    // ------------------------------------------------------------------ Live screen

    /// The big word on Live with its colour, and what the operator reads beside it with its tone.
    fn headline(&self) -> (String, &'static str, String, String) {
        if let Some(o) = &self.cycle.done {
            let (word, tone) = if o.ok { ("OK", "ok") } else { ("NG", "ng") };
            return (word.into(), tone, self.status.0.clone(), self.status.1.clone());
        }
        let Some(p) = self.program() else {
            return ("Pick a station".into(), "wait", "Select BU, Model and Station".into(), String::new());
        };
        let boxes = self.sn_boxes();
        let one = boxes.len() == 1;
        if self.cycle.values.is_empty() {
            let scan = match sn::check(&boxes, self.sn_need()) {
                Ok(_) => {
                    let text = if one { "Ready for the 1st reading" } else { "Ready for screwdriver 1" };
                    return (format!("0 of {}", p.count), "run", text.into(), String::new());
                }
                Err(Problem::Missing(_)) if one => "Scan the screwdriver SN".to_string(),
                Err(Problem::Missing(_)) if boxes.iter().all(|b| sn::clean(b).is_empty()) => format!("Scan the {} screwdriver SNs", boxes.len()),
                Err(Problem::Missing(i)) => format!("Now scan screwdriver SN {}", i + 1),
                Err(Problem::TooLong(_)) if one => format!("The SN is longer than {} characters. Scan it again", sn::MAX_LEN),
                Err(Problem::TooLong(i)) => format!("SN {} is longer than {} characters. Scan it again", i + 1, sn::MAX_LEN),
                Err(Problem::Duplicate(a, b)) => format!("SN {} and SN {} are the same. Scan the other screwdriver", a + 1, b + 1),
            };
            return ("Scan".into(), "wait", scan, String::new());
        }
        let d = self.cycle.driver();
        let n = self.cycle.of(d).len();
        let left = (p.count as usize).saturating_sub(n);
        let to_go = format!("{} more to go", left);
        let text = match d.checked_sub(1).and_then(|before| self.cycle.check(before)) {
            _ if one => to_go,
            // the last one is just done: its result, and which one to take now
            Some(c) if n == 0 => format!("Screwdriver {} is {}. Now screwdriver {}", d, if c.ok() { "OK" } else { "NG" }, d + 1),
            _ => format!("Screwdriver {}:\n{}", d + 1, to_go),
        };
        (format!("{} of {}", n, p.count), "run", text, String::new())
    }

    fn show_live(&mut self) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        self.show_lanes(&st);
        self.aim_demo();
        let p = self.program();
        st.set_jig_set(p.is_some_and(|p| !p.jig.is_empty()));
        st.set_jig_text(ss(match p {
            Some(p) if !p.jig.is_empty() => p.jig.as_str(),
            Some(_) => "not set",
            None => "—",
        }));
        let (stage, stage_tone, text, tone) = self.headline();
        st.set_stage(ss(stage));
        st.set_stage_tone(ss(stage_tone));
        st.set_status_text(ss(text));
        st.set_status_tone(ss(tone));
        let (n, all) = (self.cycle.values.len(), p.map_or(0, |p| p.count as usize * p.screwdrivers() as usize));
        st.set_cycle_count(ss(if all > 0 { format!("{} of {} reading{}", n, all, if all == 1 { "" } else { "s" }) } else { String::new() }));
        self.show_note();
        st.set_can_undo(self.cycle.running());
        st.set_can_reset(!self.cycle.values.is_empty());
        st.set_lamp(ss(&self.lamp));
        self.show_judged();
        self.show_today();
    }

    /// One lane for each screwdriver: its limits, its readings, its average and its own result.
    fn show_lanes(&mut self, st: &Store) {
        let p = self.program().cloned();
        let (count, need) = (p.as_ref().map_or(5, |p| p.count as usize), self.sn_need());
        let now = (p.is_some() && self.cycle.done.is_none()).then(|| self.cycle.driver());
        let fits = self.lanes.len() == need && self.lanes.iter().all(|l| l.row_count() == count);
        if !fits {
            self.lanes = (0..need).map(|_| Rc::new(VecModel::from(vec![CellData::default(); count]))).collect();
        }
        let mut rows = Vec::new();
        for (d, cells) in self.lanes.iter().enumerate() {
            let t = p.as_ref().map(|p| p.torque(d));
            let values = self.cycle.of(d);
            for i in 0..count {
                let v = values.get(i).copied();
                let side = v.zip(t).map_or("", |(v, t)| side(v, &t));
                let cell = CellData {
                    title: ss(ORDINAL[i.min(4)]),
                    value: ss(v.map(xmlout::num).unwrap_or_else(|| "–".into())),
                    sub: ss(side),
                    tone: ss(if v.is_none() { "" } else if side.is_empty() { "ok" } else { "ng" }),
                    next: now == Some(d) && i == values.len(),
                };
                // changed in place: a cell that fills moves only when it stays the same cell
                if cells.row_data(i).as_ref() != Some(&cell) {
                    cells.set_row_data(i, cell);
                }
            }
            rows.push(LaneData {
                name: ss(format!("Screwdriver {}", d + 1)),
                set: ss(t.map(|t| xmlout::num(t.set)).unwrap_or_default()),
                limits: ss(t.map(|t| format!("{} to {}", xmlout::num(t.low), xmlout::num(t.max))).unwrap_or_default()),
                cells: ModelRc::from(cells.clone()),
                average: ss(if values.is_empty() { "–".into() } else { xmlout::num(mean2(values)) }),
                tone: ss(match self.cycle.check(d) {
                    Some(c) if c.ok() => "ok",
                    Some(_) => "ng",
                    None => "",
                }),
                now: now == Some(d),
            });
        }
        let shown = st.get_lanes();
        if fits && shown.row_count() == rows.len() {
            for (i, r) in rows.into_iter().enumerate() {
                if shown.row_data(i).as_ref() != Some(&r) {
                    shown.set_row_data(i, r);
                }
            }
        } else {
            st.set_lanes(model(rows));
        }
    }

    /// The meter's value on the live display.
    fn show_value(&mut self, f: &frame::Frame) {
        self.judged = self.cycle.driver();
        self.shown = Shown { text: format!("{:.*}", f.decimals as usize, f.value), value: f.value, record: f.record };
        if let Some(ui) = self.ui() {
            let st = ui.global::<Store>();
            st.set_lcd_decimals(f.decimals as i32);
            st.set_lcd(ss(&self.shown.text));
            st.set_lcd_value(f.value as f32);
            st.set_lcd_seg(ss(seg_text(&self.shown.text)));
            st.set_lcd_record(ss(f.record.map(|r| format!("{:03}", r)).unwrap_or_default()));
        }
        self.show_judged();
    }

    /// The live value against the program: inside or outside, in the program's unit, its place on
    /// the bar. Nothing is said about a direction that is not used, zero, or a memory record.
    fn show_judged(&self) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        let from = self.cfg.meter_unit;
        st.set_lcd_unit(from.meter_slot());
        st.set_lcd_unit_text(ss(from.label()));
        let p = self.program();
        st.set_bar_on(p.is_some());
        let Some(p) = p else {
            st.set_live_of(ss(""));
            st.set_live_word(ss(""));
            st.set_live_tone(ss(""));
            st.set_live_other(ss(""));
            return;
        };
        let l = p.torque(self.judged);
        st.set_live_of(ss(if p.screwdrivers() > 1 { format!("Screwdriver {}", self.judged + 1) } else { String::new() }));
        st.set_bar_low(ss(xmlout::num(l.low)));
        st.set_bar_set(ss(xmlout::num(l.set)));
        st.set_bar_hi(ss(xmlout::num(l.max)));
        // Low at a quarter of the bar, Hi at three quarters
        let at = |v: f64| if l.max > l.low { (0.25 + 0.5 * (v - l.low) / (l.max - l.low)).clamp(0.0, 1.0) as f32 } else { 0.5 };
        st.set_bar_set_at(at(l.set));
        let v = if self.shown.record.is_some() || self.shown.text.is_empty() { None } else { self.cfg.direction.accept(self.shown.value) };
        let v = v.map(|v| in_unit(v, from, p.unit));
        st.set_live_at(v.map_or(0.0, at));
        let (word, tone) = match v.map(|v| side(v, &l)) {
            None => ("", ""),
            Some("above Hi") => ("Above Hi", "ng"),
            Some("below Low") => ("Below Low", "ng"),
            Some(_) => ("Inside limits", "ok"),
        };
        st.set_live_word(ss(word));
        st.set_live_tone(ss(tone));
        // another unit: what is judged and kept
        st.set_live_other(ss(match v {
            _ if p.unit == from => String::new(),
            Some(v) => format!("= {} {}", xmlout::num(v), p.unit.label()),
            None => format!("limits in {}", p.unit.label()),
        }));
    }

    /// The small print: what became of the finished cycle; and the clock with the shift the next one
    /// will count in.
    fn show_note(&self) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        st.set_status_detail(ss(if self.cycle.done.is_some() { self.detail.as_str() } else { "" }));
        let now = Local::now();
        st.set_clock_date(ss(now.format("%-d %b %Y").to_string()));
        st.set_clock_time(ss(now.format("%H:%M").to_string()));
        st.set_shift_now(ss(self.cfg.shift.at(now).0));
        st.set_shift_by_hand(self.cfg.shift.manual);
    }

    /// Today's cycles of this program, and the XML files when something is wrong.
    fn show_today(&self) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        let now = Local::now();
        let key = self.program().map(|p| p.title());
        let (mut ok, mut ng) = (0, 0);
        for r in self.history.iter().filter(|r| r.time.date_naive() == now.date_naive() && Some(r.key()) == key) {
            if r.ok { ok += 1 } else { ng += 1 }
        }
        st.set_today_ok(ss(ok.to_string()));
        st.set_today_ng(ss(ng.to_string()));
        st.set_xml_note(ss(if self.cfg.xml_enabled { self.xml_trouble.as_str() } else { "XML is off" }));
    }

    fn size(&self, id: &str) -> (f32, f32) {
        self.sizes.get(id).map(|s| (s.0, s.1)).unwrap_or((0.0, 0.0))
    }

    fn program_records(&self, key: &str) -> Vec<&Record> {
        self.history.iter().filter(|r| r.key() == key).collect()
    }

    fn show_charts_live(&mut self) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        if st.get_page() != "live" {
            return;
        }
        let p = self.program();
        let last = p.map(|p| history::last_of(&self.history, &p.title(), LIVE_CYCLES)).unwrap_or_default();
        let newest = last.last().map(|r| (r.key(), r.time));
        // the size chart.slint draws the labels in
        let font = ui.global::<Theme>().get_t_chart();
        let note = if p.is_some() { "No finished cycles yet" } else { "Pick a station to see its last cycles" };
        let need = self.sn_need();
        let (w, h) = self.size("trend");
        // one chart for each screwdriver: they have their own torque. The page shows one of them
        let trends: Vec<TrendData> = (0..need)
            .map(|d| {
                let own: Vec<(&Record, Check)> = last.iter().filter_map(|r| r.check(d).map(|c| (*r, c))).collect();
                // an older cycle may be in another unit than the program has now
                let aves: Vec<f64> = own.iter().map(|(r, c)| p.map_or(c.ave, |p| in_unit(c.ave, r.unit, p.unit))).collect();
                let oks: Vec<bool> = own.iter().map(|(r, c)| check_ok(r, c)).collect();
                let times: Vec<DateTime<Local>> = own.iter().map(|(r, _)| r.time).collect();
                let sc = charts::live(w, h, font, &aves, &oks, &times, p.map(|p| limits(p.torque(d))), note);
                TrendData {
                    title: ss(if need > 1 { format!("Screwdriver {}", d + 1) } else { String::new() }),
                    step: sc.step,
                    base: to_chart(sc.base),
                    run: to_chart(sc.run),
                }
            })
            .collect();
        let shown = st.get_trends();
        if shown.row_count() == trends.len() {
            for (i, t) in trends.into_iter().enumerate() {
                shown.set_row_data(i, t);
            }
        } else {
            st.set_trends(model(trends));
        }
        let tabs = if need > 1 { need } else { 0 };
        if st.get_trend_tabs().row_count() != tabs {
            st.set_trend_tabs(model((1..=tabs).map(|i| SegItem { text: ss(format!("Screwdriver {}", i)) }).collect()));
        }
        self.show_trend_driver();
        st.set_trend_any(!last.is_empty());
        // one more cycle of the same station: the chart steps to the left
        if matches!((&self.trend_last, &newest), (Some(a), Some(b)) if a.0 == b.0 && a.1 != b.1) {
            st.set_trend_added(st.get_trend_added() + 1);
        }
        self.trend_last = newest;
    }

    /// Which screwdriver's chart shows: the one picked by hand, else the one the last value is of.
    fn show_trend_driver(&self) {
        let Some(ui) = self.ui() else { return };
        ui.global::<Store>().set_trend_driver(self.trend_pick.unwrap_or(self.judged).min(self.sn_need() - 1) as i32);
    }

    fn trend_pick(&mut self, i: i32) {
        self.trend_pick = Some(i.max(0) as usize);
        self.show_trend_driver();
    }

    // ------------------------------------------------------------------ Analyse

    fn show_analyse(&mut self) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        let keys = screens::stations(self.programs.iter().map(|p| p.title()), self.history.iter().map(|r| r.key()));
        if !keys.contains(&self.a_key) {
            self.a_key = self.history.last().map(|r| r.key()).or_else(|| keys.first().cloned()).unwrap_or_default();
        }
        self.a_keys = keys;
        // a cycle that finishes meanwhile must not write over what is being typed
        if !self.a_open {
            st.set_a_text(ss(&self.a_key));
        }
        if st.get_page() != "analyse" {
            return;
        }
        let recs = self.program_records(&self.a_key);
        let prog = self.programs.iter().find(|p| p.title() == self.a_key);
        // as many as the program has now, or its cycles had
        let drivers = prog.map_or(1, |p| p.screwdrivers() as usize).max(recs.iter().map(|r| 1 + r.more.len()).max().unwrap_or(1));
        let d = self.a_driver.min(drivers - 1);
        st.set_a_drivers(model(if drivers > 1 { (1..=drivers).map(|i| SegItem { text: ss(format!("Screwdriver {}", i)) }).collect() } else { Vec::new() }));
        st.set_a_driver(d as i32);
        let recs: Vec<(&Record, Check)> = recs.into_iter().filter_map(|r| r.check(d).map(|c| (r, c))).collect();
        let lim = prog.map(|p| p.torque(d)).or_else(|| recs.last().map(|(_, c)| c.torque)).map(limits);
        let unit = prog.map(|p| p.unit).or(recs.last().map(|(r, _)| r.unit));
        let in_unit: Vec<(Vec<f64>, f64)> = recs.iter().map(|(r, c)| screens::in_unit(c, r.unit, unit.unwrap_or(r.unit))).collect();
        let readings: Vec<f64> = in_unit.iter().flat_map(|(v, _)| v.iter().copied()).collect();
        let aves: Vec<f64> = in_unit.iter().map(|(_, ave)| *ave).collect();
        let ok = recs.iter().filter(|(r, c)| check_ok(r, c)).count();
        let ng = recs.len() - ok;
        let s = charts::stats(&readings, lim);
        let sa = charts::stats(&aves, lim);
        let opt = |v: Option<f64>| v.map(|v| format!("{:.2}", v)).unwrap_or_else(|| "—".into());
        let num = |v: f64, n: usize| if n == 0 { "—".to_string() } else { format!("{:.2}", v) };
        let cpk_tone = match s.cpk {
            Some(c) if c >= 1.33 => "ok",
            Some(c) if c >= 1.0 => "wait",
            Some(_) => "ng",
            None => "",
        };
        st.set_a_stats(model(vec![
            fact("Cycles", recs.len().to_string(), ""),
            fact("OK", ok.to_string(), if ok > 0 { "ok" } else { "" }),
            fact("NG", ng.to_string(), if ng > 0 { "ng" } else { "" }),
            fact("OK share", if recs.is_empty() { "—".into() } else { format!("{:.1} %", ok as f64 * 100.0 / recs.len() as f64) }, ""),
            fact("Mean", num(sa.mean, sa.n), ""),
            fact("Std. deviation", if s.n > 1 { format!("{:.3}", s.sd) } else { "—".into() }, ""),
            fact("Cp", opt(s.cp), ""),
            fact("Cpk", opt(s.cpk), cpk_tone),
            fact("Lowest", num(s.min, s.n), ""),
            fact("Highest", num(s.max, s.n), ""),
        ]));
        st.set_a_note(ss(match unit {
            Some(u) => format!("{} readings · values in {}", readings.len(), u.label()),
            None => "No program yet".into(),
        }));
        let font = ui.global::<Theme>().get_t_chart();
        let times: Vec<DateTime<Local>> = recs.iter().map(|(r, _)| r.time).collect();
        let from = recs.len().saturating_sub(300);
        let (w, h) = self.size("a-trend");
        st.set_ch_a_trend(to_chart(charts::trend(
            w,
            h,
            font,
            &aves[from..],
            &recs[from..].iter().map(|(r, c)| check_ok(r, c)).collect::<Vec<_>>(),
            &times[from..],
            lim,
            "No cycles for this program yet",
        )));
        let (w, h) = self.size("a-read");
        st.set_ch_a_read(to_chart(charts::readings(w, h, font, &in_unit[recs.len().saturating_sub(60)..], &times[recs.len().saturating_sub(60)..], lim)));
        let start = readings.len().saturating_sub(500);
        let (w, h) = self.size("a-hist");
        st.set_ch_a_hist(to_chart(charts::histogram(w, h, font, &readings[start..], lim)));
        let rows: Vec<HistRow> = recs
            .iter()
            .rev()
            .take(500)
            .map(|(r, c)| HistRow {
                time: ss(r.time.format("%Y-%m-%d %H:%M:%S").to_string()),
                program: ss(r.key()),
                values: model((0..5).map(|i| ss(c.values.get(i).map(|v| format!("{:.2}", v)).unwrap_or_default())).collect()),
                ave: ss(format!("{:.2}", c.ave)),
                unit: ss(r.unit.label()),
                status: ss(if check_ok(r, c) { "OK" } else { "NG" }),
                ok: check_ok(r, c),
                xml: ss(&r.xml),
                jig: ss(&r.jig),
                // a row of version 1.2 does not say which one it was
                sns: ss(if r.more.is_empty() { sn::join(&r.sns.iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>()) } else { r.sns.get(d).cloned().unwrap_or_default() }),
            })
            .collect();
        st.set_history(model(rows));
    }

    fn a_pick_driver(&mut self, i: i32) {
        self.a_driver = i.max(0) as usize;
        self.show_analyse();
    }

    /// Opens (or narrows) the list under the station search.
    fn a_search(&mut self, text: &str) {
        self.a_open = true;
        self.a_hits = screens::search(&self.a_keys, &self.a_key, text);
        if let Some(ui) = self.ui() {
            let st = ui.global::<Store>();
            st.set_a_items(model(self.a_hits.iter().map(ss).collect()));
            st.set_a_none(ss(if self.a_keys.is_empty() { "No programs yet · add them in the Program tab" } else { "No match" }));
            st.set_a_open(true);
        }
    }

    fn a_pick(&mut self, i: i32) {
        if let Some(k) = self.a_hits.get(i.max(0) as usize).cloned() {
            self.a_key = k;
        }
        self.a_close();
    }

    /// Enter in the search box: the first match, or back to the station shown.
    fn a_accept(&mut self) {
        if self.a_open { self.a_pick(0) } else { self.a_close() }
    }

    fn a_close(&mut self) {
        self.a_open = false;
        self.a_hits.clear();
        if let Some(ui) = self.ui() {
            ui.global::<Store>().set_a_open(false);
        }
        self.show_analyse();
    }

    /// Analyse: every cycle of the program shown.
    fn export_csv(&mut self) {
        self.ask_csv(&self.a_key.clone(), usize::MAX, "");
    }

    /// Live: the cycles on the station's chart.
    fn export_last30(&mut self) {
        let Some(key) = self.program().map(|p| p.title()) else { return };
        self.ask_csv(&key, LIVE_CYCLES, "_last30");
    }

    /// Asks where the CSV with the last `n` cycles of one program goes, then writes it.
    fn ask_csv(&mut self, key: &str, n: usize, tag: &str) {
        if history::last_of(&self.history, key, 1).is_empty() {
            self.toast("Nothing to export for this program", "wait");
            return;
        }
        let name = format!("{}{}_{}.csv", xmlout::safe_name(&key.replace(" · ", "_")), tag, Local::now().format("%Y%m%d_%H%M"));
        let Some(path) = ask::save(rfd::FileDialog::new().add_filter("CSV", &["csv"]).set_file_name(&name)) else { return };
        self.save_csv(&path, key, n);
    }

    fn save_csv(&mut self, path: &Path, key: &str, n: usize) {
        let recs = history::last_of(&self.history, key, n);
        let n = recs.len();
        match history::export(path, &recs) {
            Ok(()) => self.toast(format!("Exported {} cycle{} to {}", n, if n == 1 { "" } else { "s" }, path.display()), "ok"),
            Err(e) => self.toast(format!("Export failed: {}", e), "ng"),
        }
    }

    // ------------------------------------------------------------------ Program screen

    fn show_programs(&mut self) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        self.ticked.retain(|i| *i < self.programs.len());
        let filter = self.tree_filter.clone();
        let searching = !filter.trim().is_empty();
        let eq = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());
        let visible: Vec<usize> = (0..self.programs.len()).filter(|&i| programs::matches(&self.programs[i], &filter)).collect();
        let state_of = |ids: &[usize], ticked: &HashSet<usize>| -> i32 {
            let n = ids.iter().filter(|i| ticked.contains(i)).count();
            if n == 0 { 0 } else if n == ids.len() { 2 } else { 1 }
        };
        let current = st.get_prog_sel();
        let mut rows = Vec::new();
        let mut nodes = Vec::new();
        let bus = programs::distinct(visible.iter().map(|&i| self.programs[i].bu.as_str()));
        for bu in &bus {
            let in_bu: Vec<usize> = visible.iter().copied().filter(|&i| eq(&self.programs[i].bu, bu)).collect();
            let models = programs::distinct(in_bu.iter().map(|&i| self.programs[i].model.as_str()));
            let bu_open = searching || !self.collapsed.contains(&bu.to_lowercase());
            rows.push(TreeRow {
                level: 0,
                label: ss(bu),
                info: ss(format!("{} model{} · {} station{}", models.len(), if models.len() == 1 { "" } else { "s" }, in_bu.len(), if in_bu.len() == 1 { "" } else { "s" })),
                state: state_of(&in_bu, &self.ticked),
                open: bu_open,
                kids: true,
                current: false,
                unit: ss(""), lines: 1, set: ss(""), hi: ss(""), low: ss(""), count: ss(""), jig: ss(""), drivers: ss(""),
            });
            nodes.push(Node::Bu(bu.clone()));
            if !bu_open {
                continue;
            }
            for m in &models {
                let in_m: Vec<usize> = in_bu.iter().copied().filter(|&i| eq(&self.programs[i].model, m)).collect();
                let key = format!("{}\u{1f}{}", bu.to_lowercase(), m.to_lowercase());
                let m_open = searching || !self.collapsed.contains(&key);
                rows.push(TreeRow {
                    level: 1,
                    label: ss(m),
                    info: ss(format!("{} station{}", in_m.len(), if in_m.len() == 1 { "" } else { "s" })),
                    state: state_of(&in_m, &self.ticked),
                    open: m_open,
                    kids: true,
                    current: false,
                    unit: ss(""), lines: 1, set: ss(""), hi: ss(""), low: ss(""), count: ss(""), jig: ss(""), drivers: ss(""),
                });
                nodes.push(Node::Model(bu.clone(), m.clone()));
                if !m_open {
                    continue;
                }
                for &i in &in_m {
                    let p = &self.programs[i];
                    // a line for each screwdriver
                    let torques = p.torques();
                    let lines = |f: &dyn Fn(usize, &Torque) -> String| ss(torques.iter().enumerate().map(|(i, t)| f(i, t)).collect::<Vec<_>>().join("\n"));
                    rows.push(TreeRow {
                        level: 2,
                        label: ss(&p.station),
                        info: ss(""),
                        state: if self.ticked.contains(&i) { 2 } else { 0 },
                        open: false,
                        kids: false,
                        current: current == i as i32,
                        unit: ss(p.unit.label()),
                        lines: torques.len() as i32,
                        set: lines(&|_, t| xmlout::num(t.set)),
                        hi: lines(&|_, t| xmlout::num(t.max)),
                        low: lines(&|_, t| xmlout::num(t.low)),
                        count: ss(p.count.to_string()),
                        jig: ss(&p.jig),
                        drivers: lines(&|i, _| (i + 1).to_string()),
                    });
                    nodes.push(Node::Station(i));
                }
            }
        }
        self.tree_nodes = nodes;
        st.set_tree(model(rows));
        st.set_tree_all(state_of(&visible, &self.ticked));
        st.set_tree_ticked(self.ticked.len() as i32);
        let hidden = self.ticked.iter().filter(|i| !visible.contains(i)).count();
        st.set_tree_ticked_text(ss(format!("{} ticked{}", self.ticked.len(), if hidden > 0 { format!(" · {} not shown", hidden) } else { String::new() })));
        let shown = if searching { format!(" · {} shown", visible.len()) } else { String::new() };
        st.set_tree_title(ss(format!("{} program{} saved{}", self.programs.len(), if self.programs.len() == 1 { "" } else { "s" }, shown)));
    }

    /// The programs under a tree row (only those the search shows).
    fn node_programs(&self, node: &Node) -> Vec<usize> {
        let eq = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());
        (0..self.programs.len())
            .filter(|&i| programs::matches(&self.programs[i], &self.tree_filter))
            .filter(|&i| {
                let p = &self.programs[i];
                match node {
                    Node::Bu(b) => eq(&p.bu, b),
                    Node::Model(b, m) => eq(&p.bu, b) && eq(&p.model, m),
                    Node::Station(s) => *s == i,
                }
            })
            .collect()
    }

    fn tree_check(&mut self, row: i32) {
        let Some(node) = self.tree_nodes.get(row.max(0) as usize).cloned() else { return };
        let ids = self.node_programs(&node);
        let all = !ids.is_empty() && ids.iter().all(|i| self.ticked.contains(i));
        for i in ids {
            if all { self.ticked.remove(&i); } else { self.ticked.insert(i); }
        }
        self.show_programs();
    }

    fn tree_check_all(&mut self) {
        let ids: Vec<usize> = (0..self.programs.len()).filter(|&i| programs::matches(&self.programs[i], &self.tree_filter)).collect();
        let all = !ids.is_empty() && ids.iter().all(|i| self.ticked.contains(i));
        for i in ids {
            if all { self.ticked.remove(&i); } else { self.ticked.insert(i); }
        }
        self.show_programs();
    }

    fn tree_open(&mut self, row: i32) {
        let key = match self.tree_nodes.get(row.max(0) as usize) {
            Some(Node::Bu(b)) => b.to_lowercase(),
            Some(Node::Model(b, m)) => format!("{}\u{1f}{}", b.to_lowercase(), m.to_lowercase()),
            _ => return,
        };
        if !self.collapsed.remove(&key) {
            self.collapsed.insert(key);
        }
        self.show_programs();
    }

    fn tree_click(&mut self, row: i32) {
        match self.tree_nodes.get(row.max(0) as usize).cloned() {
            Some(Node::Station(i)) => {
                let same = self.ui().is_some_and(|u| u.global::<Store>().get_prog_sel() == i as i32);
                if !same && !self.prog_discard_ask(Some(i)) {
                    self.prog_select(i as i32);
                    self.show_programs();
                }
            }
            Some(_) => self.tree_open(row),
            None => {}
        }
    }

    fn tree_expand(&mut self, open: bool) {
        self.collapsed.clear();
        if !open {
            for p in &self.programs {
                self.collapsed.insert(p.bu.to_lowercase());
                self.collapsed.insert(format!("{}\u{1f}{}", p.bu.to_lowercase(), p.model.to_lowercase()));
            }
        }
        self.show_programs();
    }

    fn ticked_list(&self) -> Vec<usize> {
        let mut v: Vec<usize> = self.ticked.iter().copied().filter(|i| *i < self.programs.len()).collect();
        v.sort();
        v
    }

    fn tree_delete_ask(&mut self) {
        let ids = self.ticked_list();
        if ids.is_empty() {
            return;
        }
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        self.confirm = Some(Confirm::DeleteTicked);
        st.set_confirm_title(ss(format!("Delete {} program{}?", ids.len(), if ids.len() == 1 { "" } else { "s" })));
        let names: Vec<String> = ids.iter().take(6).map(|&i| self.programs[i].title()).collect();
        let more = if ids.len() > 6 { format!(" … and {} more", ids.len() - 6) } else { String::new() };
        st.set_confirm_text(ss(format!("{}{}. Saved history and XML files are kept.", names.join(", "), more)));
        st.set_confirm_button(ss("Delete"));
        st.set_confirm_open(true);
    }

    fn tree_copy_ask(&mut self) {
        let n = self.ticked_list().len();
        if n == 0 {
            return;
        }
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        st.set_copy_title(ss(format!("Copy {} program{} to", n, if n == 1 { "" } else { "s" })));
        st.set_copy_bu(ss(""));
        st.set_copy_model(ss(""));
        st.set_copy_note(ss(""));
        st.set_copy_open(true);
    }

    fn copy_do(&mut self) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        let bu = st.get_copy_bu().trim().to_string();
        let md = st.get_copy_model().trim().to_string();
        if bu.is_empty() && md.is_empty() {
            st.set_copy_note(ss("Type a new BU or a new Model (or both)"));
            return;
        }
        let mut list = self.programs.clone();
        let (mut added, mut skipped, mut bad) = (0, Vec::new(), None);
        for i in self.ticked_list() {
            let mut p = self.programs[i].clone();
            // a programs.json edited by hand may hold another number than the screen shows
            p.drivers = p.screwdrivers();
            if !bu.is_empty() { p.bu = bu.clone(); }
            if !md.is_empty() { p.model = md.clone(); }
            match programs::validate(&p, &list, None) {
                Ok(()) => {
                    list.push(p);
                    added += 1;
                }
                Err(e) if e.contains("already exists") => skipped.push(p.title()),
                Err(e) => {
                    bad = Some(e);
                    break;
                }
            }
        }
        if let Some(e) = bad {
            st.set_copy_note(ss(e));
            return;
        }
        if added > 0 {
            if let Err(e) = programs::save(&self.cfg.data(), &list) {
                st.set_copy_note(ss(format!("Not saved: {}", e)));
                return;
            }
            self.programs = list;
        }
        st.set_copy_open(false);
        self.ticked.clear();
        let note = if skipped.is_empty() {
            format!("Copied {} program{}", added, if added == 1 { "" } else { "s" })
        } else {
            format!("Copied {} · {} already existed and were skipped", added, skipped.len())
        };
        self.prog_note(&note, if added > 0 { "ok" } else { "wait" });
        self.show_programs();
        self.resolve(false);
        self.show_analyse();
    }

    fn tree_export(&mut self) {
        self.tree_export_to(None);
    }

    /// `to`: the file, or None to ask for it.
    fn tree_export_to(&mut self, to: Option<PathBuf>) {
        // the ticked ones, or all when none is ticked
        let ids = self.ticked_list();
        let list: Vec<Program> = if ids.is_empty() { self.programs.clone() } else { ids.iter().map(|&i| self.programs[i].clone()).collect() };
        if list.is_empty() {
            self.prog_note("There are no programs to export", "wait");
            return;
        }
        let name = format!("programs_{}.json", Local::now().format("%Y%m%d_%H%M"));
        let Some(path) = to.or_else(|| ask::save(rfd::FileDialog::new().add_filter("Programs", &["json"]).set_file_name(&name))) else { return };
        match programs::save_file(&path, &list) {
            Ok(()) => self.prog_note(&format!("Exported {} program{} to {}", list.len(), if list.len() == 1 { "" } else { "s" }, path.display()), "ok"),
            Err(e) => self.prog_note(&format!("Export failed: {}", e), "ng"),
        }
    }

    fn tree_import(&mut self) {
        self.tree_import_from(None);
    }

    /// `from`: the file, or None to ask for it.
    fn tree_import_from(&mut self, from: Option<PathBuf>) {
        let Some(path) = from.or_else(|| ask::open(rfd::FileDialog::new().add_filter("Programs", &["json"]))) else { return };
        let (incoming, mut bad) = match programs::load_counted(&path) {
            Ok(l) => l,
            Err(e) => {
                self.prog_note(&e, "ng");
                return;
            }
        };
        let mut list = self.programs.clone();
        let (mut added, mut skipped) = (0, 0);
        for p in incoming {
            match programs::validate(&p, &list, None) {
                Ok(()) => {
                    list.push(p);
                    added += 1;
                }
                Err(e) if e.contains("already exists") => skipped += 1,
                Err(_) => bad += 1,
            }
        }
        if added > 0 {
            if let Err(e) = programs::save(&self.cfg.data(), &list) {
                self.prog_note(&format!("Not saved: {}", e), "ng");
                return;
            }
            self.programs = list;
        }
        let mut note = format!("Imported {} program{}", added, if added == 1 { "" } else { "s" });
        if skipped > 0 { note.push_str(&format!(" · {} already existed", skipped)); }
        if bad > 0 { note.push_str(&format!(" · {} had wrong values and were left out", bad)); }
        self.prog_note(&note, if bad > 0 { "wait" } else { "ok" });
        self.show_programs();
        self.resolve(false);
        self.show_analyse();
    }

    fn prog_note(&self, text: &str, tone: &str) {
        if let Some(ui) = self.ui() {
            let st = ui.global::<Store>();
            st.set_prog_note(ss(text));
            st.set_prog_note_tone(ss(tone));
        }
    }

    /// The Program form as it is typed.
    fn prog_form(&self) -> ProgForm {
        let Some(ui) = self.ui() else { return ProgForm::default() };
        let st = ui.global::<Store>();
        ProgForm {
            bu: st.get_f_bu().into(),
            model: st.get_f_model().into(),
            station: st.get_f_station().into(),
            jig: st.get_f_jig().into(),
            unit: st.get_f_unit(),
            // a box the form does not show is not part of it
            torques: [
                [st.get_f_set(), st.get_f_max(), st.get_f_low()],
                [st.get_f_set_2(), st.get_f_max_2(), st.get_f_low_2()],
                [st.get_f_set_3(), st.get_f_max_3(), st.get_f_low_3()],
                [st.get_f_set_4(), st.get_f_max_4(), st.get_f_low_4()],
            ].into_iter().take(st.get_f_drivers().max(0) as usize + 1).map(|t| t.map(String::from)).collect(),
            count: st.get_f_count(),
            drivers: st.get_f_drivers(),
        }
    }

    /// Fills the form with `f` for the program `sel` (None: a new one).
    fn prog_fill(&mut self, sel: Option<usize>, f: &ProgForm) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        st.set_prog_sel(sel.map(|i| i as i32).unwrap_or(-1));
        st.set_f_bu(ss(&f.bu));
        st.set_f_model(ss(&f.model));
        st.set_f_station(ss(&f.station));
        st.set_f_jig(ss(&f.jig));
        st.set_f_unit(f.unit);
        let text = |d: usize, k: usize| ss(f.torques.get(d).map(|t| t[k].as_str()).unwrap_or(""));
        st.set_f_set(text(0, 0));
        st.set_f_max(text(0, 1));
        st.set_f_low(text(0, 2));
        st.set_f_set_2(text(1, 0));
        st.set_f_max_2(text(1, 1));
        st.set_f_low_2(text(1, 2));
        st.set_f_set_3(text(2, 0));
        st.set_f_max_3(text(2, 1));
        st.set_f_low_3(text(2, 2));
        st.set_f_set_4(text(3, 0));
        st.set_f_max_4(text(3, 1));
        st.set_f_low_4(text(3, 2));
        st.set_f_count(f.count);
        st.set_f_drivers(f.drivers);
        self.prog_hits(-1);
        self.prog_memo.filled(f);
        self.prog_note("", "");
    }

    /// Puts the cursor in a box of the form: 0 BU, 2 Station.
    fn prog_focus(&self, slot: i32) {
        if let Some(ui) = self.ui() {
            let st = ui.global::<Store>();
            st.set_f_focus_slot(slot);
            st.set_f_focus(st.get_f_focus() + 1);
        }
    }

    /// Asks before something typed on the form is thrown away. True: the question is open.
    fn prog_discard_ask(&mut self, to: Option<usize>) -> bool {
        let Some(ui) = self.ui() else { return false };
        if !self.prog_memo.typed(&self.prog_form()) {
            return false;
        }
        let st = ui.global::<Store>();
        self.confirm = Some(Confirm::Discard(to));
        st.set_confirm_title(ss("Discard what you typed?"));
        st.set_confirm_text(ss(if st.get_prog_sel() >= 0 { "The changes to this program are not saved yet." } else { "The new program is not saved yet." }));
        st.set_confirm_button(ss("Discard"));
        st.set_confirm_open(true);
        true
    }

    fn prog_select(&mut self, i: i32) {
        let Some(p) = self.programs.get(i.max(0) as usize).filter(|_| i >= 0) else { return };
        let f = ProgForm {
            bu: p.bu.clone(),
            model: p.model.clone(),
            station: p.station.clone(),
            jig: p.jig.clone(),
            unit: p.unit.index() as i32,
            torques: p.torques().iter().map(|t| [t.set, t.max, t.low].map(fmt_plain)).collect(),
            count: p.count as i32 - 1,
            drivers: p.screwdrivers() as i32 - 1,
        };
        self.prog_fill(Some(i as usize), &f);
    }

    fn prog_new(&mut self) {
        self.prog_fill(None, &ProgForm { unit: Unit::LbfIn.index() as i32, count: 4, torques: vec![Default::default()], ..Default::default() });
    }

    /// The New button: an empty form with the cursor in BU.
    fn prog_new_ask(&mut self) {
        if !self.prog_discard_ask(None) {
            self.prog_new();
            self.show_programs();
            self.prog_focus(0);
        }
    }

    /// A new program from the form: everything stays but Station and Jig name, the cursor goes to Station.
    fn prog_duplicate(&mut self) {
        let f = self.prog_form().for_another();
        self.prog_fill(None, &f);
        self.show_programs();
        self.prog_focus(2);
        self.prog_note("New program with the same values · type its station", "info");
    }

    fn prog_save_another(&mut self) {
        if let Some(title) = self.prog_save() {
            self.prog_duplicate();
            self.prog_note(&format!("Saved · {} · type the next station", title), "ok");
        }
    }

    /// The names in use that fit BU (0) or Model (1), shown under the box; -1 closes the list.
    fn prog_hits(&self, level: i32) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        let hits = match level {
            0 => prog_forms::suggest_bu(&self.programs, &st.get_f_bu()),
            1 => prog_forms::suggest_model(&self.programs, &st.get_f_bu(), &st.get_f_model()),
            _ => Vec::new(),
        };
        st.set_f_hit(-1);
        st.set_f_hits_level(if hits.is_empty() { -1 } else { level });
        st.set_f_hits(model(hits.iter().map(ss).collect()));
    }

    /// Something was typed in a box of the form: 0 BU, 1 Model, 2 Station, 3 Jig name.
    fn prog_typed(&mut self, slot: i32) {
        if slot < 2 {
            self.prog_hits(slot);
        }
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        if slot == 3 {
            self.prog_memo.jig_by_hand = true;
        } else if st.get_prog_sel() < 0 {
            if let Some((jig, from)) = self.prog_memo.jig_for(&self.prog_form(), &self.programs) {
                st.set_f_jig(ss(jig));
                match from {
                    Some(t) => self.prog_note(&format!("Jig name taken from {} · change it if this station has another", t), "info"),
                    None => self.prog_note("", ""),
                }
            }
        }
    }

    /// Saves the form; what was saved, or None with the reason in the note and the form untouched.
    fn prog_save(&mut self) -> Option<String> {
        let ui = self.ui()?;
        let st = ui.global::<Store>();
        self.prog_hits(-1);
        let f = self.prog_form();
        let mut torques = f.torques.iter().map(|t| {
            let [set, max, low] = t.each_ref().map(|s| prog_forms::number(s).unwrap_or(f64::NAN));
            Torque { set, max, low }
        });
        let first = torques.next()?;
        let p = Program {
            bu: f.bu.trim().to_string(),
            model: f.model.trim().to_string(),
            station: f.station.trim().to_string(),
            unit: Unit::from_index(f.unit),
            set: first.set,
            max: first.max,
            low: first.low,
            more: torques.collect(),
            count: (f.count + 1).max(0) as u32,
            jig: f.jig.trim().to_string(),
            drivers: (f.drivers + 1).max(0) as u32,
        };
        let editing = if st.get_prog_sel() >= 0 { Some(st.get_prog_sel() as usize) } else { None };
        if let Err(e) = programs::validate(&p, &self.programs, editing) {
            self.prog_note(&e, "ng");
            return None;
        }
        let mut list = self.programs.clone();
        let index = match editing {
            Some(i) if i < list.len() => {
                list[i] = p.clone();
                i
            }
            // an edit never turns into a second program
            Some(_) => {
                self.prog_note("Not saved: this program is no longer in the list", "ng");
                return None;
            }
            None => {
                list.push(p.clone());
                list.len() - 1
            }
        };
        if let Err(e) = programs::save(&self.cfg.data(), &list) {
            self.prog_note(&format!("Not saved: {}", e), "ng");
            return None;
        }
        // keep the live pick on the edited program even if its names changed, also after a restart
        let live_was = self.sel;
        self.programs = list;
        if live_was == Some(index) && !(self.bu == p.bu && self.model == p.model && self.station == p.station) {
            self.bu = p.bu.clone();
            self.model = p.model.clone();
            self.station = p.station.clone();
            self.cfg.last_bu = p.bu.clone();
            self.cfg.last_model = p.model.clone();
            self.cfg.last_station = p.station.clone();
            let _ = self.cfg.save();
        }
        self.prog_select(index as i32);
        self.show_programs();
        self.prog_note(&format!("Saved · {}", p.title()), "ok");
        self.resolve(false);
        self.show_analyse();
        Some(p.title())
    }

    /// Programs were removed: the form stays on its program, and a new one being typed stays too. Only
    /// the form of a removed program is emptied.
    fn prog_after_delete(&mut self, gone: &[usize]) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        if let Ok(i) = usize::try_from(st.get_prog_sel()) {
            match prog_forms::index_after(i, gone) {
                Some(n) => st.set_prog_sel(n as i32),
                None => self.prog_new(),
            }
        }
    }

    fn prog_delete_ask(&mut self) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        let i = st.get_prog_sel();
        let Some(p) = self.programs.get(i.max(0) as usize).filter(|_| i >= 0) else { return };
        self.confirm = Some(Confirm::DeleteProgram(i as usize));
        st.set_confirm_title(ss("Delete program?"));
        st.set_confirm_text(ss(format!("{} will be removed. Saved history and XML files are kept.", p.title())));
        st.set_confirm_button(ss("Delete"));
        st.set_confirm_open(true);
    }

    fn confirm_yes(&mut self) {
        if let Some(ui) = self.ui() {
            ui.global::<Store>().set_confirm_open(false);
        }
        match self.confirm.take() {
            Some(Confirm::DeleteTicked) => {
                let ids = self.ticked_list();
                let list: Vec<Program> = self.programs.iter().enumerate().filter(|(i, _)| !self.ticked.contains(i)).map(|(_, p)| p.clone()).collect();
                if let Err(e) = programs::save(&self.cfg.data(), &list) {
                    self.prog_note(&format!("Not deleted: {}", e), "ng");
                    return;
                }
                self.programs = list;
                self.ticked.clear();
                self.prog_after_delete(&ids);
                self.prog_note(&format!("Deleted {} program{}", ids.len(), if ids.len() == 1 { "" } else { "s" }), "ok");
                self.show_programs();
                self.resolve(false);
                self.show_analyse();
            }
            Some(Confirm::DeleteProgram(i)) if i < self.programs.len() => {
                let mut list = self.programs.clone();
                let gone = list.remove(i);
                if let Err(e) = programs::save(&self.cfg.data(), &list) {
                    self.prog_note(&format!("Not deleted: {}", e), "ng");
                    return;
                }
                self.programs = list;
                self.ticked = self.ticked.iter().filter_map(|t| prog_forms::index_after(*t, &[i])).collect();
                self.prog_after_delete(&[i]);
                self.show_programs();
                self.prog_note(&format!("Deleted · {}", gone.title()), "ok");
                self.resolve(false);
                self.show_analyse();
            }
            Some(Confirm::Discard(to)) => {
                match to {
                    Some(i) => self.prog_select(i as i32),
                    None => {
                        self.prog_new();
                        self.prog_focus(0);
                    }
                }
                self.show_programs();
            }
            _ => {}
        }
    }


    // ------------------------------------------------------------------ torque meter controller

    fn lcd_note(&self, text: &str) {
        if let Some(ui) = self.ui() {
            ui.global::<Store>().set_lcd_note(ss(text));
        }
    }

    // ------------------------------------------------------------------ Torque Meter tab (KTM-150)

    /// One line in the tab's list of what the meter sent: value, what happened to it, chip tone.
    fn note_read(&mut self, value: String, tag: &str, tone: &str) {
        self.reads.push_front(ReadRow { time: ss(Local::now().format("%H:%M:%S").to_string()), value: ss(value), tag: ss(tag), tone: ss(tone) });
        self.reads.truncate(READS_KEEP);
        self.show_reads();
    }

    fn show_reads(&self) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        if st.get_page() != "meter" {
            return;
        }
        st.set_m_reads(model(self.reads.iter().cloned().collect()));
    }

    /// The link and "match the meter" cards: ports, the settings the app needs, what the meter shows.
    fn show_meter_page(&mut self) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        if st.get_page() != "meter" {
            return;
        }
        st.set_m_port(self.ports.iter().position(|p| p.name.eq_ignore_ascii_case(&self.cfg.port)).map(|i| i as i32).unwrap_or(-1));
        st.set_m_follow(self.cfg.auto_port);
        st.set_m_unit(self.cfg.meter_unit.index() as i32);
        st.set_m_dir(Direction::ALL.iter().position(|d| *d == self.cfg.direction).unwrap_or(0) as i32);
        st.set_m_demo(self.cfg.demo);
        st.set_m_running(self.link.is_some());
        let (mode, tone) = match self.mode_seen.as_str() {
            "PP" => ("PP · peaks arrive one by one", "ok"),
            "C" => ("C · the meter streams: set it to PP", "ng"),
            _ => ("not seen yet · waiting for a reading", ""),
        };
        st.set_m_mode(ss(mode));
        st.set_m_mode_tone(ss(tone));
        st.set_m_last(ss(self.last_live.as_ref().map(|(t, v)| format!("{} · {}", v, ago(*t))).unwrap_or_else(|| "none yet".into())));
    }

    /// The name in the XML as saved: when the tab opens and when the box is left, never while typing.
    fn m_device_shown(&self) {
        if let Some(ui) = self.ui() {
            ui.global::<Store>().set_m_device(ss(&self.cfg.device));
        }
    }

    /// The COM ports now (the meter's own first in the list it shows), then the cards.
    fn refresh_ports(&mut self) {
        self.ports = meter::list_ports();
        if !self.cfg.port.is_empty() && !self.ports.iter().any(|p| p.name.eq_ignore_ascii_case(&self.cfg.port)) {
            self.ports.push(PortInfo { name: self.cfg.port.clone(), text: format!("{} · not plugged in now", self.cfg.port), serial: None });
        }
        if let Some(ui) = self.ui() {
            ui.global::<Store>().set_ports(model(self.ports.iter().map(|p| ss(&p.text)).collect()));
        }
        self.show_meter_page();
    }

    /// A port picked by hand: use it now and learn its USB serial again.
    fn m_port(&mut self, i: i32) {
        let Some(p) = self.ports.get(i.max(0) as usize).filter(|_| i >= 0).cloned() else { return };
        if p.name.eq_ignore_ascii_case(&self.cfg.port) && self.link.is_some() {
            return;
        }
        self.cfg.port = p.name.clone();
        self.cfg.port_serial.clear();
        if let Err(e) = self.cfg.save() {
            self.toast(format!("Not saved · {}", e), "ng");
        }
        self.link_stopped = false;
        self.start_link();
        self.toast(format!("Meter port {} · link restarted", p.name), "info");
        self.show_meter_page();
    }

    fn m_disconnect(&mut self) {
        self.link_stopped = true;
        self.start_link();
        self.show_meter_page();
    }

    /// A meter setting changed on the tab: saved at once; `relink` restarts the meter link.
    fn m_setting(&mut self, change: impl FnOnce(&mut crate::config::Settings), relink: bool) {
        change(&mut self.cfg);
        if let Err(e) = self.cfg.save() {
            self.toast(format!("Not saved · {}", e), "ng");
        }
        if relink && !self.link_stopped {
            self.start_link();
        }
        self.show_live();
        self.show_meter_page();
    }

    fn m_device(&mut self, t: &str) {
        let t = t.trim();
        if t.is_empty() || t == self.cfg.device {
            return;
        }
        self.cfg.device = t.to_string();
        if let Err(e) = self.cfg.save() {
            self.toast(format!("Not saved · {}", e), "ng");
        }
    }

    /// A key on the meter picture: how that is done on the meter itself (KTM-15/150 manual).
    fn m_key(&mut self, k: &str) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        if k.is_empty() || st.get_m_key() == k {
            st.set_m_key(ss(""));
            return;
        }
        let (title, steps, tip) = key_guide(k);
        st.set_m_key(ss(k));
        st.set_m_guide_title(ss(title));
        st.set_m_guide_steps(ss(steps));
        st.set_m_guide_tip(ss(tip));
    }

    // ------------------------------------------------------------------ Dummy XML

    fn x_note(&self, text: &str, tone: &str) {
        if let Some(ui) = self.ui() {
            let st = ui.global::<Store>();
            st.set_x_note(ss(text));
            st.set_x_note_tone(ss(tone));
        }
    }

    /// Fills the dummy form from the Live program, the SN boxes and the clock.
    fn x_fill(&mut self) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        let now = Local::now();
        if let Some(p) = self.program().cloned() {
            st.set_x_bu(ss(&p.bu));
            st.set_x_model(ss(&p.model));
            st.set_x_station(ss(&p.station));
            st.set_x_unit(p.unit.index() as i32);
            st.set_x_count(p.count as i32 - 1);
        }
        // another station's cycle never fills this one's form
        let last = match self.program() {
            Some(p) => history::last_of(&self.history, &p.title(), 1).first().map(|r| (*r).clone()),
            None => self.history.last().cloned(),
        };
        // the jig and the number of screwdrivers of the Live program, else of the last saved cycle
        let (jig, drivers) = match (self.program(), &last) {
            (Some(p), _) => (p.jig.clone(), p.screwdrivers()),
            (None, Some(r)) => (r.jig.clone(), r.drivers),
            (None, None) => (String::new(), 1),
        };
        st.set_x_jig(ss(jig));
        st.set_x_drivers(drivers as i32 - 1);
        // the SNs of the cycle that runs, else those in the boxes, else of the station's last saved cycle
        let mut sns: Vec<String> = if self.cycle.running() { self.sns.clone() } else { self.sn_boxes().iter().map(|b| sn::clean(b)).collect() };
        if sns.iter().all(|s| s.is_empty()) {
            sns = last.as_ref().map(|r| r.sns.clone()).unwrap_or_default();
        }
        let old = x_rows(&st);
        let rows = (0..programs::MAX_DRIVERS as usize).map(|d| {
            let saved = last.as_ref().and_then(|r| r.check(d));
            // the torque of the Live program, else of the last saved cycle, else what stands there
            let torque = self.program().map(|p| p.torque(d)).or(saved.as_ref().map(|c| c.torque));
            // the readings of the cycle on screen, else of the station's last saved cycle
            let values = if self.cycle.values.is_empty() { saved.map(|c| c.values).unwrap_or_default() } else { self.cycle.of(d).to_vec() };
            let v = |i: usize| ss(values.get(i).filter(|_| d < drivers as usize).map(|v| xmlout::num(*v)).unwrap_or_default());
            let t = |f: fn(&Torque) -> f64, was: &SharedString| torque.as_ref().map(|t| ss(xmlout::num(f(t)))).unwrap_or(was.clone());
            DummyData {
                sn: ss(sns.get(d).filter(|_| d < drivers as usize).map(String::as_str).unwrap_or("")),
                set: t(|t| t.set, &old[d].set),
                hi: t(|t| t.max, &old[d].hi),
                low: t(|t| t.low, &old[d].low),
                v1: v(0), v2: v(1), v3: v(2), v4: v(3), v5: v(4),
                ave: ss(""),
                hand: false,
            }
        }).collect();
        st.set_x_rows(model(rows));
        st.set_x_date(ss(now.format("%Y-%m-%d").to_string()));
        st.set_x_time(ss(now.format("%H:%M:%S").to_string()));
        st.set_x_device(ss(&self.cfg.device));
        for hand in [Store::set_x_hand_status, Store::set_x_hand_shift, Store::set_x_hand_sdate] {
            hand(&st, false);
        }
        self.prog_memo.dummy_filled = true;
        self.x_calc();
        if self.program().is_some() {
            self.x_note("Filled from Live · change any value, then Generate XML", "info");
        } else {
            self.x_note("No station is picked on Live · type the values, then Generate XML", "wait");
        }
    }

    /// Average, status, shift and shift date from what is typed; those edited by hand stay.
    fn x_calc(&mut self) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        let count = (st.get_x_count() + 1).clamp(1, 5) as usize;
        let used = (st.get_x_drivers() + 1).clamp(1, programs::MAX_DRIVERS as i32) as usize;
        let shown = x_rows(&st);
        let rows: Vec<prog_forms::DummyRow> = shown[..used].iter().map(|r| prog_forms::DummyRow {
            values: x_values(r)[..count].to_vec(),
            low: r.low.to_string(),
            hi: r.hi.to_string(),
            ave_by_hand: r.hand.then(|| r.ave.to_string()),
        }).collect();
        let out = prog_forms::dummy(&prog_forms::DummyIn { rows: &rows, when: parse_when(&st.get_x_date(), &st.get_x_time()), rule: &self.cfg.shift });
        let boxes = st.get_x_rows();
        for (d, ave) in out.aves.iter().enumerate() {
            if !shown[d].hand && shown[d].ave != ave.as_str() {
                boxes.set_row_data(d, DummyData { ave: ss(ave), ..shown[d].clone() });
            }
        }
        if !st.get_x_hand_status() { st.set_x_status(ss(out.status)); }
        if !st.get_x_hand_shift() { st.set_x_shift(ss(out.shift)); }
        if !st.get_x_hand_sdate() { st.set_x_sdate(ss(out.shift_date)); }
    }

    fn x_generate(&mut self) {
        self.x_generate_to(None);
    }

    /// `to`: the file, or None to ask for it.
    fn x_generate_to(&mut self, to: Option<PathBuf>) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        let num = |s: SharedString| prog_forms::number(&s);
        let station = st.get_x_station().trim().to_string();
        if station.is_empty() {
            self.x_note("Type a station: it is also the file name", "ng");
            return;
        }
        let date = st.get_x_date().trim().to_string();
        let time = st.get_x_time().trim().to_string();
        let Some(when) = parse_when(&date, &time) else {
            self.x_note("Date YYYY-MM-DD and time HH:MM:SS, e.g. 2026-12-11 and 14:05:00", "ng");
            return;
        };
        let count = (st.get_x_count() + 1).clamp(1, 5) as u32;
        let drivers = (st.get_x_drivers() + 1).clamp(1, programs::MAX_DRIVERS as i32) as usize;
        let shown = x_rows(&st);
        let mut checks = Vec::new();
        for (d, r) in shown[..drivers].iter().enumerate() {
            let of = if drivers > 1 { format!("Screwdriver {}: ", d + 1) } else { String::new() };
            let mut values = Vec::new();
            for (i, v) in x_values(r).iter().take(count as usize).enumerate() {
                match prog_forms::number(v) {
                    Some(x) => values.push(round2(x)),
                    None => {
                        self.x_note(&format!("{}reading {} is not a number (No. of count is {})", of, i + 1, count), "ng");
                        return;
                    }
                }
            }
            let (Some(set), Some(max), Some(low), Some(ave)) = (num(r.set.clone()), num(r.hi.clone()), num(r.low.clone()), num(r.ave.clone())) else {
                self.x_note(&format!("{}Set, Hi, Low and Average must be numbers", of), "ng");
                return;
            };
            checks.push(Check { torque: Torque { set, max, low }, values, ave: round2(ave) });
        }
        let status = st.get_x_status().trim().to_ascii_uppercase();
        if status != "OK" && status != "NG" {
            self.x_note("Status must be OK or NG", "ng");
            return;
        }
        let p = Program {
            bu: st.get_x_bu().trim().to_string(),
            model: st.get_x_model().trim().to_string(),
            station,
            unit: Unit::from_index(st.get_x_unit()),
            set: checks[0].torque.set,
            max: checks[0].torque.max,
            low: checks[0].torque.low,
            more: checks[1..].iter().map(|c| c.torque).collect(),
            count,
            jig: st.get_x_jig().trim().to_string(),
            drivers: drivers as u32,
        };
        let o = Outcome {
            checks,
            ok: status == "OK",
            time: when,
            shift: st.get_x_shift().trim().to_string(),
            shift_date: st.get_x_sdate().trim().to_string(),
        };
        // the boxes the number of screwdrivers does not show are left out by `fields`
        let sns: Vec<String> = shown.iter().map(|r| sn::clean(&r.sn)).collect();
        let fields = xmlout::fields(&p, &o, st.get_x_device().trim(), &sns);
        let name = xmlout::station_file(&p);
        let mut dlg = rfd::FileDialog::new().set_title("Save the dummy XML").add_filter("XML", &["xml"]).set_file_name(&name);
        if self.cfg.xml().is_dir() {
            dlg = dlg.set_directory(self.cfg.xml());
        }
        let Some(path) = to.or_else(|| ask::save(dlg)) else {
            self.x_note("Not saved · no file chosen", "wait");
            return;
        };
        // a dummy never replaces a real station file that still holds results (in the XML folder,
        // or kept on this PC for it): those results would be lost before the pick-up
        if let Some(n) = xmlout::real_results(&path, &[self.cfg.xml(), self.cfg.data().join("XMLFiles_unsent")]) {
            let msg = if n == 0 {
                format!("Not saved · {} cannot be read now, it may hold real results · choose another name or folder", path.display())
            } else {
                format!("Not saved · {} is a real station file with {} result(s) not picked up yet · choose another name or folder", path.display(), n)
            };
            self.x_note(&msg, "ng");
            self.toast(msg, "ng");
            return;
        }
        match xmlout::save_document(&path, &fields) {
            Ok(path) => {
                self.x_note(&format!("XML saved: {}", path.display()), "ok");
                self.toast(format!("Dummy XML saved · {}", path.display()), "ok");
            }
            Err(e) => self.x_note(&format!("Not saved: {}", e), "ng"),
        }
    }

    // ------------------------------------------------------------------ Settings

    fn show_settings(&mut self) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        st.set_s_data(ss(&self.cfg.data_dir));
        st.set_s_xml(ss(&self.cfg.xml_dir));
        st.set_s_xml_on(self.cfg.xml_enabled);
        st.set_s_xml_ok(self.cfg.xml_ok_only);
        st.set_s_pw(ss(""));
        st.set_s_pw2(ss(""));
        st.set_s_shift_a(ss(&self.cfg.shift.starts[0]));
        st.set_s_shift_b(ss(&self.cfg.shift.starts[1]));
        st.set_s_shift_c(ss(&self.cfg.shift.starts[2]));
        st.set_s_shift_manual(self.cfg.shift.manual);
        st.set_s_shift_pick(shift::NAMES.iter().position(|n| *n == self.cfg.shift.manual_shift).unwrap_or(0) as i32);
        st.set_s_shift_date(ss(&self.cfg.shift.manual_date));
        st.set_s_shift_now(ss(self.cfg.shift.describe()));
        st.set_s_animations(self.cfg.animations);
        self.s_edited();
    }

    /// What the Settings screen holds now, saved or not.
    fn s_form(st: &Store) -> SettingsForm {
        SettingsForm {
            data: st.get_s_data().into(),
            xml: st.get_s_xml().into(),
            xml_on: st.get_s_xml_on(),
            xml_ok: st.get_s_xml_ok(),
            animations: st.get_s_animations(),
            password: st.get_s_pw().into(),
            repeat: st.get_s_pw2().into(),
            starts: [st.get_s_shift_a().into(), st.get_s_shift_b().into(), st.get_s_shift_c().into()],
            manual: st.get_s_shift_manual(),
            pick: st.get_s_shift_pick(),
            date: st.get_s_shift_date().into(),
        }
    }

    /// Save and Undo are there only while something differs from the saved settings.
    fn s_edited(&self) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        st.set_s_changed(Self::s_form(&st).changed(&self.cfg));
    }

    fn s_note(&self, text: &str, tone: &str) {
        if let Some(ui) = self.ui() {
            let st = ui.global::<Store>();
            st.set_s_note(ss(text));
            st.set_s_note_tone(ss(tone));
        }
    }

    fn s_save(&mut self) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        let data = st.get_s_data().trim().to_string();
        let xml = st.get_s_xml().trim().to_string();
        if data.is_empty() || xml.is_empty() {
            self.s_note("Data folder and XML folder must not be empty", "ng");
            return;
        }
        if let Err(e) = std::fs::create_dir_all(&data) {
            self.s_note(&format!("Cannot use the data folder {}: {}", data, e), "ng");
            return;
        }
        let pw = st.get_s_pw().to_string();
        if !pw.is_empty() && pw.chars().count() < 4 {
            self.s_note("The new password needs 4 or more characters", "ng");
            return;
        }
        if pw != st.get_s_pw2().as_str() {
            self.s_note("The two passwords are not the same", "ng");
            return;
        }
        let starts = [st.get_s_shift_a().trim().to_string(), st.get_s_shift_b().trim().to_string(), st.get_s_shift_c().trim().to_string()];
        if let Err(e) = shift::check_starts(&starts) {
            self.s_note(&e, "ng");
            return;
        }
        let manual_date = st.get_s_shift_date().trim().to_string();
        if st.get_s_shift_manual() && !manual_date.is_empty() && shift::parse_date(&manual_date).is_none() {
            self.s_note(&format!("Shift date \"{}\" · use YYYY-MM-DD, e.g. 2026-12-11, or leave it empty for today", manual_date), "ng");
            return;
        }
        let mut notes = Vec::new();
        if let Err(e) = std::fs::create_dir_all(&xml) {
            notes.push(format!("XML folder not reachable now ({}) · OK cycles will be kept in the data folder until it is", e));
        }
        // everything that can fail comes before anything changes
        let moved = Path::new(&data) != self.cfg.data();
        let found = match if moved { programs::load(Path::new(&data)) } else { Ok(Vec::new()) } {
            Ok(list) => list,
            Err(e) => {
                self.s_note(&format!("Nothing saved · the programs in the new data folder: {}", e), "ng");
                return;
            }
        };
        let old = self.cfg.clone();
        let mut new = old.clone();
        new.data_dir = data;
        new.xml_dir = xml;
        new.xml_enabled = st.get_s_xml_on();
        new.xml_ok_only = st.get_s_xml_ok();
        new.animations = st.get_s_animations();
        new.shift = shift::ShiftRule {
            starts,
            manual: st.get_s_shift_manual(),
            manual_shift: shift::NAMES[st.get_s_shift_pick().clamp(0, 2) as usize].to_string(),
            manual_date,
        };
        if !pw.is_empty() {
            new.pw_hash = crate::config::hash(&pw);
            notes.push("Password changed".into());
        }
        if let Err(e) = new.save() {
            self.s_note(&e, "ng");
            return;
        }
        self.cfg = new;
        ui.global::<Theme>().set_animations(self.cfg.animations);
        // a new XML or data folder: what waits on this PC goes there at once
        if self.cfg.xml() != old.xml() || self.cfg.data() != old.data() {
            self.xml_retry();
        }
        // a new data folder: use its programs, or bring the current ones along
        if moved {
            if !found.is_empty() {
                notes.push(format!("{} programs loaded from the new data folder", found.len()));
                self.programs = found;
                // ticks and the program being edited were rows of the old list
                self.ticked.clear();
                self.prog_new();
            } else if let Err(e) = programs::save(&self.cfg.data(), &self.programs) {
                notes.push(format!("Programs not copied: {}", e));
            } else if !self.programs.is_empty() {
                notes.push("Programs copied to the new data folder".into());
            }
            self.history = history::load_all(&self.cfg.data());
            // cycles that still wait for a busy history file go to the new folder with the next retry
            self.history.extend(self.unsaved.iter().cloned());
            self.raw_log = None;
            self.show_programs();
            self.resolve(false);
        }
        st.set_s_pw(ss(""));
        st.set_s_pw2(ss(""));
        self.show_settings();
        self.show_live();
        self.show_analyse();
        let text = if notes.is_empty() { "Settings saved".to_string() } else { format!("Settings saved · {}", notes.join(" · ")) };
        self.s_note(&text, if text.contains("not") { "wait" } else { "ok" });
    }

    fn browse(&self, xml: bool) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        let current = if xml { st.get_s_xml() } else { st.get_s_data() };
        let mut dlg = rfd::FileDialog::new().set_title(if xml { "XML folder" } else { "Data folder" });
        if Path::new(current.as_str()).is_dir() {
            dlg = dlg.set_directory(current.as_str());
        }
        if let Some(dir) = ask::folder(dlg) {
            let text = ss(dir.to_string_lossy());
            if xml { st.set_s_xml(text) } else { st.set_s_data(text) }
        }
    }

    // ------------------------------------------------------------------ sign in / pages

    fn login(&mut self) {
        let Some(ui) = self.ui() else { return };
        let st = ui.global::<Store>();
        if self.cfg.check_password(st.get_login_pw().as_str()) {
            st.set_engineer(true);
            st.set_login_open(false);
            st.set_login_pw(ss(""));
            st.set_login_error(ss(""));
            let target = st.get_login_target();
            st.set_page(if target.is_empty() { ss("program") } else { target });
            self.page_opened();
        } else {
            st.set_login_error(ss("Wrong password · try again"));
            st.set_login_pw(ss(""));
            st.set_login_fails(st.get_login_fails() + 1);
        }
    }

    fn logout(&mut self) {
        if let Some(ui) = self.ui() {
            let st = ui.global::<Store>();
            st.set_engineer(false);
            st.set_page(ss("live"));
        }
        self.page_opened();
    }

    /// Fills the screen that just opened (screens skip updates while hidden).
    fn page_opened(&mut self) {
        let page = self.ui().map(|u| u.global::<Store>().get_page().to_string()).unwrap_or_default();
        match page.as_str() {
            "live" => {
                self.show_selection();
                self.check_unsent();
                self.show_live();
                self.show_charts_live();
            }
            "analyse" => self.a_close(),
            "meter" => {
                self.refresh_ports();
                self.m_device_shown();
                self.show_reads();
                self.show_raw();
            }
            "settings" => {
                self.show_settings();
                self.s_note("", "");
            }
            "program" => self.show_programs(),
            "dummy" => {
                if !self.prog_memo.dummy_filled {
                    self.x_fill();
                }
            }
            _ => {}
        }
    }

    fn chart_size(&mut self, id: &str, w: f32, h: f32) {
        let rem = self.ui().map(|u| u.global::<Theme>().get_rem()).unwrap_or(0.0);
        let old = self.sizes.insert(id.to_string(), (w, h, rem));
        if old == Some((w, h, rem)) && w > 0.0 {
            return;
        }
        if id.starts_with("a-") {
            self.show_analyse();
        } else {
            self.show_charts_live();
        }
    }
}

/// Date YYYY-MM-DD plus time HH:MM[:SS] (a dot or semicolon also separates the time).
fn parse_when(date: &str, time: &str) -> Option<DateTime<Local>> {
    let t: String = time.trim().chars().map(|c| if c == '.' || c == ';' { ':' } else { c }).collect();
    let t = if t.matches(':').count() == 1 { format!("{}:00", t) } else { t };
    chrono::NaiveDateTime::parse_from_str(&format!("{} {}", date.trim(), t), "%Y-%m-%d %H:%M:%S")
        .ok()
        .and_then(|n| n.and_local_timezone(Local).earliest())
}

/// The link in the few words the header has room for: the meter, or what is wrong.
fn link_short(tone: Tone, text: &str, port: &str) -> String {
    if tone == Tone::Ok {
        return format!("KTM-150 on {}", port);
    }
    let first = text.split(" · ").next().unwrap_or(text);
    match first.split_once(": ") {
        Some((what, _)) if what.ends_with(" lost") => what.into(),
        Some((what, _)) => format!("{} does not open", what),
        None => first.trim_end_matches(" by another program").into(),
    }
}

const ORDINAL: [&str; 5] = ["1st", "2nd", "3rd", "4th", "5th"];

fn limits(t: Torque) -> Limits {
    Limits { low: t.low, max: t.max, set: t.set }
}

/// One screwdriver's own result in a saved cycle. A row of version 1.2 has one result for all.
fn check_ok(r: &Record, c: &Check) -> bool {
    if r.more.is_empty() { r.ok } else { c.ok() }
}

/// Which limit a value is outside of ("": inside both).
fn side(v: f64, t: &Torque) -> &'static str {
    if judge(v, t.low, t.max) {
        ""
    } else if v > t.max {
        "above Hi"
    } else {
        "below Low"
    }
}

fn ok_text(o: &Outcome) -> String {
    match o.checks.as_slice() {
        [c] if c.values.len() == 1 => "The reading is inside the limits".into(),
        [c] => format!("All {} readings are inside the limits", c.values.len()),
        [_, _] => "Both screwdrivers are inside their limits".into(),
        all => format!("All {} screwdrivers are inside their limits", all.len()),
    }
}

/// Why a cycle is NG, short enough to read at a glance (the red cells show each reading).
pub(crate) fn ng_reason(o: &Outcome) -> String {
    let bad: Vec<(usize, &Check)> = o.checks.iter().enumerate().filter(|(_, c)| !c.ok()).collect();
    match bad.as_slice() {
        [(_, c)] if o.checks.len() == 1 => check_reason(c),
        [(i, c)] => format!("Screwdriver {}: {}", i + 1, check_reason(c)),
        all if all.len() > 2 && all.len() == o.checks.len() => format!("All {} screwdrivers are NG", all.len()),
        [first @ .., last] => format!("Screwdrivers {} and {} are NG", first.iter().map(|(i, _)| (i + 1).to_string()).collect::<Vec<_>>().join(", "), last.0 + 1),
        [] => String::new(),
    }
}

fn check_reason(c: &Check) -> String {
    let t = &c.torque;
    let limit = |side: &str| xmlout::num(if side == "above Hi" { t.max } else { t.low });
    let bad: Vec<(usize, f64, &str)> = c.values.iter().enumerate().map(|(i, v)| (i, *v, side(*v, t))).filter(|b| !b.2.is_empty()).collect();
    match bad.as_slice() {
        [] => {
            let s = side(c.ave, t);
            format!("The average {} is {} {}", xmlout::num(c.ave), s, limit(s))
        }
        [(i, v, s)] => format!("{} reading {} is {} {}", ORDINAL[*i.min(&4)], xmlout::num(*v), s, limit(s)),
        [(i, v, s), (j, w, t)] => format!("{} {} {}, {} {} {}", ORDINAL[*i.min(&4)], xmlout::num(*v), s, ORDINAL[*j.min(&4)], xmlout::num(*w), t),
        _ => format!("{} of {} readings are outside {} to {}", bad.len(), c.values.len(), xmlout::num(t.low), xmlout::num(t.max)),
    }
}

/// The result is known but its file is not where it should be.
fn xml_lost_text(ok: bool, kept: bool) -> String {
    let word = if ok { "OK" } else { "NG" };
    // that the file waits on this PC is told beside the buttons, for as long as it does
    if kept { format!("{}, but the XML folder is not reachable", word) } else { format!("{}, but the XML was not saved", word) }
}

/// The Dummy XML boxes of every screwdriver, used or not.
fn x_rows(st: &Store) -> Vec<DummyData> {
    let mut rows: Vec<DummyData> = st.get_x_rows().iter().collect();
    rows.resize(programs::MAX_DRIVERS as usize, DummyData::default());
    rows
}

fn x_values(r: &DummyData) -> [String; 5] {
    [&r.v1, &r.v2, &r.v3, &r.v4, &r.v5].map(|v| v.to_string())
}

fn fmt_plain(v: f64) -> String {
    let s = format!("{:.4}", v);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A value for the 4-digit 7-segment face (DSEG7 font): "!" is an unlit digit, "." takes no width.
fn seg_text(v: &str) -> String {
    let cells = v.chars().filter(|c| *c != '.').count();
    format!("{}{}", "!".repeat(4usize.saturating_sub(cells)), v)
}

/// The KTM-15/150 manual's steps for each key, shown when that key is clicked on the meter picture.
fn key_guide(k: &str) -> (&'static str, &'static str, &'static str) {
    match k {
        "UNIT" => ("Unit on the meter",
            "1. Hold UNIT about 1 s.\n2. Press UNIT until the unit you want shows: lbf·in, kgf·cm, N·m.",
            "The meter does not send its unit. Pick the same one under Match the meter, or every reading is read in the wrong unit."),
        "MODE" => ("Measuring mode",
            "1. Hold MODE about 1 s.\n2. Press MODE until PP shows (order PP, PD, C, TRACK).",
            "Only PP counts here: one peak per tightening. C streams values and is never counted. TRACK is for calibration."),
        "PRG" => ("Limits, auto clear and buzzer",
            "1. Hold PRG/SET about 1 s (GOOD lights).\n2. DOWN picks a digit, UP raises it: upper limit, then lower limit.\n3. PRG/SET steps on to auto clear (0.0C to 3.0C) and the buzzer (ON, OFF, FF).\n4. PRG/SET saves the last step.",
            "Auto clear 0.5C to 1.0C sends each peak by itself. The meter's own limits only light its lamps; this app judges by the program's Low and Hi."),
        "SPEED" => ("Output speed",
            "1. Turn the meter off.\n2. Hold PRG/SET and switch the power on, then let go.\n3. UP picks 01 (computer). 00 is for a printer.\n4. PRG/SET saves it.",
            "01 is the factory setting. Line settings stay 19200, 8 data bits, no parity, 2 stop bits."),
        "UP" | "DOWN" => ("UP and DOWN",
            "While setting: DOWN picks a digit, UP raises it.\nIn memory (MEM shows): UP and DOWN move through the records.",
            "Nothing here changes what this app counts."),
        "MEM" => ("Memory and output",
            "1. Press MEM/OUTPUT: MEM shows, UP and DOWN browse up to 800 records.\n2. To send records: press MEM/OUTPUT twice, pick the first record, press MEM/OUTPUT, pick the last, press MEM/OUTPUT.\n3. Hold CLEAR about 1 s to stop an output.",
            "Records sent from memory reach this PC and the Raw lines view, but are never counted as readings."),
        "AVE" => ("Statistics",
            "Press AVE in PP or PD: the meter keeps MAX, MIN and AVE of up to 30 readings.",
            "Not used by this app: Live and Analyse work out their own averages."),
        "CLEAR" => ("CLEAR",
            "Press: the display goes to zero and the peak is saved and sent to this PC.\nHold about 1 s: stops a memory output.\nHold about 4 s, then press again: erases all memory (settings stay).",
            "With auto clear set, the meter clears and sends by itself after the load comes off."),
        "RESET" => ("RESET",
            "Press once (a pin) when the meter will not start, e.g. after a long time unused.",
            "Reset erases the memory and the settings: set the unit, PP mode and auto clear again afterwards."),
        "SOCKET" => ("Joint and range",
            "KTM-150 measures 1.5 to 150.0 kgf·cm (0.15 to 15.00 N·m, 1.5 to 130.0 lbf·in), ±0.5% of full scale, CW and CCW.\nJoint AJ-150 covers 50.0 to 150.0 kgf·cm.",
            "Do not go over 120% of the load and do not use impact tools."),
        "LAMPS" => ("GOOD and NG",
            "On the meter: GOOD lights inside its limits; NG blinks fast above the upper limit, slowly below the lower; NG stays on beyond the range.",
            "Here the lamps show this app's verdict on the last reading against the program's Low and Hi."),
        _ => ("", "", ""),
    }
}

/// The state behind the window and every callback, with the programs and history of `cfg` loaded.
/// No meter link and no timer yet: `run` starts them, tests feed the state themselves. Also returns
/// why the programs could not be loaded.
fn build(ui: &App, cfg: Settings) -> (Shared, Option<String>) {
    let data: PathBuf = cfg.data();
    let _ = std::fs::create_dir_all(&data);
    let (programs, load_error) = match programs::load(&data) {
        Ok(p) => (p, None),
        Err(e) => (Vec::new(), Some(e)),
    };
    let history = history::load_all(&data);
    let (tx, rx) = mpsc::channel();
    let (xml_tx, xml_done) = xmlout::spawn_writer();
    let state = State {
        ui: ui.as_weak(),
        bu: cfg.last_bu.clone(),
        model: cfg.last_model.clone(),
        station: cfg.last_station.clone(),
        cfg,
        programs,
        history,
        unsaved: Vec::new(),
        sel: None,
        cycle_prog: None,
        cycle: Cycle::new(1, Vec::new()),
        lanes: Vec::new(),
        judged: 0,
        status: (String::new(), String::new()),
        detail: String::new(),
        lamp: String::new(),
        link: None,
        demo_centre: meter::Centre::new(8.0),
        tx,
        rx,
        link_tone: Tone::Wait,
        link_text: String::new(),
        link_port: String::new(),
        pending: None,
        stream_until: None,
        stream_warned: false,
        mem_count: 0,
        mem_last: None,
        last_live: None,
        frames: 0,
        shown: Shown::default(),
        trend_last: None,
        trend_pick: None,
        sizes: HashMap::new(),
        raw: VecDeque::new(),
        raw_dirty: false,
        raw_log: None,
        toast_until: None,
        ports: Vec::new(),
        a_keys: Vec::new(),
        a_open: false,
        a_hits: Vec::new(),
        a_key: String::new(),
        a_driver: 0,
        confirm: None,
        last_facts: Instant::now(),
        sns: vec![String::new()],
        reads: VecDeque::new(),
        mode_seen: String::new(),
        link_stopped: false,
        xml_tx,
        xml_done,
        xml_wait: VecDeque::new(),
        xml_next_id: 0,
        xml_trouble: String::new(),
        status_id: 0,
        search_level: -1,
        search_hits: Vec::new(),
        ticked: HashSet::new(),
        collapsed: HashSet::new(),
        tree_filter: String::new(),
        tree_nodes: Vec::new(),
        prog_memo: prog_forms::Memo::default(),
    };
    let shared: Shared = Rc::new(RefCell::new(state));
    shared.borrow().xml_retry();
    let st = ui.global::<Store>();
    st.set_x_rows(model(vec![DummyData::default(); programs::MAX_DRIVERS as usize]));
    st.set_version(ss(env!("CARGO_PKG_VERSION")));
    st.set_units(model(Unit::ALL.iter().map(|u| ss(u.label())).collect()));
    st.set_dirs(model(Direction::ALL.iter().map(|d| ss(d.label())).collect()));

    macro_rules! on {
        ($setter:ident, |$s:ident $(, $a:ident)*| $body:expr) => {{
            let sh = shared.clone();
            st.$setter(move |$($a),*| {
                $( let $a = $a.clone(); )*
                with(&sh, move |$s: &mut State| { $body; });
            });
        }};
    }
    on!(on_sn_entered, |s, slot, t| s.sn_entered(slot, t.as_str()));
    on!(on_search, |s, level, t| s.search(level, t.as_str()));
    on!(on_search_pick, |s, level, i| s.search_pick(level, i));
    on!(on_search_accept, |s, level| s.search_accept(level));
    on!(on_search_close, |s| s.search_close());
    on!(on_tree_filter, |s, t| {
        s.tree_filter = t.to_string();
        s.show_programs();
    });
    on!(on_tree_check, |s, i| s.tree_check(i));
    on!(on_tree_open, |s, i| s.tree_open(i));
    on!(on_tree_click, |s, i| s.tree_click(i));
    on!(on_tree_check_all, |s| s.tree_check_all());
    on!(on_tree_untick, |s| {
        s.ticked.clear();
        s.show_programs();
    });
    on!(on_tree_expand, |s, open| s.tree_expand(open));
    on!(on_tree_delete, |s| s.tree_delete_ask());
    on!(on_tree_copy, |s| s.tree_copy_ask());
    on!(on_tree_export, |s| s.tree_export());
    on!(on_tree_import, |s| s.tree_import());
    on!(on_copy_do, |s| s.copy_do());
    on!(on_reset_cycle, |s| s.reset_cycle());
    on!(on_undo_box, |s| s.undo_box());
    on!(on_trend_pick, |s, i| s.trend_pick(i));
    on!(on_chart_size, |s, id, w, h| s.chart_size(id.as_str(), w, h));
    on!(on_prog_select, |s, i| s.prog_select(i));
    on!(on_prog_new, |s| s.prog_new_ask());
    on!(on_prog_save, |s| s.prog_save());
    on!(on_prog_save_another, |s| s.prog_save_another());
    on!(on_prog_duplicate, |s| s.prog_duplicate());
    on!(on_prog_typed, |s, slot| s.prog_typed(slot));
    on!(on_prog_hits, |s, level| s.prog_hits(level));
    on!(on_prog_delete, |s| s.prog_delete_ask());
    on!(on_confirm_yes, |s| s.confirm_yes());
    on!(on_a_search, |s, t| s.a_search(t.as_str()));
    on!(on_a_pick, |s, i| s.a_pick(i));
    on!(on_a_accept, |s| s.a_accept());
    on!(on_a_close, |s| s.a_close());
    on!(on_a_pick_driver, |s, i| s.a_pick_driver(i));
    on!(on_export_csv, |s| s.export_csv());
    on!(on_export_last30, |s| s.export_last30());
    on!(on_open_data, |s| open_folder(&s.cfg.data()));
    on!(on_open_xml, |s| open_folder(&s.cfg.xml()));
    on!(on_m_view_changed, |s| s.show_raw());
    on!(on_open_logs, |s| open_folder(&s.cfg.data().join("logs")));
    on!(on_raw_clear, |s| {
        s.raw.clear();
        s.raw_dirty = true;
    });
    on!(on_s_browse_data, |s| s.browse(false));
    on!(on_s_browse_xml, |s| s.browse(true));
    on!(on_s_save, |s| s.s_save());
    on!(on_s_edited, |s| s.s_edited());
    on!(on_s_reload, |s| {
        s.show_settings();
        s.s_note("Changes undone", "info");
    });
    on!(on_login, |s| s.login());
    on!(on_confirm_no, |s| s.confirm = None);
    on!(on_m_pick_port, |s, i| s.m_port(i));
    on!(on_m_refresh, |s| s.refresh_ports());
    on!(on_m_connect, |s| {
        s.link_stopped = false;
        s.start_link();
        s.show_meter_page();
    });
    on!(on_m_disconnect, |s| s.m_disconnect());
    on!(on_m_set_follow, |s, on| s.m_setting(|c| c.auto_port = on, true));
    on!(on_m_set_unit, |s, i| s.m_setting(|c| c.meter_unit = Unit::from_index(i), false));
    on!(on_m_set_dir, |s, i| s.m_setting(|c| c.direction = Direction::ALL[i.clamp(0, 2) as usize], false));
    on!(on_m_set_demo, |s, on| s.m_setting(|c| c.set_demo(on), true));
    on!(on_m_set_device, |s, t| s.m_device(t.as_str()));
    on!(on_m_device_done, |s| s.m_device_shown());
    on!(on_m_show_key, |s, k| s.m_key(k.as_str()));
    on!(on_x_fill, |s| s.x_fill());
    on!(on_x_calc, |s| s.x_calc());
    on!(on_x_generate, |s| s.x_generate());
    on!(on_logout, |s| s.logout());

    {
        let mut s = shared.borrow_mut();
        s.show_programs();
        s.prog_new();
        s.resolve(false);
    }
    (shared, load_error)
}

/// Twenty times a second: a page that just opened is filled, and what came from the meter is worked off.
fn beat(shared: &Shared, page: String, last_page: &RefCell<String>) {
    let changed = *last_page.borrow() != page;
    if changed {
        *last_page.borrow_mut() = page;
    }
    with(shared, move |s| {
        if changed {
            s.page_opened();
        }
        s.tick();
    });
}

pub fn run(force_demo: bool) -> Result<(), String> {
    let ui = App::new().map_err(|e| e.to_string())?;
    let mut cfg = Settings::load();
    if force_demo {
        cfg.demo_for_now();
    }
    ui.global::<Theme>().set_animations(cfg.animations);
    let (shared, load_error) = build(&ui, cfg);

    // page changes come from Slint (tabs): fill the new screen
    {
        let sh = shared.clone();
        let weak = ui.as_weak();
        let last_page = Rc::new(RefCell::new(String::from("live")));
        let timer = Timer::default();
        timer.start(TimerMode::Repeated, Duration::from_millis(50), move || {
            let page = weak.upgrade().map(|u| u.global::<Store>().get_page().to_string()).unwrap_or_default();
            beat(&sh, page, &last_page);
        });
        // keep the timer alive for the whole run
        std::mem::forget(timer);
    }

    {
        let mut s = shared.borrow_mut();
        s.start_link();
        s.show_analyse();
        s.page_opened();
        if let Some(e) = load_error {
            s.toast(format!("Programs not loaded: {}", e), "ng");
        } else if let Ok((_, n @ 1..)) = programs::load_counted(&programs::file(&s.cfg.data())) {
            s.toast(format!("{} saved program{} could not be read and {} not shown", n, if n == 1 { "" } else { "s" }, if n == 1 { "is" } else { "are" }), "ng");
        }
    }
    ui.run().map_err(|e| e.to_string())?;
    shared.borrow_mut().finish_xml_at_exit();
    // stop the meter thread before the window goes away
    shared.borrow_mut().link = None;
    Ok(())
}

#[cfg(test)]
#[path = "window_tests.rs"]
mod window_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_header_says_what_is_wrong_with_the_link() {
        let bad = |t| link_short(Tone::Bad, t, "COM9");
        assert_eq!(link_short(Tone::Ok, "COM9 · 19200 8N2", "COM9"), "KTM-150 on COM9");
        assert_eq!(bad("COM9 not found · meter unplugged?"), "COM9 not found");
        assert_eq!(bad("COM9 is in use by another program"), "COM9 is in use");
        assert_eq!(bad("COM9 lost: Device not configured (os error 6)"), "COM9 lost");
        assert_eq!(bad("COM9: Invalid argument"), "COM9 does not open");
        assert_eq!(bad("No COM port · pick one on the Torque Meter tab"), "No COM port");
        assert_eq!(link_short(Tone::Demo, "Demo meter · no hardware", "DEMO"), "Demo meter");
        assert_eq!(link_short(Tone::Wait, "Disconnected · press Connect on the Torque Meter tab", ""), "Disconnected");
        assert_eq!(link_short(Tone::Wait, "Opening COM9", ""), "Opening COM9");
    }
}
