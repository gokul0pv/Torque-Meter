//! Every finished cycle (OK and NG) goes into a monthly CSV in the data folder:
//! history/history_YYYY-MM.csv. The Analyse screen and the Live trend read them back.

use std::io::{BufRead, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, NaiveDateTime, TimeZone};

use crate::cycle::Check;
use crate::programs::{Torque, MAX_DRIVERS};
use crate::units::Unit;

pub const HEADER: &str = "Date_Time,BU,Model,Station,Unit,Set,Hi,Low,Count,1st_Torque,2nd_Torque,3rd_Torque,4th_Torque,5th_Torque,Average_Torque,Status,XML,Screwdriver_SN,Shift,Shift_Date,Jig_Name,No_of_Screwdriver,Screwdriver_SN_2,Screwdriver_SN_3,Set_2,Hi_2,Low_2,1st_Torque_2,2nd_Torque_2,3rd_Torque_2,4th_Torque_2,5th_Torque_2,Average_Torque_2,Set_3,Hi_3,Low_3,1st_Torque_3,2nd_Torque_3,3rd_Torque_3,4th_Torque_3,5th_Torque_3,Average_Torque_3,Screwdriver_SN_4,Set_4,Hi_4,Low_4,1st_Torque_4,2nd_Torque_4,3rd_Torque_4,4th_Torque_4,5th_Torque_4,Average_Torque_4";

#[derive(Clone, PartialEq, Debug)]
pub struct Record {
    pub time: DateTime<Local>,
    pub bu: String,
    pub model: String,
    pub station: String,
    pub unit: Unit,
    /// screwdriver 1: its torque, readings and average
    pub set: f64,
    pub max: f64,
    pub low: f64,
    pub count: u32,
    pub values: Vec<f64>,
    pub ave: f64,
    /// screwdrivers 2 to 4. None in a row of version 1.2, which had one torque for all
    pub more: Vec<Check>,
    /// all screwdrivers together
    pub ok: bool,
    pub xml: String,
    /// the screwdrivers' serial numbers typed on Live, one for each screwdriver
    pub sns: Vec<String>,
    pub shift: String,
    pub shift_date: String,
    pub jig: String,
    /// how many screwdrivers the station used, 1 to 4
    pub drivers: u32,
}

impl Record {
    pub fn key(&self) -> String {
        format!("{} · {} · {}", self.bu, self.model, self.station)
    }

    /// The screwdriver at `i`, counted from 0; None where the row has nothing of it.
    pub fn check(&self, i: usize) -> Option<Check> {
        match i.checked_sub(1) {
            None => Some(Check { torque: Torque { set: self.set, max: self.max, low: self.low }, values: self.values.clone(), ave: self.ave }),
            Some(k) => self.more.get(k).cloned(),
        }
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

/// Where the SN of each screwdriver stands in a row, and the first of the nine columns with the torque,
/// readings and average of screwdrivers 2 to 4. A new version only adds columns at the end, so the
/// rows and headers of the older ones stay right.
const SN_AT: [usize; MAX_DRIVERS as usize] = [17, 22, 23, 42];
const MORE_AT: [usize; MAX_DRIVERS as usize - 1] = [24, 33, 43];
const MORE_COLUMNS: usize = 9;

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
    let sn = |i: usize| csv_field(r.sns.get(i).map(String::as_str).unwrap_or(""));
    f.push(sn(0));
    f.push(csv_field(&r.shift));
    f.push(csv_field(&r.shift_date));
    f.push(csv_field(&r.jig));
    f.push(r.drivers.to_string());
    f.push(sn(1));
    f.push(sn(2));
    for k in 0..MAX_DRIVERS as usize - 1 {
        if k == 2 {
            f.push(sn(3));
        }
        match r.more.get(k) {
            Some(c) => {
                f.extend([c.torque.set, c.torque.max, c.torque.low].map(|v| format!("{:.2}", v)));
                f.extend((0..5).map(|i| c.values.get(i).map(|v| format!("{:.2}", v)).unwrap_or_default()));
                f.push(format!("{:.2}", c.ave));
            }
            None => f.extend(vec![String::new(); MORE_COLUMNS]),
        }
    }
    f.join(",")
}

pub fn parse_row(line: &str) -> Option<Record> {
    let f = split_csv(line.trim_end_matches(['\r', '\n']));
    if f.len() < 16 {
        return None;
    }
    let naive = NaiveDateTime::parse_from_str(&f[0], "%Y-%m-%d %H:%M:%S").ok()?;
    let time = Local.from_local_datetime(&naive).earliest()?;
    let n = |i: usize| f.get(i).and_then(|t| t.trim().parse::<f64>().ok());
    let values = (9..14).filter_map(n).collect();
    let text = |i: usize| f.get(i).cloned().unwrap_or_default();
    let drivers = f.get(21).and_then(|d| d.trim().parse::<u32>().ok()).unwrap_or(1).clamp(1, MAX_DRIVERS);
    let sns = SN_AT.iter().take(drivers as usize).map(|&i| text(i)).collect();
    let more = (1..drivers as usize)
        .map_while(|k| {
            let at = MORE_AT[k - 1];
            let torque = Torque { set: n(at)?, max: n(at + 1)?, low: n(at + 2)? };
            Some(Check { torque, values: (at + 3..at + 8).filter_map(n).collect(), ave: n(at + 8)? })
        })
        .collect();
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
        more,
        ok: f[15].trim().eq_ignore_ascii_case("OK"),
        xml: text(16),
        sns,
        shift: text(18),
        shift_date: text(19),
        jig: text(20),
        drivers,
    })
}

pub fn folder(data: &Path) -> PathBuf {
    data.join("history")
}

pub fn append(data: &Path, r: &Record) -> std::io::Result<PathBuf> {
    let dir = folder(data);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("history_{}.csv", r.time.format("%Y-%m")));
    // an empty file (a power cut right after it was made) still needs its header
    let new = std::fs::metadata(&path).map(|m| m.len() == 0).unwrap_or(true);
    if !new {
        // a row is never lost over the header: if it cannot be brought up to date, append anyway
        let _ = upgrade_header(&path);
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path)?;
    if !new && !ends_with_newline(&path) {
        // half a row left by a power cut, or a file saved by an editor: this row gets its own line
        f.write_all(b"\r\n")?;
    }
    if new {
        // BOM so Excel opens the names right
        f.write_all(format!("\u{feff}{}\r\n", HEADER).as_bytes())?;
    }
    f.write_all(format!("{}\r\n", row(r)).as_bytes())?;
    Ok(path)
}

fn ends_with_newline(path: &Path) -> bool {
    let last = || -> std::io::Result<u8> {
        let mut f = std::fs::File::open(path)?;
        f.seek(SeekFrom::End(-1))?;
        let mut b = [0u8];
        f.read_exact(&mut b)?;
        Ok(b[0])
    };
    last().map(|b| b == b'\n').unwrap_or(true)
}

/// Closing while the month file is still held by another program (open in Excel): the row goes into a
/// file of its own beside it, which `load_all` reads like the others.
pub fn append_beside(data: &Path, r: &Record) -> std::io::Result<PathBuf> {
    let dir = folder(data);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("history_{}_more.csv", r.time.format("%Y-%m")));
    let head = if path.exists() { String::new() } else { format!("\u{feff}{}\r\n", HEADER) };
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path)?;
    f.write_all(format!("{}{}\r\n", head, row(r)).as_bytes())?;
    Ok(path)
}

/// A month file started by an older version has fewer column names. Only its first line is
/// rewritten; the BOM, the line end and every row stay byte for byte. The new file is on the disk
/// in full (.tmp, synced) before it takes the old one's place, so a power cut loses no row.
/// The rest of the file is only read when its first line is out of date.
fn upgrade_header(path: &Path) -> std::io::Result<()> {
    let mut old = std::io::BufReader::new(std::fs::File::open(path)?);
    let mut first = Vec::new();
    old.read_until(b'\n', &mut first)?;
    let bom: &[u8] = if first.starts_with(b"\xef\xbb\xbf") { b"\xef\xbb\xbf" } else { b"" };
    let name_end = first.iter().rposition(|&b| b != b'\r' && b != b'\n').map(|i| i + 1).unwrap_or(0);
    let names = &first[bom.len().min(name_end)..name_end];
    if names.is_empty() || names == HEADER.as_bytes() || !HEADER.as_bytes().starts_with(names) {
        return Ok(());
    }
    let line_end = if name_end < first.len() { &first[name_end..] } else { b"\r\n" };
    let mut body = [bom, HEADER.as_bytes(), line_end].concat();
    old.read_to_end(&mut body)?;
    // Windows does not replace a file that is still open
    drop(old);
    let tmp = path.with_extension("csv.tmp");
    let done = write_synced(&tmp, &body).and_then(|_| std::fs::rename(&tmp, path));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// Returns once the bytes are on the disk itself, not only in the system's cache; the file is closed.
pub fn write_synced(path: &Path, body: &[u8]) -> std::io::Result<()> {
    let mut f = std::fs::File::create(path)?;
    f.write_all(body)?;
    f.sync_all()
}

/// The last `n` records of one station (`key` as in `Record::key`), oldest first. `all` is oldest first.
pub fn last_of<'a>(all: &'a [Record], key: &str, n: usize) -> Vec<&'a Record> {
    let mut out: Vec<&Record> = all.iter().rev().filter(|r| r.key() == key).take(n).collect();
    out.reverse();
    out
}

/// Puts a finished cycle in its place by time: one whose XML file took long comes in after later ones.
pub fn insert(all: &mut Vec<Record>, r: Record) {
    let at = all.iter().rposition(|o| o.time <= r.time).map_or(0, |i| i + 1);
    all.insert(at, r);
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
        // one byte that is not UTF-8 (a file saved again by Excel) must not hide the whole month;
        // the header has no date, so it is no row
        if let Ok(bytes) = std::fs::read(&p) {
            out.extend(String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}').lines().filter_map(parse_row));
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

    const OLD_HEADER: &str = "Date_Time,BU,Model,Station,Unit,Set,Hi,Low,Count,1st_Torque,2nd_Torque,3rd_Torque,4th_Torque,5th_Torque,Average_Torque,Status,XML,Screwdriver_SN,Shift,Shift_Date";
    const OLD_ROW: &str = "2026-12-01 08:00:00,CISCO,M1,ST1,lbf.in,8.00,9.00,7.00,3,8.00,8.20,7.90,,,8.03,OK,a.xml,SN0001,A,2026-12-01";

    fn rec() -> Record {
        let time = Local.with_ymd_and_hms(2026, 12, 11, 10, 42, 59).unwrap();
        Record {
            time, bu: "CISCO".into(), model: "M,1".into(), station: "ST\"1".into(), unit: Unit::LbfIn,
            set: 8.0, max: 9.0, low: 7.0, count: 3, values: vec![8.0, 8.2, 7.9], ave: 8.03, more: Vec::new(), ok: true, xml: "a.xml".into(), sns: vec!["SN,1".into()], shift: "A".into(), shift_date: "2026-12-11".into(),
            jig: String::new(), drivers: 1,
        }
    }

    #[test]
    fn a_late_cycle_goes_to_its_place() {
        let at = |s: i64, ok: bool| Record { time: rec().time + chrono::Duration::seconds(s), ok, ..rec() };
        let mut all = vec![at(0, true)];
        // the NG cycle needs no XML and is kept at once; the OK one before it waited for a slow share
        insert(&mut all, at(20, false));
        insert(&mut all, at(10, true));
        insert(&mut all, at(30, true));
        assert!(all.windows(2).all(|w| w[0].time < w[1].time));
        assert_eq!(last_of(&all, &rec().key(), 2).iter().map(|r| r.ok).collect::<Vec<_>>(), [false, true]);
        insert(&mut all, at(-5, true));
        assert_eq!(all[0].time, at(-5, true).time);
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ktm_{}_{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(folder(&dir)).unwrap();
        dir
    }

    #[test]
    fn old_header_is_the_start_of_the_new_one() {
        assert!(HEADER.starts_with(&format!("{},Jig_Name,No_of_Screwdriver,Screwdriver_SN_2,Screwdriver_SN_3,", OLD_HEADER)));
        assert_eq!(HEADER.split(',').count(), MORE_AT[2] + MORE_COLUMNS);
        let names = split_csv(HEADER);
        assert_eq!(SN_AT.map(|i| names[i].as_str()), ["Screwdriver_SN", "Screwdriver_SN_2", "Screwdriver_SN_3", "Screwdriver_SN_4"]);
        assert_eq!(MORE_AT.map(|i| names[i].as_str()), ["Set_2", "Set_3", "Set_4"]);
        // version 1.3 ended with the average of screwdriver 3
        assert!(HEADER.contains(",Average_Torque_3,Screwdriver_SN_4,"));
    }

    #[test]
    fn jig_and_screwdrivers_round_trip() {
        for (drivers, sns) in [(1, vec!["A"]), (2, vec!["A", "B,2"]), (3, vec!["A", "B", "C\"3"]), (4, vec!["A", "B", "C", "D,4"])] {
            let r = Record { jig: "JIG,7".into(), drivers, sns: sns.iter().map(|s| s.to_string()).collect(), ..rec() };
            assert_eq!(split_csv(&row(&r)).len(), HEADER.split(',').count());
            assert_eq!(parse_row(&row(&r)).unwrap(), r);
        }
    }

    #[test]
    fn every_screwdriver_keeps_its_torque_and_readings() {
        let c = |set: f64, v: &[f64]| Check::new(Torque { set, max: set + 1.0, low: set - 1.0 }, v);
        let (b, d, e) = (c(12.0, &[12.0, 12.1, 12.2]), c(4.0, &[4.0, 3.9, 4.4]), c(20.0, &[20.0, 20.1, 20.5]));
        for more in [vec![b.clone()], vec![b.clone(), d.clone()], vec![b.clone(), d.clone(), e.clone()]] {
            let drivers = more.len() as u32 + 1;
            let r = Record { drivers, sns: (0..drivers).map(|i| format!("S{}", i)).collect(), more: more.clone(), ..rec() };
            let back = parse_row(&row(&r)).unwrap();
            assert_eq!(back, r);
            assert_eq!(back.check(0).unwrap().ave, 8.03);
            assert_eq!((1..5).filter_map(|i| back.check(i)).collect::<Vec<_>>(), more);
            // each value stands under its own name
            let (names, cells) = (split_csv(HEADER), split_csv(&row(&r)));
            let cell = |n: &str| cells[names.iter().position(|x| x == n).unwrap()].as_str();
            assert_eq!((cell("Set_2"), cell("Low_2"), cell("3rd_Torque_2"), cell("4th_Torque_2"), cell("Average_Torque_2")), ("12.00", "11.00", "12.20", "", "12.10"));
            assert_eq!(cell("Average_Torque_3"), if drivers >= 3 { "4.10" } else { "" });
            assert_eq!((cell("Screwdriver_SN_4"), cell("Set_4"), cell("Average_Torque_4")), if drivers == 4 { ("S3", "20.00", "20.20") } else { ("", "", "") });
        }
    }

    #[test]
    fn old_rows_still_load() {
        let r = parse_row(OLD_ROW).unwrap();
        assert_eq!((r.jig.as_str(), r.drivers, r.sns.clone()), ("", 1, vec!["SN0001".to_string()]));
        // the oldest rows stopped at Status
        let short = OLD_ROW.split(',').take(16).collect::<Vec<_>>().join(",");
        let r = parse_row(&short).unwrap();
        assert_eq!((r.drivers, r.sns), (1, vec![String::new()]));
        // a count of screwdrivers outside 1 to 4 is brought inside
        assert_eq!(parse_row(&format!("{},J,0,,", OLD_ROW)).unwrap().drivers, 1);
        let r = parse_row(&format!("{},J,9,B,C", OLD_ROW)).unwrap();
        assert_eq!((r.drivers, r.sns.len()), (4, 4));
    }

    #[test]
    fn older_header_is_brought_up_to_date() {
        let dir = scratch("head");
        let path = folder(&dir).join("history_2026-12.csv");
        // the second row is not UTF-8 (a file saved again by Excel): its bytes must survive too
        let rows = [OLD_ROW.as_bytes(), b"\r\n", b"odd \xff row\n"].concat();
        std::fs::write(&path, [b"\xef\xbb\xbf", OLD_HEADER.as_bytes(), b"\r\n", &rows].concat()).unwrap();
        let r = Record { jig: "J1".into(), drivers: 2, sns: vec!["A".into(), "B".into()], ..rec() };
        append(&dir, &r).unwrap();
        append(&dir, &r).unwrap();
        let line = format!("{}\r\n", row(&r));
        let want = [b"\xef\xbb\xbf", HEADER.as_bytes(), b"\r\n", &rows, line.as_bytes(), line.as_bytes()].concat();
        assert_eq!(std::fs::read(&path).unwrap(), want);
        assert!(!path.with_extension("csv.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_and_new_rows_load_together() {
        let dir = scratch("mixed");
        std::fs::write(folder(&dir).join("history_2026-12.csv"), format!("\u{feff}{}\r\n{}\r\n", OLD_HEADER, OLD_ROW)).unwrap();
        let r = Record { jig: "J1".into(), ..rec() };
        append(&dir, &r).unwrap();
        assert_eq!(load_all(&dir), vec![parse_row(OLD_ROW).unwrap(), r]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn row_is_appended_when_the_header_cannot_be_rewritten() {
        let dir = scratch("stuck");
        let path = folder(&dir).join("history_2026-12.csv");
        std::fs::write(&path, format!("\u{feff}{}\r\n{}\r\n", OLD_HEADER, OLD_ROW)).unwrap();
        // a folder where the .tmp file should go
        std::fs::create_dir(path.with_extension("csv.tmp")).unwrap();
        append(&dir, &rec()).unwrap();
        assert_eq!(load_all(&dir).len(), 2);
        assert!(std::fs::read_to_string(&path).unwrap().starts_with(&format!("\u{feff}{}\r\n", OLD_HEADER)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_byte_that_is_not_utf8_hides_no_month() {
        let dir = scratch("bytes");
        let row2 = OLD_ROW.replace("ST1", "ST2");
        std::fs::write(folder(&dir).join("history_2026-12.csv"), [HEADER.as_bytes(), b"\r\n", b"odd \xb7 row\r\n", OLD_ROW.as_bytes(), b"\r\n", row2.as_bytes(), b"\r\n"].concat()).unwrap();
        assert_eq!(load_all(&dir).len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_row_after_a_half_written_one_is_kept() {
        let dir = scratch("half");
        let path = folder(&dir).join("history_2026-12.csv");
        std::fs::write(&path, format!("\u{feff}{}\r\n{}\r\n2026-12-01 09:0", HEADER, OLD_ROW)).unwrap();
        append(&dir, &rec()).unwrap();
        append(&dir, &rec()).unwrap();
        assert_eq!(load_all(&dir), vec![parse_row(OLD_ROW).unwrap(), rec(), rec()]);
        // no empty lines between whole rows
        assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), 5);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_empty_month_file_gets_its_header() {
        let dir = scratch("empty");
        let path = folder(&dir).join("history_2026-12.csv");
        std::fs::write(&path, "").unwrap();
        append(&dir, &rec()).unwrap();
        assert!(std::fs::read_to_string(&path).unwrap().starts_with(&format!("\u{feff}{}\r\n", HEADER)));
        assert_eq!(load_all(&dir), vec![rec()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rows_beside_a_busy_file_load_too() {
        let dir = scratch("beside");
        append(&dir, &rec()).unwrap();
        append_beside(&dir, &rec()).unwrap();
        append_beside(&dir, &rec()).unwrap();
        assert_eq!(load_all(&dir), vec![rec(), rec(), rec()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn last_thirty_of_one_station() {
        let mut all = Vec::new();
        for i in 0..31 {
            all.push(Record { station: "ST1".into(), xml: format!("one-{}", i), ..rec() });
            all.push(Record { station: "ST2".into(), xml: format!("two-{}", i), ..rec() });
        }
        let key = all[0].key();
        let got: Vec<&str> = last_of(&all, &key, 30).iter().map(|r| r.xml.as_str()).collect();
        let want: Vec<String> = (1..31).map(|i| format!("one-{}", i)).collect();
        assert_eq!(got, want);
        assert_eq!(last_of(&all, &key, 100).len(), 31);
        assert!(last_of(&all, "CISCO · M,1 · none", 30).is_empty());
        // the CSV of Live's chart: the header and those 30, as Analyse writes them
        let path = std::env::temp_dir().join(format!("ktm_last30_{}.csv", std::process::id()));
        export(&path, &last_of(&all, &key, 30)).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!((lines.len(), lines[0]), (31, format!("\u{feff}{}", HEADER).as_str()));
        assert_eq!(lines[1..].iter().map(|l| parse_row(l).unwrap().xml).collect::<Vec<_>>(), want);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn round_trip() {
        let r = rec();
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
