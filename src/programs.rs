//! Programs: the fixed values an engineer enters for each BU / Model / Station
//! (torque unit, set, hi and low torque, number of readings per cycle).

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::units::Unit;

pub const MAX_COUNT: u32 = 5;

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

    fn to_json(&self) -> Value {
        json!({
            "bu": self.bu, "model": self.model, "station": self.station,
            "unit": self.unit.key(), "set": self.set, "max": self.max, "low": self.low, "count": self.count,
        })
    }

    fn from_json(v: &Value) -> Option<Program> {
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
        let n = |k: &str| v.get(k).and_then(|x| x.as_f64().or_else(|| x.as_str().and_then(|t| t.trim().parse().ok())));
        let p = Program {
            bu: s("bu"),
            model: s("model"),
            station: s("station"),
            unit: Unit::from_key(&s("unit")).unwrap_or(Unit::LbfIn),
            set: n("set")?,
            max: n("max")?,
            low: n("low")?,
            count: n("count")? as u32,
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
    if let Some(i) = all.iter().enumerate().position(|(i, o)| Some(i) != editing && o.same_key(p)) {
        return Err(format!("{} already exists (row {})", p.title(), i + 1));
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
pub fn load_file(path: &Path) -> Result<Vec<Program>, String> {
    let path = path.to_path_buf();
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("cannot read {}: {}", path.display(), e)),
    };
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("{} is damaged: {}", path.display(), e))?;
    let list = v.get("programs").and_then(|p| p.as_array()).cloned().unwrap_or_default();
    Ok(list.iter().filter_map(Program::from_json).collect())
}

/// Written to a temporary file first and then renamed, so a crash never leaves half a file.
pub fn save(dir: &Path, all: &[Program]) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
    save_file(&file(dir), all)
}

pub fn save_file(path: &Path, all: &[Program]) -> Result<(), String> {
    let path = path.to_path_buf();
    let tmp = path.with_extension("json.tmp");
    let body = json!({ "programs": all.iter().map(|p| p.to_json()).collect::<Vec<_>>() });
    let text = serde_json::to_string_pretty(&body).unwrap_or_default();
    std::fs::write(&tmp, text).map_err(|e| format!("cannot write {}: {}", tmp.display(), e))?;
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
        Program { bu: "CISCO".into(), model: "M1".into(), station: "ST1".into(), unit: Unit::LbfIn, set: 8.0, max: 9.0, low: 7.0, count: 5 }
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
        let list = vec![sample(), Program { station: "ST2".into(), count: 3, ..sample() }];
        save(&dir, &list).unwrap();
        assert_eq!(load(&dir).unwrap(), list);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(load(&dir).unwrap(), Vec::<Program>::new());
    }
}
