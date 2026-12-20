//! Embedded 2D pixel-art PNG sprites loaded once per `egui::Context` with `TextureOptions::NEAREST`.
//!
//! Colonists are split into rigid upright body + striding left/right legs + pivoted hand/tool
//! layers so they genuinely walk and sweep/shovel/water without rubbery warping. Trucks are split
//! into clean bodies + independently rotating pixel tires.

use std::f32::consts::FRAC_PI_4;
use std::sync::OnceLock;

use eframe::egui::{self, Color32, ColorImage, Mesh, Painter, Pos2, Shape, TextureHandle, TextureOptions, Vec2};

const PNG_PAWN_NEWYEAR_BODY: &[u8] = include_bytes!("../../../assets/seasons/pawn_newyear_body.png");
const PNG_PAWN_NEWYEAR_LEG_L: &[u8] = include_bytes!("../../../assets/seasons/pawn_newyear_leg_l.png");
const PNG_PAWN_NEWYEAR_LEG_R: &[u8] = include_bytes!("../../../assets/seasons/pawn_newyear_leg_r.png");

const PNG_PAWN_WINTER_BODY: &[u8] = include_bytes!("../../../assets/seasons/pawn_winter_body.png");
const PNG_PAWN_WINTER_LEG_L: &[u8] = include_bytes!("../../../assets/seasons/pawn_winter_leg_l.png");
const PNG_PAWN_WINTER_LEG_R: &[u8] = include_bytes!("../../../assets/seasons/pawn_winter_leg_r.png");

const PNG_PAWN_AUTUMN_BODY: &[u8] = include_bytes!("../../../assets/seasons/pawn_autumn_body.png");
const PNG_PAWN_AUTUMN_LEG_L: &[u8] = include_bytes!("../../../assets/seasons/pawn_autumn_leg_l.png");
const PNG_PAWN_AUTUMN_LEG_R: &[u8] = include_bytes!("../../../assets/seasons/pawn_autumn_leg_r.png");

const PNG_PAWN_SPRING_BODY: &[u8] = include_bytes!("../../../assets/seasons/pawn_spring_body.png");
const PNG_PAWN_SPRING_LEG_L: &[u8] = include_bytes!("../../../assets/seasons/pawn_spring_leg_l.png");
const PNG_PAWN_SPRING_LEG_R: &[u8] = include_bytes!("../../../assets/seasons/pawn_spring_leg_r.png");

const PNG_TOOL_SHOVEL: &[u8] = include_bytes!("../../../assets/seasons/tool_shovel.png");
const PNG_TOOL_RAKE: &[u8] = include_bytes!("../../../assets/seasons/tool_rake.png");
const PNG_TOOL_WATERING_CAN: &[u8] = include_bytes!("../../../assets/seasons/tool_watering_can.png");

const PNG_PAWN_SLEEPING: &[u8] = include_bytes!("../../../assets/seasons/pawn_sleeping.png");

const PNG_FIR_WINTER: &[u8] = include_bytes!("../../../assets/seasons/fir_tree_winter.png");
const PNG_FIR_NEWYEAR: &[u8] = include_bytes!("../../../assets/seasons/fir_tree_newyear.png");
const PNG_TREE_SPRING: &[u8] = include_bytes!("../../../assets/seasons/tree_spring.png");
const PNG_TREE_SUMMER: &[u8] = include_bytes!("../../../assets/seasons/tree_summer.png");
const PNG_TREE_AUTUMN: &[u8] = include_bytes!("../../../assets/seasons/tree_autumn.png");

const PNG_SWEEPER_SNOWPLOW_BODY: &[u8] = include_bytes!("../../../assets/seasons/sweeper_snowplow_body.png");
const PNG_SWEEPER_LEAF_BODY: &[u8] = include_bytes!("../../../assets/seasons/sweeper_leaf_body.png");
const PNG_SWEEPER_PETAL_BODY: &[u8] = include_bytes!("../../../assets/seasons/sweeper_petal_body.png");
const PNG_WHEEL_SNOWPLOW: &[u8] = include_bytes!("../../../assets/seasons/wheel_snowplow.png");
const PNG_WHEEL_VAN: &[u8] = include_bytes!("../../../assets/seasons/wheel_van.png");

const PNG_BUTTERFLY_AMBER: &[u8] = include_bytes!("../../../assets/seasons/butterfly_amber.png");
const PNG_BUTTERFLY_INFO: &[u8] = include_bytes!("../../../assets/seasons/butterfly_info.png");

pub(super) const PNG_LEAF_MAPLE: &[u8] = include_bytes!("../../../assets/seasons/leaf_maple.png");
pub(super) const PNG_LEAF_BIRCH: &[u8] = include_bytes!("../../../assets/seasons/leaf_birch.png");
pub(super) const PNG_LEAF_OAK: &[u8] = include_bytes!("../../../assets/seasons/leaf_oak.png");

/// Articulated textures for one colonist outfit.
#[derive(Clone)]
pub(super) struct PawnRig {
    pub(super) body: TextureHandle,
    pub(super) leg_l: TextureHandle,
    pub(super) leg_r: TextureHandle,
}

/// Cached set of `TextureOptions::NEAREST` GPU handles for all embedded seasonal pixel sprites.
#[derive(Clone)]
pub(super) struct PixelSprites {
    pub(super) pawn_newyear: PawnRig,
    pub(super) pawn_winter: PawnRig,
    pub(super) pawn_autumn: PawnRig,
    pub(super) pawn_spring: PawnRig,
    pub(super) tool_shovel: TextureHandle,
    pub(super) tool_rake: TextureHandle,
    pub(super) tool_watering_can: TextureHandle,
    pub(super) pawn_sleeping: TextureHandle,
    pub(super) fir_winter: TextureHandle,
    pub(super) fir_newyear: TextureHandle,
    pub(super) tree_spring: TextureHandle,
    pub(super) tree_summer: TextureHandle,
    pub(super) tree_autumn: TextureHandle,
    pub(super) sweeper_snowplow_body: TextureHandle,
    pub(super) sweeper_leaf_body: TextureHandle,
    pub(super) sweeper_petal_body: TextureHandle,
    pub(super) wheel_snowplow: TextureHandle,
    pub(super) wheel_van: TextureHandle,
    pub(super) butterfly_amber: TextureHandle,
    pub(super) butterfly_info: TextureHandle,
}

/// Decodes an embedded PNG once into an `egui::ColorImage`.
pub(super) fn decode_png(bytes: &[u8]) -> ColorImage {
    let img = image::load_from_memory(bytes)
        .expect("embedded seasonal pixel PNG must decode cleanly")
        .to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    ColorImage::from_rgba_unmultiplied(size, img.as_raw())
}

/// Decoded grayscale leaf masks `(maple, birch, oak)` cached once for the process.
pub(super) struct LeafMasks {
    pub(super) maple: ColorImage,
    pub(super) birch: ColorImage,
    pub(super) oak: ColorImage,
}

pub(super) fn leaf_masks() -> &'static LeafMasks {
    static MASKS: OnceLock<LeafMasks> = OnceLock::new();
    MASKS.get_or_init(|| LeafMasks {
        maple: decode_png(PNG_LEAF_MAPLE),
        birch: decode_png(PNG_LEAF_BIRCH),
        oak: decode_png(PNG_LEAF_OAK),
    })
}

/// Returns the cached `TextureOptions::NEAREST` pixel-art sprites for `ctx`.
pub(super) fn sprites(ctx: &egui::Context) -> PixelSprites {
    let key = egui::Id::unique("seasons_pixel_sprites_v2");
    if let Some(cached) = ctx.data(|d| d.get_temp::<PixelSprites>(key)) {
        return cached;
    }
    let load = |name: &str, bytes: &[u8]| ctx.load_texture(name, decode_png(bytes), TextureOptions::NEAREST);
    let set = PixelSprites {
        pawn_newyear: PawnRig {
            body: load("season_px_ny_body", PNG_PAWN_NEWYEAR_BODY),
            leg_l: load("season_px_ny_leg_l", PNG_PAWN_NEWYEAR_LEG_L),
            leg_r: load("season_px_ny_leg_r", PNG_PAWN_NEWYEAR_LEG_R),
        },
        pawn_winter: PawnRig {
            body: load("season_px_wn_body", PNG_PAWN_WINTER_BODY),
            leg_l: load("season_px_wn_leg_l", PNG_PAWN_WINTER_LEG_L),
            leg_r: load("season_px_wn_leg_r", PNG_PAWN_WINTER_LEG_R),
        },
        pawn_autumn: PawnRig {
            body: load("season_px_au_body", PNG_PAWN_AUTUMN_BODY),
            leg_l: load("season_px_au_leg_l", PNG_PAWN_AUTUMN_LEG_L),
            leg_r: load("season_px_au_leg_r", PNG_PAWN_AUTUMN_LEG_R),
        },
        pawn_spring: PawnRig {
            body: load("season_px_sp_body", PNG_PAWN_SPRING_BODY),
            leg_l: load("season_px_sp_leg_l", PNG_PAWN_SPRING_LEG_L),
            leg_r: load("season_px_sp_leg_r", PNG_PAWN_SPRING_LEG_R),
        },
        tool_shovel: load("season_px_tool_shovel", PNG_TOOL_SHOVEL),
        tool_rake: load("season_px_tool_rake", PNG_TOOL_RAKE),
        tool_watering_can: load("season_px_tool_can", PNG_TOOL_WATERING_CAN),
        pawn_sleeping: load("season_px_pawn_sleeping", PNG_PAWN_SLEEPING),
        fir_winter: load("season_px_fir_winter", PNG_FIR_WINTER),
        fir_newyear: load("season_px_fir_newyear", PNG_FIR_NEWYEAR),
        tree_spring: load("season_px_tree_spring", PNG_TREE_SPRING),
        tree_summer: load("season_px_tree_summer", PNG_TREE_SUMMER),
        tree_autumn: load("season_px_tree_autumn", PNG_TREE_AUTUMN),
        sweeper_snowplow_body: load("season_px_sw_snow_body", PNG_SWEEPER_SNOWPLOW_BODY),
        sweeper_leaf_body: load("season_px_sw_leaf_body", PNG_SWEEPER_LEAF_BODY),
        sweeper_petal_body: load("season_px_sw_petal_body", PNG_SWEEPER_PETAL_BODY),
        wheel_snowplow: load("season_px_wheel_snow", PNG_WHEEL_SNOWPLOW),
        wheel_van: load("season_px_wheel_van", PNG_WHEEL_VAN),
        butterfly_amber: load("season_px_butterfly_amber", PNG_BUTTERFLY_AMBER),
        butterfly_info: load("season_px_butterfly_info", PNG_BUTTERFLY_INFO),
    };
    ctx.data_mut(|d| d.insert_temp(key, set.clone()));
    set
}

/// Uniform integer physical-pixel scale converted back to logical points (`round(ppp) / ppp`)
/// so every sprite shares the exact same crisp pixel size on screen across DPI levels.
#[inline]
pub(super) fn pixel_unit(ctx: &egui::Context) -> f32 {
    let ppp = ctx.pixels_per_point().max(0.5);
    ppp.round().max(1.0) / ppp
}

/// Snaps a position to the nearest physical pixel center to avoid sub-pixel shimmer.
#[inline]
pub(super) fn snap_pos(ctx: &egui::Context, pos: Pos2) -> Pos2 {
    let ppp = ctx.pixels_per_point().max(0.5);
    Pos2::new((pos.x * ppp).round() / ppp, (pos.y * ppp).round() / ppp)
}

/// Quantizes an angle in radians to exact 45° increments for crisp pixel-art rotation.
#[inline]
pub(super) fn snap_angle_45(angle: f32) -> f32 {
    (angle / FRAC_PI_4).round() * FRAC_PI_4
}

/// Draws a `NEAREST` sprite centered at `center` with size `size`, optional horizontal flip,
/// rotation `angle`, and vertex `tint`.
pub(super) fn paint_sprite(
    p: &Painter,
    tex: &TextureHandle,
    center: Pos2,
    size: Vec2,
    flip_x: bool,
    angle: f32,
    tint: Color32,
) {
    paint_sprite_pivoted(p, tex, center, Vec2::splat(0.5), size, flip_x, angle, tint);
}

/// Draws a `NEAREST` sprite rotated rigidly around `pivot_uv` (normalized `0..1` inside the texture)
/// placed at world coordinate `pivot_world`. Ideal for spinning tires and shoulder-pivoted tools.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_sprite_pivoted(
    p: &Painter,
    tex: &TextureHandle,
    pivot_world: Pos2,
    pivot_uv: Vec2,
    size: Vec2,
    flip_x: bool,
    angle: f32,
    tint: Color32,
) {
    let (u0, u1) = if flip_x { (1.0, 0.0) } else { (0.0, 1.0) };
    let px_frac = if flip_x { 1.0 - pivot_uv.x } else { pivot_uv.x };
    let x0 = -px_frac * size.x;
    let x1 = (1.0 - px_frac) * size.x;
    let y0 = -pivot_uv.y * size.y;
    let y1 = (1.0 - pivot_uv.y) * size.y;
    let (s, c) = angle.sin_cos();
    let xform = |dx: f32, dy: f32| Pos2::new(pivot_world.x + dx * c - dy * s, pivot_world.y + dx * s + dy * c);

    let mut mesh = Mesh::with_texture(tex.id());
    mesh.vertices.push(egui::epaint::Vertex {
        pos: xform(x0, y0),
        uv: Pos2::new(u0, 0.0),
        color: tint,
    });
    mesh.vertices.push(egui::epaint::Vertex {
        pos: xform(x1, y0),
        uv: Pos2::new(u1, 0.0),
        color: tint,
    });
    mesh.vertices.push(egui::epaint::Vertex {
        pos: xform(x1, y1),
        uv: Pos2::new(u1, 1.0),
        color: tint,
    });
    mesh.vertices.push(egui::epaint::Vertex {
        pos: xform(x0, y1),
        uv: Pos2::new(u0, 1.0),
        color: tint,
    });
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.add(Shape::mesh(mesh));
}
