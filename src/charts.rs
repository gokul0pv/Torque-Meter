//! Chart geometry in the chart's own pixels. gui.rs turns a Scene into Slint ChartData.

use chrono::{DateTime, Local};

// the colours of theme.slint: red only for NG, blue for the values, greys for the rest
pub const NG: u32 = 0xd92b2b;
pub const NG_TEXT: u32 = 0xb91f1f;
pub const BLUE: u32 = 0x0a66ff;
pub const BLUE_SOFT: u32 = 0x9dc1ff;
pub const INK: u32 = 0x17191c;
pub const LABEL: u32 = 0x5d636b;
pub const RULE: u32 = 0xd3d7db;

pub struct Stroke {
    pub path: String,
    pub color: u32,
    pub width: f32,
}

impl Stroke {
    /// The box the line needs in whole pixels (x, y, w, h), its thickness included.
    pub fn bounds(&self) -> [f32; 4] {
        let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        let numbers = self.path.split(|c: char| c == ' ' || c.is_ascii_alphabetic()).filter_map(|t| t.parse::<f32>().ok());
        for (i, v) in numbers.enumerate() {
            b[i % 2] = b[i % 2].min(v);
            b[2 + i % 2] = b[2 + i % 2].max(v);
        }
        if b[0] > b[2] || b[1] > b[3] {
            return [0.0; 4];
        }
        let edge = self.width / 2.0 + 1.0;
        let (x, y) = ((b[0] - edge).floor(), (b[1] - edge).floor());
        [x, y, (b[2] + edge).ceil() - x, (b[3] + edge).ceil() - y]
    }
}

pub struct Label {
    pub x: f32,
    pub y: f32,
    pub text: String,
    /// 0 left, 1 centre, 2 right of x
    pub halign: i32,
    /// 0 below y, 1 centred on y, 2 above y
    pub valign: i32,
    pub color: u32,
    pub strong: bool,
}

impl Label {
    fn new(x: f32, y: f32, text: String, halign: i32, valign: i32, color: u32) -> Label {
        Label { x, y, text, halign, valign, color, strong: false }
    }
}

#[derive(Default)]
pub struct Scene {
    pub grid: String,
    /// the area under a line, filled with a soft fade
    pub fill: String,
    pub band: Option<[f32; 4]>,
    pub strokes: Vec<Stroke>,
    pub dots: Vec<(f32, f32, f32, u32)>,
    pub bars: Vec<([f32; 4], u32)>,
    pub labels: Vec<Label>,
    pub empty: Option<String>,
}

/// Room at the right for "Low 100.00".
const NAMES: f32 = 78.0;
/// Between the plot and those names.
const GAP: f32 = 7.0;

/// Limits drawn on a chart: the green band and the three lines.
#[derive(Clone, Copy)]
pub struct Limits {
    pub low: f64,
    pub max: f64,
    pub set: f64,
}

struct Frame {
    l: f32,
    t: f32,
    w: f32,
    h: f32,
    x0: f64,
    x1: f64,
    y0: f64,
    y1: f64,
}

impl Frame {
    /// `r`: room on the right for the limit names
    fn new(w: f32, h: f32, x: (f64, f64), y: (f64, f64), r: f32) -> Frame {
        Frame::with_margins(w, h, x, y, 48.0, r, 24.0)
    }
    /// `l` and `r`: room at the left and at the right, `b`: under the axis
    fn with_margins(w: f32, h: f32, x: (f64, f64), y: (f64, f64), l: f32, r: f32, b: f32) -> Frame {
        let t = 12.0;
        Frame { l, t, w: (w - l - r).max(10.0), h: (h - t - b).max(10.0), x0: x.0, x1: x.1, y0: y.0, y1: y.1 }
    }
    fn px(&self, x: f64) -> f32 {
        let span = if self.x1 > self.x0 { self.x1 - self.x0 } else { 1.0 };
        self.l + ((x - self.x0) / span) as f32 * self.w
    }
    fn py(&self, y: f64) -> f32 {
        let span = if self.y1 > self.y0 { self.y1 - self.y0 } else { 1.0 };
        self.t + self.h - ((y - self.y0) / span) as f32 * self.h
    }
    fn right(&self) -> f32 {
        self.l + self.w
    }
    fn bottom(&self) -> f32 {
        self.t + self.h
    }
}

pub fn nice_step(span: f64, target: f64) -> f64 {
    if !(span > 0.0) || !span.is_finite() {
        return 1.0;
    }
    let raw = span / target.max(1.0);
    let mag = 10f64.powf(raw.log10().floor());
    let n = raw / mag;
    let k = if n <= 1.0 { 1.0 } else if n <= 2.0 { 2.0 } else if n <= 2.5 { 2.5 } else if n <= 5.0 { 5.0 } else { 10.0 };
    k * mag
}

fn decimals(step: f64) -> usize {
    if step >= 1.0 { 0 } else { (-step.log10().floor()) as usize }
}

/// A y range holding the values and the limits, padded and snapped to ticks.
fn y_range(values: &[f64], lim: Option<Limits>) -> (f64, f64) {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for v in values.iter().copied().filter(|v| v.is_finite()) {
        lo = lo.min(v);
        hi = hi.max(v);
    }
    if let Some(l) = lim {
        lo = lo.min(l.low);
        hi = hi.max(l.max);
    }
    if !lo.is_finite() {
        return (0.0, 10.0);
    }
    let span = (hi - lo).max(hi.abs() * 0.02).max(0.1);
    (lo - span * 0.18, hi + span * 0.18)
}

fn line(points: &[(f32, f32)]) -> String {
    let mut s = String::new();
    for (i, (x, y)) in points.iter().enumerate() {
        s.push_str(&format!("{}{:.1} {:.1} ", if i == 0 { "M " } else { "L " }, x, y));
    }
    s
}

fn dashed(x0: f32, x1: f32, y: f32, dash: f32, gap: f32) -> String {
    let mut s = String::new();
    let mut x = x0;
    while x < x1 {
        let e = (x + dash).min(x1);
        s.push_str(&format!("M {:.1} {:.1} L {:.1} {:.1} ", x, y, e, y));
        x = e + gap;
    }
    s
}

fn grid_y(sc: &mut Scene, f: &Frame) {
    let step = nice_step(f.y1 - f.y0, 5.0);
    let d = decimals(step);
    let mut v = (f.y0 / step).ceil() * step;
    let mut g = String::new();
    while v <= f.y1 + 1e-9 {
        let y = f.py(v);
        g.push_str(&format!("M {:.1} {:.1} L {:.1} {:.1} ", f.l, y, f.right(), y));
        sc.labels.push(Label::new(f.l - 6.0, y, format!("{:.*}", d, v), 2, 1, LABEL));
        v += step;
    }
    g.push_str(&format!("M {:.1} {:.1} L {:.1} {:.1} ", f.l, f.bottom(), f.right(), f.bottom()));
    sc.grid = g;
}

fn limits(sc: &mut Scene, f: &Frame, lim: Option<Limits>, with_set: bool) {
    let Some(l) = lim else { return };
    let (a, b) = (f.py(l.max), f.py(l.low));
    sc.band = Some([f.l, a, f.w, (b - a).max(1.0)]);
    let mut names = vec![(l.max, "Hi", NG, NG_TEXT), (l.low, "Low", NG, NG_TEXT)];
    if with_set {
        names.push((l.set, "Set", LABEL, LABEL));
    }
    for (v, name, color, text) in names {
        let y = f.py(v);
        sc.strokes.push(Stroke { path: dashed(f.l, f.right(), y, 4.0, 5.0), color, width: 1.0 });
        sc.labels.push(Label::new(f.right() + GAP, y, format!("{} {:.2}", name, v), 0, 1, text));
    }
}

/// Labels in the right margin (limit names) pushed apart so close values never print on top of each other,
/// and none lower than `floor`.
fn spread_margin_labels(sc: &mut Scene, x: f32, gap: f32, floor: f32) {
    let mut idx: Vec<usize> = (0..sc.labels.len()).filter(|&i| (sc.labels[i].x - x).abs() < 0.5).collect();
    idx.sort_by(|a, b| sc.labels[*a].y.partial_cmp(&sc.labels[*b].y).unwrap_or(std::cmp::Ordering::Equal));
    for k in 1..idx.len() {
        let prev = sc.labels[idx[k - 1]].y;
        if sc.labels[idx[k]].y - prev < gap {
            sc.labels[idx[k]].y = prev + gap;
        }
    }
    let mut limit = floor;
    for &i in idx.iter().rev() {
        sc.labels[i].y = sc.labels[i].y.min(limit);
        limit = sc.labels[i].y - gap;
    }
}

fn empty(note: &str) -> Scene {
    Scene { empty: Some(note.into()), ..Default::default() }
}

/// A run of values (cycle averages) with OK/NG dots and the limit band.
pub fn trend(w: f32, h: f32, values: &[f64], oks: &[bool], lim: Option<Limits>, note: &str) -> Scene {
    if values.is_empty() {
        return empty(note);
    }
    let n = values.len();
    let f = Frame::new(w, h, (-0.5, n as f64 - 0.5), y_range(values, lim), if lim.is_some() { NAMES } else { 14.0 });
    let mut sc = Scene::default();
    grid_y(&mut sc, &f);
    limits(&mut sc, &f, lim, true);
    let pts: Vec<(f32, f32)> = values.iter().enumerate().map(|(i, v)| (f.px(i as f64), f.py(*v))).collect();
    sc.strokes.push(Stroke { path: line(&pts), color: BLUE, width: 1.8 });
    let r = if n > 120 { 3.0 } else if n > 40 { 4.5 } else { 7.0 };
    for (i, p) in pts.iter().enumerate() {
        let ok = oks.get(i).copied().unwrap_or(true);
        sc.dots.push((p.0, p.1, if ok { r } else { r + 3.0 }, if ok { BLUE } else { NG }));
    }
    let step = ((n as f64) / 6.0).ceil().max(1.0) as usize;
    for i in (0..n).step_by(step) {
        sc.labels.push(Label::new(f.px(i as f64), f.bottom() + 4.0, (i + 1).to_string(), 1, 0, LABEL));
    }
    spread_margin_labels(&mut sc, f.right() + GAP, 17.0, f32::INFINITY);
    sc
}

/// A smooth curve through the points, as SVG path commands after the first point. Between two
/// points it never leaves their heights (monotone cubic), so it shows no value that was not there.
fn curve(p: &[(f32, f32)]) -> String {
    let n = p.len();
    if n < 2 {
        return String::new();
    }
    let slope: Vec<f32> = p.windows(2).map(|q| (q[1].1 - q[0].1) / (q[1].0 - q[0].0).max(0.01)).collect();
    // flat at a peak and at both ends, else the harmonic mean of the slopes beside the point
    let at = |i: usize| -> f32 {
        if i == 0 || i == n - 1 {
            return 0.0;
        }
        let (a, b) = (slope[i - 1], slope[i]);
        if a * b <= 0.0 { 0.0 } else { 2.0 * a * b / (a + b) }
    };
    let mut s = String::new();
    for i in 0..n - 1 {
        let ((x0, y0), (x1, y1)) = (p[i], p[i + 1]);
        let d = (x1 - x0) / 3.0;
        s.push_str(&format!("C {:.1} {:.2} {:.1} {:.2} {:.1} {:.2} ", x0 + d, y0 + at(i) * d, x1 - d, y1 - at(i + 1) * d, x1, y1));
    }
    s
}

/// Live's chart in two layers: `base` stands still, `run` (the curve, its points and their dates)
/// moves `step` to the left when a cycle is added.
pub struct LiveScene {
    pub base: Scene,
    pub run: Scene,
    pub step: f32,
    /// where the plot ends and the names of the limits begin
    pub right: f32,
}

/// About how wide one character of a chart label is, and how high its line, in font sizes.
const CHAR_W: f32 = 0.6;
const LINE_H: f32 = 1.3;

/// The averages of the last cycles, with the date over the time under every point. Labels wider
/// than the room of one point go in two or more tiers, each with a thin tick from the plot; when
/// the tiers would take more than half the height only every k-th point has a label, always the
/// last one. `font`: the size of the chart's labels in px.
pub fn live(w: f32, h: f32, font: f32, values: &[f64], oks: &[bool], times: &[DateTime<Local>], lim: Option<Limits>, note: &str) -> LiveScene {
    if values.is_empty() {
        return LiveScene { base: empty(note), run: Scene::default(), step: 0.0, right: 0.0 };
    }
    let n = values.len();
    let texts: Vec<[String; 2]> = times.iter().take(n).map(|t| [t.format("%-d %b").to_string(), t.format("%H:%M").to_string()]).collect();
    let chars = texts.iter().flatten().map(|t| t.chars().count()).max().unwrap_or(0);
    let (label_w, line_h) = (chars as f32 * CHAR_W * font, LINE_H * font);
    let right = match lim {
        Some(l) => GAP + 2.0 + format!("Low {:.2}", l.max).len() as f32 * CHAR_W * font,
        None => label_w.max(14.0),
    };
    // the first tier starts below the lower half of a limit name at the bottom of the plot
    let (gap, tier_h) = (line_h / 2.0 + 2.0, 2.0 * line_h + 4.0);
    // the first label starts inside the chart
    let left = (label_w / 2.0 + 2.0 - (w - right).max(10.0) / n as f32 / 2.2).max(4.0);
    let slot = (w - left - right).max(10.0) / n as f32;
    // labels side by side in one tier are at least this many points apart
    let apart = ((label_w + 4.0) / slot).ceil().max(1.0) as usize;
    let most = ((h / 2.0 - gap) / tier_h).floor().max(1.0) as usize;
    let mut tiers = apart.min(n);
    let mut every = 1;
    if tiers > most {
        tiers = most;
        every = apart.div_ceil(most);
    }
    let under = gap + tiers as f32 * tier_h;
    let f = Frame::with_margins(w, h, (-0.5, n as f64 - 0.5), y_range(values, lim), left, right, under);
    let mut base = Scene::default();
    limits(&mut base, &f, lim, true);
    spread_margin_labels(&mut base, f.right() + GAP, line_h.max(13.0), f.bottom());

    let mut run = Scene::default();
    let pts: Vec<(f32, f32)> = values.iter().enumerate().map(|(i, v)| (f.px(i as f64), f.py(*v))).collect();
    let path = format!("M {:.1} {:.2} {}", pts[0].0, pts[0].1, curve(&pts));
    if n > 1 {
        run.fill = format!("{}L {:.1} {:.1} L {:.1} {:.1} Z", path, pts[n - 1].0, f.bottom(), pts[0].0, f.bottom());
    }
    // sizes follow the font (11 px at 1366 x 768)
    let k = (font / 11.0).clamp(0.85, 1.4);
    run.strokes.push(Stroke { path, color: BLUE, width: 2.5 * k });
    for (i, p) in pts.iter().enumerate() {
        let ok = oks.get(i).copied().unwrap_or(true);
        let size = if !ok { 15.0 } else if i == n - 1 { 14.0 } else { 10.0 };
        run.dots.push((p.0, p.1, size * k, if ok { BLUE } else { NG }));
    }
    let scene = |run: Scene| LiveScene { base, run, step: slot, right: f.right() + GAP - 1.0 };
    if f.bottom() + under > h + 0.5 || f.right() + right > w + 0.5 {
        // no room for a single label
        return scene(run);
    }
    // (x, tier, point), counted from the last point so that it always has its label
    let shown: Vec<(f32, usize, usize)> = (0..texts.len()).rev().step_by(every).enumerate().map(|(k, i)| (f.px(i as f64), k % tiers, i)).collect();
    let top = |tier: usize| f.bottom() + gap + tier as f32 * tier_h;
    let mut ticks = String::new();
    for &(x, tier, i) in &shown {
        // the tick goes behind the labels it meets on its way down, never through their text
        let mut from = f.bottom();
        for t in 0..tier {
            if shown.iter().any(|s| s.1 == t && (s.0 - x).abs() < label_w / 2.0 + 1.0) {
                ticks.push_str(&line(&[(x, from), (x, top(t) - 1.0)]));
                from = top(t) + 2.0 * line_h;
            }
        }
        ticks.push_str(&line(&[(x, from), (x, top(tier) - 1.0)]));
        let [date, time] = &texts[i];
        run.labels.push(Label::new(x, top(tier), date.clone(), 1, 0, LABEL));
        run.labels.push(Label { strong: true, ..Label::new(x, top(tier) + line_h, time.clone(), 1, 0, INK) });
    }
    run.strokes.push(Stroke { path: ticks, color: RULE, width: 1.0 });
    scene(run)
}

/// Every single reading as a dot, cycle by cycle, with each cycle's average as a line.
pub fn readings(w: f32, h: f32, cycles: &[(Vec<f64>, f64)], lim: Option<Limits>) -> Scene {
    if cycles.is_empty() {
        return empty("No cycles yet");
    }
    let all: Vec<f64> = cycles.iter().flat_map(|c| c.0.iter().copied()).collect();
    let n = cycles.len();
    let (y0, y1) = y_range(&all, lim);
    let f = Frame::new(w, h, (-0.5, n as f64 - 0.5), (y0, y1), if lim.is_some() { NAMES } else { 14.0 });
    let mut sc = Scene::default();
    grid_y(&mut sc, &f);
    limits(&mut sc, &f, lim, false);
    let l = lim;
    let half = (f.w / n as f32 * 0.32).min(14.0);
    let mut aves = Vec::new();
    for (i, (vals, ave)) in cycles.iter().enumerate() {
        let x = f.px(i as f64);
        for v in vals {
            let ok = l.map(|l| crate::cycle::judge(*v, l.low, l.max)).unwrap_or(true);
            sc.dots.push((x, f.py(*v), if n > 100 { 3.0 } else { 5.0 }, if ok { BLUE } else { NG }));
        }
        let y = f.py(*ave);
        aves.push(format!("M {:.1} {:.1} L {:.1} {:.1} ", x - half, y, x + half, y));
    }
    sc.strokes.push(Stroke { path: aves.concat(), color: INK, width: 2.2 });
    let step = ((n as f64) / 6.0).ceil().max(1.0) as usize;
    for i in (0..n).step_by(step) {
        sc.labels.push(Label::new(f.px(i as f64), f.bottom() + 4.0, (i + 1).to_string(), 1, 0, LABEL));
    }
    spread_margin_labels(&mut sc, f.right() + GAP, 17.0, f32::INFINITY);
    sc
}

/// Histogram of values with the limit lines and a normal curve over it.
pub fn histogram(w: f32, h: f32, values: &[f64], lim: Option<Limits>) -> Scene {
    if values.len() < 2 {
        return empty("Needs 2 or more readings");
    }
    let mut lo = values.iter().copied().fold(f64::INFINITY, f64::min);
    let mut hi = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if let Some(l) = lim {
        lo = lo.min(l.low);
        hi = hi.max(l.max);
    }
    let pad = ((hi - lo) * 0.12).max(0.05);
    let (a, b) = (lo - pad, hi + pad);
    let bins = ((values.len() as f64).sqrt().ceil() as usize + 4).clamp(6, 24);
    let mut counts = vec![0usize; bins];
    for v in values {
        let k = (((v - a) / (b - a)) * bins as f64).floor() as isize;
        counts[k.clamp(0, bins as isize - 1) as usize] += 1;
    }
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    let sd = (values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (n - 1.0)).sqrt();
    // the top of the normal curve, which may be above the highest bar
    let peak = if sd > 0.0 { n * (b - a) / bins as f64 / (sd * (2.0 * std::f64::consts::PI).sqrt()) } else { 0.0 };
    let top = (*counts.iter().max().unwrap_or(&1) as f64).max(peak);
    let f = Frame::new(w, h, (a, b), (0.0, top * 1.15), 14.0);
    let mut sc = Scene::default();
    grid_y(&mut sc, &f);
    let bw = f.w / bins as f32;
    for (k, c) in counts.iter().enumerate() {
        if *c == 0 {
            continue;
        }
        let mid = a + (k as f64 + 0.5) / bins as f64 * (b - a);
        let ok = lim.map(|l| mid >= l.low && mid <= l.max).unwrap_or(true);
        let y = f.py(*c as f64);
        sc.bars.push(([f.l + bw * k as f32 + 1.0, y, (bw - 2.0).max(1.0), f.bottom() - y], if ok { BLUE_SOFT } else { NG }));
    }
    if sd > 0.0 {
        let pts: Vec<(f32, f32)> = (0..=80)
            .map(|i| {
                let x = a + (b - a) * i as f64 / 80.0;
                (f.px(x), f.py(peak * (-((x - mean).powi(2)) / (2.0 * sd * sd)).exp()))
            })
            .collect();
        sc.strokes.push(Stroke { path: line(&pts), color: INK, width: 2.0 });
    }
    if let Some(l) = lim {
        // Low to the left of its line, Hi to the right: never on top of each other
        for (v, name, left) in [(l.low, "Low", true), (l.max, "Hi", false)] {
            let x = f.px(v);
            sc.strokes.push(Stroke { path: format!("M {:.1} {:.1} L {:.1} {:.1}", x, f.t, x, f.bottom()), color: NG, width: 1.4 });
            sc.labels.push(Label::new(if left { x - 3.0 } else { x + 3.0 }, f.t, name.into(), if left { 2 } else { 0 }, 0, NG_TEXT));
        }
    }
    let step = nice_step(b - a, 5.0);
    let d = decimals(step);
    let mut v = (a / step).ceil() * step;
    while v <= b {
        sc.labels.push(Label::new(f.px(v), f.bottom() + 4.0, format!("{:.*}", d, v), 1, 0, LABEL));
        v += step;
    }
    sc
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Stats {
    pub n: usize,
    pub mean: f64,
    pub sd: f64,
    pub min: f64,
    pub max: f64,
    pub cp: Option<f64>,
    pub cpk: Option<f64>,
}

pub fn stats(values: &[f64], lim: Option<Limits>) -> Stats {
    let n = values.len();
    if n == 0 {
        return Stats::default();
    }
    let mean = values.iter().sum::<f64>() / n as f64;
    let sd = if n > 1 { (values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (n as f64 - 1.0)).sqrt() } else { 0.0 };
    let (cp, cpk) = match lim {
        Some(l) if sd > 0.0 => (Some((l.max - l.low) / (6.0 * sd)), Some(((l.max - mean).min(mean - l.low)) / (3.0 * sd))),
        _ => (None, None),
    };
    Stats {
        n,
        mean,
        sd,
        min: values.iter().copied().fold(f64::INFINITY, f64::min),
        max: values.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        cp,
        cpk,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps() {
        assert_eq!(nice_step(10.0, 5.0), 2.0);
        assert_eq!(nice_step(1.0, 5.0), 0.2);
        assert_eq!(nice_step(0.0, 5.0), 1.0);
    }

    #[test]
    fn scenes_do_not_panic() {
        let lim = Some(Limits { low: 7.0, max: 9.0, set: 8.0 });
        for (w, h) in [(0.0, 0.0), (5.0, 5.0), (600.0, 300.0)] {
            trend(w, h, &[8.0], &[true], lim, "x");
            trend(w, h, &[8.0, 8.0, 8.0], &[true, false, true], None, "x");
            for font in [0.0, 8.5, 13.0] {
                live(w, h, font, &[], &[], &[], lim, "x");
                live(w, h, font, &[8.0; 30], &[true; 30], &times(30), lim, "x");
                live(w, h, font, &[8.0; 3], &[true], &times(1), None, "x");
            }
            readings(w, h, &[(vec![8.0, 8.1], 8.05)], lim);
            histogram(w, h, &[8.0, 8.0], lim);
            histogram(w, h, &[8.0, 8.4, 7.9, 8.2], None);
        }
        let s = stats(&[8.0, 8.2, 7.8], lim);
        assert!((s.mean - 8.0).abs() < 1e-9);
        assert!(s.cpk.unwrap() > 0.0);
    }

    #[test]
    fn a_line_knows_its_box() {
        let s = |path: &str| Stroke { path: path.into(), color: INK, width: 2.0 }.bounds();
        assert_eq!(s("M 10.4 20.0 L 30.0 20.0 M 40.0 20.0 L 50.2 20.0 "), [8.0, 18.0, 45.0, 4.0]);
        assert_eq!(s("M 5.0 9.00 C 7.0 9.00 9.0 -3.50 11.0 4.00 "), [3.0, -6.0, 10.0, 17.0]);
        assert_eq!(s(""), [0.0; 4]);
    }

    #[test]
    fn the_curve_stays_between_its_points() {
        let ys = [5.0, 1.0, 1.0, 9.0, 8.5, 2.0, 7.0, 30.0, 0.0, 0.1];
        let p: Vec<(f32, f32)> = ys.iter().enumerate().map(|(i, y)| (i as f32 * 7.0, *y)).collect();
        let nums: Vec<f32> = curve(&p).split_whitespace().filter(|t| *t != "C").map(|t| t.parse().unwrap()).collect();
        assert_eq!(nums.len(), 6 * (p.len() - 1));
        for (i, c) in nums.chunks(6).enumerate() {
            let (a, b) = (p[i].1, p[i + 1].1);
            assert!((c[4] - p[i + 1].0).abs() < 0.06 && (c[5] - b).abs() < 0.01, "ends in the next point");
            for t in (0..=20).map(|t| t as f32 / 20.0) {
                let u = 1.0 - t;
                let y = u * u * u * a + 3.0 * u * u * t * c[1] + 3.0 * u * t * t * c[3] + t * t * t * c[5];
                assert!(y >= a.min(b) - 0.02 && y <= a.max(b) + 0.02, "{} leaves {}..{} after point {}", y, a, b, i);
            }
        }
        assert_eq!(curve(&p[..1]), "");
    }

    #[test]
    fn the_histogram_holds_its_whole_curve() {
        // evenly spread readings: the normal curve is higher than any bar
        let values: Vec<f64> = (0..160).map(|i| 7.6 + (i % 4) as f64 * 0.8 / 3.0).collect();
        let sc = histogram(400.0, 200.0, &values, Some(Limits { low: 7.0, max: 9.0, set: 8.0 }));
        let ys: Vec<f32> = sc.strokes[0].path.split_whitespace().filter_map(|t| t.parse().ok()).skip(1).step_by(2).collect();
        assert_eq!(ys.len(), 81);
        assert!(ys.iter().all(|y| *y >= 12.0), "the top is cut: {:?}", ys.iter().cloned().fold(f32::MAX, f32::min));
    }

    /// `n` cycles 7 hours and 13 minutes apart, so the days change and have one or two digits.
    fn times(n: usize) -> Vec<DateTime<Local>> {
        use chrono::TimeZone;
        let start = Local.with_ymd_and_hms(2026, 12, 6, 10, 42, 0).unwrap();
        (0..n).map(|i| start + chrono::Duration::minutes(433 * i as i64)).collect()
    }

    /// The room each label takes: left, top, right, bottom.
    fn label_boxes(sc: &Scene, font: f32) -> Vec<([f32; 4], &str)> {
        let place = |at: f32, size: f32, align: i32| if align == 0 { at } else if align == 1 { at - size / 2.0 } else { at - size };
        sc.labels
            .iter()
            .map(|l| {
                let (w, h) = (l.text.chars().count() as f32 * CHAR_W * font, LINE_H * font);
                let (x, y) = (place(l.x, w, l.halign), place(l.y, h, l.valign));
                ([x, y, x + w, y + h], l.text.as_str())
            })
            .collect()
    }

    /// Checks the picture and gives the points that have a date and a time.
    fn check_dated(w: f32, h: f32, font: f32, n: usize) -> Vec<usize> {
        let at = format!("{} cycles, {} x {}, font {}", n, w, h, font);
        let lim = Some(Limits { low: 7.0, max: 9.0, set: 8.0 });
        let values: Vec<f64> = (0..n).map(|i| 7.2 + (i % 5) as f64 * 0.5).collect();
        let times = times(n);
        let sc = live(w, h, font, &values, &vec![true; n], &times, lim, "x");
        let boxes: Vec<_> = label_boxes(&sc.base, font).into_iter().chain(label_boxes(&sc.run, font)).collect();
        for (i, (a, ta)) in boxes.iter().enumerate() {
            assert!(a[0] >= 0.0 && a[1] >= 0.0 && a[2] <= w && a[3] <= h, "{}: {:?} leaves the chart {:?}", at, ta, a);
            for (b, tb) in &boxes[i + 1..] {
                let apart = a[2] <= b[0] || b[2] <= a[0] || a[3] <= b[1] + 0.01 || b[3] <= a[1] + 0.01;
                assert!(apart, "{}: {:?} is on {:?}", at, ta, tb);
            }
        }
        // each point's own date and time, centred under its dot
        (0..n)
            .filter(|&i| {
                let has = |text: String| sc.run.labels.iter().any(|l| l.halign == 1 && (l.x - sc.run.dots[i].0).abs() < 0.1 && l.text == text);
                let (date, time) = (has(times[i].format("%-d %b").to_string()), has(times[i].format("%H:%M").to_string()));
                assert_eq!(date, time, "{}: point {}", at, i);
                date
            })
            .collect()
    }

    #[test]
    fn every_cycle_has_its_date_and_time() {
        // each width with the biggest font the window uses for a chart that wide: up to it no label is left out
        for (w, usual) in [(400.0, 8.5), (520.0, 9.7), (750.0, 11.8), (1100.0, 13.0), (1500.0, 13.0)] {
            for font in [8.0, 8.5, 9.7, 11.8, 13.0] {
                for n in 1..=30 {
                    let shown = check_dated(w, 240.0, font, n);
                    assert_eq!(shown.last(), Some(&(n - 1)));
                    if font <= usual {
                        assert_eq!(shown.len(), n, "{} cycles, {} wide, font {}", n, w, font);
                    }
                }
            }
        }
    }

    #[test]
    fn a_low_chart_labels_every_kth_cycle_and_the_last() {
        for h in [110.0, 130.0, 160.0] {
            for n in 1..=30 {
                let shown = check_dated(511.0, h, 8.5, n);
                assert_eq!(shown.last(), Some(&(n - 1)));
                let steps: Vec<usize> = shown.windows(2).map(|p| p[1] - p[0]).collect();
                assert!(steps.windows(2).all(|p| p[0] == p[1]), "{} cycles, {} high: {:?}", n, h, shown);
            }
        }
        assert!(check_dated(511.0, 110.0, 8.5, 30).len() < 30);
    }
}
