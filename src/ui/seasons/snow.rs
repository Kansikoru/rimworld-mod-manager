//! Snowdrift heightfield simulation, text-line snow caps, flying snow clods, and New Year
//! fireworks.
//!
//! Snow height grows where real falling flakes land, relaxes past its angle of repose so
//! shoveled banks slump organically instead of forming vertical cliffs, and is shaded with
//! directional rim light, cool base shadow, grain, and rare sparkles.

use std::f32::consts::TAU;

use eframe::egui::{Color32, Mesh, Painter, Pos2, Rect, Shape, Vec2};

use super::noise::{fbm1, rnd, Rng, WindSample};
use super::sprites::{Sprite, SpriteBatch};
use super::{bulb_color, palette};
use crate::ui::theme::{mix, THEME};

/// Default horizontal spacing in px between heightfield columns.
const CELL_W: f32 = 2.0;

/// Maximum height difference between neighboring columns before snow avalanches (~22° repose).
const MAX_SLOPE: f32 = 0.85;

/// How a landed flake spreads over the columns: a wide 13-cell pillow, so drifts come out
/// smooth and uneven.
const KERNEL: [f32; 13] = [
    0.05, 0.14, 0.28, 0.48, 0.72, 0.92, 1.0, 0.92, 0.72, 0.48, 0.28, 0.14, 0.05,
];

/// 1D heightfield representing a volumetric snowdrift across a card or window width.
#[derive(Clone, Debug)]
pub(super) struct SnowDrift {
    pub(super) heights: Vec<f32>,
    /// Subtle persistent wind-sculpted background ridge behind the main drift.
    pub(super) back_heights: Vec<f32>,
    pub(super) width: f32,
    pub(super) cell_w: f32,
}

impl SnowDrift {
    pub(super) fn new(width: f32) -> Self {
        Self::with_cell_width(width, CELL_W, true)
    }

    pub(super) fn with_cell_width(width: f32, cell_w: f32, seed_dusting: bool) -> Self {
        let cell_w = cell_w.max(1.5);
        let cols = cols_for_width(width, cell_w);
        let mut drift = Self {
            heights: vec![0.0; cols],
            back_heights: vec![0.0; cols],
            width: width.max(1.0),
            cell_w,
        };
        if seed_dusting {
            drift.seed_light_dusting();
        }
        drift
    }

    /// Resizes the heightfield while preserving the existing snow profile smoothly.
    pub(super) fn resize(&mut self, width: f32) {
        let width = width.max(1.0);
        if (self.width - width).abs() < 4.0 && !self.heights.is_empty() {
            return;
        }
        let new_cols = cols_for_width(width, self.cell_w);
        let resample = |src: &[f32]| -> Vec<f32> {
            if src.is_empty() {
                return vec![0.0; new_cols];
            }
            (0..new_cols)
                .map(|i| {
                    let u = i as f32 / (new_cols.saturating_sub(1).max(1)) as f32;
                    let fidx = u * (src.len().saturating_sub(1)) as f32;
                    let i0 = (fidx.floor() as usize).min(src.len() - 1);
                    let i1 = (i0 + 1).min(src.len() - 1);
                    let frac = fidx - i0 as f32;
                    src[i0] + (src[i1] - src[i0]) * frac
                })
                .collect()
        };
        self.heights = resample(&self.heights);
        self.back_heights = resample(&self.back_heights);
        self.width = width;
    }

    /// Seeds a thin uneven starter blanket so the scene never opens on a bare floor line.
    pub(super) fn seed_light_dusting(&mut self) {
        let n = self.heights.len();
        for i in 0..n {
            let u = i as f32 / n.max(1) as f32;
            let base = 4.0 + 3.5 * (fbm1(u * 4.5 + 1.7, 51) * 0.5 + 0.5);
            // Slightly deeper wind-sheltered bank near the right edge (around the fir tree).
            let corner_bias = (u * u) * 5.0 + ((1.0 - u).powi(3)) * 2.5;
            self.heights[i] = base + corner_bias;
            self.back_heights[i] =
                (base * 1.15 + corner_bias * 0.8 + 2.5 * (fbm1(u * 3.2 + 9.4, 83) * 0.5 + 0.5)).max(self.heights[i]);
        }
    }

    /// Returns the column index for local `x` in `0..self.width`.
    #[inline]
    pub(super) fn col_of_x(&self, local_x: f32) -> usize {
        let cols = self.heights.len();
        if cols == 0 {
            return 0;
        }
        let u = (local_x / self.width).clamp(0.0, 1.0);
        ((u * (cols - 1) as f32).round() as usize).min(cols - 1)
    }

    /// Interpolated snow height at local `x` in `0..self.width`.
    pub(super) fn height_at(&self, local_x: f32) -> f32 {
        let cols = self.heights.len();
        if cols == 0 {
            return 0.0;
        }
        let u = (local_x / self.width).clamp(0.0, 1.0);
        let f = u * (cols - 1) as f32;
        let i0 = (f.floor() as usize).min(cols - 1);
        let i1 = (i0 + 1).min(cols - 1);
        let frac = f - i0 as f32;
        self.heights[i0] + (self.heights[i1] - self.heights[i0]) * frac
    }

    /// Deposits snow around `local_x` with a soft Gaussian mound kernel. It adds nothing above
    /// `max_height`; what is higher already stays.
    pub(super) fn deposit(&mut self, local_x: f32, amount: f32, max_height: f32) {
        if self.heights.is_empty() || amount <= 0.0 {
            return;
        }
        let c = self.col_of_x(local_x) as isize;
        let n = self.heights.len() as isize;
        for (k, &w) in KERNEL.iter().enumerate() {
            let idx = c + k as isize - 6;
            if idx >= 0 && idx < n {
                let i = idx as usize;
                let grown = (self.heights[i] + amount * w).min(max_height);
                self.heights[i] = self.heights[i].max(grown);
                // Keep a soft distant ridge gently tracking behind the foreground drift.
                let target_back = (self.heights[i] * 0.94 + 8.0).min(max_height * 0.96);
                self.back_heights[i] = self.back_heights[i] * 0.985 + target_back * 0.015;
            }
        }
    }

    /// Carves a softly sloped scoop at `local_x` with radius `radius_px` down to `floor_height`,
    /// immediately slumping steep walls past the angle of repose so shoveled banks always curve
    /// naturally instead of forming vertical cliffs. Returns total snow volume removed.
    pub(super) fn scoop(&mut self, local_x: f32, radius_px: f32, depth: f32, floor_height: f32) -> f32 {
        if self.heights.is_empty() || radius_px <= 0.5 || depth <= 0.0 {
            return 0.0;
        }
        let n = self.heights.len();
        let mut removed = 0.0;
        for i in 0..n {
            let x = (i as f32 / (n.saturating_sub(1).max(1)) as f32) * self.width;
            let d = (x - local_x).abs() / radius_px;
            if d < 1.0 {
                // Smooth raised-cosine bowl profile for soft, organic excavation.
                let shape = 0.5 + 0.5 * (d * std::f32::consts::PI).cos();
                let cut = depth * shape;
                let prev = self.heights[i];
                let next = (prev - cut).max(floor_height.min(prev));
                removed += (prev - next).max(0.0);
                self.heights[i] = next;
            }
        }
        let max_slope = MAX_SLOPE * (self.cell_w / CELL_W);
        // Immediately avalanche steep walls into a realistic ~22-26° curved bank.
        for _ in 0..16 {
            for i in 0..(n - 1) {
                let diff = self.heights[i] - self.heights[i + 1];
                if diff.abs() > max_slope {
                    let excess = (diff.abs() - max_slope) * 0.44;
                    if diff > 0.0 {
                        self.heights[i] -= excess;
                        self.heights[i + 1] += excess;
                    } else {
                        self.heights[i] += excess;
                        self.heights[i + 1] -= excess;
                    }
                }
            }
        }
        // Keep the background ridge harmoniously tapered with the foreground bank (never a flat bar).
        for i in 0..n {
            let cap = self.heights[i] * 1.12 + 2.5;
            if self.back_heights[i] > cap {
                self.back_heights[i] = self.back_heights[i] * 0.25 + cap * 0.75;
            }
        }
        removed
    }

    /// Pushes snow sideways along a cursor sweep (`vx` in px/s) without clicking: carves a soft
    /// channel under `local_x` and mounds part of the displaced snow ahead in the sweep direction.
    /// Returns the displaced volume (used to kick airborne snow clods & powder).
    pub(super) fn push_sweep(
        &mut self,
        local_x: f32,
        vx: f32,
        radius_px: f32,
        depth: f32,
        max_height: f32,
        floor_height: f32,
    ) -> f32 {
        let removed = self.scoop(local_x, radius_px, depth, floor_height);
        if removed > 0.25 && vx.abs() > 25.0 {
            let dir = vx.signum();
            let pile_x = (local_x + dir * radius_px * 0.85).clamp(2.0, self.width - 2.0);
            // Push ~55% of swept snow into a mound ahead; the rest flies off as airborne clods.
            let mound_amt = (removed * 0.085).min(depth * 0.9);
            self.deposit(pile_x, mound_amt, max_height);
        }
        removed
    }

    /// Relaxes steep slopes (angle of repose avalanching) and applies gentle wind transport.
    pub(super) fn relax(&mut self, wind: WindSample, dt: f32) {
        let n = self.heights.len();
        if n < 3 {
            return;
        }
        let max_slope = MAX_SLOPE * (self.cell_w / CELL_W);
        // Three avalanche passes + smooth Laplacian relaxation keep crests silky S-curves
        // without sharp triangular peaks or vertical cliffs.
        for _ in 0..3 {
            for i in 0..(n - 1) {
                let diff = self.heights[i] - self.heights[i + 1];
                if diff.abs() > max_slope {
                    let excess = (diff.abs() - max_slope) * 0.40;
                    if diff > 0.0 {
                        self.heights[i] -= excess;
                        self.heights[i + 1] += excess;
                    } else {
                        self.heights[i] += excess;
                        self.heights[i + 1] -= excess;
                    }
                }
            }
        }
        // Smooth dune rounding + subtle wind creep along the drift crest.
        let wind_shift = (wind.base_x * 0.0024 * dt).clamp(-0.08, 0.08);
        for _ in 0..2 {
            let mut prev = self.heights[0];
            for i in 1..(n - 1) {
                let cur = self.heights[i];
                let next = self.heights[i + 1];
                let avg = (prev + cur * 2.0 + next) * 0.25;
                let creep = if wind_shift > 0.0 {
                    (prev - cur) * wind_shift
                } else {
                    (next - cur) * (-wind_shift)
                };
                self.heights[i] = (cur + (avg - cur) * 0.16 + creep).max(0.0);
                prev = cur;
            }
        }
        // Smooth background ridge slightly faster so it always feels softly out of focus.
        let mut bprev = self.back_heights[0];
        for i in 1..(n - 1) {
            let bcur = self.back_heights[i];
            let bnext = self.back_heights[i + 1];
            self.back_heights[i] = bcur + ((bprev + bnext) * 0.5 - bcur) * 0.12;
            bprev = bcur;
        }
    }

    /// Lets the snow between `from` and `to` sink to `height`; it slopes up on both sides.
    pub(super) fn sink(&mut self, (from, to): (f32, f32), height: f32, dt: f32) {
        let cells = self.heights.len().saturating_sub(1).max(1) as f32;
        let share = (8.0 * dt).min(1.0);
        for i in 0..self.heights.len() {
            let x = i as f32 / cells * self.width;
            let cap = height + (from - x).max(x - to).max(0.0) * 0.35;
            for h in [&mut self.heights[i], &mut self.back_heights[i]] {
                *h -= (*h - cap).max(0.0) * share;
            }
        }
    }

    /// Mean height across the middle 70% of the drift (used to trigger the colonist shovel cycle).
    pub(super) fn top(&self) -> f32 {
        self.heights.iter().copied().fold(0.0, f32::max)
    }

    /// The `amount` for `deposit` that puts `area` square points of snow down.
    pub(super) fn amount_for(&self, area: f32) -> f32 {
        area / (KERNEL.iter().sum::<f32>() * self.cell_w)
    }

    pub(super) fn average_height(&self) -> f32 {
        let n = self.heights.len();
        if n == 0 {
            return 0.0;
        }
        let a = n / 7;
        let b = (n - a).max(a + 1);
        let sum: f32 = self.heights[a..b].iter().sum();
        sum / (b - a) as f32
    }

    /// Renders the snowdrift as a layered volumetric mesh with a GPU alpha-feathered top fringe
    /// (eliminating pixel stair-stepping completely), directional sunlit crest, cool AO base,
    /// subtle surface grain, and occasional ice sparkles.
    pub(super) fn paint(&self, p: &Painter, rect: Rect, t: f64, sprites: &mut SpriteBatch, warm_flash: f32) {
        self.paint_styled(p, rect, t, sprites, warm_flash, true, 1.0);
    }

    /// Renders the snowdrift with optional background ridge and overall opacity multiplier
    /// (used for both the Workshop snowdrift and the compact full-window bottom snow strip).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint_styled(
        &self,
        p: &Painter,
        rect: Rect,
        t: f64,
        sprites: &mut SpriteBatch,
        warm_flash: f32,
        with_back_ridge: bool,
        alpha: f32,
    ) {
        let n = self.heights.len();
        if n < 2 || alpha <= 0.01 {
            return;
        }
        let base_y = rect.bottom();
        // Catmull-Rom curve sampler along any height array so the rendered mesh is silky smooth.
        let sample_catmull = |arr: &[f32], f: f32| -> f32 {
            let last = (arr.len() - 1) as isize;
            let i1 = (f.floor() as isize).clamp(0, last);
            let frac = (f - i1 as f32).clamp(0.0, 1.0);
            let p0 = arr[(i1 - 1).clamp(0, last) as usize];
            let p1 = arr[i1 as usize];
            let p2 = arr[(i1 + 1).clamp(0, last) as usize];
            let p3 = arr[(i1 + 2).clamp(0, last) as usize];
            let t2 = frac * frac;
            let t3 = t2 * frac;
            (0.5 * ((2.0 * p1)
                + (-p0 + p2) * frac
                + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
                + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3))
                .max(0.0)
        };

        // Subdivide mesh horizontally to ~1.5 px steps so curves never show polygon chords.
        let render_steps = ((rect.width() / 1.5).ceil() as usize).clamp(32, 860);
        let pal = palette::snow_colors();
        let crest_hi = if warm_flash > 0.01 {
            mix(pal.crest_hi, THEME.accent_amber, warm_flash * 0.35)
        } else {
            pal.crest_hi
        };
        let crest_lo = pal.crest_lo;
        let body_mid = pal.body_mid;
        let base_shadow = pal.base_shadow;

        // 1. Optional soft distant snow ridge behind the main drift (naturally undulating and
        //    fading out cleanly when shallow so clearing the drift never leaves a flat grey bar).
        if with_back_ridge {
            let mut back_mesh = Mesh::default();
            let back_top_base = mix(pal.crest_lo, THEME.bg_surface, 0.48);
            let back_bot_base = mix(pal.base_shadow, THEME.bg_surface, 0.62);
            let b_steps = (render_steps / 2).max(24);
            for i in 0..=b_steps {
                let u = i as f32 / b_steps as f32;
                let x = rect.left() + u * rect.width();
                let raw_h = sample_catmull(&self.back_heights, u * (n - 1) as f32);
                let hill_wave = 0.72 + 0.36 * (fbm1(u * 2.6 + 0.9, 919) * 0.5 + 0.5);
                let h = raw_h * hill_wave;
                let back_a = ((h - 7.0) / 14.0).clamp(0.0, 1.0) * alpha * 0.78;
                let back_top = back_top_base.gamma_multiply(back_a);
                let back_bot = back_bot_base.gamma_multiply(back_a);
                let back_clear = Color32::from_rgba_unmultiplied(back_top.r(), back_top.g(), back_top.b(), 0);
                let y_top = base_y - h;
                back_mesh.colored_vertex(Pos2::new(x, y_top - 2.4), back_clear);
                back_mesh.colored_vertex(Pos2::new(x, y_top), back_top);
                back_mesh.colored_vertex(Pos2::new(x, base_y), back_bot);
                if i > 0 {
                    let k = (i as u32) * 3;
                    let prev = k - 3;
                    back_mesh.add_triangle(prev, prev + 1, k);
                    back_mesh.add_triangle(prev + 1, k, k + 1);
                    back_mesh.add_triangle(prev + 1, prev + 2, k + 1);
                    back_mesh.add_triangle(prev + 2, k + 1, k + 2);
                }
            }
            p.add(Shape::mesh(back_mesh));
        }

        // 2. Main snowdrift with 4 vertical bands per column:
        //    [alpha=0 AA feather 2.4px above crest] -> [sunlit crest] -> [subsurface rim] -> [mid body] -> [cool base AO].
        //    Directional slope lighting stays strictly on the top rim (wide 5-cell smoothed slope),
        //    while the deeper body scatters softly without vertical curtain streaks!
        let mut main_mesh = Mesh::default();
        let last_f = (n - 1) as f32;
        for i in 0..=render_steps {
            let u = i as f32 / render_steps as f32;
            let x = rect.left() + u * rect.width();
            let f = u * last_f;
            let h = sample_catmull(&self.heights, f);
            // Wide smoothed slope prevents harsh light-to-dark vertical creases on dunes.
            let h_l = sample_catmull(&self.heights, (f - 2.2).max(0.0));
            let h_r = sample_catmull(&self.heights, (f + 2.2).min(last_f));
            let slope = ((h_r - h_l) / (4.4 * self.cell_w)).clamp(-1.0, 1.0);
            let light = (0.56 + slope * 0.30).clamp(0.0, 1.0);

            // Fade cleanly to zero when height is near 0 so bare spots don't leave a faint line.
            let presence = (h / 2.2).clamp(0.0, 1.0) * alpha;
            let lit_crest = mix(crest_lo, crest_hi, light);
            let top_col = lit_crest.gamma_multiply(presence);
            let feather_col = Color32::from_rgba_unmultiplied(top_col.r(), top_col.g(), top_col.b(), 0);
            // Rim gently blends directional crest into uniform powdery snow body.
            let rim_col = mix(body_mid, lit_crest, 0.36).gamma_multiply(presence);
            // Deeper snow scatters light uniformly (no vertical slope stripes!).
            let mid_col = mix(base_shadow, body_mid, 0.72).gamma_multiply(presence);
            let bot_col = base_shadow.gamma_multiply(presence);

            let y_top = base_y - h;
            let feather_h = (2.4 * (1.0 + slope.abs() * 0.35)).min(3.2);
            // Guarantee strictly monotonic band heights (`h >= h_rim >= h_mid >= 0`) at EVERY
            // snow depth so shallow snow never folds triangles back over itself!
            let h_rim = (h - (6.5 - slope * 2.0).clamp(4.0, 9.0)).max(h * 0.62);
            let h_mid = (h * 0.38).min(h_rim);
            let y_rim = base_y - h_rim;
            let y_mid = base_y - h_mid;

            main_mesh.colored_vertex(Pos2::new(x, y_top - feather_h), feather_col);
            main_mesh.colored_vertex(Pos2::new(x, y_top), top_col);
            main_mesh.colored_vertex(Pos2::new(x, y_rim), rim_col);
            main_mesh.colored_vertex(Pos2::new(x, y_mid), mid_col);
            main_mesh.colored_vertex(Pos2::new(x, base_y), bot_col);

            if i > 0 {
                let k = (i as u32) * 5;
                let prev = k - 5;
                for band in 0..4u32 {
                    main_mesh.add_triangle(prev + band, prev + band + 1, k + band);
                    main_mesh.add_triangle(prev + band + 1, k + band, k + band + 1);
                }
            }
        }
        p.add(Shape::mesh(main_mesh));

        // 3. Subtle granular texture patches inside the snow body so it never looks like smooth plastic.
        let grain_count = (rect.width() / 26.0).clamp(8.0, 32.0) as u32;
        for k in 0..grain_count {
            let u = rnd(k, 701);
            let local_x = u * rect.width();
            let h = self.height_at(local_x);
            if h > 9.0 {
                let depth_frac = 0.20 + 0.65 * rnd(k, 709);
                let pos = Pos2::new(rect.left() + local_x, base_y - h * depth_frac);
                let col = if depth_frac > 0.55 { crest_hi } else { base_shadow };
                sprites.quad(
                    pos,
                    16.0 + 10.0 * rnd(k, 719),
                    10.0 + 6.0 * rnd(k, 727),
                    rnd(k, 733) * TAU,
                    Sprite::SnowGrain,
                    col.gamma_multiply(0.11 * alpha),
                );
            }
        }

        // 4. Rare crystalline sparkles glinting near the sunlit crest.
        let sparkle_slots = (rect.width() / 32.0).clamp(6.0, 24.0) as u32;
        let tf = (t.rem_euclid(36_000.0)) as f32;
        for k in 0..sparkle_slots {
            let phase = ((tf * (0.28 + 0.25 * rnd(k, 809)) + rnd(k, 811) * 9.0).sin() * 0.5 + 0.5).powi(7);
            if phase < 0.08 {
                continue;
            }
            let local_x = (0.04 + 0.92 * rnd(k, 821)) * rect.width();
            let h = self.height_at(local_x);
            if h > 5.0 {
                let depth_off = 2.0 + rnd(k, 823) * (h * 0.45).min(16.0);
                let pos = Pos2::new(rect.left() + local_x, base_y - h + depth_off);
                let sz = 5.5 + 4.5 * phase;
                sprites.quad(
                    pos,
                    sz,
                    sz,
                    0.0,
                    Sprite::Sparkle,
                    crest_hi.gamma_multiply(0.75 * phase * alpha),
                );
            }
        }
    }
}

fn cols_for_width(width: f32, cell_w: f32) -> usize {
    ((width / cell_w).ceil() as usize + 1).clamp(16, 440)
}

// ---------------------------------------------------------------- a cap of snow on an edge

/// Snow lying on an edge from `x0` to `x1`: one shaded mesh with a bright uneven crest and a
/// cool underside. `edge(x)` is the edge's y, `height(x)` how much snow lies there (0: bare).
/// Soft sprites strung along an edge looked like grey dashes instead.
pub(super) fn paint_cap(p: &Painter, x0: f32, x1: f32, edge: impl Fn(f32) -> f32, height: impl Fn(f32) -> f32) {
    if x1 - x0 < 4.0 {
        return;
    }
    let pal = palette::snow_colors();
    let shade = mix(pal.body_mid, pal.base_shadow, 0.45);
    let steps = ((x1 - x0) / 1.5).ceil() as usize;
    let mut mesh = Mesh::default();
    for i in 0..=steps {
        let x = x0 + (x1 - x0) * i as f32 / steps as f32;
        let h = height(x).max(0.0);
        // A thin layer fades out instead of ending in a line.
        let a = (h / 1.8).clamp(0.0, 1.0);
        let y = edge(x);
        let crest = y - h * 0.72;
        // It hangs over the edge a little, more where more of it lies.
        let under = y + h * 0.28 + 0.4;
        let rows = [
            (crest - 0.9, pal.crest_hi, 0.0),
            (crest, pal.crest_hi, a),
            (crest + (under - crest) * 0.45, pal.crest_lo, a),
            (under, shade, a * 0.92),
            (under + 0.9, shade, 0.0),
        ];
        for (row_y, color, alpha) in rows {
            mesh.colored_vertex(Pos2::new(x, row_y), color.gamma_multiply(alpha));
        }
        if i > 0 {
            let n = rows.len() as u32;
            let (b, a) = (i as u32 * n, (i as u32 - 1) * n);
            for k in 0..n - 1 {
                mesh.add_triangle(a + k, b + k, b + k + 1);
                mesh.add_triangle(a + k, b + k + 1, a + k + 1);
            }
        }
    }
    p.add(Shape::mesh(mesh));
}

// ---------------------------------------------------------------- snow caps on text rows

/// Mini heightfields of snow settled right on top of each rendered text row in the empty scene.
#[derive(Clone, Debug, Default)]
pub(super) struct TextSnowCaps {
    pub(super) rows: Vec<TextRowCap>,
}

#[derive(Clone, Debug)]
pub(super) struct TextRowCap {
    pub(super) rect: Rect,
    pub(super) cols: Vec<f32>,
}

impl TextSnowCaps {
    /// Syncs row geometry with the current laid-out `egui::Galley` rows without losing snow.
    pub(super) fn sync_rows(&mut self, row_rects: &[Rect]) {
        if self.rows.len() == row_rects.len()
            && self
                .rows
                .iter()
                .zip(row_rects.iter())
                .all(|(a, b)| (a.rect.width() - b.width()).abs() < 3.0 && (a.rect.top() - b.top()).abs() < 3.0)
        {
            for (cap, &r) in self.rows.iter_mut().zip(row_rects.iter()) {
                cap.rect = r;
            }
            return;
        }
        self.rows = row_rects
            .iter()
            .map(|&r| {
                let n = ((r.width() / 5.0).ceil() as usize + 1).clamp(6, 96);
                TextRowCap {
                    rect: r,
                    cols: vec![0.0; n],
                }
            })
            .collect();
    }

    /// Tries to catch a falling flake at `pos` onto a text row's upper edge.
    /// Returns `true` if the flake stuck to the letters.
    pub(super) fn try_catch(&mut self, pos: Pos2, amount: f32, rng: &mut Rng) -> bool {
        for row in &mut self.rows {
            if pos.x >= row.rect.left() + 2.0
                && pos.x <= row.rect.right() - 2.0
                && (pos.y - (row.rect.top() + 1.5)).abs() < 6.0
                && rng.f32() < 0.42
            {
                let u = ((pos.x - row.rect.left()) / row.rect.width().max(1.0)).clamp(0.0, 1.0);
                let n = row.cols.len();
                let c = ((u * (n - 1) as f32).round() as isize).clamp(0, n as isize - 1);
                for (k, &w) in [0.25_f32, 0.70, 1.0, 0.70, 0.25].iter().enumerate() {
                    let idx = c + k as isize - 2;
                    if idx >= 0 && idx < n as isize {
                        let i = idx as usize;
                        // Slightly thicker pillows over word clusters, tapering cleanly at ends.
                        let edge = (i as f32 / (n - 1).max(1) as f32 * std::f32::consts::PI).sin().sqrt();
                        let max_h = 8.5 * edge.max(0.25);
                        row.cols[i] = (row.cols[i] + amount * w).min(max_h);
                    }
                }
                return true;
            }
        }
        false
    }

    /// Shakes snow off the text caps (when the colonist shovels or the user clicks nearby).
    pub(super) fn shake(&mut self, center: Option<Pos2>, radius: f32, factor: f32) -> Vec<(Pos2, f32)> {
        let mut shed = Vec::new();
        for row in &mut self.rows {
            let n = row.cols.len();
            for i in 0..n {
                if row.cols[i] < 0.4 {
                    continue;
                }
                let x = row.rect.left() + (i as f32 / (n - 1).max(1) as f32) * row.rect.width();
                let pt = Pos2::new(x, row.rect.top());
                let hit = match center {
                    Some(c) => pt.distance(c) <= radius,
                    None => true,
                };
                if hit {
                    let lost = row.cols[i] * factor;
                    row.cols[i] -= lost;
                    if lost > 0.6 && i % 3 == 0 {
                        shed.push((pt, lost));
                    }
                }
            }
        }
        shed
    }

    /// Gently dusts the text rows while snowfall is active so fluffy pillows gather naturally
    /// on top of words before the colonist shakes them loose.
    pub(super) fn dust(&mut self, dt: f32) {
        for (row_idx, row) in self.rows.iter_mut().enumerate() {
            let n = row.cols.len();
            if n < 2 {
                continue;
            }
            for i in 1..(n - 1) {
                let u = i as f32 / (n - 1) as f32;
                let x = row.rect.left() + u * row.rect.width();
                let edge = (u * std::f32::consts::PI).sin().sqrt();
                let cluster = (fbm1(x * 0.055 + row_idx as f32 * 7.3, 919) * 0.5 + 0.5).clamp(0.0, 1.0);
                let cap = 7.2 * edge * (0.45 + 0.55 * cluster);
                row.cols[i] = (row.cols[i] + 0.36 * cluster * dt).min(cap);
            }
        }
    }

    /// Gently relaxes each row's cap so bumps look like soft pillows resting on lettertops.
    pub(super) fn relax(&mut self) {
        for row in &mut self.rows {
            let n = row.cols.len();
            if n < 3 {
                continue;
            }
            let mut prev = row.cols[0];
            for i in 1..(n - 1) {
                let cur = row.cols[i];
                let next = row.cols[i + 1];
                row.cols[i] = cur + ((prev + next) * 0.5 - cur) * 0.14;
                prev = cur;
            }
            row.cols[0] *= 0.7;
            row.cols[n - 1] *= 0.7;
        }
    }

    /// Paints small heaps of snow on the tops of the letters plus soft contact shadow where the rising main drift presses against the text.
    pub(super) fn paint(&self, p: &Painter, drift: &SnowDrift, card: Rect, sprites: &mut SpriteBatch) {
        for (row_idx, row) in self.rows.iter().enumerate() {
            let n = row.cols.len();
            if n < 2 {
                continue;
            }
            // Contact ambient occlusion where the main snowdrift climbs right up to this text row.
            let mid_x = row.rect.center().x - card.left();
            let drift_top = card.bottom() - drift.height_at(mid_x);
            if drift_top <= row.rect.bottom() + 10.0 && drift_top >= row.rect.top() - 12.0 {
                sprites.quad(
                    Pos2::new(row.rect.center().x, row.rect.bottom() - 1.0),
                    row.rect.width() + 20.0,
                    15.0,
                    0.0,
                    Sprite::SoftShadow,
                    THEME.bg_dark.gamma_multiply(0.35),
                );
            }

            // Small heaps on the tops of the letters with bare gaps between them: a whole line of
            // snow would read as an overline.
            let height = |x: f32| {
                let u = ((x - row.rect.left()) / row.rect.width().max(1.0)).clamp(0.0, 1.0);
                let at = u * (n - 1) as f32;
                let i = (at as usize).min(n - 2);
                let h = row.cols[i] + (row.cols[i + 1] - row.cols[i]) * (at - i as f32);
                let island = fbm1(x * 0.052 + row_idx as f32 * 7.3, 919);
                h.min(9.0) * ((island + 0.05) / 0.45).clamp(0.0, 1.0)
            };
            let edge = row.rect.top() + 3.0;
            paint_cap(p, row.rect.left(), row.rect.right(), |_| edge, height);
        }
    }
}

// ---------------------------------------------------------------- flying snow clods & powder puffs

/// Snow shaken off a tab: it falls to the bottom of the window and stays there.
#[derive(Clone, Copy, Debug)]
pub(super) struct Lump {
    pub(super) pos: Pos2,
    pub(super) vel: Vec2,
    /// How much snow it is, in square points of the drift.
    pub(super) area: f32,
    pub(super) rot: f32,
    pub(super) rot_vel: f32,
}

impl Lump {
    pub(super) fn step(&mut self, wind: WindSample, dt: f32) {
        self.vel.x += (wind.base_x * 0.2 - self.vel.x) * (0.6 * dt).min(1.0);
        self.vel.y = (self.vel.y + 420.0 * dt).min(620.0);
        self.pos += self.vel * dt;
        self.rot += self.rot_vel * dt;
    }

    pub(super) fn paint(&self, sprites: &mut SpriteBatch) {
        let pal = palette::snow_colors();
        let size = (self.area.max(0.0).sqrt() * 1.35).clamp(4.0, 15.0);
        let color = |c: Color32| c.gamma_multiply(0.96);
        sprites.quad_gradient(
            self.pos,
            size,
            size * 0.88,
            self.rot,
            Sprite::SnowClump,
            color(pal.crest_hi),
            color(pal.crest_lo),
        );
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct SnowClod {
    pub(super) pos: Pos2,
    pub(super) vel: Vec2,
    pub(super) size: f32,
    pub(super) rot: f32,
    pub(super) rot_vel: f32,
    pub(super) life: f32,
    pub(super) max_life: f32,
    pub(super) is_puff: bool,
}

impl SnowClod {
    pub(super) fn spawn_clod(pos: Pos2, vel: Vec2, size: f32, rng: &mut Rng) -> Self {
        let max_life = rng.range(0.55, 1.15);
        Self {
            pos,
            vel,
            size,
            rot: rng.range(0.0, TAU),
            rot_vel: rng.range(-8.0, 8.0),
            life: max_life,
            max_life,
            is_puff: false,
        }
    }

    pub(super) fn spawn_puff(pos: Pos2, vel: Vec2, size: f32, rng: &mut Rng) -> Self {
        let max_life = rng.range(0.45, 0.95);
        Self {
            pos,
            vel,
            size,
            rot: rng.range(0.0, TAU),
            rot_vel: rng.range(-1.8, 1.8),
            life: max_life,
            max_life,
            is_puff: true,
        }
    }

    /// Advances physics and returns `false` once expired.
    pub(super) fn step(&mut self, wind: WindSample, dt: f32) -> bool {
        self.life -= dt;
        if self.life <= 0.0 {
            return false;
        }
        if self.is_puff {
            // Powder clouds expand, drag quickly, and drift on the wind.
            self.vel.x += (wind.base_x * 0.7 - self.vel.x) * (2.6 * dt).min(1.0);
            self.vel.y += (14.0 - self.vel.y) * (2.2 * dt).min(1.0);
            self.size += 11.0 * dt;
        } else {
            // Heavy snow clods arc under gravity and catch slight wind drag.
            self.vel.x += (wind.base_x * 0.35 - self.vel.x) * (0.9 * dt).min(1.0);
            self.vel.y += 235.0 * dt;
        }
        self.pos += self.vel * dt;
        self.rot += self.rot_vel * dt;
        true
    }

    pub(super) fn paint(&self, sprites: &mut SpriteBatch) {
        let frac = (self.life / self.max_life).clamp(0.0, 1.0);
        let pal = palette::snow_colors();
        if self.is_puff {
            let alpha = (frac * (1.0 - frac) * 3.2).min(1.0) * 0.34;
            sprites.quad(
                self.pos,
                self.size,
                self.size,
                self.rot,
                Sprite::SmokePuff,
                pal.crest_hi.gamma_multiply(alpha),
            );
        } else {
            let alpha = (frac * 1.4).min(1.0) * 0.94;
            sprites.quad_gradient(
                self.pos,
                self.size,
                self.size * 0.9,
                self.rot,
                Sprite::SnowClump,
                pal.crest_hi.gamma_multiply(alpha),
                pal.crest_lo.gamma_multiply(alpha),
            );
        }
    }
}

// ---------------------------------------------------------------- New Year fireworks (Dec 31 & Jan 1)

/// Whether a calendar day gets celebratory fireworks in the Workshop empty column.
/// True on December 31 and January 1.
pub fn is_fireworks_day(month: u32, day: u32) -> bool {
    matches!((month, day), (12, 31) | (1, 1))
}

/// Runtime check for fireworks mode: Dec 31 / Jan 1, or forced via `RWMM_FIREWORKS=1` for screenshots.
pub(super) fn fireworks_active_today() -> bool {
    if std::env::var("RWMM_FIREWORKS")
        .ok()
        .is_some_and(|v| matches!(v.as_str(), "1" | "true" | "yes"))
    {
        return true;
    }
    use chrono::Datelike;
    let today = chrono::Local::now().date_naive();
    is_fireworks_day(today.month(), today.day())
}

#[derive(Clone, Debug)]
struct Rocket {
    pos: Pos2,
    prev: Pos2,
    vel: Vec2,
    target_y: f32,
    color_idx: u32,
}

#[derive(Clone, Debug)]
struct FireworkSpark {
    pos: Pos2,
    prev: Pos2,
    vel: Vec2,
    life: f32,
    max_life: f32,
    color: Color32,
    size: f32,
    crackle: bool,
}

#[derive(Clone, Debug, Default)]
pub(super) struct FireworkSystem {
    rockets: Vec<Rocket>,
    sparks: Vec<FireworkSpark>,
    /// Brief luminous sky blooms left at recent detonation centers: `(pos, color, age)`.
    blooms: Vec<(Pos2, Color32, f32)>,
    next_auto: f32,
    /// Brief ambient warm glow 0..1 illuminating the snowdrift below when a shell bursts.
    pub(super) flash: f32,
}

impl FireworkSystem {
    /// Launches a rocket from the bottom of `rect` aiming toward `target`.
    pub(super) fn launch(&mut self, rect: Rect, target: Pos2, rng: &mut Rng) {
        if self.rockets.len() >= 4 {
            return;
        }
        let start_x = (target.x + rng.range(-36.0, 36.0)).clamp(rect.left() + 24.0, rect.right() - 24.0);
        let start = Pos2::new(start_x, rect.bottom() - 8.0);
        let target_y = target.y.clamp(rect.top() + 34.0, rect.top() + rect.height() * 0.52);
        let travel_y = (start.y - target_y).max(60.0);
        // Aim slightly arcing with gravity = 150 px/s^2 so apex hits near target_y.
        let vy = -((2.0 * 150.0 * travel_y).sqrt()).clamp(180.0, 340.0);
        let flight_t = (-vy / 150.0).max(0.4);
        let vx = (target.x - start.x) / flight_t;
        self.rockets.push(Rocket {
            pos: start,
            prev: start,
            vel: Vec2::new(vx, vy),
            target_y,
            color_idx: rng.next_u32() % 5,
        });
    }

    pub(super) fn step(&mut self, rect: Rect, dt: f32, auto_fire: bool, rng: &mut Rng) {
        self.flash = (self.flash - dt * 1.8).max(0.0);

        if auto_fire {
            self.next_auto -= dt;
            if self.next_auto <= 0.0 {
                let target = Pos2::new(
                    rect.left() + rng.range(0.18, 0.82) * rect.width(),
                    rect.top() + rng.range(0.14, 0.38) * rect.height(),
                );
                self.launch(rect, target, rng);
                self.next_auto = rng.range(1.7, 3.1);
            }
        }

        // Advance rockets and detonate at apex/target height.
        let mut detonated = Vec::new();
        self.rockets.retain_mut(|r| {
            r.prev = r.pos;
            r.vel.y += 150.0 * dt;
            r.pos += r.vel * dt;
            if r.vel.y >= -18.0 || r.pos.y <= r.target_y {
                detonated.push((r.pos, r.color_idx));
                false
            } else {
                true
            }
        });

        for (origin, color_idx) in detonated {
            self.detonate(origin, color_idx, rng);
        }

        self.blooms.retain_mut(|(_, _, age)| {
            *age += dt;
            *age < 0.55
        });

        // Advance burst sparks with drag and gravity.
        let mut i = 0;
        while i < self.sparks.len() {
            let s = &mut self.sparks[i];
            s.life -= dt;
            if s.life <= 0.0 {
                self.sparks.swap_remove(i);
                continue;
            }
            s.prev = s.pos;
            s.vel *= (1.0 - 1.75 * dt).max(0.0);
            s.vel.y += 58.0 * dt;
            s.pos += s.vel * dt;
            i += 1;
        }
    }

    fn detonate(&mut self, origin: Pos2, color_idx: u32, rng: &mut Rng) {
        self.flash = (self.flash + 0.90).min(1.0);
        let primary = bulb_color(color_idx);
        let secondary = bulb_color(color_idx + 2);
        self.blooms.push((origin, primary, 0.0));
        let count = 34usize;
        // Cap total live sparks so rapid clicking stays effortless (<0.05ms).
        let budget = 150usize.saturating_sub(self.sparks.len());
        let n = count.min(budget);
        for k in 0..n {
            let angle = (k as f32 / n.max(1) as f32) * TAU + rng.range(-0.14, 0.14);
            let ring = if k % 3 == 0 { 0.56 } else { 1.0 };
            let speed = rng.range(72.0, 148.0) * ring;
            let color = if k % 4 == 0 {
                mix(secondary, THEME.text_primary, 0.35)
            } else {
                mix(primary, THEME.text_primary, 0.20)
            };
            let max_life = rng.range(0.90, 1.55);
            self.sparks.push(FireworkSpark {
                pos: origin,
                prev: origin,
                vel: Vec2::angled(angle) * speed,
                life: max_life,
                max_life,
                color,
                size: rng.range(3.5, 5.8),
                crackle: k % 4 == 0,
            });
        }
    }

    pub(super) fn paint(&self, sprites: &mut SpriteBatch) {
        // Soft luminous burst blooms in the dark sky.
        for &(pos, col, age) in &self.blooms {
            let q = (age / 0.55).clamp(0.0, 1.0);
            let sz = 46.0 + 78.0 * q;
            sprites.quad(pos, sz, sz, 0.0, Sprite::SoftGlow, col.gamma_multiply((1.0 - q) * 0.34));
        }
        // Rising rockets with glowing ember tails.
        for r in &self.rockets {
            let col = bulb_color(r.color_idx);
            let tail = r.pos - r.vel * 0.09;
            sprites.streak(
                tail,
                r.pos,
                3.0,
                Sprite::SoftGlow,
                col.gamma_multiply(0.0),
                THEME.text_primary.gamma_multiply(0.9),
            );
            sprites.quad(r.pos, 10.0, 10.0, 0.0, Sprite::SoftGlow, col.gamma_multiply(0.5));
            sprites.quad(r.pos, 4.5, 4.5, 0.0, Sprite::Sparkle, THEME.text_primary);
        }

        // Burst sparks with fading trails and soft halos.
        for s in &self.sparks {
            let frac = (s.life / s.max_life).clamp(0.0, 1.0);
            let alpha = (frac * frac).min(1.0);
            let tail = s.pos - s.vel * 0.11;
            sprites.streak(
                tail,
                s.pos,
                s.size * 0.72,
                Sprite::SoftGlow,
                s.color.gamma_multiply(0.0),
                s.color.gamma_multiply(alpha * 0.88),
            );
            sprites.quad(
                s.pos,
                s.size * 3.0,
                s.size * 3.0,
                0.0,
                Sprite::SoftGlow,
                s.color.gamma_multiply(alpha * 0.35),
            );
            let glint = if s.crackle && frac < 0.45 {
                Sprite::Sparkle
            } else {
                Sprite::FireflyCore
            };
            sprites.quad(
                s.pos,
                s.size * 1.35,
                s.size * 1.35,
                0.0,
                glint,
                mix(s.color, THEME.text_primary, 0.45).gamma_multiply(alpha),
            );
        }
    }
}
