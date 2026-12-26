//! The XML written for a cycle (OK, and NG when Settings says so), in the shape Gokul gave on
//! 2026-12-26: declaration, CRLF line ends, indented, one block for each screwdriver the station uses,
//! each with the station's own lines before it.
//! One file per station (<Station>.xml): a result for a station whose file is still waiting to be
//! picked up is added as one more <LogEntry>. Written as .tmp and renamed, so a pick-up program
//! never reads half a file.

use std::path::{Path, PathBuf};

use crate::cycle::Outcome;
use crate::programs::Program;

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

/// The elements of one cycle in file order: for each screwdriver the station uses, the station and then
/// the screwdriver's block (every name in it ends with its number, the first one's too); then the whole
/// cycle's result.
pub fn fields(p: &Program, o: &Outcome, device: &str, sns: &[String]) -> Vec<(String, String)> {
    let mut f: Vec<(String, String)> = Vec::new();
    for (d, c) in o.checks.iter().enumerate().take(p.screwdrivers() as usize) {
        f.extend([
            ("BU".into(), p.bu.clone()),
            ("Model".into(), p.model.clone()),
            ("Station".into(), p.station.clone()),
            ("Jig_Name".into(), p.jig.clone()),
            ("No_of_Screwdriver".into(), p.screwdrivers().to_string()),
        ]);
        let mut put = |name: &str, v: String| f.push((format!("{}_{}", name, d + 1), v));
        put("Screwdriver_SN", sns.get(d).cloned().unwrap_or_default());
        put("Torque_Unit", p.unit.key().into());
        put("Set_Torque", num(c.torque.set));
        put("Hi_Torque", num(c.torque.max));
        put("Low_Torque", num(c.torque.low));
        put("No_of_Count", c.values.len().to_string());
        // all five are always there; those above No. of count stay empty
        for (i, name) in ["Torque_1st", "Torque_2nd", "Torque_3rd", "Torque_4th", "Torque_5th"].iter().enumerate() {
            put(name, c.values.get(i).map(|v| num(*v)).unwrap_or_default());
        }
        put("Average_Torque", num(c.ave));
        put("Screwdriver_Status", if c.ok() { "OK" } else { "NG" }.into());
    }
    f.push(("Status".into(), if o.ok { "OKALL" } else { "NG" }.into()));
    f.push(("Shift".into(), o.shift.clone()));
    f.push(("Shift_Date".into(), o.shift_date.clone()));
    f.push(("Date_Time".into(), o.time.format("%Y-%m-%d %H:%M:%S").to_string()));
    f.push(("Device".into(), device.into()));
    f
}

/// `<LogEntry>…</LogEntry>`; the spaces before its first line are put there by `wrap`.
fn entry(fields: &[(String, String)]) -> String {
    let mut s = String::from("<LogEntry>\r\n");
    for (i, (k, v)) in fields.iter().enumerate() {
        // an empty line before each group but the first, and the screwdriver's number as a comment
        if let Some(n) = k.strip_prefix("Screwdriver_SN_") {
            s.push_str(&format!("\r\n    <!-- Screwdriver {n} -->\r\n"));
        } else if i > 0 && matches!(k.as_str(), "BU" | "No_of_Screwdriver" | "Status" | "Shift") {
            s.push_str("\r\n");
        }
        s.push_str(&format!("    <{k}>{}</{k}>\r\n", esc(v)));
    }
    s.push_str("  </LogEntry>");
    s
}

const DECLARATION: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>";

/// A whole file: `before` is what it already held between its LogEntries tags, kept as it is.
fn wrap(before: &str, items: &[String]) -> String {
    let mut s = format!("{DECLARATION}\r\n<LogEntries>\r\n");
    let before = before.trim_start_matches(['\r', '\n']).trim_end();
    if !before.is_empty() {
        s.push_str(before);
        s.push_str("\r\n");
    }
    for i in items {
        s.push_str(&format!("  {i}\r\n"));
    }
    s.push_str("</LogEntries>\r\n");
    s
}

/// What stands between the LogEntries tags of a station file, of this version or an older one
/// (those had no declaration). None: it is not whole.
fn inside(text: &str) -> Option<&str> {
    let t = text.trim_start_matches('\u{feff}').trim();
    let t = if t.starts_with("<?xml ") { t.split_once("?>")?.1.trim_start() } else { t };
    t.strip_prefix("<LogEntries>")?.strip_suffix("</LogEntries>")
}

pub fn document(fields: &[(String, String)]) -> String {
    wrap("", &[entry(fields)])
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
    let body = match std::fs::read(&path) {
        // a file in another encoding counts as damaged
        Ok(old) => match std::str::from_utf8(&old).ok().and_then(inside) {
            Some(before) => wrap(before, items),
            None => {
                let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
                std::fs::rename(&path, path.with_extension(format!("damaged-{}", stamp)))?;
                wrap("", items)
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => wrap("", items),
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

    fn lines(l: &[&str]) -> String {
        l.iter().map(|l| format!("{l}\r\n")).collect()
    }

    #[test]
    fn a_file_of_an_older_version_gets_the_new_entry_and_loses_nothing() {
        let dir = std::env::temp_dir().join(format!("ktm_older_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ST.xml"), "<LogEntries>\r\n<LogEntry>\r\n<A>old</A>\r\n</LogEntry>\r\n</LogEntries>").unwrap();
        let f = vec![("A".to_string(), "new".to_string())];
        append(&dir, "ST.xml", &f).unwrap();
        append(&dir, "ST.xml", &f).unwrap();
        let new = "  <LogEntry>\r\n    <A>new</A>\r\n  </LogEntry>\r\n";
        assert_eq!(std::fs::read_to_string(dir.join("ST.xml")).unwrap(),
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<LogEntries>\r\n<LogEntry>\r\n<A>old</A>\r\n</LogEntry>\r\n{new}{new}</LogEntries>\r\n"));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "nothing counted as damaged");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn exact_bytes_and_append() {
        let p = Program { bu: "CISCO".into(), model: "M-1".into(), station: "ST 2".into(), unit: Unit::LbfIn, set: 8.0, max: 9.0, low: 7.0, more: Vec::new(), count: 3, jig: "JIG-07".into(), drivers: 1 };
        let time = chrono::Local.with_ymd_and_hms(2026, 12, 11, 10, 42, 59).unwrap();
        let o = Outcome { checks: vec![Check::new(p.torque(0), &[8.0, 8.2, 7.9])], ok: true, time, shift: "A".into(), shift_date: "2026-12-11".into() };
        let f = fields(&p, &o, "KTM-150", &["SN0001".to_string()]);
        let one = lines(&[
            "  <LogEntry>", "    <BU>CISCO</BU>", "    <Model>M-1</Model>", "    <Station>ST 2</Station>", "    <Jig_Name>JIG-07</Jig_Name>", "",
            "    <No_of_Screwdriver>1</No_of_Screwdriver>", "",
            "    <!-- Screwdriver 1 -->", "    <Screwdriver_SN_1>SN0001</Screwdriver_SN_1>", "    <Torque_Unit_1>lbf.in</Torque_Unit_1>",
            "    <Set_Torque_1>8.00</Set_Torque_1>", "    <Hi_Torque_1>9.00</Hi_Torque_1>", "    <Low_Torque_1>7.00</Low_Torque_1>", "    <No_of_Count_1>3</No_of_Count_1>",
            "    <Torque_1st_1>8.00</Torque_1st_1>", "    <Torque_2nd_1>8.20</Torque_2nd_1>", "    <Torque_3rd_1>7.90</Torque_3rd_1>", "    <Torque_4th_1></Torque_4th_1>", "    <Torque_5th_1></Torque_5th_1>",
            "    <Average_Torque_1>8.03</Average_Torque_1>", "    <Screwdriver_Status_1>OK</Screwdriver_Status_1>", "",
            "    <Status>OKALL</Status>", "",
            "    <Shift>A</Shift>", "    <Shift_Date>2026-12-11</Shift_Date>", "    <Date_Time>2026-12-11 10:42:59</Date_Time>", "    <Device>KTM-150</Device>", "  </LogEntry>",
        ]);
        let (top, end) = ("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<LogEntries>\r\n", "</LogEntries>\r\n");
        assert_eq!(document(&f), format!("{top}{one}{end}"));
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
        assert_eq!(std::fs::read_to_string(&a).unwrap(), format!("{top}{one}{one}{end}"));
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
    fn the_station_stands_before_every_screwdriver() {
        let two = Torque { set: 5.0, max: 5.5, low: 4.5 };
        let p = Program { bu: "B".into(), model: "M".into(), station: "ST".into(), unit: Unit::LbfIn, set: 6.0, max: 6.5, low: 5.5, more: vec![two], count: 1, jig: "J".into(), drivers: 2 };
        let time = chrono::Local.with_ymd_and_hms(2026, 12, 26, 15, 29, 38).unwrap();
        let o = Outcome { checks: vec![Check::new(p.torque(0), &[6.1]), Check::new(two, &[4.6])], ok: true, time, shift: "B".into(), shift_date: "2026-12-26".into() };
        let top = "    <BU>B</BU>\n    <Model>M</Model>\n    <Station>ST</Station>\n    <Jig_Name>J</Jig_Name>\n\n    <No_of_Screwdriver>2</No_of_Screwdriver>\n\n";
        let driver = |d: u32, sn: &str, t: [&str; 3], v: &str| format!(
            "    <!-- Screwdriver {d} -->\n    <Screwdriver_SN_{d}>{sn}</Screwdriver_SN_{d}>\n    <Torque_Unit_{d}>lbf.in</Torque_Unit_{d}>\n    <Set_Torque_{d}>{}</Set_Torque_{d}>\n    <Hi_Torque_{d}>{}</Hi_Torque_{d}>\n    <Low_Torque_{d}>{}</Low_Torque_{d}>\n    <No_of_Count_{d}>1</No_of_Count_{d}>\n    <Torque_1st_{d}>{v}</Torque_1st_{d}>\n    <Torque_2nd_{d}></Torque_2nd_{d}>\n    <Torque_3rd_{d}></Torque_3rd_{d}>\n    <Torque_4th_{d}></Torque_4th_{d}>\n    <Torque_5th_{d}></Torque_5th_{d}>\n    <Average_Torque_{d}>{v}</Average_Torque_{d}>\n    <Screwdriver_Status_{d}>OK</Screwdriver_Status_{d}>\n\n",
            t[0], t[1], t[2]);
        let want = format!("{DECLARATION}\n<LogEntries>\n  <LogEntry>\n{top}{}{top}{}    <Status>OKALL</Status>\n\n    <Shift>B</Shift>\n    <Shift_Date>2026-12-26</Shift_Date>\n    <Date_Time>2026-12-26 15:29:38</Date_Time>\n    <Device>KTM-150</Device>\n  </LogEntry>\n</LogEntries>\n",
            driver(1, "S1", ["6.00", "6.50", "5.50"], "6.10"), driver(2, "S2", ["5.00", "5.50", "4.50"], "4.60"));
        assert_eq!(document(&fields(&p, &o, "KTM-150", &["S1".into(), "S2".into()])), want.replace('\n', "\r\n"));
    }

    /// Writes every file of the folder STM_SAMPLES anew from its own values: the same bytes must come out.
    /// The samples are real stations, so they stay out of this repository.
    #[test]
    #[ignore = "needs STM_SAMPLES"]
    fn the_samples_come_out_byte_for_byte() {
        let mut seen = 0;
        for file in std::fs::read_dir(std::env::var("STM_SAMPLES").unwrap()).unwrap() {
            let text = std::fs::read_to_string(file.unwrap().path()).unwrap();
            let get = |k: &str| text.split_once(&format!("<{k}>")).unwrap_or_else(|| panic!("no {k}")).1.split_once('<').unwrap().0.to_string();
            let n = |k: String| get(&k).parse::<f64>().unwrap();
            let drivers: u32 = get("No_of_Screwdriver").parse().unwrap();
            let torques: Vec<Torque> = (1..=drivers).map(|d| Torque { set: n(format!("Set_Torque_{d}")), max: n(format!("Hi_Torque_{d}")), low: n(format!("Low_Torque_{d}")) }).collect();
            let checks: Vec<Check> = torques.iter().zip(1..).map(|(t, d)| {
                Check::new(*t, &["1st", "2nd", "3rd", "4th", "5th"].map(|i| n(format!("Torque_{i}_{d}"))))
            }).collect();
            let sns: Vec<String> = (1..=drivers).map(|d| get(&format!("Screwdriver_SN_{d}"))).collect();
            assert_eq!(get("Torque_Unit_1"), "lbf.in");
            let p = Program {
                bu: get("BU"), model: get("Model"), station: get("Station"), unit: Unit::LbfIn, set: torques[0].set, max: torques[0].max, low: torques[0].low,
                more: torques[1..].to_vec(), count: 5, jig: get("Jig_Name"), drivers,
            };
            let time = chrono::NaiveDateTime::parse_from_str(&get("Date_Time"), "%Y-%m-%d %H:%M:%S").unwrap().and_local_timezone(chrono::Local).unwrap();
            let o = Outcome { ok: checks.iter().all(|c| c.ok()), checks, time, shift: get("Shift"), shift_date: get("Shift_Date") };
            assert_eq!(document(&fields(&p, &o, &get("Device"), &sns)), text);
            seen += 1;
        }
        assert!(seen > 0);
    }

    #[test]
    fn one_to_four_screwdrivers() {
        let time = chrono::Local.with_ymd_and_hms(2026, 12, 11, 10, 42, 59).unwrap();
        // the second screwdriver is outside its own limits, though inside those of the first
        let torques = [Torque { set: 8.0, max: 9.0, low: 7.0 }, Torque { set: 12.0, max: 13.0, low: 11.0 }, Torque { set: 4.0, max: 5.0, low: 3.0 }, Torque { set: 20.0, max: 21.0, low: 19.0 }];
        let checks: Vec<Check> = torques.iter().zip([8.0, 8.5, 4.2, 20.5]).map(|(t, v)| Check::new(*t, &[v])).collect();
        let sns: Vec<String> = vec!["A&1".into(), "B2".into(), "C3".into(), "D4".into()];
        for n in 1..=4u32 {
            let p = Program { bu: "B".into(), model: "M".into(), station: "ST1".into(), unit: Unit::LbfIn, set: 8.0, max: 9.0, low: 7.0, more: torques[1..n as usize].to_vec(), count: 1, jig: "J<1>".into(), drivers: n };
            let o = Outcome { checks: checks[..n as usize].to_vec(), ok: n == 1, time, shift: "A".into(), shift_date: "2026-12-11".into() };
            // as many SNs as screwdrivers, and more than that: only the station's own are written
            for given in [&sns[..n as usize], &sns[..]] {
                let text = document(&fields(&p, &o, "KTM-150", given));
                assert!(text.contains("<Jig_Name>J&lt;1&gt;</Jig_Name>") && text.contains(&format!("<No_of_Screwdriver>{n}</No_of_Screwdriver>")), "{}", text);
                assert!(text.contains(&format!("<Status>{}</Status>", if n == 1 { "OKALL" } else { "NG" })), "{}", text);
                // a screwdriver the station does not use is not in the file at all
                let has = |d: u32, name: &str, v: &str| assert_eq!(text.contains(&format!("<{name}_{d}>{v}</{name}_{d}>")), n >= d, "{}_{} of {}: {}", name, d, n, text);
                for d in 1..=4u32 {
                    let i = d as usize - 1;
                    assert_eq!(text.contains(&format!("<!-- Screwdriver {d} -->")), n >= d);
                    assert_eq!(text.contains(&format!("_{d}>")), n >= d, "{}", text);
                    has(d, "Screwdriver_SN", ["A&amp;1", "B2", "C3", "D4"][i]);
                    has(d, "Torque_Unit", "lbf.in");
                    has(d, "Set_Torque", ["8.00", "12.00", "4.00", "20.00"][i]);
                    has(d, "Hi_Torque", ["9.00", "13.00", "5.00", "21.00"][i]);
                    has(d, "Low_Torque", ["7.00", "11.00", "3.00", "19.00"][i]);
                    has(d, "No_of_Count", "1");
                    has(d, "Torque_1st", ["8.00", "8.50", "4.20", "20.50"][i]);
                    has(d, "Average_Torque", ["8.00", "8.50", "4.20", "20.50"][i]);
                    has(d, "Screwdriver_Status", ["OK", "NG", "OK", "OK"][i]);
                }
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
        assert_eq!(text, wrap("", &[entry(&f("A1")), entry(&f("A2")), entry(&f("A3"))]));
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
