//! Every finished cycle (OK and NG) goes into a monthly CSV in the data folder:
//! history/history_YYYY-MM.csv. The Analyse screen and the Live trend read them back.

use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, NaiveDateTime, TimeZone};

use crate::units::Unit;

pub const HEADER: &str = "Date_Time,BU,Model,Station,Unit,Set,Hi,Low,Count,1st_Torque,2nd_Torque,3rd_Torque,4th_Torque,5th_Torque,Average_Torque,Status,XML,Screwdriver_SN,Shift,Shift_Date";

#[derive(Clone, PartialEq, Debug)]
pub struct Record {
    pub time: DateTime<Local>,
    pub bu: String,
    pub model: String,
    pub station: String,
    pub unit: Unit,
    pub set: f64,
    pub max: f64,
    pub low: f64,
    pub count: u32,
    pub values: Vec<f64>,
    pub ave: f64,
    pub ok: bool,
    pub xml: String,
    /// the screwdriver's serial number typed on Live
    pub barcode: String,
    pub shift: String,
    pub shift_date: String,
}

impl Record {
    pub fn key(&self) -> String {
        format!("{} · {} · {}", self.bu, self.model, self.station)
    }
}

pub fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

pub fn split_csv(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(std::mem::take(&mut cur)),
            c => cur.push(c),
        }
    }
    out.push(cur);
    out
}

pub fn row(r: &Record) -> String {
    let mut f: Vec<String> = vec![
        r.time.format("%Y-%m-%d %H:%M:%S").to_string(),
        csv_field(&r.bu),
        csv_field(&r.model),
        csv_field(&r.station),
        r.unit.key().into(),
        format!("{:.2}", r.set),
        format!("{:.2}", r.max),
        format!("{:.2}", r.low),
        r.count.to_string(),
    ];
    for i in 0..5 {
        f.push(r.values.get(i).map(|v| format!("{:.2}", v)).unwrap_or_default());
    }
    f.push(format!("{:.2}", r.ave));
    f.push(if r.ok { "OK".into() } else { "NG".into() });
    f.push(csv_field(&r.xml));
    f.push(csv_field(&r.barcode));
    f.push(csv_field(&r.shift));
    f.push(csv_field(&r.shift_date));
    f.join(",")
}

pub fn parse_row(line: &str) -> Option<Record> {
    let f = split_csv(line.trim_end_matches(['\r', '\n']));
    if f.len() < 16 {
        return None;
    }
    let naive = NaiveDateTime::parse_from_str(&f[0], "%Y-%m-%d %H:%M:%S").ok()?;
    let time = Local.from_local_datetime(&naive).earliest()?;
    let n = |i: usize| f[i].trim().parse::<f64>().ok();
    let values = (9..14).filter_map(n).collect();
    Some(Record {
        time,
        bu: f[1].clone(),
        model: f[2].clone(),
        station: f[3].clone(),
        unit: Unit::from_key(&f[4]).unwrap_or(Unit::LbfIn),
        set: n(5)?,
        max: n(6)?,
        low: n(7)?,
        count: f[8].trim().parse().ok()?,
        values,
        ave: n(14)?,
        ok: f[15].trim().eq_ignore_ascii_case("OK"),
        xml: f.get(16).cloned().unwrap_or_default(),
        barcode: f.get(17).cloned().unwrap_or_default(),
        shift: f.get(18).cloned().unwrap_or_default(),
        shift_date: f.get(19).cloned().unwrap_or_default(),
    })
}

pub fn folder(data: &Path) -> PathBuf {
    data.join("history")
}

pub fn append(data: &Path, r: &Record) -> std::io::Result<PathBuf> {
    let dir = folder(data);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("history_{}.csv", r.time.format("%Y-%m")));
    let new = !path.exists();
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path)?;
    if new {
        // BOM so Excel opens the names right
        f.write_all(format!("\u{feff}{}\r\n", HEADER).as_bytes())?;
    }
    f.write_all(format!("{}\r\n", row(r)).as_bytes())?;
    Ok(path)
}

/// All records in the data folder, oldest first.
pub fn load_all(data: &Path) -> Vec<Record> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder(data))
        .map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default();
    files.retain(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("csv")));
    files.sort();
    let mut out: Vec<Record> = Vec::new();
    for p in files {
        if let Ok(text) = std::fs::read_to_string(&p) {
            out.extend(text.lines().skip(1).filter_map(parse_row));
        }
    }
    out.sort_by_key(|r| r.time);
    out
}

pub fn export(path: &Path, rows: &[&Record]) -> std::io::Result<()> {
    let mut s = format!("\u{feff}{}\r\n", HEADER);
    for r in rows {
        s.push_str(&row(r));
        s.push_str("\r\n");
    }
    std::fs::write(path, s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let time = Local.with_ymd_and_hms(2026, 12, 11, 10, 42, 59).unwrap();
        let r = Record {
            time, bu: "CISCO".into(), model: "M,1".into(), station: "ST\"1".into(), unit: Unit::LbfIn,
            set: 8.0, max: 9.0, low: 7.0, count: 3, values: vec![8.0, 8.2, 7.9], ave: 8.03, ok: true, xml: "a.xml".into(), barcode: "SN,1".into(), shift: "A".into(), shift_date: "2026-12-11".into(),
        };
        assert_eq!(parse_row(&row(&r)).unwrap(), r);
        let dir = std::env::temp_dir().join(format!("ktm_hist_{}", std::process::id()));
        append(&dir, &r).unwrap();
        append(&dir, &Record { ok: false, xml: String::new(), ..r.clone() }).unwrap();
        let all = load_all(&dir);
        assert_eq!(all.len(), 2);
        assert!(all[0].ok && !all[1].ok);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
