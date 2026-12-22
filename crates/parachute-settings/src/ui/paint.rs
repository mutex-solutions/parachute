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
pub fn brand(ctx: &Rc<Ctx>) -> gtk::Widget {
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
    row.upcast()
}

/// The Look page's swatch: the smoke at full strength with a pill outline on it.
pub fn preview(ctx: &Rc<Ctx>) -> gtk::Widget {
    let overlay = gtk::Overlay::new();
    overlay.add_css_class("hero");
    overlay.set_overflow(gtk::Overflow::Hidden);
    overlay.set_child(Some(&smoke_area(ctx, 132, 0.8)));
    let pill = gtk::DrawingArea::builder()
        .content_width(240)
        .content_height(44)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .build();
    ctx.paints(&pill);
    let weak = Rc::downgrade(ctx);
    pill.set_draw_func(move |_, cr, w, h| {
        let Some(ctx) = weak.upgrade() else { return };
        let theme = ctx.theme.borrow();
        let (w, h) = (f64::from(w), f64::from(h));
        let r = h / 2.0 - 1.0;
        cr.new_path();
        cr.arc(
            w - r - 1.0,
            h / 2.0,
            r,
            -std::f64::consts::FRAC_PI_2,
            std::f64::consts::FRAC_PI_2,
        );
        cr.arc(
            r + 1.0,
            h / 2.0,
            r,
            std::f64::consts::FRAC_PI_2,
            3.0 * std::f64::consts::FRAC_PI_2,
        );
        cr.close_path();
        let (br, bg, bb) = rgb(theme.background);
        cr.set_source_rgba(br, bg, bb, if theme.dark { 0.72 } else { 0.78 });
        let _ = cr.fill_preserve();
        let (fr, fg, fb) = rgb(theme.foreground);
        cr.set_source_rgba(fr, fg, fb, 0.16);
        cr.set_line_width(1.0);
        let _ = cr.stroke();
        mark(cr, h / 2.0 + 2.0, h / 2.0 - 1.0, h * 0.5, theme.foreground);
        cr.set_source_rgba(fr, fg, fb, 0.92);
        cr.select_font_face(
            theme.font.as_deref().unwrap_or("sans-serif"),
            cairo::FontSlant::Normal,
            cairo::FontWeight::Normal,
        );
        cr.set_font_size(13.0);
        cr.move_to(h + 4.0, h / 2.0 + 4.5);
        let _ = cr.show_text("Listening");
    });
    overlay.add_overlay(&pill);
    overlay.upcast()
}
