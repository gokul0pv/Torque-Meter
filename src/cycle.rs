//! One check cycle: the program's No. of count readings (1st..5th torque). OK only when EVERY
//! reading and the average are inside Low..Hi; one reading outside makes the cycle NG.

use chrono::{DateTime, Local};

use crate::units::{convert, Unit};

#[derive(Clone, PartialEq, Debug)]
pub struct Outcome {
    pub values: Vec<f64>,
    /// average rounded to 2 decimals: the value shown, judged and written
    pub ave: f64,
    pub ok: bool,
    pub time: DateTime<Local>,
    /// shift and shift date (filled by the window from Settings)
    pub shift: String,
    pub shift_date: String,
}

#[derive(Default, Clone, Debug)]
pub struct Cycle {
    pub values: Vec<f64>,
    pub count: usize,
    pub done: Option<Outcome>,
}

pub fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// The average at 2 decimals, worked out in whole hundredths so a true .xx5 rounds up (as
/// Excel's ROUND does): in binary (8.00 + 8.01) / 2 is 8.00499.. and plain rounding gave 8.00.
pub fn mean2(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let n = values.len() as i64;
    let s: i64 = values.iter().map(|v| (v * 100.0).round() as i64).sum();
    let q = (2 * s.abs() + n) / (2 * n);
    (if s < 0 { -q } else { q }) as f64 / 100.0
}

/// A value of one unit in another, at the 2 decimals that are shown and judged.
pub fn in_unit(v: f64, from: Unit, to: Unit) -> f64 {
    round2(convert(v, from, to))
}

/// Inside the window, both ends included, compared at the 2 decimals that are shown.
pub fn judge(v: f64, low: f64, max: f64) -> bool {
    let v = round2(v);
    v >= round2(low) - 1e-9 && v <= round2(max) + 1e-9
}

impl Cycle {
    pub fn new(count: usize) -> Cycle {
        Cycle { values: Vec::new(), count: count.max(1), done: None }
    }

    /// Adds a reading. A reading after a finished cycle starts the next cycle.
    pub fn push(&mut self, v: f64, low: f64, max: f64) -> Option<Outcome> {
        if self.done.is_some() {
            self.values.clear();
            self.done = None;
        }
        self.values.push(v);
        if self.values.len() < self.count {
            return None;
        }
        let ave = mean2(&self.values);
        let ok = judge(ave, low, max) && self.values.iter().all(|v| judge(*v, low, max));
        let out = Outcome { values: self.values.clone(), ave, ok, time: Local::now(), shift: String::new(), shift_date: String::new() };
        self.done = Some(out.clone());
        Some(out)
    }

    /// Removes the last reading of an unfinished cycle.
    pub fn undo(&mut self) -> bool {
        if self.done.is_some() || self.values.is_empty() {
            return false;
        }
        self.values.pop();
        true
    }

    pub fn reset(&mut self) {
        self.values.clear();
        self.done = None;
    }

    pub fn running(&self) -> bool {
        self.done.is_none() && !self.values.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_unit() {
        assert_eq!(in_unit(8.02, Unit::LbfIn, Unit::LbfIn), 8.02);
        assert_eq!(in_unit(8.0, Unit::LbfIn, Unit::KgfCm), 9.22);
        assert_eq!(in_unit(9.22, Unit::KgfCm, Unit::Nm), 0.9);
    }

    #[test]
    fn average_rounds_half_up_like_excel() {
        assert_eq!(mean2(&[8.00, 8.01]), 8.01);
        assert_eq!(round2((8.00 + 8.01) / 2.0), 8.0); // the old way
        assert_eq!(mean2(&[1.00, 1.00, 1.01]), 1.0);
        assert_eq!(mean2(&[1.01, 1.01, 1.00]), 1.01);
        assert_eq!(mean2(&[-8.00, -8.01]), -8.01);
        let mut differ = 0;
        for a in 700..1000 {
            for b in [a, a + 1] {
                let exact = (a + b) as f64 / 2.0; // hundredths, .5 rounds up
                if mean2(&[a as f64 / 100.0, b as f64 / 100.0]) != exact.round() / 100.0 {
                    differ += 1;
                }
            }
        }
        assert_eq!(differ, 0);
    }

    #[test]
    fn five_readings_ok() {
        let mut c = Cycle::new(5);
        for v in [8.0, 8.2, 7.9, 8.1] {
            assert!(c.push(v, 7.0, 9.0).is_none());
        }
        let o = c.push(8.3, 7.0, 9.0).unwrap();
        assert_eq!(o.ave, 8.1);
        assert!(o.ok);
        // the next reading starts a new cycle
        assert!(c.push(8.0, 7.0, 9.0).is_none());
        assert_eq!(c.values, vec![8.0]);
    }

    #[test]
    fn average_outside_is_ng() {
        let mut c = Cycle::new(3);
        c.push(9.5, 7.0, 9.0);
        c.push(9.4, 7.0, 9.0);
        let o = c.push(9.6, 7.0, 9.0).unwrap();
        assert!(!o.ok);
        // one reading outside makes the cycle NG even when the average is inside
        let mut c = Cycle::new(2);
        c.push(9.6, 7.0, 9.0);
        let o = c.push(7.2, 7.0, 9.0).unwrap();
        assert!(judge(o.ave, 7.0, 9.0) && !o.ok);
        let mut c = Cycle::new(5);
        for v in [8.0, 8.0, 6.9, 8.0] {
            c.push(v, 7.0, 9.0);
        }
        assert!(!c.push(8.0, 7.0, 9.0).unwrap().ok);
    }

    #[test]
    fn edges_and_undo() {
        assert!(judge(9.0, 7.0, 9.0));
        assert!(judge(7.0, 7.0, 9.0));
        assert!(judge(9.004, 7.0, 9.0)); // shown as 9.00
        assert!(!judge(9.006, 7.0, 9.0)); // shown as 9.01
        let mut c = Cycle::new(2);
        assert!(!c.undo());
        c.push(8.0, 7.0, 9.0);
        assert!(c.undo());
        assert!(c.values.is_empty());
        c.push(8.0, 7.0, 9.0);
        c.push(8.0, 7.0, 9.0);
        assert!(!c.undo()); // a finished cycle is kept
        assert_eq!(Cycle::new(0).count, 1);
    }
}
