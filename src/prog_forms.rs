//! What the Program and Dummy XML forms work out by themselves, so nothing is typed twice. All of it
//! is plain data in and out; gui.rs carries it to and from the screen.

use chrono::{DateTime, Local};

use crate::cycle::{judge, mean2};
use crate::programs::{self, Program};
use crate::shift::ShiftRule;

/// The most names shown under BU or Model at once.
const SUGGEST_MAX: usize = 30;

fn eq(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// The Program form exactly as it is typed (indexes as the drop-downs count them).
#[derive(Clone, PartialEq, Debug, Default)]
pub struct ProgForm {
    pub bu: String,
    pub model: String,
    pub station: String,
    pub jig: String,
    pub unit: i32,
    /// Set, Hi and Low of each screwdriver the form shows
    pub torques: Vec<[String; 3]>,
    pub count: i32,
    pub drivers: i32,
}

impl ProgForm {
    /// The form for the next station of the same model: everything stays but Station and Jig name.
    pub fn for_another(&self) -> ProgForm {
        ProgForm { station: String::new(), jig: String::new(), ..self.clone() }
    }
}

/// What the Program screen remembers about its form.
#[derive(Default)]
pub struct Memo {
    /// the form as it was filled in by the app: anything different was typed and is not thrown away unasked
    pub clean: ProgForm,
    /// the jig name filled in from another program ("": none), until somebody types in the box
    pub jig_auto: String,
    pub jig_by_hand: bool,
    /// Dummy XML was filled once; opening it again leaves it alone
    pub dummy_filled: bool,
}

impl Memo {
    /// The form was filled by the app with `f`.
    pub fn filled(&mut self, f: &ProgForm) {
        self.clean = f.clone();
        self.jig_auto.clear();
        self.jig_by_hand = false;
    }

    /// True when the form holds something typed that is not saved. A jig name the app filled in is not typed.
    pub fn typed(&self, now: &ProgForm) -> bool {
        let mut now = now.clone();
        if !self.jig_auto.is_empty() && now.jig == self.jig_auto {
            now.jig = self.clean.jig.clone();
        }
        now != self.clean
    }

    /// The jig name to show after Station (or BU, Model) of a new program changed, and the program it
    /// comes from. None: leave the box as it is. Only an empty box or one the app filled is touched.
    pub fn jig_for(&mut self, now: &ProgForm, all: &[Program]) -> Option<(String, Option<String>)> {
        let ours = !self.jig_auto.is_empty() && now.jig == self.jig_auto;
        if self.jig_by_hand || !(now.jig.trim().is_empty() || ours) {
            return None;
        }
        match known_jig(all, &now.bu, &now.model, &now.station) {
            Some(p) => {
                self.jig_auto = p.jig.clone();
                (now.jig != p.jig).then(|| (p.jig.clone(), Some(p.title())))
            }
            None if ours => {
                self.jig_auto.clear();
                Some((String::new(), None))
            }
            None => None,
        }
    }
}

/// The saved program whose jig fits a station of this name best: same BU and Model first, then the same
/// BU, then any; the newest of those that are equally near.
fn known_jig<'a>(all: &'a [Program], bu: &str, model: &str, station: &str) -> Option<&'a Program> {
    if station.trim().is_empty() {
        return None;
    }
    all.iter()
        .filter(|p| eq(&p.station, station) && !p.jig.trim().is_empty())
        .max_by_key(|p| if !eq(&p.bu, bu) { 0 } else if !eq(&p.model, model) { 1 } else { 2 })
}

/// BU names already in use that fit what is typed. Nothing when the only one is already typed.
pub fn suggest_bu(all: &[Program], typed: &str) -> Vec<String> {
    suggest(programs::distinct(all.iter().map(|p| p.bu.as_str())), typed)
}

/// Model names already in use that fit what is typed, those of the BU in the form first.
pub fn suggest_model(all: &[Program], bu: &str, typed: &str) -> Vec<String> {
    let own = all.iter().filter(|p| eq(&p.bu, bu));
    let other = all.iter().filter(|p| !eq(&p.bu, bu));
    suggest(programs::distinct(own.chain(other).map(|p| p.model.as_str())), typed)
}

fn suggest(names: Vec<String>, typed: &str) -> Vec<String> {
    let mut hits: Vec<String> = names.into_iter().filter(|n| programs::hit(n, typed)).collect();
    if hits.len() == 1 && hits[0] == typed.trim() {
        return Vec::new();
    }
    // names that begin with the typed text first; the sort keeps the order otherwise
    let t = typed.trim().to_lowercase();
    hits.sort_by_key(|n| !n.to_lowercase().starts_with(&t));
    hits.truncate(SUGGEST_MAX);
    hits
}

/// Where the program at `at` is after the programs `gone` were removed; None when it is one of them.
pub fn index_after(at: usize, gone: &[usize]) -> Option<usize> {
    (!gone.contains(&at)).then(|| at - gone.iter().filter(|g| **g < at).count())
}

/// A typed number; a comma is taken as the decimal point.
pub fn number(s: &str) -> Option<f64> {
    s.trim().replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite())
}

/// One screwdriver's boxes on Dummy XML.
pub struct DummyRow {
    /// the readings in use only
    pub values: Vec<String>,
    pub low: String,
    pub hi: String,
    /// the average typed by hand, if it was
    pub ave_by_hand: Option<String>,
}

/// The Dummy XML boxes the worked-out ones depend on.
pub struct DummyIn<'a> {
    /// the screwdrivers in use only
    pub rows: &'a [DummyRow],
    pub when: Option<DateTime<Local>>,
    pub rule: &'a ShiftRule,
}

/// Averages, status, shift and shift date. "" where something needed is missing or not a number, so an
/// old result never stands beside new readings.
#[derive(Debug, PartialEq, Default)]
pub struct DummyOut {
    /// one for each screwdriver
    pub aves: Vec<String>,
    pub status: String,
    pub shift: String,
    pub shift_date: String,
}

pub fn dummy(i: &DummyIn) -> DummyOut {
    let mut out = DummyOut::default();
    let mut oks = Vec::new();
    for r in i.rows {
        let values: Option<Vec<f64>> = r.values.iter().map(|v| number(v)).collect();
        let values = values.filter(|v| !v.is_empty());
        let worked_out = values.as_ref().map(|v| crate::xmlout::num(mean2(v))).unwrap_or_default();
        // the status judges the average that is written, also one typed by hand
        let ave = number(r.ave_by_hand.as_ref().unwrap_or(&worked_out));
        oks.push(match (&values, ave, number(&r.low), number(&r.hi)) {
            (Some(v), Some(ave), Some(lo), Some(hi)) => Some(judge(ave, lo, hi) && v.iter().all(|x| judge(*x, lo, hi))),
            _ => None,
        });
        out.aves.push(worked_out);
    }
    if let Some(oks) = oks.into_iter().collect::<Option<Vec<bool>>>().filter(|o| !o.is_empty()) {
        out.status = if oks.iter().all(|ok| *ok) { "OK" } else { "NG" }.into();
    }
    if let Some(t) = i.when {
        let (shift, date) = ShiftRule { manual: false, ..i.rule.clone() }.at(t);
        out.shift = shift;
        out.shift_date = date;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::Unit;
    use chrono::TimeZone;

    fn prog(bu: &str, model: &str, station: &str, jig: &str) -> Program {
        Program { bu: bu.into(), model: model.into(), station: station.into(), unit: Unit::LbfIn, set: 8.0, max: 9.0, low: 7.0, more: Vec::new(), count: 5, jig: jig.into(), drivers: 1 }
    }

    fn form() -> ProgForm {
        ProgForm { bu: "CISCO".into(), model: "M1".into(), station: "ST1".into(), jig: "J1".into(), unit: 2, torques: vec![["8,5", "9", "7"].map(String::from), ["12", "13", "11"].map(String::from)], count: 2, drivers: 1 }
    }

    #[test]
    fn another_keeps_all_but_station_and_jig() {
        let f = form().for_another();
        assert_eq!(f, ProgForm { station: "".into(), jig: "".into(), ..form() });
        assert_eq!((f.torques, f.unit, f.count, f.drivers), (form().torques, 2, 2, 1));
    }

    #[test]
    fn typed_or_not() {
        let mut m = Memo::default();
        m.filled(&form().for_another());
        assert!(!m.typed(&form().for_another()));
        assert!(m.typed(&ProgForm { station: "S".into(), ..form().for_another() }));
        // a jig the app filled in is nothing the user typed
        m.jig_auto = "J9".into();
        assert!(!m.typed(&ProgForm { jig: "J9".into(), ..form().for_another() }));
        assert!(m.typed(&ProgForm { jig: "J8".into(), ..form().for_another() }));
    }

    #[test]
    fn jig_of_a_known_station() {
        let all = [prog("A", "M", "ST1", "OLD"), prog("B", "X", "ST1", "B-JIG"), prog("A", "N", "ST1", "NEW"), prog("A", "M", "ST2", "")];
        let f = |bu: &str, model: &str, station: &str, jig: &str| ProgForm { bu: bu.into(), model: model.into(), station: station.into(), jig: jig.into(), ..Default::default() };
        let fill = |f: ProgForm| Memo::default().jig_for(&f, &all);
        assert_eq!(fill(f("A", "M", "st1 ", "")), Some(("OLD".into(), Some("A · M · ST1".into()))));
        assert_eq!(fill(f("A", "Q", "ST1", "")).unwrap().0, "NEW");
        assert_eq!(fill(f("b", "Q", "ST1", "")).unwrap().0, "B-JIG");
        assert_eq!(fill(f("C", "Q", "ST1", "")).unwrap().0, "NEW");
        for none in [f("A", "M", "ST2", ""), f("A", "M", "", ""), f("A", "M", "ST", ""), f("A", "M", "ST1", "MINE")] {
            assert_eq!(fill(none), None);
        }
    }

    #[test]
    fn a_filled_jig_follows_the_station_until_typed() {
        let all = [prog("A", "M", "ST1", "J1"), prog("A", "M", "ST12", "J12")];
        let f = |station: &str, jig: &str| ProgForm { station: station.into(), jig: jig.into(), ..Default::default() };
        let mut m = Memo::default();
        assert_eq!(m.jig_for(&f("ST1", ""), &all).unwrap().0, "J1");
        assert_eq!(m.jig_for(&f("ST1", "J1"), &all), None);
        assert_eq!(m.jig_for(&f("ST12", "J1"), &all).unwrap().0, "J12");
        assert_eq!(m.jig_for(&f("ST123", "J12"), &all), Some(("".into(), None)));
        assert_eq!(m.jig_for(&f("ST1", ""), &all).unwrap().0, "J1");
        // emptied or changed by hand: never filled again
        m.jig_by_hand = true;
        assert_eq!(m.jig_for(&f("ST12", ""), &all), None);
        assert_eq!(m.jig_for(&f("ST12", "J1"), &all), None);
        m.filled(&ProgForm::default());
        assert_eq!(m.jig_for(&f("ST12", ""), &all).unwrap().0, "J12");
    }

    #[test]
    fn names_in_use() {
        let all = [prog("CISCO", "FIC-1", "1", ""), prog("cisco", "FIC-2", "1", ""), prog("JUNIPER", "MX-FIC", "1", ""), prog("ARISTA", "FIC-1", "1", "")];
        assert_eq!(suggest_bu(&all, ""), ["CISCO", "JUNIPER", "ARISTA"]);
        assert_eq!(suggest_bu(&all, "is"), ["CISCO", "ARISTA"]);
        assert_eq!(suggest_bu(&all, "a"), ["ARISTA"]);
        assert!(suggest_bu(&all, "CISCO").is_empty());
        assert_eq!(suggest_bu(&all, "cisco"), ["CISCO"]);
        assert!(suggest_bu(&all, "NEW BU").is_empty());
        assert_eq!(suggest_model(&all, "juniper", ""), ["MX-FIC", "FIC-1", "FIC-2"]);
        assert_eq!(suggest_model(&all, "juniper", "fic"), ["FIC-1", "FIC-2", "MX-FIC"]);
    }

    #[test]
    fn index_after_a_delete() {
        assert_eq!(index_after(3, &[0, 2, 5]), Some(1));
        assert_eq!(index_after(2, &[2]), None);
        assert_eq!(index_after(0, &[1]), Some(0));
    }

    #[test]
    fn dummy_values() {
        let rule = ShiftRule { manual: true, manual_shift: "C".into(), manual_date: "2020-01-01".into(), ..Default::default() };
        let t = Local.with_ymd_and_hms(2026, 12, 11, 14, 5, 0).unwrap();
        let run = |v: &[&str], low: &str, hi: &str, hand: Option<&str>, when| {
            let values: Vec<String> = v.iter().map(|s| s.to_string()).collect();
            let o = dummy(&DummyIn { rows: &[DummyRow { values, low: low.into(), hi: hi.into(), ave_by_hand: hand.map(String::from) }], when, rule: &rule });
            (o.aves[0].clone(), o.status, o.shift, o.shift_date)
        };
        let s = |a: &str, b: &str, c: &str, d: &str| (a.to_string(), b.to_string(), c.to_string(), d.to_string());
        assert_eq!(run(&["8", "8,01"], "7", "9", None, Some(t)), s("8.01", "OK", "A", "2026-12-11"));
        assert_eq!(run(&["6.9", "8.1"], "7", "9", None, None), s("7.50", "NG", "", ""));
        // half typed: nothing old stays
        assert_eq!(run(&["8", ""], "7", "9", None, None), s("", "", "", ""));
        assert_eq!(run(&["8"], "7", "x", None, None), s("8.00", "", "", ""));
        // an average typed by hand is the one judged
        assert_eq!(run(&["8"], "7", "9", Some("9.5"), None).1, "NG");
        assert_eq!(run(&["8"], "7", "9", Some(""), None).1, "");
        assert_eq!(run(&["nan"], "7", "9", None, None).0, "");
        // every screwdriver by its own limits; one that is half typed leaves the status open
        let row = |v: &str, low: &str, hi: &str| DummyRow { values: vec![v.into()], low: low.into(), hi: hi.into(), ave_by_hand: None };
        let status = |rows: &[DummyRow]| dummy(&DummyIn { rows, when: None, rule: &rule }).status;
        assert_eq!(status(&[row("8", "7", "9"), row("12", "11", "13")]), "OK");
        assert_eq!(status(&[row("8", "7", "9"), row("8", "11", "13")]), "NG");
        assert_eq!(status(&[row("6", "7", "9"), row("", "11", "13")]), "");
    }
}
