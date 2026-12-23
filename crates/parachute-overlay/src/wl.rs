//! The Wayland side: layer-shell surfaces for the pill, the aura strips and the
//! marks, the event socket, the pointer, and one timer that paces every frame.
//!
//! Every surface is on the overlay layer with keyboard interactivity `none`.
//! Only the pill has an input region (its own rectangle); the rest is click-through.
use crate::aura::{AuraAnim, EDGES, Edge, STRIP, render_strip};
use crate::demo::{self, Step};
use crate::hypr;
use crate::layout::{self, Rect, SURFACE_H, SURFACE_W};
use crate::mark::{LIFE, Mark};
use crate::paint::to_argb;
use crate::scene::Scene;
use crate::state::{Control, Out, Phase};
use crate::theme;
use anyhow::{Context, Result, bail};
use parachute_core::ui_event::{UiEvent, UiReply, socket_path};
use smithay_client_toolkit::reexports::calloop::generic::Generic;
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::reexports::calloop::{
    EventLoop, Interest, LoopHandle, Mode, PostAction, RegistrationToken,
};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_compositor, delegate_layer, delegate_output, delegate_pointer, delegate_registry, delegate_seat,
    delegate_shm,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
    },
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tiny_skia::Pixmap;
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    globals::registry_queue_init,
    protocol::{wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
};
use wayland_protocols::wp::{
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::{self, WpFractionalScaleV1},
    },
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};

/// How to run the overlay.
#[derive(Debug, Default, Clone)]
pub struct Options {
    /// Open as the persistent assistant and run this command (the listening session) beside it;
    /// the overlay closes when the command ends and ends the command when it is dismissed.
    pub assistant: Option<Vec<String>>,
    /// Open as the persistent assistant without a command (events come over the socket).
    pub open: bool,
    /// Play the scripted demo of every state, then exit. No model, no microphone.
    pub demo: bool,
}

/// One layer surface and its scale.
struct Surf {
    layer: LayerSurface,
    viewport: Option<WpViewport>,
    _fractional: Option<WpFractionalScaleV1>,
    scale: f64,
    /// Logical size.
    w: u32,
    h: u32,
    configured: bool,
    frame_pending: Option<f64>,
    due: f64,
}

impl Surf {
    fn is(&self, s: &wl_surface::WlSurface) -> bool {
        self.layer.wl_surface() == s
    }

    /// Ready for a new frame (the compositor took the last one, or it has been silent too long).
    fn ready(&self, now: f64) -> bool {
        self.configured && self.frame_pending.is_none_or(|at| now - at > 0.5)
    }
}

struct AuraSurf {
    surf: Surf,
    edge: Edge,
    out: (u32, u32),
}

struct MarkSurf {
    surf: Surf,
    mark: Mark,
    out: (i32, i32),
}

struct Client {
    stream: UnixStream,
    buf: Vec<u8>,
}

struct App {
    registry: RegistryState,
    outputs: OutputState,
    compositor: CompositorState,
    shm: Shm,
    layer_shell: LayerShell,
    seats: SeatState,
    pool: SlotPool,
    fractional: Option<WpFractionalScaleManagerV1>,
    viewporter: Option<WpViewporter>,
    qh: QueueHandle<App>,
    handle: LoopHandle<'static, App>,
    timer: Option<RegistrationToken>,
    pointer: Option<wl_pointer::WlPointer>,
    pointer_in: bool,

    scene: Scene,
    aura: AuraAnim,
    pill: Option<Surf>,
    auras: Vec<AuraSurf>,
    marks: Vec<MarkSurf>,
    px: Option<Pixmap>,
    mark_px: Option<Pixmap>,
    dirty: bool,
    region: Option<Rect>,
    last_scale: f64,

    start: Instant,
    clients: HashMap<u64, Client>,
    next_client: u64,
    socket: PathBuf,
    esc_bound: bool,
    esc_tx: std::sync::mpsc::Sender<bool>,
    stopped_by_user: bool,
    theme_reload_at: Option<f64>,
    child: Option<Child>,
    demo: Option<std::iter::Peekable<std::vec::IntoIter<(f64, Step)>>>,
    exit: bool,
}

impl App {
    fn now(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }

    #[allow(clippy::too_many_arguments)]
    fn surface(
        &self,
        namespace: &str,
        output: Option<&wl_output::WlOutput>,
        anchor: Anchor,
        size: (u32, u32),
        margin: (i32, i32, i32, i32),
        zone: i32,
        scale: f64,
    ) -> Surf {
        let surface = self.compositor.create_surface(&self.qh);
        let (fractional, viewport) = match (&self.fractional, &self.viewporter) {
            (Some(f), Some(v)) => (
                Some(f.get_fractional_scale(&surface, &self.qh, surface.clone())),
                Some(v.get_viewport(&surface, &self.qh, ())),
            ),
            _ => (None, None),
        };
        // Click-through until someone sets a region.
        if let Ok(region) = Region::new(&self.compositor) {
            surface.set_input_region(Some(region.wl_region()));
        }
        let layer =
            self.layer_shell
                .create_layer_surface(&self.qh, surface, Layer::Overlay, Some(namespace), output);
        layer.set_anchor(anchor);
        layer.set_size(size.0, size.1);
        layer.set_margin(margin.0, margin.1, margin.2, margin.3);
        layer.set_exclusive_zone(zone);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.commit();
        Surf {
            layer,
            viewport,
            _fractional: fractional,
            scale,
            w: size.0,
            h: size.1,
            configured: false,
            frame_pending: None,
            due: 0.0,
        }
    }

    /// Attach a new buffer of `bw` x `bh` pixels filled by `fill`, shown at the surface's logical size.
    fn present(
        pool: &mut SlotPool,
        qh: &QueueHandle<App>,
        s: &mut Surf,
        bw: u32,
        bh: u32,
        now: f64,
        fill: impl FnOnce(&mut [u8]),
    ) {
        let Ok((buffer, canvas)) =
            pool.create_buffer(bw as i32, bh as i32, bw as i32 * 4, wl_shm::Format::Argb8888)
        else {
            return;
        };
        fill(canvas);
        let surface = s.layer.wl_surface();
        match &s.viewport {
            Some(v) => v.set_destination(s.w.max(1) as i32, s.h.max(1) as i32),
            None => surface.set_buffer_scale(s.scale.round().max(1.0) as i32),
        }
        surface.damage_buffer(0, 0, bw as i32, bh as i32);
        surface.frame(qh, surface.clone());
        if buffer.attach_to(surface).is_ok() {
            s.frame_pending = Some(now);
        }
        s.layer.commit();
    }

    fn broadcast(&mut self, r: &UiReply) {
        let line = r.to_line();
        for c in self.clients.values_mut() {
            let _ = writeln!(c.stream, "{line}");
        }
    }

    fn handle_outs(&mut self, outs: Vec<Out>) {
        for o in outs {
            match o {
                Out::Reply(r) => {
                    if r == UiReply::Stop {
                        self.stopped_by_user = true;
                    }
                    self.broadcast(&r);
                }
                Out::Mark { rect, kind, .. } => self.add_mark(rect, kind),
                Out::Quit => self.exit = true,
            }
        }
        self.dirty = true;
    }

    fn event(&mut self, ev: &UiEvent) {
        let now = self.now();
        if matches!(ev, UiEvent::Working { .. }) {
            self.stopped_by_user = false;
        }
        let scale = self.pill.as_ref().map_or(self.last_scale, |p| p.scale);
        let outs = self.scene.apply(ev, now, scale as f32);
        self.handle_outs(outs);
    }

    fn add_mark(&mut self, rect: [i32; 4], kind: parachute_core::ui_event::ActionKind) {
        let now = self.now();
        let outputs: Vec<_> = self.outputs.outputs().collect();
        for (i, output) in outputs.iter().enumerate() {
            let Some(info) = self.outputs.info(output) else {
                continue;
            };
            let (Some(pos), Some(size)) = (info.logical_position, info.logical_size) else {
                continue;
            };
            // The demo's marks have x = -1: centre them on the first output.
            let rect = if rect[0] == -1 && i == 0 {
                [pos.0 + (size.0 - rect[2]) / 2, pos.1 + rect[1], rect[2], rect[3]]
            } else {
                rect
            };
            let Some(local) = layout::to_output(rect, pos, size) else {
                continue;
            };
            let mark = Mark {
                rect: local,
                kind,
                born: now,
            };
            let (x, y, w, h) = mark.surface(size);
            let surf = self.surface(
                hypr::MARK,
                Some(output),
                Anchor::TOP | Anchor::LEFT,
                (w, h),
                (y, 0, 0, x),
                -1,
                self.last_scale,
            );
            self.marks.push(MarkSurf {
                surf,
                mark,
                out: size,
            });
            if self.marks.len() > 6 {
                self.marks.remove(0);
            }
            break;
        }
    }

    fn ensure_auras(&mut self) {
        if !self.auras.is_empty() || self.viewporter.is_none() {
            return;
        }
        let outputs: Vec<_> = self.outputs.outputs().collect();
        for output in outputs {
            let Some(size) = self.outputs.info(&output).and_then(|i| i.logical_size) else {
                continue;
            };
            let out = (size.0.max(1) as u32, size.1.max(1) as u32);
            for edge in EDGES {
                let (anchor, size, margin) = match edge {
                    Edge::Top => (
                        Anchor::TOP | Anchor::LEFT | Anchor::RIGHT,
                        (0, STRIP),
                        (0, 0, 0, 0),
                    ),
                    Edge::Bottom => (
                        Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
                        (0, STRIP),
                        (0, 0, 0, 0),
                    ),
                    Edge::Left => (
                        Anchor::LEFT | Anchor::TOP | Anchor::BOTTOM,
                        (STRIP, 0),
                        (STRIP as i32, 0, STRIP as i32, 0),
                    ),
                    Edge::Right => (
                        Anchor::RIGHT | Anchor::TOP | Anchor::BOTTOM,
                        (STRIP, 0),
                        (STRIP as i32, 0, STRIP as i32, 0),
                    ),
                };
                let mut surf = self.surface(hypr::AURA, Some(&output), anchor, size, margin, -1, 1.0);
                let (_, _, w, h) = edge.rect(out.0, out.1);
                surf.w = w;
                surf.h = h;
                self.auras.push(AuraSurf { surf, edge, out });
            }
        }
    }

    fn sync_region(&mut self) {
        let want = self.scene.input_rect();
        if self.region == Some(want) {
            return;
        }
        if let (Some(pill), Ok(region)) = (&self.pill, Region::new(&self.compositor)) {
            region.add(
                want.x.floor() as i32,
                want.y.floor() as i32,
                want.w.ceil() as i32,
                want.h.ceil() as i32,
            );
            pill.layer.wl_surface().set_input_region(Some(region.wl_region()));
            self.region = Some(want);
            self.dirty = true;
        }
    }

    /// Feed the demo's script.
    fn play_demo(&mut self, now: f64) {
        let Some(steps) = &mut self.demo else {
            return;
        };
        let mut due = Vec::new();
        while steps.peek().is_some_and(|(at, _)| *at <= now) {
            if let Some((_, step)) = steps.next() {
                due.push(step);
            }
        }
        for step in due {
            match step {
                Step::Event(e) => self.event(&e),
                Step::Click(c) => {
                    let outs = self.scene.model.click(c, now);
                    self.handle_outs(outs);
                }
            }
        }
        if self.scene.model.phase == Phase::Listening {
            self.scene.model.apply(
                &UiEvent::Level {
                    level: demo::voice(now),
                },
                now,
            );
        }
    }

    /// One beat: advance the model and the motion, draw what is due. Returns the wait until the next beat.
    fn tick(&mut self) -> Duration {
        let now = self.now();
        self.play_demo(now);
        let outs = self.scene.model.tick(now, self.pointer_in);
        if !outs.is_empty() {
            self.handle_outs(outs);
        }
        if let Some(child) = &mut self.child
            && matches!(child.try_wait(), Ok(Some(_)))
        {
            self.child = None;
            self.event(&UiEvent::Dismiss);
        }
        if self.theme_reload_at.is_some_and(|at| now >= at) {
            self.theme_reload_at = None;
            let mut t = theme::current();
            t.font = hypr::mono_font();
            self.scene.set_theme(t, now);
            self.dirty = true;
        }
        let mut wait: f64 = 0.25;

        // Escape belongs to us only while there is work to stop.
        let want_esc = self.scene.model.wants_escape(now);
        if want_esc != self.esc_bound {
            self.esc_bound = want_esc;
            let _ = self.esc_tx.send(want_esc);
        }

        // The pill.
        let shown = self.scene.model.phase != Phase::Hidden;
        if shown && self.pill.is_none() {
            self.pill = Some(self.surface(
                hypr::PILL,
                None,
                Anchor::TOP,
                (SURFACE_W as u32, SURFACE_H as u32),
                (0, 0, 0, 0),
                0,
                self.last_scale,
            ));
            self.region = None;
        }
        let scale = self.pill.as_ref().map_or(self.last_scale, |p| p.scale);
        let next = self.scene.update(now, scale as f32);
        if self.pill.is_some() {
            self.sync_region();
        }
        if let Some(pill) = &mut self.pill
            && pill.ready(now)
            && (self.dirty || next.is_some_and(|_| now >= pill.due))
        {
            let (bw, bh) = (
                (SURFACE_W as f64 * scale).round() as u32,
                (SURFACE_H as f64 * scale).round() as u32,
            );
            if self
                .px
                .as_ref()
                .is_none_or(|p| p.width() != bw || p.height() != bh)
            {
                self.px = Pixmap::new(bw, bh);
            }
            if let Some(px) = &mut self.px {
                self.scene.paint(px, now, scale as f32);
                let opacity = self.scene.anim.presence;
                Self::present(&mut self.pool, &self.qh, pill, bw, bh, now, |canvas| {
                    to_argb(px.data(), canvas, opacity)
                });
                self.dirty = false;
                pill.due = now + f64::from(next.unwrap_or(0.0)) * 0.9;
            }
        }
        if let Some(d) = next {
            wait = wait.min(f64::from(d).max(1.0 / 60.0));
        }
        if self.dirty {
            wait = wait.min(1.0 / 60.0);
        }

        // The aura.
        let theme = self.scene.theme(now);
        if self
            .aura
            .step(self.scene.model.aura(), self.stopped_by_user, &theme, now)
        {
            self.ensure_auras();
            let frame = self.aura.frame(&theme, now);
            let rate = self.aura.rate(now);
            for a in &mut self.auras {
                if a.surf.ready(now) && now >= a.surf.due {
                    let (cols, rows) = a.edge.cells(a.out.0, a.out.1);
                    let (edge, out) = (a.edge, a.out);
                    Self::present(&mut self.pool, &self.qh, &mut a.surf, cols, rows, now, |canvas| {
                        render_strip(canvas, edge, out.0, out.1, &frame);
                    });
                    a.surf.due = now + 1.0 / (rate + 1.0);
                }
            }
            wait = wait.min(1.0 / rate);
        } else if !self.auras.is_empty() {
            self.auras.clear();
        }

        // The marks.
        self.marks.retain(|m| now - m.mark.born < f64::from(LIFE));
        for m in &mut self.marks {
            if !m.surf.ready(now) {
                continue;
            }
            let s = m.surf.scale as f32;
            let (bw, bh) = (
                (m.surf.w as f32 * s).round() as u32,
                (m.surf.h as f32 * s).round() as u32,
            );
            if self
                .mark_px
                .as_ref()
                .is_none_or(|p| p.width() != bw || p.height() != bh)
            {
                self.mark_px = Pixmap::new(bw.max(1), bh.max(1));
            }
            if let Some(px) = &mut self.mark_px {
                m.mark.paint(
                    px,
                    s,
                    m.out,
                    (now - m.mark.born) as f32,
                    &theme,
                    &mut self.scene.fonts,
                );
                Self::present(&mut self.pool, &self.qh, &mut m.surf, bw, bh, now, |canvas| {
                    to_argb(px.data(), canvas, 1.0)
                });
            }
        }
        if !self.marks.is_empty() {
            wait = wait.min(1.0 / 60.0);
        }

        // Gone for good: drop the pill's surface.
        if !shown && self.scene.anim.presence <= 0.0 {
            self.pill = None;
        }
        Duration::from_secs_f64(wait)
    }

    /// Run a beat now and restart the timer (an event arrived while it was sleeping long).
    fn wake(&mut self) {
        if let Some(t) = self.timer.take() {
            self.handle.remove(t);
        }
        let wait = self.tick();
        self.timer = self
            .handle
            .insert_source(Timer::from_duration(wait), |_, _, app: &mut App| {
                TimeoutAction::ToDuration(app.tick())
            })
            .ok();
    }

    fn surf_mut(&mut self, s: &wl_surface::WlSurface) -> Option<&mut Surf> {
        if let Some(p) = &mut self.pill
            && p.is(s)
        {
            return self.pill.as_mut();
        }
        if let Some(a) = self.auras.iter_mut().find(|a| a.surf.is(s)) {
            return Some(&mut a.surf);
        }
        self.marks.iter_mut().find(|m| m.surf.is(s)).map(|m| &mut m.surf)
    }

    fn read_client(&mut self, id: u64) -> PostAction {
        let mut lines = Vec::new();
        let mut closed = false;
        if let Some(c) = self.clients.get_mut(&id) {
            let mut chunk = [0u8; 4096];
            loop {
                match (&c.stream).read(&mut chunk) {
                    Ok(0) => {
                        closed = true;
                        break;
                    }
                    Ok(n) => c.buf.extend_from_slice(&chunk[..n]),
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(_) => {
                        closed = true;
                        break;
                    }
                }
            }
            while let Some(i) = c.buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = c.buf.drain(..=i).collect();
                lines.push(String::from_utf8_lossy(&line).into_owned());
            }
            if c.buf.len() > 1 << 20 {
                closed = true; // not our protocol
            }
        }
        for line in lines {
            match UiEvent::parse(&line) {
                Some(UiEvent::Ping) => {
                    let status = UiReply::Status {
                        phase: self.scene.model.phase.name().into(),
                    };
                    if let Some(c) = self.clients.get_mut(&id) {
                        let _ = writeln!(c.stream, "{}", status.to_line());
                    }
                }
                Some(ev) => self.event(&ev),
                None => {}
            }
        }
        if closed {
            self.clients.remove(&id);
            // An agent that vanished in the middle of work leaves nobody to finish the story.
            if self.clients.is_empty()
                && self.scene.model.in_charge()
                && self.child.is_none()
                && self.demo.is_none()
            {
                self.event(&UiEvent::Done {
                    ok: false,
                    summary: "The task ended without a result.".into(),
                    text: String::new(),
                    ms: 0,
                });
            }
        }
        self.wake();
        if closed {
            PostAction::Remove
        } else {
            PostAction::Continue
        }
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        s: &wl_surface::WlSurface,
        factor: i32,
    ) {
        if self.fractional.is_none()
            && let Some(surf) = self.surf_mut(s)
        {
            surf.scale = f64::from(factor);
            self.last_scale = f64::from(factor);
            self.dirty = true;
        }
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, s: &wl_surface::WlSurface, _: u32) {
        if let Some(surf) = self.surf_mut(s) {
            surf.frame_pending = None;
        }
    }
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        self.auras.clear(); // rebuilt for the new set of outputs on the next beat
    }
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        self.auras.clear();
    }
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        let s = layer.wl_surface().clone();
        if self.pill.as_ref().is_some_and(|p| p.is(&s)) {
            self.pill = None; // made again on the next beat if still wanted
        }
        self.auras.retain(|a| !a.surf.is(&s));
        self.marks.retain(|m| !m.surf.is(&s));
    }
    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        c: LayerSurfaceConfigure,
        _: u32,
    ) {
        let s = layer.wl_surface().clone();
        if let Some(surf) = self.surf_mut(&s) {
            surf.configured = true;
            if c.new_size.0 > 0 {
                surf.w = c.new_size.0;
            }
            if c.new_size.1 > 0 {
                surf.h = c.new_size.1;
            }
        }
        self.dirty = true;
        self.wake();
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        cap: Capability,
    ) {
        if cap == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seats.get_pointer(qh, &seat).ok();
        }
    }
    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        cap: Capability,
    ) {
        if cap == Capability::Pointer
            && let Some(p) = self.pointer.take()
        {
            p.release();
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl PointerHandler for App {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        const LEFT: u32 = 0x110;
        let now = self.now();
        for e in events {
            if !self.pill.as_ref().is_some_and(|p| p.is(&e.surface)) {
                continue;
            }
            let at = self.scene.hit(e.position.0 as f32, e.position.1 as f32, now);
            let debug = std::env::var_os("PARACHUTE_OVERLAY_DEBUG").is_some();
            if debug && !matches!(e.kind, PointerEventKind::Motion { .. }) {
                eprintln!(
                    "pointer {:?} at {:.0},{:.0} on {at:?}",
                    e.kind, e.position.0, e.position.1
                );
            }
            match e.kind {
                PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                    self.pointer_in = true;
                    self.scene.hover = at;
                }
                PointerEventKind::Leave { .. } => {
                    self.pointer_in = false;
                    self.scene.hover = None;
                    self.scene.pressed = None;
                }
                PointerEventKind::Press { button: LEFT, .. } => self.scene.pressed = at,
                PointerEventKind::Release { button: LEFT, .. } => {
                    let pressed = self.scene.pressed.take();
                    if let Some(c) = pressed
                        && at == Some(c)
                    {
                        let outs = self.scene.model.click(c, now);
                        self.handle_outs(outs);
                        if c == Control::End {
                            self.scene.hover = None;
                        }
                    }
                }
                _ => {}
            }
        }
        self.dirty = true;
        self.wake();
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

impl Dispatch<WpFractionalScaleV1, wl_surface::WlSurface> for App {
    fn event(
        app: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        surface: &wl_surface::WlSurface,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            let scale = f64::from(scale) / 120.0;
            if let Some(surf) = app.surf_mut(surface)
                && (surf.scale - scale).abs() > f64::EPSILON
            {
                surf.scale = scale;
                app.last_scale = scale;
                app.dirty = true;
            }
        }
    }
}

delegate_noop!(App: ignore WpFractionalScaleManagerV1);
delegate_noop!(App: ignore WpViewporter);
delegate_noop!(App: ignore WpViewport);
delegate_compositor!(App);
delegate_output!(App);
delegate_shm!(App);
delegate_seat!(App);
delegate_pointer!(App);
delegate_layer!(App);
delegate_registry!(App);

/// Bind the UI socket, or fail when another overlay already listens there.
fn bind_socket() -> Result<(UnixListener, PathBuf)> {
    let path =
        socket_path().context("no place for the UI socket: neither XDG_RUNTIME_DIR nor HOME is set")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    if UnixStream::connect(&path).is_ok() {
        bail!("the Parachute overlay is already running ({})", path.display());
    }
    std::fs::remove_file(&path).ok();
    let listener = UnixListener::bind(&path).with_context(|| format!("cannot bind {}", path.display()))?;
    listener.set_nonblocking(true)?;
    Ok((listener, path))
}

/// Watch Omarchy's theme directory; `None` when there is none.
fn theme_watch() -> Option<std::os::fd::OwnedFd> {
    use rustix::fs::inotify;
    let fd = inotify::init(inotify::CreateFlags::NONBLOCK | inotify::CreateFlags::CLOEXEC).ok()?;
    let flags = inotify::WatchFlags::CREATE
        | inotify::WatchFlags::MOVED_TO
        | inotify::WatchFlags::CLOSE_WRITE
        | inotify::WatchFlags::DELETE
        | inotify::WatchFlags::ATTRIB;
    let mut any = false;
    for dir in theme::omarchy_dirs() {
        any |= inotify::add_watch(&fd, &dir, flags).is_ok();
        let _ = inotify::add_watch(&fd, dir.join("theme"), flags);
    }
    any.then_some(fd)
}

/// Run the overlay until it is dismissed.
pub fn run(opts: Options) -> Result<()> {
    let (listener, socket) = bind_socket()?;
    let conn = Connection::connect_to_env().context("cannot reach the Wayland compositor")?;
    let (globals, queue) = registry_queue_init::<App>(&conn)?;
    let qh = queue.handle();
    let mut event_loop: EventLoop<'static, App> = EventLoop::try_new()?;
    let handle = event_loop.handle();
    WaylandSource::new(conn.clone(), queue)
        .insert(handle.clone())
        .map_err(|e| anyhow::anyhow!("cannot watch the Wayland socket: {e}"))?;

    let compositor = CompositorState::bind(&globals, &qh)?;
    let layer_shell = LayerShell::bind(&globals, &qh).context("the compositor has no wlr-layer-shell")?;
    let shm = Shm::bind(&globals, &qh)?;
    let pool = SlotPool::new((SURFACE_W * SURFACE_H * 4.0 * 4.0) as usize, &shm)?;

    let blur = hypr::install_layer_rules();
    let mut theme = theme::current();
    theme.font = hypr::mono_font();
    let mut scene = Scene::new(theme, blur);
    let reduce = hypr::animations_off() || theme::reduce_motion();
    scene.anim.reduce_motion = reduce;
    scene.anim.smooth = std::env::var("PARACHUTE_SMOOTH").is_ok_and(|v| v.trim() == "1");

    // Binding and unbinding Escape runs hyprctl; keep that off the frame loop, in order.
    let (esc_tx, esc_rx) = std::sync::mpsc::channel::<bool>();
    std::thread::spawn(move || {
        for bind in esc_rx {
            if bind {
                hypr::bind_escape();
            } else {
                hypr::unbind_escape();
            }
        }
    });

    let child = match &opts.assistant {
        Some(cmd) if !cmd.is_empty() => Some(
            Command::new(&cmd[0])
                .args(&cmd[1..])
                .stdin(Stdio::null())
                .spawn()
                .with_context(|| format!("cannot start {}", cmd[0]))?,
        ),
        _ => None,
    };

    let mut aura = AuraAnim::default();
    aura.reduce_motion = reduce;
    let mut app = App {
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &qh),
        compositor,
        shm,
        layer_shell,
        seats: SeatState::new(&globals, &qh),
        pool,
        fractional: globals.bind(&qh, 1..=1, ()).ok(),
        viewporter: globals.bind(&qh, 1..=1, ()).ok(),
        qh,
        handle: handle.clone(),
        timer: None,
        pointer: None,
        pointer_in: false,
        scene,
        aura,
        pill: None,
        auras: Vec::new(),
        marks: Vec::new(),
        px: None,
        mark_px: None,
        dirty: true,
        region: None,
        last_scale: 1.0,
        start: Instant::now(),
        clients: HashMap::new(),
        next_client: 0,
        socket,
        esc_bound: false,
        esc_tx,
        stopped_by_user: false,
        theme_reload_at: None,
        child,
        demo: opts.demo.then(|| demo::timeline().into_iter().peekable()),
        exit: false,
    };

    handle
        .insert_source(
            Generic::new(listener, Interest::READ, Mode::Level),
            |_, listener, app: &mut App| {
                while let Ok((stream, _)) = listener.accept() {
                    if stream.set_nonblocking(true).is_err() {
                        continue;
                    }
                    let Ok(reader) = stream.try_clone() else { continue };
                    let id = app.next_client;
                    app.next_client += 1;
                    app.clients.insert(
                        id,
                        Client {
                            stream,
                            buf: Vec::new(),
                        },
                    );
                    let added = app.handle.insert_source(
                        Generic::new(reader, Interest::READ, Mode::Level),
                        move |_, _, app: &mut App| Ok(app.read_client(id)),
                    );
                    if added.is_err() {
                        app.clients.remove(&id);
                    }
                }
                Ok(PostAction::Continue)
            },
        )
        .map_err(|e| anyhow::anyhow!("cannot watch the UI socket: {e}"))?;

    if let Some(fd) = theme_watch() {
        let _ = handle.insert_source(
            Generic::new(fd, Interest::READ, Mode::Level),
            |_, fd, app: &mut App| {
                let mut buf = [0u8; 4096];
                while rustix::io::read(&*fd, &mut buf).is_ok_and(|n| n > 0) {}
                // Omarchy rewrites many files on a switch; read once it has settled.
                app.theme_reload_at = Some(app.now() + 0.3);
                app.wake();
                Ok(PostAction::Continue)
            },
        );
    }

    if opts.assistant.is_some() || opts.open {
        app.event(&UiEvent::Open);
    }
    app.wake();
    while !app.exit {
        event_loop.dispatch(Duration::from_secs(1), &mut app)?;
    }

    if app.esc_bound {
        hypr::unbind_escape();
    }
    if let Some(mut child) = app.child.take() {
        let _ = rustix::process::kill_process(
            rustix::process::Pid::from_child(&child),
            rustix::process::Signal::TERM,
        );
        let _ = child.wait();
    }
    std::fs::remove_file(&app.socket).ok();
    Ok(())
}
