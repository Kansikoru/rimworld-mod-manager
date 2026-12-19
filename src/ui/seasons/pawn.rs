//! Code-drawn RimWorld-inspired colonist figures, layered fir tree, butterflies, and New Year
//! garland. All colors come strictly from `THEME`.

use std::f32::consts::TAU;

use eframe::egui::{Align2, Color32, CornerRadius, FontId, Mesh, Painter, Pos2, Rect, Shape, Stroke, Vec2};

use super::noise::{fbm1, WindSample};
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

/// Draws a larger, shaded RimWorld-inspired colonist standing at `feet` (~42 px tall at `s = 18`).
/// Returns the approximate hand anchor for attaching tools (shovel, rake, watering can).
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_pawn(
    p: &Painter,
    _sprites: &mut SpriteBatch,
    feet: Pos2,
    s: f32,
    t: f64,
    wind: WindSample,
    outfit: PawnOutfit,
    walk_phase: f32,
    facing: f32,
) -> Pos2 {
    let bob = (walk_phase * TAU).sin().abs() * s * 0.10;
    let lean = (walk_phase * TAU).cos() * 0.05 * facing;
    let anchor = feet + Vec2::new(0.0, -bob);

    // Soft grounded shadow strictly underneath the colonist's boots.
    draw_ground_shadow(p, feet + Vec2::new(0.0, 1.5), s * 0.85, s * 0.24, 0.50);

    let coat_base = match outfit {
        PawnOutfit::Winter { .. } => mix(THEME.accent_cyan, THEME.bg_surface, 0.28),
        PawnOutfit::Autumn => mix(THEME.accent_amber, THEME.bg_surface, 0.34),
        PawnOutfit::Spring => mix(THEME.accent_emerald, THEME.bg_surface, 0.32),
    };
    let coat_shade = mix(coat_base, THEME.bg_dark, 0.42);
    let coat_hi = mix(coat_base, THEME.text_primary, 0.22);
    let skin = palette::skin_color();
    let skin_shade = mix(skin, THEME.bg_dark, 0.22);

    // Little boots peeking slightly under the tunic hem (alternating step).
    let step = (walk_phase * TAU).sin() * s * 0.16;
    let boot_col = mix(THEME.text_muted, THEME.bg_dark, 0.55);
    for (side, off) in [(-0.26_f32, step), (0.26, -step)] {
        let foot = Pos2::new(feet.x + side * s + off * 0.5, feet.y - s * 0.08 + off.min(0.0) * 0.25);
        p.circle_filled(foot, s * 0.15, boot_col);
    }

    // Rounded parka / tunic torso with subtle RimWorld-style outline and volume shading.
    let body_h = s * 1.12;
    let body_w = s * 1.18;
    let body_rect = Rect::from_min_size(
        Pos2::new(anchor.x - body_w * 0.5 + lean * s, anchor.y - body_h - s * 0.08),
        Vec2::new(body_w, body_h),
    );
    let outline = THEME.bg_dark.gamma_multiply(0.55);
    p.rect(
        body_rect,
        CornerRadius::same((s * 0.34) as u8),
        coat_shade,
        Stroke::new(1.0, outline),
        egui::StrokeKind::Outside,
    );
    // Lit front half of coat.
    let lit_body = Rect::from_min_size(
        body_rect.min + Vec2::new(s * 0.05, s * 0.04),
        Vec2::new(body_w * 0.76, body_h * 0.90),
    );
    p.rect_filled(lit_body, CornerRadius::same((s * 0.28) as u8), coat_base);
    // Soft shoulder highlight.
    p.circle_filled(
        Pos2::new(body_rect.left() + body_w * 0.36, body_rect.top() + body_h * 0.22),
        s * 0.22,
        coat_hi.gamma_multiply(0.45),
    );
    // Trim band / hem on parka.
    let trim_col = match outfit {
        PawnOutfit::Winter { .. } => palette::snow_colors().crest_lo.gamma_multiply(0.85),
        PawnOutfit::Autumn => mix(THEME.accent_rose, THEME.bg_dark, 0.28),
        PawnOutfit::Spring => mix(THEME.text_primary, THEME.bg_surface, 0.35),
    };
    let hem = Rect::from_min_max(
        Pos2::new(body_rect.left() + 1.5, body_rect.bottom() - s * 0.16),
        Pos2::new(body_rect.right() - 1.5, body_rect.bottom() - 0.5),
    );
    p.rect_filled(hem, CornerRadius::same(2), trim_col);

    // Fluttering scarf in winter and autumn, blown by the shared wind!
    if matches!(outfit, PawnOutfit::Winter { .. } | PawnOutfit::Autumn) {
        let scarf_col = match outfit {
            PawnOutfit::Winter { .. } => THEME.accent_rose,
            PawnOutfit::Autumn => mix(THEME.accent_rose, THEME.accent_amber, 0.35),
            PawnOutfit::Spring => THEME.accent_rose,
        };
        let neck_y = body_rect.top() + s * 0.06;
        p.rect_filled(
            Rect::from_center_size(Pos2::new(anchor.x, neck_y), Vec2::new(body_w * 0.86, s * 0.22)),
            CornerRadius::same(3),
            scarf_col,
        );
        // Trailing scarf tail streaming backward (opposite facing + wind influence).
        let tail_dir = -facing;
        let flutter = fbm1((t.rem_euclid(36_000.0)) as f32 * 3.4 + walk_phase * 2.0, 409) * s * 0.18;
        let wind_push = (wind.base_x * 0.08).clamp(-s * 0.35, s * 0.35);
        let p0 = Pos2::new(anchor.x + tail_dir * body_w * 0.34, neck_y);
        let p1 = Pos2::new(
            p0.x + tail_dir * s * 0.36 + wind_push * 0.5,
            neck_y + s * 0.14 + flutter * 0.6,
        );
        let p2 = Pos2::new(p0.x + tail_dir * s * 0.68 + wind_push, neck_y + s * 0.26 + flutter);
        p.add(Shape::line(vec![p0, p1, p2], Stroke::new(s * 0.17, scarf_col)));
    }

    // Head with soft dark rim, chin shading, blinking eyes, rosy cheeks, and seasonal headwear.
    let head = Pos2::new(anchor.x + lean * s * 1.3, body_rect.top() - s * 0.44);
    let head_r = s * 0.50;
    p.circle_filled(head + Vec2::new(0.0, s * 0.03), head_r + 0.9, outline);
    p.circle_filled(head + Vec2::new(0.0, s * 0.05), head_r, skin_shade);
    p.circle_filled(head, head_r * 0.96, skin);

    // Subtle rosy winter cheeks.
    let cheek = THEME.accent_rose.gamma_multiply(0.32);
    p.circle_filled(
        head + Vec2::new(facing * head_r * 0.46, head_r * 0.18),
        head_r * 0.16,
        cheek,
    );
    p.circle_filled(
        head + Vec2::new(facing * head_r * 0.02, head_r * 0.20),
        head_r * 0.14,
        cheek,
    );

    // Expressive eyes (periodic blink every ~4.5 s).
    let blink_cycle = (t.rem_euclid(4.6)) as f32;
    let eye_col = THEME.bg_dark;
    let ex1 = head.x + facing * head_r * 0.16;
    let ex2 = head.x + facing * head_r * 0.52;
    let ey = head.y - head_r * 0.05;
    if blink_cycle > 4.46 {
        p.line_segment(
            [Pos2::new(ex1 - 1.4, ey), Pos2::new(ex1 + 1.4, ey)],
            Stroke::new(1.2, eye_col),
        );
        p.line_segment(
            [Pos2::new(ex2 - 1.4, ey), Pos2::new(ex2 + 1.4, ey)],
            Stroke::new(1.2, eye_col),
        );
    } else {
        p.circle_filled(Pos2::new(ex1, ey), (s * 0.075).max(1.2), eye_col);
        p.circle_filled(Pos2::new(ex2, ey), (s * 0.075).max(1.2), eye_col);
    }

    // Seasonal hat or hair tuft.
    match outfit {
        PawnOutfit::Winter { new_year: true } => {
            // Festive Santa/winter cap with fur cuff and bouncing pompom.
            let pom_sway = (walk_phase * TAU).sin() * s * 0.10 + (wind.base_x * 0.04).clamp(-3.0, 3.0);
            let tip = head + Vec2::new(-facing * s * 0.72 + pom_sway, -s * 0.74 + bob * 0.4);
            p.add(Shape::convex_polygon(
                vec![
                    head + Vec2::new(-head_r * 1.05, -head_r * 0.30),
                    head + Vec2::new(head_r * 1.05, -head_r * 0.30),
                    head + Vec2::new(head_r * 0.22 * -facing, -head_r * 1.35),
                    tip,
                ],
                THEME.accent_rose,
                Stroke::NONE,
            ));
            // Plush white fur brim.
            let cuff = Rect::from_center_size(
                head + Vec2::new(0.0, -head_r * 0.34),
                Vec2::new(head_r * 2.15, head_r * 0.44),
            );
            p.rect_filled(
                cuff,
                CornerRadius::same((head_r * 0.22) as u8),
                palette::snow_colors().crest_hi,
            );
            p.circle_filled(tip, s * 0.20, palette::snow_colors().crest_hi);
        }
        PawnOutfit::Winter { new_year: false } => {
            // Cozy knitted winter beanie with folded rib cuff and pompom.
            let hat_col = mix(THEME.accent_info, THEME.bg_surface, 0.18);
            let dome = Rect::from_min_max(
                head + Vec2::new(-head_r * 1.02, -head_r * 1.18),
                head + Vec2::new(head_r * 1.02, -head_r * 0.25),
            );
            p.rect_filled(dome, CornerRadius::same((head_r * 0.65) as u8), hat_col);
            let cuff = Rect::from_center_size(
                head + Vec2::new(0.0, -head_r * 0.32),
                Vec2::new(head_r * 2.12, head_r * 0.40),
            );
            p.rect_filled(
                cuff,
                CornerRadius::same((head_r * 0.20) as u8),
                mix(hat_col, THEME.text_primary, 0.25),
            );
            p.circle_filled(
                head + Vec2::new(0.0, -head_r * 1.24),
                s * 0.18,
                palette::snow_colors().crest_hi,
            );
        }
        PawnOutfit::Autumn => {
            // Warm rust/amber wool cap.
            let cap_col = mix(THEME.accent_rose, THEME.accent_amber, 0.55);
            let dome = Rect::from_min_max(
                head + Vec2::new(-head_r * 1.0, -head_r * 1.08),
                head + Vec2::new(head_r * 1.0, -head_r * 0.30),
            );
            p.rect_filled(dome, CornerRadius::same((head_r * 0.55) as u8), cap_col);
            p.line_segment(
                [
                    head + Vec2::new(-head_r * 0.95, -head_r * 0.34),
                    head + Vec2::new(head_r * 1.25 * facing, -head_r * 0.32),
                ],
                Stroke::new(2.6, mix(cap_col, THEME.bg_dark, 0.35)),
            );
        }
        PawnOutfit::Spring => {
            // Light straw gardening hat with ribbon.
            let straw = mix(THEME.accent_amber, THEME.text_primary, 0.42);
            let brim = Rect::from_center_size(
                head + Vec2::new(0.0, -head_r * 0.40),
                Vec2::new(head_r * 2.75, head_r * 0.32),
            );
            p.rect_filled(brim, CornerRadius::same((head_r * 0.16) as u8), straw);
            let crown = Rect::from_min_max(
                head + Vec2::new(-head_r * 0.85, -head_r * 1.05),
                head + Vec2::new(head_r * 0.85, -head_r * 0.40),
            );
            p.rect_filled(crown, CornerRadius::same((head_r * 0.35) as u8), straw);
            p.line_segment(
                [
                    head + Vec2::new(-head_r * 0.85, -head_r * 0.48),
                    head + Vec2::new(head_r * 0.85, -head_r * 0.48),
                ],
                Stroke::new(2.2, THEME.accent_emerald),
            );
        }
    }

    // Mitten / hand anchor at the front side of the torso.
    let hand = Pos2::new(anchor.x + facing * body_w * 0.42, body_rect.center().y + s * 0.04);
    p.circle_filled(hand, s * 0.16, trim_col);
    hand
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

/// Draws a detailed napping colonist on a woven summer blanket with pillow, breathing chest,
/// and rising floating `z` letters.
pub(super) fn draw_sleeping_pawn(p: &Painter, _sprites: &mut SpriteBatch, center_x: f32, ground: f32, t: f64) {
    let tf = (t.rem_euclid(36_000.0)) as f32;
    // Soft ambient shadow strictly underneath the mat.
    draw_ground_shadow(p, Pos2::new(center_x, ground + 1.5), 68.0, 8.5, 0.52);

    // Woven camp blanket with folded stripe trim.
    let mat = Rect::from_center_size(Pos2::new(center_x, ground - 4.0), Vec2::new(124.0, 10.0));
    let mat_col = mix(THEME.accent_cyan, THEME.bg_surface, 0.52);
    let mat_trim = mix(THEME.accent_amber, THEME.bg_surface, 0.38);
    p.rect_filled(mat, CornerRadius::same(4), mat_col);
    p.rect_filled(
        Rect::from_min_size(mat.min + Vec2::new(10.0, 1.5), Vec2::new(8.0, mat.height() - 3.0)),
        CornerRadius::same(1),
        mat_trim.gamma_multiply(0.7),
    );
    p.rect_filled(
        Rect::from_min_size(
            Pos2::new(mat.right() - 18.0, mat.top() + 1.5),
            Vec2::new(8.0, mat.height() - 3.0),
        ),
        CornerRadius::same(1),
        mat_trim.gamma_multiply(0.7),
    );

    // Rolled camp pillow on the left end of the blanket.
    let pillow = Rect::from_center_size(Pos2::new(mat.left() + 19.0, mat.top() - 2.5), Vec2::new(22.0, 9.0));
    p.rect_filled(
        pillow,
        CornerRadius::same(4),
        mix(THEME.text_primary, THEME.bg_surface, 0.42),
    );

    // Gently breathing torso draped in a light evening blanket/shirt.
    let breath = (tf * 1.45).sin() * 0.5 + 0.5;
    let body_top = mat.top() - 11.0 - 2.0 * breath;
    let body = Rect::from_min_max(
        Pos2::new(mat.left() + 29.0, body_top),
        Pos2::new(mat.right() - 14.0, mat.top() + 1.5),
    );
    let shirt = mix(THEME.accent_cyan, THEME.bg_surface, 0.30);
    let shirt_shade = mix(shirt, THEME.bg_dark, 0.35);
    p.rect_filled(body, CornerRadius::same(6), shirt_shade);
    p.rect_filled(
        Rect::from_min_max(
            body.min + Vec2::new(2.0, 0.5),
            Pos2::new(body.right() - 3.0, body.bottom() - 3.0),
        ),
        CornerRadius::same(5),
        shirt,
    );
    // Folded blanket edge across the sleeper's waist.
    let quilt = Rect::from_min_max(
        Pos2::new(mat.left() + 56.0, body_top + 1.0),
        Pos2::new(mat.right() - 11.0, mat.top() + 2.0),
    );
    p.rect_filled(
        quilt,
        CornerRadius::same(5),
        mix(THEME.accent_amber, THEME.bg_surface, 0.45),
    );

    // Head resting peacefully on the pillow.
    let skin = palette::skin_color();
    let head = Pos2::new(mat.left() + 20.0, mat.top() - 7.5);
    p.circle_filled(head + Vec2::new(0.0, 0.8), 8.2, mix(skin, THEME.bg_dark, 0.22));
    p.circle_filled(head, 7.8, skin);
    // Soft hair tuft on back/top of head.
    p.circle_filled(
        head + Vec2::new(-3.2, -3.5),
        4.6,
        mix(THEME.accent_amber, THEME.bg_dark, 0.58),
    );
    // Peaceful closed eye arc & faint rosy cheek.
    p.circle_filled(head + Vec2::new(3.2, 1.4), 1.8, THEME.accent_rose.gamma_multiply(0.32));
    p.line_segment(
        [head + Vec2::new(-1.0, -1.0), head + Vec2::new(3.2, -0.4)],
        Stroke::new(1.3, THEME.bg_dark),
    );

    // Drifting "z" letters rising gently along a curved breeze path.
    for k in 0..3u32 {
        let q = ((tf * 0.28 + k as f32 / 3.0).rem_euclid(1.0)).clamp(0.0, 1.0);
        let sway = (q * TAU + k as f32).sin() * 5.0;
        let alpha = (q * 4.0).min(1.0) * (1.0 - q);
        p.text(
            head + Vec2::new(10.0 + 26.0 * q + sway, -14.0 - 44.0 * q),
            Align2::CENTER_CENTER,
            "z",
            FontId::proportional(10.0 + 8.5 * q),
            THEME.text_secondary.gamma_multiply(alpha * 0.78),
        );
    }
}

// ---------------------------------------------------------------- layered fir tree with snow pillows

/// Draws a multi-tiered evergreen fir tree with shaded drooping boughs, snow pillows on each
/// tier (`snow_amount` 0..1), and optional glowing New Year ornaments and topper star.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_fir_tree(
    p: &Painter,
    sprites: &mut SpriteBatch,
    base: Pos2,
    scale: f32,
    t: f64,
    wind: WindSample,
    snow_amount: f32,
    new_year: bool,
) {
    let tf = (t.rem_euclid(36_000.0)) as f32;
    let sway = (fbm1(tf * 0.45 + 3.1, 613) * 0.6 + wind.base_x * 0.025).clamp(-4.0, 4.0) * scale;

    // Ground shadow strictly beneath the fir trunk.
    draw_ground_shadow(p, base + Vec2::new(0.0, 1.0), 22.0 * scale, 5.5 * scale, 0.48);

    // Textured trunk.
    let trunk_w = 7.0 * scale;
    let trunk_h = 14.0 * scale;
    let trunk_dark = mix(THEME.accent_amber, THEME.bg_dark, 0.72);
    let trunk_lit = mix(THEME.accent_amber, THEME.bg_dark, 0.54);
    p.rect_filled(
        Rect::from_center_size(base + Vec2::new(0.0, -trunk_h * 0.5), Vec2::new(trunk_w, trunk_h)),
        CornerRadius::same(2),
        trunk_dark,
    );
    p.rect_filled(
        Rect::from_center_size(
            base + Vec2::new(-trunk_w * 0.16, -trunk_h * 0.5),
            Vec2::new(trunk_w * 0.42, trunk_h * 0.9),
        ),
        CornerRadius::same(1),
        trunk_lit,
    );

    let bough_dark = mix(THEME.accent_emerald, THEME.bg_dark, 0.68);
    let bough_mid = mix(THEME.accent_emerald, THEME.bg_surface, 0.44);
    let bough_lit = mix(THEME.accent_emerald, THEME.text_primary, 0.08);
    let pal = palette::snow_colors();

    // Four overlapping organic pine tiers from bottom to crown, swaying softly toward the top.
    let tiers: [(f32, f32, f32, f32); 4] = [
        (50.0, 10.0, 26.0, 0.14),
        (42.0, 24.0, 24.0, 0.38),
        (32.0, 38.0, 22.0, 0.68),
        (21.0, 51.0, 21.0, 1.00),
    ];

    for (idx, (w, y_off, h, sway_k)) in tiers.into_iter().enumerate() {
        let w = w * scale;
        let y_bot = base.y - y_off * scale;
        let h = h * scale;
        let sx = sway * sway_k;
        let apex = Pos2::new(base.x + sx, y_bot - h);
        let cx = base.x + sx * 0.52;
        let left_tip = Pos2::new(cx - w * 0.50, y_bot + 2.5 * scale);
        let right_tip = Pos2::new(cx + w * 0.50, y_bot + 2.5 * scale);
        let left_inner = Pos2::new(cx - w * 0.22, y_bot + 1.0 * scale);
        let right_inner = Pos2::new(cx + w * 0.22, y_bot + 1.0 * scale);
        let center_drop = Pos2::new(cx, y_bot + 3.2 * scale);

        // 1. Deep pine shadow under-boughs (3 scalloped drooping fronds instead of a stiff triangle!).
        for (l, m, r) in [
            (left_tip, left_inner + Vec2::new(-w * 0.14, 2.2 * scale), left_inner),
            (left_inner, center_drop + Vec2::new(0.0, 1.4 * scale), right_inner),
            (right_inner, right_inner + Vec2::new(w * 0.14, 2.2 * scale), right_tip),
        ] {
            p.add(Shape::convex_polygon(vec![l, m, r, apex], bough_dark, Stroke::NONE));
        }

        // 2. Main lush mid-green foliage boughs slightly above the dark underside shadow.
        let lift = Vec2::new(0.0, -2.6 * scale);
        for (l, m, r, col) in [
            (
                left_tip + Vec2::new(1.6 * scale, -1.8 * scale),
                left_inner + Vec2::new(-w * 0.12, 0.2 * scale),
                left_inner + lift,
                bough_mid,
            ),
            (left_inner + lift, center_drop + lift, right_inner + lift, bough_mid),
            (
                right_inner + lift,
                right_inner + Vec2::new(w * 0.12, 0.2 * scale),
                right_tip + Vec2::new(-1.6 * scale, -1.8 * scale),
                mix(bough_mid, bough_dark, 0.25),
            ),
        ] {
            p.add(Shape::convex_polygon(vec![l, m, r, apex], col, Stroke::NONE));
        }

        // 3. Soft sunlit highlight on the upper-left pine needles.
        p.add(Shape::convex_polygon(
            vec![
                left_tip + Vec2::new(3.5 * scale, -3.5 * scale),
                Pos2::new(cx - w * 0.06, y_bot - h * 0.16),
                apex,
            ],
            bough_lit.gamma_multiply(0.55),
            Stroke::NONE,
        ));

        // 4. Organic scalloped snow eaves draped over the upper tips and shoulder of each bough
        //    (curved soft snow caps — zero flat geometric trapezoids!).
        if snow_amount > 0.05 {
            let cap = (2.6 + 3.4 * snow_amount) * scale;
            // Delicate continuous scalloped ribbon along both slopes via overlapping feathery snow pads.
            let n_pads = 7usize;
            for j in 0..n_pads {
                let u = j as f32 / (n_pads - 1) as f32;
                let (pt, rot, lit_k) = if u < 0.5 {
                    let k = u * 2.0; // 0 = left tip, 1 = apex
                    let p_slope = left_tip.lerp(apex, 0.10 + 0.86 * k) + Vec2::new(1.5 * scale * (1.0 - k), -scale);
                    (p_slope, -0.52, 0.85 + 0.15 * k)
                } else {
                    let k = (u - 0.5) * 2.0; // 0 = apex, 1 = right tip
                    let p_slope = apex.lerp(right_tip, 0.04 + 0.86 * k) + Vec2::new(-1.5 * scale * k, -0.7 * scale);
                    (p_slope, 0.52, 0.65 - 0.15 * k)
                };
                let pad_w = (w * 0.20).max(5.5) * (0.78 + 0.28 * snow_amount);
                let pad_h = cap * (0.95 + 0.35 * (1.0 - (u - 0.5).abs() * 1.4));
                let top_c = mix(pal.crest_lo, pal.crest_hi, lit_k);
                let bot_c = pal.body_mid;
                sprites.quad_gradient(
                    pt,
                    pad_w,
                    pad_h,
                    rot,
                    Sprite::SoftDot,
                    top_c.gamma_multiply(0.95),
                    bot_c.gamma_multiply(0.82),
                );
            }
        }

        // Glowing New Year baubles tucked onto the boughs.
        if new_year && idx < 3 {
            let offsets = [-0.28_f32, 0.04, 0.28];
            for (j, &ox) in offsets.iter().enumerate() {
                if idx == 2 && j == 1 {
                    continue;
                }
                let orb = Pos2::new(base.x + sx * 0.5 + ox * w, y_bot - h * (0.24 + 0.08 * (j % 2) as f32));
                let k = (idx * 3 + j) as u32;
                let glow = (tf * 1.8 + k as f32 * 1.1).sin() * 0.3 + 0.7;
                let col = bulb_color(k);
                sprites.quad(
                    orb,
                    14.0 * scale,
                    14.0 * scale,
                    0.0,
                    Sprite::SoftGlow,
                    col.gamma_multiply(0.36 * glow),
                );
                p.circle_filled(orb, 2.5 * scale, col.gamma_multiply(0.75 + 0.25 * glow));
                p.circle_filled(
                    orb + Vec2::new(-0.7 * scale, -0.7 * scale),
                    0.9 * scale,
                    THEME.text_primary.gamma_multiply(0.85),
                );
            }
        }
    }

    // Luminous star on top of the New Year fir tree.
    if new_year {
        let star = Pos2::new(base.x + sway, base.y - 72.0 * scale);
        let pulse = 0.85 + 0.15 * (tf * 2.2).sin();
        sprites.quad(
            star,
            24.0 * scale * pulse,
            24.0 * scale * pulse,
            0.0,
            Sprite::SoftGlow,
            THEME.accent_amber.gamma_multiply(0.42 * pulse),
        );
        sprites.quad(
            star,
            15.0 * scale * pulse,
            15.0 * scale * pulse,
            0.0,
            Sprite::Sparkle,
            mix(THEME.accent_amber, THEME.text_primary, 0.40),
        );
    }
}

// ---------------------------------------------------------------- luminous swaying New Year garland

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

/// Draws a graceful butterfly oriented along `heading` with realistic wing-flap foreshortening,
/// forewing/hindwing layering, vein accents, and soft lift bob.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_butterfly(
    p: &Painter,
    sprites: &mut SpriteBatch,
    center: Pos2,
    size: f32,
    heading: f32,
    flap: f32,
    primary: Color32,
    accent: Color32,
    alpha: f32,
) {
    if alpha <= 0.02 {
        return;
    }
    // Flap in 0..1 drives wing foreshortening smoothly (never collapses into an invisible sliver).
    let span = 0.28 + 0.72 * flap;
    let lift = (0.5 - flap) * size * 0.22;
    let c = center + Vec2::new(0.0, lift);
    let (s, co) = heading.sin_cos();
    let xform = |lx: f32, ly: f32| Pos2::new(c.x + lx * co - ly * s, c.y + lx * s + ly * co);

    // Subtle soft glow beneath the butterfly so it stands out delicately on dark cards.
    sprites.quad(
        c,
        size * 2.8,
        size * 2.8,
        0.0,
        Sprite::SoftGlow,
        primary.gamma_multiply(0.14 * alpha),
    );

    let fore_col = primary.gamma_multiply(alpha);
    let hind_col = mix(primary, accent, 0.38).gamma_multiply(alpha * 0.90);
    let tip_col = mix(accent, THEME.text_primary, 0.35).gamma_multiply(alpha * 0.85);

    // Local coordinates: +x is flight direction (head), ±y are left/right wings.
    for side in [-1.0_f32, 1.0] {
        let wy = side * size * span;
        // Forewing (swept gracefully forward and rounded).
        p.add(Shape::convex_polygon(
            vec![
                xform(size * 0.15, 0.0),
                xform(size * 0.85, wy * 0.82),
                xform(size * 0.45, wy * 1.18),
                xform(-size * 0.15, wy * 0.92),
                xform(-size * 0.10, 0.0),
            ],
            fore_col,
            Stroke::NONE,
        ));
        // Wingtip highlight mark on forewing.
        p.circle_filled(xform(size * 0.46, wy * 0.82), size * 0.18 * span.sqrt(), tip_col);

        // Hindwing (rounded scalloped lower wing).
        p.add(Shape::convex_polygon(
            vec![
                xform(-size * 0.05, 0.0),
                xform(-size * 0.12, wy * 0.82),
                xform(-size * 0.65, wy * 0.78),
                xform(-size * 0.82, wy * 0.34),
                xform(-size * 0.48, 0.0),
            ],
            hind_col,
            Stroke::NONE,
        ));
    }

    // Slender thorax + antennae.
    let body_col = THEME.bg_dark.gamma_multiply(alpha.min(0.9));
    p.line_segment(
        [xform(-size * 0.52, 0.0), xform(size * 0.42, 0.0)],
        Stroke::new((size * 0.18).max(1.2), body_col),
    );
    let head = xform(size * 0.42, 0.0);
    p.line_segment(
        [head, xform(size * 0.78, size * 0.24)],
        Stroke::new(0.8, THEME.text_muted.gamma_multiply(alpha * 0.7)),
    );
    p.line_segment(
        [head, xform(size * 0.78, -size * 0.24)],
        Stroke::new(0.8, THEME.text_muted.gamma_multiply(alpha * 0.7)),
    );
}

// ---------------------------------------------------------------- mini bottom-edge sweeper / snowplow

/// Which seasonal utility rover drives along the bottom edge of the window to clear clutter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SweeperKind {
    Snowplow,
    LeafSweeper,
    PetalSweeper,
}

/// Draws a refined compact snowplow / street-sweeper rover (`~44×20 px`) driving at `x` along
/// `ground_y` in direction `facing` (`+1.0` right, `-1.0` left), with sloped cab, feathered
/// volumetric headlight beam, spinning wheels, front plow or rotary brush, subtle exhaust wisps,
/// and a pulsing amber roof warning beacon ("сигнал").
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
    let tf = (t.rem_euclid(36_000.0)) as f32;
    let bounce = (wheel_angle * 2.0).sin() * 0.6;
    let base = Pos2::new(x, ground_y - 1.0 + bounce);
    let fx = |dx: f32, dy: f32| Pos2::new(base.x + dx * facing, base.y + dy);

    // Soft grounded shadow right under the rover.
    draw_ground_shadow(p, Pos2::new(x, ground_y - 0.5), 22.0, 3.6, 0.50);

    let (body_col, accent_col) = match kind {
        SweeperKind::Snowplow => (
            mix(THEME.accent_amber, THEME.bg_surface, 0.18),
            mix(THEME.accent_rose, THEME.accent_amber, 0.35),
        ),
        SweeperKind::LeafSweeper => (
            mix(THEME.accent_amber, THEME.accent_rose, 0.30),
            mix(THEME.accent_emerald, THEME.bg_surface, 0.25),
        ),
        SweeperKind::PetalSweeper => (
            mix(THEME.accent_emerald, THEME.bg_surface, 0.22),
            mix(THEME.accent_cyan, THEME.text_primary, 0.25),
        ),
    };
    let body_shade = mix(body_col, THEME.bg_dark, 0.40);
    let body_hi = mix(body_col, THEME.text_primary, 0.22);
    let metal = mix(THEME.text_secondary, THEME.accent_info, 0.22);
    let glass = mix(THEME.accent_info, THEME.bg_dark, 0.44);
    let tire_col = mix(THEME.bg_dark, THEME.text_muted, 0.20);
    let hub_col = THEME.text_secondary.gamma_multiply(0.85);

    // Soft feathered volumetric headlight cone (vertex-alpha fades smoothly to 0, zero hard edges!).
    let lamp = fx(14.0, -8.5);
    let beam_col = mix(THEME.accent_amber, THEME.text_primary, 0.42);
    let beam_clear = Color32::from_rgba_unmultiplied(beam_col.r(), beam_col.g(), beam_col.b(), 0);
    let mut cone = Mesh::default();
    cone.colored_vertex(lamp, beam_col.gamma_multiply(0.24));
    cone.colored_vertex(fx(52.0, -16.0), beam_clear);
    cone.colored_vertex(fx(56.0, -6.5), beam_clear);
    cone.colored_vertex(fx(48.0, 0.0), beam_clear);
    cone.add_triangle(0, 1, 2);
    cone.add_triangle(0, 2, 3);
    p.add(Shape::mesh(cone));
    sprites.quad(lamp, 11.0, 11.0, 0.0, Sprite::SoftGlow, beam_col.gamma_multiply(0.42));

    // Tiny gentle exhaust wisps puffing behind the rear tailpipe.
    for k in 0..2u32 {
        let q = (tf * 1.4 + k as f32 * 0.5).fract();
        let puff = fx(-17.0 - 11.0 * q, -9.5 - 5.5 * q);
        sprites.quad(
            puff,
            4.5 + 5.5 * q,
            4.5 + 5.5 * q,
            q * 2.0,
            Sprite::SmokePuff,
            THEME.text_secondary.gamma_multiply((1.0 - q) * 0.20),
        );
    }

    // Lower chassis skirt + dark wheel wells.
    p.rect_filled(
        Rect::from_two_pos(fx(-15.5, -8.5), fx(14.5, -4.0)),
        CornerRadius::same(2),
        body_shade,
    );

    // Rear utility hopper with sloped back edge & stripe accent.
    p.add(Shape::convex_polygon(
        vec![fx(-15.5, -8.0), fx(-14.5, -14.2), fx(-2.0, -14.2), fx(-2.0, -8.0)],
        body_col,
        Stroke::NONE,
    ));
    p.rect_filled(
        Rect::from_two_pos(fx(-14.0, -11.5), fx(-3.2, -9.8)),
        CornerRadius::same(1),
        accent_col.gamma_multiply(0.82),
    );

    // Aerodynamic sloped cab + rounded nose hood (no stacked boxy rectangles!).
    p.add(Shape::convex_polygon(
        vec![
            fx(-2.5, -8.0),
            fx(-2.5, -18.0),
            fx(6.5, -18.0),
            fx(10.8, -12.0),
            fx(14.8, -11.2),
            fx(14.8, -7.8),
        ],
        body_col,
        Stroke::NONE,
    ));
    // Subtle roof highlight edge.
    p.line_segment(
        [fx(-2.0, -17.6), fx(6.2, -17.6)],
        Stroke::new(1.1, body_hi.gamma_multiply(0.7)),
    );
    // Sloped tinted windshield + crisp sky reflection.
    p.add(Shape::convex_polygon(
        vec![fx(2.2, -16.8), fx(6.0, -16.8), fx(9.6, -11.8), fx(2.2, -11.8)],
        glass,
        Stroke::NONE,
    ));
    p.line_segment(
        [fx(3.8, -16.0), fx(5.8, -12.4)],
        Stroke::new(1.1, THEME.text_primary.gamma_multiply(0.45)),
    );
    // Warm headlight dot & red rear taillight.
    p.circle_filled(lamp, 1.6, THEME.text_primary);
    p.circle_filled(fx(-15.2, -9.5), 1.3, THEME.accent_rose.gamma_multiply(0.9));

    // Pulsing amber roof signal beacon ("сигнал"!) — friendly double-blink when hovered!
    let beacon = fx(2.2, -19.6);
    let freq = if hovered { 10.5 } else { 4.8 };
    let pulse = ((tf * freq).sin() * 0.5 + 0.5).powf(1.6);
    let beacon_col = THEME.accent_amber;
    let beacon_core = mix(beacon_col, THEME.text_primary, 0.58);
    p.rect_filled(
        Rect::from_center_size(fx(2.2, -18.3), Vec2::new(3.8, 1.5)),
        CornerRadius::same(1),
        tire_col,
    );
    p.circle_filled(beacon, 2.0, beacon_col.gamma_multiply(0.55 + 0.45 * pulse));
    p.circle_filled(beacon, 1.0, beacon_core.gamma_multiply(0.7 + 0.3 * pulse));
    sprites.quad(
        beacon,
        16.0 + 9.0 * pulse,
        16.0 + 9.0 * pulse,
        0.0,
        Sprite::SoftGlow,
        beacon_col.gamma_multiply(0.16 + 0.34 * pulse),
    );
    if pulse > 0.48 {
        sprites.quad(
            beacon,
            10.0 * pulse,
            10.0 * pulse,
            0.0,
            Sprite::Sparkle,
            beacon_core.gamma_multiply(0.62 * pulse),
        );
    }

    // Front clearing attachment: curved snowplow blade OR spinning rotary brush.
    match kind {
        SweeperKind::Snowplow => {
            p.line_segment([fx(13.0, -6.0), fx(19.5, -5.0)], Stroke::new(2.0, metal));
            p.add(Shape::convex_polygon(
                vec![
                    fx(17.8, -12.2),
                    fx(22.8, -11.0),
                    fx(24.2, -2.2),
                    fx(19.5, -1.4),
                    fx(17.4, -6.8),
                ],
                metal,
                Stroke::NONE,
            ));
            p.line_segment(
                [fx(18.2, -11.8), fx(22.5, -10.5)],
                Stroke::new(1.2, THEME.text_primary.gamma_multiply(0.75)),
            );
            p.line_segment([fx(19.5, -1.4), fx(24.4, -2.0)], Stroke::new(1.6, accent_col));
        }
        SweeperKind::LeafSweeper | SweeperKind::PetalSweeper => {
            let brush_c = fx(19.8, -4.8);
            p.line_segment([fx(13.0, -6.8), brush_c], Stroke::new(1.8, metal));
            p.circle_filled(brush_c, 4.8, accent_col.gamma_multiply(0.42));
            let bristle_col = mix(accent_col, THEME.text_primary, 0.32);
            for k in 0..6u32 {
                let a = wheel_angle * 2.2 * facing + k as f32 / 6.0 * TAU;
                let dir = Vec2::angled(a) * 5.2;
                p.line_segment([brush_c - dir, brush_c + dir], Stroke::new(1.2, bristle_col));
            }
            p.circle_filled(brush_c, 1.8, metal);
        }
    }

    // Two rugged spinning tires with wheel arches & hubcaps.
    for wx in [-9.5_f32, 8.5] {
        let wc = Pos2::new(base.x + wx * facing, ground_y - 4.4);
        p.circle_filled(wc, 5.2, THEME.bg_dark.gamma_multiply(0.65));
        p.circle_filled(wc, 4.4, tire_col);
        p.circle_filled(wc, 2.2, hub_col);
        let spoke = Vec2::angled(wheel_angle * facing) * 2.0;
        p.line_segment([wc - spoke, wc + spoke], Stroke::new(1.0, tire_col));
    }
}
