use eframe::egui::{self, Color32, CornerRadius, ImageSource, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2};

use super::icons::*;
use super::theme::{hairline, mix, tint, THEME};

/// Opens a folder in Explorer or a link in the default browser. One way for the
/// whole app; doesn't wait for the program it starts.
pub fn open_external(target: impl AsRef<std::ffi::OsStr>) {
    let _ = open::that_detached(target);
}

fn workshop_request_id() -> egui::Id {
    egui::Id::unique("open_workshop_item")
}

/// Asks to show a Workshop mod in the program's own Workshop tab, not in the browser. Kept
/// in egui's memory, so any view can ask while it is reading the app's lists; the app opens
/// it on the next frame (`App::open_workshop_items`).
pub fn open_in_workshop_tab(ctx: &egui::Context, item_id: &str) {
    open_many_in_workshop_tab(ctx, vec![item_id.to_string()]);
}

/// Several mods at once: the tab shows just them, the first one picked.
pub fn open_many_in_workshop_tab(ctx: &egui::Context, item_ids: Vec<String>) {
    if item_ids.is_empty() {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(workshop_request_id(), item_ids));
    ctx.request_repaint();
}

pub fn take_workshop_request(ctx: &egui::Context) -> Option<Vec<String>> {
    ctx.data_mut(|d| d.remove_temp::<Vec<String>>(workshop_request_id()))
}

fn changelog_request_id() -> egui::Id {
    egui::Id::unique("open_changelog")
}

/// Asks for the "What changed" window of a Workshop mod, the same way as
/// `open_in_workshop_tab` (`App::open_changelog` runs on the next frame).
pub fn open_changelog_window(ctx: &egui::Context, item_id: &str) {
    ctx.data_mut(|d| d.insert_temp(changelog_request_id(), item_id.to_string()));
    ctx.request_repaint();
}

pub fn take_changelog_request(ctx: &egui::Context) -> Option<String> {
    ctx.data_mut(|d| d.remove_temp::<String>(changelog_request_id()))
}

/// Unix time as a local date and time: "26.10.2026 14:32" (Russian) or "2026-10-26 14:32".
pub fn local_date_time(unix_secs: u64) -> String {
    let Some(utc) = chrono::DateTime::from_timestamp(unix_secs as i64, 0) else {
        return String::new();
    };
    let format = crate::i18n::tr!("%d.%m.%Y %H:%M", "%Y-%m-%d %H:%M", "%Y-%m-%d %H:%M");
    utc.with_timezone(&chrono::Local).format(format).to_string()
}

/// Unix time as a local date: "26.10.2026" (Russian) or "2026-10-26".
pub fn local_date(unix_secs: u64) -> String {
    let Some(utc) = chrono::DateTime::from_timestamp(unix_secs as i64, 0) else {
        return String::new();
    };
    let format = crate::i18n::tr!("%d.%m.%Y", "%Y-%m-%d", "%Y-%m-%d");
    utc.with_timezone(&chrono::Local).format(format).to_string()
}

/// Snaps a coordinate to whole physical pixels: thin icon lines stay sharp.
fn snap(ui: &Ui, v: f32) -> f32 {
    let ppp = ui.ctx().pixels_per_point();
    (v * ppp).round() / ppp
}

/// Paints an SVG icon 1:1 on whole pixels, tinted.
fn paint_icon(ui: &Ui, icon: ImageSource<'static>, center: Pos2, size: f32, tint_color: Color32) {
    let rect = Rect::from_min_size(
        Pos2::new(snap(ui, center.x - size / 2.0), snap(ui, center.y - size / 2.0)),
        Vec2::splat(size),
    );
    egui::Image::new(icon)
        .texture_options(egui::TextureOptions::NEAREST)
        .tint(tint_color)
        .paint_at(ui, rect);
}

// ---------------------------------------------------------------- badges

const BADGE_PAD: Vec2 = Vec2::new(6.0, 4.0);
const BADGE_ICON: f32 = 14.0;

/// Small pill with text (category, version, status). `bg` is usually `tint(fg)`.
pub fn badge(ui: &mut Ui, text: &str, bg: Color32, fg: Color32) -> Response {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), egui::FontId::proportional(12.0), fg);
    let (rect, response) = ui.allocate_exact_size(galley.size() + BADGE_PAD * 2.0, Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter()
            .rect(rect, CornerRadius::same(6), bg, Stroke::NONE, egui::StrokeKind::Middle);
        ui.painter().galley(rect.min + BADGE_PAD, galley, fg);
    }
    response
}

/// Badge: `color` text on the same color at 18%.
pub fn tag(ui: &mut Ui, text: &str, color: Color32) -> Response {
    badge(ui, text, tint(color), color)
}

/// A clickable tag of the side bar: as wide as the "Play" button above it, its text in the
/// middle (an arrow alone when the bar is narrow).
pub fn side_nav_tag(ui: &mut Ui, text: &str, color: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if response.hovered() {
            tint(color).gamma_multiply(1.6)
        } else {
            tint(color)
        };
        ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
        // A longer text (another language) is cut with "…", never past the edge.
        // A lone sign is drawn as large as the icons around it.
        let size = if text.chars().count() == 1 { 17.0 } else { 12.0 };
        let mut job =
            egui::text::LayoutJob::simple_singleline(text.to_string(), egui::FontId::proportional(size), color);
        job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 8.0);
        let galley = ui.painter().layout_job(job);
        // By the drawn glyphs: the line's own box has more room above them than under them.
        let at = rect.center() - galley.mesh_bounds.center().to_vec2();
        ui.painter().galley(at, galley, color);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Height of a `badge` (and of an `icon_badge`) with the current font.
pub fn badge_height(ui: &Ui) -> f32 {
    let galley = ui
        .painter()
        .layout_no_wrap("Ag".to_string(), egui::FontId::proportional(12.0), Color32::WHITE);
    galley.size().y.max(BADGE_ICON) + BADGE_PAD.y * 2.0
}

/// Width a `badge` with this text takes.
pub fn badge_width(ui: &Ui, text: &str) -> f32 {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), egui::FontId::proportional(12.0), Color32::WHITE);
    galley.size().x + BADGE_PAD.x * 2.0
}

/// Whether something this wide still fits in the row (plus the spacing before it).
pub fn fits(ui: &Ui, width: f32) -> bool {
    ui.available_width() >= width + ui.spacing().item_spacing.x
}

/// `badge` only if it fits completely; a half-cut badge looks broken.
pub fn badge_if_fits(ui: &mut Ui, text: &str, bg: Color32, fg: Color32) -> Option<Response> {
    fits(ui, badge_width(ui, text)).then(|| badge(ui, text, bg, fg))
}

/// `tag` only if it fits completely.
pub fn tag_if_fits(ui: &mut Ui, text: &str, color: Color32) -> Option<Response> {
    badge_if_fits(ui, text, tint(color), color)
}

/// Badge pill with an SVG icon (tinted with `fg`) in front of the text.
pub fn icon_badge(ui: &mut Ui, icon: ImageSource<'static>, text: &str, bg: Color32, fg: Color32) -> Response {
    let gap = if text.is_empty() { 0.0 } else { 5.0 };
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), egui::FontId::proportional(12.0), fg);
    let content_h = galley.size().y.max(BADGE_ICON);
    let size = Vec2::new(
        BADGE_PAD.x * 2.0 + BADGE_ICON + gap + galley.size().x,
        BADGE_PAD.y * 2.0 + content_h,
    );
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter()
            .rect(rect, CornerRadius::same(6), bg, Stroke::NONE, egui::StrokeKind::Middle);
        let icon_center = Pos2::new(rect.min.x + BADGE_PAD.x + BADGE_ICON / 2.0, rect.center().y);
        paint_icon(ui, icon, icon_center, BADGE_ICON, fg);
        let text_pos = Pos2::new(
            rect.min.x + BADGE_PAD.x + BADGE_ICON + gap,
            rect.center().y - galley.size().y / 2.0,
        );
        ui.painter().galley(text_pos, galley, fg);
    }
    response
}

// ---------------------------------------------------------------- buttons

/// Button styles.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonStyle {
    /// Filled deep violet (the main action, e.g. "Save Order").
    Primary,
    /// Dark card with a border.
    Secondary,
    /// Mint on 18% mint ("Play", "Enable").
    Success,
    /// Rose on 18% rose (delete).
    Danger,
    /// A toggle that is on (a filter, an open search): the accent on its tint, like a chosen
    /// chip. The filled `Primary` stays for the one main action of a screen.
    Selected,
}

/// One painter for every button: 32 px tall, 12 px side padding, 16 px icon, 12 px semibold text.
pub fn styled_button(ui: &mut Ui, icon: Option<ImageSource<'static>>, text: &str, style: ButtonStyle) -> Response {
    styled_button_sized(ui, icon, text, style, 32.0, 12.0, true)
}

/// A button greyed out when `enabled` is false, drawn in `ui` itself. Wrapping a button in
/// `add_enabled_ui` puts it in a Ui of its own, and a wrapped row never moves such a Ui to
/// the next line: the row runs past its column and the window edge cuts it off.
pub fn button_if(
    ui: &mut Ui,
    enabled: bool,
    icon: Option<ImageSource<'static>>,
    text: &str,
    style: ButtonStyle,
) -> Response {
    styled_button_sized(ui, icon, text, style, 32.0, 12.0, enabled)
}

/// `small_button` greyed out when `enabled` is false (see `button_if`).
pub fn small_button_if(ui: &mut Ui, enabled: bool, text: &str, style: ButtonStyle) -> Response {
    styled_button_sized(ui, None, text, style, 24.0, 8.0, enabled)
}

/// Width a `styled_button` takes (icon-only when `text` is empty).
pub fn styled_button_width(ui: &Ui, has_icon: bool, text: &str) -> f32 {
    let text_w = if text.is_empty() {
        0.0
    } else {
        ui.painter()
            .layout_no_wrap(text.to_string(), egui::FontId::proportional(12.0), Color32::WHITE)
            .size()
            .x
    };
    let icon_w = if has_icon {
        16.0 + if text.is_empty() { 0.0 } else { 8.0 }
    } else {
        0.0
    };
    12.0 * 2.0 + icon_w + text_w
}

/// Compact 24 px button for list rows ("Enable" next to a missing dependency).
pub fn small_button(ui: &mut Ui, text: &str, style: ButtonStyle) -> Response {
    styled_button_sized(ui, None, text, style, 24.0, 8.0, true)
}

fn styled_button_sized(
    ui: &mut Ui,
    icon: Option<ImageSource<'static>>,
    text: &str,
    style: ButtonStyle,
    height: f32,
    pad: f32,
    enabled: bool,
) -> Response {
    let enabled = enabled && ui.is_enabled();
    let font = egui::FontId::new(12.0, egui::FontFamily::Proportional);
    let (fill, hover_fill, stroke, fg, hover_fg) = match style {
        ButtonStyle::Primary => (
            THEME.accent_purple,
            THEME.accent_purple_hover,
            THEME.accent_purple,
            THEME.text_primary,
            THEME.text_primary,
        ),
        ButtonStyle::Secondary => (
            THEME.bg_card,
            THEME.bg_surface_hover,
            THEME.border_strong,
            THEME.text_secondary,
            THEME.text_primary,
        ),
        ButtonStyle::Success => (
            tint(THEME.accent_emerald),
            mix(THEME.bg_card, THEME.accent_emerald, 0.28),
            tint(THEME.accent_emerald),
            THEME.accent_emerald,
            THEME.accent_emerald,
        ),
        ButtonStyle::Danger => (
            tint(THEME.accent_rose),
            mix(THEME.bg_card, THEME.accent_rose, 0.28),
            mix(THEME.bg_card, THEME.accent_rose, 0.4),
            THEME.accent_rose,
            THEME.accent_rose,
        ),
        ButtonStyle::Selected => (
            tint(THEME.accent_cyan),
            mix(THEME.bg_card, THEME.accent_cyan, 0.26),
            THEME.border_strong,
            THEME.accent_cyan,
            THEME.accent_cyan_hover,
        ),
    };
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, fg);
    let icon_w = if icon.is_some() {
        16.0 + if text.is_empty() { 0.0 } else { 8.0 }
    } else {
        0.0
    };
    let size = Vec2::new(pad * 2.0 + icon_w + galley.size().x, height);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    if ui.is_rect_visible(rect) {
        let hovered = enabled && response.hovered();
        let dim = |c: Color32| if enabled { c } else { c.gamma_multiply(0.45) };
        let bg = if hovered { hover_fill } else { fill };
        ui.painter().rect(
            rect,
            CornerRadius::same(6),
            dim(bg),
            Stroke::new(1.0_f32, dim(stroke)),
            egui::StrokeKind::Middle,
        );
        let color = dim(if hovered { hover_fg } else { fg });
        let mut x = rect.min.x + pad;
        if let Some(icon) = icon {
            paint_icon(ui, icon, Pos2::new(x + 8.0, rect.center().y), 16.0, color);
            x += icon_w;
        }
        ui.painter().galley(
            Pos2::new(snap(ui, x), snap(ui, rect.center().y - galley.size().y / 2.0)),
            galley,
            color,
        );
    }
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

pub fn primary_button(ui: &mut Ui, text: &str) -> Response {
    styled_button(ui, None, text, ButtonStyle::Primary)
}

pub fn secondary_button(ui: &mut Ui, text: &str) -> Response {
    styled_button(ui, None, text, ButtonStyle::Secondary)
}

pub fn success_button(ui: &mut Ui, text: &str) -> Response {
    styled_button(ui, None, text, ButtonStyle::Success)
}

pub fn danger_button(ui: &mut Ui, text: &str) -> Response {
    styled_button(ui, None, text, ButtonStyle::Danger)
}

pub fn primary_button_icon(ui: &mut Ui, icon: ImageSource<'static>, text: &str) -> Response {
    styled_button(ui, Some(icon), text, ButtonStyle::Primary)
}

pub fn secondary_button_icon(ui: &mut Ui, icon: ImageSource<'static>, text: &str) -> Response {
    styled_button(ui, Some(icon), text, ButtonStyle::Secondary)
}

pub fn danger_button_icon(ui: &mut Ui, icon: ImageSource<'static>, text: &str) -> Response {
    styled_button(ui, Some(icon), text, ButtonStyle::Danger)
}

pub fn success_button_icon(ui: &mut Ui, icon: ImageSource<'static>, text: &str) -> Response {
    styled_button(ui, Some(icon), text, ButtonStyle::Success)
}

/// Small icon-only button without a frame (icon 1:1 on whole pixels; a light square on hover).
pub fn icon_button(ui: &mut Ui, icon: ImageSource<'static>, size: Vec2, tint_color: Color32) -> Response {
    let pad = 3.0;
    let size = size.round();
    let (rect, response) = ui.allocate_exact_size(size + Vec2::splat(pad * 2.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        if hovered {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(4), THEME.bg_surface_hover);
        }
        paint_icon(
            ui,
            icon,
            rect.center(),
            size.x,
            if hovered { THEME.text_primary } else { tint_color },
        );
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 24×24 square button with a border and a 16 px icon (row actions: ↑ ↓ ✕ +).
pub fn boxed_icon_button(ui: &mut Ui, icon: ImageSource<'static>) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let fill = if hovered { THEME.bg_surface_hover } else { THEME.bg_card };
        ui.painter().rect(
            rect,
            CornerRadius::same(6),
            fill,
            Stroke::new(1.0_f32, THEME.border_strong),
            egui::StrokeKind::Middle,
        );
        let color = if hovered {
            THEME.text_primary
        } else {
            THEME.text_secondary
        };
        paint_icon(ui, icon, rect.center(), 16.0, color);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Top-bar tab: text only, 40 px tall; the active one is lavender on the hover color with a
/// 2 px lavender line at the bottom.
/// Below this width, pages with a list and a details panel put them one above the other.
pub const NARROW_TWO_COLUMNS: f32 = 940.0;

/// D1: under "subscribe to the missing mods": how many missing mods have no Workshop link,
/// and (without the Workshop ID database yet) a button to load it. Returns whether the
/// button was clicked.
pub fn workshop_links_hint(ui: &mut Ui, t: crate::i18n::I18n, no_link: usize, have_index: bool, busy: bool) -> bool {
    use crate::i18n::{fmt, TranslationKey};
    if no_link == 0 {
        return false;
    }
    let mut clicked = false;
    if have_index {
        ui.add(
            egui::Label::new(
                egui::RichText::new(fmt(t.get(TranslationKey::WorkshopDbNoLink), &[&no_link.to_string()]))
                    .color(THEME.text_muted)
                    .size(12.0),
            )
            .wrap(),
        );
    } else {
        ui.add(
            egui::Label::new(
                egui::RichText::new(fmt(t.get(TranslationKey::WorkshopDbHint), &[&no_link.to_string()]))
                    .color(THEME.accent_amber)
                    .size(12.0),
            )
            .wrap(),
        );
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!busy, |ui| {
                clicked = secondary_button_icon(ui, crate::ui::icons::ICON_STEAM, t.get(TranslationKey::WorkshopDbBtn))
                    .on_hover_text(t.get(TranslationKey::WorkshopDbBtnHint))
                    .clicked();
            });
            if busy {
                ui.spinner();
            }
        });
    }
    clicked
}

/// A dialog's content width and its largest height for the current window: as wide as
/// wanted if the window allows, never taller than the window (the rest scrolls).
pub fn dialog_size(ctx: &egui::Context, wanted_width: f32) -> (f32, f32) {
    let screen = ctx.content_rect();
    (
        wanted_width.min(screen.width() - 64.0).max(240.0),
        (screen.height() - 96.0).max(200.0),
    )
}

/// Filter chip: label + muted count (none for 0); selected = accent on an accent tint.
pub fn chip(
    ui: &mut Ui,
    icon: Option<(ImageSource<'static>, Color32)>,
    label: &str,
    count: usize,
    selected: bool,
) -> Response {
    let label_font = egui::FontId::proportional(12.0);
    let (fill, stroke, label_color, count_color) = if selected {
        (
            tint(THEME.accent_cyan),
            THEME.border_strong,
            THEME.accent_cyan,
            THEME.accent_cyan,
        )
    } else {
        (
            THEME.bg_surface,
            THEME.border_subtle,
            THEME.text_secondary,
            THEME.text_muted,
        )
    };
    let label_g = ui
        .painter()
        .layout_no_wrap(label.to_string(), label_font.clone(), label_color);
    // A zero count isn't drawn: such a chip is a plain on/off option.
    let count_text = if count > 0 { count.to_string() } else { String::new() };
    let count_g = ui.painter().layout_no_wrap(count_text, label_font, count_color);
    let pad = 8.0;
    let icon_w = if icon.is_some() { 14.0 + 6.0 } else { 0.0 };
    let count_w = if count > 0 { 6.0 + count_g.size().x } else { 0.0 };
    let size = Vec2::new(pad * 2.0 + icon_w + label_g.size().x + count_w, 28.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if response.hovered() && !selected {
            THEME.bg_surface_hover
        } else {
            fill
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(6),
            fill,
            Stroke::new(1.0_f32, stroke),
            egui::StrokeKind::Middle,
        );
        let mut x = rect.min.x + pad;
        if let Some((icon, color)) = icon {
            paint_icon(
                ui,
                icon,
                Pos2::new(x + 7.0, rect.center().y),
                14.0,
                if selected { THEME.accent_cyan } else { color },
            );
            x += icon_w;
        }
        let y = snap(ui, rect.center().y - label_g.size().y / 2.0);
        let lw = label_g.size().x;
        ui.painter().galley(Pos2::new(snap(ui, x), y), label_g, label_color);
        ui.painter()
            .galley(Pos2::new(snap(ui, x + lw + 6.0), y), count_g, count_color);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

// ---------------------------------------------------------------- inputs and containers

/// Search field: dark field, border, search icon, clear button.
pub fn search_input(ui: &mut Ui, query: &mut String, placeholder: &str) {
    search_input_width(ui, query, placeholder, ui.available_width().min(320.0));
}
/// `search_input` with an explicit width. Returns whether Enter was pressed in the field.
pub fn search_input_width(ui: &mut Ui, query: &mut String, placeholder: &str, width: f32) -> bool {
    let mut entered = false;
    egui::Frame {
        inner_margin: egui::Margin::symmetric(8, 0),
        outer_margin: egui::Margin::ZERO,
        corner_radius: CornerRadius::same(6),
        shadow: egui::epaint::Shadow::NONE,
        fill: THEME.bg_dark,
        stroke: Stroke::new(1.0_f32, THEME.border_subtle),
    }
    .show(ui, |ui| {
        ui.set_width((width - 16.0).max(80.0));
        ui.set_height(30.0);
        // Always icon → text → clear button, even inside a right-to-left row
        // (a plain `horizontal` would inherit that order and put "×" on the left).
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.add(svg_icon(ICON_SEARCH, Vec2::splat(16.0), THEME.text_muted));
            let clear_w = if query.is_empty() { 0.0 } else { 26.0 };
            let field = ui.add(
                egui::TextEdit::singleline(query)
                    .hint_text(egui::RichText::new(placeholder).color(THEME.text_muted).size(12.0))
                    .frame(egui::Frame::NONE)
                    .font(egui::FontId::proportional(12.0))
                    .desired_width((ui.available_width() - clear_w).max(40.0)),
            );
            entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if !query.is_empty() && icon_button(ui, ICON_CLOSE, Vec2::new(12.0, 12.0), THEME.text_muted).clicked() {
                query.clear();
            }
        });
    });
    entered
}

/// A raised surface: a step lighter than the window, with a hairline edge. No shadow: on a
/// dark window depth comes from the surface steps (floating windows and menus keep theirs).
pub fn raised_frame(radius: u8) -> egui::Frame {
    egui::Frame {
        inner_margin: egui::Margin::same(12),
        outer_margin: egui::Margin::ZERO,
        corner_radius: CornerRadius::same(radius),
        shadow: egui::epaint::Shadow::NONE,
        fill: THEME.bg_surface,
        stroke: Stroke::new(1.0_f32, hairline()),
    }
}

/// A thin light line along the top edge of a raised surface, like light falling on it.
pub fn paint_top_highlight(ui: &Ui, rect: Rect, radius: u8) {
    let r = radius as f32;
    let y = rect.top() + 1.0;
    ui.painter().hline(
        (rect.left() + r)..=(rect.right() - r),
        y,
        Stroke::new(1.0, Color32::from_white_alpha(14)),
    );
}

/// Limits the width of what follows to `max`, or to the space there is when that is less.
/// `Ui::set_max_width` sets the width outright, wider than the column too, and the window
/// edge then cuts the content off on the right.
pub fn cap_width(ui: &mut Ui, max: f32) {
    let width = ui.available_width().min(max);
    ui.set_max_width(width);
}

/// Card: a raised surface with 8 px corners.
pub fn card_container<R>(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    let frame = egui::Frame {
        outer_margin: egui::Margin::symmetric(0, 5),
        ..raised_frame(8)
    };
    let response = frame.show(ui, add_contents);
    let rect = response.response.rect.shrink2(Vec2::new(0.0, 5.0));
    paint_top_highlight(ui, rect, 8);
    response.inner
}

/// Page title with an optional badge and a muted subtitle.
pub fn section_header(ui: &mut Ui, title: &str, subtitle: &str, badge_text: Option<(&str, Color32)>) {
    ui.vertical(|ui| {
        ui.horizontal(|ui| {
            ui.heading(egui::RichText::new(title).color(THEME.text_primary).size(18.0).strong());
            if let Some((b_text, b_color)) = badge_text {
                tag(ui, b_text, b_color);
            }
        });
        if !subtitle.is_empty() {
            ui.label(egui::RichText::new(subtitle).color(THEME.text_muted).size(12.0));
        }
        ui.add_space(4.0);
    });
}

/// A segmented choice: options side by side in one rounded box, the chosen one on an
/// accent-tinted segment. Options that don't fit the width go on to the next line inside
/// the same box. Returns whether the choice changed.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let mut changed = false;
    let font = egui::FontId::proportional(13.0);
    let pad = Vec2::new(12.0, 5.0);
    let galleys: Vec<_> = options
        .iter()
        .map(|(_, label)| {
            ui.painter()
                .layout_no_wrap(label.to_string(), font.clone(), THEME.text_primary)
        })
        .collect();
    let height = galleys.iter().map(|g| g.size().y).fold(0.0, f32::max) + pad.y * 2.0;
    let widths: Vec<f32> = galleys.iter().map(|g| g.size().x + pad.x * 2.0).collect();
    // Lines of options, each as wide as fits (at least one option per line).
    let room = (ui.available_width() - 6.0).max(0.0);
    let mut lines: Vec<std::ops::Range<usize>> = Vec::new();
    let mut start = 0;
    let mut line_w = 0.0;
    for (i, w) in widths.iter().enumerate() {
        if i > start && line_w + w > room {
            lines.push(start..i);
            start = i;
            line_w = 0.0;
        }
        line_w += w;
    }
    lines.push(start..widths.len());
    let width = lines
        .iter()
        .map(|line| widths[line.clone()].iter().sum::<f32>())
        .fold(0.0, f32::max)
        + 6.0;
    let total_h = height * lines.len() as f32 + 6.0;
    let (outer, outer_resp) = ui.allocate_exact_size(Vec2::new(width, total_h), Sense::hover());
    let painter = ui.painter().clone();
    painter.rect_filled(outer, CornerRadius::same(8), THEME.bg_dark);
    painter.rect_stroke(
        outer,
        CornerRadius::same(8),
        Stroke::new(1.0, THEME.border_subtle),
        egui::StrokeKind::Inside,
    );
    let mut galleys = galleys.into_iter();
    for (row, line) in lines.into_iter().enumerate() {
        let mut x = outer.left() + 3.0;
        let y = outer.top() + 3.0 + height * row as f32;
        for i in line {
            let (option, _) = &options[i];
            let Some(galley) = galleys.next() else { break };
            let w = widths[i];
            let rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, height));
            x += w;
            let response = ui
                .interact(rect, outer_resp.id.with(i), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let selected = *value == *option;
            if selected {
                painter.rect_filled(rect, CornerRadius::same(6), crate::ui::theme::tint(THEME.accent_cyan));
            } else if response.hovered() {
                painter.rect_filled(rect, CornerRadius::same(6), THEME.bg_surface_hover);
            }
            let color = if selected {
                THEME.accent_cyan
            } else if response.hovered() {
                THEME.text_primary
            } else {
                THEME.text_secondary
            };
            let pos = Pos2::new(
                snap(ui, rect.center().x - galley.size().x / 2.0),
                snap(ui, rect.center().y - galley.size().y / 2.0),
            );
            painter.galley(pos, galley, color);
            if response.clicked() && !selected {
                *value = *option;
                changed = true;
            }
        }
    }
    changed
}

pub(crate) const SIDE_NAV_ITEM_HEIGHT: f32 = 36.0;
/// Where the name of a `side_nav_item` starts, and the room kept after it.
const SIDE_NAV_TEXT_LEFT: f32 = 40.0;
const SIDE_NAV_TEXT_RIGHT: f32 = 8.0;

/// Room the count of a `side_nav_item` takes, with the gap before it.
fn side_nav_count_width(ui: &Ui, count: Option<(usize, bool)>) -> f32 {
    count.map_or(0.0, |(n, _)| {
        let w = ui
            .painter()
            .layout_no_wrap(n.to_string(), egui::FontId::proportional(11.0), Color32::WHITE)
            .size()
            .x;
        (w + 12.0).max(22.0) + 14.0
    })
}

/// Width of a side list whose items (name and count) are drawn in full with the current font
/// and text size. `around` is the panel's margins on both sides; never narrower than `least`,
/// nor (if that leaves more than `least`) wider than `share` of the room there is.
pub fn side_nav_width<'a>(
    ui: &Ui,
    items: impl IntoIterator<Item = (&'a str, Option<(usize, bool)>)>,
    around: f32,
    least: f32,
    share: f32,
) -> f32 {
    let widest = items
        .into_iter()
        .map(|(label, count)| {
            let galley =
                ui.painter()
                    .layout_no_wrap(label.to_string(), egui::FontId::proportional(14.0), Color32::WHITE);
            galley.size().x + side_nav_count_width(ui, count)
        })
        .fold(0.0, f32::max);
    // A pixel more than the text: widths are rounded on the way.
    let wanted = widest + SIDE_NAV_TEXT_LEFT + SIDE_NAV_TEXT_RIGHT + around + 1.0;
    wanted.min(ui.available_width() * share).max(least).ceil()
}

/// An item of a side navigation list: icon and name, a count on the right, the chosen one on
/// an accent-tinted pill with a bar at its left edge. `compact` leaves only the centered icon
/// (name on hover, the count as a dot). A count is quiet muted text; an `alert` one sits on an
/// amber tint.
pub fn side_nav_item(
    ui: &mut Ui,
    icon: ImageSource<'static>,
    label: &str,
    selected: bool,
    compact: bool,
    count: Option<(usize, bool)>,
) -> Response {
    let size = Vec2::new(ui.available_width(), SIDE_NAV_ITEM_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        crate::ui::seasons::nav_item_under(ui, rect, response.id, selected);
        if selected {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(8), crate::ui::theme::tint(THEME.accent_cyan));
            let bar = Rect::from_min_size(Pos2::new(rect.left(), rect.center().y - 9.0), Vec2::new(3.0, 18.0));
            ui.painter().rect_filled(bar, CornerRadius::same(2), THEME.accent_cyan);
        } else if hovered {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(8), THEME.bg_surface_hover);
        }
        let color = if selected {
            THEME.accent_cyan
        } else if hovered {
            THEME.text_primary
        } else {
            THEME.text_secondary
        };
        let icon_x = if compact { rect.center().x } else { rect.left() + 22.0 };
        let icon_rect = Rect::from_center_size(Pos2::new(icon_x, rect.center().y), Vec2::splat(18.0));
        egui::Image::new(icon).tint(color).paint_at(ui, icon_rect);
        if compact {
            if let Some((_, true)) = count {
                ui.painter()
                    .circle_filled(icon_rect.right_top() + Vec2::new(1.0, 1.0), 3.5, THEME.accent_amber);
            }
        } else {
            // The name is cut with "…" before the count (or the right edge), never past it.
            let count_w = side_nav_count_width(ui, count);
            let max_w = (rect.width() - SIDE_NAV_TEXT_RIGHT - count_w - SIDE_NAV_TEXT_LEFT).max(20.0);
            let mut job = egui::text::LayoutJob::simple_singleline(
                label.to_string(),
                egui::FontId::proportional(14.0),
                if selected { THEME.text_primary } else { color },
            );
            job.wrap.max_width = max_w;
            job.wrap.max_rows = 1;
            job.wrap.overflow_character = Some('…');
            // As much of the name as fits, not only its whole words.
            job.wrap.break_anywhere = true;
            let galley = ui.painter().layout_job(job);
            ui.painter().galley(
                Pos2::new(
                    rect.left() + SIDE_NAV_TEXT_LEFT,
                    rect.center().y - galley.size().y / 2.0,
                ),
                galley,
                THEME.text_primary,
            );
            if let Some((n, alert)) = count {
                let fg = if alert { THEME.accent_amber } else { THEME.text_muted };
                let galley = ui
                    .painter()
                    .layout_no_wrap(n.to_string(), egui::FontId::proportional(11.0), fg);
                let pill = Rect::from_center_size(
                    Pos2::new(rect.right() - 10.0 - (galley.size().x + 12.0) / 2.0, rect.center().y),
                    Vec2::new((galley.size().x + 12.0).max(22.0), 18.0),
                );
                if alert {
                    ui.painter()
                        .rect_filled(pill, CornerRadius::same(9), crate::ui::theme::tint(THEME.accent_amber));
                }
                let pos = Pos2::new(
                    snap(ui, pill.center().x - galley.size().x / 2.0),
                    snap(ui, pill.center().y - galley.size().y / 2.0),
                );
                ui.painter().galley(pos, galley, fg);
            }
        }
        // Snow gathers on a tab nobody opens and falls off on a click (seasonal look).
        crate::ui::seasons::nav_item(ui, rect, response.id, response.clicked(), selected);
    }
    // The name on hover too: in the compact bar it's the only place, a long one may be cut.
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(label)
}

/// A small muted heading over a group of side navigation items.
pub fn side_nav_group(ui: &mut Ui, text: &str, compact: bool) {
    if compact {
        ui.add_space(4.0);
        ui.separator();
        ui.add_space(4.0);
    } else {
        // Closer to its own items than to the group above: 16 above, 8 below (with the
        // list's own 2 px gap).
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            ui.label(egui::RichText::new(text).color(THEME.text_muted).size(12.0));
        });
        ui.add_space(6.0);
    }
}

/// A chip that opens a menu: its name, "· N" when N of its options are chosen, and a "▾".
/// Drawn as chosen while any option is.
pub fn menu_chip(ui: &mut Ui, label: &str, chosen: usize) -> Response {
    let text = if chosen > 0 {
        format!("{label} · {chosen}")
    } else {
        label.to_string()
    };
    let selected = chosen > 0;
    let font = egui::FontId::proportional(12.0);
    let color = if selected {
        THEME.accent_cyan
    } else {
        THEME.text_secondary
    };
    let galley = ui.painter().layout_no_wrap(text, font, color);
    let size = Vec2::new(galley.size().x + 16.0 + 14.0, 28.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        // A small chevron at the right edge.
        let c = Pos2::new(rect.right() - 13.0, rect.center().y + 1.0);
        let chevron = [
            c + Vec2::new(-3.5, -2.0),
            c + Vec2::new(0.0, 1.5),
            c + Vec2::new(3.5, -2.0),
        ];
        let fill = if selected {
            tint(THEME.accent_cyan)
        } else if response.hovered() {
            THEME.bg_surface_hover
        } else {
            THEME.bg_surface
        };
        let stroke = if selected {
            THEME.border_strong
        } else {
            THEME.border_subtle
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(6),
            fill,
            Stroke::new(1.0_f32, stroke),
            egui::StrokeKind::Middle,
        );
        let pos = Pos2::new(
            snap(ui, rect.min.x + 8.0),
            snap(ui, rect.center().y - galley.size().y / 2.0),
        );
        ui.painter().galley(pos, galley, color);
        ui.painter()
            .add(egui::Shape::line(chevron.to_vec(), Stroke::new(1.5, color)));
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The thin chevron of a drop-down (the one `menu_chip` draws), in the widget's text color.
fn paint_chevron(ui: &Ui, rect: Rect, visuals: &egui::style::WidgetVisuals, _open: bool) {
    let c = Pos2::new(rect.center().x, rect.center().y + 1.0);
    let chevron = [
        c + Vec2::new(-3.5, -2.0),
        c + Vec2::new(0.0, 1.5),
        c + Vec2::new(3.5, -2.0),
    ];
    ui.painter().add(egui::Shape::line(
        chevron.to_vec(),
        Stroke::new(1.5, visuals.fg_stroke.color),
    ));
}

/// The chosen value of a `chip_combo`: 12 px text like the chips.
pub fn chip_text(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).size(12.0).color(THEME.text_secondary)
}

/// A drop-down list drawn like the chips next to it (`menu_chip`): 28 px tall, the chip's fill
/// and edge and a thin chevron instead of egui's filled triangle. Give its chosen value as
/// `chip_text`.
pub fn chip_combo<R>(
    ui: &mut Ui,
    combo: egui::ComboBox,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    ui.scope(|ui| {
        let style = ui.style_mut();
        style.spacing.interact_size.y = 28.0;
        style.spacing.button_padding = Vec2::new(8.0, 0.0);
        let widgets = &mut style.visuals.widgets;
        widgets.inactive.weak_bg_fill = THEME.bg_surface;
        widgets.inactive.bg_stroke = Stroke::new(1.0, THEME.border_subtle);
        widgets.hovered.weak_bg_fill = THEME.bg_surface_hover;
        widgets.open.weak_bg_fill = THEME.bg_surface_hover;
        combo.icon(paint_chevron).show_ui(ui, add_contents)
    })
    .inner
}

/// A path as shown on screen. In the screenshot mode (`RWMM_SCREENSHOT`) the user's own
/// folder becomes `C:\Users\Player`, so a picture for a mod page doesn't show whose PC it is.
pub fn shown_path(path: &std::path::Path) -> String {
    let text = path.display().to_string();
    if std::env::var_os("RWMM_SCREENSHOT").is_none() {
        return text;
    }
    match std::env::var("USERPROFILE") {
        Ok(home) if !home.is_empty() && text.to_lowercase().starts_with(&home.to_lowercase()) => {
            format!(r"C:\Users\Player{}", &text[home.len()..])
        }
        _ => text,
    }
}
