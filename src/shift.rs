//! Shifts. Default A 07:01–15:00, B 15:01–23:00, C 23:01–07:00: a shift starts one minute after
//! its start time (07:00 is still C, 07:01 is A). The shift date is the calendar date of the moment.
//! Settings can move the three start times, or set the shift and its date by hand.

use chrono::{DateTime, Local, NaiveDate, Timelike};

pub const NAMES: [&str; 3] = ["A", "B", "C"];

/// "HH:MM" -> minute of the day.
pub fn parse_hm(s: &str) -> Option<u32> {
    let (h, m) = s.trim().split_once(':')?;
    let (h, m): (u32, u32) = (h.trim().parse().ok()?, m.trim().parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

pub fn parse_date(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok()
}

/// The three start times must be valid and different.
pub fn check_starts(starts: &[String; 3]) -> Result<[u32; 3], String> {
    let mut out = [0u32; 3];
    for (i, s) in starts.iter().enumerate() {
        out[i] = parse_hm(s).ok_or_else(|| format!("Shift {} time \"{}\" · use HH:MM, e.g. 07:00", NAMES[i], s.trim()))?;
    }
    if out[0] == out[1] || out[1] == out[2] || out[0] == out[2] {
        return Err("The three shift times must be different".into());
    }
    Ok(out)
}

/// The shift running at `minute` (0..1440): the one whose start is the latest strictly before it.
pub fn shift_at(starts: [u32; 3], minute: u32) -> &'static str {
    let mut best = (u32::MAX, "A");
    for (i, s) in starts.iter().enumerate() {
        let d = (minute as i64 - *s as i64 - 1).rem_euclid(1440) as u32;
        if d < best.0 {
            best = (d, NAMES[i]);
        }
    }
    best.1
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShiftRule {
    pub starts: [String; 3],
    pub manual: bool,
    pub manual_shift: String,
    pub manual_date: String,
}

impl Default for ShiftRule {
    fn default() -> Self {
        ShiftRule {
            starts: ["07:00".into(), "15:00".into(), "23:00".into()],
            manual: false,
            manual_shift: "A".into(),
            manual_date: String::new(),
        }
    }
}

impl ShiftRule {
    /// (shift, date YYYY-MM-DD) for a moment.
    pub fn at(&self, t: DateTime<Local>) -> (String, String) {
        let today = t.format("%Y-%m-%d").to_string();
        if self.manual {
            let s = if NAMES.contains(&self.manual_shift.as_str()) { self.manual_shift.clone() } else { "A".into() };
            let d = parse_date(&self.manual_date).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or(today);
            return (s, d);
        }
        let starts = check_starts(&self.starts).unwrap_or([420, 900, 1380]);
        (shift_at(starts, t.hour() * 60 + t.minute()).to_string(), today)
    }

    pub fn describe(&self) -> String {
        if self.manual {
            return format!("Shift {} set by hand{}", self.manual_shift,
                if self.manual_date.trim().is_empty() { String::new() } else { format!(" · date {}", self.manual_date.trim()) });
        }
        let s = check_starts(&self.starts).unwrap_or([420, 900, 1380]);
        let hm = |m: u32| format!("{:02}:{:02}", m / 60, m % 60);
        let next = |m: u32| (m + 1) % 1440;
        format!("A {}–{} · B {}–{} · C {}–{}", hm(next(s[0])), hm(s[1]), hm(next(s[1])), hm(s[2]), hm(next(s[2])), hm(s[0]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn boundaries() {
        let s = [420, 900, 1380];
        assert_eq!(shift_at(s, 7 * 60), "C");
        assert_eq!(shift_at(s, 7 * 60 + 1), "A");
        assert_eq!(shift_at(s, 15 * 60), "A");
        assert_eq!(shift_at(s, 15 * 60 + 1), "B");
        assert_eq!(shift_at(s, 23 * 60), "B");
        assert_eq!(shift_at(s, 23 * 60 + 1), "C");
        assert_eq!(shift_at(s, 0), "C");
        assert_eq!(shift_at(s, 2 * 60), "C");
        let r = ShiftRule::default();
        let t = Local.with_ymd_and_hms(2026, 12, 12, 2, 0, 0).unwrap();
        assert_eq!(r.at(t), ("C".into(), "2026-12-12".into()));
        let t = Local.with_ymd_and_hms(2026, 12, 12, 7, 0, 59).unwrap();
        assert_eq!(r.at(t).0, "C");
        let m = ShiftRule { manual: true, manual_shift: "B".into(), manual_date: "2026-12-01".into(), ..r.clone() };
        assert_eq!(m.at(t), ("B".into(), "2026-12-01".into()));
        assert!(check_starts(&["7:00".into(), "25:00".into(), "23:00".into()]).is_err());
        assert_eq!(r.describe(), "A 07:01–15:00 · B 15:01–23:00 · C 23:01–07:00");
    }
}
