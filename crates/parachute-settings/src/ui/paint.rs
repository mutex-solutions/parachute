//! What is drawn by hand: Parachute's mark (a canopy, two cords, a payload dot) and the
//! smoky gradient in the theme's colours.
//!
//! The smoke here is a cheap cousin of the pill's: a few big soft blobs of the theme's
//! smoke colours drifting on slow loops. It runs at the frame clock only while its widget
//! is on screen, and stands still with reduce-motion.

use super::Ctx;
use adw::prelude::*;
use gtk::cairo;
use parachute_config::theme::Rgb;
use std::rc::Rc;

fn rgb(c: Rgb) -> (f64, f64, f64) {
    (
        f64::from(c.0) / 255.0,
        f64::from(c.1) / 255.0,
        f64::from(c.2) / 255.0,
    )
}

/// Draw the mark centred at (cx, cy), `size` across: the canopy of LAB/design/tokens.md §7
/// (24x24 viewBox, stroke 1.75, round caps).
pub fn mark(cr: &cairo::Context, cx: f64, cy: f64, size: f64, ink: Rgb) {
    let (r, g, b) = rgb(ink);
    let k = size / 24.0;
    let pt = |x: f64, y: f64| (cx + (x - 12.0) * k, cy + (y - 12.5) * k);
    cr.set_source_rgb(r, g, b);
    cr.set_line_width(1.75 * k);
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_join(cairo::LineJoin::Round);
    // Dome: a half circle opening down.
    let (ox, oy) = pt(12.0, 12.5);
    cr.new_path();
    cr.arc(ox, oy, 8.0 * k, std::f64::consts::PI, 0.0);
    let _ = cr.stroke();
    // Scalloped hem: three quadratic curves, drawn as cubics.
    let (mut x0, y0) = (4.0, 12.5);
    let (sx, sy) = pt(x0, y0);
    cr.move_to(sx, sy);
    for _ in 0..3 {
        let (qx, qy, x1) = (x0 + 2.667, 10.6, x0 + 5.333);
        let (c1x, c1y) = pt(x0 + 2.0 / 3.0 * (qx - x0), y0 + 2.0 / 3.0 * (qy - y0));
        let (c2x, c2y) = pt(x1 + 2.0 / 3.0 * (qx - x1), y0 + 2.0 / 3.0 * (qy - y0));
        let (ex, ey) = pt(x1, y0);
        cr.curve_to(c1x, c1y, c2x, c2y, ex, ey);
        x0 = x1;
    }
    let _ = cr.stroke();
    // Cords.
    let (px, py) = pt(12.0, 20.2);
    for x in [4.0, 20.0] {
        let (ax, ay) = pt(x, 12.5);
        cr.move_to(ax, ay);
        cr.line_to(px, py);
    }
    let _ = cr.stroke();
    cr.set_source_rgba(r, g, b, 0.6);
    let (ax, ay) = pt(12.0, 11.6);
    cr.move_to(ax, ay);
    cr.line_to(px, py);
    let _ = cr.stroke();
    // Payload.
    cr.set_source_rgb(r, g, b);
    let (dx, dy) = pt(12.0, 20.6);
    cr.arc(dx, dy, 1.5 * k, 0.0, std::f64::consts::TAU);
    let _ = cr.fill();
}

/// Paint the smoke over the whole `w` x `h` area at time `t` seconds.
fn smoke(cr: &cairo::Context, w: f64, h: f64, t: f64, ctx: &Ctx, strength: f64) {
    let theme = ctx.theme.borrow();
    let (r, g, b) = rgb(theme.background);
    cr.set_source_rgb(r, g, b);
    let _ = cr.paint();
    let [a, m, c, warm] = smoke_colours(&theme);
    let blobs = [
        (a, 0.0, 0.13, 0.9),
        (m, 1.7, 0.09, 0.75),
        (c, 3.1, 0.11, 0.7),
        (warm, 4.6, 0.07, 0.45),
    ];
    let light = if theme.dark { 1.0 } else { 0.8 };
    for (i, (colour, phase, speed, weight)) in blobs.iter().enumerate() {
        let k = i as f64;
        let x = w * (0.5 + 0.42 * (t * speed + phase).sin() * (0.6 + 0.4 * (t * 0.05 + k).cos()));
        let y = h * (0.5 + 0.38 * (t * speed * 1.3 + phase * 1.9).cos());
        let radius = w.max(h) * (0.42 + 0.08 * (t * 0.21 + k * 2.0).sin());
        let (r, g, b) = rgb(*colour);
        let grad = cairo::RadialGradient::new(x, y, 0.0, x, y, radius);
        let alpha = strength * weight * light;
        grad.add_color_stop_rgba(0.0, r, g, b, alpha);
        grad.add_color_stop_rgba(0.45, r, g, b, alpha * 0.42);
        grad.add_color_stop_rgba(1.0, r, g, b, 0.0);
        let _ = cr.set_source(&grad);
        let _ = cr.paint();
    }
}

/// The four smoke colours of tokens.md §1.1: accent, magenta, cyan and a warm spark. A
/// colour too close to an earlier one is swapped for the next spare theme colour.
fn smoke_colours(t: &parachute_config::Theme) -> [Rgb; 4] {
    let near = |a: Rgb, b: Rgb| {
        let d = |x: u8, y: u8| (i16::from(x) - i16::from(y)).unsigned_abs();
        d(a.0, b.0).max(d(a.1, b.1)).max(d(a.2, b.2)) < 24
    };
    let warm = t.yellow.mix(t.red, 0.45);
    let mut spare = [t.blue, t.green, t.yellow, t.red].into_iter();
    let mut out: Vec<Rgb> = Vec::new();
    for mut c in [t.accent, t.magenta, t.cyan, warm] {
        while out.iter().any(|o| near(*o, c)) {
            match spare.next() {
                Some(s) => c = s,
                None => break,
            }
        }
        out.push(c);
    }
    [out[0], out[1], out[2], out[3]]
}

/// A widget filled with drifting smoke, `height` tall.
pub fn smoke_area(ctx: &Rc<Ctx>, height: i32, strength: f64) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder()
        .content_height(height)
        .hexpand(true)
        .build();
    ctx.paints(&area);
    let weak = Rc::downgrade(ctx);
    area.set_draw_func(move |area, cr, w, h| {
        let Some(ctx) = weak.upgrade() else { return };
        // Still with reduce-motion: one pleasing frame.
        let t = if ctx.reduce_motion() {
            7.0
        } else {
            area.frame_clock()
                .map_or(7.0, |c| c.frame_time() as f64 / 1_000_000.0)
        };
        smoke(cr, f64::from(w), f64::from(h), t, &ctx, strength);
    });
    // Redraw each frame while mapped; the frame clock stops by itself when hidden.
    let weak = Rc::downgrade(ctx);
    area.add_tick_callback(move |area, _| {
        if weak.upgrade().is_some_and(|c| !c.reduce_motion()) && area.is_mapped() {
            area.queue_draw();
        }
        gtk::glib::ControlFlow::Continue
    });
    area
}

/// The top of the sidebar: the mark and the name.
pub fn brand(ctx: &Rc<Ctx>) -> (gtk::Widget, gtk::Widget) {
    let row = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(10)
        .margin_start(20)
        .margin_top(28)
        .margin_bottom(22)
        .build();
    let icon = gtk::DrawingArea::builder()
        .content_width(24)
        .content_height(24)
        .valign(gtk::Align::Center)
        .build();
    ctx.paints(&icon);
    let weak = Rc::downgrade(ctx);
    icon.set_draw_func(move |_, cr, w, h| {
        let Some(ctx) = weak.upgrade() else { return };
        let ink = crate::css::accent_text(&ctx.theme.borrow());
        mark(
            cr,
            f64::from(w) / 2.0,
            f64::from(h) / 2.0 - 1.0,
            f64::from(w.min(h)),
            ink,
        );
    });
    row.append(&icon);
    let title = gtk::Label::builder().label("Parachute").xalign(0.0).build();
    title.add_css_class("brand-title");
    row.append(&title);
    (row.upcast(), title.upcast())
}

/// What the preview shows, in turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Listening,
    Working,
    Done,
}

/// The preview's loop: 4 s listening, 4 s working, 2 s done. Returns the phase at `t`
/// seconds and how strong the screen glow is (0 to 1: it fades in and out over half a
/// second and breathes while working).
pub fn phase_at(t: f64) -> (Phase, f64) {
    let t = t.rem_euclid(10.0);
    if t < 4.0 {
        (Phase::Listening, 0.0)
    } else if t < 8.0 {
        // Sweeps in over 700 ms, leaves in half a second.
        let edge = ((t - 4.0) / 0.7).min((8.0 - t) / 0.5).clamp(0.0, 1.0);
        let breath = 0.85 + 0.15 * ((t - 4.0) * 2.4).sin();
        (Phase::Working, edge * breath)
    } else {
        (Phase::Done, 0.0)
    }
}

/// The time the preview is at: the frame clock, or a still listening pill with
/// reduce-motion.
fn preview_time(area: &gtk::DrawingArea, ctx: &Ctx) -> f64 {
    if ctx.reduce_motion() {
        return 1.0;
    }
    area.frame_clock()
        .map_or(1.0, |c| c.frame_time() as f64 / 1_000_000.0)
}

/// The glow around the screen while Parachute works, drawn inside the preview: one soft
/// band along the four sides. Its colours run along a slanted gradient
/// that drifts with `t`, and it reaches further in where the gradient is strong.
fn screen_glow(cr: &cairo::Context, w: f64, h: f64, ctx: &Ctx, strength: f64, t: f64) {
    if strength <= 0.0 {
        return;
    }
    let theme = ctx.theme.borrow();
    let colours = smoke_colours(&theme);
    let peak = strength * if theme.dark { 0.85 } else { 0.7 };
    // The colours, twice, along a line longer than the preview; the line slides slowly.
    let span = w + h;
    let shift = (t * 0.06).rem_euclid(1.0) * span;
    let grad = |alpha: f64| {
        let g = cairo::LinearGradient::new(-shift, 0.0, 2.0 * span - shift, span * 0.5);
        for i in 0..=8 {
            let (r, gr, b) = rgb(colours[i % 4]);
            // Every other stop is fainter: the rim's reach varies along each side.
            let a = if i % 2 == 0 { alpha } else { alpha * 0.55 };
            g.add_color_stop_rgba(i as f64 / 8.0, r, gr, b, a);
        }
        g
    };
    // One smooth falloff from each side, mitred at the corners: no rings, and the same
    // soft fade on all four sides.
    let reach = 26.0_f64.min(w / 3.0).min(h / 3.0);
    // (the side's two outer corners, the two inner corners of its trapezoid, where the fade ends)
    let sides = [
        (
            [(0.0, 0.0), (w, 0.0)],
            [(w - reach, reach), (reach, reach)],
            (0.0, reach),
        ),
        (
            [(w, 0.0), (w, h)],
            [(w - reach, h - reach), (w - reach, reach)],
            (w - reach, 0.0),
        ),
        (
            [(w, h), (0.0, h)],
            [(reach, h - reach), (w - reach, h - reach)],
            (0.0, h - reach),
        ),
        (
            [(0.0, h), (0.0, 0.0)],
            [(reach, reach), (reach, h - reach)],
            (reach, 0.0),
        ),
    ];
    for (outer, inner, end) in sides {
        let _ = cr.save();
        cr.new_path();
        cr.move_to(outer[0].0, outer[0].1);
        cr.line_to(outer[1].0, outer[1].1);
        cr.line_to(inner[0].0, inner[0].1);
        cr.line_to(inner[1].0, inner[1].1);
        cr.close_path();
        cr.clip();
        // The fade runs straight in from the side.
        let (x0, y0) = if outer[0].1 == outer[1].1 {
            (0.0, outer[0].1)
        } else {
            (outer[0].0, 0.0)
        };
        let fade = cairo::LinearGradient::new(x0, y0, end.0, end.1);
        for i in 0..=8 {
            let k = f64::from(i) / 8.0;
            fade.add_color_stop_rgba(k, 0.0, 0.0, 0.0, (1.0 - k) * (1.0 - k));
        }
        let _ = cr.set_source(grad(peak));
        let _ = cr.mask(&fade);
        let _ = cr.restore();
    }
}

/// The pill as it looks on screen: a dark surface with the theme's smoke trailing from the
/// canopy, the canopy with its mic-live dot, the word, and the Close button.
fn pill(cr: &cairo::Context, w: f64, h: f64, ctx: &Ctx, phase: Phase, t: f64) {
    use std::f64::consts::{FRAC_PI_2, TAU};
    let theme = ctx.theme.borrow();
    let square = ctx.cfg.borrow().effective("look.shape").0 == "theme";
    let r = if square { 3.0 } else { h / 2.0 - 1.0 };
    let outline = |cr: &cairo::Context| {
        cr.new_path();
        cr.arc(w - r - 1.0, r + 1.0, r, -FRAC_PI_2, 0.0);
        cr.arc(w - r - 1.0, h - r - 1.0, r, 0.0, FRAC_PI_2);
        cr.arc(r + 1.0, h - r - 1.0, r, FRAC_PI_2, 2.0 * FRAC_PI_2);
        cr.arc(r + 1.0, r + 1.0, r, 2.0 * FRAC_PI_2, 3.0 * FRAC_PI_2);
        cr.close_path();
    };
    // The surface: the theme's background pushed towards black (towards white on a light
    // theme), as the pill does.
    let (surface, ink) = if theme.dark {
        (theme.background.mix(Rgb(0, 0, 0), 0.35), Rgb(0xe6, 0xe6, 0xf0))
    } else {
        // Light glass with dark text.
        (theme.background.mix(Rgb(255, 255, 255), 0.6), theme.foreground)
    };
    let _ = cr.save();
    outline(cr);
    cr.clip();
    let (sr, sg, sb) = rgb(surface);
    cr.set_source_rgb(sr, sg, sb);
    let _ = cr.paint();
    // Smoke trails 80 units from the canopy and thins out under the text; the Close end
    // stays plain.
    let colours = smoke_colours(&theme);
    let glow = if theme.dark { 1.0 } else { 0.6 };
    // One fold of it travels along the tail, slowly, and tapers away from the canopy.
    let travel = 0.5 + 0.5 * (t * 0.7).sin();
    let fold_x = h * 0.9 + travel * 80.0;
    let fold_y = h * (0.5 + 0.55 * (t * 0.45).cos());
    let spots = [
        (colours[0], 0.0, h * 0.5, 80.0, 0.9 * glow),
        (colours[1], fold_x, fold_y, 46.0, (0.6 - 0.3 * travel) * glow),
        (colours[3], h * 0.4, h * 1.2, 40.0, 0.35 * glow),
    ];
    for (colour, x, y, radius, alpha) in spots {
        let (cr_, cg, cb) = rgb(colour);
        let grad = cairo::RadialGradient::new(x, y, 0.0, x, y, radius);
        grad.add_color_stop_rgba(0.0, cr_, cg, cb, alpha);
        grad.add_color_stop_rgba(0.5, cr_, cg, cb, alpha * 0.3);
        grad.add_color_stop_rgba(1.0, cr_, cg, cb, 0.0);
        let _ = cr.set_source(&grad);
        let _ = cr.paint();
    }
    let _ = cr.restore();
    let (ir, ig, ib) = rgb(ink);
    outline(cr);
    cr.set_source_rgba(ir, ig, ib, 0.18);
    cr.set_line_width(1.0);
    let _ = cr.stroke();
    // Canopy, 21 across, on a seat of the surface; the dome is filled 16 %.
    let (cx, cy) = (h / 2.0 + 4.0, h / 2.0);
    cr.arc(cx, cy, 15.0, 0.0, TAU);
    cr.set_source_rgba(sr, sg, sb, 0.58);
    let _ = cr.fill();
    let k = 21.0 / 24.0;
    cr.new_path();
    cr.arc(cx, cy - 1.0, 8.0 * k, 2.0 * FRAC_PI_2, 0.0);
    cr.close_path();
    cr.set_source_rgba(ir, ig, ib, 0.16);
    let _ = cr.fill();
    mark(cr, cx, cy - 1.0, 21.0, ink);
    // Mic-live dot, at the canopy's bottom right, while it listens.
    let (gr, gg, gb) = rgb(theme.green);
    if phase == Phase::Listening {
        cr.arc(cx + 9.0, cy + 8.0, 3.0, 0.0, TAU);
        cr.set_source_rgb(gr, gg, gb);
        let _ = cr.fill();
    }
    let word = match phase {
        Phase::Listening => "Listening",
        Phase::Working => "Working",
        Phase::Done => "Done",
    };
    // The word.
    cr.set_source_rgba(ir, ig, ib, 0.96);
    cr.select_font_face(
        theme.font.as_deref().unwrap_or("sans-serif"),
        cairo::FontSlant::Normal,
        cairo::FontWeight::Bold,
    );
    cr.set_font_size(13.0);
    cr.move_to(h + 12.0, h / 2.0 + 4.5);
    let _ = cr.show_text(word);
    if phase == Phase::Done {
        // A quiet check after the word.
        let (x, y) = cr.current_point().unwrap_or((h + 50.0, h / 2.0));
        cr.new_path();
        cr.set_source_rgb(gr, gg, gb);
        cr.set_line_width(1.8);
        cr.set_line_cap(cairo::LineCap::Round);
        cr.move_to(x + 8.0, y - 5.0);
        cr.line_to(x + 11.5, y - 1.5);
        cr.line_to(x + 17.5, y - 8.5);
        let _ = cr.stroke();
    }
    let (bx, by) = (w - h / 2.0 - 2.0, h / 2.0);
    if phase == Phase::Working {
        // While it works the end control is Stop (a red square in a circle), with the Esc
        // key cap beside it.
        let (rr, rg, rb) = rgb(theme.red);
        cr.new_path();
        cr.arc(bx, by, 14.0, 0.0, TAU);
        cr.set_source_rgba(rr, rg, rb, 0.22);
        let _ = cr.fill();
        cr.rectangle(bx - 4.5, by - 4.5, 9.0, 9.0);
        cr.set_source_rgb(rr, rg, rb);
        let _ = cr.fill();
        let (kw, kh) = (30.0, 18.0);
        let (kx, ky) = (bx - 14.0 - 8.0 - kw, by - kh / 2.0);
        cr.rectangle(kx + 0.5, ky + 0.5, kw - 1.0, kh - 1.0);
        cr.set_source_rgba(ir, ig, ib, 0.4);
        cr.set_line_width(1.0);
        let _ = cr.stroke();
        cr.select_font_face(
            theme.font.as_deref().unwrap_or("sans-serif"),
            cairo::FontSlant::Normal,
            cairo::FontWeight::Normal,
        );
        cr.set_font_size(10.5);
        cr.set_source_rgba(ir, ig, ib, 0.85);
        cr.move_to(kx + 5.5, by + 3.8);
        let _ = cr.show_text("Esc");
        return;
    }
    // Close.
    cr.new_path();
    cr.arc(bx, by, 11.0, 0.0, TAU);
    cr.set_source_rgba(ir, ig, ib, 0.14);
    let _ = cr.fill();
    cr.set_source_rgba(ir, ig, ib, 0.9);
    cr.set_line_width(1.6);
    cr.set_line_cap(cairo::LineCap::Round);
    for (dx, dy) in [(1.0, 1.0), (1.0, -1.0)] {
        cr.move_to(bx - 3.6 * dx, by - 3.6 * dy);
        cr.line_to(bx + 3.6 * dx, by + 3.6 * dy);
    }
    let _ = cr.stroke();
}

/// The desktop's wallpaper, when Omarchy has one.
fn wallpaper() -> Option<std::path::PathBuf> {
    let file = parachute_config::theme::current_dir()?.join("background");
    file.exists().then_some(file)
}

/// The Look page's preview: the pill as it looks on screen, over the current wallpaper
/// (over the theme's smoke when there is no wallpaper). It loops through listening, working
/// (with the glow around the screen) and done; with reduce-motion it stands still.
pub fn preview(ctx: &Rc<Ctx>) -> gtk::Widget {
    let overlay = gtk::Overlay::new();
    overlay.add_css_class("hero");
    overlay.set_overflow(gtk::Overflow::Hidden);
    overlay.set_child(Some(&smoke_area(ctx, 132, 0.8)));
    let picture = gtk::Picture::builder()
        .content_fit(gtk::ContentFit::Cover)
        .can_shrink(true)
        .build();
    overlay.add_overlay(&picture);
    {
        let picture = picture.clone();
        ctx.on_theme(move |_| match wallpaper() {
            Some(file) => {
                picture.set_filename(Some(&file));
                picture.set_visible(true);
            }
            None => picture.set_visible(false),
        });
    }
    let area = gtk::DrawingArea::builder()
        .content_width(236)
        .content_height(42)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .build();
    let glow = gtk::DrawingArea::builder().can_target(false).build();
    for a in [&glow, &area] {
        ctx.paints(a);
        let weak = Rc::downgrade(ctx);
        a.add_tick_callback(move |a, _| {
            if weak.upgrade().is_some_and(|c| !c.reduce_motion()) && a.is_mapped() {
                a.queue_draw();
            }
            gtk::glib::ControlFlow::Continue
        });
    }
    let weak = Rc::downgrade(ctx);
    glow.set_draw_func(move |a, cr, w, h| {
        if let Some(ctx) = weak.upgrade() {
            let t = preview_time(a, &ctx);
            screen_glow(cr, f64::from(w), f64::from(h), &ctx, phase_at(t).1, t);
        }
    });
    let weak = Rc::downgrade(ctx);
    area.set_draw_func(move |a, cr, w, h| {
        if let Some(ctx) = weak.upgrade() {
            let t = preview_time(a, &ctx);
            pill(cr, f64::from(w), f64::from(h), &ctx, phase_at(t).0, t);
        }
    });
    overlay.add_overlay(&glow);
    overlay.add_overlay(&area);
    overlay.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preview_loops_through_three_phases() {
        assert_eq!(phase_at(1.0), (Phase::Listening, 0.0));
        let (phase, glow) = phase_at(6.0);
        assert_eq!(phase, Phase::Working);
        assert!(glow > 0.6 && glow <= 1.0);
        // The glow starts and ends at nothing.
        assert!(phase_at(4.01).1 < 0.05 && phase_at(7.99).1 < 0.05 && phase_at(4.7).1 > 0.8);
        assert_eq!(phase_at(9.0), (Phase::Done, 0.0));
        assert_eq!(phase_at(11.0).0, Phase::Listening);
    }
}
