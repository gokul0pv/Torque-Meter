//! End to end: the whole program as a person uses it. Every step is a click at a place in the window
//! or a key, what is checked is what stands on the screen and in the files. Only the meter's lines
//! and the answers of the Windows file dialogs are put in by the test.
//!
//! The last tests here measure every page at three window sizes: nothing may leave the window, and no
//! button or box may lie on another one.

use super::*;
use i_slint_backend_testing::{AccessibleRole as Role, ElementHandle, ElementRoot};
use slint::platform::PointerEventButton;
use slint::LogicalPosition;

struct Person {
    w: Win,
    page: RefCell<String>,
}

impl std::ops::Deref for Person {
    type Target = Win;
    fn deref(&self) -> &Win {
        &self.w
    }
}

/// Left, top, right and bottom.
fn edges(e: &ElementHandle) -> [f32; 4] {
    let (p, s) = (e.absolute_position(), e.size());
    [p.x, p.y, p.x + s.width, p.y + s.height]
}

fn label(e: &ElementHandle) -> String {
    e.accessible_label().unwrap_or_default().into()
}

impl Person {
    fn new(w: Win) -> Person {
        let p = Person { w, page: RefCell::new("live".into()) };
        p.look();
        p
    }

    fn with(name: &str, programs: &[Program]) -> (Person, Folder) {
        let (w, dir) = Win::with(name, programs);
        (Person::new(w), dir)
    }

    /// The window goes on for a moment, as `run` lets it.
    fn look(&self) {
        for _ in 0..2 {
            self.pump();
            beat(&self.s, self.st().get_page().into(), &self.page);
        }
        self.pump();
    }

    fn all(&self, role: Role) -> Vec<ElementHandle> {
        self.ui.root_element().query_descendants().match_accessible_role(role).find_all()
    }

    /// The one with this role and name on the screen.
    fn the(&self, role: Role, name: &str) -> ElementHandle {
        let all = self.all(role);
        let names: Vec<String> = all.iter().map(label).collect();
        let mut hits = all.into_iter().filter(|e| label(e) == name);
        let hit = hits.next().unwrap_or_else(|| panic!("no {:?} \"{}\" on the screen, only {:?}", role, name, names));
        assert!(hits.next().is_none(), "more than one {:?} \"{}\"", role, name);
        hit
    }

    fn press_at(&self, x: f32, y: f32) {
        let position = LogicalPosition::new(x, y);
        self.win.dispatch_event(WindowEvent::PointerMoved { position });
        self.win.dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Left });
        self.win.dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Left });
        self.look();
    }

    fn click(&self, role: Role, name: &str) {
        let (x, y) = Self::middle(&self.the(role, name));
        let size = self.win.size();
        assert!(x > 0.0 && y > 0.0 && x < size.width as f32 && y < size.height as f32, "{} is outside of the window: {} {}", name, x, y);
        self.press_at(x, y);
    }

    /// Opens the drop-down and clicks one of its lines. (The places of the lines are given from the
    /// corner of their list, which stands under the box, or higher where the window ends.)
    fn pick(&self, combo: &str, item: &str) {
        let [l, _, _, bottom] = edges(&self.the(Role::Combobox, combo));
        self.click(Role::Combobox, combo);
        let (x, y) = Self::middle(&self.the(Role::ListItem, item));
        // the list has the same rim above its first line and below its last
        let lines: Vec<[f32; 4]> = self.all(Role::ListItem).iter().map(edges).filter(|e| e[0] < 10.0).collect();
        let high = lines[lines.len() - 1][3] + lines[0][1];
        self.press_at(l + x, (bottom + 4.0).min(self.win.size().height as f32 - high) + y);
        assert_eq!(self.the(Role::Combobox, combo).accessible_value().unwrap(), item);
    }

    fn middle(e: &ElementHandle) -> (f32, f32) {
        let [l, t, r, b] = edges(e);
        ((l + r) / 2.0, (t + b) / 2.0)
    }

    fn button(&self, name: &str) {
        assert_ne!(self.the(Role::Button, name).accessible_enabled(), Some(false), "{} cannot be pressed now", name);
        self.click(Role::Button, name);
    }

    fn tab(&self, name: &str) {
        self.click(Role::Tab, name);
    }

    /// A click in the box, then what is typed takes the place of what stood there.
    fn fill(&self, name: &str, text: &str) {
        self.click(Role::TextInput, name);
        self.select_all();
        self.typed(text);
    }

    fn select_all(&self) {
        let ctrl = SharedString::from(slint::platform::Key::Control);
        let a = SharedString::from("a");
        self.win.dispatch_event(WindowEvent::KeyPressed { text: ctrl.clone() });
        self.win.dispatch_event(WindowEvent::KeyPressed { text: a.clone() });
        self.win.dispatch_event(WindowEvent::KeyReleased { text: a });
        self.win.dispatch_event(WindowEvent::KeyReleased { text: ctrl });
    }

    fn typed(&self, text: &str) {
        self.keys(text);
        self.look();
    }

    fn value(&self, name: &str) -> String {
        self.the(Role::TextInput, name).accessible_value().unwrap_or_default().into()
    }

    /// All words on the screen.
    fn words(&self) -> Vec<String> {
        self.all(Role::Text).iter().map(label).filter(|t| !t.is_empty()).collect()
    }

    fn sees(&self, text: &str) -> bool {
        self.words().iter().any(|w| w.contains(text))
    }

    #[track_caller]
    fn must_see(&self, text: &str) {
        assert!(self.sees(text), "\"{}\" is not on the screen: {:?}", text, self.words());
    }

    /// The meter sends peaks, one after the other.
    fn meter(&self, values: &[&str]) {
        for v in values {
            assert!(self.read(v), "{} counted: {}", v, self.status());
        }
        self.written();
        self.look();
    }

    fn sign_in(&self, tab: &str) {
        self.tab(tab);
        self.must_see("Engineer sign in");
        self.typed("admin\n");
        assert!(!self.sees("Engineer sign in"));
    }

    fn answer(&self, path: &Path) {
        ask::ANSWER.set(Some(Some(path.to_path_buf())));
    }
}

fn four() -> Program {
    let more = vec![Torque { set: 12.0, max: 13.0, low: 11.0 }, Torque { set: 4.0, max: 5.0, low: 3.0 }, Torque { set: 20.0, max: 22.5, low: 19.0 }];
    Program { more, ..prog("S4", "JIG-4", 4, 2) }
}

#[test]
fn from_an_empty_program_to_the_xml_of_a_cycle_with_four_screwdrivers() {
    let (p, dir) = Person::with("e2e_all", &[]);
    p.must_see("Pick a station");
    // the operator gets no further than Live
    p.tab("Program");
    p.typed("wrong\n");
    p.must_see("Wrong password");
    p.button("Cancel");
    assert_eq!(p.st().get_page(), "live");
    // the engineer makes the program: a click on New program, the rest with the keyboard
    p.sign_in("Program");
    p.must_see("No programs yet");
    p.button("New program");
    p.typed("CISCO\nFIC30480\n4\nS4\nJIG-4\n\n2\n8\n9\n7\n12\n13\n11\n4\n5\n3\n20\n22.5\n19\n");
    p.must_see("Saved");
    assert_eq!(p.on_disk(), [four()]);
    p.must_see("1 program saved");
    p.button("Sign out");
    // the operator picks the station by clicks
    for (field, name) in [("BU", "CISCO"), ("Model", "FIC30480"), ("Station", "S4")] {
        if p.value(field) != name {
            p.click(Role::TextInput, field);
            p.click(Role::ListItem, name);
        }
        assert_eq!(p.value(field), name);
    }
    p.must_see("Scan the 4 screwdriver SNs");
    p.must_see("JIG-4");
    // the scanner types an SN and Enter; the cursor goes to the next box by itself
    p.typed("KTM-A\nKTM-B\nKTM-C\n");
    p.must_see("Now scan screwdriver SN 4");
    assert!(!p.read("8.0"), "one SN is missing");
    p.typed("KTM-D\n");
    p.must_see("Ready for screwdriver 1");
    p.meter(&["8.0", "8.2"]);
    p.must_see("Screwdriver 1 is OK. Now screwdriver 2");
    p.meter(&["12.0", "12.2", "4.0"]);
    p.must_see("5 of 8 readings");
    p.must_see("1 more to go");
    p.meter(&["4.2", "20.0", "22.5"]);
    assert_eq!(p.verdict(), "OK");
    p.must_see("All 4 screwdrivers are inside their limits. Scan the next 4 SNs");
    let entries = xmlout::entries(&dir.join("xml").join("S4.xml")).unwrap();
    let xml = elements(&entries[0]);
    let x = |name: &str| xml.iter().find(|e| e.0 == name).unwrap().1.as_str();
    assert_eq!([x("Screwdriver_SN_1"), x("Screwdriver_SN_2"), x("Screwdriver_SN_3"), x("Screwdriver_SN_4")], ["KTM-A", "KTM-B", "KTM-C", "KTM-D"]);
    assert_eq!([x("Average_Torque_1"), x("Average_Torque_2"), x("Average_Torque_3"), x("Average_Torque_4")], ["8.10", "12.10", "4.10", "21.25"]);
    assert_eq!([x("Hi_Torque_4"), x("Screwdriver_Status_4"), x("Status")], ["22.50", "OK", "OKALL"]);
    // signed out: the other pages are closed again
    p.tab("Analyse");
    p.must_see("Engineer sign in");
}

#[test]
fn special_characters_in_every_name_box() {
    const ODD: &str = "I/O \\ : * ? \" < > | & ' , ; # % = @ + ~ ( ) [ ] { }";
    let name = |n: &str| format!("{n} {ODD}");
    let (bu, model, station, jig, sn) = (name("BU"), name("MD"), name("ST"), name("JIG"), name("SN"));
    let (p, dir) = Person::with("e2e_special", &[]);
    p.sign_in("Program");
    p.button("New program");
    p.typed(&format!("{bu}\n{model}\n1\n{station}\n{jig}\n\n2\n8\n9\n7\n"));
    p.must_see("Saved");
    let saved = p.on_disk();
    assert_eq!(saved.iter().map(|p| [&p.bu, &p.model, &p.station, &p.jig]).collect::<Vec<_>>(), [[&bu, &model, &station, &jig]]);
    p.button("Sign out");
    for (field, name) in [("BU", &bu), ("Model", &model), ("Station", &station)] {
        if p.value(field) != *name {
            p.click(Role::TextInput, field);
            p.click(Role::ListItem, name);
        }
        assert_eq!(p.value(field), *name);
    }
    p.typed(&format!("{sn}\n"));
    p.meter(&["8.0", "8.2"]);
    assert_eq!(p.verdict(), "OK");
    // Windows forbids nine of them in a file name: a _ there, the names inside are as typed
    let file = "ST I_O _ _ _ _ _ _ _ _ & ' , ; # % = @ + ~ ( ) [ ] { }.xml";
    let entries = xmlout::entries(&dir.join("xml").join(file)).unwrap();
    assert_eq!(entries.len(), 1);
    let xml = elements(&entries[0]);
    let x = |name: &str| xml.iter().find(|e| e.0 == name).unwrap().1.as_str();
    assert_eq!([x("BU"), x("Model"), x("Station"), x("Jig_Name"), x("Screwdriver_SN_1")], [&bu, &model, &station, &jig, &sn]);
    // and the same after the history is read back
    let back = crate::history::load_all(&dir.join("data"));
    assert_eq!(back.iter().map(|r| [&r.bu, &r.model, &r.station, &r.jig, &r.sns[0]]).collect::<Vec<_>>(), [[&bu, &model, &station, &jig, &sn]]);
}

#[test]
fn the_dummy_status_is_never_against_its_screwdrivers() {
    let two = Program { more: vec![Torque { set: 10.0, max: 11.0, low: 9.0 }], count: 2, drivers: 2, ..prog("S2", "J2", 1, 2) };
    let (p, dir) = Person::with("e2e_dummy_status", &[two]);
    p.typed("1111\n2222\n");
    p.meter(&["8.0", "8.2", "9.6", "10.0"]);
    p.sign_in("Settings");
    p.button("Dummy XML");
    let file = dir.join("dummy.xml");
    let made = || {
        p.answer(&file);
        p.button("Generate XML");
        let xml = elements(&xmlout::entries(&file).unwrap()[0]);
        ["Screwdriver_Status_1", "Screwdriver_Status_2", "Status"].map(|n| xml.iter().find(|e| e.0 == n).unwrap().1.clone())
    };
    assert_eq!(made(), ["OK", "OK", "OKALL"]);
    p.must_see("OK, from the readings");
    // the words alone are found even in a box that is 0 high
    let [l, t, r, b] = edges(&p.the(Role::Text, "OK, from the readings"));
    assert!(r - l > 100.0 && b - t > 20.0, "the status is {} x {}", r - l, b - t);
    // an NG file: a reading outside the limits
    p.fill("2nd 2", "11.5");
    p.must_see("NG, from the readings");
    assert_eq!(made(), ["OK", "NG", "NG"]);
    p.fill("2nd 2", "10");
    p.must_see("OK, from the readings");
    assert_eq!(made(), ["OK", "OK", "OKALL"]);
    // the average typed by hand counts too
    p.fill("Average 1", "9.5");
    assert_eq!(made(), ["NG", "OK", "NG"]);
    // judged as written, with two decimals
    p.fill("Average 1", "9.004");
    assert_eq!(made(), ["OK", "OK", "OKALL"]);
    p.fill("1st 1", &char::from(slint::platform::Key::Delete).to_string());
    p.must_see("A value is missing");
}

#[test]
fn an_ng_cycle_undo_reset_the_chart_and_its_csv() {
    let (p, dir) = Person::with("e2e_ng", &[four()]);
    p.typed("A\nB\nC\nD\n");
    p.meter(&["8.0", "8.0", "12.0"]);
    // the last reading is taken back, then the whole cycle
    p.button("Undo last");
    p.must_see("2 of 8 readings");
    p.button("Reset cycle");
    // the same screwdrivers start again: their SNs stay
    p.must_see("0 of 8 readings");
    p.must_see("Ready for screwdriver 1");
    p.meter(&["8.0", "8.0", "12.0", "12.0", "4.0", "5.5", "20.0", "18.0"]);
    assert_eq!(p.verdict(), "NG");
    p.must_see("Screwdrivers 3 and 4 are NG");
    assert!(!dir.join("xml").join("S4.xml").exists(), "no XML for an NG cycle");
    // the chart shows one screwdriver, a click another one
    let shown = || p.all(Role::Tab).iter().filter(|t| t.accessible_item_selected() == Some(true)).map(label).collect::<Vec<_>>();
    for name in ["Screwdriver 1", "Screwdriver 3", "Screwdriver 4", "Screwdriver 2"] {
        p.tab(name);
        assert_eq!(shown(), ["Live", name]);
        let d = name[12..].parse::<i32>().unwrap() - 1;
        assert_eq!(p.st().get_trend_driver(), d);
    }
    // its limits stand beside it
    p.must_see("13.00");
    let csv = dir.join("last.csv");
    p.answer(&csv);
    p.button("Download CSV");
    p.must_see("Exported 1 cycle to");
    let text = std::fs::read_to_string(&csv).unwrap();
    let r = history::parse_row(text.lines().nth(1).unwrap()).unwrap();
    assert_eq!((r.sns.join(" "), r.ok, r.check(3).unwrap().values), ("A B C D".to_string(), false, vec![20.0, 18.0]));
}

#[test]
fn programs_by_mouse() {
    let list = [prog("S1", "J1", 1, 1), four()];
    let (p, dir) = Person::with("e2e_programs", &list);
    p.sign_in("Program");
    // a click on a row opens it in the form
    p.click(Role::ListItem, "S4");
    assert_eq!([p.value("Station"), p.value("Jig name"), p.value("Set 4"), p.value("Hi 4")], ["S4", "JIG-4", "20", "22.5"]);
    // the values can be changed and saved again
    p.fill("Set 4", "20.5");
    p.button("Save");
    p.must_see("Saved");
    p.fill("Set 3", "4.1");
    p.button("Save");
    assert_eq!((p.on_disk()[1].torque(2).set, p.on_disk()[1].torque(3).set), (4.1, 20.5));
    // fewer screwdrivers with a click: the other rows go
    p.click(Role::ListItem, "S1");
    p.click(Role::ListItem, "S4");
    // "2" stands in both rows of numbers, the screwdrivers' is the upper one
    let two = p.all(Role::RadioButton).into_iter().filter(|e| label(e) == "2").min_by(|a, b| edges(a)[1].total_cmp(&edges(b)[1])).unwrap();
    let (x, y) = Person::middle(&two);
    p.press_at(x, y);
    assert_eq!(p.all(Role::TextInput).iter().filter(|e| label(e).starts_with("Set ")).count(), 2);
    // another row now would lose it: asked first
    p.click(Role::ListItem, "S1");
    p.must_see("Discard what you typed?");
    p.button("Cancel");
    assert_eq!(p.value("Station"), "S4");
    p.click(Role::ListItem, "S1");
    p.button("Discard");
    assert_eq!(p.value("Station"), "S1");
    // the same once more for another station, with the unit from its list
    p.button("Duplicate");
    p.typed("S5\n");
    p.pick("Torque unit", "N·m");
    p.button("Save");
    assert_eq!((p.on_disk()[2].station.as_str(), p.on_disk()[2].unit), ("S5", Unit::Nm));
    // ticked ones are exported, deleted, and brought back
    let file = dir.join("out.json");
    p.click(Role::Checkbox, "Tick S4");
    p.click(Role::Checkbox, "Tick S5");
    p.must_see("2 ticked");
    p.answer(&file);
    p.button("Export ticked");
    let before = p.on_disk();
    let bar_delete = p.all(Role::Button).into_iter().filter(|e| label(e) == "Delete").max_by(|a, b| edges(a)[1].total_cmp(&edges(b)[1])).unwrap();
    let (x, y) = Person::middle(&bar_delete);
    p.press_at(x, y);
    let confirm = p.st().get_confirm_button().to_string();
    assert_eq!(p.on_disk().len(), 3, "not before the answer");
    let yes = p.all(Role::Button).into_iter().rfind(|e| label(e) == confirm).unwrap();
    let (x, y) = Person::middle(&yes);
    p.press_at(x, y);
    assert_eq!(p.on_disk().len(), 1);
    p.answer(&file);
    p.button("Import");
    assert_eq!(p.on_disk(), before);
    // the search
    p.fill("Search BU, Model or Station", "s4");
    let rows: Vec<String> = p.all(Role::ListItem).iter().map(label).collect();
    assert_eq!(rows, ["CISCO", "FIC30480", "S4"]);
}

#[test]
fn analyse_by_mouse() {
    let (p, dir) = Person::with("e2e_analyse", &[four(), prog("S1", "J1", 1, 1)]);
    p.station("S4");
    p.typed("A\nB\nC\nD\n");
    p.meter(&["8.0", "8.0", "12.0", "12.0", "4.0", "5.5", "20.0", "20.0"]);
    p.station("S1");
    p.typed("ONE\n");
    p.meter(&["8.4"]);
    p.sign_in("Analyse");
    p.click(Role::TextInput, "Program");
    p.click(Role::ListItem, "CISCO · FIC30480 · S4");
    p.tab("Screwdriver 3");
    p.must_see("5.50");
    p.must_see("Average of each cycle");
    p.tab("Every reading");
    p.must_see("Every reading, last 60 cycles");
    p.tab("Screwdriver 1");
    assert!(!p.sees("5.50"));
    let csv = dir.join("all.csv");
    p.answer(&csv);
    p.button("Export CSV");
    assert_eq!(std::fs::read_to_string(&csv).unwrap().lines().count(), 2);
}

#[test]
fn settings_and_the_dummy_xml_by_mouse() {
    let (p, dir) = Person::with("e2e_settings", &[four()]);
    p.sign_in("Settings");
    assert_eq!(p.the(Role::Button, "Save settings").accessible_enabled(), Some(false), "nothing changed yet");
    p.fill("Shift A", "06:30");
    p.click(Role::Switch, "Only for OK cycles");
    p.button("Undo changes");
    assert_eq!(p.value("Shift A"), "07:00");
    p.fill("Shift A", "06:30");
    p.click(Role::Switch, "Only for OK cycles");
    p.fill("New password", "torque");
    p.fill("Repeat it", "torquE");
    p.button("Save settings");
    p.must_see("The two passwords are not the same");
    p.fill("Repeat it", "torque");
    p.button("Save settings");
    p.must_see("Settings saved");
    assert_eq!((p.s.borrow().cfg.shift.starts[0].clone(), p.s.borrow().cfg.xml_ok_only), ("06:30".to_string(), false));
    p.button("Sign out");
    p.tab("Settings");
    p.typed("admin\n");
    p.must_see("Wrong password");
    p.typed("torque\n");
    // an NG cycle writes a file now
    p.tab("Live");
    p.typed("A\nB\nC\nD\n");
    p.meter(&["9.5", "8.0", "12.0", "12.0", "4.0", "4.0", "20.0", "20.0"]);
    assert_eq!(xmlout::entries(&dir.join("xml").join("S4.xml")).unwrap().len(), 1);
    // the dummy: filled from that cycle, a value changed, saved elsewhere
    p.tab("Settings");
    p.button("Dummy XML");
    p.button("Fill from Live");
    assert_eq!([p.value("SN 4"), p.value("1st 1"), p.value("Average 1")], ["D", "9.50", "8.75"]);
    p.fill("1st 1", "8.5");
    assert_eq!(p.value("Average 1"), "8.25");
    let file = dir.join("dummy.xml");
    p.answer(&file);
    p.button("Generate XML");
    let xml = elements(&xmlout::entries(&file).unwrap()[0]);
    let x = |name: &str| xml.iter().find(|e| e.0 == name).unwrap().1.as_str();
    assert_eq!([x("Torque_1st_1"), x("Average_Torque_1"), x("Status"), x("Screwdriver_SN_4"), x("Average_Torque_4")], ["8.50", "8.25", "OKALL", "D", "20.00"]);
    p.button("Back to Settings");
    p.must_see("Files");
}

#[test]
fn the_torque_meter_page_by_mouse() {
    let (p, _dir) = Person::with("e2e_meter", &[prog("S1", "", 1, 2)]);
    p.typed("A\n");
    p.meter(&["8.1"]);
    p.sign_in("Torque Meter");
    p.must_see("8.1 lbf·in");
    p.button("How to set: Auto clear");
    p.must_see("PRG/SET");
    p.button("Close");
    p.pick("Unit shown on the meter", "kgf·cm");
    assert_eq!(p.s.borrow().cfg.meter_unit, Unit::KgfCm);
    p.fill("Name in the XML", "KTM-15");
    p.tab("Raw lines");
    assert_eq!(p.s.borrow().cfg.device, "KTM-15");
    p.must_see("8.1");
    p.tab("Meter");
}

// ---------------------------------------------------------------------- the layout

const CONTROLS: [Role; 7] = [Role::Button, Role::Tab, Role::TextInput, Role::Combobox, Role::Switch, Role::Checkbox, Role::RadioButton];

impl Person {
    /// Everything that is wrong with where things stand now.
    fn misplaced(&self, scrolls: bool) -> Vec<String> {
        let (width, height) = (self.win.size().width as f32, self.win.size().height as f32);
        let seen = |e: &ElementHandle| e.size().width > 0.5 && e.size().height > 0.5 && e.computed_opacity() > 0.0;
        let mut bad = Vec::new();
        let controls: Vec<(ElementHandle, String)> = CONTROLS.iter().flat_map(|r| self.all(*r).into_iter().map(move |e| { let n = format!("{:?} \"{}\"", r, label(&e)); (e, n) })).filter(|(e, _)| seen(e)).collect();
        let texts = self.all(Role::Text).into_iter().filter(|e| seen(e) && !label(e).is_empty()).map(|e| { let n = format!("the words \"{}\"", label(&e)); (e, n) });
        for (e, name) in controls.iter().cloned().chain(texts) {
            let [l, t, r, b] = edges(&e);
            if l < -0.5 || r > width + 0.5 || (!scrolls && (t < -0.5 || b > height + 0.5)) {
                bad.push(format!("{} leaves the window: {:?}", name, [l, t, r, b]));
            }
        }
        // a dialog lies on the page on purpose
        let st = self.st();
        if st.get_login_open() || st.get_confirm_open() || st.get_copy_open() {
            return bad;
        }
        for (i, (a, an)) in controls.iter().enumerate() {
            for (b, bn) in &controls[i + 1..] {
                let (x, y) = (edges(a), edges(b));
                let (w, h) = (x[2].min(y[2]) - x[0].max(y[0]), x[3].min(y[3]) - x[1].max(y[1]));
                if w > 1.0 && h > 1.0 {
                    bad.push(format!("{} lies on {}: {:?} {:?}", an, bn, x, y));
                }
            }
        }
        bad
    }

    fn check_places(&self, name: &str, scrolls: bool, bad: &mut Vec<String>) {
        for (x, y) in [(1000, 620), (1366, 768), (1920, 1080)] {
            self.st().set_toast("".into());
            self.size(x, y);
            self.look();
            // the page uses the whole width (an empty row once kept Live's right side narrow)
            let right = self.all(Role::Button).iter().map(|e| edges(e)).filter(|e| e[1] > 100.0).map(|e| e[2]).fold(0.0, f32::max);
            if self.page.borrow().as_str() == "live" && right < 0.95 * x as f32 {
                bad.push(format!("{} {}: the page ends at {}", name, x, right));
            }
            bad.extend(self.misplaced(scrolls).into_iter().map(|b| format!("{} {}: {}", name, x, b)));
        }
        self.size(1000, 620);
        self.look();
    }
}

fn long_names(drivers: u32) -> Program {
    Program { station: format!("A_LONG_STATION_NAME_&_ITS_NUMBER -0{}", drivers), jig: "JIG-12-WITH-A-VERY-LONG-NAME-FOR-THIS-STATION-ON-THE-LINE".into(), ..prog("", "", drivers, 5) }
}

#[test]
fn live_stays_in_its_place_at_every_size() {
    let list: Vec<Program> = (1..=4).map(long_names).collect();
    let (p, _dir) = Person::with("places_live", &list);
    let mut bad = Vec::new();
    p.check_places("no station", false, &mut bad);
    for l in &list {
        let n = l.drivers as usize;
        p.station(&l.station);
        p.check_places(&format!("{} empty", n), false, &mut bad);
        p.type_all(&names("KTM-SERIAL-NUMBER-0000", n));
        p.meter(&["8.0", "9.5"]);
        p.check_places(&format!("{} running", n), false, &mut bad);
        p.meter(&vec!["8.0"; 5 * n - 2]);
        p.check_places(&format!("{} done", n), false, &mut bad);
        // every station, but the box is only as wide as the pickers
        p.click(Role::TextInput, "Station");
        assert_eq!(p.all(Role::ListItem).len(), 4);
        p.click(Role::ListItem, &l.station);
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn the_other_pages_stay_in_their_place_at_every_size() {
    let list: Vec<Program> = (1..=4).map(long_names).collect();
    let (p, _dir) = Person::with("places_pages", &list);
    p.station(&list[3].station);
    for _ in 0..3 {
        p.cycle(&names("KTM-SERIAL-NUMBER-0000", 4), &["8.0", "8.1", "8.2", "7.9", "9.5"]);
    }
    let mut bad = Vec::new();
    p.tab("Program");
    p.check_places("sign in", false, &mut bad);
    p.typed("admin\n");
    p.check_places("program, new", false, &mut bad);
    p.click(Role::ListItem, &list[3].station);
    p.fill("Set 4", "x");
    p.button("Save");
    p.click(Role::Checkbox, "Tick all");
    p.check_places("program, all in use", false, &mut bad);
    p.tab("Torque Meter");
    // its right column scrolls in a low window
    p.check_places("meter", true, &mut bad);
    p.tab("Raw lines");
    p.check_places("raw lines", false, &mut bad);
    p.tab("Analyse");
    p.check_places("analyse", false, &mut bad);
    p.tab("Every reading");
    p.check_places("analyse, every reading", false, &mut bad);
    p.tab("Settings");
    p.click(Role::Switch, "Set it by hand");
    p.fill("Shift date", "never");
    p.button("Save settings");
    p.check_places("settings", false, &mut bad);
    p.button("Dummy XML");
    p.button("Fill from Live");
    p.fill("1st 4", "x");
    p.fill("Average 4", "1");
    p.fill("Shift", "Z");
    p.check_places("dummy", false, &mut bad);
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
