//! One check cycle: for every screwdriver, one after the other, the program's No. of count readings
//! (1st..5th torque) against that screwdriver's own limits. A screwdriver is OK only when EVERY
//! reading and the average are inside its Low..Hi; one that is not makes the cycle NG.

use chrono::{DateTime, Local};

use crate::programs::Torque;
use crate::units::{convert, Unit};

/// One screwdriver's part of a cycle.
#[derive(Clone, PartialEq, Debug)]
pub struct Check {
    pub torque: Torque,
    pub values: Vec<f64>,
    /// average rounded to 2 decimals: the value shown, judged and written
    pub ave: f64,
}

impl Check {
    pub fn new(torque: Torque, values: &[f64]) -> Check {
        Check { torque, values: values.to_vec(), ave: mean2(values) }
    }

    pub fn ok(&self) -> bool {
        let inside = |v: f64| judge(v, self.torque.low, self.torque.max);
        inside(self.ave) && self.values.iter().all(|v| inside(*v))
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Outcome {
    /// one for each screwdriver
    pub checks: Vec<Check>,
    pub ok: bool,
    pub time: DateTime<Local>,
    /// shift and shift date (filled by the window from Settings)
    pub shift: String,
    pub shift_date: String,
}

#[derive(Clone, Debug)]
pub struct Cycle {
    /// every reading in the order it came: `count` of the first screwdriver, then of the next
    pub values: Vec<f64>,
    /// readings for each screwdriver
    count: usize,
    torques: Vec<Torque>,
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
    /// `torques`: one for each screwdriver; none is a cycle that waits for a program.
    pub fn new(count: usize, torques: Vec<Torque>) -> Cycle {
        Cycle { values: Vec::new(), count: count.max(1), torques, done: None }
    }

    /// The screwdriver the next reading is for, counted from 0.
    pub fn driver(&self) -> usize {
        if self.done.is_some() { 0 } else { self.values.len() / self.count }
    }

    /// The readings of one screwdriver so far.
    pub fn of(&self, driver: usize) -> &[f64] {
        let end = |i: usize| (i * self.count).min(self.values.len());
        &self.values[end(driver)..end(driver + 1)]
    }

    /// Its result once all its readings are in.
    pub fn check(&self, driver: usize) -> Option<Check> {
        let v = self.of(driver);
        self.torques.get(driver).filter(|_| v.len() == self.count).map(|t| Check::new(*t, v))
    }

    /// Adds a reading. A reading after a finished cycle starts the next cycle.
    pub fn push(&mut self, v: f64) -> Option<Outcome> {
        if self.done.is_some() {
            self.values.clear();
            self.done = None;
        }
        self.values.push(v);
        if self.values.len() < self.count * self.torques.len() {
            return None;
        }
        let checks: Vec<Check> = (0..self.torques.len()).filter_map(|i| self.check(i)).collect();
        let ok = !checks.is_empty() && checks.iter().all(Check::ok);
        let out = Outcome { checks, ok, time: Local::now(), shift: String::new(), shift_date: String::new() };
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

    const T: Torque = Torque { set: 8.0, max: 9.0, low: 7.0 };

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
        let mut c = Cycle::new(5, vec![T]);
        for v in [8.0, 8.2, 7.9, 8.1] {
            assert!(c.push(v).is_none());
        }
        let o = c.push(8.3).unwrap();
        assert_eq!(o.checks[0].ave, 8.1);
        assert!(o.ok);
        // the next reading starts a new cycle
        assert!(c.push(8.0).is_none());
        assert_eq!(c.values, vec![8.0]);
    }

    #[test]
    fn average_outside_is_ng() {
        let mut c = Cycle::new(3, vec![T]);
        c.push(9.5);
        c.push(9.4);
        let o = c.push(9.6).unwrap();
        assert!(!o.ok);
        // one reading outside makes the cycle NG even when the average is inside
        let mut c = Cycle::new(2, vec![T]);
        c.push(9.6);
        let o = c.push(7.2).unwrap();
        assert!(judge(o.checks[0].ave, 7.0, 9.0) && !o.ok);
        let mut c = Cycle::new(5, vec![T]);
        for v in [8.0, 8.0, 6.9, 8.0] {
            c.push(v);
        }
        assert!(!c.push(8.0).unwrap().ok);
    }

    #[test]
    fn each_screwdriver_is_judged_by_its_own_torque() {
        let b = Torque { set: 12.0, max: 13.0, low: 11.0 };
        let mut c = Cycle::new(2, vec![T, b]);
        assert_eq!(c.driver(), 0);
        c.push(8.0);
        assert!(c.push(8.2).is_none(), "the second screwdriver is still to come");
        assert_eq!((c.driver(), c.check(0).unwrap().ave, c.check(1)), (1, 8.1, None));
        c.push(12.0);
        assert_eq!((c.of(0), c.of(1)), (&[8.0, 8.2][..], &[12.0][..]));
        // undo goes back into the screwdriver before
        assert!(c.undo() && c.undo());
        assert_eq!((c.driver(), c.of(0)), (0, &[8.0][..]));
        c.push(8.2);
        c.push(12.0);
        let o = c.push(12.5).unwrap();
        assert_eq!((o.ok, o.checks.len(), o.checks[1].ave, c.driver()), (true, 2, 12.25, 0));
        // a value that is good for the first is not for the second
        for v in [8.0, 8.0, 12.0] {
            assert!(c.push(v).is_none());
        }
        let o = c.push(8.0).unwrap();
        assert_eq!((o.ok, o.checks[0].ok(), o.checks[1].ok()), (false, true, false));
    }

    #[test]
    fn edges_and_undo() {
        assert!(judge(9.0, 7.0, 9.0));
        assert!(judge(7.0, 7.0, 9.0));
        assert!(judge(9.004, 7.0, 9.0)); // shown as 9.00
        assert!(!judge(9.006, 7.0, 9.0)); // shown as 9.01
        let mut c = Cycle::new(2, vec![T]);
        assert!(!c.undo());
        c.push(8.0);
        assert!(c.undo());
        assert!(c.values.is_empty());
        c.push(8.0);
        c.push(8.0);
        assert!(!c.undo()); // a finished cycle is kept
        assert_eq!(Cycle::new(0, vec![T]).count, 1);
    }
}
