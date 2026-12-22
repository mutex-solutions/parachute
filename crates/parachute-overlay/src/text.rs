//! Text: shaped with cosmic-text once, kept as coverage masks, blended by the painter.
use crate::layout::Measure;
use cosmic_text::{Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache, Weight, Wrap};
use std::collections::HashMap;
use std::rc::Rc;

/// One rasterised piece of text: 8-bit coverage, `w` x `h` physical pixels.
#[derive(Debug, Default, Clone)]
pub struct TextMask {
    pub w: u32,
    pub h: u32,
    pub alpha: Vec<u8>,
}

#[derive(Hash, PartialEq, Eq)]
struct Key {
    text: String,
    size: u32,
    bold: bool,
    wrap: u32,
    lines: usize,
}

/// The font system and the mask cache.
pub struct Fonts {
    fs: FontSystem,
    swash: SwashCache,
    family: Option<String>,
    normal: Weight,
    bold: Weight,
    masks: HashMap<Key, Rc<TextMask>>,
}

/// Line height for a font size (both in the same unit).
pub fn line_height(size: f32) -> f32 {
    (size * 1.4).round()
}

impl Fonts {
    /// Scans the system fonts (about 20 ms warm).
    pub fn new(family: Option<&str>) -> Self {
        let mut f = Self {
            fs: FontSystem::new(),
            swash: SwashCache::new(),
            family: None,
            normal: Weight::NORMAL,
            bold: Weight::BOLD,
            masks: HashMap::new(),
        };
        f.set_family(family);
        f
    }

    /// Use this family (when installed) and pick the weights it really has, so
    /// a missing semibold never falls back to another typeface.
    pub fn set_family(&mut self, family: Option<&str>) {
        let weights: Vec<u16> = match family {
            Some(name) => self
                .fs
                .db()
                .faces()
                .filter(|f| {
                    f.style == cosmic_text::Style::Normal && f.families.iter().any(|(n, _)| n == name)
                })
                .map(|f| f.weight.0)
                .collect(),
            None => Vec::new(),
        };
        let nearest = |want: u16, fallback: Weight| {
            weights
                .iter()
                .min_by_key(|w| (i32::from(**w) - i32::from(want)).abs())
                .map_or(fallback, |w| Weight(*w))
        };
        self.normal = nearest(500, Weight::NORMAL);
        self.bold = nearest(650, Weight::BOLD);
        self.family = family.filter(|_| !weights.is_empty()).map(str::to_string);
        self.masks.clear();
    }

    /// Rasterise `text` at `size` physical pixels. With `wrap`, lines break at that width
    /// (physical pixels) and at most `max_lines` are kept.
    pub fn mask(
        &mut self,
        text: &str,
        size: f32,
        bold: bool,
        wrap: Option<f32>,
        max_lines: usize,
    ) -> Rc<TextMask> {
        let key = Key {
            text: text.to_string(),
            size: (size * 64.0) as u32,
            bold,
            wrap: wrap.map_or(0, |w| w.max(1.0) as u32),
            lines: max_lines,
        };
        if let Some(m) = self.masks.get(&key) {
            return m.clone();
        }
        if self.masks.len() > 400 {
            self.masks.clear();
        }
        let line = line_height(size);
        let mut buf = Buffer::new(&mut self.fs, Metrics::new(size, line));
        buf.set_wrap(
            &mut self.fs,
            if wrap.is_some() {
                Wrap::WordOrGlyph
            } else {
                Wrap::None
            },
        );
        buf.set_size(&mut self.fs, wrap, None);
        let family = match &self.family {
            Some(f) => Family::Name(f),
            None => Family::SansSerif,
        };
        let attrs = Attrs::new()
            .family(family)
            .weight(if bold { self.bold } else { self.normal });
        buf.set_text(&mut self.fs, text, attrs, Shaping::Advanced);
        buf.shape_until_scroll(&mut self.fs, false);
        let (mut w, mut lines) = (0.0f32, 0usize);
        for run in buf.layout_runs() {
            if lines < max_lines.max(1) {
                w = w.max(run.line_w);
                lines += 1;
            }
        }
        let (w, h) = (w.ceil() as u32 + 1, (lines.max(1) as f32 * line) as u32);
        let mut alpha = vec![0u8; (w * h) as usize];
        buf.draw(
            &mut self.fs,
            &mut self.swash,
            Color::rgba(255, 255, 255, 255),
            |x, y, gw, gh, c| {
                let a = c.a();
                if a == 0 {
                    return;
                }
                for yy in y..y + gh as i32 {
                    for xx in x..x + gw as i32 {
                        if xx >= 0 && yy >= 0 && (xx as u32) < w && (yy as u32) < h {
                            let i = (yy as u32 * w + xx as u32) as usize;
                            alpha[i] = alpha[i].max(a);
                        }
                    }
                }
            },
        );
        let mask = Rc::new(TextMask { w, h, alpha });
        self.masks.insert(key, mask.clone());
        mask
    }
}

/// Measures in logical pixels for a surface at `scale`.
pub struct Scaled<'a> {
    pub fonts: &'a mut Fonts,
    pub scale: f32,
}

impl Measure for Scaled<'_> {
    fn width(&mut self, text: &str, size: f32, bold: bool) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        self.fonts.mask(text, size * self.scale, bold, None, 1).w as f32 / self.scale
    }

    fn wrapped_height(&mut self, text: &str, size: f32, width: f32, max_lines: usize) -> f32 {
        self.fonts
            .mask(
                text,
                size * self.scale,
                false,
                Some(width * self.scale),
                max_lines,
            )
            .h as f32
            / self.scale
    }
}
