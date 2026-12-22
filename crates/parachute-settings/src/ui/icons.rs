//! The sidebar's line icons: one family, drawn on a 24-unit grid with a 1.8 stroke and
//! round caps, in the theme's accent colour. The paths are Parachute's own (the design
//! mock's icon set).

use gtk::{gdk, glib};
use parachute_config::theme::Rgb;

const PATHS: &[(&str, &str)] = &[
    (
        "setup",
        r#"<path d="M4 7h9M17 7h3M4 17h3M11 17h9"/><circle cx="15" cy="7" r="2"/><circle cx="9" cy="17" r="2"/>"#,
    ),
    (
        "model",
        r#"<rect x="6" y="6" width="12" height="12" rx="2.5"/><path d="M9.5 3v3M14.5 3v3M9.5 18v3M14.5 18v3M3 9.5h3M3 14.5h3M18 9.5h3M18 14.5h3"/>"#,
    ),
    (
        "checker",
        r#"<path d="M12 3l7 2.8v5.4c0 4.4-2.9 7.9-7 9.8-4.1-1.9-7-5.4-7-9.8V5.8z"/><path d="M8.8 12l2.3 2.3 4.2-4.6"/>"#,
    ),
    (
        "voice",
        r#"<rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5.5 11.5a6.5 6.5 0 0 0 13 0M12 18v3"/>"#,
    ),
    (
        "turns",
        r#"<path d="M3 12h1.5M7.5 8v8M12 4.5v15M16.5 9v6M21 12h-1.5"/>"#,
    ),
    (
        "keys",
        r#"<rect x="3" y="6" width="18" height="12" rx="2"/><path d="M7 10h.01M11 10h.01M15 10h.01M8 14h8"/>"#,
    ),
    (
        "look",
        r#"<circle cx="12" cy="12" r="8.5"/><path d="M12 3.5v17M12 7.5a4.5 4.5 0 0 1 0 9"/>"#,
    ),
    (
        "apps",
        r#"<rect x="4" y="4" width="6.5" height="6.5" rx="1.5"/><rect x="13.5" y="4" width="6.5" height="6.5" rx="1.5"/><rect x="4" y="13.5" width="6.5" height="6.5" rx="1.5"/><rect x="13.5" y="13.5" width="6.5" height="6.5" rx="1.5"/>"#,
    ),
    (
        "assist",
        r#"<circle cx="12" cy="12" r="3.5"/><path d="M12 3v3M12 18v3M3 12h3M18 12h3"/>"#,
    ),
    ("selftest", r#"<path d="M3 12h4l2.5-6 4 12 2.5-6h5"/>"#),
    (
        "about",
        r#"<circle cx="12" cy="12" r="8.5"/><path d="M12 11v5.5M12 7.6v.01"/>"#,
    ),
];

/// The icon `name` in `colour`, rendered large enough to stay sharp on a dense screen.
/// `None` for an unknown name, or when this system cannot read SVG.
pub fn texture(name: &str, colour: Rgb) -> Option<gdk::Texture> {
    let body = PATHS.iter().find(|(n, _)| *n == name)?.1;
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 24 24" fill="none" stroke="{}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#,
        colour.hex()
    );
    gdk::Texture::from_bytes(&glib::Bytes::from_owned(svg.into_bytes())).ok()
}
