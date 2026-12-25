//! The parts of the Analyse, Settings and Torque Meter screens that need no window:
//! what the station search lists, whether a setting was changed, which list is on screen.

use crate::config::Settings;
use crate::cycle::Check;
use crate::programs;
use crate::shift;
use crate::units::{convert, Unit};

/// The stations Analyse can show: every program, then the ones that are only in the history
/// (deleted or renamed programs keep their cycles).
pub fn stations(programs: impl Iterator<Item = String>, history: impl Iterator<Item = String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    programs.chain(history).filter(|k| seen.insert(k.clone())).collect()
}

/// What a search box lists for the text in it, by the rules of Live's pickers: every word must be in
/// the value, and a box that still shows the present value (just opened) lists everything.
pub fn search(all: &[String], current: &str, typed: &str) -> Vec<String> {
    let filter = if typed.trim().eq_ignore_ascii_case(current.trim()) { "" } else { typed };
    all.iter().filter(|v| programs::hit(v, filter)).cloned().collect()
}

/// The readings and average of a cycle in the unit Analyse works in: a program whose unit was changed
/// has older cycles in the old one, and limits, mean and Cpk need one unit. The table shows them as saved.
pub fn in_unit(c: &Check, from: Unit, unit: Unit) -> (Vec<f64>, f64) {
    (c.values.iter().map(|v| convert(*v, from, unit)).collect(), convert(c.ave, from, unit))
}

/// The Raw lines view is on screen: only then its list is filled.
pub fn raw_on_screen(page: &str, raw_view: bool) -> bool {
    page == "meter" && raw_view
}

/// Everything typed or switched on the Settings screen that waits for Save.
#[derive(Clone, PartialEq, Debug)]
pub struct SettingsForm {
    pub data: String,
    pub xml: String,
    pub xml_on: bool,
    pub xml_ok: bool,
    pub animations: bool,
    pub password: String,
    pub repeat: String,
    pub starts: [String; 3],
    pub manual: bool,
    /// index in shift::NAMES
    pub pick: i32,
    pub date: String,
}

impl SettingsForm {
    /// The form as it shows the saved settings: no password typed.
    pub fn of(c: &Settings) -> SettingsForm {
        SettingsForm {
            data: c.data_dir.clone(),
            xml: c.xml_dir.clone(),
            xml_on: c.xml_enabled,
            xml_ok: c.xml_ok_only,
            animations: c.animations,
            password: String::new(),
            repeat: String::new(),
            starts: c.shift.starts.clone(),
            manual: c.shift.manual,
            pick: shift::NAMES.iter().position(|n| *n == c.shift.manual_shift).unwrap_or(0) as i32,
            date: c.shift.manual_date.clone(),
        }
    }

    /// Something differs from the saved settings. Spaces around a text are not kept by Save, so they
    /// are no change; in a password they are.
    pub fn changed(&self, saved: &Settings) -> bool {
        self.trimmed() != SettingsForm::of(saved).trimmed()
    }

    fn trimmed(&self) -> SettingsForm {
        let mut f = self.clone();
        for t in [&mut f.data, &mut f.xml, &mut f.date].into_iter().chain(f.starts.iter_mut()) {
            *t = t.trim().to_string();
        }
        f
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn stations_only_in_the_history_stay_reachable() {
        let all = stations(list(&["A · M · ST1", "A · M · ST2"]).into_iter(), list(&["A · M · OLD", "A · M · ST1", "A · M · OLD"]).into_iter());
        assert_eq!(all, list(&["A · M · ST1", "A · M · ST2", "A · M · OLD"]));
        assert_eq!(search(&all, "A · M · ST1", "old"), list(&["A · M · OLD"]));
    }

    #[test]
    fn search_matches_like_live() {
        let all = list(&["CISCO · FIC30480 · ST1", "CISCO · FIC30480 · ST2", "NOKIA · N7 · ST1"]);
        let now = "CISCO · FIC30480 · ST1";
        // just opened or emptied: everything
        assert_eq!(search(&all, now, now).len(), 3);
        assert_eq!(search(&all, now, "cisco · fic30480 · st1").len(), 3);
        assert_eq!(search(&all, now, "").len(), 3);
        // every word, any order, any case
        assert_eq!(search(&all, now, "st1 cis"), list(&["CISCO · FIC30480 · ST1"]));
        assert_eq!(search(&all, now, "st1").len(), 2);
        assert_eq!(search(&all, now, " NOKIA "), list(&["NOKIA · N7 · ST1"]));
        assert!(search(&all, now, "st9").is_empty());
    }

    #[test]
    fn cycles_in_an_older_unit_are_converted() {
        let line = "2026-12-01 08:00:00,CISCO,M1,ST1,kgf.cm,10.00,11.00,9.00,2,10.00,10.40,,,,10.20,OK,a.xml,SN,A,2026-12-01";
        let r = crate::history::parse_row(line).unwrap();
        let c = r.check(0).unwrap();
        let (v, ave) = in_unit(&c, r.unit, Unit::LbfIn);
        assert!((v[0] - 8.68).abs() < 0.01 && (v[1] - 9.03).abs() < 0.01 && (ave - 8.85).abs() < 0.01);
        assert_eq!(in_unit(&c, r.unit, Unit::KgfCm), (vec![10.0, 10.4], 10.2));
    }

    #[test]
    fn raw_lines_only_in_their_view() {
        assert!(raw_on_screen("meter", true));
        assert!(!raw_on_screen("meter", false));
        assert!(!raw_on_screen("live", true));
    }

    #[test]
    fn every_setting_counts_as_a_change() {
        let saved = Settings::default();
        let same = SettingsForm::of(&saved);
        assert!(!same.changed(&saved));
        let edits: [fn(&mut SettingsForm); 13] = [
            |f| f.data.push('x'),
            |f| f.xml.push('x'),
            |f| f.xml_on = !f.xml_on,
            |f| f.xml_ok = !f.xml_ok,
            |f| f.animations = !f.animations,
            |f| f.password = "new".into(),
            |f| f.repeat = " ".into(),
            |f| f.starts[0] = "06:00".into(),
            |f| f.starts[1] = "14:00".into(),
            |f| f.starts[2] = "22:00".into(),
            |f| f.manual = !f.manual,
            |f| f.pick = 2,
            |f| f.date = "2026-12-11".into(),
        ];
        for (i, edit) in edits.iter().enumerate() {
            let mut f = same.clone();
            edit(&mut f);
            assert!(f.changed(&saved), "edit {}", i);
        }
        // put back, or only spaces around it: nothing to save
        let mut f = same.clone();
        f.data = format!(" {} ", f.data);
        f.starts[0] = "07:00 ".into();
        assert!(!f.changed(&saved));
    }

    #[test]
    fn saved_changes_are_no_changes_any_more() {
        let mut c = Settings::default();
        let mut f = SettingsForm::of(&c);
        f.manual = true;
        f.pick = 1;
        assert!(f.changed(&c));
        c.shift.manual = true;
        c.shift.manual_shift = "B".into();
        assert!(!f.changed(&c));
        assert_eq!(f, SettingsForm::of(&c));
    }
}
