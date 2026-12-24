//! Settings: kept in smart_torque_meter.json beside the exe (or in %LOCALAPPDATA%\SmartTorqueMeter when the exe folder
//! is read-only). The data folder (programs, history, logs) and the XML folder are chosen here.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::shift::ShiftRule;
use crate::units::Unit;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Direction {
    Cw,
    Ccw,
    Both,
}

impl Direction {
    pub const ALL: [Direction; 3] = [Direction::Cw, Direction::Ccw, Direction::Both];
    pub fn label(self) -> &'static str {
        match self {
            Direction::Cw => "CW only (+), CCW ignored",
            Direction::Ccw => "CCW only (-), CW ignored",
            Direction::Both => "Both directions",
        }
    }
    fn key(self) -> &'static str {
        match self {
            Direction::Cw => "cw",
            Direction::Ccw => "ccw",
            Direction::Both => "both",
        }
    }
    /// The torque to count, or None when this direction is ignored.
    pub fn accept(self, v: f64) -> Option<f64> {
        match self {
            Direction::Cw if v > 0.0 => Some(v),
            Direction::Ccw if v < 0.0 => Some(-v),
            Direction::Both if v != 0.0 => Some(v.abs()),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub data_dir: String,
    pub xml_dir: String,
    pub xml_enabled: bool,
    /// XML only for OK cycles (off: NG cycles get one too, with Status NG)
    pub xml_ok_only: bool,
    pub port: String,
    pub auto_port: bool,
    pub port_serial: String,
    pub meter_unit: Unit,
    pub direction: Direction,
    pub demo: bool,
    pub device: String,
    pub pw_hash: String,
    pub last_bu: String,
    pub last_model: String,
    pub last_station: String,
    pub shift: ShiftRule,
    /// movement in the window (off for a slow PC: everything changes at once)
    pub animations: bool,
}

pub fn hash(pw: &str) -> String {
    let d = Sha256::digest(format!("ktm-link|{}", pw).as_bytes());
    d.iter().map(|b| format!("{:02x}", b)).collect()
}

/// The folder for settings and default data: the exe folder when it can be written, else LOCALAPPDATA.
pub fn base_dir() -> PathBuf {
    if let Ok(d) = std::env::var("SMART_TORQUE_HOME") {
        return PathBuf::from(d);
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        let probe = dir.join(".stm_write_test");
        if std::fs::write(&probe, b"x").is_ok() {
            let _ = std::fs::remove_file(&probe);
            return dir;
        }
    }
    let local = std::env::var("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
    local.join("SmartTorqueMeter")
}

impl Default for Settings {
    fn default() -> Self {
        let base = base_dir();
        Settings {
            data_dir: base.join("data").to_string_lossy().into_owned(),
            xml_dir: base.join("XMLFiles").to_string_lossy().into_owned(),
            xml_enabled: true,
            xml_ok_only: true,
            port: "COM9".into(),
            auto_port: true,
            port_serial: String::new(),
            meter_unit: Unit::LbfIn,
            direction: Direction::Cw,
            demo: false,
            device: "KTM-150".into(),
            pw_hash: hash("admin"),
            last_bu: String::new(),
            last_model: String::new(),
            last_station: String::new(),
            shift: ShiftRule::default(),
            animations: true,
        }
    }
}

impl Settings {
    pub fn path() -> PathBuf {
        base_dir().join("smart_torque_meter.json")
    }

    pub fn load() -> Settings {
        let mut s = Settings::default();
        let Ok(text) = std::fs::read_to_string(Self::path()) else { return s };
        let Ok(Value::Object(m)) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) else { return s };
        let t = |k: &str| m.get(k).and_then(|v| v.as_str()).map(str::to_string);
        let b = |k: &str| m.get(k).and_then(|v| v.as_bool());
        if let Some(v) = t("data_dir").filter(|v| !v.trim().is_empty()) { s.data_dir = v; }
        if let Some(v) = t("xml_dir").filter(|v| !v.trim().is_empty()) { s.xml_dir = v; }
        if let Some(v) = b("xml_enabled") { s.xml_enabled = v; }
        if let Some(v) = b("xml_ok_only") { s.xml_ok_only = v; }
        if let Some(v) = t("port").filter(|v| !v.trim().is_empty()) { s.port = v; }
        if let Some(v) = b("auto_port") { s.auto_port = v; }
        if let Some(v) = t("port_serial") { s.port_serial = v; }
        if let Some(u) = t("meter_unit").and_then(|v| Unit::from_key(&v)) { s.meter_unit = u; }
        if let Some(d) = t("direction").and_then(|v| Direction::ALL.into_iter().find(|d| d.key() == v)) { s.direction = d; }
        if let Some(v) = b("demo") { s.demo = v; }
        if let Some(v) = t("device").filter(|v| !v.trim().is_empty()) { s.device = v; }
        if let Some(v) = t("pw_hash").filter(|v| v.len() == 64) { s.pw_hash = v; }
        if let Some(v) = t("last_bu") { s.last_bu = v; }
        if let Some(v) = t("last_model") { s.last_model = v; }
        if let Some(v) = t("last_station") { s.last_station = v; }
        for (i, k) in ["shift_a", "shift_b", "shift_c"].iter().enumerate() {
            if let Some(v) = t(k).filter(|v| crate::shift::parse_hm(v).is_some()) { s.shift.starts[i] = v; }
        }
        if let Some(v) = b("animations") { s.animations = v; }
        if let Some(v) = b("shift_manual") { s.shift.manual = v; }
        if let Some(v) = t("shift_manual_name").filter(|v| crate::shift::NAMES.contains(&v.as_str())) { s.shift.manual_shift = v; }
        if let Some(v) = t("shift_manual_date") { s.shift.manual_date = v; }
        s
    }

    pub fn save(&self) -> Result<(), String> {
        let mut m = Map::new();
        m.insert("data_dir".into(), json!(self.data_dir));
        m.insert("xml_dir".into(), json!(self.xml_dir));
        m.insert("xml_enabled".into(), json!(self.xml_enabled));
        m.insert("xml_ok_only".into(), json!(self.xml_ok_only));
        m.insert("port".into(), json!(self.port));
        m.insert("auto_port".into(), json!(self.auto_port));
        m.insert("port_serial".into(), json!(self.port_serial));
        m.insert("meter_unit".into(), json!(self.meter_unit.key()));
        m.insert("direction".into(), json!(self.direction.key()));
        m.insert("demo".into(), json!(self.demo));
        m.insert("device".into(), json!(self.device));
        m.insert("pw_hash".into(), json!(self.pw_hash));
        m.insert("last_bu".into(), json!(self.last_bu));
        m.insert("last_model".into(), json!(self.last_model));
        m.insert("last_station".into(), json!(self.last_station));
        m.insert("shift_a".into(), json!(self.shift.starts[0]));
        m.insert("shift_b".into(), json!(self.shift.starts[1]));
        m.insert("shift_c".into(), json!(self.shift.starts[2]));
        m.insert("shift_manual".into(), json!(self.shift.manual));
        m.insert("shift_manual_name".into(), json!(self.shift.manual_shift));
        m.insert("shift_manual_date".into(), json!(self.shift.manual_date));
        m.insert("animations".into(), json!(self.animations));
        let path = Self::path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(&Value::Object(m)).unwrap_or_default())
            .and_then(|_| std::fs::rename(&tmp, &path))
            .map_err(|e| format!("cannot save settings {}: {}", path.display(), e))
    }

    pub fn data(&self) -> PathBuf {
        PathBuf::from(&self.data_dir)
    }

    pub fn xml(&self) -> PathBuf {
        PathBuf::from(&self.xml_dir)
    }

    pub fn check_password(&self, pw: &str) -> bool {
        hash(pw) == self.pw_hash
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directions() {
        assert_eq!(Direction::Cw.accept(5.8), Some(5.8));
        assert_eq!(Direction::Cw.accept(-5.8), None);
        assert_eq!(Direction::Cw.accept(0.0), None);
        assert_eq!(Direction::Ccw.accept(-5.8), Some(5.8));
        assert_eq!(Direction::Both.accept(-5.8), Some(5.8));
    }

    #[test]
    fn password() {
        let s = Settings::default();
        assert!(s.check_password("admin"));
        assert!(!s.check_password("Admin"));
    }
}
