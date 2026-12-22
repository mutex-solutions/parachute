//! Aura: the screen-edge glow while Parachute is in charge (design tokens, section 5).
//!
//! Four thin strips per output. Each is evaluated on a coarse grid (2 logical
//! pixels across the strip, 8 along it) and scaled up by the compositor, so a
//! whole 1600x1000 screen costs about 12k cells per frame.
use crate::drift::{fbm, snoise};
use crate::spring::{ease_out_cubic, smoothstep};
use crate::state::Aura;
use crate::theme::{Rgb, Theme, mix};

/// How far the glow reaches inward, logical pixels.
pub const REACH: f32 = 38.0;
/// Thickness of a strip surface.
pub const STRIP: u32 = 48;
/// Cell size across and along a strip.
const ACROSS: f32 = 2.0;
const ALONG: f32 = 8.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

pub const EDGES: [Edge; 4] = [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right];

impl Edge {
    /// The strip's rectangle on an output of `w` x `h` logical pixels. The side strips stop
    /// short of the corners, which belong to the top and bottom strips.
    pub fn rect(self, w: u32, h: u32) -> (u32, u32, u32, u32) {
        let side = h.saturating_sub(2 * STRIP);
        match self {
            Self::Top => (0, 0, w, STRIP),
            Self::Bottom => (0, h.saturating_sub(STRIP), w, STRIP),
            Self::Left => (0, STRIP, STRIP, side),
            Self::Right => (w.saturating_sub(STRIP), STRIP, STRIP, side),
        }
    }

    /// Grid size of the strip's buffer.
    pub fn cells(self, w: u32, h: u32) -> (u32, u32) {
        let (_, _, rw, rh) = self.rect(w, h);
        match self {
            Self::Top | Self::Bottom => (
                (rw as f32 / ALONG).ceil() as u32,
                (rh as f32 / ACROSS).ceil() as u32,
            ),
            Self::Left | Self::Right => (
                (rw as f32 / ACROSS).ceil() as u32,
                (rh as f32 / ALONG).ceil() as u32,
            ),
        }
    }
}

/// The animated state of the glow.
#[derive(Debug, Clone)]
pub struct AuraAnim {
    mode: Aura,
    /// 0..1 overall opacity.
    pub fade: f32,
    since: f64,
    last: f64,
    ph: f32,
    lap: f32,
    breath_ph: f32,
    /// 0 = work, 1 = hold; blends palette and breathing.
    hold: f32,
    pal: [Rgb; 4],
    fade_from: f32,
    fast_out: bool,
    pub reduce_motion: bool,
}

/// What one frame of the field needs.
#[derive(Debug, Clone, Copy)]
pub struct AuraFrame {
    pub ph: f32,
    pub lap: f32,
    pub gain: f32,
    pub reveal: f32,
    pub reach: f32,
    /// Light on the quiet stretches between the pools, and the weight of the wide term.
    pub pool_min: f32,
    pub wide: f32,
    pub pal: [Rgb; 4],
}

impl Default for AuraAnim {
    fn default() -> Self {
        Self {
            mode: Aura::Off,
            fade: 0.0,
            since: 0.0,
            last: 0.0,
            ph: 0.0,
            lap: 0.0,
            breath_ph: 0.0,
            hold: 0.0,
            pal: [[0.0; 3]; 4],
            fade_from: 0.0,
            fast_out: false,
            reduce_motion: false,
        }
    }
}

/// Once lit, the edge stays lit at least this long (seconds), unless the user stops the work.
const MIN_LIT: f64 = 1.2;

fn was_lit(mode: Aura) -> bool {
    mode != Aura::Off
}

impl AuraAnim {
    /// Advance to `now`. `stopped` makes the way out quick (the user pressed Stop).
    /// Returns true while there is something to draw.
    pub fn step(&mut self, want: Aura, stopped: bool, theme: &Theme, now: f64) -> bool {
        let dt = (now - self.last).clamp(0.0, 0.1) as f32;
        self.last = now;
        // A glow that has just come up stays long enough to be seen: a one-second action
        // must not flash the edge.
        let brief = was_lit(self.mode) && !stopped && now - self.since < MIN_LIT;
        let want = if want == Aura::Off && brief {
            self.mode
        } else {
            want
        };
        let was_on = self.mode != Aura::Off;
        let on = want != Aura::Off;
        if on != was_on {
            self.since = now;
            self.fade_from = self.fade;
            self.fast_out = stopped;
            if on && self.fade <= 0.0 {
                self.pal = if want == Aura::Hold {
                    theme.status_smoke(theme.warn)
                } else {
                    theme.smoke
                };
                self.hold = if want == Aura::Hold { 1.0 } else { 0.0 };
            }
        }
        self.mode = want;
        let t = (now - self.since) as f32;
        self.fade = if on {
            self.fade_from + (1.0 - self.fade_from) * ease_out_cubic(t / 0.52)
        } else {
            let (wait, out) = if self.fast_out { (0.0, 0.22) } else { (0.18, 0.60) };
            let k = ((t - wait) / out).clamp(0.0, 1.0);
            self.fade_from * (1.0 - k * k)
        };
        if on {
            let k = 1.0 - (-dt / 0.13).exp();
            let target = if want == Aura::Hold { 1.0 } else { 0.0 };
            self.hold += (target - self.hold) * k;
            let pal = if want == Aura::Hold {
                theme.status_smoke(theme.warn)
            } else {
                theme.smoke
            };
            for i in 0..4 {
                self.pal[i] = mix(self.pal[i], pal[i], k);
            }
        }
        if !self.reduce_motion {
            self.ph += dt;
            // Waiting for an answer the light settles: no travel round the border.
            self.lap += dt / 22.0 * (1.0 - self.hold);
            self.breath_ph += dt / (5.0 - 1.8 * self.hold);
        }
        on || self.fade > 0.001
    }

    /// Frames per second worth drawing now: the sweep in, the way out and a change of colour
    /// are quick; the breathing in between is slow enough for half of that.
    pub fn rate(&self, now: f64) -> f64 {
        let settled = now - self.since > 1.4 && self.mode != Aura::Off;
        let blending = self.hold > 0.03 && self.hold < 0.97;
        if settled && !blending { 15.0 } else { 30.0 }
    }

    pub fn frame(&self, theme: &Theme, now: f64) -> AuraFrame {
        let t = (now - self.since) as f32;
        let on = self.mode != Aura::Off;
        let breath = if self.reduce_motion {
            1.0
        } else {
            let (base, amp) = (0.92, 0.08);
            base + amp * (std::f32::consts::TAU * self.breath_ph).sin()
        };
        // On the way out the glow swells once (the exhale) before it fades.
        let exhale = if !on && !self.fast_out && t < 0.18 {
            (t / 0.18 * std::f32::consts::PI).sin()
        } else {
            0.0
        };
        let a_aura = if theme.light { 0.78 } else { 0.76 } * (1.0 - 0.36 * self.hold);
        AuraFrame {
            ph: self.ph,
            lap: self.lap,
            gain: breath * self.fade * a_aura * (1.0 + 0.15 * exhale),
            reveal: if on && !self.reduce_motion {
                1.18 * ease_out_cubic(t / 0.7)
            } else {
                2.0
            },
            reach: REACH * (1.0 + 0.35 * exhale) * (1.0 - 0.38 * self.hold),
            pool_min: if theme.light { 0.38 } else { 0.50 },
            wide: if theme.light { 0.10 } else { 0.15 },
            pal: self.pal,
        }
    }
}

fn ramp4(pal: &[Rgb; 4], x: f32) -> Rgb {
    let x = x.rem_euclid(1.0) * 4.0;
    let i = (x as usize).min(3);
    mix(pal[i], pal[(i + 1) % 4], smoothstep(0.0, 1.0, x - i as f32))
}

/// The part of the glow that only depends on where along the border a point is.
#[derive(Debug, Clone, Copy)]
struct Along {
    colour: Rgb,
    reach: f32,
    /// Two or three larger pools of light on a quiet border.
    pools: f32,
    reveal: f32,
}

fn along(x: f32, y: f32, w: f32, h: f32, f: &AuraFrame) -> Along {
    let th = (y - h / 2.0).atan2((x - w / 2.0) * h / w);
    let s = th / std::f32::consts::TAU + 0.5;
    let (rx, ry) = (th.cos(), th.sin());
    let n1 = fbm(rx * 1.6 + 0.13 * f.ph, ry * 1.6 - 0.09 * f.ph, 2);
    // The sweep from the pill (top centre) both ways round to the bottom centre.
    let from_top = (th + std::f32::consts::FRAC_PI_2).rem_euclid(std::f32::consts::TAU);
    let from_top = from_top.min(std::f32::consts::TAU - from_top) / std::f32::consts::PI;
    Along {
        colour: ramp4(&f.pal, 2.0 * s + f.lap + 0.10 * n1),
        reach: f.reach * (0.55 + 0.45 * (0.5 + 0.5 * n1)),
        pools: f.pool_min + (1.0 - f.pool_min) * smoothstep(-0.25, 0.55, n1),
        reveal: 1.0 - smoothstep(f.reveal - 0.18, f.reveal, from_top),
    }
}

/// The glow's alpha at a point, given its border part.
fn alpha(x: f32, y: f32, w: f32, h: f32, f: &AuraFrame, al: &Along) -> f32 {
    let d_in = x.min(y).min(w - x).min(h - y).max(0.0);
    if d_in >= f.reach * 1.6 || al.reveal <= 0.0 {
        return 0.0;
    }
    let n2 = snoise(x * 0.011 + 0.07 * f.ph, y * 0.011 - 0.05 * f.ph);
    // A soft band, not a line: the thin term at the very edge is the weaker one.
    let mut i = 0.50 * (-d_in / 2.6).exp()
        + (0.72 * (-d_in / (0.34 * al.reach)).exp() + f.wide * (-d_in / (0.62 * al.reach)).exp()) * al.pools;
    // The corners carry a little less.
    let (cx, cy) = ((x - w / 2.0).abs() / (w / 2.0), (y - h / 2.0).abs() / (h / 2.0));
    i *= 1.0 - 0.18 * smoothstep(0.80, 1.0, cx.min(cy));
    i *= smoothstep(f.reach * 1.6, f.reach * 0.6, d_in);
    i *= (0.80 + 0.20 * n2) * f.gain * al.reveal;
    i.min(0.92)
}

/// Glow colour and alpha at a point of an output (`w` x `h` logical pixels). Not premultiplied.
pub fn glow_at(x: f32, y: f32, w: f32, h: f32, f: &AuraFrame) -> (Rgb, f32) {
    let al = along(x, y, w, h, f);
    (al.colour, alpha(x, y, w, h, f, &al))
}

/// Fill a strip's buffer (`wl_shm` ARGB8888, premultiplied) for one frame. The colour and the
/// reach are worked out once per position along the border, not per cell: across the strip's
/// 48 pixels they hardly change.
pub fn render_strip(dst: &mut [u8], edge: Edge, w: u32, h: u32, f: &AuraFrame) {
    let (cols, rows) = edge.cells(w, h);
    let (rx, ry, rw, rh) = edge.rect(w, h);
    let (sx, sy) = (rw as f32 / cols.max(1) as f32, rh as f32 / rows.max(1) as f32);
    let (wf, hf) = (w as f32, h as f32);
    let horizontal = matches!(edge, Edge::Top | Edge::Bottom);
    let (outer, inner) = if horizontal { (cols, rows) } else { (rows, cols) };
    for o in 0..outer {
        // The border point this line of cells belongs to.
        let (ex, ey) = match edge {
            Edge::Top => (rx as f32 + (o as f32 + 0.5) * sx, 0.0),
            Edge::Bottom => (rx as f32 + (o as f32 + 0.5) * sx, hf),
            Edge::Left => (0.0, ry as f32 + (o as f32 + 0.5) * sy),
            Edge::Right => (wf, ry as f32 + (o as f32 + 0.5) * sy),
        };
        let al = along(ex, ey, wf, hf, f);
        let c = al.colour.map(|v| v.clamp(0.0, 1.0) * 255.0);
        for n in 0..inner {
            let (col, row) = if horizontal { (o, n) } else { (n, o) };
            let x = rx as f32 + (col as f32 + 0.5) * sx;
            let y = ry as f32 + (row as f32 + 0.5) * sy;
            let a = alpha(x, y, wf, hf, f, &al);
            let i = 4 * (row * cols + col) as usize;
            if let Some(p) = dst.get_mut(i..i + 4) {
                let q = |v: f32| (v * a + 0.5) as u8;
                p.copy_from_slice(&[q(c[2]), q(c[1]), q(c[0]), (a * 255.0 + 0.5) as u8]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_tile_the_border_without_overlap() {
        let (w, h) = (1600u32, 1000u32);
        let area: u32 = EDGES
            .iter()
            .map(|e| e.rect(w, h))
            .map(|(_, _, rw, rh)| rw * rh)
            .sum();
        assert_eq!(area, w * h - (w - 2 * STRIP) * (h - 2 * STRIP));
        assert_eq!(Edge::Left.rect(w, h), (0, 48, 48, 904));
        assert_eq!(Edge::Bottom.rect(w, h), (0, 952, 1600, 48));
        let cells: u32 = EDGES.iter().map(|e| e.cells(w, h)).map(|(c, r)| c * r).sum();
        assert!(cells < 16_000, "{cells}");
    }

    fn settled(mode: Aura) -> (AuraAnim, Theme) {
        let theme = Theme::dusk(false);
        let mut a = AuraAnim::default();
        let mut t = 0.0;
        while t < 2.0 {
            a.step(mode, false, &theme, t);
            t += 1.0 / 30.0;
        }
        (a, theme)
    }

    #[test]
    fn the_glow_hugs_the_edge_and_is_gone_inside() {
        let (a, theme) = settled(Aura::Work);
        let f = a.frame(&theme, 2.0);
        let edge = glow_at(800.0, 1.0, 1600.0, 1000.0, &f).1;
        let mid = glow_at(800.0, 20.0, 1600.0, 1000.0, &f).1;
        let inside = glow_at(800.0, 120.0, 1600.0, 1000.0, &f).1;
        assert!(edge > 0.4, "{edge}");
        assert!(mid < edge && mid > 0.0);
        assert!(inside < 0.01, "{inside}");
    }

    #[test]
    fn fades_in_then_out_and_reports_when_done() {
        let theme = Theme::dusk(false);
        let mut a = AuraAnim::default();
        assert!(!a.step(Aura::Off, false, &theme, 0.0));
        assert!(a.step(Aura::Work, false, &theme, 0.1));
        a.step(Aura::Work, false, &theme, 0.2);
        assert!(a.fade > 0.0 && a.fade < 1.0);
        a.step(Aura::Work, false, &theme, 1.0);
        assert_eq!(a.fade, 1.0);
        // Early in the reveal the bottom of the screen is still dark.
        let early = AuraFrame {
            reveal: 0.3,
            ..a.frame(&theme, 1.0)
        };
        assert_eq!(glow_at(800.0, 999.0, 1600.0, 1000.0, &early).1, 0.0);
        assert!(glow_at(800.0, 1.0, 1600.0, 1000.0, &early).1 > 0.3);
        assert!(a.step(Aura::Off, false, &theme, 1.1));
        assert!(a.step(Aura::Off, false, &theme, 1.5));
        // Lit for at least MIN_LIT (to 1.3 s here), then the slow way out.
        a.step(Aura::Off, false, &theme, 1.35);
        assert!(a.step(Aura::Off, false, &theme, 1.6));
        assert!(!a.step(Aura::Off, false, &theme, 2.4));
        // A user stop is quick.
        a.step(Aura::Work, false, &theme, 3.0);
        a.step(Aura::Work, false, &theme, 4.0);
        a.step(Aura::Off, true, &theme, 4.05);
        assert!(!a.step(Aura::Off, true, &theme, 4.3));
    }

    #[test]
    fn hold_turns_the_palette_to_the_warning_colour() {
        let (a, theme) = settled(Aura::Hold);
        let f = a.frame(&theme, 2.0);
        let want = theme.status_smoke(theme.warn);
        for i in 0..4 {
            for k in 0..3 {
                assert!((f.pal[i][k] - want[i][k]).abs() < 0.02);
            }
        }
    }

    #[test]
    fn a_strip_buffer_is_premultiplied() {
        let (a, theme) = settled(Aura::Work);
        let f = a.frame(&theme, 2.0);
        let (cols, rows) = Edge::Top.cells(1600, 1000);
        let mut buf = vec![0u8; (cols * rows * 4) as usize];
        render_strip(&mut buf, Edge::Top, 1600, 1000, &f);
        assert!(buf.as_chunks::<4>().0.iter().any(|p| p[3] > 100));
        assert!(
            buf.as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3])
        );
    }
}
