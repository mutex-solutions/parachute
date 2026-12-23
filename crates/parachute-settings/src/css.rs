//! The window's stylesheet, generated from the theme: libadwaita's colours are replaced
//! with the Omarchy palette, corners follow Hyprland's rounding, and the font is the
//! desktop's. No GTK here, so it is testable anywhere.

use parachute_config::theme::{Rgb, Theme};

/// Corner radii derived from Hyprland's `decoration:rounding` (Omarchy's default is 0:
/// square corners everywhere).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    pub rounding: u32,
}

impl Shape {
    /// Cards and lists.
    pub fn card(self) -> u32 {
        self.rounding.min(14)
    }
    /// Buttons and fields.
    pub fn control(self) -> u32 {
        self.rounding.min(8)
    }
}

/// Black or white, whichever reads better on `bg`.
pub fn ink_on(bg: Rgb) -> Rgb {
    if bg.luma() > 0.55 {
        Rgb(0x14, 0x14, 0x18)
    } else {
        Rgb(0xff, 0xff, 0xff)
    }
}

/// The accent as text on the window background: pushed away from the background until it
/// is readable (a pale accent on a light theme, a dark one on a dark theme).
pub fn accent_text(t: &Theme) -> Rgb {
    let mut c = t.accent;
    let target = if t.dark { Rgb(255, 255, 255) } else { Rgb(0, 0, 0) };
    let mut i = 0;
    while contrast(c, t.background) < 4.6 && i < 24 {
        c = c.mix(target, 0.05);
        i += 1;
    }
    c
}

/// WCAG relative luminance of a colour.
fn luminance(c: Rgb) -> f32 {
    let lin = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.0) + 0.7152 * lin(c.1) + 0.0722 * lin(c.2)
}

/// WCAG contrast ratio of two colours, 1.0 to 21.0.
pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// The opacity for secondary text: `least`, raised in steps until the theme's foreground at
/// that opacity reads at 4.5:1 on `on` (a theme with a soft foreground needs more of it).
pub fn readable_alpha(t: &Theme, on: Rgb, least: f32) -> f32 {
    let mut alpha = least;
    while alpha < 1.0 && contrast(on.mix(t.foreground, alpha), on) < 4.5 {
        alpha += 0.02;
    }
    alpha.min(1.0)
}

/// The colour of titles and row labels: the theme's foreground, or a brighter step of it
/// when the foreground is a soft one (below 10:1 on the background, as in tokyo-night), so
/// titles stand above the text under them by more than weight.
pub fn title_ink(t: &Theme) -> Rgb {
    if contrast(t.foreground, t.background) >= 10.0 {
        return t.foreground;
    }
    let away = if t.dark { Rgb(255, 255, 255) } else { Rgb(0, 0, 0) };
    t.foreground.mix(away, 0.3)
}

/// The whole stylesheet.
pub fn css(t: &Theme, shape: Shape, reduce_motion: bool) -> String {
    let (bg, fg) = (t.background, t.foreground);
    let shade = if t.dark { Rgb(0, 0, 0) } else { fg };
    let sidebar = bg;
    let raised = bg.mix(fg, 0.07);
    let accent_fg = ink_on(t.accent);
    let accent_text = accent_text(t);
    let vars = [
        ("window-bg-color", bg.hex()),
        ("window-fg-color", fg.hex()),
        (
            "view-bg-color",
            bg.mix(shade, if t.dark { 0.12 } else { 0.0 }).hex(),
        ),
        ("view-fg-color", fg.hex()),
        ("headerbar-bg-color", bg.hex()),
        ("headerbar-fg-color", fg.hex()),
        ("headerbar-border-color", fg.hex()),
        ("headerbar-backdrop-color", bg.hex()),
        ("headerbar-shade-color", "transparent".into()),
        ("sidebar-bg-color", sidebar.hex()),
        ("sidebar-fg-color", fg.hex()),
        ("sidebar-backdrop-color", sidebar.hex()),
        ("sidebar-shade-color", "transparent".into()),
        ("sidebar-border-color", fg.rgba(0.10)),
        ("card-bg-color", fg.rgba(0.045)),
        ("card-fg-color", fg.hex()),
        ("card-shade-color", fg.rgba(0.08)),
        ("dialog-bg-color", raised.hex()),
        ("dialog-fg-color", fg.hex()),
        ("popover-bg-color", raised.hex()),
        ("popover-fg-color", fg.hex()),
        ("popover-shade-color", fg.rgba(0.08)),
        ("accent-bg-color", t.accent.hex()),
        ("accent-fg-color", accent_fg.hex()),
        ("accent-color", accent_text.hex()),
        ("destructive-bg-color", t.red.hex()),
        ("destructive-fg-color", ink_on(t.red).hex()),
        ("destructive-color", t.red.hex()),
        ("success-bg-color", t.green.hex()),
        ("success-fg-color", ink_on(t.green).hex()),
        ("success-color", t.green.hex()),
        ("warning-bg-color", t.yellow.hex()),
        ("warning-fg-color", ink_on(t.yellow).hex()),
        ("warning-color", t.yellow.hex()),
        ("error-bg-color", t.red.hex()),
        ("error-fg-color", ink_on(t.red).hex()),
        ("error-color", t.red.hex()),
    ];
    let mut out = String::new();
    // libadwaita before 1.6 reads named colours; 1.6 and later read CSS variables.
    for (name, value) in &vars {
        out.push_str(&format!("@define-color {} {value};\n", name.replace('-', "_")));
    }
    out.push_str(":root {\n");
    for (name, value) in &vars {
        out.push_str(&format!("  --{name}: {value};\n"));
    }
    out.push_str(&format!("  --window-radius: {}px;\n}}\n", shape.rounding.min(16)));
    let font = t
        .font
        .as_deref()
        .map(|f| format!("font-family: \"{}\", monospace;", f.replace('"', "")))
        .unwrap_or_default();
    let (card, control) = (shape.card(), shape.control());
    let motion = if reduce_motion {
        "* { transition: none; animation: none; }"
    } else {
        ""
    };
    // Design tokens (LAB/design/tokens.md): supporting text at 76 % (88 % on light themes, to
    // keep 4.5:1), hints at 55 %, hairline 12 %, fills 9/15/22 %.
    out.push_str(&format!(
        r#"
{motion}
window.parachute {{ {font} font-size: 13px; border-radius: {window}px; box-shadow: none; outline: none; }}
window.parachute, window.parachute .content-pane {{ background-color: {bg}; color: {fg}; }}
window.parachute headerbar {{ background: transparent; box-shadow: none; border: none; min-height: 0; }}
window.parachute .sidebar-pane {{ background-color: {bg}; border-right: 1px solid {hairline}; }}

/* Sidebar */
.parachute .brand-title {{ color: {title}; font-weight: 700; font-size: 1.3em; }}
.parachute .nav {{ background: transparent; padding: 0 10px; }}
.parachute .nav row {{ border-radius: {control}px; padding: 0; margin: 0; color: {fg2}; }}
.parachute .nav row:hover {{ background-color: {fill}; }}
.parachute .nav row:selected {{ background-color: {selected}; color: {fg}; }}
.parachute .nav row label {{ font-size: 1.08em; }}
.parachute .foot {{ color: {fg2}; font-size: 12px; }}

/* Pages */
.parachute .page-title {{ color: {title}; font-size: 1.45em; font-weight: 700; }}
.parachute .page-help {{ color: {fg2}; font-size: 1.0em; }}
.parachute .group-title {{ color: {accent_text}; font-size: 1.0em; font-weight: 700; }}
.parachute .also {{ color: {fg2}; font-size: 12px; }}
.parachute list.flat {{ background: transparent; border: none; box-shadow: none; }}
.parachute list.flat > row {{ background: transparent; border-bottom: 1px solid {hairline}; padding: 7px 0; margin: 0; outline: none; border-radius: 0; }}
.parachute list.flat > row:hover, .parachute list.flat > row:active {{ background: transparent; }}
.parachute list.flat > row > box.header {{ margin-left: 0; margin-right: 0; padding: 0; }}
.parachute row .title {{ color: {title}; font-weight: 700; font-size: 1.1em; }}
.parachute row .subtitle {{ color: {fg2}; font-size: 12px; font-weight: 400; opacity: 1; }}
.parachute row.overridden .subtitle {{ color: {warn}; }}
.parachute row.result-bad .subtitle {{ color: {red}; }}

/* Controls: flat, square with the desktop, filled with the foreground at 9 %. */
.parachute entry, .parachute passwordentry, .parachute dropdown > button, .parachute button, .parachute spinbutton {{ border-radius: {control}px; box-shadow: none; outline: none; }}
.parachute entry, .parachute passwordentry {{ background-color: {fill}; border: 1px solid {hairline}; min-height: 36px; padding: 0 12px; color: {fg}; }}
.parachute entry:focus-within, .parachute passwordentry:focus-within {{ border-color: {accent}; background-color: {fill_hover}; }}
.parachute entry.keys > text {{ caret-color: transparent; }}
.parachute row .suffixes {{ margin-left: 10px; }}
.parachute entry.error, .parachute entry.error:focus-within {{ border-color: {red}; color: {red}; }}
.parachute entry > text > placeholder, .parachute passwordentry > text > placeholder {{ color: {hint}; opacity: 1; }}
.parachute dropdown > button, .parachute button.flat-line {{ background-color: {fill}; border: 1px solid {hairline}; min-height: 36px; padding: 0 14px; color: {fg}; font-weight: 500; }}
.parachute dropdown > button:hover, .parachute button.flat-line:hover {{ background-color: {fill_hover}; }}
.parachute dropdown > button:active, .parachute button.flat-line:active {{ background-color: {fill_press}; }}
.parachute button.primary {{ background-color: {accent}; color: {accent_fg}; border: 1px solid {accent}; min-height: 36px; padding: 0 18px; font-weight: 700; }}
.parachute button.primary:hover {{ filter: brightness(1.1); }}
.parachute button.primary:disabled {{ filter: saturate(0.5) opacity(0.7); }}
.parachute button.icon {{ background: transparent; border: none; min-width: 36px; min-height: 36px; padding: 0; color: {fg2}; font-size: 14px; }}
.parachute button.icon:hover {{ background-color: {fill_hover}; color: {red}; }}
.parachute popover > contents {{ {font} background-color: {raised}; color: {fg}; border: 1px solid {line_strong}; border-radius: {control}px; box-shadow: 0 8px 24px rgba(0,0,0,0.35); padding: 4px; }}
.parachute popover > arrow {{ background-color: {raised}; border: 1px solid {line_strong}; }}
.parachute popover listview > row, .parachute popover modelbutton {{ border-radius: {control}px; padding: 6px 10px; }}
.parachute popover listview > row:hover, .parachute popover listview > row:selected {{ background-color: {fill_hover}; }}
.parachute .segments button {{ min-width: 58px; min-height: 34px; padding: 0 10px; background-color: {fill}; border: 1px solid {hairline}; box-shadow: none; color: {fg2}; font-weight: 500; }}
.parachute .segments button:hover {{ background-color: {fill_hover}; }}
.parachute .segments button:checked {{ background-color: {accent}; color: {accent_fg}; border-color: {accent}; font-weight: 700; }}
.parachute switch {{ border-radius: {switch}px; background-color: {fill}; border: 1px solid {switch_line}; min-width: 44px; min-height: 22px; padding: 2px; outline: none; }}
.parachute switch:checked {{ background-color: {accent_soft}; border-color: {accent}; }}
.parachute switch > slider {{ border-radius: {switch}px; background-color: {switch_line}; box-shadow: none; min-width: 18px; min-height: 18px; margin: 0; border: none; }}
.parachute switch:checked > slider {{ background-color: {accent}; }}
.parachute .result-ok-text {{ color: {green}; }}

/* Setup: one screen, the test button always in view. */
.parachute .setup-section {{ border-bottom: 1px solid {hairline}; padding-bottom: 14px; }}
.parachute .setup-section:last-child {{ border-bottom: none; padding-bottom: 0; }}
.parachute .field-title {{ color: {title}; font-weight: 600; }}
.parachute .field-hint {{ color: {fg2}; font-size: 12px; }}
.parachute .field-hint.bad, .parachute .setup-result.bad {{ color: {red}; }}
.parachute .setup-result {{ color: {fg2}; font-weight: 600; }}
.parachute .setup-result.ok {{ color: {green}; }}
.parachute .test-bar {{ border-top: 1px solid {hairline}; padding: 12px 32px; }}
.parachute menubutton > button {{ background-color: {fill}; border: 1px solid {hairline}; min-height: 36px; min-width: 36px; padding: 0; color: {fg}; }}
.parachute .linked > entry {{ border-top-right-radius: 0; border-bottom-right-radius: 0; border-right: none; }}
.parachute .linked > menubutton > button {{ border-top-left-radius: 0; border-bottom-left-radius: 0; }}
.parachute .models {{ background: transparent; }}
.parachute .models > row {{ padding: 7px 10px; border-radius: {control}px; }}
.parachute .models > row label {{ font-size: 13px; }}
.parachute .models > row label.current {{ color: {accent_text}; font-weight: 700; }}
.parachute .models > row:hover {{ background-color: {fill_hover}; }}

/* Look preview, self-test */
.parachute .hero {{ border-radius: {card}px; border: 1px solid {hairline}; }}
.parachute .console {{ background-color: {console}; border: 1px solid {hairline}; border-radius: {card}px; }}
.parachute .console textview, .parachute .console textview > text {{ background: transparent; color: {fg2}; }}
.parachute .check-ok {{ color: {green}; }}
.parachute .check-bad {{ color: {red}; }}
.parachute .check-warn {{ color: {warn}; }}
.parachute .check-skip {{ color: {fg3}; }}
.parachute .check-name {{ color: {title}; font-weight: 700; font-size: 1.08em; }}
.parachute .check-detail {{ color: {fg2}; font-size: 12px; }}
.parachute .check-mark {{ font-size: 1.15em; font-weight: 700; }}
.parachute list.checks > row {{ padding: 10px 0; }}
.parachute .result-line {{ color: {title}; font-size: 1.15em; font-weight: 700; padding: 8px 0; }}
.parachute .result-line.good {{ color: {green}; }}
.parachute .result-line.warn {{ color: {warn}; }}
.parachute .result-line.bad {{ color: {red}; }}
.parachute .empty {{ color: {fg2}; border: 1px dashed {line_strong}; border-radius: {control}px; padding: 18px 16px; }}
.parachute .unit {{ color: {hint}; font-size: 12px; }}
.parachute .command {{ background-color: {keycap}; border: 1px solid {hairline}; border-radius: {control}px; padding: 4px 9px; font-size: 12px; font-family: monospace; color: {fg}; }}
.parachute button.quiet {{ background: transparent; border: none; min-height: 32px; padding: 0 10px; color: {accent_text}; font-size: 12px; font-weight: 500; }}
.parachute button.quiet:hover {{ background-color: {fill_hover}; }}
.parachute button:focus-visible, .parachute switch:focus-visible {{ outline: 2px solid {accent}; outline-offset: 2px; }}
.parachute .notice {{ border: 1px solid {warn}; border-radius: {control}px; padding: 8px 8px 8px 14px; }}
.parachute .notice > label {{ color: {warn}; font-weight: 600; }}
.parachute label.clash {{ border: 1px solid {warn}; border-radius: {control}px; color: {warn}; font-weight: 600; padding: 10px 14px; }}
.parachute entry.has-default > text > placeholder {{ color: {fg}; opacity: 1; }}

/* Key bindings: the keys as keycaps. */
.parachute .keycap {{ background-color: {keycap}; border: 1px solid {line_strong}; border-bottom-width: 2px; border-radius: {control}px; padding: 2px 9px; min-height: 22px; font-size: 12px; color: {fg}; }}
.parachute .keycap.unset {{ border-style: dashed; color: {fg2}; }}
.parachute toast {{ background-color: {raised}; color: {fg}; border: 1px solid {line_strong}; border-radius: {control}px; box-shadow: 0 6px 18px rgba(0,0,0,0.28); }}
.parachute scrollbar {{ background: transparent; }}
.parachute scrollbar slider {{ border-radius: {control}px; background-color: {fill_press}; min-width: 5px; }}
.parachute tooltip {{ background-color: {raised}; color: {fg}; border: 1px solid {line_strong}; border-radius: {control}px; }}
"#,
        window = shape.rounding.min(16),
        switch = if shape.rounding == 0 { 0 } else { 12 },
        bg = bg.hex(),
        fg = fg.hex(),
        title = title_ink(t).hex(),
        fg2 = fg.rgba(readable_alpha(t, bg, if t.dark { 0.76 } else { 0.88 })),
        fg3 = fg.rgba(0.55),
        // Placeholders: an example, quieter than a value but still 4.5:1 on the field.
        hint = fg.rgba(readable_alpha(t, bg.mix(fg, 0.09), 0.6)),
        switch_line = fg.rgba(0.55),
        keycap = fg.rgba(0.08),
        hairline = fg.rgba(if t.dark { 0.12 } else { 0.14 }),
        line_strong = fg.rgba(0.26),
        fill = fg.rgba(0.09),
        fill_hover = fg.rgba(0.15),
        fill_press = fg.rgba(0.22),
        selected = if t.selection == bg { fg.rgba(0.12) } else { t.selection.hex() },
        accent = t.accent.hex(),
        accent_soft = t.accent.rgba(0.28),
        accent_fg = accent_fg.hex(),
        accent_text = accent_text.hex(),
        red = t.red.hex(),
        green = if t.dark { t.green } else { t.green.mix(Rgb(0, 0, 0), 0.25) }.hex(),
        warn = if t.dark { t.yellow } else { t.yellow.mix(Rgb(0, 0, 0), 0.35) }.hex(),
        console = bg.mix(shade, if t.dark { 0.3 } else { 0.04 }).hex(),
        raised = raised.hex(),
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stylesheet_uses_the_theme() {
        let t = Theme::from_colors_toml(
            "accent = \"#bd93f9\"\nbackground = \"#282a36\"\nforeground = \"#f8f8f2\"\n",
            "dracula",
            false,
        );
        let css = css(&t, Shape { rounding: 0 }, false);
        assert!(css.contains("@define-color window_bg_color #282a36;"));
        assert!(css.contains("--accent-bg-color: #bd93f9;"));
        assert!(css.contains("border-radius: 0px"));
        assert!(css.contains("font-size: 13px"));
        assert!(!css.contains("animation: none"));
        assert!(super::css(&t, Shape { rounding: 30 }, true).contains("animation: none"));
        // Every brace opened is closed.
        assert_eq!(css.matches('{').count(), css.matches('}').count());
    }

    #[test]
    fn ink_and_accent_stay_readable() {
        assert_eq!(ink_on(Rgb(255, 255, 200)), Rgb(0x14, 0x14, 0x18));
        assert_eq!(ink_on(Rgb(20, 20, 80)), Rgb(255, 255, 255));
        let light = Theme::from_colors_toml("background = \"#ffffff\"\naccent = \"#ffee99\"\n", "x", false);
        let a = accent_text(&light);
        assert!((a.luma() - light.background.luma()).abs() >= 0.35);
        assert_eq!(Shape { rounding: 20 }.control(), 8);
        // A soft foreground gets brighter titles; a strong one is used as it is.
        let tokyo =
            Theme::from_colors_toml("background = \"#1a1b26\"\nforeground = \"#a9b1d6\"\n", "x", false);
        assert!(contrast(title_ink(&tokyo), tokyo.background) > contrast(tokyo.foreground, tokyo.background));
        let dracula =
            Theme::from_colors_toml("background = \"#282a36\"\nforeground = \"#f8f8f2\"\n", "x", false);
        assert_eq!(title_ink(&dracula), dracula.foreground);
        // Secondary text and placeholders keep 4.5:1 on soft-foreground and light themes.
        for (bg, fg) in [
            ("#1a1b26", "#a9b1d6"),
            ("#eff1f5", "#4c4f69"),
            ("#282a36", "#f8f8f2"),
        ] {
            let t = Theme::from_colors_toml(
                &format!("background = \"{bg}\"\nforeground = \"{fg}\"\n"),
                "x",
                bg == "#eff1f5",
            );
            let field = t.background.mix(t.foreground, 0.09);
            for (on, least) in [(t.background, 0.76), (field, 0.6)] {
                let a = readable_alpha(&t, on, least);
                assert!(a >= least && a <= 1.0);
                assert!(contrast(on.mix(t.foreground, a), on) >= 4.5, "{bg} {a}");
            }
        }
    }
}
