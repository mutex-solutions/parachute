//! "Mic level now": a 24-segment meter of the default microphone, green with the last
//! four segments amber. It records only while it is on screen, through `parec` (the
//! PulseAudio/PipeWire recorder), and keeps nothing.

use super::Ctx;
use adw::prelude::*;
use gtk::cairo;
use std::cell::RefCell;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

const SEGMENTS: u32 = 24;
const AMBER_FROM: u32 = 20;

/// How many segments a peak sample lights: -54 dB and below is none, -6 dB and above all.
pub fn segments(peak: i16) -> u32 {
    if peak == 0 {
        return 0;
    }
    let db = 20.0 * (f64::from(peak.unsigned_abs()) / 32768.0).log10();
    let lit = ((db + 54.0) / 48.0 * f64::from(SEGMENTS)).round();
    lit.clamp(0.0, f64::from(SEGMENTS)) as u32
}

/// Start the recorder; a thread turns its samples into a segment count in `level`.
fn start(level: &Arc<AtomicU32>) -> Option<Child> {
    let mut cmd = Command::new("parec");
    cmd.args([
        "--format=s16le",
        "--rate=16000",
        "--channels=1",
        "--latency-msec=40",
    ]);
    // A PulseAudio source name, to meter another input than the default (used by tests).
    if let Some(device) = std::env::var_os("PARACHUTE_METER_DEVICE").filter(|d| !d.is_empty()) {
        cmd.arg("--device").arg(device);
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let level = level.clone();
    std::thread::spawn(move || {
        // 50 ms of 16 kHz mono 16-bit audio.
        let mut buf = [0u8; 1600];
        while out.read_exact(&mut buf).is_ok() {
            let peak = buf
                .iter()
                .step_by(2)
                .zip(buf.iter().skip(1).step_by(2))
                .map(|(lo, hi)| i16::from_le_bytes([*lo, *hi]).saturating_abs())
                .max()
                .unwrap_or(0);
            // Fall slowly so the eye can follow it.
            let now = segments(peak);
            let before = level.load(Ordering::Relaxed);
            level.store(now.max(before.saturating_sub(1)), Ordering::Relaxed);
        }
        level.store(0, Ordering::Relaxed);
    });
    Some(child)
}

fn rgb(c: parachute_config::theme::Rgb) -> (f64, f64, f64) {
    (
        f64::from(c.0) / 255.0,
        f64::from(c.1) / 255.0,
        f64::from(c.2) / 255.0,
    )
}

/// The row with the meter.
pub fn row(ctx: &Rc<Ctx>) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title("Mic level now")
        .subtitle("live · default input · say something")
        .use_markup(false)
        .focusable(false)
        .build();
    let area = gtk::DrawingArea::builder()
        .content_width(24 * 5 + 23 * 3)
        .content_height(12)
        .valign(gtk::Align::Center)
        .build();
    row.add_suffix(&area);
    ctx.paints(&area);
    let level = Arc::new(AtomicU32::new(0));
    {
        let (level, weak) = (level.clone(), Rc::downgrade(ctx));
        area.set_draw_func(move |_, cr: &cairo::Context, w, h| {
            let Some(ctx) = weak.upgrade() else { return };
            let theme = ctx.theme.borrow();
            let lit = level.load(Ordering::Relaxed);
            let (w, h) = (f64::from(w), f64::from(h));
            let gap = 3.0;
            let seg = (w - gap * f64::from(SEGMENTS - 1)) / f64::from(SEGMENTS);
            for i in 0..SEGMENTS {
                let (r, g, b) = rgb(if i < AMBER_FROM { theme.green } else { theme.yellow });
                if i < lit {
                    cr.set_source_rgb(r, g, b);
                } else {
                    let (r, g, b) = rgb(theme.foreground);
                    cr.set_source_rgba(r, g, b, 0.16);
                }
                cr.rectangle(f64::from(i) * (seg + gap), 0.0, seg, h);
                let _ = cr.fill();
            }
        });
    }
    // Record only while the meter is on screen.
    let child: Rc<RefCell<Option<Child>>> = Rc::default();
    {
        let (child, level, row) = (child.clone(), level.clone(), row.clone());
        area.connect_map(move |_| {
            if child.borrow().is_some() {
                return;
            }
            let started = start(&level);
            if started.is_none() {
                row.set_subtitle("needs the parec command (pipewire-pulse) to show the level");
            }
            child.replace(started);
        });
    }
    area.connect_unmap(move |_| {
        if let Some(mut c) = child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    });
    area.add_tick_callback(|area, _| {
        if area.is_mapped() {
            area.queue_draw();
        }
        gtk::glib::ControlFlow::Continue
    });
    row
}

#[cfg(test)]
mod tests {
    use super::segments;

    #[test]
    fn peaks_become_segments() {
        assert_eq!(segments(0), 0);
        assert_eq!(segments(i16::MAX), 24);
        assert_eq!(segments(i16::MIN), 24);
        assert!(segments(40) <= 1);
        let mid = segments(1000);
        assert!((8..=16).contains(&mid), "{mid}");
    }
}
