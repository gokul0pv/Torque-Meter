//! Torque units. Everything is stored in N·m and converted only for display and export.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unit {
    Nm,
    CNm,
    NCm,
    MNm,
    KgfCm,
    KgfM,
    GfCm,
    LbfIn,
    LbfFt,
    OzfIn,
}

impl Unit {
    pub const ALL: [Unit; 10] = [
        Unit::KgfCm,
        Unit::Nm,
        Unit::LbfIn,
        Unit::CNm,
        Unit::NCm,
        Unit::MNm,
        Unit::KgfM,
        Unit::GfCm,
        Unit::LbfFt,
        Unit::OzfIn,
    ];

    /// How many N·m one of this unit is.
    pub fn to_nm(self) -> f64 {
        match self {
            Unit::Nm => 1.0,
            Unit::CNm => 0.01,
            Unit::NCm => 0.01,
            Unit::MNm => 0.001,
            Unit::KgfCm => 0.098_066_5,
            Unit::KgfM => 9.806_65,
            Unit::GfCm => 0.000_098_066_5,
            Unit::LbfIn => 0.112_984_829_027_616_7,
            Unit::LbfFt => 1.355_817_948_331_400_4,
            Unit::OzfIn => 0.007_061_551_814_226_04,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Unit::Nm => "N·m",
            Unit::CNm => "cN·m",
            Unit::NCm => "N·cm",
            Unit::MNm => "mN·m",
            Unit::KgfCm => "kgf·cm",
            Unit::KgfM => "kgf·m",
            Unit::GfCm => "gf·cm",
            Unit::LbfIn => "lbf·in",
            Unit::LbfFt => "lbf·ft",
            Unit::OzfIn => "ozf·in",
        }
    }

    /// Plain ASCII name for files and settings.
    pub fn key(self) -> &'static str {
        match self {
            Unit::Nm => "N.m",
            Unit::CNm => "cN.m",
            Unit::NCm => "N.cm",
            Unit::MNm => "mN.m",
            Unit::KgfCm => "kgf.cm",
            Unit::KgfM => "kgf.m",
            Unit::GfCm => "gf.cm",
            Unit::LbfIn => "lbf.in",
            Unit::LbfFt => "lbf.ft",
            Unit::OzfIn => "ozf.in",
        }
    }

    pub fn index(self) -> usize {
        Unit::ALL.iter().position(|u| *u == self).unwrap_or(0)
    }

    pub fn from_index(i: i32) -> Unit {
        Unit::ALL.get(i.max(0) as usize).copied().unwrap_or(Unit::KgfCm)
    }

    pub fn from_key(s: &str) -> Option<Unit> {
        Unit::ALL.iter().copied().find(|u| u.key().eq_ignore_ascii_case(s) || u.label() == s)
            .or_else(|| find_unit(s))
    }

    /// The three units the KTM meter itself can show, in its LCD order (lbf·in, kgf·cm, N·m).
    pub fn meter_slot(self) -> i32 {
        match self {
            Unit::LbfIn => 0,
            Unit::KgfCm => 1,
            Unit::Nm => 2,
            _ => -1,
        }
    }
}

pub fn convert(v: f64, from: Unit, to: Unit) -> f64 {
    if from == to {
        v
    } else {
        v * from.to_nm() / to.to_nm()
    }
}

/// Finds a unit name inside free text ("12.34 kgf-cm", "lb.in", "N m"). Letters only are compared,
/// longest names first, so "cN·m" is not read as "N·m".
pub fn find_unit(text: &str) -> Option<Unit> {
    let letters: String = text.chars().filter(|c| c.is_ascii_alphabetic()).collect::<String>().to_ascii_lowercase();
    if letters.is_empty() {
        return None;
    }
    const NAMES: &[(&str, Unit)] = &[
        ("kgfcm", Unit::KgfCm),
        ("kgcm", Unit::KgfCm),
        ("kgfm", Unit::KgfM),
        ("lbfin", Unit::LbfIn),
        ("lbin", Unit::LbfIn),
        ("inlbf", Unit::LbfIn),
        ("inlb", Unit::LbfIn),
        ("lbfft", Unit::LbfFt),
        ("lbft", Unit::LbfFt),
        ("ftlbf", Unit::LbfFt),
        ("ftlb", Unit::LbfFt),
        ("ozfin", Unit::OzfIn),
        ("ozin", Unit::OzfIn),
        ("inoz", Unit::OzfIn),
        ("gfcm", Unit::GfCm),
        ("gcm", Unit::GfCm),
        ("cnm", Unit::CNm),
        ("ncm", Unit::NCm),
        ("mnm", Unit::MNm),
        ("kgm", Unit::KgfM),
        ("nm", Unit::Nm),
        ("kgf", Unit::KgfCm),
        ("lbf", Unit::LbfIn),
    ];
    NAMES.iter().find(|(n, _)| letters.contains(n)).map(|(_, u)| *u)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        for a in Unit::ALL {
            for b in Unit::ALL {
                let x = convert(convert(12.34, a, b), b, a);
                assert!((x - 12.34).abs() < 1e-9, "{:?} {:?}", a, b);
            }
        }
        assert!((convert(1.0, Unit::KgfCm, Unit::LbfIn) - 0.867_962).abs() < 1e-6);
        assert!((convert(10.0, Unit::LbfIn, Unit::KgfCm) - 11.521_25).abs() < 1e-4);
    }

    #[test]
    fn names() {
        assert_eq!(find_unit("+12.34 kgf-cm"), Some(Unit::KgfCm));
        assert_eq!(find_unit("1.20 N.m"), Some(Unit::Nm));
        assert_eq!(find_unit("120 cN·m"), Some(Unit::CNm));
        assert_eq!(find_unit("10.7 lb-in"), Some(Unit::LbfIn));
        assert_eq!(find_unit("12.00"), None);
        assert_eq!(Unit::from_key("lbf.in"), Some(Unit::LbfIn));
    }

}
