//! Times the per-frame work of the overlay: `cargo run --release -p parachute-overlay --example bench`.
use parachute_core::ui_event::UiEvent;
use parachute_overlay::aura::{AuraAnim, Edge, render_strip};
use parachute_overlay::layout::{SURFACE_H, SURFACE_W};
use parachute_overlay::paint::to_argb;
use parachute_overlay::scene::Scene;
use parachute_overlay::state::Aura;
use parachute_overlay::theme::Theme;
use std::time::Instant;
use tiny_skia::Pixmap;

fn main() {
    let scale = 1.6f32;
    let theme = Theme::dusk(false);
    let (w, h) = ((SURFACE_W * scale) as u32, (SURFACE_H * scale) as u32);
    let mut scene = Scene::new(theme.clone(), true);
    let Some(mut px) = Pixmap::new(w, h) else { return };
    scene.model.apply(&UiEvent::Open, 0.0);
    scene.model.apply(
        &UiEvent::Working {
            task: "Empty the trash and open Documents".into(),
        },
        0.1,
    );
    let mut out = vec![0u8; (w * h * 4) as usize];
    let n = 300;
    let (mut up, mut paint, mut conv) = (0.0, 0.0, 0.0);
    for i in 0..n {
        let t = 3.0 + f64::from(i) / 60.0;
        let a = Instant::now();
        scene.model.tick(t, false);
        scene.update(t, scale);
        let b = Instant::now();
        scene.paint(&mut px, t, scale);
        let c = Instant::now();
        to_argb(px.data(), &mut out, 1.0);
        up += (b - a).as_secs_f64();
        paint += (c - b).as_secs_f64();
        conv += c.elapsed().as_secs_f64();
    }
    let ms = |v: f64| v * 1000.0 / f64::from(n);
    println!(
        "pill {w}x{h}: update {:.3} ms, paint {:.3} ms, convert {:.3} ms",
        ms(up),
        ms(paint),
        ms(conv)
    );

    let mut aura = AuraAnim::default();
    let mut t = 0.0;
    while t < 2.0 {
        aura.step(Aura::Work, false, &theme, t);
        t += 1.0 / 30.0;
    }
    let (ow, oh) = (1600u32, 1000u32);
    let a = Instant::now();
    for i in 0..n {
        let frame = aura.frame(&theme, 2.0 + f64::from(i) / 30.0);
        for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
            let (c, r) = edge.cells(ow, oh);
            let mut buf = vec![0u8; (c * r * 4) as usize];
            render_strip(&mut buf, edge, ow, oh, &frame);
        }
    }
    println!(
        "aura, four strips of a {ow}x{oh} output: {:.3} ms",
        ms(a.elapsed().as_secs_f64())
    );
}
