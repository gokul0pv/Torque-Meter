//! The XML written for a cycle (OK, and NG when Settings says so), in the same shape as Smart Screw Driver's vendor files:
//! no declaration, CRLF line ends, <LogEntries><LogEntry>, no newline after the last tag.
//! One file per station (<Station>.xml): a result for a station whose file is still waiting to be
//! picked up is added as one more <LogEntry>. Written as .tmp and renamed, so a pick-up program
//! never reads half a file.

use std::path::{Path, PathBuf};

use crate::cycle::Outcome;
use crate::programs::{Program, MAX_DRIVERS};

pub fn esc(v: &str) -> String {
    // XML 1.0 has no way to write these: one of them makes the whole file unreadable
    let v: String = v.chars().filter(|c| !matches!(c, '\0'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}')).collect();
    v.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

pub fn safe_name(s: &str) -> String {
    let s: String = s.trim().chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
    if s.is_empty() { "NA".into() } else { s }
}

pub fn num(v: f64) -> String {
    format!("{:.2}", v)
}

pub fn fields(p: &Program, o: &Outcome, device: &str, sns: &[String]) -> Vec<(String, String)> {
    // every SN element is always there; those the station does not use stay empty
    let sn = |i: usize| sns.get(i).filter(|_| i < p.screwdrivers() as usize).cloned().unwrap_or_default();
    let mut f: Vec<(String, String)> = vec![
        ("BU".into(), p.bu.clone()),
        ("Model".into(), p.model.clone()),
        ("Station".into(), p.station.clone()),
        ("Jig_Name".into(), p.jig.clone()),
        ("No_of_Screwdriver".into(), p.screwdrivers().to_string()),
        ("Screwdriver_SN".into(), sn(0)),
        ("Screwdriver_SN_2".into(), sn(1)),
        ("Screwdriver_SN_3".into(), sn(2)),
        ("Torque_Unit".into(), p.unit.key().into()),
        ("Set_Torque".into(), num(p.set)),
        ("Hi_Torque".into(), num(p.max)),
        ("Low_Torque".into(), num(p.low)),
        ("No_of_Count".into(), format!("{}/{}", o.checks.first().map_or(0, |c| c.values.len()), p.count)),
    ];
    const ORD: [&str; 5] = ["1st", "2nd", "3rd", "4th", "5th"];
    // the readings and average of the screwdriver at `d`; `tail`: "" for the first, then "_2", "_3"
    let readings = |f: &mut Vec<(String, String)>, d: usize, tail: &str| {
        let c = o.checks.get(d);
        for (i, name) in ORD.iter().enumerate() {
            f.push((format!("Torque_{}{}", name, tail), c.and_then(|c| c.values.get(i)).map(|v| num(*v)).unwrap_or_default()));
        }
        f.push((format!("Average_Torque{}", tail), c.map(|c| num(c.ave)).unwrap_or_default()));
    };
    readings(&mut f, 0, "");
    f.push(("Status".into(), if o.ok { "OK".into() } else { "NG".into() }));
    f.push(("Shift".into(), o.shift.clone()));
    f.push(("Shift_Date".into(), o.shift_date.clone()));
    f.push(("Date_Time".into(), o.time.format("%Y-%m-%d %H:%M:%S").to_string()));
    f.push(("Device".into(), device.into()));
    // what a version added comes after everything the one before it wrote: a reader of those files
    // finds each element where it was. Always there, empty where the station does not use them.
    // 1.3 added the torque of screwdrivers 2 and 3
    let torque = |f: &mut Vec<(String, String)>, d: usize| {
        let tail = format!("_{}", d + 1);
        let t = o.checks.get(d).map(|c| c.torque);
        for (name, v) in [("Set_Torque", t.map(|t| t.set)), ("Hi_Torque", t.map(|t| t.max)), ("Low_Torque", t.map(|t| t.low))] {
            f.push((format!("{}{}", name, tail), v.map(num).unwrap_or_default()));
        }
        readings(f, d, &tail);
    };
    // Status is the whole cycle's, these are each screwdriver's own
    let status = |f: &mut Vec<(String, String)>, d: usize| {
        let word = o.checks.get(d).map(|c| if c.ok() { "OK" } else { "NG" }).unwrap_or("");
        f.push((if d == 0 { "Screwdriver_Status".into() } else { format!("Screwdriver_Status_{}", d + 1) }, word.into()));
    };
    for d in 1..3 {
        torque(&mut f, d);
    }
    for d in 0..3 {
        status(&mut f, d);
    }
    // 1.4 added screwdriver 4
    for d in 3..MAX_DRIVERS as usize {
        f.push((format!("Screwdriver_SN_{}", d + 1), sn(d)));
        torque(&mut f, d);
        status(&mut f, d);
    }
    f
}

fn entry(fields: &[(String, String)]) -> String {
    let mut s = String::from("<LogEntry>\r\n");
    for (k, v) in fields {
        s.push_str(&format!("<{k}>{}</{k}>\r\n", esc(v)));
    }
    s.push_str("</LogEntry>");
    s
}

pub fn document(fields: &[(String, String)]) -> String {
    format!("<LogEntries>\r\n{}\r\n</LogEntries>", entry(fields))
}

/// Writes a file and waits until it is on the disk: renamed over the old one right after, a power cut
/// would otherwise leave an empty file.
pub fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::File::create(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

/// Writes a one-entry file at `path` (Dummy XML), replacing what is there; .tmp then rename.
pub fn save_document(path: &Path, fields: &[(String, String)]) -> std::io::Result<PathBuf> {
    let path = if path.extension().is_none() { path.with_extension("xml") } else { path.to_path_buf() };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("xml.tmp");
    let written = write_synced(&tmp, document(fields).as_bytes()).and_then(|_| std::fs::rename(&tmp, &path));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written.map(|_| path)
}

/// How many results the existing file at `path` holds when it sits in one of `real_dirs` (the XML
/// folder, the unsent folder); None when replacing it loses nothing real. Some(0): it cannot be read
/// now (locked, share gone), so nobody knows.
pub fn real_results(path: &Path, real_dirs: &[PathBuf]) -> Option<usize> {
    let path = if path.extension().is_none() { path.with_extension("xml") } else { path.to_path_buf() };
    let parent = path.parent()?;
    let same = |d: &PathBuf| match (std::fs::canonicalize(d), std::fs::canonicalize(parent)) {
        (Ok(a), Ok(b)) => a == b,
        _ => same_dir(d, parent),
    };
    if !real_dirs.iter().any(same) {
        return None;
    }
    match entries(&path) {
        Ok(all) if all.is_empty() => None,
        Ok(all) => Some(all.len()),
        Err(_) => Some(0),
    }
}

/// The station's file name: `<Station>.xml`, the name as typed. Only what Windows forbids in a file
/// name is replaced (\ / : * ? " < > | and control characters, trailing dots/spaces, device names).
pub fn station_file(p: &Program) -> String {
    let mut s: String = p.station.trim().chars()
        .map(|c| if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '_' } else { c })
        .collect();
    while s.ends_with('.') || s.ends_with(' ') {
        s.pop();
    }
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit());
    if s.is_empty() || reserved {
        s = format!("_{}", s);
    }
    format!("{}.xml", s)
}

/// Adds one entry to `dir/name`, creating the file when it is not there. A file that does not end
/// with </LogEntries>, or is not UTF-8, is never overwritten: it is renamed to .damaged-<time> and a new file started.
pub fn append(dir: &Path, name: &str, fields: &[(String, String)]) -> std::io::Result<PathBuf> {
    append_entries(dir, name, &[entry(fields)])
}

/// Every <LogEntry>…</LogEntry> in a station file, oldest first (none when there is no file).
pub fn entries(path: &Path) -> std::io::Result<Vec<String>> {
    let text = match std::fs::read(path) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut out = Vec::new();
    let mut rest = text.as_str();
    while let Some(a) = rest.find("<LogEntry>") {
        let Some(b) = rest[a..].find("</LogEntry>") else { break };
        let end = a + b + "</LogEntry>".len();
        out.push(rest[a..end].to_string());
        rest = &rest[end..];
    }
    Ok(out)
}

/// Adds whole entries (each `<LogEntry>…</LogEntry>`) in one rewrite: all reach the file, or none.
pub fn append_entries(dir: &Path, name: &str, items: &[String]) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(name);
    let joined = items.join("\r\n");
    let fresh = || format!("<LogEntries>\r\n{}\r\n</LogEntries>", joined);
    let body = match std::fs::read(&path) {
        Ok(old) => {
            // a file in another encoding counts as damaged: "" matches nothing below
            let t = std::str::from_utf8(&old).unwrap_or("").trim_end();
            match t.strip_suffix("</LogEntries>") {
                Some(head) if t.trim_start().trim_start_matches('\u{feff}').starts_with("<LogEntries>") => {
                    let mut head = head.to_string();
                    if !head.ends_with("\r\n") {
                        head.push_str("\r\n");
                    }
                    format!("{}{}\r\n</LogEntries>", head, joined)
                }
                _ => {
                    let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
                    std::fs::rename(&path, path.with_extension(format!("damaged-{}", stamp)))?;
                    fresh()
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => fresh(),
        Err(e) => return Err(e),
    };
    let tmp = path.with_extension("xml.tmp");
    if let Err(e) = write_synced(&tmp, body.as_bytes()) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    let mut last = None;
    for _ in 0..10 {
        match std::fs::rename(&tmp, &path) {
            Ok(()) => return Ok(path),
            Err(e) => {
                last = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
    }
    let _ = std::fs::remove_file(&tmp);
    Err(last.unwrap_or_else(|| std::io::Error::other("rename failed")))
}

/// A cycle's XML for the writer thread. `id` comes back in its `Done`.
pub struct Job {
    pub id: u64,
    pub dir: PathBuf,
    pub unsent: PathBuf,
    pub name: String,
    pub fields: Vec<(String, String)>,
}

pub enum Msg {
    Write(Job),
    /// offer what waits in `unsent` to `dir` now (start-up, Settings saved)
    Retry { dir: PathBuf, unsent: PathBuf },
}

pub enum Done {
    /// written; `resent` entries kept on this PC went first
    Saved { id: u64, path: PathBuf, resent: usize },
    /// the XML folder refused it: kept in the unsent folder (None: that failed too)
    Kept { id: u64, error: String, kept: Option<PathBuf> },
    /// entries kept on this PC reached the XML folder by the minute retry
    Resent(usize),
}

/// Adds `name`'s entries kept in `unsent` (then `extra`) to `dir/name` in one write and removes
/// them from `unsent`. Returns how many kept entries went.
pub fn deliver(dir: &Path, unsent: &Path, name: &str, extra: Option<String>) -> std::io::Result<(PathBuf, usize)> {
    let kept_path = unsent.join(name);
    let mut items = if same_dir(dir, unsent) { Vec::new() } else { entries(&kept_path)? };
    let kept = items.len();
    if kept == 0 && extra.is_none() {
        return Ok((dir.join(name), 0));
    }
    items.extend(extra);
    let path = append_entries(dir, name, &items)?;
    if kept > 0 && std::fs::remove_file(&kept_path).is_err() {
        // already in the XML folder: an old copy left here would go twice
        let _ = std::fs::write(&kept_path, b"");
    }
    Ok((path, kept))
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let n = |p: &Path| p.to_string_lossy().trim_end_matches(['\\', '/']).to_ascii_lowercase();
    n(a) == n(b)
}

/// Is a station file with something in it waiting in `unsent`? Other files there are none of ours, and
/// an empty one was sent already but could not be removed.
pub fn any_waiting(unsent: &Path) -> bool {
    std::fs::read_dir(unsent).is_ok_and(|list| {
        list.flatten().any(|e| {
            e.file_name().to_string_lossy().to_ascii_lowercase().ends_with(".xml") && e.metadata().map_or(true, |m| m.len() > 0)
        })
    })
}

/// Every station file waiting in `unsent`, offered to `dir`. (sent, still waiting)
pub fn retry_all(dir: &Path, unsent: &Path) -> (usize, usize) {
    let (mut sent, mut waiting) = (0, 0);
    if same_dir(dir, unsent) {
        return (0, 0);
    }
    let Ok(list) = std::fs::read_dir(unsent) else { return (0, 0) };
    for e in list.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.to_ascii_lowercase().ends_with(".xml") {
            continue;
        }
        match deliver(dir, unsent, &name, None) {
            Ok((_, n)) => sent += n,
            Err(_) => waiting += 1,
        }
    }
    (sent, waiting)
}

/// The writer thread: XML folders are often a network share, and a slow or missing share must
/// never freeze the window. Jobs are written in order; what the share refuses is kept in the
/// unsent folder and offered again with the next job for that station and once a minute.
pub fn spawn_writer() -> (std::sync::mpsc::Sender<Msg>, std::sync::mpsc::Receiver<Done>) {
    use std::sync::mpsc;
    let (tx, jobs) = mpsc::channel::<Msg>();
    let (done_tx, done) = mpsc::channel::<Done>();
    std::thread::Builder::new().name("xml-writer".into()).spawn(move || {
        let mut dirs: Option<(PathBuf, PathBuf)> = None;
        loop {
            let msg = match jobs.recv_timeout(std::time::Duration::from_secs(60)) {
                Ok(m) => Some(m),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            };
            match msg {
                Some(Msg::Write(job)) => {
                    dirs = Some((job.dir.clone(), job.unsent.clone()));
                    let one = entry(&job.fields);
                    let out = match deliver(&job.dir, &job.unsent, &job.name, Some(one)) {
                        Ok((path, resent)) => Done::Saved { id: job.id, path, resent },
                        Err(e) => {
                            let kept = if same_dir(&job.dir, &job.unsent) { None } else { append(&job.unsent, &job.name, &job.fields).ok() };
                            Done::Kept { id: job.id, error: e.to_string(), kept }
                        }
                    };
                    if done_tx.send(out).is_err() {
                        return;
                    }
                }
                Some(Msg::Retry { dir, unsent }) => {
                    dirs = Some((dir, unsent));
                    if let Some((d, u)) = &dirs {
                        let (n, _) = retry_all(d, u);
                        if n > 0 && done_tx.send(Done::Resent(n)).is_err() {
                            return;
                        }
                    }
                }
                None => {
                    if let Some((d, u)) = &dirs {
                        let (n, _) = retry_all(d, u);
                        if n > 0 && done_tx.send(Done::Resent(n)).is_err() {
                            return;
                        }
                    }
                }
            }
        }
    }).expect("xml writer thread");
    (tx, done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cycle::Check;
    use crate::programs::Torque;
    use crate::units::Unit;
    use chrono::TimeZone;

    #[test]
    fn exact_bytes_and_append() {
        let p = Program { bu: "CISCO".into(), model: "M-1".into(), station: "ST 2".into(), unit: Unit::LbfIn, set: 8.0, max: 9.0, low: 7.0, more: Vec::new(), count: 3, jig: "JIG-07".into(), drivers: 1 };
        let time = chrono::Local.with_ymd_and_hms(2026, 12, 11, 10, 42, 59).unwrap();
        let o = Outcome { checks: vec![Check::new(p.torque(0), &[8.0, 8.2, 7.9])], ok: true, time, shift: "A".into(), shift_date: "2026-12-11".into() };
        let f = fields(&p, &o, "KTM-150", &["SN0001".to_string()]);
        let one = concat!(
            "<LogEntry>\r\n<BU>CISCO</BU>\r\n<Model>M-1</Model>\r\n<Station>ST 2</Station>\r\n<Jig_Name>JIG-07</Jig_Name>\r\n<No_of_Screwdriver>1</No_of_Screwdriver>\r\n",
            "<Screwdriver_SN>SN0001</Screwdriver_SN>\r\n<Screwdriver_SN_2></Screwdriver_SN_2>\r\n<Screwdriver_SN_3></Screwdriver_SN_3>\r\n",
            "<Torque_Unit>lbf.in</Torque_Unit>\r\n<Set_Torque>8.00</Set_Torque>\r\n<Hi_Torque>9.00</Hi_Torque>\r\n",
            "<Low_Torque>7.00</Low_Torque>\r\n<No_of_Count>3/3</No_of_Count>\r\n",
            "<Torque_1st>8.00</Torque_1st>\r\n<Torque_2nd>8.20</Torque_2nd>\r\n<Torque_3rd>7.90</Torque_3rd>\r\n",
            "<Torque_4th></Torque_4th>\r\n<Torque_5th></Torque_5th>\r\n",
            "<Average_Torque>8.03</Average_Torque>\r\n<Status>OK</Status>\r\n<Shift>A</Shift>\r\n<Shift_Date>2026-12-11</Shift_Date>\r\n<Date_Time>2026-12-11 10:42:59</Date_Time>\r\n",
            "<Device>KTM-150</Device>\r\n",
            "<Set_Torque_2></Set_Torque_2>\r\n<Hi_Torque_2></Hi_Torque_2>\r\n<Low_Torque_2></Low_Torque_2>\r\n<Torque_1st_2></Torque_1st_2>\r\n<Torque_2nd_2></Torque_2nd_2>\r\n<Torque_3rd_2></Torque_3rd_2>\r\n<Torque_4th_2></Torque_4th_2>\r\n<Torque_5th_2></Torque_5th_2>\r\n<Average_Torque_2></Average_Torque_2>\r\n",
            "<Set_Torque_3></Set_Torque_3>\r\n<Hi_Torque_3></Hi_Torque_3>\r\n<Low_Torque_3></Low_Torque_3>\r\n<Torque_1st_3></Torque_1st_3>\r\n<Torque_2nd_3></Torque_2nd_3>\r\n<Torque_3rd_3></Torque_3rd_3>\r\n<Torque_4th_3></Torque_4th_3>\r\n<Torque_5th_3></Torque_5th_3>\r\n<Average_Torque_3></Average_Torque_3>\r\n",
            "<Screwdriver_Status>OK</Screwdriver_Status>\r\n<Screwdriver_Status_2></Screwdriver_Status_2>\r\n<Screwdriver_Status_3></Screwdriver_Status_3>\r\n",
            "<Screwdriver_SN_4></Screwdriver_SN_4>\r\n<Set_Torque_4></Set_Torque_4>\r\n<Hi_Torque_4></Hi_Torque_4>\r\n<Low_Torque_4></Low_Torque_4>\r\n<Torque_1st_4></Torque_1st_4>\r\n<Torque_2nd_4></Torque_2nd_4>\r\n<Torque_3rd_4></Torque_3rd_4>\r\n<Torque_4th_4></Torque_4th_4>\r\n<Torque_5th_4></Torque_5th_4>\r\n<Average_Torque_4></Average_Torque_4>\r\n<Screwdriver_Status_4></Screwdriver_Status_4>\r\n</LogEntry>");
        assert_eq!(document(&f), format!("<LogEntries>\r\n{}\r\n</LogEntries>", one));
        assert_eq!(station_file(&p), "ST 2.xml");
        let long = Program { station: "MARIPOSA_CPU_&_POWER_PVBA_SCREWING -07".into(), ..p.clone() };
        assert_eq!(station_file(&long), "MARIPOSA_CPU_&_POWER_PVBA_SCREWING -07.xml");
        assert_eq!(station_file(&Program { station: "a/b.".into(), ..p.clone() }), "a_b.xml");
        assert_eq!(station_file(&Program { station: "COM1".into(), ..p.clone() }), "_COM1.xml");

        let dir = std::env::temp_dir().join(format!("ktm_xml_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let a = append(&dir, "ST 2.xml", &f).unwrap();
        let b = append(&dir, "ST 2.xml", &f).unwrap();
        assert_eq!(a, b);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), format!("<LogEntries>\r\n{}\r\n{}\r\n</LogEntries>", one, one));
        assert!(!dir.join("ST 2.xml.tmp").exists());
        // a damaged file is kept aside, never overwritten
        std::fs::write(dir.join("ST-3.xml"), "<LogEntries>\r\n<LogEn").unwrap();
        append(&dir, "ST-3.xml", &f).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("ST-3.xml")).unwrap(), document(&f));
        assert!(std::fs::read_dir(&dir).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().contains("damaged")));
        // Dummy XML: a fresh one-entry file, the extension added when missing, replaced on a second save
        let d = save_document(&dir.join("dummy"), &f).unwrap();
        assert_eq!(d, dir.join("dummy.xml"));
        save_document(&d, &f).unwrap();
        assert_eq!(std::fs::read_to_string(&d).unwrap(), document(&f));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_to_four_screwdrivers() {
        let time = chrono::Local.with_ymd_and_hms(2026, 12, 11, 10, 42, 59).unwrap();
        // the second screwdriver is outside its own limits, though inside those of the first
        let torques = [Torque { set: 8.0, max: 9.0, low: 7.0 }, Torque { set: 12.0, max: 13.0, low: 11.0 }, Torque { set: 4.0, max: 5.0, low: 3.0 }, Torque { set: 20.0, max: 21.0, low: 19.0 }];
        let checks: Vec<Check> = torques.iter().zip([8.0, 8.5, 4.2, 20.5]).map(|(t, v)| Check::new(*t, &[v])).collect();
        let sns: Vec<String> = vec!["A&1".into(), "B2".into(), "C3".into(), "D4".into()];
        let tail = |a: &str, b: &str, c: &str, n: u32| format!(
            "<Station>ST1</Station>\r\n<Jig_Name>J&lt;1&gt;</Jig_Name>\r\n<No_of_Screwdriver>{n}</No_of_Screwdriver>\r\n<Screwdriver_SN>{a}</Screwdriver_SN>\r\n<Screwdriver_SN_2>{b}</Screwdriver_SN_2>\r\n<Screwdriver_SN_3>{c}</Screwdriver_SN_3>\r\n<Torque_Unit>");
        for (n, want) in [(1, tail("A&amp;1", "", "", 1)), (2, tail("A&amp;1", "B2", "", 2)), (3, tail("A&amp;1", "B2", "C3", 3)), (4, tail("A&amp;1", "B2", "C3", 4))] {
            let p = Program { bu: "B".into(), model: "M".into(), station: "ST1".into(), unit: Unit::LbfIn, set: 8.0, max: 9.0, low: 7.0, more: torques[1..n as usize].to_vec(), count: 1, jig: "J<1>".into(), drivers: n };
            let o = Outcome { checks: checks[..n as usize].to_vec(), ok: n == 1, time, shift: "A".into(), shift_date: "2026-12-11".into() };
            // as many SNs as screwdrivers, and more than that: only the station's own are written
            for given in [&sns[..n as usize], &sns[..]] {
                let text = document(&fields(&p, &o, "KTM-150", given));
                assert!(text.contains(&want), "{}", text);
                let has = |tag: &str, v: &str, at: u32| assert!(text.contains(&format!("<{tag}>{}</{tag}>", if n >= at { v } else { "" })), "{} of {}: {}", tag, n, text);
                has("Average_Torque", "8.00", 1);
                has("Set_Torque_2", "12.00", 2);
                has("Low_Torque_2", "11.00", 2);
                has("Torque_1st_2", "8.50", 2);
                has("Average_Torque_3", "4.20", 3);
                has("Hi_Torque_3", "5.00", 3);
                has("Status", if n == 1 { "OK" } else { "NG" }, 1);
                has("Screwdriver_Status", "OK", 1);
                has("Screwdriver_Status_2", "NG", 2);
                has("Screwdriver_Status_3", "OK", 3);
                has("Screwdriver_SN_4", "D4", 4);
                has("Low_Torque_4", "19.00", 4);
                has("Torque_1st_4", "20.50", 4);
                has("Screwdriver_Status_4", "OK", 4);
            }
        }
    }

    #[test]
    fn kept_entries_go_first_and_leave_the_pc() {
        let base = std::env::temp_dir().join(format!("ktm_unsent_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (dir, unsent) = (base.join("share"), base.join("XMLFiles_unsent"));
        let f = |sn: &str| vec![("Screwdriver_SN".to_string(), sn.to_string())];
        append(&unsent, "ST.xml", &f("A1")).unwrap();
        append(&unsent, "ST.xml", &f("A2")).unwrap();
        // a file where the share folder should be: it cannot be reached
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(&dir, b"x").unwrap();
        assert!(deliver(&dir, &unsent, "ST.xml", Some(entry(&f("A3")))).is_err());
        assert_eq!(entries(&unsent.join("ST.xml")).unwrap().len(), 2);
        assert_eq!(retry_all(&dir, &unsent), (0, 1));
        std::fs::remove_file(&dir).unwrap();
        let (path, n) = deliver(&dir, &unsent, "ST.xml", Some(entry(&f("A3")))).unwrap();
        assert_eq!(n, 2);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.find("A1").unwrap() < text.find("A2").unwrap() && text.find("A2").unwrap() < text.find("A3").unwrap());
        assert!(!unsent.join("ST.xml").exists());
        assert_eq!(text, format!("<LogEntries>\r\n{}\r\n{}\r\n{}\r\n</LogEntries>", entry(&f("A1")), entry(&f("A2")), entry(&f("A3"))));
        // a dummy may not replace that real file, but may go anywhere else
        assert_eq!(real_results(&dir.join("ST"), &[dir.clone()]), Some(3));
        assert_eq!(real_results(&base.join("ST.xml"), &[dir.clone()]), None);
        // the minute retry on its own
        append(&unsent, "ST-9.xml", &f("B1")).unwrap();
        assert_eq!(retry_all(&dir, &unsent), (1, 0));
        assert_eq!(entries(&dir.join("ST-9.xml")).unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn escaping() {
        assert_eq!(esc("A&B<1>"), "A&amp;B&lt;1&gt;");
        assert_eq!(safe_name(" a/b "), "a-b");
        assert_eq!(safe_name(""), "NA");
    }

    #[test]
    fn a_file_in_another_encoding_does_not_stop_the_station() {
        let dir = std::env::temp_dir().join(format!("ktm_ansi_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // saved by an editor as ANSI: \xb7 alone is not UTF-8
        let old: &[u8] = b"<LogEntries>\r\n<LogEntry>\r\n<U>lbf\xb7in</U>\r\n</LogEntry>\r\n</LogEntries>";
        std::fs::write(dir.join("ST.xml"), old).unwrap();
        // a dummy does not replace it
        assert_eq!(real_results(&dir.join("ST.xml"), &[dir.clone()]), Some(1));
        let f = vec![("A".to_string(), "1".to_string())];
        append(&dir, "ST.xml", &f).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("ST.xml")).unwrap(), document(&f));
        let kept = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).find(|p| p.to_string_lossy().contains("damaged")).unwrap();
        assert_eq!(std::fs::read(kept).unwrap(), old);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_real_file_that_cannot_be_read_is_not_replaced() {
        let dir = std::env::temp_dir().join(format!("ktm_unread_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // a folder of that name: reading it fails as a locked file does
        std::fs::create_dir_all(dir.join("ST.xml")).unwrap();
        assert_eq!(real_results(&dir.join("ST.xml"), &[dir.clone()]), Some(0));
        assert_eq!(real_results(&dir.join("NEW.xml"), &[dir.clone()]), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn characters_xml_forbids_are_left_out() {
        assert_eq!(esc("A\u{1}B\u{0}\u{1f}C\tD\u{fffe}"), "ABC\tD");
    }
}
