//! The screwdriver SN interlock: a station has 1 to 3 SN boxes, and every one it uses must hold
//! its own serial number before a reading is counted. No UI here.

#![allow(dead_code)]

/// Longest SN a box takes, in characters.
pub const MAX_LEN: usize = 64;

/// What is wrong with the boxes; the numbers are box positions, counted from 0.
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Problem {
    Missing(usize),
    TooLong(usize),
    /// the same SN (ignoring case) in the earlier and the later box
    Duplicate(usize, usize),
}

/// An SN as it is kept: no control characters, no spaces around it.
pub fn clean(t: &str) -> String {
    t.chars().filter(|c| !c.is_control()).collect::<String>().trim().to_string()
}

/// The first `need` boxes, cleaned; a box that is not there counts as empty.
fn used(boxes: &[String], need: usize) -> Vec<String> {
    (0..need).map(|i| boxes.get(i).map(|b| clean(b)).unwrap_or_default()).collect()
}

/// The SNs of the first `need` boxes when all are filled, short enough and all different.
pub fn check(boxes: &[String], need: usize) -> Result<Vec<String>, Problem> {
    let sns = used(boxes, need);
    if let Some(i) = sns.iter().position(|s| s.chars().count() > MAX_LEN) {
        return Err(Problem::TooLong(i));
    }
    for i in 0..sns.len() {
        let a = sns[i].to_lowercase();
        if a.is_empty() {
            continue;
        }
        if let Some(j) = (i + 1..sns.len()).find(|&j| sns[j].to_lowercase() == a) {
            return Err(Problem::Duplicate(i, j));
        }
    }
    match sns.iter().position(|s| s.is_empty()) {
        Some(i) => Err(Problem::Missing(i)),
        None => Ok(sns),
    }
}

/// The first of the `need` boxes still empty (where the next scan goes).
pub fn next_empty(boxes: &[String], need: usize) -> Option<usize> {
    used(boxes, need).iter().position(|s| s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn every_fill_order() {
        let orders: [&[usize]; 9] = [&[0], &[0, 1], &[1, 0], &[0, 1, 2], &[0, 2, 1], &[1, 0, 2], &[1, 2, 0], &[2, 0, 1], &[2, 1, 0]];
        for order in orders {
            let need = order.len();
            let mut boxes = vec![String::new(); need];
            for &slot in order {
                let first = boxes.iter().position(|s| s.is_empty()).unwrap();
                assert_eq!(check(&boxes, need), Err(Problem::Missing(first)), "{:?}", order);
                assert_eq!(next_empty(&boxes, need), Some(first), "{:?}", order);
                boxes[slot] = format!(" SN{} ", slot);
            }
            let want: Vec<String> = (0..need).map(|i| format!("SN{}", i)).collect();
            assert_eq!(check(&boxes, need), Ok(want), "{:?}", order);
            assert_eq!(next_empty(&boxes, need), None);
        }
    }

    #[test]
    fn duplicates_in_every_pair() {
        for (need, i, j) in [(2, 0, 1), (3, 0, 1), (3, 0, 2), (3, 1, 2)] {
            let mut boxes = b(&["A1", "B2", "C3"]);
            boxes[i] = "sn-x".into();
            boxes[j] = " SN-X ".into();
            assert_eq!(check(&boxes, need), Err(Problem::Duplicate(i, j)));
        }
        assert_eq!(check(&b(&["A", "a", "A"]), 3), Err(Problem::Duplicate(0, 1)));
        // a duplicate is told before a box that is still empty; two empty boxes are not one
        assert_eq!(check(&b(&["", "A", "A"]), 3), Err(Problem::Duplicate(1, 2)));
        assert_eq!(check(&b(&["", ""]), 2), Err(Problem::Missing(0)));
    }

    #[test]
    fn too_long() {
        let (ok, long) = ("x".repeat(MAX_LEN), "x".repeat(MAX_LEN + 1));
        assert_eq!(check(std::slice::from_ref(&ok), 1), Ok(vec![ok.clone()]));
        assert_eq!(check(std::slice::from_ref(&long), 1), Err(Problem::TooLong(0)));
        // told before duplicates and empty boxes
        assert_eq!(check(&[String::new(), long.clone(), long.clone()], 3), Err(Problem::TooLong(1)));
    }

    #[test]
    fn blanks_and_control_characters() {
        assert_eq!(clean("  SN\r\n\t\u{0}1 \u{7f}"), "SN1");
        assert_eq!(clean(" \t\r\n "), "");
        assert_eq!(check(&b(&["   "]), 1), Err(Problem::Missing(0)));
        assert_eq!(check(&b(&["A", "\t\u{0}"]), 2), Err(Problem::Missing(1)));
        assert_eq!(check(&b(&["A\r", "a"]), 2), Err(Problem::Duplicate(0, 1)));
        assert_eq!(next_empty(&b(&["\n"]), 1), Some(0));
    }

    #[test]
    fn only_the_boxes_needed() {
        assert_eq!(check(&b(&["A", "A", "A"]), 1), Ok(b(&["A"])));
        assert_eq!(check(&b(&["A", "B", "a"]), 2), Ok(b(&["A", "B"])));
        assert_eq!(check(&b(&["A"]), 3), Err(Problem::Missing(1)));
        assert_eq!(next_empty(&b(&["A"]), 2), Some(1));
        assert_eq!(next_empty(&b(&["A", ""]), 1), None);
    }
}
