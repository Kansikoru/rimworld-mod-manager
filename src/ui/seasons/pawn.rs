//! Pixel-art colonists, trees, butterflies and sweepers (`pixel_art`), and the code-drawn New Year
//! garland. The pictures keep their own colors; everything drawn by code takes `THEME`'s.

use std::f32::consts::TAU;

use eframe::egui::{Align2, Color32, CornerRadius, FontId, Mesh, Painter, Pos2, Rect, Shape, Stroke, Vec2};

use super::noise::{fbm1, WindSample};
use super::pixel_art::{self, paint_sprite, paint_sprite_pivoted, pixel_unit, snap_angle_45, snap_pos};
use super::sprites::{Sprite, SpriteBatch};
use super::{bulb_color, palette};
use crate::ui::theme::{hairline, mix, THEME};

/// What tool / outfit the standing colonist carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PawnOutfit {
    Winter { new_year: bool },
    Autumn,
    Spring,
}

/// Draws a soft layered ground shadow ellipse directly on `p` (underneath feet, blankets, trunks).
fn draw_ground_shadow(p: &Painter, center: Pos2, rx: f32, ry: f32, alpha: f32) {
    for (scale, a) in [(1.0_f32, alpha * 0.35), (0.72, alpha * 0.50), (0.45, alpha * 0.45)] {
        let pts: Vec<Pos2> = (0..12)
            .map(|k| {
                let ang = k as f32 / 12.0 * TAU;
                Pos2::new(center.x + ang.cos() * rx * scale, center.y + ang.sin() * ry * scale)
            })
            .collect();
        p.add(Shape::convex_polygon(
            pts,
            THEME.bg_dark.gamma_multiply(a),
            Stroke::NONE,
        ));
    }
}

/// Draws an articulated `NEAREST` pixel-art colonist standing at `feet`: upright rigid body,
/// independently striding left/right boots, and a shoulder-pivoted hand/tool that genuinely
/// swings to shovel snow, rake leaves, or tilt a watering can (no jelly warping).
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_pawn(
    p: &Painter,
    _sprites: &mut SpriteBatch,
    feet: Pos2,
    s: f32,
    _t: f64,
    _wind: WindSample,
    outfit: PawnOutfit,
    walk_phase: f32,
    facing: f32,
) -> Pos2 {
    let ctx = p.ctx();
    let unit = pixel_unit(ctx);
    let px = pixel_art::sprites(ctx);
    let flip = facing < 0.0;

    let (rig, leg_lx, leg_rx, leg_top_y, tool, pivot_local, pivot_uv, swing_amp, swing_base) = match outfit {
        PawnOutfit::Winter { new_year: true } => (
            &px.pawn_newyear,
            13.5_f32,
            20.5,
            38.0 - 4.0,
            &px.tool_shovel,
            Vec2::new(13.0, 29.0),
            Vec2::new(3.5 / 28.0, 3.0 / 20.0),
            0.30,
            -0.06,
        ),
        PawnOutfit::Winter { new_year: false } => (
            &px.pawn_winter,
            14.5,
            20.5,
            41.0 - 4.0,
            &px.tool_shovel,
            Vec2::new(24.0, 34.0),
            Vec2::new(3.5 / 28.0, 3.0 / 20.0),
            0.28,
            -0.14,
        ),
        PawnOutfit::Autumn => (
            &px.pawn_autumn,
            11.5,
            19.5,
            37.0 - 4.0,
            &px.tool_rake,
            Vec2::new(12.0, 27.5),
            Vec2::new(3.5 / 28.0, 3.0 / 20.0),
            0.34,
            0.04,
        ),
        PawnOutfit::Spring => (
            &px.pawn_spring,
            14.5,
            22.0,
            40.0 - 4.0,
            &px.tool_watering_can,
            Vec2::new(26.5, 30.5),
            Vec2::new(3.5 / 20.0, 3.0 / 12.0),
            0.18,
            0.08,
        ),
    };

    let body_size = rig.body.size_vec2() * unit;
    let base_left = feet.x - body_size.x * 0.5;
    let base_top = feet.y - body_size.y;

    // Grounded soft shadow strictly underneath the colonist's boots.
    draw_ground_shadow(p, feet + Vec2::new(0.0, 1.5), body_size.x * 0.36, 4.0 * unit, 0.48);

    // Crisp walk cycle: legs carry a 4-px hidden hip overlap tucked under the coat hem so even
    // while the planted boot stays on the ground and the body steps up 1 px, no gap ever appears.
    let phase = walk_phase * TAU;
    let stride = phase.sin();
    let bob_px = (stride.abs() * 1.2).round() * unit;
    let step_x = (stride * 2.0).round() * unit;
    let lift_l = (stride.max(0.0) * 1.6).round() * unit;
    let lift_r = ((-stride).max(0.0) * 1.6).round() * unit;

    let x_for = |lx: f32| {
        let local = if flip { body_size.x - lx * unit } else { lx * unit };
        base_left + local
    };

    // Back leg first, then front leg (anchored inside the coat hem, no floating gap).
    let leg_l_sz = rig.leg_l.size_vec2() * unit;
    let leg_l_center = snap_pos(
        ctx,
        Pos2::new(
            x_for(leg_lx) + step_x * facing,
            base_top + leg_top_y * unit + leg_l_sz.y * 0.5 - lift_l,
        ),
    );
    paint_sprite(p, &rig.leg_l, leg_l_center, leg_l_sz, flip, 0.0, Color32::WHITE);

    let leg_r_sz = rig.leg_r.size_vec2() * unit;
    let leg_r_center = snap_pos(
        ctx,
        Pos2::new(
            x_for(leg_rx) - step_x * facing,
            base_top + leg_top_y * unit + leg_r_sz.y * 0.5 - lift_r,
        ),
    );
    paint_sprite(p, &rig.leg_r, leg_r_center, leg_r_sz, flip, 0.0, Color32::WHITE);

    // Solid upright torso & head (no jelly tilt!).
    let body_center = snap_pos(ctx, Pos2::new(feet.x, feet.y - body_size.y * 0.5 - bob_px));
    paint_sprite(p, &rig.body, body_center, body_size, flip, 0.0, Color32::WHITE);

    // Tool locked directly onto the painted hand coordinate (zero floating drift!).
    let swing = (walk_phase * TAU * 1.25).sin();
    let tool_angle = (swing_base + swing * swing_amp) * facing;
    let pivot_world = snap_pos(
        ctx,
        Pos2::new(x_for(pivot_local.x), base_top + pivot_local.y * unit - bob_px),
    );
    let tool_size = tool.size_vec2() * unit;
    paint_sprite_pivoted(
        p,
        tool,
        pivot_world,
        pivot_uv,
        tool_size,
        flip,
        tool_angle,
        Color32::WHITE,
    );

    Pos2::new(feet.x + facing * (s * 0.50), feet.y - bob_px - body_size.y * 0.42)
}

/// Draws a cozy speech bubble above `anchor` with smooth opacity `alpha` (0..1).
pub(super) fn draw_bubble(p: &Painter, anchor: Pos2, text: &str, alpha: f32) {
    let alpha = alpha.clamp(0.0, 1.0);
    if alpha <= 0.02 {
        return;
    }
    let fg = THEME.text_primary.gamma_multiply(alpha);
    let bg = THEME.bg_card.gamma_multiply(alpha);
    let galley = p.layout_no_wrap(text.to_string(), FontId::proportional(11.5), fg);
    let size = galley.size() + Vec2::new(14.0, 8.0);
    let rect = Rect::from_min_size(Pos2::new(anchor.x - size.x * 0.5, anchor.y - size.y - 8.0), size);
    p.rect(
        rect,
        CornerRadius::same(7),
        bg,
        Stroke::new(1.0, hairline().gamma_multiply(alpha)),
        egui::StrokeKind::Inside,
    );
    p.circle_filled(Pos2::new(anchor.x, anchor.y - 4.0), 2.5, bg);
    p.circle_filled(Pos2::new(anchor.x - 1.5, anchor.y - 0.5), 1.5, bg);
    p.galley(rect.min + Vec2::new(7.0, 4.0), galley, fg);
}

/// Draws the embedded `NEAREST` pixel-art sleeping colonist with crisp 1-px discrete breathing
/// and rising floating `z` letters.
pub(super) fn draw_sleeping_pawn(p: &Painter, _sprites: &mut SpriteBatch, center_x: f32, ground: f32, t: f64) {
    let ctx = p.ctx();
    let unit = pixel_unit(ctx);
    let tex = pixel_art::sprites(ctx).pawn_sleeping;
    let size = tex.size_vec2() * unit;
    let tf = (t.rem_euclid(36_000.0)) as f32;

    // Soft ambient shadow strictly underneath the mat.
    draw_ground_shadow(p, Pos2::new(center_x, ground + 1.5), size.x * 0.56, 5.0 * unit, 0.50);

    // Discrete 1-pixel chest rise (no mushy stretching).
    let breath_px = if (tf * 1.45).sin() > 0.25 { unit } else { 0.0 };
    let center = snap_pos(ctx, Pos2::new(center_x, ground - size.y * 0.5 - breath_px));
    paint_sprite(p, &tex, center, size, false, 0.0, Color32::WHITE);

    // Drifting "z" letters rising gently along a curved breeze path above the head.
    let head = Pos2::new(center_x - size.x * 0.28, ground - size.y * 0.85 - breath_px);
    for k in 0..3u32 {
        let q = ((tf * 0.28 + k as f32 / 3.0).rem_euclid(1.0)).clamp(0.0, 1.0);
        let sway = (q * TAU + k as f32).sin() * 5.0;
        let alpha = (q * 4.0).min(1.0) * (1.0 - q);
        p.text(
            head + Vec2::new(10.0 + 26.0 * q + sway, -12.0 - 40.0 * q),
            Align2::CENTER_CENTER,
            "z",
            FontId::proportional(10.0 + 8.5 * q),
            THEME.text_secondary.gamma_multiply(alpha * 0.78),
        );
    }
}

// ---------------------------------------------------------------- tall pixel-art fir tree

/// Draws the embedded `NEAREST` pixel-art evergreen fir tree standing upright at an integer scale
/// (`scale.round().clamp(1.0, 3.0) * pixel_unit`) so it towers above the Workshop hint text without
/// jelly skewing. Keeps twinkling ornament glows and soft snow pillows on its boughs.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_fir_tree(
    p: &Painter,
    sprites: &mut SpriteBatch,
    base: Pos2,
    scale: f32,
    t: f64,
    _wind: WindSample,
    snow_amount: f32,
    new_year: bool,
) {
    let ctx = p.ctx();
    let unit = pixel_unit(ctx);
    let px_sprites = pixel_art::sprites(ctx);
    let tex = if new_year {
        &px_sprites.fir_newyear
    } else {
        &px_sprites.fir_winter
    };
    let int_scale = scale.round().clamp(1.0, 3.0);
    let tree_unit = unit * int_scale;
    let size = tex.size_vec2() * tree_unit;
    let tf = (t.rem_euclid(36_000.0)) as f32;

    // Ground shadow strictly beneath the fir trunk.
    draw_ground_shadow(p, base + Vec2::new(0.0, 1.0), size.x * 0.34, 6.0 * unit, 0.48);

    // Rock-solid upright crisp pixel tree (zero jelly shearing).
    let center = snap_pos(ctx, Pos2::new(base.x, base.y - size.y * 0.5));
    paint_sprite(p, tex, center, size, false, 0.0, Color32::WHITE);

    // Soft snow pillows gently draped across the lower/middle pine boughs.
    if snow_amount > 0.05 {
        let pal = palette::snow_colors();
        let tiers: [(f32, f32); 3] = [(0.24, 0.68), (0.46, 0.48), (0.66, 0.30)];
        for (y_frac, w_frac) in tiers {
            let ty = base.y - size.y * (1.0 - y_frac);
            let tw = size.x * w_frac;
            for j in [-1.0_f32, 0.0, 1.0] {
                let pt = Pos2::new(base.x + j * tw * 0.28, ty + j.abs() * 3.0 * tree_unit);
                let pad_w = tw * 0.34 * (0.7 + 0.3 * snow_amount);
                let pad_h = (2.8 + 2.8 * snow_amount) * tree_unit;
                sprites.quad_gradient(
                    pt,
                    pad_w,
                    pad_h,
                    j * 0.20,
                    Sprite::SoftDot,
                    pal.crest_hi.gamma_multiply(0.50 * snow_amount),
                    pal.body_mid.gamma_multiply(0.38 * snow_amount),
                );
            }
        }
    }

    // Soft twinkling ornament glows + pulsing star topper on the New Year tree.
    if new_year {
        let star = Pos2::new(base.x, base.y - size.y * 0.92);
        let pulse = 0.85 + 0.15 * (tf * 2.2).sin();
        sprites.quad(
            star,
            24.0 * tree_unit * pulse,
            24.0 * tree_unit * pulse,
            0.0,
            Sprite::SoftGlow,
            THEME.accent_amber.gamma_multiply(0.38 * pulse),
        );
        sprites.quad(
            star,
            12.0 * tree_unit * pulse,
            12.0 * tree_unit * pulse,
            0.0,
            Sprite::Sparkle,
            mix(THEME.accent_amber, THEME.text_primary, 0.40).gamma_multiply(0.84 * pulse),
        );
        for (k, (ox, oy)) in [
            (-0.18_f32, 0.26_f32),
            (0.16, 0.38),
            (-0.22, 0.56),
            (0.20, 0.64),
            (-0.10, 0.74),
        ]
        .into_iter()
        .enumerate()
        {
            let glow = (tf * 1.9 + k as f32 * 1.4).sin() * 0.35 + 0.65;
            sprites.quad(
                Pos2::new(base.x + ox * size.x, base.y - oy * size.y),
                10.0 * tree_unit,
                10.0 * tree_unit,
                0.0,
                Sprite::SoftGlow,
                bulb_color(k as u32).gamma_multiply(0.26 * glow),
            );
        }
    }
}

/// Draws the embedded `NEAREST` pixel-art seasonal tree for Spring (blossom cherry), Summer
/// (lush oak), or Autumn (golden maple) standing firmly upright behind the Workshop hint text
/// at an integer scale (`scale.round().clamp(1.0, 3.0) * pixel_unit`).
pub(super) fn draw_seasonal_tree(
    p: &Painter,
    sprites: &mut SpriteBatch,
    base: Pos2,
    scale: f32,
    t: f64,
    season: super::Season,
) {
    let ctx = p.ctx();
    let unit = pixel_unit(ctx);
    let px = pixel_art::sprites(ctx);
    let tex = match season {
        super::Season::Spring => &px.tree_spring,
        super::Season::Summer => &px.tree_summer,
        super::Season::Autumn => &px.tree_autumn,
        super::Season::NewYear | super::Season::Winter => return,
    };
    let int_scale = scale.round().clamp(1.0, 3.0);
    let tree_unit = unit * int_scale;
    let size = tex.size_vec2() * tree_unit;
    let tf = (t.rem_euclid(36_000.0)) as f32;

    // Ground shadow strictly beneath the trunk base.
    draw_ground_shadow(p, base + Vec2::new(0.0, 1.0), size.x * 0.34, 6.0 * unit, 0.44);

    // Rock-solid upright crisp pixel tree (no jelly shearing).
    let center = snap_pos(ctx, Pos2::new(base.x, base.y - size.y * 0.5));
    paint_sprite(p, tex, center, size, false, 0.0, Color32::WHITE);

    // Subtle seasonal atmosphere glows nestled around the canopy.
    match season {
        super::Season::Summer => {
            let ff_col = palette::firefly_color();
            for (k, (ox, oy)) in [(-0.24_f32, 0.56_f32), (0.18, 0.68), (0.04, 0.80)]
                .into_iter()
                .enumerate()
            {
                let blink = ((tf * 1.1 + k as f32 * 2.1).sin() * 0.5 + 0.5).powi(3);
                if blink > 0.08 {
                    let pos = Pos2::new(base.x + ox * size.x, base.y - oy * size.y);
                    sprites.quad(
                        pos,
                        10.0 * tree_unit * (0.7 + 0.5 * blink),
                        10.0 * tree_unit * (0.7 + 0.5 * blink),
                        0.0,
                        Sprite::SoftGlow,
                        ff_col.gamma_multiply(0.30 * blink),
                    );
                }
            }
        }
        super::Season::Spring => {
            for (k, (ox, oy)) in [(-0.20_f32, 0.62_f32), (0.16, 0.72)].into_iter().enumerate() {
                let glow = (tf * 1.2 + k as f32 * 2.6).sin() * 0.25 + 0.75;
                sprites.quad(
                    Pos2::new(base.x + ox * size.x, base.y - oy * size.y),
                    12.0 * tree_unit,
                    12.0 * tree_unit,
                    0.0,
                    Sprite::SoftGlow,
                    THEME.accent_rose.gamma_multiply(0.14 * glow),
                );
            }
        }
        _ => {}
    }
}

/// Paints a softly swaying catenary New Year garland with braided wire, sockets, glowing
/// teardrop bulbs, soft multi-layer bloom, and calm chasing light waves.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_garland(
    p: &Painter,
    sprites: &mut SpriteBatch,
    x0: f32,
    x1: f32,
    top: f32,
    t: f64,
    wind: WindSample,
    span: f32,
    compact: bool,
) {
    let width = x1 - x0;
    if width < 24.0 {
        return;
    }
    let tf = (t.rem_euclid(36_000.0)) as f32;
    let spans = (width / span).ceil().max(1.0);
    let step = width / spans;
    let base_sag = (step * 0.068).clamp(4.5, 9.5);
    let wire_dark = THEME.bg_dark.gamma_multiply(0.75);
    let wire_lit = THEME.text_muted.gamma_multiply(0.55);

    // Wind-driven sway per span (each span sways slightly out of phase).
    let span_sway = |s_idx: f32| -> (f32, f32) {
        let n = fbm1(tf * 0.65 + s_idx * 1.9, 557);
        let dx = (n * 2.2 + wind.base_x * 0.055).clamp(-5.0, 5.0);
        let dy = (n.abs() * 0.8 + wind.gust * 1.2).clamp(0.0, 2.2);
        (dx, dy)
    };

    let wire_pos = |x: f32| -> Pos2 {
        let rel = (x - x0) / step;
        let s_idx = rel.floor();
        let u = rel.fract();
        let catenary = 4.0 * u * (1.0 - u);
        let (sdx, sdy) = span_sway(s_idx);
        Pos2::new(x + sdx * catenary, top + (base_sag + sdy) * catenary)
    };

    // Draw subtle double-stroked braided wire.
    let mut pts = Vec::with_capacity((width / 4.0) as usize + 2);
    let mut x = x0;
    while x <= x1 {
        pts.push(wire_pos(x));
        x += 4.0;
    }
    pts.push(wire_pos(x1));
    p.add(Shape::line(pts.clone(), Stroke::new(1.6, wire_dark)));
    p.add(Shape::line(pts, Stroke::new(0.8, wire_lit)));

    // Subtle tiny evergreen tufts at the span anchor pins.
    let pin_col = mix(THEME.accent_emerald, THEME.bg_surface, 0.45);
    let n_spans = spans as i32;
    for s_i in 1..n_spans {
        let px = x0 + s_i as f32 * step;
        let anchor = Pos2::new(px, top + 0.5);
        for (dx, dy) in [(-4.5, 3.0), (-1.5, 4.0), (1.5, 4.0), (4.5, 3.0)] {
            p.line_segment([anchor, anchor + Vec2::new(dx, dy)], Stroke::new(1.1, pin_col));
        }
    }

    // Chasing warm light wave + gentle individual twinkle.
    let spacing = if compact { 20.0 } else { 24.0 };
    let mut k = 0u32;
    let mut bx = x0 + spacing * 0.5;
    while bx < x1 - 6.0 {
        let attach = wire_pos(bx);
        // Pendulum tilt on each dangling bulb.
        let tilt = (fbm1(tf * 1.1 + k as f32 * 0.7, 569) * 1.6 + wind.base_x * 0.045).clamp(-3.5, 3.5);
        let socket = attach + Vec2::new(tilt * 0.4, 2.2);
        let bulb = attach + Vec2::new(tilt, 5.4);

        // Smooth chasing wave traveling along the garland, modulated by a calm breathing shimmer.
        let chase = ((tf * 1.35 - k as f32 * 0.48).sin() * 0.5 + 0.5).powf(1.6);
        let breathe = (tf * 0.75 + k as f32 * 1.37).sin() * 0.5 + 0.5;
        let lum = (0.38 + 0.42 * chase + 0.20 * breathe).clamp(0.32, 1.0);

        let col = bulb_color(k);
        let core = mix(col, THEME.text_primary, 0.58);

        // Wide atmospheric bloom + tighter luminous halo via our SoftGlow sprite.
        let glow_sz = if compact { 17.0 } else { 21.0 } * (0.85 + 0.28 * lum);
        sprites.quad(
            bulb,
            glow_sz,
            glow_sz,
            0.0,
            Sprite::SoftGlow,
            col.gamma_multiply(0.24 * lum),
        );
        sprites.quad(
            bulb,
            glow_sz * 0.48,
            glow_sz * 0.48,
            0.0,
            Sprite::SoftGlow,
            core.gamma_multiply(0.45 * lum),
        );

        // Tiny wire stem, dark socket cap, and glass bulb with bright filament dot.
        p.line_segment([attach, socket], Stroke::new(1.0, wire_dark));
        p.circle_filled(socket, 1.35, THEME.text_muted.gamma_multiply(0.75));
        p.circle_filled(bulb, 2.4, col.gamma_multiply(0.55 + 0.45 * lum));
        p.circle_filled(
            bulb + Vec2::new(-0.4, -0.5),
            1.05,
            core.gamma_multiply(0.75 + 0.25 * lum),
        );

        bx += spacing;
        k += 1;
    }
}

// ---------------------------------------------------------------- articulated wing-flap butterfly

/// Draws an embedded `NEAREST` pixel-art butterfly (24×17 px) oriented in crisp 45° steps
/// with wing-flap foreshortening and soft lift bob.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_butterfly(
    p: &Painter,
    sprites: &mut SpriteBatch,
    center: Pos2,
    size: f32,
    heading: f32,
    flap: f32,
    primary: Color32,
    _accent: Color32,
    alpha: f32,
) {
    if alpha <= 0.02 {
        return;
    }
    let ctx = p.ctx();
    let unit = pixel_unit(ctx);
    let px_sprites = pixel_art::sprites(ctx);
    let tex = if primary.r() >= primary.b() {
        &px_sprites.butterfly_amber
    } else {
        &px_sprites.butterfly_info
    };

    // Crisp 2-step discrete wing flap (open / half-closed) instead of continuous jelly squash.
    let span = if flap > 0.48 { 1.0 } else { 0.46 };
    let lift = if flap > 0.48 { -unit } else { unit };
    let c = snap_pos(ctx, center + Vec2::new(0.0, lift));

    // Subtle soft glow beneath the butterfly so it stands out delicately on dark cards.
    sprites.quad(
        c,
        size * 2.8,
        size * 2.8,
        0.0,
        Sprite::SoftGlow,
        primary.gamma_multiply(0.14 * alpha),
    );

    let base_size = tex.size_vec2() * unit;
    let draw_size = Vec2::new((base_size.x * span).round(), base_size.y);
    // Sprite faces upward (-Y), heading 0 faces right (+X), quantized to 45° steps.
    let angle = snap_angle_45(heading + std::f32::consts::FRAC_PI_2);
    paint_sprite(p, tex, c, draw_size, false, angle, Color32::WHITE.gamma_multiply(alpha));
}

// ---------------------------------------------------------------- mini bottom-edge sweeper / snowplow

/// Which seasonal utility rover drives along the bottom edge of the window to clear clutter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SweeperKind {
    Snowplow,
    LeafSweeper,
    PetalSweeper,
}

/// Draws the embedded `NEAREST` pixel-art snowplow / street-sweeper truck with a rigid body
/// and two independently spinning pixel tires rotating with `wheel_angle`, plus volumetric
/// headlight beam, exhaust wisps, and pulsing amber roof beacon.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_sweeper(
    p: &Painter,
    sprites: &mut SpriteBatch,
    x: f32,
    ground_y: f32,
    facing: f32,
    wheel_angle: f32,
    t: f64,
    hovered: bool,
    kind: SweeperKind,
) {
    let ctx = p.ctx();
    let unit = pixel_unit(ctx);
    let px = pixel_art::sprites(ctx);
    let (body_tex, wheel_tex, w_rear_x, w_front_x, w_center_y, beacon_dx, beacon_dy, lamp_dx, lamp_dy) = match kind {
        SweeperKind::Snowplow => (
            &px.sweeper_snowplow_body,
            &px.wheel_snowplow,
            10.5_f32,
            34.5,
            27.5,
            0.5,
            -29.5,
            12.0,
            -14.0,
        ),
        SweeperKind::LeafSweeper => (
            &px.sweeper_leaf_body,
            &px.wheel_van,
            10.0,
            34.0,
            25.5,
            4.0,
            -27.5,
            16.0,
            -15.5,
        ),
        SweeperKind::PetalSweeper => (
            &px.sweeper_petal_body,
            &px.wheel_van,
            10.0,
            34.0,
            25.5,
            4.0,
            -27.5,
            16.0,
            -15.5,
        ),
    };
    let size = body_tex.size_vec2() * unit;
    let tf = (t.rem_euclid(36_000.0)) as f32;
    let flip = facing < 0.0;
    // Crisp 0/1-px engine bounce (no rubbery pitch rock!).
    let bounce = if (wheel_angle * 2.0).sin() > 0.35 { -unit } else { 0.0 };
    let base = Pos2::new(x, ground_y - 1.0 + bounce);
    let body_left = base.x - size.x * 0.5;
    let body_top = base.y - size.y;
    let fx = |dx: f32, dy: f32| Pos2::new(base.x + dx * facing * unit, base.y + dy * unit);

    // Soft grounded shadow right under the truck.
    draw_ground_shadow(p, Pos2::new(x, ground_y - 0.5), size.x * 0.42, 3.6 * unit, 0.50);

    // Soft feathered volumetric headlight cone (vertex-alpha fades smoothly to 0).
    let lamp = fx(lamp_dx, lamp_dy);
    let beam_col = mix(THEME.accent_amber, THEME.text_primary, 0.42);
    let beam_clear = Color32::from_rgba_unmultiplied(beam_col.r(), beam_col.g(), beam_col.b(), 0);
    let mut cone = Mesh::default();
    cone.colored_vertex(lamp, beam_col.gamma_multiply(0.24));
    cone.colored_vertex(fx(lamp_dx + 40.0, lamp_dy - 8.5), beam_clear);
    cone.colored_vertex(fx(lamp_dx + 44.0, lamp_dy + 2.0), beam_clear);
    cone.colored_vertex(fx(lamp_dx + 36.0, lamp_dy + 10.5), beam_clear);
    cone.add_triangle(0, 1, 2);
    cone.add_triangle(0, 2, 3);
    p.add(Shape::mesh(cone));
    sprites.quad(
        lamp,
        11.0 * unit,
        11.0 * unit,
        0.0,
        Sprite::SoftGlow,
        beam_col.gamma_multiply(0.38),
    );

    // Tiny gentle exhaust wisps puffing behind the rear tailpipe.
    for k in 0..2u32 {
        let q = (tf * 1.4 + k as f32 * 0.5).fract();
        let puff = fx(-size.x * 0.48 / unit - 10.0 * q, -8.5 - 6.0 * q);
        sprites.quad(
            puff,
            (4.5 + 5.5 * q) * unit,
            (4.5 + 5.5 * q) * unit,
            q * 2.0,
            Sprite::SmokePuff,
            THEME.text_secondary.gamma_multiply((1.0 - q) * 0.20),
        );
    }

    // Two real independently spinning pixel tires mounted inside the clean wheel wells.
    let wheel_size = wheel_tex.size_vec2() * unit;
    let wheel_rot = wheel_angle * facing;
    for wx in [w_rear_x, w_front_x] {
        let local_x = if flip { size.x - wx * unit } else { wx * unit };
        let wc = snap_pos(
            ctx,
            Pos2::new(
                body_left + local_x,
                ground_y - 1.0 - (body_tex.size()[1] as f32 - w_center_y) * unit,
            ),
        );
        paint_sprite(p, wheel_tex, wc, wheel_size, false, wheel_rot, Color32::WHITE);
    }

    // Rigid nearest-neighbor chassis/cab/blade drawn cleanly over the top wheel arches.
    let center = snap_pos(ctx, Pos2::new(base.x, body_top + size.y * 0.5));
    paint_sprite(p, body_tex, center, size, flip, 0.0, Color32::WHITE);

    // Animated bristle shimmer on leaf/petal sweeper front rotary brush.
    if matches!(kind, SweeperKind::LeafSweeper | SweeperKind::PetalSweeper) {
        let brush_x = fx(21.5, -2.5);
        let wobble = (wheel_angle * 4.0).sin() * 1.5 * unit;
        p.line_segment(
            [
                brush_x + Vec2::new(-3.0 * unit, wobble),
                brush_x + Vec2::new(3.0 * unit, -wobble),
            ],
            Stroke::new(1.5 * unit, THEME.text_muted.gamma_multiply(0.55)),
        );
    }

    // Pulsing amber roof signal beacon ("сигнал") — double-blink when hovered.
    let beacon = fx(beacon_dx, beacon_dy);
    let freq = if hovered { 10.5 } else { 4.8 };
    let pulse = ((tf * freq).sin() * 0.5 + 0.5).powf(1.6);
    let beacon_col = THEME.accent_amber;
    let beacon_core = mix(beacon_col, THEME.text_primary, 0.58);
    sprites.quad(
        beacon,
        (16.0 + 9.0 * pulse) * unit,
        (16.0 + 9.0 * pulse) * unit,
        0.0,
        Sprite::SoftGlow,
        beacon_col.gamma_multiply(0.16 + 0.34 * pulse),
    );
    if pulse > 0.48 {
        sprites.quad(
            beacon,
            10.0 * pulse * unit,
            10.0 * pulse * unit,
            0.0,
            Sprite::Sparkle,
            beacon_core.gamma_multiply(0.62 * pulse),
        );
    }
}
