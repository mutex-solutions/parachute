//! Offline pictures of every state: the UI's self-test without a screen, a model or a microphone.
use crate::aura::{AuraAnim, glow_at};
use crate::demo::{self, Step};
use crate::layout::{SURFACE_H, SURFACE_W};
use crate::scene::Scene;
use crate::state::{Aura, Phase};
use crate::theme::Theme;
use anyhow::{Context, Result};
use parachute_core::ui_event::UiEvent;
use std::path::{Path, PathBuf};
use tiny_skia::{Color, Pixmap, PixmapPaint, Transform};

/// A fake desktop behind the pill, so translucency and the halo can be judged.
fn backdrop(w: u32, h: u32, theme: &Theme) -> Option<Pixmap> {
    let mut px = Pixmap::new(w, h)?;
    let b = theme.surface;
    let lift = if theme.light { -0.06 } else { 0.05 };
    px.fill(Color::from_rgba(
        (b[0] + lift).clamp(0.0, 1.0),
        (b[1] + lift).clamp(0.0, 1.0),
        (b[2] + lift).clamp(0.0, 1.0),
        1.0,
    )?);
    // A window edge and some "text" lines, to show what the body lets through.
    crate::paint::fill_rect(
        &mut px,
        w as f32 * 0.08,
        h as f32 * 0.3,
        w as f32 * 0.5,
        h as f32,
        theme.surface,
        1.0,
    );
    for i in 0..9 {
        let y = h as f32 * 0.36 + i as f32 * h as f32 * 0.07;
        crate::paint::fill_rect(
            &mut px,
            w as f32 * 0.11,
            y,
            w as f32 * (0.18 + 0.03 * (i % 4) as f32),
            h as f32 * 0.02,
            theme.on_surface,
            0.35,
        );
    }
    Some(px)
}

/// Run the demo timeline and write one PNG per phase (the pill surface at `scale`, over a
/// backdrop), plus `aura.png`. Returns the files written.
pub fn write(dir: &Path, theme: &Theme, scale: f32) -> Result<Vec<PathBuf>> {
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let (w, h) = ((SURFACE_W * scale) as u32, (SURFACE_H * scale) as u32);
    let mut scene = Scene::new(theme.clone(), true);
    let mut px = Pixmap::new(w, h).context("bad shot size")?;
    let mut steps = demo::timeline().into_iter().peekable();
    let mut written = Vec::new();
    let mut shot_at: Option<(Phase, f64)> = None;
    let mut done: Vec<Phase> = Vec::new();
    let mut t = 0.0;
    while t < demo::LENGTH {
        while steps.peek().is_some_and(|(at, _)| *at <= t) {
            match steps.next() {
                Some((_, Step::Event(e))) => drop(scene.model.apply(&e, t)),
                Some((_, Step::Click(c))) => drop(scene.model.click(c, t)),
                None => {}
            }
        }
        if scene.model.phase == Phase::Listening {
            scene.model.apply(
                &UiEvent::Level {
                    level: demo::voice(t),
                },
                t,
            );
        }
        scene.model.tick(t, false);
        scene.update(t, scale);
        let phase = scene.model.phase;
        if shot_at.is_none_or(|(p, _)| p != phase) {
            shot_at = Some((phase, t));
        }
        // Shoot each phase once it has settled for a moment.
        let settle = if phase == Phase::Working { 3.0 } else { 0.8 };
        if let Some((p, since)) = shot_at
            && t - since >= settle
            && !done.contains(&p)
            && p != Phase::Hidden
        {
            done.push(p);
            scene.paint(&mut px, t, scale);
            let mut out = backdrop(w, h, theme).context("bad shot size")?;
            out.draw_pixmap(
                0,
                0,
                px.as_ref(),
                &PixmapPaint::default(),
                Transform::identity(),
                None,
            );
            let file = dir.join(format!("{:02}-{}.png", done.len(), p.name()));
            out.save_png(&file)
                .with_context(|| format!("cannot write {}", file.display()))?;
            written.push(file);
        }
        t += 1.0 / 60.0;
    }
    // The aura on a small fake screen.
    let (sw, sh) = (480u32, 300u32);
    let mut aura = AuraAnim::default();
    let mut t = 0.0;
    while t < 2.0 {
        aura.step(Aura::Work, false, theme, t);
        t += 1.0 / 30.0;
    }
    let frame = aura.frame(theme, 2.0);
    let mut out = backdrop(sw * 2, sh * 2, theme).context("bad shot size")?;
    let data = out.data_mut();
    for y in 0..sh * 2 {
        for x in 0..sw * 2 {
            let (c, a) = glow_at(
                x as f32 / 2.0 + 0.25,
                y as f32 / 2.0 + 0.25,
                sw as f32,
                sh as f32,
                &frame,
            );
            let i = 4 * (y * sw * 2 + x) as usize;
            for k in 0..3 {
                data[i + k] = ((c[k] * a + f32::from(data[i + k]) / 255.0 * (1.0 - a)) * 255.0) as u8;
            }
        }
    }
    let file = dir.join("aura.png");
    out.save_png(&file)
        .with_context(|| format!("cannot write {}", file.display()))?;
    written.push(file);
    Ok(written)
}
