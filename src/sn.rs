//! The screwdriver SN interlock: a station has 1 to 4 SN boxes, and every one it uses must hold
//! its own serial number before a reading is counted. No UI here.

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

/// A refused reading may move the cursor to box `slot`, but not out of another box that holds
/// something not taken yet: the operator may be half way through typing there. A box that shows
/// exactly the SN taken for it is finished. `cursor` is the box it is in.
pub fn may_jump(boxes: &[String], taken: &[String], cursor: Option<usize>, slot: usize) -> bool {
    cursor.is_none_or(|c| c == slot || boxes.get(c).is_none_or(|b| clean(b).is_empty() || taken.get(c) == Some(b)))
}

/// The first box that shows another SN than the running cycle's. An emptied box is no change:
/// the cycle keeps the SN it started with.
pub fn changed(boxes: &[String], taken: &[String]) -> Option<usize> {
    used(boxes, taken.len()).iter().zip(taken).position(|(b, t)| !b.is_empty() && b != t)
}

/// What Enter (or a scan) in one box means.
#[derive(Debug, PartialEq, Clone)]
pub enum Entry {
    Empty,
    TooLong,
    /// another SN than the running cycle's
    Changed,
    /// this other box already holds the SN
    Duplicate(usize),
    /// good: the SN as it is kept
    Taken(String),
}

/// Judges Enter in box `i` of the `need` boxes. `running` holds the SNs of a half done cycle.
pub fn enter(boxes: &[String], need: usize, i: usize, running: Option<&[String]>) -> Entry {
    let sns = used(boxes, need);
    let Some(sn) = sns.get(i).filter(|s| !s.is_empty()) else { return Entry::Empty };
    if sn.chars().count() > MAX_LEN {
        return Entry::TooLong;
    }
    if let Some(taken) = running {
        return if taken.get(i) == Some(sn) { Entry::Taken(sn.clone()) } else { Entry::Changed };
    }
    let same = sn.to_lowercase();
    match (0..need).find(|&j| j != i && sns[j].to_lowercase() == same) {
        Some(j) => Entry::Duplicate(j),
        None => Entry::Taken(sn.clone()),
    }
}

/// The SNs as one text, for the status line and messages.
pub fn join(sns: &[String]) -> String {
    sns.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn every_fill_order() {
        // every number of 0 to 3 in base 4 with no box twice is an order
        let orders = (1..=4u32).flat_map(|n| (0..4usize.pow(n)).map(move |c| (0..n).map(|k| c / 4usize.pow(k) % 4).collect::<Vec<_>>()))
            .filter(|o| (0..o.len()).all(|b| o.contains(&b)));
        for order in orders {
            let need = order.len();
            let mut boxes = vec![String::new(); need];
            for &slot in &order {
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
        for (need, i, j) in [(2, 0, 1), (3, 0, 1), (3, 0, 2), (3, 1, 2), (4, 0, 3), (4, 2, 3)] {
            let mut boxes = b(&["A1", "B2", "C3", "D4"]);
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

    /// Every order of 1 to 4 boxes, each box typed with or without Enter: nothing typed is lost
    /// and the check passes only once all boxes are filled.
    #[test]
    fn typed_ahead_in_any_order_with_and_without_enter() {
        // every number of 0 to 3 in base 4 with no box twice is an order
        let orders = (1..=4u32).flat_map(|n| (0..4usize.pow(n)).map(move |c| (0..n).map(|k| c / 4usize.pow(k) % 4).collect::<Vec<_>>()))
            .filter(|o| (0..o.len()).all(|b| o.contains(&b)));
        for order in orders {
            let need = order.len();
            for enters in 0..1u32 << need {
                // a finished cycle leaves every box empty
                let mut boxes = vec![String::new(); need];
                for (step, &slot) in order.iter().enumerate() {
                    assert!(matches!(check(&boxes, need), Err(Problem::Missing(_))));
                    boxes[slot] = format!(" SN{} ", slot);
                    if enters & (1 << step) != 0 {
                        let Entry::Taken(sn) = enter(&boxes, need, slot, None) else { panic!("{:?} box {}", order, slot) };
                        boxes[slot] = sn;
                    }
                }
                let want: Vec<String> = (0..need).map(|i| format!("SN{}", i)).collect();
                assert_eq!(check(&boxes, need), Ok(want), "{:?} {:b}", order, enters);
            }
        }
    }

    #[test]
    fn changed_mid_cycle_in_each_box() {
        let taken = b(&["A", "B", "C", "D"]);
        assert_eq!(changed(&taken, &taken), None);
        for i in 0..4 {
            let mut boxes = taken.clone();
            boxes[i] = "X".into();
            assert_eq!(changed(&boxes, &taken), Some(i));
            assert_eq!(enter(&boxes, 4, i, Some(&taken)), Entry::Changed);
            boxes[i] = format!(" {} ", taken[i]);
            assert_eq!(changed(&boxes, &taken), None);
            assert_eq!(enter(&boxes, 4, i, Some(&taken)), Entry::Taken(taken[i].clone()));
            boxes[i].clear();
            assert_eq!(changed(&boxes, &taken), None);
        }
        assert_eq!(changed(&b(&["A", "X", "Y", "D"]), &taken), Some(1));
        // boxes the station does not use are never looked at
        assert_eq!(changed(&b(&["A", "X", "Y"]), &taken[..1]), None);
    }

    #[test]
    fn a_half_typed_box_keeps_the_cursor() {
        let boxes = b(&["A", "", "SN-0"]);
        let none = b(&["", "", ""]);
        assert!(!may_jump(&boxes, &none, Some(2), 1));
        assert!(!may_jump(&boxes, &none, Some(0), 1));
        assert!(may_jump(&boxes, &none, Some(1), 1));
        assert!(may_jump(&boxes, &none, None, 1));
        // an empty box, or one with only spaces, loses nothing
        assert!(may_jump(&b(&["", "", "A"]), &none, Some(1), 0));
        assert!(may_jump(&b(&["", " ", "A"]), &none, Some(1), 0));
        // the box that is told (too long, same SN) gets the cursor again, to be retyped
        assert!(may_jump(&boxes, &none, Some(2), 2));
    }

    #[test]
    fn a_taken_box_lets_the_cursor_go() {
        let boxes = b(&["A", "", "SN-0"]);
        let taken = b(&["A", "", ""]);
        assert!(may_jump(&boxes, &taken, Some(0), 1));
        // typed on after it was taken, or not taken itself: not finished
        assert!(!may_jump(&b(&["AB", "", ""]), &taken, Some(0), 1));
        assert!(!may_jump(&b(&["A ", "", ""]), &taken, Some(0), 1));
        assert!(!may_jump(&boxes, &taken, Some(2), 1));
    }

    #[test]
    fn enter_in_one_box() {
        assert_eq!(enter(&b(&[" \r", "B"]), 2, 0, None), Entry::Empty);
        assert_eq!(enter(&b(&["A", "B"]), 1, 1, None), Entry::Empty);
        assert_eq!(enter(&["x".repeat(MAX_LEN + 1)], 1, 0, None), Entry::TooLong);
        for (i, j) in [(0, 1), (0, 2), (1, 0), (1, 2), (2, 0), (2, 1)] {
            let mut boxes = b(&["", "", ""]);
            boxes[i] = "sn-x".into();
            boxes[j] = "SN-X".into();
            assert_eq!(enter(&boxes, 3, i, None), Entry::Duplicate(j));
        }
        // the same SN in a box that is not used does not count
        assert_eq!(enter(&b(&["A", "A"]), 1, 0, None), Entry::Taken("A".into()));
        // a scan of the running cycle's own SN stays good while another box shows the same
        assert_eq!(enter(&b(&["A", "A"]), 2, 0, Some(&b(&["A", "B"]))), Entry::Taken("A".into()));
    }

    #[test]
    fn joined() {
        assert_eq!(join(&b(&["A"])), "A");
        assert_eq!(join(&b(&["A", "B", "C"])), "A · B · C");
    }
}
