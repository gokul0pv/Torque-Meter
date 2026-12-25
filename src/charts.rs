//! Chart geometry in the chart's own pixels. gui.rs turns a Scene into Slint ChartData.

use chrono::{DateTime, Local};

// the colours of theme.slint: red only for NG, blue for the values, greys for the rest
pub const NG: u32 = 0xcf2e2e;
pub const BLUE: u32 = 0x2456e6;
pub const BLUE_SOFT: u32 = 0x9db5f7;
pub const INK: u32 = 0x141a2a;
pub const LABEL: u32 = 0x525c74;
pub const RULE: u32 = 0xaeb7c8;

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
    pub band: Option<[f32; 4]>,
    pub strokes: Vec<Stroke>,
    pub dots: Vec<(f32, f32, f32, u32)>,
    pub bars: Vec<([f32; 4], u32)>,
    pub labels: Vec<Label>,
    pub empty: Option<String>,
}

/// Between the plot and the values of the limits at its left.
const GAP: f32 = 9.0;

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
    /// `l` and `r`: room at the left and at the right, `b`: under the axis
    fn new(w: f32, h: f32, x: (f64, f64), y: (f64, f64), l: f32, r: f32, b: f32) -> Frame {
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

/// The band between Low and Hi, the three lines, and their values at the left: apart when they are
/// close, and none lower than the plot.
fn limits(sc: &mut Scene, f: &Frame, lim: Option<Limits>, line_h: f32) {
    let Some(l) = lim else { return };
    let (a, b) = (f.py(l.max), f.py(l.low));
    sc.band = Some([f.l, a, f.w, (b - a).max(1.0)]);
    let mut at = [a, f.py(l.set), b];
    for k in 1..3 {
        at[k] = at[k].max(at[k - 1] + line_h);
    }
    let mut lowest = f.bottom();
    for y in at.iter_mut().rev() {
        *y = y.min(lowest);
        lowest = *y - line_h;
    }
    for ((v, color, dash, gap), y) in [(l.max, NG, 6.0, 4.0), (l.set, LABEL, 2.0, 4.0), (l.low, NG, 6.0, 4.0)].into_iter().zip(at) {
        sc.strokes.push(Stroke { path: dashed(f.l, f.right(), f.py(v), dash, gap), color, width: 1.5 });
        sc.labels.push(Label::new(f.l - GAP, y, format!("{:.2}", v), 2, 1, LABEL));
    }
}

fn empty(note: &str) -> Scene {
    Scene { empty: Some(note.into()), ..Default::default() }
}

/// Live's chart in two layers: `base` stands still, `run` (the line, its points and their times)
/// moves `step` to the left when a cycle is added.
pub struct LiveScene {
    pub base: Scene,
    pub run: Scene,
    pub step: f32,
}

/// About how wide one character of a chart label is, and how high its line, in font sizes.
const CHAR_W: f32 = 0.6;
const LINE_H: f32 = 1.3;

/// Where the plot of `times.len()` cycles is and how the cycles are dated: the time under each point,
/// and under the times the days, each with a line over its cycles. Where the days are too short for
/// that, every time has its own date over it. Labels wider than the room of one point go in two or
/// more tiers, each with a thin tick from the plot; when the tiers would take more than half the
/// height only every k-th point has a label, always the last one.
struct Dated {
    f: Frame,
    slot: f32,
    texts: Vec<[String; 2]>,
    /// first and last cycle of each day; empty: the dates stand over the times
    days: Vec<(usize, usize)>,
    label_w: f32,
    line_h: f32,
    gap: f32,
    tiers: usize,
    every: usize,
    /// there is room for the labels
    fits: bool,
}

const DAY_ROOM: f32 = 9.0;

impl Dated {
    fn new(w: f32, h: f32, font: f32, times: &[DateTime<Local>], y: (f64, f64), lim: Option<Limits>) -> Dated {
        let n = times.len().max(1);
        let texts: Vec<[String; 2]> = times.iter().map(|t| [t.format("%-d %b").to_string(), t.format("%H:%M").to_string()]).collect();
        let wide = |k: usize| texts.iter().map(|t| t[k].chars().count()).max().unwrap_or(0) as f32 * CHAR_W * font;
        let line_h = LINE_H * font;
        let left = lim.map_or(4.0, |l| GAP + format!("{:.2}", l.max).len() as f32 * CHAR_W * font);
        // the first and the last label stay inside the chart
        let edge = |label_w: f32| (label_w / 2.0 + 2.0 - (w - left).max(10.0) / n as f32 / 2.2).max(4.0);
        let slot_of = |label_w: f32| (w - left.max(edge(label_w)) - edge(label_w)).max(10.0) / n as f32;

        let mut days: Vec<(usize, usize)> = Vec::new();
        for (i, t) in times.iter().enumerate() {
            match days.last_mut() {
                Some(d) if times[d.0].date_naive() == t.date_naive() => d.1 = i,
                _ => days.push((i, i)),
            }
        }
        // the names of two days side by side do not meet, and the outer ones stay inside
        let slot = slot_of(wide(1));
        let mid = |d: &(usize, usize)| ((d.0 + d.1) as f32 / 2.0 + 0.5) * slot;
        let room = days.windows(2).all(|p| mid(&p[1]) - mid(&p[0]) > wide(0) + 6.0)
            && days.first().is_some_and(|d| mid(d) + left > wide(0) / 2.0)
            && days.last().is_some_and(|d| mid(d) + wide(0) / 2.0 < slot * n as f32 + 2.0);
        if !room {
            days.clear();
        }

        let by_day = !days.is_empty();
        let label_w = if by_day { wide(1) } else { wide(0).max(wide(1)) };
        let slot = slot_of(label_w);
        // the first tier starts below the lower half of a value at the bottom of the plot
        let (gap, tier_h) = (line_h / 2.0 + 2.0, if by_day { line_h + 2.0 } else { 2.0 * line_h + 4.0 });
        let day_h = if by_day { DAY_ROOM + line_h } else { 0.0 };
        // labels side by side in one tier are at least this many points apart
        let apart = ((label_w + 4.0) / slot).ceil().max(1.0) as usize;
        let most = (((h / 2.0 - gap - day_h) / tier_h).floor().max(1.0) as usize).min(if n > 30 { 2 } else { usize::MAX });
        let tiers = apart.min(n).min(most);
        let every = if apart.min(n) > most { apart.div_ceil(most) } else { 1 };
        let under = gap + tiers as f32 * tier_h + day_h;
        let f = Frame::new(w, h, (-0.5, n as f64 - 0.5), y, left.max(edge(label_w)), edge(label_w), under);
        let fits = f.bottom() + under <= h + 0.5 && f.right() <= w + 0.5;
        Dated { f, slot, texts, days, label_w, line_h, gap, tiers, every, fits }
    }

    fn draw(&self, sc: &mut Scene) {
        if !self.fits {
            return;
        }
        let (f, gap, by_day) = (&self.f, self.gap, !self.days.is_empty());
        let lines = if by_day { 1.0 } else { 2.0 };
        let tier_h = lines * self.line_h + if by_day { 2.0 } else { 4.0 };
        // (x, tier, point), counted from the last point so that it always has its label
        let shown: Vec<(f32, usize, usize)> = (0..self.texts.len()).rev().step_by(self.every).enumerate().map(|(k, i)| (f.px(i as f64), k % self.tiers, i)).collect();
        let top = |tier: usize| f.bottom() + gap + tier as f32 * tier_h;
        let mut ticks = String::new();
        for &(x, tier, i) in &shown {
            // the tick goes behind the labels it meets on its way down, never through their text
            let mut from = f.bottom() + 4.0;
            for t in 0..tier {
                if shown.iter().any(|s| s.1 == t && (s.0 - x).abs() < self.label_w / 2.0 + 1.0) {
                    ticks.push_str(&line(&[(x, from), (x, top(t) - 1.0)]));
                    from = top(t) + lines * self.line_h;
                }
            }
            ticks.push_str(&line(&[(x, from), (x, top(tier) - 1.0)]));
            let [date, time] = &self.texts[i];
            if by_day {
                sc.labels.push(Label::new(x, top(tier), time.clone(), 1, 0, LABEL));
            } else {
                sc.labels.push(Label::new(x, top(tier), date.clone(), 1, 0, LABEL));
                sc.labels.push(Label { strong: true, ..Label::new(x, top(tier) + self.line_h, time.clone(), 1, 0, INK) });
            }
        }
        sc.strokes.push(Stroke { path: ticks, color: RULE, width: 1.0 });
        let y = top(self.tiers) + 3.0;
        let mut over = String::new();
        let side = (self.slot * 0.36).min(9.0);
        for &(a, b) in &self.days {
            let (a, b, text) = (f.px(a as f64), f.px(b as f64), &self.texts[a][0]);
            over.push_str(&line(&[(a - side, y), (b + side, y)]));
            sc.labels.push(Label { strong: true, ..Label::new((a + b) / 2.0, y + DAY_ROOM - 5.0, text.clone(), 1, 0, INK) });
        }
        if by_day {
            sc.strokes.push(Stroke { path: over, color: RULE, width: 2.0 });
        }
    }
}

/// The averages of the last cycles, each with its time and day. `font`: the size of the labels in px.
pub fn live(w: f32, h: f32, font: f32, values: &[f64], oks: &[bool], times: &[DateTime<Local>], lim: Option<Limits>, note: &str) -> LiveScene {
    let n = values.len().min(times.len());
    if n == 0 {
        return LiveScene { base: empty(note), run: Scene::default(), step: 0.0 };
    }
    let (values, times) = (&values[..n], &times[..n]);
    let d = Dated::new(w, h, font, times, y_range(values, lim), lim);
    let mut base = Scene::default();
    limits(&mut base, &d.f, lim, d.line_h);
    let mut run = Scene::default();
    let pts: Vec<(f32, f32)> = values.iter().enumerate().map(|(i, v)| (d.f.px(i as f64), d.f.py(*v))).collect();
    // sizes follow the font (12.8 px at 1366 x 768), and are smaller where the points are close
    let k = (font / 12.8).clamp(0.85, 1.4) * (d.slot / 12.0).clamp(0.45, 1.0);
    run.strokes.push(Stroke { path: line(&pts), color: BLUE, width: (3.0 * k).max(1.5) });
    for (i, p) in pts.iter().enumerate() {
        let ok = oks.get(i).copied().unwrap_or(true);
        run.dots.push((p.0, p.1, if ok { 9.0 * k } else { 14.0 * k.max(0.7) }, if ok { BLUE } else { NG }));
    }
    d.draw(&mut run);
    LiveScene { base, run, step: d.slot }
}

/// The same for Analyse, in one layer.
pub fn trend(w: f32, h: f32, font: f32, values: &[f64], oks: &[bool], times: &[DateTime<Local>], lim: Option<Limits>, note: &str) -> Scene {
    let LiveScene { mut base, run, .. } = live(w, h, font, values, oks, times, lim, note);
    base.strokes.extend(run.strokes);
    base.dots.extend(run.dots);
    base.labels.extend(run.labels);
    base
}

/// Every single reading as a dot, cycle by cycle, with each cycle's average as a line.
pub fn readings(w: f32, h: f32, font: f32, cycles: &[(Vec<f64>, f64)], times: &[DateTime<Local>], lim: Option<Limits>) -> Scene {
    let n = cycles.len().min(times.len());
    if n == 0 {
        return empty("No cycles for this program yet");
    }
    let all: Vec<f64> = cycles.iter().flat_map(|c| c.0.iter().copied()).collect();
    let d = Dated::new(w, h, font, &times[..n], y_range(&all, lim), lim);
    let f = &d.f;
    let mut sc = Scene::default();
    limits(&mut sc, f, lim, d.line_h);
    let half = (d.slot * 0.32).min(14.0);
    let mut aves = Vec::new();
    for (i, (vals, ave)) in cycles[..n].iter().enumerate() {
        let x = f.px(i as f64);
        for v in vals {
            let ok = lim.map(|l| crate::cycle::judge(*v, l.low, l.max)).unwrap_or(true);
            sc.dots.push((x, f.py(*v), 7.0, if ok { BLUE } else { NG }));
        }
        let y = f.py(*ave);
        aves.push(format!("M {:.1} {:.1} L {:.1} {:.1} ", x - half, y, x + half, y));
    }
    sc.strokes.push(Stroke { path: aves.concat(), color: INK, width: 2.2 });
    d.draw(&mut sc);
    sc
}

/// Histogram of values with the limit lines and a normal curve over it.
pub fn histogram(w: f32, h: f32, font: f32, values: &[f64], lim: Option<Limits>) -> Scene {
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
    let line_h = LINE_H * font;
    let f = Frame::new(w, h, (a, b), (0.0, top * 1.06), 4.0, 4.0, line_h + 8.0);
    let mut sc = Scene::default();
    sc.grid = line(&[(f.l, f.bottom()), (f.right(), f.bottom())]);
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
    let under = f.bottom() + 6.0;
    // a label under the axis, never past the edges
    let mut name = |x: f32, text: String, color: u32| {
        let half = text.chars().count() as f32 * CHAR_W * font / 2.0;
        let x = x.min(w - half).max(half);
        sc.labels.push(Label { strong: true, ..Label::new(x, under, text, 1, 0, color) });
    };
    if let Some(l) = lim {
        let (lo, set, hi) = (f.px(l.low), f.px(l.set), f.px(l.max));
        let text = |n: &str, v: f64| format!("{} {:.2}", n, v);
        let wide = text("Low", l.max).chars().count() as f32 * CHAR_W * font + 4.0;
        if (set - lo).min(hi - set) >= wide {
            name(lo, text("Low", l.low), INK);
            name(set, text("Set", l.set), INK);
            name(hi, text("Hi", l.max), INK);
        } else {
            // too close for three: Low ends before the middle and Hi starts behind it
            // (the pair moves in from an edge as one, or the edge would push both together again)
            let mid = ((lo + hi) / 2.0).min(w - wide).max(wide);
            name(lo.min(mid - wide / 2.0), text("Low", l.low), INK);
            name(hi.max(mid + wide / 2.0), text("Hi", l.max), INK);
        }
        for (x, color, dash) in [(lo, NG, 6.0), (set, LABEL, 2.0), (hi, NG, 6.0)] {
            let mut path = String::new();
            let mut y = f.t;
            while y < f.bottom() {
                path.push_str(&line(&[(x, y), (x, (y + dash).min(f.bottom()))]));
                y += dash + 4.0;
            }
            sc.strokes.push(Stroke { path, color, width: 1.5 });
        }
    } else {
        let step = nice_step(b - a, 5.0);
        let d = decimals(step);
        let mut v = (a / step).ceil() * step;
        while v <= b {
            name(f.px(v), format!("{:.*}", d, v), LABEL);
            v += step;
        }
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
            for font in [0.0, 8.5, 13.0] {
                live(w, h, font, &[], &[], &[], lim, "x");
                live(w, h, font, &[8.0; 30], &[true; 30], &times(30), lim, "x");
                live(w, h, font, &[8.0; 3], &[true], &times(1), None, "x");
                trend(w, h, font, &[8.0; 300], &[true, false, true], &times(300), None, "x");
                readings(w, h, font, &[(vec![8.0, 8.1], 8.05)], &times(1), lim);
                histogram(w, h, font, &[8.0, 8.0], lim);
                histogram(w, h, font, &[8.0, 8.4, 7.9, 8.2], None);
            }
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
    fn the_histogram_holds_its_whole_curve() {
        // evenly spread readings: the normal curve is higher than any bar
        let values: Vec<f64> = (0..160).map(|i| 7.6 + (i % 4) as f64 * 0.8 / 3.0).collect();
        let sc = histogram(400.0, 200.0, 12.8, &values, Some(Limits { low: 7.0, max: 9.0, set: 8.0 }));
        let ys: Vec<f32> = sc.strokes[0].path.split_whitespace().filter_map(|t| t.parse().ok()).skip(1).step_by(2).collect();
        assert_eq!(ys.len(), 81);
        assert!(ys.iter().all(|y| *y >= 12.0), "the top is cut: {:?}", ys.iter().cloned().fold(f32::MAX, f32::min));
    }

    /// `n` cycles 7 hours and 13 minutes apart, so the days change and have one or two digits.
    fn times(n: usize) -> Vec<DateTime<Local>> {
        apart(n, 433)
    }

    fn apart(n: usize, minutes: i64) -> Vec<DateTime<Local>> {
        use chrono::TimeZone;
        let start = Local.with_ymd_and_hms(2026, 12, 6, 10, 42, 0).unwrap();
        (0..n).map(|i| start + chrono::Duration::minutes(minutes * i as i64)).collect()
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

    /// No label leaves the chart or lies on another one.
    fn check_labels(at: &str, w: f32, h: f32, font: f32, scenes: &[&Scene]) {
        let boxes: Vec<_> = scenes.iter().flat_map(|s| label_boxes(s, font)).collect();
        for (i, (a, ta)) in boxes.iter().enumerate() {
            assert!(a[0] >= -0.01 && a[1] >= 0.0 && a[2] <= w + 0.01 && a[3] <= h + 0.01, "{}: {:?} leaves the chart {:?}", at, ta, a);
            for (b, tb) in &boxes[i + 1..] {
                let apart = a[2] <= b[0] + 0.01 || b[2] <= a[0] + 0.01 || a[3] <= b[1] + 0.01 || b[3] <= a[1] + 0.01;
                assert!(apart, "{}: {:?} is on {:?}", at, ta, tb);
            }
        }
    }

    /// Checks the picture of `n` cycles so many minutes apart and gives the points that have a date and a time.
    fn check_dated(w: f32, h: f32, font: f32, n: usize, minutes: i64) -> Vec<usize> {
        let at = format!("{} cycles {} minutes apart, {} x {}, font {}", n, minutes, w, h, font);
        let lim = Some(Limits { low: 7.0, max: 9.0, set: 8.0 });
        let values: Vec<f64> = (0..n).map(|i| 7.2 + (i % 5) as f64 * 0.5).collect();
        let times = apart(n, minutes);
        let sc = live(w, h, font, &values, &vec![true; n], &times, lim, "x");
        check_labels(&at, w, h, font, &[&sc.base, &sc.run]);
        // the date stands over the time, or once for all cycles of that day, in their middle
        let dot = |i: usize| sc.run.dots[i].0;
        let under = |x: f32, text: String| sc.run.labels.iter().any(|l| l.halign == 1 && (l.x - x).abs() < 0.1 && l.text == text);
        (0..n)
            .filter(|&i| {
                let day: Vec<usize> = (0..n).filter(|&j| times[j].date_naive() == times[i].date_naive()).collect();
                let date = times[i].format("%-d %b").to_string();
                let dated = under(dot(i), date.clone()) || under((dot(day[0]) + dot(day[day.len() - 1])) / 2.0, date);
                let timed = under(dot(i), times[i].format("%H:%M").to_string());
                assert!(dated || !timed, "{}: point {} has a time without a date", at, i);
                timed
            })
            .collect()
    }

    #[test]
    fn every_cycle_has_its_date_and_time() {
        // each width with the biggest font the window uses for a chart that wide: up to it no label is left out
        for (w, usual) in [(560.0, 11.2), (850.0, 12.8), (1180.0, 15.6)] {
            for font in [10.5, 11.2, 12.8, 15.6] {
                for minutes in [7, 60, 433, 1500] {
                    for n in 1..=30 {
                        let shown = check_dated(w, 240.0, font, n, minutes);
                        assert_eq!(shown.last(), Some(&(n - 1)));
                        if font <= usual {
                            assert_eq!(shown.len(), n, "{} cycles {} minutes apart, {} wide, font {}", n, minutes, w, font);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn analyse_dates_up_to_300_cycles_without_a_clash() {
        let lim = Some(Limits { low: 7.0, max: 9.0, set: 8.0 });
        for (w, h) in [(420.0, 120.0), (868.0, 196.0), (1250.0, 300.0)] {
            for n in [1, 2, 31, 60, 137, 300] {
                for minutes in [7, 433] {
                    let (times, values) = (apart(n, minutes), vec![8.0; n]);
                    let sc = trend(w, h, 12.8, &values, &[], &times, lim, "x");
                    check_labels("trend", w, h, 12.8, &[&sc]);
                    assert!(sc.labels.len() > 3, "some cycles are dated");
                    let cycles = vec![(vec![7.5, 8.5], 8.0); n];
                    check_labels("readings", w, h, 12.8, &[&readings(w, h, 12.8, &cycles, &times, lim)]);
                }
            }
        }
        // limits side by side, in the middle and at an edge of what was measured
        for (low, set, max) in [(7.0, 8.0, 9.0), (7.99, 8.0, 8.01), (2.0, 2.01, 2.02), (149.0, 149.5, 150.0)] {
            let sc = histogram(360.0, 190.0, 12.8, &[7.0, 8.0, 8.1, 9.0], Some(Limits { low, max, set }));
            check_labels("histogram", 360.0, 190.0, 12.8, &[&sc]);
            let sc = trend(860.0, 196.0, 12.8, &[7.0, 8.0, 8.1, 9.0], &[], &times(4), Some(Limits { low, max, set }), "x");
            check_labels("close limits", 860.0, 196.0, 12.8, &[&sc]);
        }
    }

    #[test]
    fn a_low_chart_labels_every_kth_cycle_and_the_last() {
        for h in [110.0, 130.0, 160.0] {
            for n in 1..=30 {
                let shown = check_dated(511.0, h, 11.2, n, 433);
                assert_eq!(shown.last(), Some(&(n - 1)));
                let steps: Vec<usize> = shown.windows(2).map(|p| p[1] - p[0]).collect();
                assert!(steps.windows(2).all(|p| p[0] == p[1]), "{} cycles, {} high: {:?}", n, h, shown);
            }
        }
        assert!(check_dated(511.0, 110.0, 11.2, 30, 433).len() < 30);
    }
}
