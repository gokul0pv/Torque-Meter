//! Tests that drive the real window and its state as an operator and the meter do: SNs typed with
//! real keys, readings sent as the meter's own lines, files read back from the disk. They ask only
//! for what an operator relies on (counted or not, verdict, SNs, jig, files), never for positions
//! or colours, so a new look does not break them.
//!
//! No meter link, no file dialog, no sleeps: the window's clock is moved by hand.

use super::*;
use slint::platform::software_renderer::{MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use std::cell::Cell;
use std::sync::Once;

thread_local! {
    static CLOCK: Cell<u64> = const { Cell::new(0) };
    static LAST_WINDOW: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
}

#[path = "e2e_tests.rs"]
mod e2e;

struct Headless;

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        let w = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
        LAST_WINDOW.with(|l| *l.borrow_mut() = Some(w.clone()));
        Ok(w)
    }

    fn duration_since_start(&self) -> Duration {
        Duration::from_millis(CLOCK.with(Cell::get))
    }
}

/// An empty folder for one test, removed at its end.
struct Folder(PathBuf);

impl std::ops::Deref for Folder {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn folder(name: &str) -> Folder {
    static HOME: Once = Once::new();
    let base = std::env::temp_dir().join(format!("stm_window_tests_{}", std::process::id()));
    // a pick on Live saves the settings file: never beside the test program
    HOME.call_once(|| std::env::set_var("SMART_TORQUE_HOME", base.join("home")));
    let dir = base.join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    Folder(dir)
}

fn settings(dir: &Path) -> Settings {
    Settings { data_dir: dir.join("data").display().to_string(), xml_dir: dir.join("xml").display().to_string(), demo: false, ..Settings::default() }
}

/// 8.00 within 7.00 … 9.00 lbf·in for every screwdriver.
fn prog(station: &str, jig: &str, drivers: u32, count: u32) -> Program {
    let more = vec![Torque { set: 8.0, max: 9.0, low: 7.0 }; drivers as usize - 1];
    Program { bu: "CISCO".into(), model: "FIC30480".into(), station: station.into(), unit: Unit::LbfIn, set: 8.0, max: 9.0, low: 7.0, more, count, jig: jig.into(), drivers }
}

/// The line the KTM-150 sends (see frame.rs); `rec` is "" for a live peak.
fn meter_line(rec: &str, value: &str) -> String {
    let (sign, digits) = value.strip_prefix('-').map(|d| ('-', d)).unwrap_or(('+', value));
    format!("\x18{:3}\x0e {}{:>5} \x0f      \r", rec, sign, digits)
}

fn orders(n: usize) -> Vec<Vec<usize>> {
    if n == 0 {
        return vec![vec![]];
    }
    let shorter = orders(n - 1);
    shorter.iter().flat_map(|o| (0..n).map(move |at| { let mut o = o.clone(); o.insert(at, n - 1); o })).collect()
}

/// The elements of one `<LogEntry>` in file order, as an XML reader gives them.
fn elements(entry: &str) -> Vec<(String, String)> {
    let body = entry.trim().strip_prefix("<LogEntry>").and_then(|e| e.strip_suffix("</LogEntry>")).expect("one LogEntry");
    body.trim().split("\r\n").map(|l| {
        let (name, rest) = l.strip_prefix('<').and_then(|l| l.split_once('>')).unwrap_or_else(|| panic!("element: {}", l));
        let text = rest.strip_suffix(&format!("</{}>", name)).unwrap_or_else(|| panic!("end of {}: {}", name, l));
        (name.to_string(), text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&"))
    }).collect()
}

/// What the XML has after Device: torque, readings and average of screwdrivers 2 and 3 (None: not
/// used), each one's own result, then the SN and all the same of screwdriver 4.
fn more_elements(rows: [Option<([&str; 3], &[&str], &str)>; 3], status: [&str; 4], sn4: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let result = |out: &mut Vec<(String, String)>, tail: &str, v: &str| out.push((format!("Screwdriver_Status{}", tail), v.to_string()));
    for (r, d) in rows.iter().zip(["2", "3", "4"]) {
        if d == "4" {
            for (tail, v) in ["", "_2", "_3"].iter().zip(status) {
                result(&mut out, tail, v);
            }
            out.push(("Screwdriver_SN_4".into(), sn4.into()));
        }
        let mut put = |name: &str, v: &str| out.push((format!("{}_{}", name, d), v.to_string()));
        for (k, name) in ["Set_Torque", "Hi_Torque", "Low_Torque"].iter().enumerate() {
            put(name, r.map_or("", |r| r.0[k]));
        }
        for (k, name) in ["Torque_1st", "Torque_2nd", "Torque_3rd", "Torque_4th", "Torque_5th"].iter().enumerate() {
            put(name, r.and_then(|r| r.1.get(k).copied()).unwrap_or(""));
        }
        put("Average_Torque", r.map_or("", |r| r.2));
    }
    result(&mut out, "_4", status[3]);
    out
}

fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

struct Win {
    ui: App,
    s: Shared,
    win: Rc<MinimalSoftwareWindow>,
    /// the picture on screen; each draw only repaints what changed
    pixels: RefCell<Vec<PremultipliedRgbaColor>>,
    load_error: Option<String>,
}

impl Win {
    /// The program started on what `cfg`'s folders hold, as `run` does but without the meter link.
    fn open(cfg: Settings) -> Win {
        let _ = slint::platform::set_platform(Box::new(Headless)); // once in each test's thread
        let ui = App::new().unwrap();
        let win = LAST_WINDOW.with(|l| l.borrow_mut().take()).unwrap();
        let (s, load_error) = build(&ui, cfg);
        s.borrow_mut().link_stopped = true;
        ui.show().unwrap();
        win.dispatch_event(WindowEvent::WindowActiveChanged(true));
        let w = Win { ui, s, win, pixels: RefCell::default(), load_error };
        w.size(1000, 620);
        w.page("live");
        w
    }

    /// With these programs saved in an empty folder.
    fn with(name: &str, programs: &[Program]) -> (Win, Folder) {
        let dir = folder(name);
        let cfg = settings(&dir);
        programs::save(&cfg.data(), programs).unwrap();
        (Win::open(cfg), dir)
    }

    fn st(&self) -> Store<'_> {
        self.ui.global::<Store>()
    }

    fn size(&self, w: u32, h: u32) {
        if self.win.size() == slint::PhysicalSize::new(w, h) && !self.pixels.borrow().is_empty() {
            return;
        }
        *self.pixels.borrow_mut() = vec![PremultipliedRgbaColor::default(); (w * h) as usize];
        self.win.set_size(slint::PhysicalSize::new(w, h));
        self.win.request_redraw();
        self.pump();
    }

    fn draw(&self) {
        let width = self.win.size().width as usize;
        self.win.draw_if_needed(|r| { r.render(&mut self.pixels.borrow_mut(), width); });
    }

    /// Lets the window work off everything that waits: timers, animations, layout, focus.
    fn pump(&self) {
        for _ in 0..3 {
            CLOCK.with(|c| c.set(c.get() + 400));
            slint::platform::update_timers_and_animations();
            self.draw();
        }
    }

    fn page(&self, name: &str) {
        self.st().set_page(name.into());
        self.s.borrow_mut().page_opened();
        self.pump();
    }

    /// Picks a station in Live's search list, as the operator does.
    fn station(&self, name: &str) {
        self.st().invoke_search(2, name.into());
        let at = self.s.borrow().search_hits.iter().position(|h| h == name).unwrap_or_else(|| panic!("{} is not in the list", name));
        self.st().invoke_search_pick(2, at as i32);
        self.pump();
        assert_eq!(self.st().get_station_text(), name);
    }

    /// Real keys, to whatever has the cursor.
    fn keys(&self, text: &str) {
        for c in text.chars() {
            let k = SharedString::from(c);
            self.win.dispatch_event(WindowEvent::KeyPressed { text: k.clone() });
            self.win.dispatch_event(WindowEvent::KeyReleased { text: k });
        }
        self.pump();
    }

    /// Types an SN in box `i` with the keyboard; it replaces what the box shows.
    fn type_sn(&self, i: usize, sn: &str, enter: bool) {
        self.s.borrow().focus_sn(i);
        self.pump();
        self.keys(sn);
        if enter {
            self.keys("\n");
        }
    }

    fn type_all(&self, sns: &[String]) {
        for (i, sn) in sns.iter().enumerate() {
            self.st_sn(i, sn);
        }
    }

    /// Puts text in a box without keys (quicker, where the typing is not what is tested).
    fn st_sn(&self, i: usize, sn: &str) {
        let st = self.st();
        [Store::set_sn_text_1, Store::set_sn_text_2, Store::set_sn_text_3, Store::set_sn_text_4][i](&st, sn.into());
    }

    fn boxes(&self) -> [String; 4] {
        let st = self.st();
        [st.get_sn_text_1(), st.get_sn_text_2(), st.get_sn_text_3(), st.get_sn_text_4()].map(String::from)
    }

    fn taken(&self) -> [String; 4] {
        let st = self.st();
        [st.get_sn_taken_1(), st.get_sn_taken_2(), st.get_sn_taken_3(), st.get_sn_taken_4()].map(String::from)
    }

    fn status(&self) -> String {
        self.st().get_status_text().into()
    }

    /// The finished cycle's result, "" while none is finished.
    fn verdict(&self) -> &'static str {
        match &self.s.borrow().cycle.done {
            Some(o) if o.ok => "OK",
            Some(_) => "NG",
            None => "",
        }
    }

    /// Cycles finished, readings in the running one.
    fn progress(&self) -> (usize, usize) {
        let s = self.s.borrow();
        (s.history.len() + s.xml_wait.len(), if s.cycle.running() { s.cycle.values.len() } else { 0 })
    }

    /// One line from the meter thread, received at `at`.
    fn line(&self, rec: &str, value: &str, at: Instant) {
        let text = meter_line(rec, value);
        let bytes = text.as_bytes().to_vec();
        self.s.borrow().tx.send(Event::Line { wall: Local::now(), at, text, bytes }).unwrap();
    }

    /// A peak the meter sent a second ago (its hold time is over). True when it was counted.
    fn read(&self, value: &str) -> bool {
        let before = self.progress();
        self.line("", value, Instant::now() - Duration::from_secs(1));
        self.s.borrow_mut().tick();
        assert_eq!(self.st().get_lcd(), value, "every live line is shown as the last value");
        let after = self.progress();
        assert!(after == before || after == (before.0, before.1 + 1) || after == (before.0 + 1, 0), "{:?} -> {:?}", before, after);
        after != before
    }

    /// Waits until the XML writer answered for every cycle.
    fn written(&self) {
        while !self.s.borrow().xml_wait.is_empty() {
            let d = self.s.borrow().xml_done.recv_timeout(Duration::from_secs(20)).expect("the XML writer answers");
            self.s.borrow_mut().on_xml_done(d);
        }
    }

    fn cycle(&self, sns: &[String], values: &[&str]) {
        self.type_all(sns);
        let (cycles, _) = self.progress();
        // the same readings for every screwdriver
        let need = self.s.borrow().sn_need();
        for _ in 0..need {
            for v in values {
                assert!(self.read(v), "{} counted: {}", v, self.status());
            }
        }
        assert_eq!(self.progress(), (cycles + 1, 0), "the cycle is finished");
        self.written();
    }

    fn last(&self) -> Record {
        self.s.borrow().history.last().unwrap().clone()
    }

    /// How many cycles Live's chart shows (the first screwdriver's): a point for each.
    fn chart_cycles(&self) -> usize {
        self.st().get_trends().row_data(0).unwrap().run.dots.row_count()
    }

    /// The CSV Live's download writes for the station selected now, without its header.
    fn live_csv(&self, dir: &Path) -> Vec<Record> {
        let out = dir.join("last30.csv");
        let key = self.s.borrow().program().unwrap().title();
        self.s.borrow_mut().save_csv(&out, &key, LIVE_CYCLES);
        let text = std::fs::read_to_string(&out).unwrap();
        let (header, rows) = text.split_once("\r\n").unwrap();
        assert_eq!(header.trim_start_matches('\u{feff}'), history::HEADER);
        rows.lines().map(|l| history::parse_row(l).unwrap_or_else(|| panic!("row: {}", l))).collect()
    }
}

fn names(tag: &str, need: usize) -> Vec<String> {
    (1..=need).map(|i| format!("{}-{}", tag, i)).collect()
}

// ---------------------------------------------------------------------- the interlock

#[test]
fn no_reading_counts_until_every_sn_is_in() {
    every_order("orders", 1..=3);
}

#[test]
fn no_reading_counts_until_all_four_sns_are_in() {
    every_order("orders_four", 4..=4);
}

fn every_order(folder: &str, needs: std::ops::RangeInclusive<usize>) {
    let (w, _dir) = Win::with(folder, &[prog("S1", "J1", 1, 2), prog("S2", "J2", 2, 2), prog("S3", "J3", 3, 2), prog("S4", "J4", 4, 2)]);
    assert!(!w.read("8.0"), "no station picked");
    let mut n = 0;
    for need in needs {
        w.station(&format!("S{}", need));
        assert_eq!(w.st().get_sn_count(), need as i32);
        for order in orders(need) {
            // Enter after no box, after every box, after all but the last
            for enters in [0, need, need - 1] {
                n += 1;
                let sns = names(&format!("SN{}", n), need);
                for (step, &slot) in order.iter().enumerate() {
                    assert!(!w.read("8.0"), "{:?} step {}: counted with {:?}", order, step, w.boxes());
                    w.type_sn(slot, &sns[slot], step < enters);
                    assert_eq!(w.boxes()[slot], sns[slot], "{:?}: typed with the keyboard", order);
                }
                assert!(w.read("8.0"), "{:?}: {}", order, w.status());
                assert_eq!(w.taken()[..need], sns[..], "{:?}", order);
                assert!(w.read("8.2"));
                for _ in 1..need {
                    assert!(w.read("8.1") && w.read("8.3"));
                }
                w.written();
                assert_eq!((w.verdict(), w.boxes()), ("OK", Default::default()), "boxes ready for the next part");
                assert_eq!(w.taken(), <[String; 4]>::default());
                let r = w.last();
                assert_eq!((r.sns, r.drivers, r.jig, r.values), (sns, need as u32, format!("J{}", need), vec![8.0, 8.2]));
            }
        }
    }
    assert_eq!(w.progress(), (n, 0));
}

#[test]
fn one_screwdriver_cannot_stand_for_two() {
    let (w, _dir) = Win::with("duplicates", &[prog("S2", "", 2, 1), prog("S3", "", 3, 1), prog("S4", "", 4, 1)]);
    for (need, a, b) in [(2, 0, 1), (3, 0, 1), (3, 0, 2), (3, 1, 2), (4, 0, 3), (4, 1, 3), (4, 2, 3)] {
        w.station(&format!("S{}", need));
        for (first, second) in [(a, b), (b, a)] {
            // typed only: the reading finds it, whatever the case and the spaces
            let mut sns = names("ok", need);
            sns[first] = "KTM-7".into();
            sns[second] = " ktm-7 ".into();
            w.type_all(&sns);
            assert!(!w.read("8.0"), "{:?}", sns);
            assert!(w.boxes()[second].trim() == "ktm-7", "nothing typed is thrown away");
            // with Enter: refused at once, the box is emptied and not taken
            w.type_all(&names("ok", need));
            w.type_sn(first, "KTM-7", true);
            w.type_sn(second, "ktm-7", true);
            assert_eq!((w.boxes()[second].as_str(), w.taken()[second].as_str()), ("", ""));
            assert!(!w.read("8.0"));
            w.type_sn(second, "KTM-8", true);
            for _ in 0..need {
                assert!(w.read("8.0"), "{}", w.status());
            }
            w.written();
            assert_eq!((w.last().sns[first].as_str(), w.last().sns[second].as_str()), ("KTM-7", "KTM-8"));
        }
    }
}

#[test]
fn empty_blank_and_too_long_sns_do_not_count() {
    let (w, _dir) = Win::with("bad_sns", &[prog("S2", "", 2, 1)]);
    let long = "x".repeat(sn::MAX_LEN + 1);
    for bad in ["", "   ", "\t", long.as_str()] {
        for slot in 0..2 {
            let mut sns = names("A", 2);
            sns[slot] = bad.into();
            w.type_all(&sns);
            assert!(!w.read("8.0"), "{:?}", sns);
        }
    }
    let longest = "x".repeat(sn::MAX_LEN);
    w.cycle(&[longest.clone(), "B".into()], &["8.0"]);
    assert_eq!(w.last().sns, vec![longest, "B".into()]);
}

#[test]
fn an_sn_changed_in_mid_cycle_is_refused() {
    let (w, _dir) = Win::with("mid_cycle", &[prog("S1", "", 1, 5), prog("S2", "", 2, 5), prog("S3", "", 3, 5), prog("S4", "", 4, 5)]);
    for need in 1..=4 {
        w.station(&format!("S{}", need));
        let sns = names("RUN", need);
        w.type_all(&sns);
        assert!(w.read("8.0"));
        for slot in 0..need {
            w.type_sn(slot, "OTHER", false);
            assert!(!w.read("8.1"), "box {} of {}", slot + 1, need);
            assert_eq!(w.boxes()[..need], sns[..], "the cycle's SN is back");
            w.type_sn(slot, "OTHER", true);
            assert_eq!((&w.boxes()[..need], &w.taken()[..need]), (&sns[..], &sns[..]));
            assert_eq!(w.progress().1, 1);
        }
        for v in ["8.2", "8.3", "8.4", "8.5"].iter().chain(["8.0"; 5].iter().cycle().take(5 * (need - 1))) {
            assert!(w.read(v));
        }
        w.written();
        assert_eq!((w.last().sns, w.last().values), (sns, vec![8.0, 8.2, 8.3, 8.4, 8.5]));
    }
}

#[test]
fn sns_typed_ahead_after_a_finished_cycle() {
    let (w, _dir) = Win::with("ahead", &[prog("S3", "", 3, 2)]);
    w.station("S3");
    w.cycle(&names("ONE", 3), &["8.0", "9.5"]);
    assert_eq!(w.verdict(), "NG");
    for (slot, sn) in names("TWO", 3).iter().enumerate() {
        assert!(!w.read("8.0"), "{} of 3 typed", slot);
        assert_eq!(w.verdict(), "NG", "the last verdict stays until a reading counts");
        w.type_sn(slot, sn, false);
    }
    assert!(w.read("8.0"));
    assert_eq!((w.verdict(), w.progress()), ("", (1, 1)));
    for _ in 1..6 {
        assert!(w.read("8.0"));
    }
    w.written();
    let sns: Vec<Vec<String>> = w.s.borrow().history.iter().map(|r| r.sns.clone()).collect();
    assert_eq!(sns, vec![names("ONE", 3), names("TWO", 3)]);
}

#[test]
fn undo_and_reset() {
    let (w, _dir) = Win::with("undo", &[prog("S1", "", 1, 2)]);
    w.station("S1");
    w.type_sn(0, "A", true);
    assert!(w.read("9.9"));
    w.st().invoke_undo_box();
    assert_eq!(w.progress(), (0, 0));
    assert!(w.read("9.8"));
    w.st().invoke_reset_cycle();
    assert_eq!((w.progress(), w.boxes()[0].as_str()), ((0, 0), "A"));
    assert!(w.read("8.0") && w.read("8.1"));
    w.st().invoke_undo_box();
    w.written();
    assert_eq!((w.last().values, w.verdict()), (vec![8.0, 8.1], "OK"), "a finished cycle is not undone");
}

// ---------------------------------------------------------------------- what the meter sends

#[test]
fn every_live_line_is_shown_counted_or_not() {
    let (w, _dir) = Win::with("lines", &[prog("S1", "", 1, 2), prog("S2", "", 2, 2)]);
    // `read` itself checks the value shown
    assert!(!w.read("5.1"), "no station");
    w.station("S1");
    assert!(!w.read("5.2"), "no SN");
    w.type_sn(0, "A", false);
    assert!(!w.read("-5.3"), "the direction that is not counted");
    assert!(w.read("8.4"));
    w.type_sn(0, "B", false);
    assert!(!w.read("8.5"), "SN changed");
    assert!(w.read("150.0"), "out of the limits is still a reading");
    w.written();
    assert_eq!((w.verdict(), w.last().values), ("NG", vec![8.4, 150.0]));
    // a stored record is shown as such and never counted
    w.type_sn(0, "C", false);
    let before = w.progress();
    w.line("007", "8.6", Instant::now());
    w.s.borrow_mut().tick();
    assert!(w.st().get_lcd_mem() && w.st().get_lcd().contains("8.6"), "{}", w.st().get_lcd());
    assert_eq!(w.progress(), before);
    // a line that is no reading changes nothing
    let shown = w.st().get_lcd();
    w.s.borrow_mut().on_event(Event::Line { wall: Local::now(), at: Instant::now(), text: "garbage\r".into(), bytes: b"garbage\r".to_vec() });
    assert_eq!((w.st().get_lcd(), w.progress()), (shown, before));
}

#[test]
fn a_peak_counts_after_the_hold_and_a_stream_never() {
    let (w, _dir) = Win::with("hold", &[prog("S1", "", 1, 5)]);
    w.station("S1");
    w.type_sn(0, "A", true);
    // the line only just came: shown at once, counted when 300 ms passed without another
    w.line("", "8.1", Instant::now() + Duration::from_secs(60));
    w.s.borrow_mut().tick();
    assert_eq!((w.st().get_lcd().as_str(), w.progress().1), ("8.1", 0));
    w.s.borrow_mut().pending.as_mut().unwrap().at = Instant::now() - HOLD;
    w.s.borrow_mut().tick();
    assert_eq!(w.progress().1, 1);
    // the window was busy: lines exactly the hold time apart all count
    let t = Instant::now() - Duration::from_secs(10);
    w.line("", "8.2", t);
    w.line("", "8.3", t + HOLD);
    w.s.borrow_mut().tick();
    assert_eq!((w.progress().1, w.s.borrow().cycle.values.clone()), (3, vec![8.1, 8.2, 8.3]));
    // closer together it is a stream: none counts, the last one is shown
    let t = Instant::now() - Duration::from_secs(5);
    for (i, v) in ["1.0", "2.0", "3.0", "4.0"].iter().enumerate() {
        w.line("", v, t + (HOLD - Duration::from_millis(1)) * i as u32);
    }
    w.s.borrow_mut().tick();
    assert_eq!((w.st().get_lcd().as_str(), w.progress().1), ("4.0", 3));
    // once it is quiet, peaks count again
    assert!(w.read("8.4") && w.read("8.5"));
    w.written();
    assert_eq!(w.last().values, vec![8.1, 8.2, 8.3, 8.4, 8.5]);
}

#[test]
fn a_reading_is_judged_in_the_programs_unit() {
    let dir = folder("units");
    let cfg = Settings { meter_unit: Unit::Nm, ..settings(&dir) };
    programs::save(&cfg.data(), &[prog("S1", "", 1, 2)]).unwrap();
    let w = Win::open(cfg);
    w.station("S1");
    // 1 N·m is 8.8507 lbf·in
    w.cycle(&names("A", 1), &["0.90", "1.02"]);
    assert_eq!((w.last().values, w.last().ok), (vec![7.97, 9.03], false));
}

// ---------------------------------------------------------------------- stations

#[test]
fn stations_in_any_order_keep_their_own_jig_boxes_and_cycles() {
    let list: Vec<Program> = ["A", "B", "C", "D", "E", "F"].iter().zip([1, 2, 3, 1, 2, 3]).map(|(s, d)| prog(s, if *s == "D" { "" } else { s }, d, 1)).collect();
    let list: Vec<Program> = list.into_iter().map(|p| Program { jig: if p.jig.is_empty() { p.jig } else { format!("JIG-{}", p.jig) }, ..p }).collect();
    let (w, dir) = Win::with("stations", &list);
    let mut want: HashMap<String, Vec<Vec<String>>> = HashMap::new();
    for (round, order) in ["ABCDEF", "FEDCBA", "CABDFE"].iter().enumerate() {
        for name in order.chars().map(String::from) {
            let p = list.iter().find(|p| p.station == name).unwrap();
            let need = p.drivers as usize;
            w.station(&name);
            let shown = w.st().get_jig_text();
            assert!(if p.jig.is_empty() { !shown.contains("JIG-") } else { shown == p.jig.as_str() }, "{}: {}", name, shown);
            assert_eq!((w.st().get_sn_count() as usize, w.boxes()), (need, Default::default()), "{}", name);
            assert_eq!(w.live_csv(&dir).len(), round, "{}: only its own cycles", name);
            assert_eq!((w.st().get_trend_any(), w.chart_cycles()), (round > 0, round), "{}", name);
            let sns = names(&format!("{}{}", name, round), need);
            w.cycle(&sns, &["8.0"]);
            assert_eq!((w.last().station, w.last().jig, w.last().drivers), (name.clone(), p.jig.clone(), p.drivers));
            want.entry(name.clone()).or_default().push(sns);
            assert_eq!(w.chart_cycles(), round + 1, "{}: the new cycle is on the chart", name);
            let rows = w.live_csv(&dir);
            assert!(rows.iter().all(|r| r.station == name));
            assert_eq!(rows.into_iter().map(|r| r.sns).collect::<Vec<_>>(), want[&name]);
        }
    }
}

#[test]
fn switching_station_drops_hidden_sns_and_the_half_done_cycle() {
    let (w, _dir) = Win::with("switching", &[prog("S1", "J1", 1, 2), prog("S3", "J3", 3, 2)]);
    w.station("S3");
    w.type_all(&names("A", 3));
    assert!(w.read("8.0"));
    w.station("S1");
    assert_eq!((w.progress(), w.boxes()), ((0, 0), ["A-1".into(), String::new(), String::new(), String::new()]));
    w.station("S3");
    assert!(!w.read("8.0"), "the SNs nobody saw are gone");
    w.type_all(&names("B", 3));
    for _ in 0..3 {
        assert!(w.read("8.0") && w.read("8.1"));
    }
    w.written();
    assert_eq!((w.progress().0, w.last().sns), (1, names("B", 3)));
}

#[test]
fn the_last_thirty_cycles_of_a_station_and_a_restart() {
    let list = [prog("S1", "J1", 1, 1), prog("S2", "J2", 2, 1), prog("S3", "J3", 3, 1), prog("NEW", "", 1, 1)];
    let (w, dir) = Win::with("thirty", &list);
    w.size(1366, 768);
    let mut want: HashMap<String, Vec<(Vec<String>, f64)>> = HashMap::new();
    // 34 rounds over three stations; every cycle has its own SNs and torque
    for round in 0..34 {
        for (k, p) in list[..3].iter().enumerate() {
            w.s.borrow_mut().pick_value(2, p.station.clone());
            let sns = names(&format!("{}-{}", p.station, round), p.drivers as usize);
            let v = 700 + 3 * round + k;
            w.cycle(&sns, &[&format!("{}.{:02}", v / 100, v % 100)]);
            want.entry(p.station.clone()).or_default().push((sns, v as f64 / 100.0));
        }
    }
    // (SNs, average) as the CSV has them
    let rows = |w: &Win| w.live_csv(&dir).into_iter().map(|r| (r.sns, r.ave)).collect::<Vec<_>>();
    for p in &list[..3] {
        w.station(&p.station);
        assert!(w.st().get_trend_any());
        assert_eq!(w.chart_cycles(), 30);
        assert_eq!(rows(&w), want[&p.station][4..], "the newest 30, oldest first");
    }
    // one more: the oldest drops off the CSV, not out of the history
    w.cycle(&names("LAST", 3), &["8.99"]);
    want.get_mut("S3").unwrap().push((names("LAST", 3), 8.99));
    assert_eq!((rows(&w), w.chart_cycles()), (want["S3"][5..].to_vec(), 30));
    let saved = history::load_all(&w.s.borrow().cfg.data());
    assert_eq!(saved.iter().filter(|r| r.station == "S3").map(|r| (r.sns.clone(), r.ave)).collect::<Vec<_>>(), want["S3"]);
    assert_eq!(saved.len(), 34 * 3 + 1);
    w.station("NEW");
    assert!(!w.st().get_trend_any() && w.chart_cycles() == 0 && rows(&w).is_empty());

    w.station("S3");
    let cfg = w.s.borrow().cfg.clone();
    let again = Win::open(cfg);
    again.size(1366, 768);
    assert_eq!((again.st().get_station_text().as_str(), again.st().get_jig_text().as_str(), again.st().get_sn_count()), ("S3", "J3", 3), "the station is remembered");
    for p in &list[..3] {
        again.station(&p.station);
        assert_eq!(again.chart_cycles(), 30);
        assert_eq!(rows(&again), want[&p.station][want[&p.station].len() - 30..]);
    }
}

// ---------------------------------------------------------------------- files

#[test]
fn the_xml_holds_what_was_entered() {
    let dir = folder("xml");
    let cfg = Settings { xml_ok_only: false, device: "KTM-150".into(), ..settings(&dir) };
    let list = [prog("S 1", "JIG & CO <1>", 1, 1), prog("S 2", "", 2, 3), prog("S 3", "J3", 3, 5), prog("S 4", "J4", 4, 2)];
    programs::save(&cfg.data(), &list).unwrap();
    let w = Win::open(cfg);
    let sns = [vec!["A&B<1>".to_string()], names("two", 2), names("three", 3), names("four", 4)];
    let values: [&[&str]; 4] = [&["8.0"], &["8.0", "8.2", "7.9"], &["8.0", "8.0", "8.0", "8.0", "6.9"], &["8.0", "8.3"]];
    let results = [("8.00", "OK"), ("8.03", "OK"), ("7.78", "NG"), ("8.15", "OK")];
    for (i, p) in list.iter().enumerate() {
        w.station(&p.station);
        w.cycle(&sns[i], values[i]);
        w.cycle(&names("again", i + 1), values[i]);
        let r = &w.s.borrow().history[2 * i];
        let file = dir.join("xml").join(format!("{}.xml", p.station));
        let entries = xmlout::entries(&file).unwrap();
        assert_eq!(entries.len(), 2, "one more entry in the station's file");
        let sn = |k: usize| sns[i].get(k).map(String::as_str).unwrap_or("");
        let torque = |k: usize| values[i].get(k).map(|v| format!("{}0", v)).unwrap_or_default();
        let (drivers, count) = ((i + 1).to_string(), format!("{0}/{0}", p.count));
        let time = r.time.format("%Y-%m-%d %H:%M:%S").to_string();
        let (sh, sd) = Settings::default().shift.at(r.time);
        let shown: Vec<String> = (0..p.count as usize).map(torque).collect();
        let shown: Vec<&str> = shown.iter().map(String::as_str).collect();
        let more = |d: usize| (d <= i).then_some((["8.00", "9.00", "7.00"], &shown[..], results[i].0));
        let own = |d: usize| if d <= i { results[i].1 } else { "" };
        let first = pairs(&[
            ("BU", "CISCO"), ("Model", "FIC30480"), ("Station", &p.station), ("Jig_Name", &p.jig), ("No_of_Screwdriver", &drivers),
            ("Screwdriver_SN", sn(0)), ("Screwdriver_SN_2", sn(1)), ("Screwdriver_SN_3", sn(2)),
            ("Torque_Unit", "lbf.in"), ("Set_Torque", "8.00"), ("Hi_Torque", "9.00"), ("Low_Torque", "7.00"), ("No_of_Count", &count),
            ("Torque_1st", &torque(0)), ("Torque_2nd", &torque(1)), ("Torque_3rd", &torque(2)), ("Torque_4th", &torque(3)), ("Torque_5th", &torque(4)),
            ("Average_Torque", results[i].0), ("Status", results[i].1), ("Shift", &sh), ("Shift_Date", &sd), ("Date_Time", &time), ("Device", "KTM-150"),
        ]);
        assert_eq!(elements(&entries[0]), [first, more_elements([more(1), more(2), more(3)], [own(0), own(1), own(2), own(3)], sn(3))].concat());
        assert_eq!(r.xml, format!("{}.xml", p.station));
    }
}

#[test]
fn ng_writes_no_xml_unless_asked_and_a_lost_folder_loses_nothing() {
    let (w, dir) = Win::with("xml_folder", &[prog("S1", "", 1, 1)]);
    w.station("S1");
    let file = dir.join("xml").join("S1.xml");
    w.cycle(&names("NG", 1), &["9.5"]);
    assert!(!file.exists() && w.last().xml.is_empty() && !w.last().ok);
    // something else is where the XML folder should be
    let _ = std::fs::remove_dir_all(dir.join("xml"));
    std::fs::write(dir.join("xml"), "x").unwrap();
    w.cycle(&names("KEPT", 1), &["8.0"]);
    assert!(w.last().xml.contains("NOT SAVED"), "{}", w.last().xml);
    std::fs::remove_file(dir.join("xml")).unwrap();
    w.cycle(&names("SENT", 1), &["8.1"]);
    let sns: Vec<String> = xmlout::entries(&file).unwrap().iter().map(|e| elements(e)[5].1.clone()).collect();
    assert_eq!(sns, ["KEPT-1", "SENT-1"]);
}

#[test]
fn the_dummy_xml_holds_what_was_typed() {
    let (w, dir) = Win::with("dummy", &[prog("REAL", "J-REAL", 2, 1)]);
    w.station("REAL");
    w.type_all(&names("LIVE", 2));
    w.page("dummy");
    w.st().invoke_x_fill();
    let st = w.st();
    assert_eq!([st.get_x_station(), st.get_x_jig()], ["REAL", "J-REAL"]);
    assert_eq!(x_rows(&st).iter().map(|r| r.sn.to_string()).collect::<Vec<_>>(), ["LIVE-1", "LIVE-2", "", ""]);
    assert_eq!(st.get_x_drivers(), 1);
    for need in 1..=4 {
        st.set_x_bu("BU-X".into());
        st.set_x_model("M-X".into());
        st.set_x_station(format!("X{}", need).into());
        st.set_x_jig("JIG-X".into());
        st.set_x_drivers(need - 1);
        // text in a box the page does not show stays out of the file
        st.set_x_unit(Unit::LbfIn.index() as i32);
        st.set_x_count(1);
        let row = |sn: &str, t: [&str; 3], v: [&str; 2], ave: &str| DummyData {
            sn: sn.into(), set: t[0].into(), hi: t[1].into(), low: t[2].into(), v1: v[0].into(), v2: v[1].into(), v3: "1".into(), ave: ave.into(), ..Default::default()
        };
        st.set_x_rows(model(vec![
            row("X-1", ["8", "9", "7"], ["8", "8,5"], "8.25"),
            row("X-2", ["12", "13", "11"], ["12", "12.2"], "12.1"),
            row("X-3", ["4", "5", "3"], ["4", "6"], "5"),
            row("X-4", ["20", "21", "19"], ["20", "20.5"], "20.25"),
        ]));
        st.set_x_status("OK".into());
        st.set_x_date("2026-12-11".into());
        st.set_x_time("14:05:00".into());
        st.set_x_shift("A".into());
        st.set_x_sdate("2026-12-11".into());
        st.set_x_device("DEV".into());
        let file = dir.join(format!("X{}.xml", need));
        w.s.borrow_mut().x_generate_to(Some(file.clone()));
        let entries = xmlout::entries(&file).unwrap();
        assert_eq!(entries.len(), 1, "{}", st.get_x_note());
        let (station, drivers) = (format!("X{}", need), need.to_string());
        let sn = |i: i32, t: &'static str| if i <= need { t } else { "" };
        let first = pairs(&[
            ("BU", "BU-X"), ("Model", "M-X"), ("Station", &station), ("Jig_Name", "JIG-X"), ("No_of_Screwdriver", &drivers),
            ("Screwdriver_SN", "X-1"), ("Screwdriver_SN_2", sn(2, "X-2")), ("Screwdriver_SN_3", sn(3, "X-3")),
            ("Torque_Unit", "lbf.in"), ("Set_Torque", "8.00"), ("Hi_Torque", "9.00"), ("Low_Torque", "7.00"), ("No_of_Count", "2/2"),
            ("Torque_1st", "8.00"), ("Torque_2nd", "8.50"), ("Torque_3rd", ""), ("Torque_4th", ""), ("Torque_5th", ""),
            ("Average_Torque", "8.25"), ("Status", "OK"), ("Shift", "A"), ("Shift_Date", "2026-12-11"), ("Date_Time", "2026-12-11 14:05:00"), ("Device", "DEV"),
        ]);
        let (b, c) = ((["12.00", "13.00", "11.00"], &["12.00", "12.20"][..], "12.10"), (["4.00", "5.00", "3.00"], &["4.00", "6.00"][..], "5.00"));
        let d = (["20.00", "21.00", "19.00"], &["20.00", "20.50"][..], "20.25");
        let more = more_elements([(need >= 2).then_some(b), (need >= 3).then_some(c), (need >= 4).then_some(d)], ["OK", sn(2, "OK"), sn(3, "NG"), sn(4, "OK")], sn(4, "X-4"));
        assert_eq!(elements(&entries[0]), [first, more].concat());
    }
    // it never takes the place of results that were not picked up yet, and is no cycle itself
    w.page("live");
    w.cycle(&names("LIVE", 2), &["8.0"]);
    let real = dir.join("xml").join("REAL.xml");
    let before = std::fs::read(&real).unwrap();
    w.s.borrow_mut().x_generate_to(Some(real.clone()));
    assert_eq!(std::fs::read(&real).unwrap(), before);
    assert_eq!(w.progress(), (1, 0));
}

#[test]
fn the_dummy_form_never_mixes_two_stations() {
    let (w, _dir) = Win::with("dummy_mix", &[prog("A", "J-A", 1, 1), prog("B", "J-B", 1, 1), prog("C", "J-C", 2, 1)]);
    let filled = |station: &str| {
        w.page("live");
        w.station(station);
        w.page("dummy");
        w.st().invoke_x_fill();
        let st = w.st();
        let r = x_rows(&st)[0].clone();
        [st.get_x_station(), st.get_x_jig(), r.sn, r.v1, st.get_x_status()].map(String::from)
    };
    w.station("A");
    w.cycle(&names("DRIVER-A", 1), &["8.10"]);
    w.station("B");
    w.cycle(&names("DRIVER-B", 1), &["8.20"]);
    assert_eq!(filled("A"), ["A", "J-A", "DRIVER-A-1", "8.10", "OK"]);
    assert_eq!(filled("C"), ["C", "J-C", "", "", ""], "no cycle of this station yet");
    assert_eq!(filled("B"), ["B", "J-B", "DRIVER-B-1", "8.20", "OK"]);
}

#[test]
fn a_reading_on_hold_does_not_count_for_the_next_station() {
    let (w, _dir) = Win::with("hold_switch", &[prog("A", "J-A", 1, 2), prog("B", "J-B", 1, 2)]);
    w.station("A");
    w.type_all(&names("SN", 1));
    // it came a minute from now, so a slow PC does not end the hold here
    w.line("", "8.10", Instant::now() + Duration::from_secs(60));
    w.s.borrow_mut().tick();
    assert!(w.s.borrow().pending.is_some(), "still held back");
    w.station("B");
    if let Some(p) = w.s.borrow_mut().pending.as_mut() {
        p.at = Instant::now() - HOLD;
    }
    w.s.borrow_mut().tick();
    assert_eq!(w.progress(), (0, 0));
    assert_eq!(w.st().get_lcd_note(), "Not counted · the station changed");
    assert!(w.read("8.20"), "the next one counts for B");
}

#[test]
fn only_kept_results_wait_for_the_xml_folder() {
    let (w, dir) = Win::with("unsent_note", &[prog("A", "J-A", 1, 1)]);
    let unsent = w.s.borrow().cfg.data().join("XMLFiles_unsent");
    std::fs::create_dir_all(&unsent).unwrap();
    let note = || {
        w.page("live");
        w.st().get_xml_note().to_string()
    };
    std::fs::write(unsent.join("Thumbs.db"), "x").unwrap();
    std::fs::write(unsent.join("SENT.xml"), "").unwrap();
    assert_eq!(note(), "");
    std::fs::write(dir.join("xml"), "no folder").unwrap();
    w.station("A");
    w.cycle(&names("SN", 1), &["8.0"]);
    assert_eq!(note(), "XML waits on this PC");
}

// ---------------------------------------------------------------------- programs

impl Win {
    fn fill_program(&self, p: &Program) {
        let st = self.st();
        st.set_f_bu(ss(&p.bu));
        st.set_f_model(ss(&p.model));
        st.set_f_station(ss(&p.station));
        st.set_f_unit(p.unit.index() as i32);
        st.set_f_set(ss(p.set.to_string()));
        st.set_f_max(ss(p.max.to_string()));
        st.set_f_low(ss(p.low.to_string()));
        let (b, c, d) = (p.torque(1), p.torque(2), p.torque(3));
        st.set_f_set_2(ss(b.set.to_string()));
        st.set_f_max_2(ss(b.max.to_string()));
        st.set_f_low_2(ss(b.low.to_string()));
        st.set_f_set_3(ss(c.set.to_string()));
        st.set_f_max_3(ss(c.max.to_string()));
        st.set_f_low_3(ss(c.low.to_string()));
        st.set_f_set_4(ss(d.set.to_string()));
        st.set_f_max_4(ss(d.max.to_string()));
        st.set_f_low_4(ss(d.low.to_string()));
        st.set_f_count(p.count as i32 - 1);
        st.set_f_jig(ss(&p.jig));
        st.set_f_drivers(p.drivers as i32 - 1);
    }

    /// What programs.json holds now.
    fn on_disk(&self) -> Vec<Program> {
        programs::load(&self.s.borrow().cfg.data()).unwrap()
    }
}

#[test]
fn programs_keep_their_jig_and_screwdrivers() {
    let (w, dir) = Win::with("programs", &[]);
    w.page("program");
    let mut want = vec![prog("P1", "J 1", 1, 5), prog("P2", "", 2, 1), prog("P3", "Jäger & 3", 4, 3)];
    for p in &want {
        w.st().invoke_prog_new();
        w.fill_program(p);
        w.st().invoke_prog_save();
        assert_eq!(w.st().get_prog_note_tone(), "ok", "{}", w.st().get_prog_note());
    }
    assert_eq!(w.on_disk(), want);
    // the same station twice is refused
    w.st().invoke_prog_new();
    w.fill_program(&want[0]);
    w.st().invoke_prog_save();
    assert_eq!((w.st().get_prog_note_tone().as_str(), w.on_disk().len()), ("ng", 3));
    // opening one shows what was saved; an edit reaches the file and Live
    w.page("live");
    w.station("P2");
    w.type_all(&names("A", 2));
    assert_eq!(w.st().get_sn_count(), 2);
    w.page("program");
    w.st().invoke_prog_select(1);
    assert_eq!((w.st().get_f_station().as_str(), w.st().get_f_jig().as_str(), w.st().get_f_drivers()), ("P2", "", 1));
    want[1] = prog("P2", "J 2", 3, 1);
    w.fill_program(&want[1]);
    w.st().invoke_prog_save();
    assert_eq!(w.on_disk(), want);
    w.page("live");
    assert_eq!((w.st().get_jig_text().as_str(), w.st().get_sn_count()), ("J 2", 3));
    assert!(!w.read("8.0"), "the third SN is missing now");
    // copied to another BU
    w.page("program");
    w.st().invoke_tree_check_all();
    w.st().invoke_tree_copy();
    w.st().set_copy_bu("OTHER".into());
    w.st().invoke_copy_do();
    let copies: Vec<Program> = want.iter().map(|p| Program { bu: "OTHER".into(), ..p.clone() }).collect();
    let all = [want, copies].concat();
    assert_eq!(w.on_disk(), all);
    // exported here, imported on another PC; twice changes nothing
    let file = dir.join("export.json");
    w.st().invoke_tree_check_all();
    w.s.borrow_mut().tree_export_to(Some(file.clone()));
    let (other, _dir) = Win::with("programs_other", &[]);
    for _ in 0..2 {
        other.s.borrow_mut().tree_import_from(Some(file.clone()));
        assert_eq!(other.on_disk(), all);
    }
    // deleted only after the question
    w.st().invoke_prog_select(0);
    w.st().invoke_prog_delete();
    assert_eq!(w.on_disk(), all);
    w.st().invoke_confirm_yes();
    assert_eq!(w.on_disk(), all[1..]);
}

/// Three screwdrivers, each with its own torque.
fn three() -> Program {
    let more = vec![Torque { set: 12.0, max: 13.0, low: 11.0 }, Torque { set: 4.0, max: 5.0, low: 3.0 }];
    Program { more, ..prog("S3", "J3", 3, 2) }
}

#[test]
fn a_program_is_typed_from_the_top_to_the_last_torque() {
    let (w, _dir) = Win::with("typed_program", &[]);
    w.page("program");
    w.st().invoke_prog_new();
    w.pump();
    // BU, Model, No. of screwdriver, Station, Jig name, unit, count, then a row for each screwdriver
    w.keys("CISCO\nFIC30480\n3\nS3\nJ3\n\n2\n8\n9\n7\n12\n13\n11\n4\n5\n3\n");
    assert_eq!(w.st().get_prog_note_tone(), "ok", "{}", w.st().get_prog_note());
    assert_eq!(w.on_disk(), [three()]);
    // the values can be changed and saved again, as often as wanted
    for set in [12.1, 12.2, 12.3] {
        w.st().set_f_set_2(ss(set.to_string()));
        w.st().invoke_prog_save();
        assert_eq!(w.st().get_prog_note_tone(), "ok", "{}", w.st().get_prog_note());
        assert_eq!(w.on_disk()[0].torque(1).set, set);
    }
    // with fewer screwdrivers Enter saves after the last one shown, and what is hidden is not kept
    w.st().invoke_prog_new();
    w.pump();
    w.keys("CISCO\nFIC30480\n2\nS2\n\n\n1\n8\n9\n7\n12\n13\n11\n");
    assert_eq!(w.on_disk()[1].torques(), three().torques()[..2]);
    // four screwdrivers
    w.st().invoke_prog_new();
    w.pump();
    w.keys("CISCO\nFIC30480\n4\nS4\n\n\n1\n8\n9\n7\n12\n13\n11\n4\n5\n3\n20\n22.5\n19\n");
    assert_eq!(w.st().get_prog_note_tone(), "ok", "{}", w.st().get_prog_note());
    assert_eq!((w.on_disk()[2].drivers, w.on_disk()[2].torque(3)), (4, Torque { set: 20.0, max: 22.5, low: 19.0 }));
    // a torque left open is told by its screwdriver, nothing is saved
    w.st().invoke_prog_select(1);
    w.st().set_f_drivers(2);
    w.st().invoke_prog_save();
    assert_eq!(w.st().get_prog_note(), "Screwdriver 3: Set torque must be a number above 0");
    assert_eq!(w.on_disk()[1].drivers, 2);
}

#[test]
fn every_screwdriver_is_measured_by_its_own_torque() {
    let dir = folder("own_torque");
    let cfg = Settings { xml_ok_only: false, ..settings(&dir) };
    programs::save(&cfg.data(), &[three()]).unwrap();
    let w = Win::open(cfg);
    let lanes = || w.st().get_lanes().iter().map(|l| (l.limits.to_string(), l.average.to_string(), l.tone.to_string(), l.now)).collect::<Vec<_>>();
    let lane = |limits: &str, average: &str, tone: &str, now: bool| (limits.to_string(), average.to_string(), tone.to_string(), now);
    let live = || [w.st().get_live_of(), w.st().get_live_word(), w.st().get_bar_low()].map(String::from);
    w.type_all(&names("A", 3));
    assert_eq!(lanes()[1], lane("11.00 to 13.00", "–", "", false));
    assert!(w.read("8.0") && w.read("8.2"));
    assert_eq!(lanes(), [lane("7.00 to 9.00", "8.10", "ok", false), lane("11.00 to 13.00", "–", "", true), lane("3.00 to 5.00", "–", "", false)]);
    // the value on the display is still that of screwdriver 1, though the next one is for 2
    assert_eq!(live(), ["Screwdriver 1", "Inside limits", "7.00"]);
    assert_eq!(w.status(), "Screwdriver 1 is OK. Now screwdriver 2");
    assert!(w.read("12.0"));
    assert_eq!(live(), ["Screwdriver 2", "Inside limits", "11.00"]);
    assert_eq!(w.demo_set(), 12.0);
    // taken back into the screwdriver before
    w.st().invoke_undo_box();
    w.st().invoke_undo_box();
    assert_eq!(w.progress().1, 1);
    assert!(lanes()[0].3 && !lanes()[1].3);
    for v in ["8.2", "12.0", "12.5", "4.0", "4.2"] {
        assert!(w.read(v));
    }
    w.written();
    assert_eq!((w.verdict(), w.status().starts_with("All 3 screwdrivers are inside their limits")), ("OK", true), "{}", w.status());
    // 8.0 is right for screwdriver 1 only
    w.type_all(&names("B", 3));
    for v in ["8.0", "8.0", "12.0", "8.0"] {
        assert!(w.read(v));
    }
    assert_eq!(live(), ["Screwdriver 2", "Below Low", "11.00"]);
    assert_eq!(w.status(), "Screwdriver 2 is NG. Now screwdriver 3");
    assert!(w.read("4.0") && w.read("4.0"));
    w.written();
    assert_eq!(w.verdict(), "NG");
    assert!(w.status().starts_with("Screwdriver 2: 2nd reading 8.00 is below Low 11.00"), "{}", w.status());
    // the files
    let r = w.last();
    let all_bad = crate::cycle::Outcome { checks: (0..3).map(|i| Check::new(three().torque(i), &[20.0, 20.0])).collect(), ok: false, time: r.time, shift: String::new(), shift_date: String::new() };
    assert_eq!(crate::gui::ng_reason(&all_bad), "All 3 screwdrivers are NG");
    let some_bad = |values: [f64; 4]| {
        let checks = values.iter().map(|v| Check::new(Torque { set: 8.0, max: 9.0, low: 7.0 }, &[*v])).collect();
        crate::gui::ng_reason(&crate::cycle::Outcome { checks, ..all_bad.clone() })
    };
    assert_eq!(some_bad([1.0, 1.0, 8.0, 1.0]), "Screwdrivers 1, 2 and 4 are NG", "not all of them");
    assert_eq!(some_bad([8.0, 1.0, 8.0, 1.0]), "Screwdrivers 2 and 4 are NG");
    assert_eq!(some_bad([1.0; 4]), "All 4 screwdrivers are NG");
    assert_eq!((1..3).map(|i| r.check(i).unwrap().torque).collect::<Vec<_>>(), three().more);
    assert_eq!((r.values.clone(), r.check(1).unwrap().values, r.check(2).unwrap().values), (vec![8.0, 8.0], vec![12.0, 8.0], vec![4.0, 4.0]));
    // the file has whole seconds
    let saved = history::load_all(&w.s.borrow().cfg.data()).pop().unwrap();
    assert_eq!(saved, Record { time: saved.time, ..r });
    let ng = elements(&xmlout::entries(&dir.join("xml").join("S3.xml")).unwrap()[1]);
    let x = |name: &str| ng.iter().find(|e| e.0 == name).unwrap().1.as_str();
    assert_eq!([x("Status"), x("Screwdriver_Status"), x("Screwdriver_Status_2"), x("Screwdriver_Status_3")], ["NG", "OK", "NG", "OK"]);
    assert_eq!([x("Set_Torque"), x("Set_Torque_2"), x("Low_Torque_3"), x("Torque_2nd_2"), x("Average_Torque_2")], ["8.00", "12.00", "3.00", "8.00", "10.00"]);
    // a chart for each, and Analyse one at a time
    assert_eq!(w.st().get_trends().iter().map(|t| t.title.to_string()).collect::<Vec<_>>(), ["Screwdriver 1", "Screwdriver 2", "Screwdriver 3"]);
    w.page("analyse");
    for (d, ng) in [(0, "0"), (1, "1"), (2, "0")] {
        w.st().invoke_a_pick_driver(d);
        assert_eq!(w.st().get_a_stats().row_data(2).unwrap().value, ng, "screwdriver {}", d + 1);
        assert_eq!(w.st().get_history().row_data(0).unwrap().sns, format!("B-{}", d + 1));
    }
    // another torque on the Program page is what Live measures by
    w.page("program");
    w.st().invoke_prog_select(0);
    assert_eq!([w.st().get_f_set_2(), w.st().get_f_max_2(), w.st().get_f_low_2()], ["12", "13", "11"]);
    w.st().set_f_low_2("7.5".into());
    w.st().invoke_prog_save();
    w.page("live");
    w.type_all(&names("C", 3));
    for v in ["8.0", "8.0", "12.0", "8.0", "4.0", "4.0"] {
        assert!(w.read(v));
    }
    w.written();
    assert_eq!(w.verdict(), "OK");
}

#[test]
fn the_dummy_works_out_every_screwdriver() {
    let (w, _dir) = Win::with("dummy_rows", &[three()]);
    w.cycle(&names("A", 3), &["8.0", "4.0"]);
    w.page("dummy");
    let rows = || x_rows(&w.st()).iter().map(|r| [&r.sn, &r.set, &r.v2, &r.ave].map(|s| s.to_string())).collect::<Vec<_>>();
    assert_eq!(rows(), [["A-1", "8.00", "4.00", "6.00"], ["A-2", "12.00", "4.00", "6.00"], ["A-3", "4.00", "4.00", "6.00"], ["", "8.00", "", ""]]);
    let set = |d: usize, v: &str| {
        let r = x_rows(&w.st())[d].clone();
        w.st().get_x_rows().set_row_data(d, DummyData { v1: v.into(), v2: v.into(), ..r });
        w.st().invoke_x_calc();
    };
    set(0, "8");
    set(1, "12");
    assert_eq!(w.st().get_x_status(), "NG");
    set(2, "4");
    assert_eq!((w.st().get_x_status().as_str(), rows()[1][3].as_str()), ("OK", "12.00"));
}

impl Win {
    /// Where the demo meter's peaks sit.
    fn demo_set(&self) -> f64 {
        self.s.borrow().demo_centre.get()
    }
}

/// The tree and the form of the Program page.
impl Win {
    fn row(&self, label: &str) -> i32 {
        self.st().get_tree().iter().position(|r| r.label == label).unwrap_or_else(|| panic!("{} is not in the tree", label)) as i32
    }

    fn tick(&self, stations: &[&str]) {
        for s in stations {
            self.st().invoke_tree_check(self.row(s));
        }
        assert_eq!(self.ticked(), stations);
    }

    fn ticked(&self) -> Vec<String> {
        let s = self.s.borrow();
        s.ticked_list().iter().map(|&i| s.programs[i].station.clone()).collect()
    }

    fn stations(&self) -> Vec<String> {
        self.on_disk().into_iter().map(|p| p.station).collect()
    }

    /// Save settings. All tests share one settings file, and another test may be writing it just now:
    /// then it is not saved, and pressed again.
    fn save_settings(&self) {
        for _ in 0..200 {
            self.st().invoke_s_save();
            if !self.st().get_s_note().contains("cannot save settings") {
                assert!(self.st().get_s_note().starts_with("Settings saved"), "{}", self.st().get_s_note());
                return;
            }
            std::thread::yield_now();
        }
        panic!("{}", self.st().get_s_note());
    }

    /// Answers the open question.
    fn answer(&self, yes: bool) {
        assert!(self.st().get_confirm_open(), "it asks first");
        if yes {
            self.st().invoke_confirm_yes();
        } else {
            self.st().set_confirm_open(false);
            self.st().invoke_confirm_no();
        }
        self.pump();
        assert!(!self.st().get_confirm_open());
    }
}

#[test]
fn renaming_the_station_picked_on_live_keeps_the_pick() {
    let (w, _dir) = Win::with("rename", &[prog("P1", "J1", 1, 1), prog("P2", "J2", 2, 1), prog("P3", "J3", 3, 1)]);
    let picked = |w: &Win| [w.st().get_bu_text(), w.st().get_model_text(), w.st().get_station_text(), w.st().get_jig_text()].map(String::from);
    w.station("P2");
    // the station alone (others of its model stay, so nothing picks itself), then BU and Model
    for (old, new) in [("P2", ["CISCO", "FIC30480", "P2 NEW"]), ("P2 NEW", ["OTHER BU", "OTHER MODEL", "P2 NEW"])] {
        w.page("program");
        if w.st().get_f_station() != old {
            w.st().invoke_tree_click(w.row(old));
        }
        w.fill_program(&Program { bu: new[0].into(), model: new[1].into(), ..prog(new[2], "J2", 2, 1) });
        w.st().invoke_prog_save();
        w.page("live");
        let want = [new[0], new[1], new[2], "J2"];
        assert_eq!(picked(&w), want);
        assert_eq!(picked(&Win::open(w.s.borrow().cfg.clone())), want, "after a restart");
    }
    w.cycle(&names("A", 2), &["8.0"]);
    assert_eq!(w.last().station, "P2 NEW");
}

#[test]
fn deleting_programs_leaves_the_form_and_the_other_ticks() {
    let list: Vec<Program> = (0..7).map(|i| prog(&format!("P{}", i), &format!("J{}", i), 1, 1)).collect();
    let (w, _dir) = Win::with("deleting", &list);
    w.page("program");
    // the ticked ones go: the form stays on its program, and saves that one
    w.st().invoke_tree_click(w.row("P3"));
    w.tick(&["P0", "P1"]);
    w.st().invoke_tree_delete();
    w.answer(true);
    assert_eq!((w.stations().join(" ").as_str(), w.st().get_f_station().as_str()), ("P2 P3 P4 P5 P6", "P3"));
    w.st().set_f_jig("CHANGED".into());
    w.st().invoke_prog_save();
    let jigs: Vec<String> = w.on_disk().into_iter().map(|p| p.jig).collect();
    assert_eq!(jigs, ["J2", "CHANGED", "J4", "J5", "J6"]);
    // the one on the form goes: the other ticks stay on their programs, the form is empty
    w.tick(&["P2", "P5"]);
    w.st().invoke_prog_delete();
    w.answer(true);
    assert_eq!((w.stations().join(" "), w.ticked()), ("P2 P4 P5 P6".into(), vec!["P2".to_string(), "P5".into()]));
    assert_eq!((w.st().get_prog_sel(), w.st().get_f_station().as_str()), (-1, ""));
    // a new program half typed stays while others go
    w.st().set_f_bu("CISCO".into());
    w.st().set_f_station("TYPED".into());
    w.st().invoke_tree_delete();
    w.answer(true);
    assert_eq!(w.stations(), ["P4", "P6"]);
    assert_eq!((w.st().get_prog_sel(), w.st().get_f_bu().as_str(), w.st().get_f_station().as_str()), (-1, "CISCO", "TYPED"));
    // the ticked program on the form is one of those that go
    w.st().invoke_prog_new();
    w.answer(true);
    w.st().invoke_tree_click(w.row("P6"));
    w.tick(&["P6"]);
    w.st().invoke_tree_delete();
    w.answer(true);
    assert_eq!((w.stations(), w.st().get_prog_sel(), w.st().get_f_station().as_str()), (vec!["P4".to_string()], -1, ""));
}

#[test]
fn unsaved_typing_is_not_thrown_away_unasked() {
    let (w, _dir) = Win::with("discard", &[prog("P1", "J1", 1, 1), prog("P2", "J2", 2, 1)]);
    w.page("program");
    let form = || (w.st().get_prog_sel(), w.st().get_f_station().to_string(), w.st().get_f_jig().to_string());
    // nothing typed: no question
    for (label, at) in [("P1", 0), ("P2", 1)] {
        w.st().invoke_tree_click(w.row(label));
        assert_eq!((w.st().get_confirm_open(), form().0), (false, at));
    }
    w.st().invoke_prog_new();
    assert_eq!((w.st().get_confirm_open(), form()), (false, (-1, String::new(), String::new())));
    // a new program typed, then a change to a saved one; to another program and to an empty form
    for start in [None, Some("P1")] {
        for to_empty in [false, true] {
            match start {
                Some(p) => w.st().invoke_tree_click(w.row(p)),
                None => w.st().invoke_prog_new(),
            }
            assert!(!w.st().get_confirm_open());
            w.st().set_f_jig("TYPED".into());
            let typed = form();
            let leave = || if to_empty { w.st().invoke_prog_new() } else { w.st().invoke_tree_click(w.row("P2")) };
            leave();
            w.answer(false);
            assert_eq!(form(), typed, "No keeps the text");
            leave();
            w.answer(true);
            let want = if to_empty { (-1, String::new(), String::new()) } else { (1, "P2".to_string(), "J2".to_string()) };
            assert_eq!(form(), want, "Yes goes on");
        }
    }
    assert_eq!(w.on_disk(), [prog("P1", "J1", 1, 1), prog("P2", "J2", 2, 1)]);
}

#[test]
fn the_dummy_form_is_filled_once_only() {
    let (w, _dir) = Win::with("dummy_once", &[prog("S1", "J1", 1, 1)]);
    w.page("dummy");
    assert_eq!(w.st().get_x_station(), "S1", "filled from Live the first time");
    assert_ne!(w.st().get_x_date(), "");
    w.st().set_x_station("TYPED".into());
    w.st().get_x_rows().set_row_data(0, DummyData { sn: "SN-TYPED".into(), ..Default::default() });
    w.st().set_x_date("".into());
    w.page("live");
    w.page("dummy");
    assert_eq!([w.st().get_x_station(), x_rows(&w.st())[0].sn.clone(), w.st().get_x_date()], ["TYPED", "SN-TYPED", ""]);
}

#[test]
fn another_data_folder_brings_its_own_programs() {
    let (w, dir) = Win::with("data_folder", &[prog("OLD1", "", 1, 1), prog("OLD2", "", 1, 1), prog("OLD3", "", 1, 1)]);
    let other = dir.join("other");
    let theirs = [prog("NEW1", "JN", 2, 1), prog("NEW2", "", 1, 1), prog("NEW3", "", 1, 1)];
    programs::save(&other, &theirs).unwrap();
    w.station("OLD2");
    w.page("program");
    w.st().invoke_tree_click(w.row("OLD3"));
    w.tick(&["OLD1", "OLD2"]);
    w.page("settings");
    w.st().set_s_data(ss(other.display().to_string()));
    w.save_settings();
    assert_eq!(w.s.borrow().cfg.data(), other);
    w.page("program");
    assert_eq!((w.ticked(), w.st().get_tree_ticked()), (Vec::new(), 0));
    assert_eq!((w.st().get_prog_sel(), w.st().get_f_station().as_str()), (-1, ""), "the form was on a program of the old folder");
    w.row("NEW1");
    w.st().invoke_tree_delete();
    assert!(!w.st().get_confirm_open(), "nothing is ticked");
    w.page("live");
    w.station("NEW1");
    w.cycle(&names("A", 2), &["8.0"]);
    assert_eq!(history::load_all(&other).len(), 1);
    assert_eq!(w.on_disk(), theirs);
    assert_eq!(programs::load(&dir.join("data")).unwrap().len(), 3, "the old folder is left as it was");
}

// ---------------------------------------------------------------------- drop-downs

impl Win {
    /// Tab until the arrow key changes what `value` tells: the drop-down for it has the cursor, one
    /// further than it was.
    fn tab_to(&self, what: &str, value: impl Fn(&Win) -> i32) {
        for _ in 0..80 {
            self.keys("\t");
            let before = value(self);
            self.down();
            if value(self) != before {
                assert_eq!(value(self), before + 1, "{}: the drop-down stood on another entry than the setting", what);
                return;
            }
        }
        panic!("no drop-down changes {}", what);
    }

    fn down(&self) {
        self.keys(&char::from(slint::platform::Key::DownArrow).to_string());
    }
}

#[test]
fn the_meters_drop_downs_follow_the_settings() {
    let dir = folder("meter_drop_downs");
    // the demo meter: a port picked here must not open a real one
    let w = Win::open(Settings { demo: true, meter_unit: Unit::ALL[0], direction: Direction::ALL[0], ..settings(&dir) });
    let unit = |w: &Win| w.s.borrow().cfg.meter_unit.index() as i32;
    let dirs = |w: &Win| Direction::ALL.iter().position(|d| *d == w.s.borrow().cfg.direction).unwrap() as i32;
    let set_unit: fn(&Win) = |w| w.st().invoke_m_set_unit(0);
    let set_dir: fn(&Win) = |w| w.st().invoke_m_set_dir(0);
    for (what, value, back) in [("the unit", &unit as &dyn Fn(&Win) -> i32, set_unit), ("the direction", &dirs, set_dir)] {
        w.page("meter");
        w.tab_to(what, value);
        assert_eq!(value(&w), 1);
        // changed from outside: the drop-down goes along
        back(&w);
        w.pump();
        w.down();
        assert_eq!(value(&w), 1, "{} after a change from outside", what);
        w.page("live");
        w.page("meter");
        assert_eq!(value(&w), 1, "{} after coming back", what);
        w.tab_to(what, value);
        assert_eq!(value(&w), 2);
        w.page("live");
    }
    // looking for one drop-down also steps those before it: the screen shows what is set, whatever that is
    assert_eq!((w.st().get_m_unit(), w.st().get_m_dir()), (unit(&w), dirs(&w)));
    // the port, when the list changes under it (Refresh)
    let list = |names: &[&str]| {
        w.s.borrow_mut().ports = names.iter().map(|n| PortInfo { name: n.to_string(), text: n.to_string(), serial: None }).collect();
        w.st().set_ports(model(names.iter().map(ss).collect()));
        w.s.borrow_mut().show_meter_page();
        w.pump();
    };
    let port = |w: &Win| w.s.borrow().ports.iter().position(|p| p.name == w.s.borrow().cfg.port).unwrap() as i32;
    w.page("meter");
    w.s.borrow_mut().cfg.port = "A".into();
    list(&["A", "B", "C", "D"]);
    w.tab_to("the port", port);
    assert_eq!(w.s.borrow().cfg.port, "B");
    list(&["X", "Y", "A", "B", "C", "D"]);
    w.down();
    assert_eq!(w.s.borrow().cfg.port, "C", "the next one after B");
}

#[test]
fn the_shift_drop_down_follows_undo_and_save() {
    let dir = folder("shift_drop_down");
    let mut cfg = settings(&dir);
    cfg.shift.manual = true;
    let w = Win::open(cfg);
    let pick = |w: &Win| w.st().get_s_shift_pick();
    w.page("settings");
    w.tab_to("the shift", pick);
    assert!(pick(&w) == 1 && w.st().get_s_changed());
    w.st().invoke_s_reload();
    w.pump();
    assert!(pick(&w) == 0 && !w.st().get_s_changed(), "undone");
    w.down();
    assert_eq!(pick(&w), 1, "the drop-down was undone too");
    w.save_settings();
    assert_eq!(w.s.borrow().cfg.shift.manual_shift, "B");
    w.page("live");
    w.page("settings");
    assert!(pick(&w) == 1 && !w.st().get_s_changed(), "after coming back");
    w.tab_to("the shift", pick);
    assert_eq!(pick(&w), 2);
}

#[test]
fn files_of_older_versions_still_work() {
    let dir = folder("old_files");
    let cfg = settings(&dir);
    std::fs::create_dir_all(cfg.data().join("history")).unwrap();
    std::fs::write(cfg.data().join("programs.json"), r#"{"programs":[{"bu":"CISCO","model":"M1","station":"ST1","unit":"lbf.in","set":8.0,"max":9.0,"low":7.0,"count":2}]}"#).unwrap();
    let month = cfg.data().join("history").join(format!("history_{}.csv", Local::now().format("%Y-%m")));
    let row = format!("{} 00:00:00,CISCO,M1,ST1,lbf.in,8.00,9.00,7.00,2,8.00,8.20,,,,8.10,OK,a.xml,SN0001,A,2026-12-01", Local::now().format("%Y-%m-01"));
    let header = history::HEADER.split(",Jig_Name").next().unwrap();
    std::fs::write(&month, format!("\u{feff}{}\r\n{}\r\n", header, row)).unwrap();
    let w = Win::open(cfg);
    assert_eq!(w.load_error, None);
    // the only program picks itself
    assert_eq!((w.st().get_station_text().as_str(), w.st().get_sn_count()), ("ST1", 1));
    w.cycle(&names("NEW", 1), &["8.0", "8.0"]);
    let rows = w.live_csv(&dir);
    assert_eq!(rows.iter().map(|r| (r.sns.clone(), r.jig.as_str(), r.drivers)).collect::<Vec<_>>(), [(vec!["SN0001".to_string()], "", 1), (vec!["NEW-1".to_string()], "", 1)]);
    let text = std::fs::read_to_string(&month).unwrap();
    assert!(text.starts_with(&format!("\u{feff}{}\r\n{}\r\n", history::HEADER, row)), "the old row is untouched");
    assert_eq!(text.lines().count(), 3);
}

#[test]
fn a_damaged_programs_file_is_told_and_left_alone() {
    let dir = folder("damaged");
    let cfg = settings(&dir);
    std::fs::create_dir_all(cfg.data()).unwrap();
    let file = programs::file(&cfg.data());
    std::fs::write(&file, "{ half a fi").unwrap();
    let w = Win::open(cfg);
    assert!(w.load_error.is_some());
    assert!(!w.read("8.0"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ half a fi");
}

// ---------------------------------------------------------------------- pictures

/// PNG without a compressor: stored blocks only.
fn png(path: &Path, w: usize, h: usize, pixels: &[PremultipliedRgbaColor]) {
    let table: Vec<u32> = (0..256u32).map(|n| (0..8).fold(n, |c, _| if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 })).collect();
    let mut raw = Vec::with_capacity((w * 3 + 1) * h);
    for line in pixels.chunks(w) {
        raw.push(0);
        raw.extend(line.iter().flat_map(|p| [p.red, p.green, p.blue]));
    }
    let (mut a, mut b) = (1u32, 0u32);
    for x in &raw {
        a = (a + *x as u32) % 65521;
        b = (b + a) % 65521;
    }
    let mut z = vec![0x78, 0x01];
    let blocks = raw.chunks(65535).count();
    for (i, part) in raw.chunks(65535).enumerate() {
        z.push((i + 1 == blocks) as u8);
        z.extend((part.len() as u16).to_le_bytes());
        z.extend((!(part.len() as u16)).to_le_bytes());
        z.extend(part);
    }
    z.extend((b << 16 | a).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let head = [&(w as u32).to_be_bytes()[..], &(h as u32).to_be_bytes()[..], &[8, 2, 0, 0, 0]].concat();
    for (kind, body) in [(b"IHDR", &head), (b"IDAT", &z), (b"IEND", &Vec::new())] {
        let part = [&kind[..], body].concat();
        let crc = !part.iter().fold(!0u32, |c, x| table[((c ^ *x as u32) & 255) as usize] ^ (c >> 8));
        out.extend((body.len() as u32).to_be_bytes());
        out.extend(part);
        out.extend(crc.to_be_bytes());
    }
    std::fs::write(path, out).unwrap();
}

/// Every screen at three window sizes, as PNG files in the folder STM_PICTURES names:
/// `STM_PICTURES=/some/folder cargo test pictures -- --ignored`
#[test]
#[ignore = "writes pictures for looking at"]
fn pictures_of_live() {
    pictures("live");
}

#[test]
#[ignore = "writes pictures for looking at"]
fn pictures_of_live_with_many() {
    pictures("many");
}

#[test]
#[ignore = "writes pictures for looking at"]
fn pictures_of_the_other_pages() {
    pictures("pages");
}

fn pictures(part: &str) {
    let out = PathBuf::from(std::env::var("STM_PICTURES").expect("STM_PICTURES names the folder"));
    std::fs::create_dir_all(&out).unwrap();
    let dir = folder(&format!("pictures_{}", part));
    let cfg = settings(&dir);
    let list = [
        prog("MARIPOSA_CPU_POWER_PVBA_SCREWING-01", "JIG-07", 1, 5),
        prog("STATION-2", "", 2, 3),
        Program { more: vec![Torque { set: 12.0, max: 13.0, low: 11.0 }, Torque { set: 4.0, max: 5.0, low: 3.0 }], ..prog("STATION-3", "JIG-12-WITH-A-LONG-NAME-FOR-THE-THIRD-STATION", 3, 5) },
        prog("STATION-30", "JIG-30", 2, 5),
        Program { more: vec![Torque { set: 12.0, max: 13.0, low: 11.0 }, Torque { set: 4.0, max: 5.0, low: 3.0 }, Torque { set: 20.0, max: 22.5, low: 19.0 }], ..prog("STATION-4", "JIG-4", 4, 5) },
    ];
    programs::save(&cfg.data(), &list).unwrap();
    for i in 0..45usize {
        let p = &list[3];
        let v = [8.0, 8.21, 7.9, 8.4, 7.62, 8.1, 9.32, 8.05, 7.3, 6.72][i * 3 % 10];
        let time = Local::now() - chrono::Duration::minutes(431 * (45 - i as i64));
        let (shift, shift_date) = cfg.shift.at(time);
        history::append(&cfg.data(), &Record {
            time, bu: p.bu.clone(), model: p.model.clone(), station: p.station.clone(), unit: p.unit, set: p.set, max: p.max, low: p.low, count: p.count,
            values: vec![v, v - 0.05, v + 0.05, v, v], ave: v, more: vec![Check::new(p.torque(1), &[v - 1.0, v - 0.9, v - 1.1, v - 1.0, v - 1.0]); 1], ok: judge(v - 0.05, p.low, p.max) && judge(v + 0.05, p.low, p.max), xml: "STATION-30.xml".into(),
            sns: names("SN-000", 2), shift, shift_date, jig: p.jig.clone(), drivers: p.drivers,
        }).unwrap();
    }
    let w = Win::open(cfg);
    w.s.borrow_mut().on_event(Event::State { tone: Tone::Ok, text: "KTM-150 on COM5".into(), port: "COM5".into(), serial: None });
    let shoot = |name: &str| {
        for (x, y) in [(1000, 620), (1366, 768), (1920, 1080)] {
            w.st().set_toast("".into());
            w.size(x, y);
            w.pump();
            png(&out.join(format!("{}_{}.png", name, x)), x as usize, y as usize, &w.pixels.borrow());
        }
        w.size(1000, 620);
    };
    if part == "live" {
        shoot("live_no_station");
    }
    for (i, p) in list.iter().enumerate() {
        // the cycles are done for the other pages as well
        let shoot = |name: &str| if part == if i < 2 { "live" } else { "many" } { shoot(name) };
        w.station(&p.station);
        let name = if p.station == "STATION-30" { "30cycles".to_string() } else { format!("{}sn", p.drivers) };
        shoot(&format!("live_{}_empty", name));
        w.type_all(&names("KTM-SN-0000", p.drivers as usize));
        for v in &["8.2", "7.9"] {
            assert!(w.read(v));
        }
        w.pump();
        shoot(&format!("live_{}_running", name));
        w.s.borrow_mut().reset_cycle();
        for (verdict, first) in [("OK", "8.0"), ("NG", "9.6")] {
            let values = [first, "8.1", "7.8", "8.3", "8.2"];
            w.cycle(&names("KTM-SN-0000", p.drivers as usize), &values[..p.count as usize]);
            assert_eq!(w.verdict(), if p.drivers >= 3 { "NG" } else { verdict });
            shoot(&format!("live_{}_{}", name, verdict));
        }
        w.st().set_xml_note("XML is off".into());
        w.st().set_today_ok("128".into());
        w.st().set_today_ng("14".into());
        shoot(&format!("live_{}_note", name));
    }
    if part != "pages" {
        return;
    }
    w.st().set_engineer(true);
    w.station("STATION-4");
    for page in ["program", "dummy", "analyse", "settings", "meter"] {
        w.page(page);
        if page == "program" {
            let row = w.st().get_tree().iter().position(|r| r.label == "STATION-4").unwrap();
            w.st().invoke_tree_click(row as i32);
        }
        shoot(page);
    }
}
