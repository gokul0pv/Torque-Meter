//! Programs: the fixed values an engineer enters for each BU / Model / Station
//! (torque unit, set, hi and low torque, number of readings per cycle).

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::units::Unit;

pub const MAX_COUNT: u32 = 5;
pub const MAX_DRIVERS: u32 = 3;

#[derive(Clone, PartialEq, Debug)]
pub struct Program {
    pub bu: String,
    pub model: String,
    pub station: String,
    pub unit: Unit,
    pub set: f64,
    pub max: f64,
    pub low: f64,
    pub count: u32,
    /// the jig used at this station (may be empty)
    pub jig: String,
    /// how many screwdrivers the station uses, 1 to MAX_DRIVERS
    pub drivers: u32,
}

impl Program {
    pub fn same_key(&self, o: &Program) -> bool {
        self.bu.trim().eq_ignore_ascii_case(o.bu.trim())
            && self.model.trim().eq_ignore_ascii_case(o.model.trim())
            && self.station.trim().eq_ignore_ascii_case(o.station.trim())
    }

    pub fn title(&self) -> String {
        format!("{} · {} · {}", self.bu, self.model, self.station)
    }

    /// The number of screwdrivers to work with: always 1 to MAX_DRIVERS, whatever a programs.json
    /// edited by hand holds, so the SN interlock always has a box to check.
    pub fn screwdrivers(&self) -> u32 {
        self.drivers.clamp(1, MAX_DRIVERS)
    }

    fn to_json(&self) -> Value {
        json!({
            "bu": self.bu, "model": self.model, "station": self.station,
            "unit": self.unit.key(), "set": self.set, "max": self.max, "low": self.low, "count": self.count,
            "jig": self.jig, "drivers": self.drivers,
        })
    }

    fn from_json(v: &Value) -> Option<Program> {
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
        let n = |k: &str| v.get(k).and_then(|x| x.as_f64().or_else(|| x.as_str().and_then(|t| t.trim().parse().ok())));
        let p = Program {
            bu: s("bu"),
            model: s("model"),
            station: s("station"),
            // no unit is an old file's lbf·in; a unit nobody knows must not become one
            unit: if s("unit").is_empty() { Unit::LbfIn } else { Unit::from_key(&s("unit"))? },
            set: n("set")?,
            max: n("max")?,
            low: n("low")?,
            count: n("count")? as u32,
            jig: s("jig"),
            drivers: n("drivers").map(|d| d as u32).unwrap_or(1),
        };
        Some(p)
    }
}

/// Checks a program before it is saved. `editing` is the index being replaced, if any.
pub fn validate(p: &Program, all: &[Program], editing: Option<usize>) -> Result<(), String> {
    let bad = |c: char| matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|');
    for (name, v) in [("BU", &p.bu), ("Model", &p.model), ("Station", &p.station)] {
        if v.trim().is_empty() {
            return Err(format!("{} is empty", name));
        }
        if v.chars().any(|c| bad(c) || c.is_control()) {
            return Err(format!("{} cannot contain \\ / : * ? \" < > |", name));
        }
        if v.trim().chars().count() > 150 {
            return Err(format!("{} is longer than 150 characters", name));
        }
    }
    if p.jig.chars().any(|c| c.is_control()) {
        return Err("Jig name has characters that cannot be used".into());
    }
    if p.jig.trim().chars().count() > 150 {
        return Err("Jig name is longer than 150 characters".into());
    }
    for (name, v) in [("Set torque", p.set), ("Hi torque", p.max), ("Low torque", p.low)] {
        if !v.is_finite() || v <= 0.0 {
            return Err(format!("{} must be a number above 0", name));
        }
    }
    if p.low >= p.max {
        return Err("Low torque must be below Hi torque".into());
    }
    if p.set < p.low || p.set > p.max {
        return Err("Set torque must be between Low and Hi torque".into());
    }
    if p.count < 1 || p.count > MAX_COUNT {
        return Err(format!("No. of count must be 1 to {}", MAX_COUNT));
    }
    if p.drivers < 1 || p.drivers > MAX_DRIVERS {
        return Err(format!("No. of screwdriver must be 1 to {}", MAX_DRIVERS));
    }
    if all.iter().enumerate().any(|(i, o)| Some(i) != editing && o.same_key(p)) {
        return Err(format!("{} already exists", p.title()));
    }
    Ok(())
}

pub fn file(dir: &Path) -> PathBuf {
    dir.join("programs.json")
}

pub fn load(dir: &Path) -> Result<Vec<Program>, String> {
    load_file(&file(dir))
}

/// Programs from any programs file (an export from another station, or programs.json).
fn load_file(path: &Path) -> Result<Vec<Program>, String> {
    load_counted(path).map(|(list, _)| list)
}

/// The same, and how many entries were left out because a value is missing or cannot be read.
pub fn load_counted(path: &Path) -> Result<(Vec<Program>, usize), String> {
    let path = path.to_path_buf();
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((Vec::new(), 0)),
        Err(e) => return Err(format!("cannot read {}: {}", path.display(), e)),
    };
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("{} is damaged: {}", path.display(), e))?;
    let Some(all) = v.get("programs").and_then(|p| p.as_array()) else {
        return Err(format!("{} is not a programs file", path.display()));
    };
    let list: Vec<Program> = all.iter().filter_map(Program::from_json).collect();
    let left_out = all.len() - list.len();
    Ok((list, left_out))
}

/// Saves the programs. When the file there now could not be read whole, it is first kept beside it as
/// programs.damaged-<time>.json: what the app could not show is never wiped by the next save.
pub fn save(dir: &Path, all: &[Program]) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
    let path = file(dir);
    match std::fs::read(&path) {
        Ok(_) if !matches!(load_counted(&path), Ok((_, 0))) => {
            let aside = path.with_extension(format!("damaged-{}.json", chrono::Local::now().format("%Y%m%d_%H%M%S")));
            std::fs::copy(&path, &aside).map_err(|e| format!("cannot keep the old {}: {}", path.display(), e))?;
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("cannot read {}: {}", path.display(), e)),
    }
    save_file(&path, all)
}

/// Written to a temporary file first, put on the disk and then renamed, so neither a crash nor a
/// power cut leaves half a file.

pub fn save_file(path: &Path, all: &[Program]) -> Result<(), String> {
    let path = path.to_path_buf();
    let tmp = path.with_extension("json.tmp");
    let body = json!({ "programs": all.iter().map(|p| p.to_json()).collect::<Vec<_>>() });
    let text = serde_json::to_string_pretty(&body).unwrap_or_default();
    crate::xmlout::write_synced(&tmp, text.as_bytes()).map_err(|e| format!("cannot write {}: {}", tmp.display(), e))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("cannot save {}: {}", path.display(), e))
}

/// True when every word of `filter` is found (ignoring case) in BU, Model or Station.
pub fn matches(p: &Program, filter: &str) -> bool {
    let hay = format!("{} {} {}", p.bu, p.model, p.station).to_lowercase();
    filter.split_whitespace().all(|w| hay.contains(&w.to_lowercase()))
}

/// Text search for the drop-downs: every word must be in the value (ignoring case).
pub fn hit(value: &str, filter: &str) -> bool {
    let v = value.to_lowercase();
    filter.split_whitespace().all(|w| v.contains(&w.to_lowercase()))
}

/// Distinct values in first-seen order, ignoring case.
pub fn distinct<'a>(it: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in it {
        if !out.iter().any(|o| o.eq_ignore_ascii_case(s)) {
            out.push(s.to_string());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn sample() -> Program {
        Program { bu: "CISCO".into(), model: "M1".into(), station: "ST1".into(), unit: Unit::LbfIn, set: 8.0, max: 9.0, low: 7.0, count: 5, jig: String::new(), drivers: 1 }
    }

    #[test]
    fn rules() {
        let p = sample();
        assert!(validate(&p, &[], None).is_ok());
        assert!(validate(&Program { low: 9.5, ..p.clone() }, &[], None).is_err());
        assert!(validate(&Program { set: 9.5, ..p.clone() }, &[], None).is_err());
        assert!(validate(&Program { count: 6, ..p.clone() }, &[], None).is_err());
        assert!(validate(&Program { count: 0, ..p.clone() }, &[], None).is_err());
        assert!(validate(&Program { model: " ".into(), ..p.clone() }, &[], None).is_err());
        assert!(validate(&Program { station: "a/b".into(), ..p.clone() }, &[], None).is_err());
        let dup = Program { bu: "cisco".into(), ..p.clone() };
        assert!(validate(&dup, &[p.clone()], None).is_err());
        assert!(validate(&dup, &[p.clone()], Some(0)).is_ok());
    }

    #[test]
    fn jig_and_screwdriver_rules() {
        let p = sample();
        for d in 1..=3 {
            assert!(validate(&Program { drivers: d, ..p.clone() }, &[], None).is_ok());
        }
        for d in [0, 4] {
            assert_eq!(validate(&Program { drivers: d, ..p.clone() }, &[], None).unwrap_err(), "No. of screwdriver must be 1 to 3");
        }
        let jig = |j: &str| validate(&Program { jig: j.into(), ..p.clone() }, &[], None);
        assert!(jig("").is_ok());
        assert!(jig("JIG/07 \\ A:B \"x\" <1>|?*").is_ok());
        assert!(jig(&"j".repeat(150)).is_ok());
        assert_eq!(jig(&"j".repeat(151)).unwrap_err(), "Jig name is longer than 150 characters");
        assert_eq!(jig("a\tb").unwrap_err(), "Jig name has characters that cannot be used");
    }

    #[test]
    fn json_with_and_without_jig_and_drivers() {
        let old = json!({"bu": "B", "model": "M", "station": "S", "unit": "lbf.in", "set": 8.0, "max": 9.0, "low": 7.0, "count": 5});
        let p = Program::from_json(&old).unwrap();
        assert_eq!((p.jig.as_str(), p.drivers), ("", 1));
        let mut new = old.clone();
        new["jig"] = json!(" JIG-07 ");
        new["drivers"] = json!(3);
        let p = Program::from_json(&new).unwrap();
        assert_eq!((p.jig.as_str(), p.drivers), ("JIG-07", 3));
        assert_eq!(Program::from_json(&p.to_json()).unwrap(), p);
        new["drivers"] = json!("2");
        assert_eq!(Program::from_json(&new).unwrap().drivers, 2);
        new["drivers"] = json!("two");
        assert_eq!(Program::from_json(&new).unwrap().drivers, 1);
    }

    #[test]
    fn screwdrivers_stay_1_to_3() {
        for (typed, used) in [(0, 1), (1, 1), (2, 2), (3, 3), (9, 3)] {
            assert_eq!(Program { drivers: typed, ..sample() }.screwdrivers(), used);
        }
    }

    #[test]
    fn searching() {
        let p = sample();
        assert!(matches(&p, ""));
        assert!(matches(&p, "cis st1"));
        assert!(!matches(&p, "juniper"));
        assert!(hit("FIC30480", "304"));
        assert!(!hit("FIC30480", "x"));
    }

    #[test]
    fn save_and_load() {
        let dir = std::env::temp_dir().join(format!("ktm_prog_{}", std::process::id()));
        let list = vec![sample(), Program { station: "ST2".into(), count: 3, jig: "JIG-2".into(), drivers: 3, ..sample() }];
        save(&dir, &list).unwrap();
        assert_eq!(load(&dir).unwrap(), list);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(load(&dir).unwrap(), Vec::<Program>::new());
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ktm_{}_{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn aside(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path())
            .filter(|p| p.file_name().unwrap().to_string_lossy().contains("damaged"))
            .map(|p| std::fs::read_to_string(p).unwrap()).collect();
        v.sort();
        v
    }

    #[test]
    fn a_file_that_cannot_be_read_whole_is_kept_when_saving() {
        let dir = temp("aside");
        // cut off: nothing loads, and the first program saved after that must not wipe it
        for old in ["{ \"programs\": [ {\"bu\": \"CIS", "{\"other\": 1}"] {
            for e in std::fs::read_dir(&dir).unwrap() { std::fs::remove_file(e.unwrap().path()).unwrap(); }
            std::fs::write(file(&dir), old).unwrap();
            assert!(load(&dir).is_err());
            save(&dir, &[sample()]).unwrap();
            assert_eq!(load(&dir).unwrap(), [sample()]);
            assert_eq!(aside(&dir), [old]);
            // a good file is not copied again and again
            save(&dir, &[sample()]).unwrap();
            assert_eq!(aside(&dir).len(), 1);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn programs_left_out_are_counted_and_kept() {
        let dir = temp("partly");
        let good = sample().to_json();
        let mut no_set = good.clone();
        no_set["set"] = json!("eight");
        let mut unit = good.clone();
        unit["unit"] = json!("furlong");
        let text = json!({ "programs": [good, no_set, unit] }).to_string();
        std::fs::write(file(&dir), &text).unwrap();
        // an unknown unit is not quietly taken for lbf·in
        assert_eq!(load_counted(&file(&dir)).unwrap(), (vec![sample()], 2));
        save(&dir, &load(&dir).unwrap()).unwrap();
        assert_eq!(aside(&dir), [text]);
        assert_eq!(load_counted(&file(&dir)).unwrap().1, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
