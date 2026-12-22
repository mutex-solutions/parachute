//! Action marks: where the agent acts. An outline around the target, a landing
//! ring at its centre (the canopy seen from above) and a small caption.
use crate::paint::{blit, rounded};
use crate::spring::{ease_out_cubic, smoothstep};
use crate::text::Fonts;
use crate::theme::Theme;
use parachute_core::ui_event::ActionKind;
use tiny_skia::{Color, LineCap, Paint, PathBuilder, Pixmap, Stroke, Transform};

/// Space around the target inside the mark's surface, logical pixels.
pub const PAD: i32 = 30;
/// How long a mark lives, seconds.
pub const LIFE: f32 = 0.95;
/// Targets larger than this get the ring only (a whole window is not a click target).
const MAX_W: i32 = 700;
const MAX_H: i32 = 360;

/// One mark on one output.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    /// Target rectangle relative to the output, logical pixels.
    pub rect: [i32; 4],
    pub kind: ActionKind,
    pub born: f64,
}

impl Mark {
    /// The surface rectangle (x, y, w, h) on the output, clamped to it.
    pub fn surface(&self, out: (i32, i32)) -> (i32, i32, u32, u32) {
        let [x, y, w, h] = self.rect;
        let (x, y, w, h) = if w > MAX_W || h > MAX_H || w <= 0 || h <= 0 {
            (x + w / 2 - 40, y + h / 2 - 40, 80, 80)
        } else {
            (x, y, w, h)
        };
        let (sx, sy) = ((x - PAD).max(0), (y - PAD).max(0));
        let ex = (x + w + PAD).min(out.0).max(sx + 1);
        let ey = (y + h + PAD).min(out.1).max(sy + 1);
        (sx, sy, (ex - sx) as u32, (ey - sy) as u32)
    }

    fn outlined(&self) -> bool {
        let [_, _, w, h] = self.rect;
        w > 0 && h > 0 && w <= MAX_W && h <= MAX_H
    }

    pub fn caption(&self) -> &'static str {
        match self.kind {
            ActionKind::Click => "Click",
            ActionKind::Type => "Type",
            ActionKind::Key => "Key",
            ActionKind::Focus => "Focus",
            ActionKind::Other => "Act",
        }
    }

    /// Draw the mark at age `t` seconds into a pixmap that covers `surface()`.
    pub fn paint(
        &self,
        px: &mut Pixmap,
        scale: f32,
        out: (i32, i32),
        t: f32,
        theme: &Theme,
        fonts: &mut Fonts,
    ) {
        px.fill(Color::TRANSPARENT);
        let (sx, sy, _, _) = self.surface(out);
        let [x, y, w, h] = self.rect;
        let s = scale;
        let life = smoothstep(0.0, 0.12, t) * (1.0 - smoothstep(LIFE - 0.3, LIFE, t));
        let accent = theme.smoke[0];
        let color = |c: [f32; 3], a: f32| {
            let mut p = Paint::default();
            p.set_color(Color::from_rgba(c[0], c[1], c[2], a.clamp(0.0, 1.0)).unwrap_or(Color::TRANSPARENT));
            p.anti_alias = true;
            p
        };
        let stroke = |width: f32| Stroke {
            width,
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        let (cx, cy) = ((x + w / 2 - sx) as f32 * s, (y + h / 2 - sy) as f32 * s);
        if self.outlined() {
            // The outline arrives from slightly large and settles on the target.
            let grow = 6.0 * (1.0 - ease_out_cubic(t / 0.3));
            let (ox, oy) = ((x - sx) as f32 - 4.0 - grow, (y - sy) as f32 - 4.0 - grow);
            let (ow, oh) = (w as f32 + 8.0 + 2.0 * grow, h as f32 + 8.0 + 2.0 * grow);
            for (extra, a) in [(6.0, 0.10), (3.0, 0.22)] {
                if let Some(p) = rounded(
                    (ox - extra / 2.0) * s,
                    (oy - extra / 2.0) * s,
                    (ow + extra) * s,
                    (oh + extra) * s,
                    (8.0 + extra / 2.0) * s,
                ) {
                    px.stroke_path(
                        &p,
                        &color(accent, a * life),
                        &stroke(extra * s),
                        Transform::identity(),
                        None,
                    );
                }
            }
            if let Some(p) = rounded(ox * s, oy * s, ow * s, oh * s, 8.0 * s) {
                px.stroke_path(
                    &p,
                    &color(accent, life),
                    &stroke(2.0 * s),
                    Transform::identity(),
                    None,
                );
            }
            // Caption chip above the target (below when there is no room).
            let m = fonts.mask(self.caption(), 11.5 * s, true, None, 1);
            let (cw, ch) = (m.w as f32 + 14.0 * s, 20.0 * s);
            let above = oy * s - ch - 4.0 * s;
            let chip_y = if above >= 0.0 {
                above
            } else {
                (oy + oh) * s + 4.0 * s
            };
            if let Some(p) = rounded(ox * s, chip_y, cw, ch, ch / 2.0) {
                px.fill_path(
                    &p,
                    &color(accent, life),
                    tiny_skia::FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
            blit(
                px,
                &m,
                ox * s + 7.0 * s,
                chip_y + (ch - m.h as f32) / 2.0,
                theme.surface,
                life,
                f32::MAX,
                0.0,
            );
        }
        // The landing ring: two ripples from the centre.
        for (delay, a) in [(0.0, 0.9), (0.14, 0.5)] {
            let k = ((t - delay) / 0.55).clamp(0.0, 1.0);
            if k <= 0.0 {
                continue;
            }
            let r = (5.0 + 21.0 * ease_out_cubic(k)) * s;
            if let Some(p) = PathBuilder::from_circle(cx, cy, r) {
                px.stroke_path(
                    &p,
                    &color(theme.on_surface, a * (1.0 - k) * life),
                    &stroke(2.0 * s),
                    Transform::identity(),
                    None,
                );
                px.stroke_path(
                    &p,
                    &color(accent, a * (1.0 - k) * life),
                    &stroke(1.2 * s),
                    Transform::identity(),
                    None,
                );
            }
        }
        if let Some(p) = PathBuilder::from_circle(cx, cy, 3.2 * s) {
            px.fill_path(
                &p,
                &color(accent, life),
                tiny_skia::FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(rect: [i32; 4]) -> Mark {
        Mark {
            rect,
            kind: ActionKind::Click,
            born: 0.0,
        }
    }

    #[test]
    fn the_surface_wraps_the_target_with_padding() {
        assert_eq!(mark([100, 200, 80, 30]).surface((1600, 1000)), (70, 170, 140, 90));
    }

    #[test]
    fn the_surface_is_clamped_to_the_output() {
        let (x, y, w, h) = mark([5, 5, 80, 30]).surface((1600, 1000));
        assert_eq!((x, y), (0, 0));
        assert_eq!((w, h), (115, 65));
        let (x, _, w, _) = mark([1560, 500, 80, 30]).surface((1600, 1000));
        assert_eq!(x + w as i32, 1600);
    }

    #[test]
    fn huge_or_empty_targets_get_a_ring_at_their_centre() {
        let m = mark([0, 0, 1600, 1000]);
        assert!(!m.outlined());
        assert_eq!(m.surface((1600, 1000)), (730, 430, 140, 140));
        assert!(!mark([10, 10, 0, 0]).outlined());
    }
}
