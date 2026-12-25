//! The choice of any RGB color: a swatch that opens a square of shades, a bar of hues and three
//! numbers. egui has a picker of its own, but its width follows the digits of the numbers, so
//! its frame jumps while a color is dragged, and its handle reaches over the edges.

use super::theme::THEME;
use eframe::egui::ecolor::{hsv_from_rgb, rgb_from_hsv};
use eframe::egui::{
    self, lerp, pos2, remap_clamp, vec2, Color32, ColorImage, CornerRadius, Id, Pos2, Rect, Sense, Stroke, Ui, Vec2,
};
use std::sync::Arc;

/// How far a handle reaches from its center. It keeps this far from the edges, so it never
/// covers what is next to the square or the bar.
const HANDLE: f32 = 9.0;
/// Space between the parts of the picker.
const GAP: f32 = 8.0;
const ROUND: CornerRadius = CornerRadius::same(6);

/// The name next to a swatch.
fn label(ui: &Ui, name: &str) -> Arc<egui::Galley> {
    let font = egui::TextStyle::Body.resolve(ui.style());
    ui.painter().layout_no_wrap(name.to_string(), font, THEME.text_primary)
}

/// The place `color_choice` takes with this name.
pub fn choice_size(ui: &Ui, name: &str) -> Vec2 {
    let text = label(ui, name).size();
    vec2(24.0 + 6.0 + text.x, text.y.max(24.0))
}

/// A color as a round swatch with its name; a click opens the picker. `selected` puts the ring
/// of a chosen color around the swatch.
pub fn color_choice(ui: &mut Ui, name: &str, rgb: &mut [u8; 3], selected: bool) -> egui::Response {
    let size = choice_size(ui, name);
    let name = label(ui, name);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let dot = pos2(rect.left() + 12.0, rect.center().y);
    let [r, g, b] = *rgb;
    ui.painter()
        .circle_filled(dot, if resp.hovered() { 10.0 } else { 9.0 }, Color32::from_rgb(r, g, b));
    // An edge, or a color close to the card's would not be seen.
    let ring = match selected {
        true => Stroke::new(1.5, THEME.text_primary),
        false => Stroke::new(1.0, THEME.border_strong),
    };
    ui.painter().circle_stroke(dot, 11.0, ring);
    let text = pos2(rect.left() + 30.0, rect.center().y - name.size().y / 2.0);
    ui.painter().galley(text, name, THEME.text_primary);
    egui::Popup::from_toggle_button_response(&resp)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| picker(ui, rgb));
    resp
}

/// The open picker. Its size depends on the text size, never on the color.
fn picker(ui: &mut Ui, rgb: &mut [u8; 3]) {
    ui.spacing_mut().item_spacing = Vec2::splat(GAP);
    let font = ui.style().drag_value_text_style.resolve(ui.style());
    let digits = ui.painter().layout_no_wrap("G 000".to_string(), font, Color32::WHITE);
    let field = digits.size() + 2.0 * ui.spacing().button_padding + vec2(8.0, 0.0);
    let field = field.max(vec2(68.0, ui.spacing().interact_size.y.max(26.0)));
    let width = 3.0 * field.x + 2.0 * GAP;

    // Kept with the color they gave: black and greys have no hue of their own, and without this
    // the handles would jump away on a color's way through them.
    let id = ui.scope_id().with("hsv");
    let kept: Option<([u8; 3], [f32; 3])> = ui.data(|d| d.get_temp(id));
    let mut hsv = match kept {
        Some((of, hsv)) if of == *rgb => hsv,
        _ => hsv_of(*rgb, [0.0; 3]),
    };

    // The square: more color to the right, more light to the top.
    let (square, drag) = ui.allocate_exact_size(vec2(width, 150.0), Sense::click_and_drag());
    let inner = square.shrink(HANDLE);
    if let Some(p) = drag.interact_pointer_pos() {
        hsv[1] = remap_clamp(p.x, inner.left()..=inner.right(), 0.0..=1.0);
        hsv[2] = remap_clamp(p.y, inner.bottom()..=inner.top(), 0.0..=1.0);
        *rgb = rgb_of(hsv);
    }
    // The bar of hues.
    let (bar, drag) = ui.allocate_exact_size(vec2(width, 2.0 * HANDLE), Sense::click_and_drag());
    if let Some(p) = drag.interact_pointer_pos() {
        hsv[0] = remap_clamp(p.x, inner.left()..=inner.right(), 0.0..=1.0);
        *rgb = rgb_of(hsv);
    }

    let hue = |h: f32| color(rgb_of([h, 1.0, 1.0]));
    let corners = vec![Color32::WHITE, hue(hsv[0]), Color32::BLACK, Color32::BLACK];
    let shades = ColorImage::new([2, 2], corners);
    gradient(ui, id.with("square"), square, ROUND, HANDLE, shades);
    let hues = ColorImage::new([7, 1], (0..7).map(|i| hue(i as f32 / 6.0)).collect());
    gradient(ui, id.with("bar"), bar, ROUND, HANDLE, hues);
    for rect in [square, bar] {
        let edge = Stroke::new(1.0, THEME.border_strong);
        ui.painter().rect_stroke(rect, ROUND, edge, egui::StrokeKind::Inside);
    }
    let [square_at, bar_at] = handles(square, bar, hsv);
    handle(ui, square_at, color(*rgb));
    handle(ui, bar_at, hue(hsv[0]));

    ui.horizontal(|ui| {
        let before = *rgb;
        for (value, name) in rgb.iter_mut().zip(["R ", "G ", "B "]) {
            ui.add_sized(field, egui::DragValue::new(value).speed(0.5).prefix(name));
        }
        if *rgb != before {
            hsv = hsv_of(*rgb, hsv);
        }
    });
    ui.data_mut(|d| d.insert_temp(id, (*rgb, hsv)));
}

fn color([r, g, b]: [u8; 3]) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// Hue, saturation and value, 0 to 1. What a color doesn't have (the hue of a grey, the
/// saturation of black) stays as it was.
fn hsv_of(rgb: [u8; 3], before: [f32; 3]) -> [f32; 3] {
    let (h, s, v) = hsv_from_rgb(rgb.map(|c| f32::from(c) / 255.0));
    [
        if s == 0.0 { before[0] } else { h },
        if v == 0.0 { before[1] } else { s },
        v,
    ]
}

fn rgb_of([h, s, v]: [f32; 3]) -> [u8; 3] {
    rgb_from_hsv((h, s, v)).map(|c| (c * 255.0).round() as u8)
}

/// Where the handles of the square and of the bar stand.
fn handles(square: Rect, bar: Rect, [h, s, v]: [f32; 3]) -> [Pos2; 2] {
    let inner = square.shrink(HANDLE);
    let across = |at| lerp(inner.left()..=inner.right(), at);
    [
        pos2(across(s), lerp(inner.bottom()..=inner.top(), v)),
        pos2(across(h), bar.center().y),
    ]
}

/// A ring filled with the color, seen on light and on dark; `HANDLE` is its outer edge.
fn handle(ui: &Ui, center: Pos2, fill: Color32) {
    let p = ui.painter();
    p.circle(center, HANDLE - 2.0, fill, Stroke::new(2.0, Color32::WHITE));
    p.circle_stroke(center, HANDLE - 0.5, Stroke::new(1.0, Color32::from_black_alpha(140)));
}

/// A few pixels stretched smoothly over `rect`. The outer ones lie `inset` away from its edges
/// (where a handle stands at the ends), and from there their colors go on to the edges.
pub fn gradient(ui: &Ui, id: Id, rect: Rect, round: CornerRadius, inset: f32, image: ColorImage) {
    let along = |pixels: usize, length: f32| {
        if pixels == 1 {
            return (0.5, 0.5);
        }
        let n = pixels as f32;
        let per_point = (n - 1.0) / n / (length - 2.0 * inset);
        let start = 0.5 / n - inset * per_point;
        (start, start + length * per_point)
    };
    let (left, right) = along(image.width(), rect.width());
    let (top, bottom) = along(image.height(), rect.height());
    let uv = Rect::from_min_max(pos2(left, top), pos2(right, bottom));
    let texture = ui
        .ctx()
        .load_texture_cached("gradient", id, image, egui::TextureOptions::LINEAR);
    let shape = egui::epaint::RectShape::filled(rect, round, Color32::WHITE);
    ui.painter().add(shape.with_texture(texture.id(), uv));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs a few frames of the picker with these events in the first one; the place it took.
    fn show(ctx: &egui::Context, rgb: &mut [u8; 3], events: Vec<egui::Event>) -> Rect {
        let mut place = Rect::NOTHING;
        let mut events = Some(events);
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 600.0))),
                events: events.take().unwrap_or_default(),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                place = ui.scope(|ui| picker(ui, rgb)).response.rect;
            });
            output.textures_delta.clear();
        }
        place
    }

    #[test]
    fn the_frame_keeps_its_size_for_every_color() {
        for scale in [0.9, 1.0, 1.5] {
            let ctx = egui::Context::default();
            ctx.all_styles_mut(|s| {
                for font in s.text_styles.values_mut() {
                    font.size *= scale;
                }
            });
            let place = show(&ctx, &mut [0, 0, 0], Vec::new());
            for mut rgb in [[1, 1, 1], [46, 204, 64], [111, 11, 1], [200, 200, 200], [255; 3]] {
                assert_eq!(show(&ctx, &mut rgb, Vec::new()), place, "{rgb:?} at {scale}");
            }
        }
    }

    #[test]
    fn every_color_can_be_kept() {
        let steps = || (0..=255u8).step_by(5);
        for (r, g, b) in steps().flat_map(|r| steps().flat_map(move |g| steps().map(move |b| (r, g, b)))) {
            assert_eq!(rgb_of(hsv_of([r, g, b], [0.0; 3])), [r, g, b]);
        }
    }

    #[test]
    fn black_and_greys_keep_the_hue() {
        let blue = hsv_of([20, 40, 200], [0.0; 3]);
        assert_eq!(hsv_of([0, 0, 0], blue)[..2], blue[..2]);
        assert_eq!(hsv_of([90, 90, 90], blue)[0], blue[0]);
    }

    #[test]
    fn a_drag_past_the_edges_gives_the_last_colors() {
        let ctx = egui::Context::default();
        let blue = [20, 40, 200];
        let mut rgb = blue;
        let at = show(&ctx, &mut rgb, Vec::new()).min + vec2(60.0, 60.0);
        let press = egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        };
        show(&ctx, &mut rgb, vec![egui::Event::PointerMoved(at), press]);
        show(&ctx, &mut rgb, vec![egui::Event::PointerMoved(pos2(-50.0, -50.0))]);
        assert_eq!(rgb, [255; 3]);
        // And back to the right: the way through white didn't lose the hue.
        show(&ctx, &mut rgb, vec![egui::Event::PointerMoved(pos2(900.0, -50.0))]);
        assert_eq!(rgb, rgb_of([hsv_of(blue, [0.0; 3])[0], 1.0, 1.0]));
    }

    #[test]
    fn the_handles_stay_inside() {
        let square = Rect::from_min_size(pos2(10.0, 20.0), vec2(220.0, 150.0));
        let bar = Rect::from_min_size(pos2(10.0, 178.0), vec2(220.0, 2.0 * HANDLE));
        for hsv in [[0.0, 0.0, 0.0], [1.0, 1.0, 1.0], [0.0, 0.0, 1.0], [1.0, 1.0, 0.0]] {
            let [a, b] = handles(square, bar, hsv);
            let around = |at| Rect::from_center_size(at, Vec2::splat(2.0 * HANDLE));
            assert!(square.contains_rect(around(a)), "{hsv:?}");
            assert!(bar.contains_rect(around(b)), "{hsv:?}");
        }
    }
}
