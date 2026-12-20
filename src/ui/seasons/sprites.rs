//! Procedurally generated soft-edged sprite atlas for seasonal effects.
//!
//! Built once per `egui::Context` as a single 256×256 RGBA texture (4×4 grid of 64×64 tiles).
//! Every tile stores neutral white/shaded luminance and smooth alpha so vertex colors from
//! `THEME` tint it live without rebuilding textures when the user switches themes.

use std::f32::consts::{PI, TAU};
use std::sync::{Mutex, OnceLock};

use eframe::egui::{
    self, Color32, ColorImage, Mesh, Pos2, Rect, Shape, TextureHandle, TextureId, TextureOptions, Vec2,
};

use super::pixel_art::{self, snap_angle_45};

const ATLAS_SIZE: usize = 256;
const TILE_SIZE: usize = 64;
const GRID: usize = 4;

/// Which 64×64 tile to sample inside the seasonal sprite atlas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sprite {
    SoftGlow = 0,
    SoftDot = 1,
    SnowCrystalA = 2,
    SnowCrystalB = 3,
    SnowClump = 4,
    Sparkle = 5,
    LeafMaple = 6,
    LeafBirch = 7,
    Petal = 8,
    RainDrop = 9,
    Ripple = 10,
    LeafOak = 11,
    FireflyCore = 12,
    SnowGrain = 13,
    SoftShadow = 14,
    SmokePuff = 15,
}

impl Sprite {
    /// UV rect inset by 1.5 px so linear filtering never samples a neighboring tile.
    fn uv(self) -> Rect {
        let idx = self as usize;
        let col = idx % GRID;
        let row = idx / GRID;
        let inv = 1.0 / ATLAS_SIZE as f32;
        let pad = 1.5;
        let u0 = (col * TILE_SIZE) as f32 + pad;
        let v0 = (row * TILE_SIZE) as f32 + pad;
        let u1 = ((col + 1) * TILE_SIZE) as f32 - pad;
        let v1 = ((row + 1) * TILE_SIZE) as f32 - pad;
        Rect::from_min_max(Pos2::new(u0 * inv, v0 * inv), Pos2::new(u1 * inv, v1 * inv))
    }
}

/// Returns the cached seasonal sprite atlas texture for `ctx`, generating it on first use.
/// Also caches a companion `TextureOptions::NEAREST` pixel-art leaf atlas mapped by `tex.id()`
/// so leaves always sample with crisp nearest-neighbor filtering without altering call sites.
pub(super) fn atlas(ctx: &egui::Context) -> TextureHandle {
    let key = egui::Id::unique("seasons_sprite_atlas_v2");
    if let Some(handle) = ctx.data(|d| d.get_temp::<TextureHandle>(key)) {
        return handle;
    }
    let image = build_atlas_image();
    let handle = ctx.load_texture("seasons_sprite_atlas", image, TextureOptions::LINEAR);
    let leaf_handle = ctx.load_texture(
        "seasons_leaf_pixel_atlas",
        build_leaf_atlas_image(),
        TextureOptions::NEAREST,
    );
    register_leaf_atlas(handle.id(), leaf_handle.id());
    // Keep the texture handle alive for the lifetime of this egui::Context.
    ctx.data_mut(|d| {
        d.insert_temp(key, handle.clone());
        d.insert_temp(egui::Id::unique("seasons_leaf_pixel_atlas_v1"), leaf_handle);
    });
    handle
}

fn leaf_atlas_map() -> &'static Mutex<Vec<(TextureId, TextureId)>> {
    static MAP: OnceLock<Mutex<Vec<(TextureId, TextureId)>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(Vec::new()))
}

fn register_leaf_atlas(main_id: TextureId, leaf_id: TextureId) {
    if let Ok(mut map) = leaf_atlas_map().lock() {
        if let Some(entry) = map.iter_mut().find(|(k, _)| *k == main_id) {
            entry.1 = leaf_id;
        } else {
            map.push((main_id, leaf_id));
        }
    }
}

fn leaf_atlas_id(main_id: TextureId) -> Option<TextureId> {
    leaf_atlas_map()
        .lock()
        .ok()
        .and_then(|map| map.iter().find(|(k, _)| *k == main_id).map(|(_, v)| *v))
}

fn leaf_uv(sprite: Sprite) -> Option<Rect> {
    let col = match sprite {
        Sprite::LeafMaple => 0,
        Sprite::LeafBirch => 1,
        Sprite::LeafOak => 2,
        _ => return None,
    };
    let atlas_w = 96.0_f32;
    let atlas_h = 32.0_f32;
    let u0 = (col as f32 * 32.0) / atlas_w;
    let u1 = ((col + 1) as f32 * 32.0) / atlas_w;
    Some(Rect::from_min_max(Pos2::new(u0, 0.0), Pos2::new(u1, 32.0 / atlas_h)))
}

fn build_leaf_atlas_image() -> ColorImage {
    let w = 96usize;
    let h = 32usize;
    let mut pixels = vec![Color32::TRANSPARENT; w * h];
    let masks = pixel_art::leaf_masks();
    for (col, img) in [&masks.maple, &masks.birch, &masks.oak].into_iter().enumerate() {
        let [sw, sh] = img.size;
        let ox = col * 32 + (32usize.saturating_sub(sw)) / 2;
        let oy = (32usize.saturating_sub(sh)) / 2;
        for sy in 0..sh.min(30) {
            for sx in 0..sw.min(30) {
                let c = img.pixels[sy * sw + sx];
                if c.a() >= 128 {
                    let dx = ox + sx;
                    let dy = oy + sy;
                    if dx < w && dy < h {
                        pixels[dy * w + dx] = Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 255);
                    }
                }
            }
        }
    }
    ColorImage::new([w, h], pixels)
}

/// Batches many textured quads from the shared atlas into a single `egui::Mesh`, routing
/// pixel-art autumn leaves to the companion `TextureOptions::NEAREST` leaf atlas.
pub(super) struct SpriteBatch {
    mesh: Mesh,
    leaf_mesh: Option<Mesh>,
}

impl SpriteBatch {
    pub(super) fn new(tex: &TextureHandle) -> Self {
        Self {
            mesh: Mesh::with_texture(tex.id()),
            leaf_mesh: leaf_atlas_id(tex.id()).map(Mesh::with_texture),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.mesh.indices.is_empty() && self.leaf_mesh.as_ref().is_none_or(|m| m.indices.is_empty())
    }

    /// Adds a rotated quad centered at `center` with full width `w` and height `h`.
    pub(super) fn quad(&mut self, center: Pos2, w: f32, h: f32, angle: f32, sprite: Sprite, color: Color32) {
        self.quad_gradient(center, w, h, angle, sprite, color, color);
    }

    /// Adds a rotated quad with separate top and bottom vertex colors (useful for two-tone
    /// leaves, lit snow puffs, and shaded petals).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn quad_gradient(
        &mut self,
        center: Pos2,
        w: f32,
        h: f32,
        angle: f32,
        sprite: Sprite,
        top_color: Color32,
        bottom_color: Color32,
    ) {
        if w <= 0.1 || h <= 0.1 || (top_color.a() == 0 && bottom_color.a() == 0) {
            return;
        }
        // Leaves and petals rotate in crisp 45° steps.
        let is_leaf = matches!(sprite, Sprite::LeafMaple | Sprite::LeafBirch | Sprite::LeafOak);
        let eff_angle = if is_leaf || sprite == Sprite::Petal {
            snap_angle_45(angle)
        } else {
            angle
        };
        let (target_mesh, uv) = if let (Some(l_uv), Some(l_mesh)) = (leaf_uv(sprite), self.leaf_mesh.as_mut()) {
            (l_mesh, l_uv)
        } else {
            (&mut self.mesh, sprite.uv())
        };
        let hw = w * 0.5;
        let hh = h * 0.5;
        let (s, c) = eff_angle.sin_cos();
        let rot = |dx: f32, dy: f32| Pos2::new(center.x + dx * c - dy * s, center.y + dx * s + dy * c);

        let base = target_mesh.vertices.len() as u32;
        target_mesh.vertices.push(egui::epaint::Vertex {
            pos: rot(-hw, -hh),
            uv: uv.left_top(),
            color: top_color,
        });
        target_mesh.vertices.push(egui::epaint::Vertex {
            pos: rot(hw, -hh),
            uv: uv.right_top(),
            color: top_color,
        });
        target_mesh.vertices.push(egui::epaint::Vertex {
            pos: rot(hw, hh),
            uv: uv.right_bottom(),
            color: bottom_color,
        });
        target_mesh.vertices.push(egui::epaint::Vertex {
            pos: rot(-hw, hh),
            uv: uv.left_bottom(),
            color: bottom_color,
        });
        target_mesh.add_triangle(base, base + 1, base + 2);
        target_mesh.add_triangle(base, base + 2, base + 3);
    }

    /// Adds an oriented trail quad from `tail` to `head` with perpendicular width `width`.
    pub(super) fn streak(
        &mut self,
        tail: Pos2,
        head: Pos2,
        width: f32,
        sprite: Sprite,
        tail_color: Color32,
        head_color: Color32,
    ) {
        let delta = head - tail;
        let len = delta.length();
        if len < 0.25 || width <= 0.1 {
            return;
        }
        let dir = delta / len;
        let perp = Vec2::new(-dir.y, dir.x) * (width * 0.5);
        let uv = sprite.uv();
        let base = self.mesh.vertices.len() as u32;
        self.mesh.vertices.push(egui::epaint::Vertex {
            pos: tail - perp,
            uv: uv.left_top(),
            color: tail_color,
        });
        self.mesh.vertices.push(egui::epaint::Vertex {
            pos: tail + perp,
            uv: uv.right_top(),
            color: tail_color,
        });
        self.mesh.vertices.push(egui::epaint::Vertex {
            pos: head + perp,
            uv: uv.right_bottom(),
            color: head_color,
        });
        self.mesh.vertices.push(egui::epaint::Vertex {
            pos: head - perp,
            uv: uv.left_bottom(),
            color: head_color,
        });
        self.mesh.add_triangle(base, base + 1, base + 2);
        self.mesh.add_triangle(base, base + 2, base + 3);
    }

    pub(super) fn into_shape(self) -> egui::Shape {
        let has_main = !self.mesh.indices.is_empty();
        match self.leaf_mesh {
            Some(leaves) if !leaves.indices.is_empty() && has_main => {
                Shape::Vec(vec![Shape::mesh(self.mesh), Shape::mesh(leaves)])
            }
            Some(leaves) if !leaves.indices.is_empty() => Shape::mesh(leaves),
            _ => Shape::mesh(self.mesh),
        }
    }
}

// ---------------------------------------------------------------- procedural atlas builder

/// Generates the 256×256 procedural RGBA sprite atlas. Runs once per context.
pub(super) fn build_atlas_image() -> ColorImage {
    let mut pixels = vec![Color32::TRANSPARENT; ATLAS_SIZE * ATLAS_SIZE];
    for tile_idx in 0..(GRID * GRID) {
        let col = tile_idx % GRID;
        let row = tile_idx / GRID;
        let ox = col * TILE_SIZE;
        let oy = row * TILE_SIZE;
        for py in 0..TILE_SIZE {
            for px in 0..TILE_SIZE {
                // Normalized coordinates in [-1, 1] with a 3-pixel margin inside each 64×64 cell.
                let nx = (px as f32 + 0.5 - TILE_SIZE as f32 * 0.5) / (TILE_SIZE as f32 * 0.44);
                let ny = (py as f32 + 0.5 - TILE_SIZE as f32 * 0.5) / (TILE_SIZE as f32 * 0.44);
                let (lum, alpha) = sample_tile(tile_idx, nx, ny);
                // Smoothly clamp to zero near tile borders so bilinear filtering stays spotless.
                let edge_x = (px.min(TILE_SIZE - 1 - px) as f32 / 3.0).clamp(0.0, 1.0);
                let edge_y = (py.min(TILE_SIZE - 1 - py) as f32 / 3.0).clamp(0.0, 1.0);
                let a = (alpha * edge_x * edge_y).clamp(0.0, 1.0);
                let l = (lum.clamp(0.0, 1.0) * 255.0).round() as u8;
                let au = (a * 255.0).round() as u8;
                pixels[(oy + py) * ATLAS_SIZE + (ox + px)] = Color32::from_rgba_unmultiplied(l, l, l, au);
            }
        }
    }
    ColorImage::new([ATLAS_SIZE, ATLAS_SIZE], pixels)
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Distance from point `(x, y)` to line segment `(ax, ay)-(bx, by)`.
fn seg_dist(x: f32, y: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let dx = bx - ax;
    let dy = by - ay;
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 1e-6 {
        (((x - ax) * dx + (y - ay) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let px = ax + dx * t;
    let py = ay + dy * t;
    ((x - px).powi(2) + (y - py).powi(2)).sqrt()
}

/// Evaluates `(luminance, alpha)` for tile `idx` at normalized coords `(x, y)` in ~[-1.13, 1.13].
fn sample_tile(idx: usize, x: f32, y: f32) -> (f32, f32) {
    let r = (x * x + y * y).sqrt();
    match idx {
        // 0: SoftGlow — wide Gaussian bloom for garland bulbs, fireflies, sparkles.
        0 => {
            let a = (-r * r * 4.2).exp() * smoothstep(1.05, 0.4, r);
            (1.0, a)
        }
        // 1: SoftDot — feathery snow bokeh / soft flake.
        1 => {
            let a = (1.0 - smoothstep(0.18, 0.92, r)).powf(1.35);
            let lum = 0.88 + 0.12 * (1.0 - r.min(1.0));
            (lum, a)
        }
        // 2: SnowCrystalA — 6-armed dendritic snowflake with side needles and soft glow.
        2 => {
            let theta = y.atan2(x);
            let sector = ((theta.rem_euclid(TAU / 6.0)) - PI / 6.0).abs();
            // Local coordinates aligned with the nearest of 6 arms.
            let along = r * sector.cos();
            let across = r * sector.sin();
            // Main arm spine.
            let d_main = seg_dist(along, across, 0.0, 0.0, 0.88, 0.0);
            // Two pairs of angled side dendrites along each arm.
            let d_b1 = seg_dist(along, across, 0.36, 0.0, 0.58, 0.22);
            let d_b2 = seg_dist(along, across, 0.60, 0.0, 0.77, 0.16);
            // Inner hexagonal ring.
            let d_hex = (along - 0.20).abs().max(across - 0.13);
            let d = d_main.min(d_b1).min(d_b2).min(d_hex.abs());
            let crystal = 1.0 - smoothstep(0.032, 0.095, d);
            let core = 1.0 - smoothstep(0.08, 0.22, r);
            let halo = (-r * r * 5.0).exp() * 0.24;
            let alpha = (crystal * 0.92 + core * 0.35 + halo).min(1.0) * smoothstep(1.02, 0.80, r);
            let lum = 0.86 + 0.14 * (core.max(crystal));
            (lum, alpha)
        }
        // 3: SnowCrystalB — 6-pointed crystalline star plate.
        3 => {
            let theta = y.atan2(x);
            let star = 0.62 + 0.28 * (theta * 6.0).cos();
            let plate = 1.0 - smoothstep(star - 0.16, star + 0.08, r);
            let ridge = 1.0 - smoothstep(0.03, 0.12, (theta * 3.0).sin().abs() * r);
            let lum = 0.84 + 0.16 * ridge;
            let alpha = (plate * 0.92 + (-r * r * 4.8).exp() * 0.2).min(1.0);
            (lum, alpha)
        }
        // 4: SnowClump — organic lumpy snowball/clod with top-left highlight and underside shade.
        4 => {
            let theta = y.atan2(x);
            let bump = 0.76 + 0.10 * (theta * 3.0 + 0.6).sin() + 0.07 * (theta * 5.0 - 1.1).cos();
            let a = 1.0 - smoothstep(bump - 0.18, bump + 0.10, r);
            let shade = (0.78 - 0.22 * y - 0.12 * x).clamp(0.55, 1.0);
            (shade, a)
        }
        // 5: Sparkle — crisp 4-point diamond glint with soft center halo.
        5 => {
            let ax = x.abs();
            let ay = y.abs();
            let spike_h = (1.0 - smoothstep(0.0, 0.95, ax)) * (1.0 - smoothstep(0.02, 0.11, ay));
            let spike_v = (1.0 - smoothstep(0.0, 0.95, ay)) * (1.0 - smoothstep(0.02, 0.11, ax));
            let core = (-r * r * 14.0).exp();
            let halo = (-r * r * 4.5).exp() * 0.35;
            let a = (spike_h.max(spike_v) * 0.95 + core + halo).min(1.0);
            (1.0, a)
        }
        // 6: LeafMaple — lobed autumn leaf with midrib, lateral veins, and two-half 3D shading.
        6 => sample_leaf_maple(x, y),
        // 7: LeafBirch — teardrop serrated leaf with curved midrib and lateral veins.
        7 => sample_leaf_birch(x, y),
        // 8: Petal — notched cherry blossom petal with translucent base and luminous rim.
        8 => sample_petal(x, y),
        // 9: RainDrop — sleek vertical motion-blurred rain streak (head at +y, tail at -y).
        9 => {
            let w = 0.16 * (0.35 + 0.65 * smoothstep(-0.9, 0.7, y));
            let body = (1.0 - smoothstep(w * 0.4, w, x.abs()))
                * smoothstep(-0.98, -0.25, y)
                * (1.0 - smoothstep(0.68, 0.96, y));
            let head = 1.0 - smoothstep(0.06, 0.22, ((x * 1.4).powi(2) + (y - 0.68).powi(2)).sqrt());
            let a = (body * 0.78 + head * 0.45).min(1.0);
            let lum = 0.75 + 0.25 * smoothstep(-0.4, 0.75, y);
            (lum, a)
        }
        // 10: Ripple — concentric water ring with soft falloff.
        10 => {
            let outer = (-((r - 0.76) / 0.085).powi(2)).exp();
            let inner = (-((r - 0.44) / 0.08).powi(2)).exp() * 0.45;
            let a = (outer + inner).min(1.0) * smoothstep(1.02, 0.85, r);
            (0.95, a)
        }
        // 11: LeafOak — scalloped autumn oak leaf with distinct central vein.
        11 => sample_leaf_oak(x, y),
        // 12: FireflyCore — bright concentrated bioluminescent core + warm inner aura.
        12 => {
            let core = (-r * r * 18.0).exp();
            let mid = (-r * r * 4.5).exp() * 0.55;
            let a = (core + mid).min(1.0) * smoothstep(1.02, 0.55, r);
            let lum = 0.82 + 0.18 * core;
            (lum, a)
        }
        // 13: SnowGrain — soft stippled crystalline patch for snowdrift surface texture.
        13 => {
            let env = (-r * r * 3.2).exp() * smoothstep(1.0, 0.45, r);
            let gx = (x * 14.0).sin() * (y * 14.0 + 1.3).cos();
            let gy = (x * 23.0 - 0.7).cos() * (y * 19.0 + 0.4).sin();
            let grain = (gx * 0.5 + gy * 0.5) * 0.5 + 0.5;
            let a = env * (0.25 + 0.75 * grain * grain);
            (0.85 + 0.15 * grain, a)
        }
        // 14: SoftShadow — smooth elliptical ambient-occlusion blob.
        14 => {
            let d = (x * x * 0.95 + y * y * 1.45).sqrt();
            let a = (-d * d * 3.8).exp() * smoothstep(1.02, 0.35, d);
            (1.0, a)
        }
        // 15: SmokePuff — wispy soft powder cloud (for shoveled snow dust & firework smoke).
        _ => {
            let c1 = ((x - 0.16).powi(2) + (y + 0.08).powi(2)).sqrt();
            let c2 = ((x + 0.20).powi(2) + (y - 0.06).powi(2)).sqrt();
            let c3 = ((x + 0.02).powi(2) + (y + 0.14).powi(2)).sqrt();
            let puff = ((-c1 * c1 * 4.2).exp() * 0.65 + (-c2 * c2 * 4.5).exp() * 0.60 + (-c3 * c3 * 5.0).exp() * 0.55)
                .min(1.0);
            let a = puff * smoothstep(1.02, 0.42, r);
            let lum = 0.86 - 0.14 * y;
            (lum, a)
        }
    }
}

/// Samples a nearest-neighbor pixel from an embedded grayscale leaf mask into normalized [-1, 1] space.
fn sample_leaf_mask(img: &ColorImage, x: f32, y: f32) -> (f32, f32) {
    let [w, h] = img.size;
    let max_dim = w.max(h) as f32;
    let u = (x * 0.5 + 0.5) * max_dim - (max_dim - w as f32) * 0.5;
    let v = (y * 0.5 + 0.5) * max_dim - (max_dim - h as f32) * 0.5;
    let ix = u.floor() as isize;
    let iy = v.floor() as isize;
    if ix < 0 || iy < 0 || ix >= w as isize || iy >= h as isize {
        return (0.0, 0.0);
    }
    let c = img.pixels[iy as usize * w + ix as usize];
    if c.a() < 128 {
        return (0.0, 0.0);
    }
    (c.r() as f32 / 255.0, 1.0)
}

/// 5-lobed autumn maple leaf from the embedded pixel-art PNG mask.
fn sample_leaf_maple(x: f32, y: f32) -> (f32, f32) {
    sample_leaf_mask(&pixel_art::leaf_masks().maple, x, y)
}

/// Teardrop serrated birch leaf from the embedded pixel-art PNG mask.
fn sample_leaf_birch(x: f32, y: f32) -> (f32, f32) {
    sample_leaf_mask(&pixel_art::leaf_masks().birch, x, y)
}

/// Scalloped oak leaf from the embedded pixel-art PNG mask.
fn sample_leaf_oak(x: f32, y: f32) -> (f32, f32) {
    sample_leaf_mask(&pixel_art::leaf_masks().oak, x, y)
}

/// Delicate notched cherry/apple blossom petal oriented along x (-x base, +x notched tip).
fn sample_petal(x: f32, y: f32) -> (f32, f32) {
    let t = ((x + 0.82) / 1.68).clamp(0.0, 1.0);
    // Wider toward the rounded tip, tapering smoothly to the attachment point.
    let half_w = (t * PI).sin().powf(0.75) * (0.42 + 0.36 * t);
    // Subtle cleft notch right at the tip (+x, y ≈ 0).
    let tip_notch = if x > 0.52 {
        (0.20 * (1.0 - (y.abs() / 0.24).min(1.0))).max(0.0)
    } else {
        0.0
    };
    let eff_x = x + tip_notch;
    let inside = if (-0.84..=0.88).contains(&eff_x) {
        let edge_y = 1.0 - smoothstep(half_w - 0.08, half_w + 0.05, y.abs());
        let edge_tip = 1.0 - smoothstep(0.74, 0.88, eff_x);
        edge_y * edge_tip
    } else {
        0.0
    };
    // Soft translucent base brightening toward the velvety tip.
    let lum = (0.82 + 0.18 * t - 0.06 * (y * 1.4).abs()).clamp(0.65, 1.0);
    let alpha = inside * (0.68 + 0.32 * smoothstep(0.0, 0.35, t));
    (lum, alpha)
}
