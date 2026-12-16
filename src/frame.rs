//! One KTM line, as captured from the real meter on 2026-12-11 (19200 8N2, CR only, no unit):
//!
//!   18 | 3-char record field | 0E | ' ' sign, value right-aligned in 5 | ' ' 0F | 6 spaces | 0D
//!   "\x18   \x0e -  5.8 \x0f      \r"   a live peak (record field blank)
//!   "\x18001\x0e +  5.2 \x0f      \r"   record 001 sent with MEM/OUTPUT
//!
//! 0x18 / 0x0E / 0x0F are printer control codes (CAN, SO, SI). "+" is CW, "-" is CCW.

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Frame {
    /// the memory record number, or None for a live peak
    pub record: Option<u32>,
    pub value: f64,
    /// digits after the point, as the meter printed it (its resolution)
    pub decimals: u8,
}

/// A signed number written with spaces between the sign and the digits ("+  5.8", "- 11.9").
fn signed(text: &str) -> Option<(f64, u8)> {
    let s: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if s.is_empty() || !s.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    if !s.chars().all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | '.')) {
        return None;
    }
    let decimals = s.split_once('.').map(|(_, d)| d.len().min(6) as u8).unwrap_or(0);
    s.parse::<f64>().ok().filter(|v| v.is_finite()).map(|v| (v, decimals))
}

pub fn parse(text: &str) -> Option<Frame> {
    let line = text.trim_end_matches(['\r', '\n']);
    // the line may have lost its first byte (port opened mid-line): find CAN or SO
    if let Some(so) = line.find('\x0e') {
        let head = &line[..so];
        let head = head.rsplit('\x18').next().unwrap_or(head);
        let tail = &line[so + 1..];
        let body = tail.split('\x0f').next().unwrap_or(tail);
        let (value, decimals) = signed(body)?;
        let rec = head.trim();
        let record = if rec.is_empty() {
            None
        } else {
            Some(rec.parse::<u32>().ok()?)
        };
        return Some(Frame { record, value, decimals });
    }
    // no SO: a plainer line ("+  5.8", "001 +  5.2")
    let clean: String = line.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let mut tokens: Vec<&str> = clean.split_whitespace().collect();
    if tokens.is_empty() {
        return None;
    }
    let mut record = None;
    if tokens.len() >= 2 && tokens[0].len() == 3 && tokens[0].chars().all(|c| c.is_ascii_digit()) {
        record = tokens[0].parse::<u32>().ok();
        tokens.remove(0);
    }
    let (value, decimals) = signed(&tokens.join(""))?;
    Some(Frame { record, value, decimals })
}

/// The line as text for the Raw screen: control bytes shown by name.
pub fn show(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\x18' => out.push_str("<CAN>"),
            '\x0e' => out.push_str("<SO>"),
            '\x0f' => out.push_str("<SI>"),
            '\r' => out.push_str("<CR>"),
            '\n' => out.push_str("<LF>"),
            c if c.is_control() => out.push_str(&format!("<{:02X}>", c as u32)),
            c => out.push(c),
        }
    }
    out
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02X}", b)).collect::<Vec<_>>().join(" ")
}

/// A frame exactly as the meter writes it (used by the demo meter and the tests).
pub fn encode(record: Option<u32>, value: f64) -> String {
    let rec = match record {
        Some(n) => format!("{:03}", n % 1000),
        None => "   ".into(),
    };
    let sign = if value < 0.0 { '-' } else { '+' };
    format!("\x18{}\x0e {}{:>5} \x0f      ", rec, sign, format!("{:.1}", value.abs()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(hex: &str) -> String {
        hex.split('-').map(|h| u8::from_str_radix(h, 16).unwrap() as char).collect()
    }

    #[test]
    fn captured_live_peaks() {
        // exact bytes from the 2026-12-11 capture, CR already removed by the reader
        let f = parse(&bytes("18-20-20-20-0E-20-2D-20-20-35-2E-38-20-0F-20-20-20-20-20-20")).unwrap();
        assert_eq!(f, Frame { record: None, value: -5.8, decimals: 1 });
        let f = parse(&bytes("18-20-20-20-0E-20-2B-20-31-31-2E-39-20-0F-20-20-20-20-20-20")).unwrap();
        assert_eq!(f, Frame { record: None, value: 11.9, decimals: 1 });
    }

    #[test]
    fn captured_memory_records() {
        let f = parse(&bytes("18-30-30-31-0E-20-2B-20-20-35-2E-32-20-0F-20-20-20-20-20-20")).unwrap();
        assert_eq!(f, Frame { record: Some(1), value: 5.2, decimals: 1 });
        let f = parse(&bytes("18-31-33-30-0E-20-2B-20-20-32-2E-38-20-0F-20-20-20-20-20-20")).unwrap();
        assert_eq!(f, Frame { record: Some(130), value: 2.8, decimals: 1 });
    }

    #[test]
    fn round_trip_and_damage() {
        for v in [0.0, 1.1, -6.4, 11.9, 130.0, -99.9] {
            assert_eq!(parse(&encode(None, v)).unwrap().value, v);
        }
        assert_eq!(parse(&encode(Some(7), 3.0)).unwrap().record, Some(7));
        // first byte lost
        assert_eq!(parse("   \x0e +  5.8 \x0f      ").unwrap().value, 5.8);
        // plain text forms
        assert_eq!(parse("+  5.8").unwrap().value, 5.8);
        assert_eq!(parse("001 -  2.6").unwrap(), Frame { record: Some(1), value: -2.6, decimals: 1 });
        // junk
        assert_eq!(parse(""), None);
        assert_eq!(parse("\x18   \x0e   \x0f"), None);
        assert_eq!(parse("\x18ab1\x0e +  5.8 \x0f"), None);
        assert_eq!(parse("hello"), None);
    }
}
