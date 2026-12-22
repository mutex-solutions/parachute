//! Motion: springs for the pill's shape, the Drift parameters and the content swap.
//! Depends only on the model and the clock, so it is tested without a screen.
use crate::drift::{self, Params, Preset};
use crate::layout::{Content, Drawn, Layout};
use crate::spring::{Spring, follow, smoothstep};
use crate::state::{Model, Phase};
use crate::theme::{Rgb, Theme, mix};

/// Everything that moves.
pub struct Anim {
    w: Spring,
    h: Spring,
    radius: Spring,
    dy: Spring,
    /// 0 hidden .. 1 shown.
    pub presence: f32,
    drift: [Spring; 7],
    ph: f32,
    fl: f32,
    bandp: f32,
    /// The travelling crest of the working rim: phase 0..1 and amount.
    trav: f32,
    trav_a: f32,
    pal: [Rgb; 4],
    /// How much of the smoke shows: little while a card closes, so it is never an empty smoky box.
    veil: f32,
    /// Fast and slow microphone followers.
    pub l: f32,
    ls: f32,
    pub content: Content,
    pub layout: Layout,
    /// The outgoing content while it fades.
    pub prev: Option<(Content, Layout)>,
    swap_at: f64,
    /// When the words of the row last changed: a row that scrolls starts from its beginning.
    row_at: f64,
    phase: Phase,
    phase_at: f64,
    last: f64,
    started: bool,
    pub reduce_motion: bool,
    /// Settled smoke at 60 frames a second while listening and working (`PARACHUTE_SMOOTH=1`):
    /// smoother, at about twice the processor time.
    pub smooth: bool,
}

/// Seconds between two frames of a morph.
pub const MORPH: f32 = 1.0 / 60.0;

impl Anim {
    pub fn new(content: Content, layout: Layout) -> Self {
        Self {
            w: Spring::morph(layout.w),
            h: Spring::morph(layout.h),
            radius: Spring::morph(layout.radius),
            dy: Spring::pop(-10.0),
            presence: 0.0,
            drift: [0.0, 0.25, 0.55, 0.0, 1.6, 0.0, 0.0].map(Spring::settle),
            ph: 0.0,
            fl: 0.0,
            bandp: 0.0,
            trav: 0.0,
            trav_a: 0.0,
            pal: [[0.0; 3]; 4],
            veil: 1.0,
            l: 0.0,
            ls: 0.0,
            content,
            layout,
            prev: None,
            swap_at: -1.0,
            row_at: 0.0,
            phase: Phase::Hidden,
            phase_at: 0.0,
            last: 0.0,
            started: false,
            reduce_motion: false,
            smooth: false,
        }
    }

    /// Replace the words. A phase change cross-fades; a text update (the clock) does not.
    pub fn set_content(&mut self, content: Content, layout: Layout, now: f64) {
        // The words you said replace "Listening…" in place: same row, no second entrance.
        let in_place = self.content.phase == Phase::Listening && content.phase == Phase::Heard;
        if content.title != self.content.title || content.detail != self.content.detail {
            self.row_at = now;
        }
        if content.phase != self.content.phase && !self.reduce_motion && !in_place {
            let old = std::mem::replace(&mut self.content, content);
            let old_layout = std::mem::replace(&mut self.layout, layout);
            self.prev = Some((old, old_layout));
            self.swap_at = now;
        } else {
            self.content = content;
            self.layout = layout;
        }
        self.w.target = self.layout.w;
        self.h.target = self.layout.h;
        self.radius.target = self.layout.radius;
        let closes = self.closes();
        for s in [&mut self.w, &mut self.h, &mut self.radius] {
            s.brisk(closes);
        }
    }

    /// A card is on its way to a lower pill and still clearly taller than it.
    fn closes(&self) -> bool {
        self.h.value > 1.1 * self.h.target
    }

    fn preset(&self, m: &Model) -> Preset {
        match m.phase {
            // Words on the opening pill get the quiet zone every other text has.
            Phase::Opening if !self.content.title.is_empty() => drift::HEARD,
            Phase::Opening => drift::OPEN,
            Phase::Listening => drift::listen(self.l, self.ls),
            Phase::Heard => drift::HEARD,
            Phase::PlanCheck => drift::ASK,
            Phase::Approval => drift::APPROVE,
            // Refused: the work is over, so nothing on the pill looks busy.
            Phase::Working if m.refused => drift::IDLE,
            Phase::Working if m.step_title.is_empty() || m.checking || m.stopping => drift::THINK,
            Phase::Working => drift::WORK,
            Phase::Error => drift::ERROR,
            Phase::Done => drift::DONE,
            Phase::Idle => drift::IDLE,
            Phase::Hidden | Phase::Dismissing => drift::CLOSE,
        }
    }

    fn palette(m: &Model, t: &Theme, since: f64) -> [Rgb; 4] {
        match m.phase {
            Phase::Approval => t.status_smoke(t.warn),
            Phase::Error => t.status_smoke(t.err),
            Phase::Done if m.result_ok && since < 2.4 => t.status_smoke(t.ok),
            _ => t.smoke,
        }
    }

    /// Advance to `now`. Returns the delay until the next frame is worth drawing,
    /// or `None` when nothing moves.
    pub fn step(&mut self, m: &Model, theme: &Theme, now: f64) -> Option<f32> {
        let dt = if self.started {
            (now - self.last).clamp(0.0, 0.1) as f32
        } else {
            0.0
        };
        self.last = now;
        if m.phase != self.phase {
            self.phase = m.phase;
            self.phase_at = now;
            // Bursts on entry (design tokens 4.6).
            match m.phase {
                Phase::Error => self.drift[0].value = 1.2,
                Phase::Done => {
                    self.drift[0].value = 1.25;
                    self.drift[1].value = 1.05;
                    self.drift[4].value = 1.0;
                }
                _ => {}
            }
        }
        let since = now - self.phase_at;
        let shown = !matches!(m.phase, Phase::Hidden | Phase::Dismissing);
        if !self.started {
            self.started = true;
            self.pal = Self::palette(m, theme, since);
        }
        self.presence = if shown {
            (self.presence + dt / 0.14).min(1.0)
        } else {
            (self.presence - dt / 0.16).max(0.0)
        };
        self.dy.target = if shown { 0.0 } else { -6.0 };

        let raw = if m.phase == Phase::Listening { m.level } else { 0.0 };
        self.l = follow(self.l, raw, dt, 0.04, 0.18);
        self.ls = follow(self.ls, self.l, dt, 0.12, 0.65);

        let mut p = self.preset(m);
        if m.phase == Phase::Done && since < 0.6 {
            p.reach = 1.05;
        }
        if self.reduce_motion {
            p.speed = 0.0;
            p.flow = 0.0;
            p.band = 0.0;
            if m.phase == Phase::Listening {
                p.intensity = 0.55 + 0.45 * self.l;
                p.reach = 1.0;
            }
        }
        let targets = [p.intensity, p.reach, p.warp, p.flow, p.speed, p.band, p.calm];
        for (s, t) in self.drift.iter_mut().zip(targets) {
            s.target = t;
            if self.reduce_motion && m.phase != Phase::Listening {
                s.snap(t);
            } else if self.reduce_motion || m.phase == Phase::Listening {
                // The followers already smooth the level; a second spring would lag the voice.
                s.value += (t - s.value) * (1.0 - (-dt / 0.05).exp());
            } else {
                s.step(dt);
            }
        }
        let speed = self.drift[4].value;
        self.ph += dt * speed;
        self.fl += dt * self.drift[3].value;
        self.bandp += dt / 2.4;
        let working = m.phase == Phase::Working && !m.refused && !self.reduce_motion;
        if !self.reduce_motion {
            self.trav = (self.trav + dt / 3.2).fract();
        }
        self.trav_a += (if working { 1.0 } else { 0.0 } - self.trav_a) * (1.0 - (-dt / 0.3).exp());
        let want = Self::palette(m, theme, since);
        let k = 1.0 - (-dt / 0.13).exp();
        for i in 0..4 {
            self.pal[i] = mix(self.pal[i], want[i], k);
        }

        let veil = if self.closes() && !self.reduce_motion {
            0.2
        } else {
            1.0
        };
        self.veil = follow(self.veil, veil, dt, 0.10, 0.02);
        let shape = [&mut self.w, &mut self.h, &mut self.radius, &mut self.dy];
        let mut moving = false;
        for s in shape {
            if self.reduce_motion {
                let t = s.target;
                s.snap(t);
            } else {
                s.step(dt);
            }
            moving |= !s.resting();
        }
        if self.prev.is_some() && now - self.swap_at > 0.18 {
            self.prev = None;
        }
        let swapping = now - self.swap_at < 0.24;
        let fading = self.presence > 0.0 && (self.presence < 1.0 || !shown);
        let shaking = m.phase == Phase::Error && since < 0.4;
        if self.presence <= 0.0 && !shown {
            return None;
        }
        if moving || swapping || fading || shaking {
            // Morphs: 60 a second is smooth; a 130 Hz display would double the cost for nothing.
            return Some(MORPH);
        }
        if self.reduce_motion {
            return if m.phase == Phase::Listening {
                Some(1.0 / 30.0)
            } else {
                None
            };
        }
        if self.smooth && matches!(m.phase, Phase::Listening | Phase::Heard | Phase::Working) {
            return Some(MORPH);
        }
        // A row that scrolls moves a little more than a pixel a frame at 30 a second.
        let scrolling = match self.layout.row {
            crate::layout::Row::Detail { over } | crate::layout::Row::Title { over } => {
                self.row_t(now) < crate::layout::marquee_time(over)
            }
            _ => false,
        };
        if scrolling && matches!(m.phase, Phase::Heard | Phase::Working) {
            return Some(1.0 / 30.0);
        }
        match m.phase {
            // Morphs run at 60 a second (above). Settled smoke is slow: these rates keep the
            // whole overlay under a tenth of one core (see `examples/bench.rs`).
            Phase::Listening | Phase::Heard | Phase::Opening => Some(1.0 / 30.0),
            Phase::Working => Some(1.0 / 20.0),
            Phase::PlanCheck | Phase::Approval => Some(1.0 / 12.0),
            Phase::Error | Phase::Done if since < 3.0 => Some(1.0 / 30.0),
            Phase::Idle | Phase::Done | Phase::Error if since < 20.0 => Some(1.0 / 12.0),
            // Long idle: freeze the smoke; nothing is drawn until the next event.
            _ => None,
        }
    }

    /// The pill's rectangle this frame, with the error shake applied.
    pub fn drawn(&self, now: f64) -> Drawn {
        let since = (now - self.phase_at) as f32;
        let shake = if self.phase == Phase::Error && since < 0.4 && !self.reduce_motion {
            6.0 * (std::f32::consts::TAU * 3.0 * since / 0.4).sin() * (1.0 - since / 0.4)
        } else {
            0.0
        };
        let mut d = Drawn::centred(
            self.w.value.max(crate::layout::H),
            self.h.value.max(crate::layout::H),
            self.dy.value,
        );
        d.x += shake;
        d
    }

    pub fn radius(&self) -> f32 {
        self.radius.value
    }

    /// Seconds since the words of the row appeared; 0 when nothing may move.
    pub fn row_t(&self, now: f64) -> f32 {
        if self.reduce_motion {
            0.0
        } else {
            (now - self.row_at).max(0.0) as f32
        }
    }

    /// Opacity and vertical offset of the incoming content.
    pub fn content_in(&self, now: f64) -> (f32, f32) {
        // From a quarter visible, so the pill is never blank between two states.
        let t = ((now - self.swap_at) / 0.18) as f32;
        (0.25 + 0.75 * smoothstep(0.0, 1.0, t), 0.0)
    }

    /// Opacity and offset of the outgoing content.
    pub fn content_out(&self, now: f64) -> (f32, f32) {
        let t = (((now - self.swap_at) / 0.09) as f32).clamp(0.0, 1.0);
        (1.0 - t, 0.0)
    }

    pub fn params(&self, theme: &Theme) -> Params {
        Params {
            intensity: self.drift[0].value.max(0.0) * self.veil,
            reach: self.drift[1].value,
            warp: self.drift[2].value,
            band: self.drift[5].value.clamp(0.0, 1.0),
            calm: self.drift[6].value.clamp(0.0, 1.0),
            ph: self.ph,
            fl: self.fl,
            bandp: self.bandp,
            trav: self.trav,
            trav_a: self.trav_a,
            pal: self.pal,
            light: theme.light,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{layout, tests::Mono};
    use parachute_core::ui_event::UiEvent;

    fn run(m: &Model, a: &mut Anim, from: f64, secs: f64) -> Option<f32> {
        let theme = Theme::dusk(false);
        let mut r = None;
        let mut t = from;
        while t < from + secs {
            let c = Content::of(m, t);
            let l = layout(&c, &mut Mono);
            a.set_content(c, l, t);
            r = a.step(m, &theme, t);
            t += 1.0 / 60.0;
        }
        r
    }

    fn fresh(m: &Model) -> Anim {
        let c = Content::of(m, 0.0);
        let l = layout(&c, &mut Mono);
        Anim::new(c, l)
    }

    #[test]
    fn appears_morphs_and_keeps_animating_while_listening() {
        let mut m = Model::new();
        m.apply(&UiEvent::Open, 0.0);
        let mut a = fresh(&m);
        run(&m, &mut a, 0.0, 0.5);
        assert_eq!(a.presence, 1.0);
        assert_eq!(a.drawn(0.5).w, 40.0);
        m.apply(&UiEvent::Listening, 0.5);
        let next = run(&m, &mut a, 0.5, 1.5);
        assert_eq!(a.drawn(2.0).w, 228.0);
        assert_eq!(a.drawn(2.0).y, crate::layout::TOP_GAP);
        assert_eq!(next, Some(1.0 / 30.0));
    }

    #[test]
    fn the_voice_drives_the_smoke() {
        let mut m = Model::new();
        m.apply(&UiEvent::Open, 0.0);
        m.apply(&UiEvent::Listening, 0.0);
        let mut a = fresh(&m);
        run(&m, &mut a, 0.0, 1.0);
        let quiet = a.params(&Theme::dusk(false));
        m.apply(&UiEvent::Level { level: 1.0 }, 1.0);
        run(&m, &mut a, 1.0, 1.0);
        let loud = a.params(&Theme::dusk(false));
        assert!(
            loud.intensity > quiet.intensity + 0.4,
            "{} {}",
            loud.intensity,
            quiet.intensity
        );
        assert!(loud.reach > quiet.reach + 0.5);
        assert!(a.l > 0.95);
    }

    #[test]
    fn a_long_idle_freezes_and_a_hidden_pill_draws_nothing() {
        let mut m = Model::new();
        m.apply(&UiEvent::Open, 0.0);
        m.apply(&UiEvent::Idle, 0.0);
        let mut a = fresh(&m);
        assert_eq!(run(&m, &mut a, 0.0, 4.0), Some(1.0 / 12.0));
        assert_eq!(run(&m, &mut a, 4.0, 20.0), None);
        m.apply(&UiEvent::Dismiss, 22.0);
        m.tick(22.5, false);
        assert_eq!(run(&m, &mut a, 22.0, 1.0), None);
        assert_eq!(a.presence, 0.0);
    }

    #[test]
    fn reduce_motion_snaps_and_stops() {
        let mut m = Model::new();
        m.apply(&UiEvent::Working { task: "t".into() }, 0.0);
        let mut a = fresh(&m);
        a.reduce_motion = true;
        let next = run(&m, &mut a, 0.0, 0.5);
        assert_eq!(next, None);
        let before = a.params(&Theme::dusk(false)).ph;
        run(&m, &mut a, 0.5, 0.5);
        assert_eq!(a.params(&Theme::dusk(false)).ph, before);
    }

    #[test]
    fn the_error_shake_ends_centred() {
        let mut m = Model::new();
        m.apply(&UiEvent::Error { message: "x".into() }, 0.0);
        let mut a = fresh(&m);
        run(&m, &mut a, 0.0, 0.2);
        let x_mid = a.drawn(0.1).x;
        run(&m, &mut a, 0.2, 1.0);
        let d = a.drawn(1.2);
        assert!((d.x + d.w / 2.0 - crate::layout::SURFACE_W / 2.0).abs() < 0.01);
        assert!((x_mid + d.w / 2.0 - crate::layout::SURFACE_W / 2.0).abs() > 0.5);
    }
}
