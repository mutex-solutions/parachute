//! Drift: the smoky gradient inside and around the pill (design tokens, section 4).
//!
//! Domain-warped simplex noise mapped to four colours, masked by a plume that
//! starts at the mark. Evaluated on the CPU on a coarse grid (one cell per 4
//! logical pixels); the painter scales it up. Pure: same input, same pixels.
use crate::spring::smoothstep;
use crate::theme::Rgb;

/// Grid pitch in logical pixels.
pub const CELL: f32 = 4.0;
/// The noise is sampled on every this-many-th cell.
const NOISE_STEP: usize = 2;
/// How far the halo reaches outside the pill, logical pixels.
pub const MARGIN: f32 = 28.0;
/// Halo and shadow never exceed this alpha, so Hyprland's `ignore_alpha = 0.3` leaves them unblurred.
pub const MAX_OUTSIDE_ALPHA: f32 = 0.27;

fn hash(i: i32, j: i32) -> u32 {
    let mut h = (i as u32).wrapping_mul(0x27d4_eb2d) ^ (j as u32).wrapping_mul(0x1656_67b1);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^ (h >> 12)
}

fn corner(i: i32, j: i32, x: f32, y: f32) -> f32 {
    let t = 0.5 - x * x - y * y;
    if t <= 0.0 {
        return 0.0;
    }
    const D: f32 = std::f32::consts::FRAC_1_SQRT_2;
    const G: [(f32, f32); 8] = [
        (1.0, 0.0),
        (-1.0, 0.0),
        (0.0, 1.0),
        (0.0, -1.0),
        (D, D),
        (-D, D),
        (D, -D),
        (-D, -D),
    ];
    let g = G[(hash(i, j) & 7) as usize];
    let t2 = t * t;
    t2 * t2 * (g.0 * x + g.1 * y)
}

/// 2-D simplex noise, about -1..1.
pub fn snoise(x: f32, y: f32) -> f32 {
    const F2: f32 = 0.366_025_42;
    const G2: f32 = 0.211_324_87;
    let s = (x + y) * F2;
    let (i, j) = ((x + s).floor(), (y + s).floor());
    let t = (i + j) * G2;
    let (x0, y0) = (x - (i - t), y - (j - t));
    let (i1, j1) = if x0 > y0 { (1, 0) } else { (0, 1) };
    let (x1, y1) = (x0 - i1 as f32 + G2, y0 - j1 as f32 + G2);
    let (x2, y2) = (x0 - 1.0 + 2.0 * G2, y0 - 1.0 + 2.0 * G2);
    let (i, j) = (i as i32, j as i32);
    70.0 * (corner(i, j, x0, y0) + corner(i + i1, j + j1, x1, y1) + corner(i + 1, j + 1, x2, y2))
}

/// Fractal noise: `octaves` layers, each half as strong and twice as fine.
pub fn fbm(mut x: f32, mut y: f32, octaves: u32) -> f32 {
    let (mut sum, mut amp) = (0.0, 0.5);
    for _ in 0..octaves {
        sum += amp * snoise(x, y);
        x = x * 2.02 + 17.1;
        y = y * 2.02 + 3.7;
        amp *= 0.5;
    }
    sum
}

/// The density noise of the reference shader (`fbm3`): three octaves that fall off fast, so the
/// smoke billows instead of marbling.
fn fbm_soft(mut x: f32, mut y: f32) -> f32 {
    let (mut sum, mut amp) = (0.0, 0.62);
    for _ in 0..3 {
        sum += amp * snoise(x, y);
        x = x * 1.9 + 17.1;
        y = y * 1.9 + 3.7;
        amp *= 0.32;
    }
    sum
}

/// The animated inputs. `ph`, `fl` and `bandp` are integrated by the caller.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params {
    pub intensity: f32,
    pub reach: f32,
    pub warp: f32,
    pub band: f32,
    pub calm: f32,
    pub ph: f32,
    pub fl: f32,
    pub bandp: f32,
    /// The travelling crest on the rim while working: phase 0..1 and amount 0..1.
    pub trav: f32,
    pub trav_a: f32,
    pub pal: [Rgb; 4],
    pub light: bool,
}

/// The pill the smoke lives in, logical pixels. The origin is the pill's top-left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    pub w: f32,
    pub h: f32,
    pub radius: f32,
    /// Centre of the mark (the knot of the smoke).
    pub mark: (f32, f32),
    /// Peak alpha of the drop shadow.
    pub shadow: f32,
    /// The quiet zone: bounds of the text and the meta (x0, y0, x1, y1). Smoke all but leaves it.
    pub text: (f32, f32, f32, f32),
}

/// Signed distance to a rounded rectangle at the origin with size `w` x `h` (negative inside).
pub fn sd_round_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let r = r.min(w / 2.0).min(h / 2.0);
    let qx = (x - w / 2.0).abs() - w / 2.0 + r;
    let qy = (y - h / 2.0).abs() - h / 2.0 + r;
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

/// The three coarse layers of one frame, premultiplied RGBA.
#[derive(Debug, Default, Clone)]
pub struct Field {
    pub cols: usize,
    pub rows: usize,
    /// Smoke as seen inside the pill.
    pub inside: Vec<[u8; 4]>,
    /// Halo over shadow, as seen outside the pill.
    pub halo: Vec<[u8; 4]>,
    /// The lit rim colour.
    pub rim: Vec<[u8; 4]>,
    /// Scratch: the warp noise on its coarser grid.
    noise: Vec<[f32; 5]>,
}

fn px(c: Rgb, a: f32) -> [u8; 4] {
    let a = a.clamp(0.0, 1.0);
    let q = |v: f32| (v.clamp(0.0, 1.0) * a * 255.0 + 0.5) as u8;
    [q(c[0]), q(c[1]), q(c[2]), (a * 255.0 + 0.5) as u8]
}

fn mix3(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

impl Field {
    /// Cell (0,0) sits at pill coordinates (-MARGIN, -MARGIN).
    pub fn size_for(w: f32, h: f32) -> (usize, usize) {
        (
            ((w + 2.0 * MARGIN) / CELL).ceil() as usize + 2,
            ((h + 2.0 * MARGIN) / CELL).ceil() as usize + 2,
        )
    }

    /// Evaluate the recipe for one frame.
    pub fn render(&mut self, s: &Shape, p: &Params, a_in: f32, a_out: f32) {
        let (cols, rows) = Self::size_for(s.w, s.h);
        self.cols = cols;
        self.rows = rows;
        for layer in [&mut self.inside, &mut self.halo, &mut self.rim] {
            layer.clear();
            layer.resize(cols * rows, [0; 4]);
        }
        let hh = 40.0; // pattern scale is tied to the collapsed pill height
        let band_at = p.bandp.fract();
        let warp = p.warp;
        // Mixed in near-linear light (gamma 2: a square in, a root out).
        let pal = p.pal.map(|c| c.map(|v| v.max(0.0) * v.max(0.0)));
        let light = if p.light { 1.0 } else { 0.0 };
        let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let expand = ((s.h - hh) / 30.0).clamp(0.0, 1.0);
        let floor = lerp(0.24, 0.07, expand);
        let crest_at = s.mark.0 + p.trav * (0.80 * s.w - s.mark.0);
        let crest_amp = p.trav_a * 1.1 * (std::f32::consts::PI * p.trav).sin();
        // Low frequency: billows, not marble. Their shortest wave is some 40 u long, so the
        // noise is worked out on every second cell each way and interpolated between.
        let (ncols, nrows) = (cols / NOISE_STEP + 2, rows / NOISE_STEP + 2);
        self.noise.clear();
        for nr in 0..nrows {
            let y = (nr * NOISE_STEP) as f32 * CELL - MARGIN;
            for nc in 0..ncols {
                let x = (nc * NOISE_STEP) as f32 * CELL - MARGIN;
                let (ux, uy) = (x / hh * 0.18 - p.fl, y / hh * 0.29);
                let qx = fbm(ux, uy + 0.21 * p.ph, 2);
                let qy = fbm(ux + 5.2 - 0.17 * p.ph, uy + 1.3, 2);
                let rx = fbm(
                    ux + warp * qx + 1.7 + 0.150 * p.ph,
                    uy + warp * qy + 9.2 + 0.150 * p.ph,
                    2,
                );
                let ry = fbm(
                    ux + warp * qx + 8.3 - 0.126 * p.ph,
                    uy + warp * qy + 2.8 - 0.126 * p.ph,
                    2,
                );
                let f = fbm_soft(ux + warp * rx, uy + warp * ry);
                self.noise.push([qx, qy, rx, ry, f]);
            }
        }
        for row in 0..rows {
            let y = row as f32 * CELL - MARGIN;
            for col in 0..cols {
                let x = col as f32 * CELL - MARGIN;
                let sd = sd_round_rect(x, y, s.w, s.h, s.radius);
                let i = row * cols + col;
                // Two shadows lift the pill off the app: a tight one and a wide one.
                let near = sd_round_rect(x, y - 2.0, s.w, s.h, s.radius);
                let far = sd_round_rect(x, y - 7.0, s.w, s.h, s.radius);
                let shadow =
                    s.shadow / (1.0 + (near / 3.0).exp()) + s.shadow * 0.73 / (1.0 + (far / 8.0).exp());
                let shadow = shadow.min(MAX_OUTSIDE_ALPHA);
                if sd > MARGIN + CELL {
                    self.halo[i] = px([0.0; 3], shadow);
                    continue;
                }
                // The billows, from the coarse noise grid.
                let (nc, nr) = (col / NOISE_STEP, row / NOISE_STEP);
                let (tx, ty) = (
                    (col % NOISE_STEP) as f32 / NOISE_STEP as f32,
                    (row % NOISE_STEP) as f32 / NOISE_STEP as f32,
                );
                let n0 = nr * ncols + nc;
                let n = |k: usize| {
                    let (a, b) = (self.noise[n0][k], self.noise[n0 + 1][k]);
                    let (c, e) = (self.noise[n0 + ncols][k], self.noise[n0 + ncols + 1][k]);
                    lerp(lerp(a, b, tx), lerp(c, e, tx), ty)
                };
                let (qx, qy, rx, ry) = (n(0), n(1), n(2), n(3));
                let d = (0.5 + 0.66 * n(4)).clamp(0.0, 1.0);

                // Colour, mixed in linear light: the accent leads, the second colour follows,
                // the rest only touches the densest smoke.
                let mut lin = mix3(pal[0], pal[1], 0.80 * smoothstep(0.42, 0.95, 0.5 + 0.9 * qx));
                lin = mix3(lin, pal[2], 0.55 * smoothstep(0.55, 0.98, 0.5 + 0.9 * ry));
                lin = mix3(lin, pal[3], 0.35 * smoothstep(0.60, 1.0, d));
                let gain = lerp(1.0 + 0.40 * d, 1.0 - 0.08 * d, light);
                let lum = (0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2]) * gain;
                let vib = lerp(1.16, 1.24, light);
                let col_ = lin.map(|c| (lum + (c * gain - lum) * vib).max(0.0).sqrt());

                let wisp = smoothstep(0.05, 0.95, d);
                // Atmosphere: a soft volume around the mark, brightest just above the dome.
                let (dx, dy) = (x - s.mark.0, y - (s.mark.1 - 0.10 * hh));
                let knot = (-(dx * dx + dy * dy) / (0.85 * hh * 0.85 * hh)).exp();
                // Plume: the front that reaches across the pill, heavier along the lower edge.
                let xn = x / s.w.max(1.0);
                let yn = y / s.h.max(1.0);
                let edge = p.reach + 0.10 * qy;
                let plume = 1.0 - smoothstep(edge - 0.32, edge + 0.04, xn);
                let bx = (xn - band_at) / 0.20;
                let bandm = lerp(1.0, 0.30 + 0.70 * (-bx * bx).exp(), p.band);
                let lower = lerp(0.72, 1.0, smoothstep(0.15, 0.95, yn));
                // A second, fainter light behind the control at the right end.
                let endc = (-(s.w - x).max(0.0) / (1.1 * hh)).exp() * (1.0 - expand);
                let body = (knot * 0.9).max(plume * bandm * lower * (1.0 + 0.22 * endc));
                // Quiet centre: smoke hugs the edges; behind the words it is halved again.
                let rimw = lerp(
                    1.0,
                    floor + (1.0 - floor) * (sd.min(0.0) / (0.36 * hh)).exp(),
                    p.calm,
                );
                let tqx = (s.text.0 - x).max(x - s.text.2).max(0.0);
                let tqy = (s.text.1 - y).max(y - s.text.3).max(0.0);
                // 0 on the words, 1 from 20 logical pixels away.
                let clear = smoothstep(0.0, 20.0, tqx.hypot(tqy));
                let quiet = lerp(1.0, lerp(0.10, 1.0, clear), p.calm);
                let mut a_inside =
                    p.intensity * body * rimw.max(0.55 * endc * plume) * quiet * (0.35 + 0.65 * wisp) * a_in;
                // The atmosphere around the mark stops where the words begin: smoke lives at the
                // two ends and along the edges, never under the text.
                let knot_quiet = lerp(1.0, lerp(0.22, 1.0, clear), p.calm);
                a_inside = a_inside
                    .max(p.intensity.min(1.0).sqrt() * knot * knot_quiet * 0.95 * a_in * (0.6 + 0.4 * wisp));
                // Fold: the canopy lets go of a ribbon of smoke that runs along the lower edge.
                let sx = (x - s.mark.0) / hh;
                let lf = lerp(1.6, 2.4, 0.5 + 0.5 * qy) * (p.reach + 0.35).clamp(0.0, 1.2);
                let yc = s.h - 0.24 * hh + 0.07 * hh * rx;
                let thick = lerp(0.20, 0.11, (sx / lf.max(0.01)).clamp(0.0, 1.0)) * hh;
                let fy = (y - yc) / thick;
                let fold =
                    (-fy * fy).exp() * smoothstep(-0.2, 0.5, sx) * (1.0 - smoothstep(0.55 * lf, lf, sx));
                let fy2 = (y - (0.20 * hh + 0.05 * hh * qx)) / (0.11 * hh);
                let sx2 = sx - 0.5;
                let fold2 = 0.35
                    * (-fy2 * fy2).exp()
                    * smoothstep(0.0, 0.6, sx2)
                    * (1.0 - smoothstep(0.5 * lf, 0.9 * lf, sx2));
                let fold_a = (fold + fold2)
                    * (1.0 - 0.8 * expand)
                    * p.calm
                    * p.intensity.min(1.1)
                    * (0.55 + 0.45 * wisp)
                    * lerp(0.95, 0.55, light);
                a_inside = a_inside.max(fold_a * a_in * lerp(0.35, 1.0, clear));

                if sd < CELL * 2.0 {
                    self.inside[i] = px(col_, a_inside);
                    // The rim is lit only where the smoke is dense, and by the travelling crest.
                    let tx = (x - crest_at) / (0.055 * s.w.max(1.0));
                    let crest = (0.22
                        + 0.78 * smoothstep(0.50, 0.85, d)
                        + crest_amp * (-tx * tx).exp() * smoothstep(0.35, 0.9, yn))
                    .min(1.0);
                    self.rim[i] = px(
                        col_,
                        crest * lerp(1.0, 0.60, light) * p.intensity.min(1.0).sqrt() * knot.max(plume),
                    );
                }
                // Halo over shadow, capped so the compositor never blurs behind it. Less halo under
                // the middle: the pill must not look welded to the app below.
                let mut halo = p.intensity
                    * knot.max(plume * bandm)
                    * (0.45 + 0.55 * wisp)
                    * a_out
                    * (-sd.max(0.0) / 9.0).exp();
                halo *= 1.0
                    - 0.30
                        * smoothstep(0.5, 0.8, yn)
                        * smoothstep(0.20, 0.30, xn)
                        * (1.0 - smoothstep(0.70, 0.80, xn));
                // While it works the smoke also lives around the pill: a soft bloom under the
                // lower rim that drifts with the billows. The words inside stay clear.
                let bloom = 0.34
                    * p.trav_a
                    * p.intensity.min(1.0)
                    * smoothstep(0.45, 1.0, yn)
                    * (0.35 + 0.65 * wisp)
                    * (-sd.max(0.0) / 11.0).exp();
                let halo = halo.max(bloom);
                let a = (halo + shadow * (1.0 - halo)).min(MAX_OUTSIDE_ALPHA);
                let k = if halo + shadow > 1e-4 {
                    a / (halo + shadow * (1.0 - halo))
                } else {
                    0.0
                };
                let h = halo * k;
                self.halo[i] = [
                    (col_[0].clamp(0.0, 1.0) * h * 255.0 + 0.5) as u8,
                    (col_[1].clamp(0.0, 1.0) * h * 255.0 + 0.5) as u8,
                    (col_[2].clamp(0.0, 1.0) * h * 255.0 + 0.5) as u8,
                    (a * 255.0 + 0.5) as u8,
                ];
            }
        }
        Self::soften(&mut self.inside, cols, rows);
        Self::soften(&mut self.rim, cols, rows);
    }

    /// A 3x3 tent blur of one layer: removes what is left of the grid.
    fn soften(layer: &mut [[u8; 4]], cols: usize, rows: usize) {
        let src = layer.to_vec();
        for row in 1..rows.saturating_sub(1) {
            for col in 1..cols.saturating_sub(1) {
                let i = row * cols + col;
                for k in 0..4 {
                    let at = |d: isize| u32::from(src[(i as isize + d) as usize][k]);
                    let c = cols as isize;
                    let sum = 4 * at(0)
                        + 2 * (at(-1) + at(1) + at(-c) + at(c))
                        + at(-c - 1)
                        + at(-c + 1)
                        + at(c - 1)
                        + at(c + 1);
                    layer[i][k] = ((sum + 8) / 16) as u8;
                }
            }
        }
    }

    /// Grid cell and 8-bit fraction of one pill coordinate along an axis with `n` cells.
    #[inline]
    pub fn axis(v: f32, n: usize) -> (usize, u32) {
        let g = ((v + MARGIN) / CELL).clamp(0.0, n.saturating_sub(2) as f32);
        let i = g as usize;
        (i, ((g - i as f32) * 256.0) as u32)
    }

    /// Bilinear sample at a cell index with fractions from [`Field::axis`], premultiplied RGBA 0..255.
    #[inline]
    pub fn at(&self, layer: &[[u8; 4]], i: usize, fx: u32, fy: u32) -> [u32; 4] {
        let quad = &layer[i..i + self.cols + 2];
        let (a, b, c, d) = (quad[0], quad[1], quad[self.cols], quad[self.cols + 1]);
        let mut out = [0u32; 4];
        for k in 0..4 {
            let top = u32::from(a[k]) * (256 - fx) + u32::from(b[k]) * fx;
            let bot = u32::from(c[k]) * (256 - fx) + u32::from(d[k]) * fx;
            out[k] = (top * (256 - fy) + bot * fy) >> 16;
        }
        out
    }

    /// Bilinear sample of a layer at pill coordinates (logical pixels), premultiplied RGBA 0..255.
    #[inline]
    pub fn sample(&self, layer: &[[u8; 4]], x: f32, y: f32) -> [u32; 4] {
        let ((ix, fx), (iy, fy)) = (Self::axis(x, self.cols), Self::axis(y, self.rows));
        self.at(layer, iy * self.cols + ix, fx, fy)
    }
}

/// One row of the state preset table (design tokens 4.6).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Preset {
    pub intensity: f32,
    pub reach: f32,
    pub warp: f32,
    pub flow: f32,
    pub speed: f32,
    pub band: f32,
    pub calm: f32,
}

impl Preset {
    pub const fn new(
        intensity: f32,
        reach: f32,
        warp: f32,
        flow: f32,
        speed: f32,
        band: f32,
        calm: f32,
    ) -> Self {
        Self {
            intensity,
            reach,
            warp,
            flow,
            speed,
            band,
            calm,
        }
    }
}

pub const OPEN: Preset = Preset::new(1.0, 1.0, 0.55, 0.0, 1.6, 0.0, 0.0);
pub const HEARD: Preset = Preset::new(0.65, 0.22, 0.50, 0.0, 0.6, 0.0, 1.0);
pub const THINK: Preset = Preset::new(0.85, 1.05, 0.56, 0.04, 0.9, 1.0, 1.0);
pub const ASK: Preset = Preset::new(0.55, 1.05, 0.45, 0.0, 0.35, 0.0, 1.0);
pub const APPROVE: Preset = Preset::new(0.62, 1.05, 0.45, 0.0, 0.35, 0.0, 1.0);
pub const WORK: Preset = Preset::new(0.90, 1.05, 0.56, 0.10, 1.0, 0.0, 1.0);
pub const ERROR: Preset = Preset::new(0.6, 1.05, 0.65, 0.0, 0.5, 0.0, 1.0);
pub const DONE: Preset = Preset::new(0.60, 0.10, 0.45, 0.0, 0.2, 0.0, 1.0);
pub const IDLE: Preset = Preset::new(0.55, 0.0, 0.45, 0.0, 0.25, 0.0, 1.0);
pub const CLOSE: Preset = Preset::new(0.0, 0.0, 0.45, 0.0, 2.0, 0.0, 1.0);

/// Listening follows the microphone: `l` is the fast level, `ls` the slow one.
pub fn listen(l: f32, ls: f32) -> Preset {
    Preset::new(
        0.70 + 0.55 * l,
        0.30 + 0.75 * ls,
        0.45 + 0.45 * l,
        0.0,
        0.9 + 1.8 * l,
        0.0,
        1.0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> Params {
        Params {
            intensity: 0.85,
            reach: 1.05,
            warp: 0.56,
            band: 0.0,
            calm: 1.0,
            ph: 3.0,
            fl: 0.4,
            bandp: 0.0,
            trav: 0.3,
            trav_a: 1.0,
            pal: [[0.5, 0.4, 1.0], [1.0, 0.4, 0.7], [0.3, 0.8, 0.9], [1.0, 0.7, 0.4]],
            light: false,
        }
    }

    fn shape() -> Shape {
        Shape {
            w: 300.0,
            h: 40.0,
            radius: 20.0,
            mark: (20.0, 20.0),
            shadow: 0.22,
            text: (44.0, 8.0, 250.0, 32.0),
        }
    }

    #[test]
    fn noise_is_bounded_and_not_flat() {
        let (mut lo, mut hi) = (0.0f32, 0.0f32);
        for i in 0..4000 {
            let v = snoise(i as f32 * 0.137, i as f32 * 0.071 - 20.0);
            assert!(v.is_finite());
            lo = lo.min(v);
            hi = hi.max(v);
        }
        assert!(lo < -0.6 && hi > 0.6, "{lo} {hi}");
        assert!(lo >= -1.05 && hi <= 1.05, "{lo} {hi}");
        assert_eq!(snoise(1.5, 2.5), snoise(1.5, 2.5));
    }

    #[test]
    fn distance_to_a_pill() {
        assert_eq!(sd_round_rect(150.0, 20.0, 300.0, 40.0, 20.0), -20.0);
        assert!((sd_round_rect(150.0, -5.0, 300.0, 40.0, 20.0) - 5.0).abs() < 1e-4);
        assert!((sd_round_rect(0.0, 20.0, 300.0, 40.0, 20.0)).abs() < 1e-4);
        // The corner is rounded: the square's corner point is outside.
        assert!(sd_round_rect(0.0, 0.0, 300.0, 40.0, 20.0) > 5.0);
    }

    #[test]
    fn outside_alpha_stays_under_the_blur_threshold() {
        let mut f = Field::default();
        let mut p = params();
        p.intensity = 1.25;
        f.render(&shape(), &p, 0.9, 0.26);
        let max = f.halo.iter().map(|c| c[3]).max().unwrap_or(0);
        assert!(max > 20, "halo and shadow are visible");
        assert!(f32::from(max) / 255.0 <= MAX_OUTSIDE_ALPHA + 0.005, "{max}");
        // Premultiplied: no channel above alpha.
        for c in f.halo.iter().chain(&f.inside).chain(&f.rim) {
            assert!(c[0] <= c[3] && c[1] <= c[3] && c[2] <= c[3]);
        }
    }

    #[test]
    fn idle_smoke_stays_at_the_mark() {
        let mut f = Field::default();
        let mut p = params();
        p.reach = 0.0;
        f.render(&shape(), &p, 0.9, 0.26);
        let near = f.sample(&f.inside, 20.0, 34.0)[3];
        let far = f.sample(&f.inside, 280.0, 34.0)[3];
        assert!(far < 4, "{far}");
        assert!(near >= far);
    }

    #[test]
    fn zero_intensity_leaves_only_the_shadow() {
        let mut f = Field::default();
        let mut p = params();
        p.intensity = 0.0;
        f.render(&shape(), &p, 0.9, 0.26);
        assert!(f.inside.iter().all(|c| c[3] == 0));
        assert!(f.halo.iter().all(|c| c[0] == 0 && c[1] == 0 && c[2] == 0));
        assert!(f.halo.iter().any(|c| c[3] > 10));
    }

    #[test]
    fn the_field_is_deterministic() {
        let (mut a, mut b) = (Field::default(), Field::default());
        a.render(&shape(), &params(), 0.9, 0.26);
        b.render(&shape(), &params(), 0.9, 0.26);
        assert_eq!(a.inside, b.inside);
        assert_eq!(a.cols, Field::size_for(300.0, 40.0).0);
    }
}
