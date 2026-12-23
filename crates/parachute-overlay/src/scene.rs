//! The scene: model + motion + painter in one place, shared by the live
//! surface and the offline shots.
use crate::anim::Anim;
use crate::layout::{self, Content, Rect};
use crate::paint::{Frame, Painter};
use crate::state::{Control, Model, Out};
use crate::text::{Fonts, Scaled};
use crate::theme::Theme;
use parachute_core::ui_event::UiEvent;
use tiny_skia::Pixmap;

pub struct Scene {
    pub model: Model,
    pub anim: Anim,
    pub fonts: Fonts,
    painter: Painter,
    theme: Theme,
    /// The theme we are fading from, and when the switch began.
    old_theme: Option<(Theme, f64)>,
    pub blur: bool,
    pub hover: Option<Control>,
    pub pressed: Option<Control>,
}

impl Scene {
    pub fn new(theme: Theme, blur: bool) -> Self {
        let mut fonts = Fonts::new(theme.font.as_deref());
        let model = Model::new();
        let content = Content::of(&model, 0.0);
        let l = layout::layout(
            &content,
            &mut Scaled {
                fonts: &mut fonts,
                scale: 1.0,
            },
        );
        Self {
            anim: Anim::new(content, l),
            model,
            fonts,
            painter: Painter::default(),
            theme,
            old_theme: None,
            blur,
            hover: None,
            pressed: None,
        }
    }

    /// Switch theme with a 400 ms cross-fade.
    pub fn set_theme(&mut self, theme: Theme, now: f64) {
        if theme == self.theme {
            return;
        }
        if theme.font != self.theme.font {
            self.fonts.set_family(theme.font.as_deref());
        }
        let old = std::mem::replace(&mut self.theme, theme);
        self.old_theme = Some((old, now));
    }

    /// The colours to paint with right now.
    pub fn theme(&self, now: f64) -> Theme {
        match &self.old_theme {
            Some((old, at)) if now - at < 0.4 => old.blend(&self.theme, ((now - at) / 0.4) as f32),
            _ => self.theme.clone(),
        }
    }

    /// Take an event in. An answer can come in the same batch as its question, before any frame:
    /// the card is laid out first, so that a text that does not fit cannot be allowed.
    pub fn apply(&mut self, ev: &UiEvent, now: f64, scale: f32) -> Vec<Out> {
        if matches!(ev, UiEvent::Answered { .. }) && self.model.ask.is_some() && !self.model.ask_measured {
            self.update(now, scale);
        }
        self.model.apply(ev, now)
    }

    /// Recompute words and layout and advance the motion. Returns the delay to the next frame.
    pub fn update(&mut self, now: f64, scale: f32) -> Option<f32> {
        let content = Content::of(&self.model, now);
        if content != self.anim.content {
            let l = layout::layout(
                &content,
                &mut Scaled {
                    fonts: &mut self.fonts,
                    scale,
                },
            );
            // A question whose action does not fit cannot be allowed (the words change on
            // the next frame to say so).
            self.model.ask_clipped = self.model.ask.is_some() && l.clipped;
            self.anim.set_content(content, l, now);
        }
        self.model.ask_measured = self.model.ask.is_some();
        let fading = self.old_theme.as_ref().is_some_and(|(_, at)| now - at < 0.45);
        if !fading {
            self.old_theme = None;
        }
        let theme = self.theme(now);
        let next = self.anim.step(&self.model, &theme, now);
        if fading { Some(crate::anim::MORPH) } else { next }
    }

    /// Paint the pill surface. Call `update` first.
    pub fn paint(&mut self, px: &mut Pixmap, now: f64, scale: f32) {
        let theme = self.theme(now);
        let ring = self
            .model
            .ask
            .as_ref()
            .map_or((0.0, 0), |a| (a.left / a.total, a.left.ceil().max(0.0) as u32));
        let prev = self
            .anim
            .prev
            .as_ref()
            .map(|(c, l)| (c, l, self.anim.content_out(now)));
        let frame = Frame {
            scale,
            drawn: self.anim.drawn(now),
            radius: self.anim.radius(),
            content: &self.anim.content,
            layout: &self.anim.layout,
            content_in: self.anim.content_in(now),
            prev,
            params: self.anim.params(&theme),
            theme: &theme,
            blur: self.blur,
            hover: self.hover,
            pressed: self.pressed,
            ring,
            level: self.anim.l,
            t: now as f32,
            row_t: self.anim.row_t(now),
        };
        self.painter.paint(px, &frame, &mut self.fonts);
    }

    /// The control under a point of the surface (logical pixels).
    pub fn hit(&self, x: f32, y: f32, now: f64) -> Option<Control> {
        layout::hit(&self.anim.content, &self.anim.layout, &self.anim.drawn(now), x, y)
    }

    /// The rectangle that takes pointer input, at the pill's target size. A question takes
    /// its whole card (resting the pointer on it pauses the countdown). Everything else takes
    /// only the control at the right end: clicks on the words go through to the app below.
    pub fn input_rect(&self) -> Rect {
        let (c, l) = (&self.anim.content, &self.anim.layout);
        let d = layout::Drawn::centred(l.w, l.h, 0.0);
        // So does a long result: resting the pointer on it keeps it open.
        let read = c.card && matches!(c.phase, crate::state::Phase::Done | crate::state::Phase::Error);
        if c.phase.expanded() || read {
            d.rect()
        } else if c.end != layout::End::None {
            Rect::new(d.x + d.w - 38.0, d.y, 38.0, layout::H)
        } else {
            Rect::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use parachute_core::ui_event::{Refusal, UiReply};

    /// The question and its spoken yes come in one batch, with no frame between them.
    #[test]
    fn a_text_too_long_to_show_cannot_be_allowed_before_the_first_frame() {
        for (what, why) in [
            (
                format!("run `echo {}`", "long detail ".repeat(300)),
                Some(Refusal::TooLong),
            ),
            ("run `ls`".to_string(), None),
        ] {
            let mut s = Scene::new(Theme::dusk(false), false);
            s.apply(&UiEvent::Working { task: "test".into() }, 0.0, 1.0);
            s.update(0.1, 1.0);
            let ask = UiEvent::Approval {
                payment: false,
                id: 77,
                what,
                timeout_ms: 20_000,
            };
            s.apply(&ask, 1.0, 1.0);
            let yes = UiEvent::Answered {
                id: 77,
                allow: true,
                said: true,
            };
            let reply = Out::Reply(UiReply::ApprovalReply {
                id: 77,
                allow: why.is_none(),
                why,
            });
            assert_eq!(s.apply(&yes, 1.02, 1.0), vec![reply]);
        }
    }
}
