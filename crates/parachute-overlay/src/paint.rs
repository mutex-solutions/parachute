//! The pill painter: Drift, body, rim, mark, text and controls into a tiny-skia pixmap.
//! A pure function of its input, so the same code draws the live surface and the PNG shots.
use crate::drift::{Field, MARGIN, Params, Shape};
use crate::layout::{
    BUTTON_H, Content, Drawn, End, Glyph, H, Layout, META_SIZE, Row, TEXT_SIZE, TEXT_X, marquee,
};
use crate::state::Control;
use crate::text::{Fonts, TextMask};
use crate::theme::{Rgb, Theme, mix};
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Mask, Paint, Path, PathBuilder, Pixmap,
    Point, RadialGradient, Rect as SkRect, SpreadMode, Stroke, Transform,
};

/// Everything one frame needs.
pub struct Frame<'a> {
    /// Physical pixels per logical pixel.
    pub scale: f32,
    pub drawn: Drawn,
    pub radius: f32,
    pub content: &'a Content,
    pub layout: &'a Layout,
    /// Opacity and vertical offset of the content.
    pub content_in: (f32, f32),
    /// The outgoing content with its opacity and offset.
    pub prev: Option<(&'a Content, &'a Layout, (f32, f32))>,
    pub params: Params,
    pub theme: &'a Theme,
    /// The compositor blurs behind the pill.
    pub blur: bool,
    pub hover: Option<Control>,
    pub pressed: Option<Control>,
    /// Countdown: fraction left and whole seconds left.
    pub ring: (f32, u32),
    /// Microphone level, 0..1 (pulses the mark).
    pub level: f32,
    /// Seconds, for the small loops of the mark.
    pub t: f32,
    /// Seconds since the words of the row appeared (a row that is too long scrolls).
    pub row_t: f32,
}

/// Scratch buffers kept between frames.
#[derive(Default)]
pub struct Painter {
    field: Field,
    body: Option<Mask>,
    rim: Option<Mask>,
    /// Grid cell and fraction of each painted column (scratch, reused between frames).
    cols: Vec<(usize, u32)>,
}

/// Path of a rounded rectangle.
pub fn rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let k = 0.552_284_8 * r;
    let mut p = PathBuilder::new();
    p.move_to(x + r, y);
    p.line_to(x + w - r, y);
    p.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    p.line_to(x + w, y + h - r);
    p.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    p.line_to(x + r, y + h);
    p.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    p.line_to(x, y + r);
    p.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    p.close();
    p.finish()
}

fn paint(c: Rgb, a: f32) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(Color::from_rgba(c[0], c[1], c[2], a.clamp(0.0, 1.0)).unwrap_or(Color::TRANSPARENT));
    p.anti_alias = true;
    p
}

fn fill(px: &mut Pixmap, path: Option<Path>, c: Rgb, a: f32) {
    if let Some(path) = path
        && a > 0.003
    {
        px.fill_path(
            &path,
            &paint(c, a),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

fn stroke(px: &mut Pixmap, path: Option<Path>, c: Rgb, a: f32, width: f32, ts: Transform) {
    if let Some(path) = path
        && a > 0.003
    {
        let s = Stroke {
            width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        px.stroke_path(&path, &paint(c, a), &s, ts, None);
    }
}

/// Blend a text mask at physical (`x`, `y`). Pixels right of `clip_r` are dropped and the
/// last `fade` pixels before it fade out, so cut text ends softly instead of with an ellipsis.
#[allow(clippy::too_many_arguments)]
pub fn blit(px: &mut Pixmap, m: &TextMask, x: f32, y: f32, c: Rgb, a: f32, clip_r: f32, fade: f32) {
    blit_window(px, m, x, y, c, a, (f32::MIN, clip_r), fade);
}

/// [`blit`] inside a window (`left`, `right`): text that runs past either side is dropped
/// there and fades over the last `fade` pixels, so a scrolling row has two soft ends.
#[allow(clippy::too_many_arguments)]
pub fn blit_window(
    px: &mut Pixmap,
    m: &TextMask,
    x: f32,
    y: f32,
    c: Rgb,
    a: f32,
    (clip_l, clip_r): (f32, f32),
    fade: f32,
) {
    if a <= 0.003 {
        return;
    }
    let (pw, ph) = (px.width() as i32, px.height() as i32);
    let (ox, oy) = (x.round() as i32, y.round() as i32);
    let overflow = (ox + m.w as i32) as f32 > clip_r + 2.0;
    let under = (ox as f32) < clip_l - 2.0;
    let col = [
        (c[0] * 255.0) as u32,
        (c[1] * 255.0) as u32,
        (c[2] * 255.0) as u32,
    ];
    let data = px.data_mut();
    for my in 0..m.h as i32 {
        let dy = oy + my;
        if dy < 0 || dy >= ph {
            continue;
        }
        for mx in 0..m.w as i32 {
            let dx = ox + mx;
            if dx < 0 || dx >= pw || dx as f32 >= clip_r || (dx as f32) < clip_l {
                continue;
            }
            let cov = m.alpha[(my as u32 * m.w + mx as u32) as usize];
            if cov == 0 {
                continue;
            }
            let mut k = a * f32::from(cov);
            if overflow && fade > 0.0 {
                k *= ((clip_r - dx as f32) / fade).min(1.0);
            }
            if under && fade > 0.0 {
                k *= ((dx as f32 - clip_l) / fade).min(1.0);
            }
            let sa = k as u32;
            let i = 4 * (dy * pw + dx) as usize;
            for ch in 0..3 {
                data[i + ch] = ((col[ch] * sa + u32::from(data[i + ch]) * (255 - sa) + 127) / 255) as u8;
            }
            data[i + 3] = ((255 * sa + u32::from(data[i + 3]) * (255 - sa) + 127) / 255) as u8;
        }
    }
}

/// The canopy in a 24x24 box: dome, scallop, cords.
fn canopy(cords: bool) -> Option<Path> {
    let k = 0.5523 * 8.0;
    let mut p = PathBuilder::new();
    p.move_to(4.0, 12.5);
    p.cubic_to(4.0, 12.5 - k, 12.0 - k, 4.5, 12.0, 4.5);
    p.cubic_to(12.0 + k, 4.5, 20.0, 12.5 - k, 20.0, 12.5);
    p.quad_to(17.33, 10.6, 14.67, 12.5);
    p.quad_to(12.0, 10.6, 9.33, 12.5);
    p.quad_to(6.67, 10.6, 4.0, 12.5);
    p.close();
    if cords {
        p.move_to(4.0, 12.5);
        p.line_to(12.0, 20.2);
        p.move_to(20.0, 12.5);
        p.line_to(12.0, 20.2);
    }
    p.finish()
}

fn line(a: (f32, f32), b: (f32, f32)) -> Option<Path> {
    let mut p = PathBuilder::new();
    p.move_to(a.0, a.1);
    p.line_to(b.0, b.1);
    p.finish()
}

/// An arc as a polyline, clockwise from 12 o'clock, `frac` of a full turn.
fn arc(cx: f32, cy: f32, r: f32, frac: f32) -> Option<Path> {
    let n = (64.0 * frac.clamp(0.0, 1.0)).ceil().max(1.0) as usize;
    let mut p = PathBuilder::new();
    for i in 0..=n {
        let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * frac * i as f32 / n as f32;
        let (x, y) = (cx + r * a.cos(), cy + r * a.sin());
        if i == 0 {
            p.move_to(x, y);
        } else {
            p.line_to(x, y);
        }
    }
    p.finish()
}

/// A radial pool of `c`, strongest at the centre.
fn seat(px: &mut Pixmap, cx: f32, cy: f32, r: f32, c: Rgb, a: f32) {
    let stop = |pos, a: f32| {
        GradientStop::new(
            pos,
            Color::from_rgba(c[0], c[1], c[2], a.clamp(0.0, 1.0)).unwrap_or(Color::TRANSPARENT),
        )
    };
    let Some(shader) = RadialGradient::new(
        Point::from_xy(cx, cy),
        Point::from_xy(cx, cy),
        r,
        vec![stop(0.0, a), stop(0.55, a * 0.8), stop(1.0, 0.0)],
        SpreadMode::Pad,
        Transform::identity(),
    ) else {
        return;
    };
    let paint = Paint {
        shader,
        anti_alias: true,
        ..Paint::default()
    };
    if let Some(p) = PathBuilder::from_circle(cx, cy, r) {
        px.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
    }
}

/// Stop red: the same on every theme, a touch deeper on light ones.
fn stop_red(light: bool) -> Rgb {
    if light {
        [0.827, 0.188, 0.302]
    } else {
        [0.875, 0.251, 0.357]
    }
}

/// The end control: a solid red Stop while there is work to stop, Close otherwise.
fn end_control(px: &mut Pixmap, f: &Frame, a: f32) {
    let (s, d, t, c) = (f.scale, f.drawn, f.theme, f.content);
    if c.end == End::None || d.w <= 80.0 || a <= 0.003 {
        return;
    }
    let on = t.on_surface;
    let (ex, ey, r) = ((d.x + d.w - 20.0) * s, (d.y + H / 2.0) * s, 14.0 * s);
    let (pressed, hover) = (f.pressed == Some(Control::End), f.hover == Some(Control::End));
    if c.end == End::Stop {
        let red = stop_red(t.light);
        let (r, shade) = match (pressed, hover) {
            (true, _) => (r * 0.94, 0.14),
            (_, true) => (r * 1.04, 0.0),
            _ => (r, 0.0),
        };
        fill(
            px,
            PathBuilder::from_circle(ex, ey, r),
            mix(red, [0.0; 3], shade),
            a,
        );
        let g = 5.5 * s;
        fill(
            px,
            rounded(ex - g, ey - g, 2.0 * g, 2.0 * g, 2.5 * s),
            [1.0; 3],
            a,
        );
    } else {
        let bg = if pressed {
            0.22
        } else if hover {
            0.15
        } else {
            0.09
        };
        fill(px, PathBuilder::from_circle(ex, ey, r), on, bg * a);
        let g = 4.2 * s;
        let id = Transform::identity();
        stroke(
            px,
            line((ex - g, ey - g), (ex + g, ey + g)),
            on,
            0.8 * a,
            1.6 * s,
            id,
        );
        stroke(
            px,
            line((ex + g, ey - g), (ex - g, ey + g)),
            on,
            0.8 * a,
            1.6 * s,
            id,
        );
    }
}

impl Painter {
    /// Draw one frame of the pill. The pixmap is cleared first.
    pub fn paint(&mut self, px: &mut Pixmap, f: &Frame, fonts: &mut Fonts) {
        px.fill(Color::TRANSPARENT);
        let s = f.scale;
        let d = f.drawn;
        let t = f.theme;
        let (pw, ph) = (px.width(), px.height());

        // 1. The smoke field for this shape.
        let shape = Shape {
            w: d.w,
            h: d.h,
            radius: f.radius,
            mark: (H / 2.0, H / 2.0),
            shadow: if t.light { 0.12 } else { 0.22 },
            text: {
                let c = f.content;
                let end = if c.end == End::None { 0.0 } else { 36.0 };
                if c.expanded() {
                    (16.0, 8.0, d.w - 16.0, d.h - 12.0)
                } else {
                    (TEXT_X, 8.0, (d.w - end - 6.0).max(TEXT_X), H - 8.0)
                }
            },
        };
        // The contrast rule caps the smoke under light text bodies.
        let a_in = if t.light { 0.62 } else { 1.0 };
        self.field.render(&shape, &f.params, a_in, 0.26);

        // 2. Coverage of the body and of the lit rim.
        let fresh = |m: &mut Option<Mask>| {
            if m.as_ref().is_none_or(|m| m.width() != pw || m.height() != ph) {
                *m = Mask::new(pw, ph);
            }
            if let Some(m) = m {
                m.clear();
            }
        };
        fresh(&mut self.body);
        fresh(&mut self.rim);
        let (Some(body), Some(rim)) = (&mut self.body, &mut self.rim) else {
            return;
        };
        let (bx, by, bw, bh, br) = (d.x * s, d.y * s, d.w * s, d.h * s, f.radius * s);
        if let Some(p) = rounded(bx, by, bw, bh, br) {
            body.fill_path(&p, FillRule::Winding, true, Transform::identity());
        }
        let inset = 0.75 * s;
        let rim_path = rounded(
            bx + inset,
            by + inset,
            bw - 2.0 * inset,
            bh - 2.0 * inset,
            br - inset,
        );
        let rim_stroke = Stroke {
            width: 1.25 * s,
            ..Stroke::default()
        };
        if let Some(p) = rim_path.as_ref().and_then(|p| p.stroke(&rim_stroke, 1.0)) {
            rim.fill_path(&p, FillRule::Winding, true, Transform::identity());
        }

        // 3. Composite halo, body, smoke and rim in one pass over the pill's surroundings.
        let alpha = t.surface_alpha(f.blur);
        let base = [
            (t.surface[0] * alpha * 255.0) as u32,
            (t.surface[1] * alpha * 255.0) as u32,
            (t.surface[2] * alpha * 255.0) as u32,
            (alpha * 255.0) as u32,
        ];
        let hair_a = 0.17;
        let hair = [
            (t.on_surface[0] * hair_a * 255.0) as u32,
            (t.on_surface[1] * hair_a * 255.0) as u32,
            (t.on_surface[2] * hair_a * 255.0) as u32,
            (hair_a * 255.0) as u32,
        ];
        let x0 = (((d.x - MARGIN) * s).floor().max(0.0)) as u32;
        let x1 = (((d.x + d.w + MARGIN) * s).ceil() as u32).min(pw);
        let y0 = (((d.y - MARGIN) * s).floor().max(0.0)) as u32;
        let y1 = (((d.y + d.h + MARGIN + 6.0) * s).ceil() as u32).min(ph);
        let (body_m, rim_m) = (body.data(), rim.data());
        let field = &self.field;
        let data = px.data_mut();
        // Grid cell and fraction of every column, once per frame.
        self.cols.clear();
        self.cols
            .extend((x0..x1).map(|x| Field::axis((x as f32 + 0.5) / s - d.x, field.cols)));
        for y in y0..y1 {
            let (iy, fy) = Field::axis((y as f32 + 0.5) / s - d.y, field.rows);
            let row = iy * field.cols;
            let at = (y * pw + x0) as usize;
            let n = (x1 - x0) as usize;
            let (body_r, rim_r) = (&body_m[at..at + n], &rim_m[at..at + n]);
            let out_r = &mut data[4 * at..4 * (at + n)];
            for (((&(ix, fx), &cov), &rc), px4) in self
                .cols
                .iter()
                .zip(body_r)
                .zip(rim_r)
                .zip(out_r.as_chunks_mut::<4>().0.iter_mut())
            {
                let i = row + ix;
                let cov = u32::from(cov);
                let mut out = if cov == 0 {
                    field.at(&field.halo, i, fx, fy)
                } else {
                    let smoke = field.at(&field.inside, i, fx, fy);
                    let mut o = [0u32; 4];
                    for k in 0..4 {
                        o[k] = smoke[k] + base[k] * (255 - smoke[3]) / 255;
                    }
                    if cov < 255 {
                        let halo = field.at(&field.halo, i, fx, fy);
                        for k in 0..4 {
                            o[k] = (o[k] * cov + halo[k] * (255 - cov)) / 255;
                        }
                    }
                    o
                };
                let rc = u32::from(rc);
                if rc > 0 {
                    let lit = field.at(&field.rim, i, fx, fy);
                    let sa = (lit[3] + hair[3] * (255 - lit[3]) / 255) * rc / 255;
                    for k in 0..4 {
                        let src = (lit[k] + hair[k] * (255 - lit[3]) / 255) * rc / 255;
                        out[k] = src + out[k] * (255 - sa) / 255;
                    }
                }
                px4.copy_from_slice(&[
                    out[0].min(255) as u8,
                    out[1].min(255) as u8,
                    out[2].min(255) as u8,
                    out[3].min(255) as u8,
                ]);
            }
        }

        // 4. Top inner highlight: a white hairline on the upper half.
        if let Some(p) = &rim_path {
            let top = if t.light { 0.6 } else { 0.10 };
            let stops = vec![
                GradientStop::new(0.0, Color::from_rgba(1.0, 1.0, 1.0, top).unwrap_or(Color::WHITE)),
                GradientStop::new(
                    1.0,
                    Color::from_rgba(1.0, 1.0, 1.0, 0.0).unwrap_or(Color::TRANSPARENT),
                ),
            ];
            if let Some(shader) = LinearGradient::new(
                Point::from_xy(0.0, by),
                Point::from_xy(0.0, by + (H * s) / 2.0),
                stops,
                SpreadMode::Pad,
                Transform::identity(),
            ) {
                let paint = Paint {
                    shader,
                    anti_alias: true,
                    ..Paint::default()
                };
                let st = Stroke {
                    width: s,
                    ..Stroke::default()
                };
                px.stroke_path(p, &paint, &st, Transform::identity(), None);
            }
        }

        // 5. Content. New words replace the old at once, a quarter visible, and come up to full:
        // two texts are never drawn over each other.
        self.content(px, f, f.content, f.layout, f.content_in.0, f.content_in.1, fonts);

        // 6. The end control on its own layer: it never fades or moves while the words swap.
        let appearing = f.prev.is_none_or(|(c, ..)| c.end == End::None);
        let a = if appearing { f.content_in.0 } else { 1.0 };
        end_control(px, f, a);
    }

    #[allow(clippy::too_many_arguments)]
    fn content(
        &mut self,
        px: &mut Pixmap,
        f: &Frame,
        c: &Content,
        l: &Layout,
        a: f32,
        dy: f32,
        fonts: &mut Fonts,
    ) {
        if a <= 0.003 {
            return;
        }
        let (s, d, t) = (f.scale, f.drawn, f.theme);
        let on = t.on_surface;
        let (left, top, right) = (d.x * s, (d.y + dy) * s, (d.x + d.w) * s);
        let cy = top + H * s / 2.0;

        // The mark, on the Drift knot.
        let (mx, my) = (left + H * s / 2.0, cy);
        match c.glyph {
            Glyph::Ring => {
                let r = 11.0 * s;
                stroke(
                    px,
                    arc(mx, my, r, 1.0),
                    t.warn,
                    0.22 * a,
                    2.0 * s,
                    Transform::identity(),
                );
                stroke(
                    px,
                    arc(mx, my, r, f.ring.0),
                    t.warn,
                    a,
                    2.0 * s,
                    Transform::identity(),
                );
                let m = fonts.mask(&f.ring.1.to_string(), 11.0 * s, true, None, 1);
                blit(
                    px,
                    &m,
                    mx - m.w as f32 / 2.0,
                    my - m.h as f32 / 2.0,
                    on,
                    a,
                    f32::MAX,
                    0.0,
                );
            }
            glyph => {
                // A soft seat of the surface colour keeps the mark clear of the smoke.
                seat(px, mx, my, 13.0 * s, t.surface, 0.50 * a);
                let k = 0.875 * s;
                let breathe = if c.phase == crate::state::Phase::Working {
                    1.0 + 0.03 * (f.t * 2.6).sin()
                } else {
                    1.0
                };
                let ts = Transform::from_translate(-12.0, -12.0)
                    .post_scale(k * breathe, k * breathe)
                    .post_translate(mx, my);
                if let Some(p) = canopy(false) {
                    px.fill_path(&p, &paint(on, 0.16 * a), FillRule::Winding, ts, None);
                }
                stroke(px, canopy(glyph == Glyph::Canopy), on, a, 2.0 / 0.875, ts);
                match glyph {
                    Glyph::Canopy => {
                        stroke(px, line((12.0, 11.6), (12.0, 20.2)), on, 0.6 * a, 2.0, ts);
                        let r = 2.1 / 0.875 + 0.9 * f.level;
                        if let Some(p) = PathBuilder::from_circle(12.0, 20.6, r) {
                            px.fill_path(&p, &paint(on, a), FillRule::Winding, ts, None);
                        }
                    }
                    Glyph::Check => {
                        let mut p = PathBuilder::new();
                        p.move_to(8.2, 17.0);
                        p.line_to(11.0, 19.8);
                        p.line_to(16.2, 14.6);
                        stroke(px, p.finish(), t.ok, a, 2.0, ts);
                    }
                    Glyph::Bang => {
                        stroke(px, line((12.0, 14.4), (12.0, 18.0)), t.err, a, 2.0, ts);
                        if let Some(p) = PathBuilder::from_circle(12.0, 21.0, 1.2) {
                            px.fill_path(&p, &paint(t.err, a), FillRule::Winding, ts, None);
                        }
                    }
                    Glyph::Ring => {}
                }
            }
        }

        // The row: title, detail, meta.
        let end_block = if c.end == End::None { 0.0 } else { 36.0 };
        let meta_block = l.meta_block(c);
        let key_block = if c.keycap.is_empty() {
            0.0
        } else {
            l.key_w + crate::layout::KEY_GAP
        };
        let text_right = right - (meta_block + key_block + end_block + 6.0).max(14.0) * s;
        let mut x = left + TEXT_X * s;
        let room = (text_right - x).max(0.0);
        if !c.title.is_empty() && room > 4.0 {
            let title = fonts.mask(&c.title, TEXT_SIZE * s, c.bold_title(), None, 1);
            let detail = (!c.detail.is_empty())
                .then(|| fonts.mask(&format!(" · {}", c.detail), TEXT_SIZE * s, false, None, 1));
            // The headline comes first and whole. Words that do not fit scroll inside their
            // window, there and back; nothing is cut (see `layout::Row`).
            let fade = 14.0 * s;
            let ty = cy - title.h as f32 / 2.0;
            // The row of the layout these words were measured in; a pill still morphing to
            // its width only clips.
            let row = if (d.w - l.w).abs() < 1.0 { l.row } else { Row::Fits };
            match row {
                Row::Title { over } => {
                    let off = marquee(over, f.row_t) * s;
                    blit_window(px, &title, x - off, ty, on, a, (x, text_right), fade);
                }
                _ => {
                    blit(px, &title, x, ty, on, a, text_right, fade);
                    x += (title.w as f32).min(room);
                    let shown = row != Row::TitleOnly && text_right - x > 56.0 * s;
                    match (detail.filter(|_| shown), row) {
                        (Some(_), Row::Detail { over }) => {
                            // The " · " stays beside the headline; the request scrolls after it.
                            let sep = fonts.mask(" · ", TEXT_SIZE * s, false, None, 1);
                            let m = fonts.mask(&c.detail, TEXT_SIZE * s, false, None, 1);
                            let dy = cy - m.h as f32 / 2.0;
                            blit(
                                px,
                                &sep,
                                x,
                                cy - sep.h as f32 / 2.0,
                                on,
                                0.86 * a,
                                text_right,
                                fade,
                            );
                            let x = x + sep.w as f32;
                            let off = marquee(over, f.row_t) * s;
                            blit_window(px, &m, x - off, dy, on, 0.86 * a, (x, text_right), fade);
                        }
                        (Some(m), _) => {
                            blit(px, &m, x, cy - m.h as f32 / 2.0, on, 0.86 * a, text_right, fade);
                        }
                        (None, _) => {}
                    }
                }
            }
        }
        // The small print at the right is set for the full width: it comes in as an opening pill
        // gets there, never squeezed against the mark.
        let small_a = a * ((d.w / l.w.max(1.0) - 0.8) / 0.15).clamp(0.0, 1.0);
        if l.meta_w > 0.0 {
            let m = fonts.mask(&c.meta, META_SIZE * s, false, None, 1);
            let x = right - l.meta_right * s - m.w as f32;
            if x > left + TEXT_X * s {
                blit(
                    px,
                    &m,
                    x,
                    cy - m.h as f32 / 2.0,
                    on,
                    0.90 * small_a,
                    f32::MAX,
                    0.0,
                );
            }
        }

        // The key cap: the key that does what the end control does.
        if !c.keycap.is_empty() && d.w > 200.0 {
            let a = small_a;
            let (kw, kh) = (l.key_w * s, 18.0 * s);
            let kx = right - (end_block + 6.0) * s - kw;
            let ky = cy - kh / 2.0;
            if let Some(p) = rounded(kx, ky, kw, kh, 5.0 * s) {
                px.fill_path(
                    &p,
                    &paint(on, 0.08 * a),
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
                stroke(px, Some(p), on, 0.30 * a, s, Transform::identity());
                // A heavier bottom edge reads as a key.
                stroke(
                    px,
                    line((kx + 4.0 * s, ky + kh), (kx + kw - 4.0 * s, ky + kh)),
                    on,
                    0.30 * a,
                    s,
                    Transform::identity(),
                );
            }
            let m = fonts.mask(&c.keycap, crate::layout::KEY_SIZE * s, false, None, 1);
            blit(
                px,
                &m,
                kx + (kw - m.w as f32) / 2.0,
                cy - m.h as f32 / 2.0,
                on,
                0.92 * a,
                f32::MAX,
                0.0,
            );
        }
        // The microphone is live: a small dot at the mark's lower right.
        if c.live_dot {
            let (dx, dy) = (mx + 8.5 * s, my + 8.5 * s);
            if let Some(p) = PathBuilder::from_circle(dx, dy, 4.5 * s) {
                px.fill_path(
                    &p,
                    &paint(t.surface, a),
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
            if let Some(p) = PathBuilder::from_circle(dx, dy, 3.0 * s) {
                px.fill_path(
                    &p,
                    &paint(t.ok, a),
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        }

        // Expanded: body text (in a well for approvals), hint and buttons.
        // The words you said on two or three lines: they are the row, not a body under a header.
        let said = c.card && c.phase == crate::state::Phase::Heard;
        if c.expanded() && (said || d.h > H + 16.0) {
            // Fade the body in as the pill opens.
            let open = if said {
                // The lines are set for the full width: they come in as the pill reaches it.
                ((d.w / l.w.max(1.0) - 0.8) / 0.2).clamp(0.0, 1.0)
            } else {
                ((d.h - H) / (l.h - H).max(1.0)).clamp(0.0, 1.0)
            };
            // Nothing is drawn outside the card while it grows or shrinks: a part comes in once
            // the card's edges are past it.
            let side = if said {
                1.0
            } else {
                ((16.0 - (l.w - d.w)) / 8.0).clamp(0.0, 1.0)
            };
            let a = a * open * open * side;
            let inside = |bottom: f32| {
                if said {
                    1.0
                } else {
                    ((d.h - bottom) / 4.0).clamp(0.0, 1.0)
                }
            };
            if c.body_in_well {
                let w = l.well;
                fill(
                    px,
                    rounded(left + w.x * s, top + w.y * s, (d.w - 32.0) * s, w.h * s, 8.0 * s),
                    on,
                    0.07 * a * inside(w.y + w.h),
                );
            }
            let m = fonts.mask(&c.body, TEXT_SIZE * s, false, Some(l.body.w * s), c.body_lines());
            let body_a = if c.body_in_well || said || t.light {
                a
            } else {
                0.92 * a
            } * inside(l.body.y + l.body.h);
            let (bx, by) = (left + l.body.x * s, top + l.body.y * s);
            if l.clipped {
                // The action goes on past the card: the last line ends with "…", so the cut shows.
                let dots = fonts.mask("…", TEXT_SIZE * s, false, None, 1);
                let line_h = m.h / c.body_lines().max(1) as u32;
                let cut_x = (l.body.w * s - 1.6 * dots.w as f32).max(0.0);
                let mut cut = (*m).clone();
                for y in cut.h.saturating_sub(line_h)..cut.h {
                    for x in (cut_x as u32).min(cut.w)..cut.w {
                        cut.alpha[(y * cut.w + x) as usize] = 0;
                    }
                }
                blit(px, &cut, bx, by, on, body_a, f32::MAX, 0.0);
                let dy = by + (m.h - line_h) as f32 + (line_h as f32 - dots.h as f32) / 2.0;
                blit(
                    px,
                    &dots,
                    bx + cut_x + 0.3 * dots.w as f32,
                    dy,
                    on,
                    body_a,
                    f32::MAX,
                    0.0,
                );
            } else {
                blit(px, &m, bx, by, on, body_a, f32::MAX, 0.0);
            }
            let button = |px: &mut Pixmap,
                          fonts: &mut Fonts,
                          (from_right, y, w): (f32, f32, f32),
                          label: &str,
                          k: Control| {
                let a = a * inside(y + BUTTON_H);
                let (x, y, w, h) = (right - from_right * s, top + y * s, w * s, BUTTON_H * s);
                let primary = k == Control::Primary;
                let off = primary && c.primary_off;
                let (bg, bg_a, fg) = match (primary, f.pressed == Some(k), f.hover == Some(k)) {
                    (true, ..) if off => (on, 0.07, on),
                    (true, true, _) => (on, 0.80, t.surface),
                    (true, _, true) => (on, 0.92, t.surface),
                    (true, ..) => (on, 1.0, t.surface),
                    (false, true, _) => (on, 0.22, on),
                    (false, _, true) => (on, 0.15, on),
                    (false, ..) => (on, 0.09, on),
                };
                // Not live in the first half second: a click meant for the app must not answer.
                let wait = if c.settling { 0.55 } else { 1.0 };
                fill(px, rounded(x, y, w, h, h / 2.0), bg, wait * bg_a * a);
                let m = fonts.mask(label, TEXT_SIZE * s, true, None, 1);
                blit(
                    px,
                    &m,
                    x + (w - m.w as f32) / 2.0,
                    y + (h - m.h as f32) / 2.0,
                    fg,
                    if off { 0.5 * a } else { wait * a },
                    f32::MAX,
                    0.0,
                );
            };
            if c.phase.expanded() {
                button(px, fonts, l.primary, &c.primary, Control::Primary);
                button(px, fonts, l.secondary, &c.secondary, Control::Secondary);
            }
            for (n, text) in c.hint.lines().enumerate() {
                let m = fonts.mask(text, META_SIZE * s, false, None, 1);
                let y = top + (l.hint_y + (n as f32 + 0.5) * crate::layout::HINT_LINE) * s;
                let a = a * inside(l.hint_y + (n as f32 + 1.0) * crate::layout::HINT_LINE);
                blit(
                    px,
                    &m,
                    (left + right) / 2.0 - m.w as f32 / 2.0,
                    y - m.h as f32 / 2.0,
                    on,
                    0.90 * a,
                    f32::MAX,
                    0.0,
                );
            }
        }

        // The note under the pill ("Esc stops").
        if !c.below.is_empty() {
            let m = fonts.mask(&c.below, META_SIZE * s, false, None, 1);
            let (w, h) = (m.w as f32 + 20.0 * s, 22.0 * s);
            let (x, y) = ((d.x + d.w / 2.0) * s - w / 2.0, (d.y + d.h + 8.0) * s);
            fill(px, rounded(x, y, w, h, h / 2.0), t.surface, 0.86 * a);
            blit(
                px,
                &m,
                x + 10.0 * s,
                y + (h - m.h as f32) / 2.0,
                on,
                0.72 * a,
                f32::MAX,
                0.0,
            );
        }
    }
}

/// Copy a premultiplied RGBA pixmap into a `wl_shm` ARGB8888 buffer, scaled by `opacity`.
pub fn to_argb(src: &[u8], dst: &mut [u8], opacity: f32) {
    let k = (opacity.clamp(0.0, 1.0) * 256.0) as u32;
    if k >= 256 {
        for (d, s) in dst
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(src.as_chunks::<4>().0.iter())
        {
            d.copy_from_slice(&[s[2], s[1], s[0], s[3]]);
        }
    } else {
        for (d, s) in dst
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(src.as_chunks::<4>().0.iter())
        {
            let q = |v: u8| ((u32::from(v) * k) >> 8) as u8;
            d.copy_from_slice(&[q(s[2]), q(s[1]), q(s[0]), q(s[3])]);
        }
    }
}

/// A plain fill, for marks and tests.
pub fn fill_rect(px: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, c: Rgb, a: f32) {
    if let Some(r) = SkRect::from_xywh(x, y, w, h) {
        px.fill_rect(r, &paint(c, a), Transform::identity(), None);
    }
}
