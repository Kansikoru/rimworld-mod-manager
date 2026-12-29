use eframe::egui::{self, Color32, CornerRadius, Stroke, Ui, Vec2};
use std::collections::HashSet;

use super::components::*;
use super::icons::*;
use super::theme::THEME;
use crate::app::{
    dlc_name, is_official_content, lookup_mod, required_dlcs, workshop_id_of, App, DeleteKind, DropTarget, ModDrag,
};
use crate::categories::ModCategory;
use crate::dependencies::DependencyProblem;
use crate::i18n::{fmt, tr, TranslationKey};
use crate::mod_colors::ModColor;
use crate::mod_notes::Notes;
use crate::models::{is_protected_package_id, ModInfo, ModOrigin};

pub fn render_mods_view(app: &mut App, ui: &mut Ui) {
    // Any manual change to the active list (enable, disable, move) re-runs the dependency check,
    // so the "not in list" / "order" badges never show stale results.
    let active_before = app.active_mods.clone();
    // The lists set the drop target again every frame while something is dragged.
    app.drop_target = None;
    let view = ui.max_rect();
    ui.ctx()
        .data_mut(|d| d.remove::<egui::Rect>(super::mod_card::card_rect_id()));
    render_mods_view_inner(app, ui);
    undo_keys(app, ui.ctx());
    clear_on_empty_click(app, ui, view);
    handle_mod_drag(app, ui.ctx());
    if app.mod_sweep.is_some() && ui.input(|i| !i.pointer.primary_down()) {
        app.mod_sweep = None;
    }
    if app.active_mods != active_before {
        app.validate_deps();
    }
}

/// Ctrl+Z / Ctrl+Y, unless a text field has the keyboard.
fn undo_keys(app: &mut App, ctx: &egui::Context) {
    if ctx.egui_wants_keyboard_input() {
        return;
    }
    // Escape lets the selected mods go; while they are dragged it only stops that.
    let menu = egui::Popup::is_any_open(ctx);
    if app.mod_drag.is_none() && !menu && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        app.selected_mod_ids.clear();
    }
    let (redo, undo) = ctx.input_mut(|i| {
        let redo = i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::Z)
            || i.consume_key(egui::Modifiers::COMMAND, egui::Key::Y);
        (redo, i.consume_key(egui::Modifiers::COMMAND, egui::Key::Z))
    });
    if redo {
        app.redo_active();
    } else if undo {
        app.undo_active();
    }
}

/// Drag and drop of mods (F1): the label at the cursor, Esc to cancel, drop on release.
fn handle_mod_drag(app: &mut App, ctx: &egui::Context) {
    if app.mod_drag.is_none() {
        return;
    }
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        app.mod_drag = None;
        app.drop_target = None;
        return;
    }
    if ctx.input(|i| !i.pointer.primary_down()) {
        app.finish_mod_drag();
        return;
    }
    let Some(drag) = app.mod_drag.as_ref() else {
        return;
    };

    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
    if let Some(pos) = ctx.pointer_interact_pos() {
        let hint = match app.drop_target {
            Some(DropTarget::Available) => Some(tr!("отпустите, чтобы отключить", "release to disable", "松开以停用")),
            Some(DropTarget::Active(_)) if !drag.from_active => Some(tr!(
                "отпустите, чтобы включить сюда",
                "release to enable here",
                "松开以在此启用"
            )),
            None => Some(tr!("Esc — отмена", "Esc to cancel", "按 Esc 取消")),
            _ => None,
        };
        egui::Area::new(egui::Id::unique("mod_drag_label"))
            .order(egui::Order::Tooltip)
            .fixed_pos(pos + Vec2::new(16.0, 12.0))
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame {
                    inner_margin: egui::Margin::symmetric(10, 6),
                    corner_radius: CornerRadius::same(6),
                    fill: THEME.bg_surface_hover,
                    stroke: Stroke::new(1.0_f32, THEME.accent_cyan),
                    ..Default::default()
                }
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(&drag.label)
                            .color(THEME.text_primary)
                            .size(13.0)
                            .strong(),
                    );
                    if let Some(hint) = hint {
                        ui.label(egui::RichText::new(hint).color(THEME.text_muted).size(11.0));
                    }
                });
            });
    }
    ctx.request_repaint();
}

/// Label that follows the cursor: "Harmony", or "Harmony +2" for a group.
fn drag_label(first_name: &str, count: usize) -> String {
    if count > 1 {
        format!("{first_name} +{}", count - 1)
    } else {
        first_name.to_string()
    }
}

/// Invisible handle over a whole row: a click anywhere selects the mod (like a click on its
/// name), a drag moves it or sweeps a selection. Registered before the row content, so the
/// name and the buttons stay on top and keep working.
fn row_drag_handle(ui: &mut Ui, id: egui::Id, row_height: f32) -> egui::Response {
    let rect = egui::Rect::from_min_size(
        egui::pos2(ui.max_rect().left(), ui.cursor().top()),
        Vec2::new(ui.available_width(), row_height),
    );
    ui.interact(rect, id, egui::Sense::click_and_drag())
}

/// Whether a drag that starts on a row moves mods: only from a selected row. From any other
/// row (its name included) it draws a selection frame, as in Windows Explorer.
fn drag_moves(in_selection: bool) -> bool {
    in_selection
}

/// Row under the cursor while sweeping: the drawn row at its height, or the first / last
/// drawn row when the cursor is above / below them. `rows`: (position in the visible list, rect).
fn sweep_row_at(rows: &[(usize, egui::Rect)], y: f32) -> Option<usize> {
    let (first, first_rect) = rows.first()?;
    if y < first_rect.top() {
        return Some(*first);
    }
    rows.iter()
        .find(|(_, r)| y < r.bottom())
        .or(rows.last())
        .map(|(pos, _)| *pos)
}

/// Sweep selection while the button is held: the visible rows from the one the sweep started
/// on to the one under the cursor are selected, and the list scrolls near its edges.
pub(super) fn update_sweep(
    ui: &Ui,
    sweep: &mut Option<crate::app::ModSweep>,
    selected: &mut HashSet<String>,
    from_active: bool,
    visible_ids: &[String],
    rows: &[(usize, egui::Rect)],
) {
    let Some(s) = sweep.as_ref().filter(|s| s.from_active == from_active) else {
        return;
    };
    let Some(anchor) = visible_ids.iter().position(|id| id.eq_ignore_ascii_case(&s.anchor)) else {
        // The row is gone (filtered out or moved to the other list).
        *sweep = None;
        return;
    };
    let Some(pos) = ui.ctx().pointer_interact_pos() else {
        return;
    };
    if let Some(cur) = sweep_row_at(rows, pos.y) {
        let range = if anchor <= cur { anchor..=cur } else { cur..=anchor };
        *selected = s.base.iter().cloned().collect();
        selected.extend(visible_ids[range].iter().cloned());
    }
    // The selection frame, from where the button went down to the cursor (inside the list).
    if let Some(origin) = ui.input(|i| i.pointer.press_origin()) {
        let view = ui.clip_rect();
        let frame = egui::Rect::from_two_pos(origin, pos).intersect(view);
        if frame.is_positive() {
            let painter = ui.painter().with_clip_rect(view);
            painter.rect(
                frame,
                CornerRadius::same(3),
                THEME.accent_cyan.gamma_multiply(0.14),
                Stroke::new(1.0_f32, THEME.accent_cyan.gamma_multiply(0.8)),
                egui::StrokeKind::Inside,
            );
        }
    }
    const EDGE: f32 = 36.0;
    let view = ui.clip_rect();
    let speed = if pos.y < view.top() + EDGE {
        -(view.top() + EDGE - pos.y)
    } else if pos.y > view.bottom() - EDGE {
        pos.y - (view.bottom() - EDGE)
    } else {
        0.0
    };
    if speed != 0.0 {
        ui.scroll_with_delta(Vec2::new(0.0, -(speed * 0.4).clamp(-20.0, 20.0)));
    }
    ui.ctx().request_repaint();
}

/// Starts a sweep on a row: the selection becomes this mod, as after a plain click; with Ctrl
/// held the swept rows are added to what is already selected.
fn start_sweep(app: &mut App, ctx: &egui::Context, id: String, from_active: bool) {
    let adding = ctx.input(|i| i.modifiers.command);
    let base: Vec<String> = if adding {
        app.selected_mod_ids.iter().cloned().collect()
    } else {
        Vec::new()
    };
    app.selected_mod_ids.clear();
    app.selected_mod_ids.extend(base.iter().cloned());
    app.selected_mod_ids.insert(id.clone());
    app.selected_mod_id = Some(id.clone());
    app.last_clicked_mod_id = Some(id.clone());
    app.is_details_panel_visible = true;
    app.mod_sweep = Some(crate::app::ModSweep {
        from_active,
        anchor: id,
        base,
    });
}

/// A plain click on an empty spot of the tab (no row, button, field or text under it) clears
/// the selection. The details card is left out: its empty spots are part of reading it.
fn clear_on_empty_click(app: &mut App, ui: &Ui, view: egui::Rect) {
    if app.mod_drag.is_some()
        || app.mod_sweep.is_some()
        || (app.selected_mod_ids.is_empty() && app.selected_mod_id.is_none())
    {
        return;
    }
    let ctx = ui.ctx();
    let (clicked, pos, plain) = ctx.input(|i| {
        (
            i.pointer.primary_clicked(),
            i.pointer.interact_pos(),
            !i.modifiers.ctrl && !i.modifiers.shift && !i.modifiers.mac_cmd,
        )
    });
    let Some(pos) = pos.filter(|_| clicked && plain) else {
        return;
    };
    let on_tab = view.contains(pos) && ctx.layer_id_at(pos) == Some(ui.layer_id());
    let on_details = ctx
        .data(|d| d.get_temp::<egui::Rect>(super::mod_card::card_rect_id()))
        .is_some_and(|r| r.contains(pos));
    if on_tab && !on_details && ctx.interaction_snapshot(|s| s.clicked.is_none()) {
        app.selected_mod_ids.clear();
        app.selected_mod_id = None;
        app.last_clicked_mod_id = None;
    }
}

/// Workshop IDs of the selected mods: active ones in load order, then the available ones.
/// Local mods have one when their folder is named by it (SteamCMD downloads).
fn selected_workshop_ids(lists: &ModLists) -> Vec<String> {
    let selected = |id: &str| lists.selected.iter().any(|s| s.eq_ignore_ascii_case(id));
    let ids = lists
        .active
        .iter()
        .map(String::as_str)
        .chain(lists.all.iter().map(|m| m.package_id.as_str()));
    let mut out: Vec<String> = Vec::new();
    for id in ids.filter(|id| selected(id)) {
        if let Some(ws) = lookup_mod(lists.index, lists.all, id).and_then(workshop_id_of) {
            if !out.contains(&ws) {
                out.push(ws);
            }
        }
    }
    out
}

/// Where the copies of a mod are; a click opens the folder.
pub(super) fn copy_folders(ui: &mut Ui, dup: &crate::scanner::DuplicateModEntry) {
    for (origin, dir) in &dup.origins {
        ui.horizontal(|ui| {
            origin_badge(ui, *origin);
            let link = egui::RichText::new(dir.display().to_string()).size(12.0);
            if ui.add(egui::Link::new(link)).clicked() {
                open_external(dir);
            }
        });
    }
}

/// The app's mod lists, borrowed field by field: a context menu inside a list row can't
/// borrow the whole app while the row reads it.
struct ModLists<'a> {
    selected: &'a HashSet<String>,
    active: &'a [String],
    all: &'a [ModInfo],
    index: &'a std::collections::HashMap<String, usize>,
}

/// Context menu item of a Workshop mod: what its author changed in the latest updates.
fn changelog_item(ui: &mut Ui, t: crate::i18n::I18n, m: Option<&ModInfo>) {
    let Some(id) = m.and_then(crate::app::changelog_id_of) else {
        return;
    };
    if ui.button(t.get(TranslationKey::ModsCtxChangelog)).clicked() {
        open_changelog_window(ui.ctx(), &id);
        ui.close();
    }
}

/// Context menu item with several mods selected: all of them in the Workshop tab.
fn open_selected_in_workshop_item(ui: &mut Ui, t: crate::i18n::I18n, lists: ModLists) {
    if lists.selected.len() < 2 {
        return;
    }
    let ids = selected_workshop_ids(&lists);
    if ids.is_empty() {
        return;
    }
    let label = t
        .get(TranslationKey::ModsCtxOpenSelectedWorkshop)
        .replace("{}", &ids.len().to_string());
    if ui.button(label).clicked() {
        open_many_in_workshop_tab(ui.ctx(), ids);
        ui.close();
    }
}

/// Context menu items that remove mods: this mod, or every selected one when the row is
/// part of a selection. Never offered for Core and DLC; each asks for confirmation first.
/// - Workshop subscription: "Unsubscribe" (Steam removes the files), "Unsubscribe and delete".
///   A plain "delete" is not offered: Steam would download a subscribed mod again.
/// - Local mod: "Move to Recycle Bin".
/// - "Reinstall": a subscription, or a local copy named by its Workshop ID while SteamCMD
///   is on; the folder goes to the Recycle Bin and the mod is downloaded again.
fn remove_mods_items(
    ui: &mut Ui,
    t: crate::i18n::I18n,
    lists: &ModLists,
    pkg_id: &str,
    game_data: Option<&std::path::Path>,
    steamcmd: bool,
    out: &mut Option<(DeleteKind, Vec<String>)>,
) {
    let removable = |id: &str| lookup_mod(lists.index, lists.all, id).filter(|m| !is_official_content(m, game_data));
    let in_selection = lists.selected.len() > 1 && lists.selected.iter().any(|s| s.eq_ignore_ascii_case(pkg_id));
    let mods: Vec<&ModInfo> = if in_selection {
        lists.selected.iter().filter_map(|id| removable(id)).collect()
    } else {
        removable(pkg_id).into_iter().collect()
    };
    if mods.is_empty() {
        return;
    }
    let subscribed = mods.iter().filter(|m| m.steam_item_id.is_some()).count();
    let reinstallable = mods
        .iter()
        .filter(|m| !m.frozen && (m.steam_item_id.is_some() || (steamcmd && workshop_id_of(m).is_some())))
        .count();
    let ids: Vec<String> = mods.iter().map(|m| m.package_id.clone()).collect();
    // One mod: "Unsubscribe"; a selection: "Unsubscribe selected (N)", N = mods it applies to.
    let label = |single: TranslationKey, many: TranslationKey, n: usize| {
        if in_selection {
            t.get(many).replace("{}", &n.to_string())
        } else {
            t.get(single).to_string()
        }
    };
    let mut item = |ui: &mut Ui, text: String, kind: DeleteKind, danger: bool| {
        let color = if danger { THEME.accent_rose } else { THEME.text_primary };
        if ui.button(egui::RichText::new(text).color(color)).clicked() {
            *out = Some((kind, ids.clone()));
            ui.close();
        }
    };

    ui.separator();
    let freezable = mods.iter().filter(|m| crate::app::can_freeze(m)).count();
    let frozen = mods.iter().filter(|m| m.frozen).count();
    if freezable > 0 {
        let text = label(
            TranslationKey::ModsCtxFreeze,
            TranslationKey::ModsCtxFreezeSelected,
            freezable,
        );
        item(ui, text, DeleteKind::Freeze, false);
    }
    if frozen > 0 {
        let text = label(
            TranslationKey::ModsCtxUnfreeze,
            TranslationKey::ModsCtxUnfreezeSelected,
            frozen,
        );
        item(ui, text, DeleteKind::Unfreeze, false);
    }
    if reinstallable > 0 {
        let text = label(
            TranslationKey::ModsCtxReinstall,
            TranslationKey::ModsCtxReinstallSelected,
            reinstallable,
        );
        item(ui, text, DeleteKind::Reinstall, false);
    }
    if subscribed > 0 {
        let text = label(
            TranslationKey::ModsCtxUnsubscribe,
            TranslationKey::ModsCtxUnsubscribeSelected,
            subscribed,
        );
        item(ui, text, DeleteKind::Unsubscribe, true);
    }
    let delete_single = if subscribed > 0 {
        TranslationKey::ModsCtxUnsubscribeDelete
    } else {
        TranslationKey::ModsCtxDelete
    };
    let text = label(delete_single, TranslationKey::ModsCtxDeleteSelected, mods.len());
    item(ui, text, DeleteKind::Mods, true);
}

/// DLCs the mod requires (F9 of the plan): a tag per DLC, red when the DLC isn't installed.
fn dlc_badges(ui: &mut Ui, m: &ModInfo, all: &[ModInfo], t: crate::i18n::I18n) {
    for dlc in required_dlcs(m) {
        let installed = all.iter().any(|o| o.package_id.eq_ignore_ascii_case(dlc));
        let color = if installed {
            THEME.accent_purple
        } else {
            THEME.accent_rose
        };
        if let Some(resp) = tag_if_fits(ui, &dlc_name(dlc), color) {
            let key = if installed {
                TranslationKey::DlcBadgeHint
            } else {
                TranslationKey::DlcChipMissingHint
            };
            resp.on_hover_text(fmt(t.get(key), &[&dlc_name(dlc)]));
        }
    }
}

/// The name of a colour mark: the player's own, or the colour itself.
fn color_name(notes: &Notes, color: ModColor, t: crate::i18n::I18n) -> &str {
    notes.color_name(color).unwrap_or(t.get(color.key()))
}

fn color_of(color: ModColor) -> Color32 {
    let [r, g, b] = color.rgb();
    Color32::from_rgb(r, g, b)
}

/// The mod's colour mark (F9 of the plan): a small dot before its name.
fn color_dot(ui: &mut Ui, color: Option<ModColor>, notes: &Notes, t: crate::i18n::I18n) {
    if let Some(c) = color {
        ui.add(svg_icon(ICON_DOT, Vec2::splat(10.0), color_of(c)))
            .on_hover_text(color_name(notes, c, t));
    }
}

/// After the name of a mod the player wrote a note on; the note itself under the mouse.
fn note_mark(ui: &mut Ui, note: Option<&str>) {
    let Some(note) = note.filter(|_| fits(ui, 14.0)) else {
        return;
    };
    let mark = ui.add(svg_icon(ICON_NOTE, Vec2::splat(14.0), THEME.accent_cyan));
    mark.on_hover_ui(|ui| {
        ui.set_max_width(360.0);
        ui.add(egui::Label::new(note).wrap());
    });
}

/// What was chosen about the player's marks in the menu of a mod.
enum MarkAction {
    Color(Vec<String>, Option<ModColor>),
    Note(String),
    NameColors,
}

impl MarkAction {
    fn run(self, app: &mut App) {
        match self {
            MarkAction::Color(ids, color) => app.set_mod_color(&ids, color),
            MarkAction::Note(id) => app.write_note(&id),
            MarkAction::NameColors => app.naming_colors = true,
        }
    }
}

fn name_colors_label() -> &'static str {
    tr!("Назвать цвета…", "Name the colours…", "命名颜色…")
}

/// "Note" and the "Colour" submenu of a mod's menu. The colour is for this mod, or for every
/// selected one when the row is part of a selection.
fn marks_context_menu(
    ui: &mut Ui,
    t: crate::i18n::I18n,
    lists: &ModLists,
    pkg_id: &str,
    current: Option<ModColor>,
    notes: &Notes,
    out: &mut Option<MarkAction>,
) {
    if lookup_mod(lists.index, lists.all, pkg_id).is_some() && ui.button(tr!("Заметка…", "Note…", "备注…")).clicked()
    {
        *out = Some(MarkAction::Note(pkg_id.to_string()));
        ui.close();
    }
    let in_selection = lists.selected.len() > 1 && lists.selected.iter().any(|s| s.eq_ignore_ascii_case(pkg_id));
    let ids: Vec<String> = if in_selection {
        lists.selected.iter().cloned().collect()
    } else {
        vec![pkg_id.to_string()]
    };
    let title = if in_selection {
        fmt(t.get(TranslationKey::ModsCtxColorSelected), &[&ids.len().to_string()])
    } else {
        t.get(TranslationKey::ModsCtxColor).to_string()
    };
    ui.menu_button(title, |ui| {
        for c in ModColor::ALL {
            let text = egui::RichText::new(format!("●  {}", color_name(notes, c, t))).color(color_of(c));
            if ui.selectable_label(!in_selection && current == Some(c), text).clicked() {
                *out = Some(MarkAction::Color(ids.clone(), Some(c)));
                ui.close();
            }
        }
        ui.separator();
        if (in_selection || current.is_some()) && ui.button(t.get(TranslationKey::ModsCtxColorNone)).clicked() {
            *out = Some(MarkAction::Color(ids.clone(), None));
            ui.close();
        }
        if ui.button(name_colors_label()).clicked() {
            *out = Some(MarkAction::NameColors);
            ui.close();
        }
    });
}

/// The window where the player calls the colour marks by names of their own.
pub fn render_color_names(app: &mut App, ctx: &egui::Context) {
    if !app.naming_colors {
        return;
    }
    let t = app.i18n;
    let mut done = false;
    let title = tr!("Названия цветов", "Names of the colours", "颜色名称");
    let open = super::windows::dialog(ctx, "color_names", title, 320.0, |ui, _| {
        // As tall as a field from the start, so the dot before it is level with it.
        ui.spacing_mut().interact_size.y = 30.0;
        for color in ModColor::ALL {
            ui.horizontal(|ui| {
                ui.add(svg_icon(ICON_DOT, Vec2::splat(12.0), color_of(color)));
                let mut name = app.notes.color_name(color).unwrap_or_default().to_string();
                let field = egui::TextEdit::singleline(&mut name)
                    .hint_text(t.get(color.key()))
                    .margin(egui::Margin::symmetric(8, 6))
                    .char_limit(30)
                    .desired_width(f32::INFINITY);
                if ui.add(field).changed() {
                    app.name_color(color, &name);
                }
            });
        }
        ui.add_space(6.0);
        done |= primary_button(ui, tr!("Готово", "Done", "完成")).clicked();
    });
    app.naming_colors = open && !done;
}

/// What the chosen order of the available list sorts a mod by, for a muted tag in its row.
fn sort_value_text(app: &App, m: &ModInfo, t: crate::i18n::I18n) -> Option<String> {
    use crate::app::InactiveSort;
    let value = app.inactive_sort_value(m)?;
    Some(match app.inactive_sort {
        InactiveSort::Subscribers => fmt(t.get(TranslationKey::SortSubscribersValue), &[&value.to_string()]),
        InactiveSort::Size => crate::workshop_browse::human_size(value),
        InactiveSort::Updated | InactiveSort::Added => local_date(value),
        InactiveSort::Default | InactiveSort::Name => return None,
    })
}

/// Dragged rows are drawn faded, so it is clear what is being moved.
fn fade_row(ui: &Ui, rect: egui::Rect) {
    ui.painter()
        .rect_filled(rect, CornerRadius::same(6), THEME.bg_surface.gamma_multiply(0.65));
}

/// Width of the details strip on the right (the player can drag its edge).
const SIDE_DETAILS_W: f32 = 320.0;

/// Between the lists and the strip.
const SIDE_DETAILS_GAP: f32 = 12.0;
/// The narrowest strip.
const SIDE_DETAILS_MIN: f32 = 276.0;

/// The mod's details on the right, as a strip the full height of the tab, when the window
/// is wide enough for it and both lists; otherwise (or by its button) as a card under the
/// active list. Neither while they are in a window of their own.
fn render_mods_view_inner(app: &mut App, ui: &mut Ui) {
    use super::mod_card::Place;
    // What the two lists leave: the strip can't be dragged wider and push one of them out.
    let room = ui.available_width() - NARROW_MODS - SIDE_DETAILS_GAP;
    let fits = room >= SIDE_DETAILS_MIN;
    let side = app.is_details_panel_visible && app.ui_prefs.details_side && fits;
    if app.ui_prefs.card_window {
        return render_mods_main(app, ui, None);
    }
    if !side {
        return render_mods_main(app, ui, Some(if fits { Place::Below } else { Place::OnlyBelow }));
    }
    egui::Panel::right("mod_details_side")
        .resizable(true)
        .default_size(SIDE_DETAILS_W)
        .size_range(SIDE_DETAILS_MIN..=room.min(560.0))
        .show_separator_line(false)
        .frame(egui::Frame::NONE.inner_margin(egui::Margin {
            left: SIDE_DETAILS_GAP as i8,
            right: 0,
            top: 4,
            bottom: 4,
        }))
        // No scrolling of its own: the card stands to the bottom, only a long description
        // scrolls inside it.
        .show(ui, |ui| {
            unclip_edges(ui);
            // Exactly the strip's width: a mod with something too wide for it (a long name of
            // a dependency) can't hold the strip's edge or push the lists.
            let (rect, _) = ui.allocate_exact_size(ui.available_size(), egui::Sense::hover());
            let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            super::mod_card::render_card(app, &mut inside, Place::Side)
        });
    egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
        unclip_edges(ui);
        render_mods_main(app, ui, None)
    });
}

/// A panel inside the tab clips at its own edges, which cut the outer half of the 1 px frame
/// stroke of cards and buttons standing on them (the left edge of the toolbar, the right edge
/// of the details card). The tab's margin is around it, so a few pixels more are safe.
fn unclip_edges(ui: &mut Ui) {
    let clip = ui.clip_rect().expand2(Vec2::new(2.0, 0.0));
    ui.set_clip_rect(clip);
}

fn render_dependency_alert(app: &mut App, ui: &mut Ui) {
    let details_id = ui.make_persistent_id("dependency_alert_details");
    if !app.dependency_alert_shown() {
        ui.data_mut(|data| data.remove::<bool>(details_id));
        return;
    }

    let t = app.i18n;
    let report = &app.dependency_report;
    let missing = report.missing_count();
    let order = report.order_count();
    let incompatible = report.incompatible_count();
    let both_copies = report.both_copies().len();
    let auto_fix = report.auto_fixable();
    let mut counts: Vec<_> = [
        (missing, t.get(TranslationKey::DepMissing)),
        (report.disabled_count(), t.get(TranslationKey::DepDisabled)),
        (order, t.get(TranslationKey::DepWrongOrder)),
        (incompatible, t.get(TranslationKey::DepIncompatible)),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, label)| format!("{label}: {count}"))
    .collect();
    if both_copies > 0 {
        counts.push(crate::i18n::tr!(
            "Включены дважды: {}",
            "Enabled twice: {}",
            "重复启用：{}",
            both_copies
        ));
    }
    let loops = report.loop_list().len();
    if loops > 0 {
        counts.push(crate::i18n::tr!(
            "Нужны друг другу: {}",
            "Need each other: {}",
            "互相依赖：{}",
            loops
        ));
    }
    let hidden: usize = app.need_groups().iter().map(|g| g.mods.len()).sum();
    if hidden > 0 {
        counts.push(crate::i18n::tr!(
            "Не заработают без чужого кода: {}",
            "Won't work without another mod's code: {}",
            "缺少其他模组的代码而无法工作：{}",
            hidden
        ));
    }
    let summary = format!("{} · {}", t.get(TranslationKey::TabDependencies), counts.join(" · "));
    let downloadable = app.missing_dependency_workshop_ids().len();
    let has_details = missing + order + incompatible + both_copies + loops + hidden > 0;
    let mut details = ui.data_mut(|data| data.get_temp::<bool>(details_id));

    card_container(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.add(svg_icon(ICON_STATUS_WARNING, Vec2::splat(18.0), THEME.accent_amber));
            ui.label(egui::RichText::new(summary).color(THEME.accent_amber).strong());
            if auto_fix && secondary_button(ui, t.get(TranslationKey::BtnAutoFixDependencies)).clicked() {
                app.auto_fix_dependencies();
                details = app.dependency_alert_shown().then_some(true);
            }
            if has_details && (details.is_some() || !auto_fix) {
                let expanded = details == Some(true);
                let label = if expanded {
                    crate::i18n::tr!("Свернуть подробности", "Hide details", "收起详情")
                } else {
                    t.get(TranslationKey::SetsDetails)
                };
                if secondary_button(ui, label).clicked() {
                    details = Some(!expanded);
                }
            }
            if downloadable > 0 {
                let label = fmt(t.get(TranslationKey::DepDownloadMissing), &[&downloadable.to_string()]);
                if button_if(ui, !app.steam_busy(), Some(ICON_STEAM), &label, ButtonStyle::Secondary)
                    .on_hover_text(t.get(TranslationKey::DepDownloadMissingHint))
                    .clicked()
                {
                    app.download_missing_dependencies();
                }
            }
            if secondary_button(ui, t.get(TranslationKey::DepIgnore))
                .on_hover_text(t.get(TranslationKey::DepIgnoreHint))
                .clicked()
            {
                app.ignore_dependency_alert();
                details = None;
            }
        });
        if details == Some(true) && app.dependency_alert_shown() {
            let max_height = (ui.available_height() * 0.25).clamp(48.0, 144.0);
            egui::ScrollArea::vertical()
                .id_salt("dependency_alert_rows")
                .max_height(max_height)
                .auto_shrink([false, true])
                .show(ui, |ui| render_dependency_details(app, ui));
        }
    });
    ui.data_mut(|data| match details {
        Some(expanded) => {
            data.insert_temp(details_id, expanded);
        }
        None => data.remove::<bool>(details_id),
    });
    ui.add_space(4.0);
}

fn render_dependency_details(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    super::view_content::need_rows(app, ui);
    // Each incompatible pair, with a button to turn off either mod.
    let mut turn_off: Option<String> = None;
    for ((a_id, a_name), (b_id, b_name)) in app.dependency_report.incompatible_pairs().into_iter().take(5) {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
            ui.label(
                egui::RichText::new(fmt(t.get(TranslationKey::DepIncompatiblePair), &[&a_name, &b_name]))
                    .color(THEME.text_secondary)
                    .size(12.0),
            );
            for (id, name) in [(&a_id, &a_name), (&b_id, &b_name)] {
                if small_button(
                    ui,
                    &fmt(t.get(TranslationKey::DepTurnOff), &[&short_name(name, 28)]),
                    ButtonStyle::Secondary,
                )
                .on_hover_text(id.as_str())
                .clicked()
                {
                    turn_off = Some(id.clone());
                }
            }
        });
    }
    // Both copies of a mod on: the game itself turns the Workshop one off when it starts.
    for (steam_id, name) in app.dependency_report.both_copies().into_iter().take(5) {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
            ui.label(
                egui::RichText::new(crate::i18n::tr!(
                    "Включены обе копии «{}», из папки Mods и из Workshop: игра при запуске выключит копию из Workshop",
                    "Both copies of \"{}\" are on, from the Mods folder and from the Workshop: the game turns the Workshop one off when it starts",
                    "「{}」的两个副本都已启用（Mods 文件夹和创意工坊）：游戏启动时会关闭创意工坊副本",
                    name
                ))
                .color(THEME.text_secondary)
                .size(12.0),
            )
            .on_hover_text(steam_id.as_str());
            if small_button(
                ui,
                crate::i18n::tr!("Выключить копию из Workshop", "Turn the Workshop copy off", "关闭创意工坊副本"),
                ButtonStyle::Secondary,
            )
            .clicked()
            {
                turn_off = Some(steam_id.clone());
            }
        });
    }
    // Dependencies that aren't installed: auto-fix can't enable them. The player
    // installs the mod (the Workshop database finds some, button above) or turns off
    // the mod that needs it — often a translation of a mod that isn't in the list.
    let missing = app.dependency_report.missing_list();
    let mut find: Option<(Option<String>, String)> = None;
    for dep in missing.iter().take(5) {
        // The name the player can look up (About.xml, the Workshop database, else the ID);
        // the ID itself on hover.
        let required = dep.required_name(app.workshop_index.as_deref());
        let workshop_id = dep.required_info.workshop_id.clone().or_else(|| {
            app.workshop_index
                .as_ref()
                .and_then(|idx| idx.lookup(&dep.required_id, None))
                .map(str::to_string)
        });
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
            ui.label(
                egui::RichText::new(fmt(
                    t.get(TranslationKey::DepMissingPair),
                    &[&dep.dependent_name, &format!("«{required}»")],
                ))
                .color(THEME.text_secondary)
                .size(12.0),
            )
            .on_hover_text(format!("packageId: {}", dep.required_id));
            // About.xml names it, but not in full: the game itself says nothing about it.
            if dep.game_ignores {
                ui.label(
                    egui::RichText::new(crate::i18n::tr!(
                        "(игра это не проверяет)",
                        "(the game doesn't check this)",
                        "（游戏不检查此项）"
                    ))
                    .color(THEME.text_muted)
                    .size(12.0),
                )
                .on_hover_text(crate::i18n::tr!(
                    "В About.xml мода эта зависимость записана не полностью: нет названия, ссылки на Workshop или ссылки для скачивания. Такую зависимость игра пропускает и в своём списке модов не показывает. Мод она всё равно может требовать на деле.",
                    "The mod's About.xml doesn't name this dependency in full: it has no name, Workshop link or download link. The game skips such a dependency and doesn't show it in its mod list. The mod may need it all the same.",
                    "该模组的 About.xml 没有完整写出这个依赖：缺少名称、创意工坊链接或下载链接。游戏会跳过这样的依赖，也不会在模组列表中显示。但模组实际上可能仍然需要它。"
                ));
            }
            // On the Workshop: its page when the ID is known, else a search by the name.
            if small_button(
                ui,
                crate::i18n::tr!("Найти в Workshop", "Find on the Workshop", "在创意工坊中查找"),
                ButtonStyle::Secondary,
            )
            .clicked()
            {
                find = Some((workshop_id.clone(), required.to_string()));
            }
            if small_button(
                ui,
                &fmt(
                    t.get(TranslationKey::DepTurnOff),
                    &[&short_name(&dep.dependent_name, 28)],
                ),
                ButtonStyle::Secondary,
            )
            .on_hover_text(dep.dependent_id.as_str())
            .clicked()
            {
                turn_off = Some(dep.dependent_id.clone());
            }
        });
    }
    match find {
        Some((Some(id), _)) => open_in_workshop_tab(ui.ctx(), &id),
        Some((None, name)) => {
            app.workshop.search = name;
            app.current_tab = crate::app::AppTab::Workshop;
            app.search_workshop_tab();
        }
        None => {}
    }
    // Mods above a dependency they need: which ones, and a button that puts each right
    // after its dependency (the sort does it too, this is for the one pair).
    // A pair that came back after "Move after it", or mods that need each other, can't be put
    // right by moving: the manager says so and offers to stop warning about the pair.
    let order = app.dependency_report.order_list();
    let mut move_after: Option<(String, String)> = None;
    let mut hide_pair: Option<(String, String, String, String)> = None;
    let dont_show = crate::i18n::tr!("Больше не показывать", "Don't show again", "不再显示");
    let dont_show_hint = crate::i18n::tr!(
        "Порядок этих двух модов больше не будет проверяться, и это запомнится. Вернуть проверку можно в Настройках, «Порядок загрузки».",
        "The order of these two mods won't be checked any more, and this is remembered. Take it back in Settings, \"Load order\".",
        "将不再检查这两个模组的顺序，并会记住此选择。可在设置的“加载顺序”中恢复检查。"
    );
    for (dep_id, dep_name, req_id, req_name) in order.iter().take(5) {
        let goes_round = app.order_goes_round(dep_id, req_id);
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
            let text = if goes_round {
                crate::i18n::tr!(
                    "«{}» снова выше «{}»: перестановки ходят по кругу, этот порядок, похоже, не исправить",
                    "\"{}\" is above \"{}\" again: the moves go round in a circle, this order can't be put right, it seems",
                    "「{}」又在「{}」之上：调整在原地打转，这个顺序似乎无法修正",
                    dep_name,
                    req_name
                )
            } else {
                crate::i18n::tr!(
                    "«{}» стоит выше «{}», а должен грузиться после него",
                    "\"{}\" is above \"{}\" but has to load after it",
                    "「{}」在「{}」之上，但应在其后加载",
                    dep_name,
                    req_name
                )
            };
            ui.label(egui::RichText::new(text).color(THEME.text_secondary).size(12.0))
                .on_hover_text(format!(
                    "{dep_id} → {req_id}\n\n{}",
                    crate::i18n::tr!(
                        "Сама игра порядок зависимостей не проверяет, только loadAfter и loadBefore. Но мод, загруженный раньше того, что ему нужно, часто работает с ошибками.",
                        "The game itself doesn't check the order of dependencies, only loadAfter and loadBefore. But a mod loaded before what it needs often runs into errors.",
                        "游戏本身不检查前置的顺序，只检查 loadAfter 和 loadBefore。但先于其前置加载的模组常常会出错。"
                    )
                ));
            if !goes_round
                && small_button(
                    ui,
                    crate::i18n::tr!("Поставить после", "Move after it", "移到其后"),
                    ButtonStyle::Secondary,
                )
                .clicked()
            {
                move_after = Some((dep_id.clone(), req_id.clone()));
            }
            if small_button(ui, dont_show, ButtonStyle::Secondary)
                .on_hover_text(dont_show_hint)
                .clicked()
            {
                hide_pair = Some((dep_id.clone(), dep_name.clone(), req_id.clone(), req_name.clone()));
            }
        });
    }
    for (a_id, a_name, b_id, b_name) in app.dependency_report.loop_list().into_iter().take(5) {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
            ui.label(
                egui::RichText::new(crate::i18n::tr!(
                    "«{}» и «{}» нужны друг другу: каждый не может грузиться после другого, переставлять их бесполезно",
                    "\"{}\" and \"{}\" need each other: each can't load after the other, moving them doesn't help",
                    "「{}」和「{}」互相依赖：不可能各自都在对方之后加载，调整顺序没有用",
                    a_name,
                    b_name
                ))
                .color(THEME.text_secondary)
                .size(12.0),
            )
            .on_hover_text(format!(
                "{a_id} ⇄ {b_id}\n\n{}",
                crate::i18n::tr!(
                    "В About.xml каждый из них записан зависимостью другого, напрямую или через другие включённые моды. Игра порядок зависимостей не проверяет: их порядок решают loadAfter и loadBefore модов, по ним же сортирует менеджер.",
                    "Each one's About.xml lists the other as a dependency, straight away or through other enabled mods. The game doesn't check the order of dependencies: the mods' loadAfter and loadBefore decide it, and the manager sorts by them too.",
                    "它们的 About.xml 互相把对方列为依赖（直接或通过其他已启用的模组）。游戏不检查依赖的顺序：顺序由模组的 loadAfter 和 loadBefore 决定，管理器也按它们排序。"
                )
            ));
            if small_button(ui, dont_show, ButtonStyle::Secondary)
                .on_hover_text(dont_show_hint)
                .clicked()
            {
                hide_pair = Some((a_id.clone(), a_name.clone(), b_id.clone(), b_name.clone()));
            }
        });
    }
    if let Some((dep_id, req_id)) = move_after {
        app.move_mod_after(&dep_id, &req_id);
    }
    if let Some((a_id, a_name, b_id, b_name)) = hide_pair {
        app.ignore_order_for_good(&a_id, &a_name, &b_id, &b_name);
    }
    if missing.len() > 5 {
        ui.label(
            egui::RichText::new(fmt(
                t.get(TranslationKey::DepMoreMissing),
                &[&(missing.len() - 5).to_string()],
            ))
            .color(THEME.text_muted)
            .size(12.0),
        );
    }
    if let Some(id) = turn_off {
        app.deactivate_mod(&id);
    }
}

/// Toolbar, filters and the two lists. `card`: the details go under the active list; `None`
/// while they are in the strip on the right or in their own window.
fn render_mods_main(app: &mut App, ui: &mut Ui, card: Option<super::mod_card::Place>) {
    let t = app.i18n;
    // A press on a name starts the drag of the row; as selectable text it would mark the names
    // of both lists instead.
    ui.style_mut().interaction.selectable_labels = false;
    // The tab's own width, taken before anything is drawn: a row that comes out too wide
    // makes `available_width` larger afterwards, and the lists would then run past the edge.
    let full_width = ui.available_width();

    // Toolbar: secondary "Auto-Sort", primary "Save Order", amber "● unsaved", library actions, search.
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        const GAP: f32 = 8.0;
        const SEARCH_MIN: f32 = 160.0;
        ui.spacing_mut().item_spacing.x = GAP;

        // What fits in a narrow window: first the library buttons lose their labels
        // (the label stays as a tooltip), then the search field becomes a magnifier button.
        let unsaved = app.has_unsaved_changes();
        let unsaved_text = crate::i18n::tr!("● не сохранено", "● unsaved", "● 未保存");
        let scanning = app.is_rescanning();
        let available_filtered = app.available_mods_filtered();
        let active_filtered = app.active_mods_filtered();
        let mut library: Vec<(egui::ImageSource<'static>, &str)> = vec![
            (ICON_REFRESH, t.get(TranslationKey::BtnRescanMods)),
            if available_filtered {
                (ICON_CHECK_ALL, t.get(TranslationKey::BtnEnableShown))
            } else {
                (ICON_CHECK_ALL, t.get(TranslationKey::BtnEnableAll))
            },
            if active_filtered {
                (ICON_X_ALL, t.get(TranslationKey::BtnDisableShown))
            } else {
                (ICON_X_ALL, t.get(TranslationKey::BtnDisableAll))
            },
            (ICON_STEAM, t.get(TranslationKey::UpdatesBtn)),
        ];
        let checking_updates = app.checking_mod_updates();
        if !app.is_details_panel_visible {
            library.push((ICON_INFO, t.get(TranslationKey::ModsBtnInfoPanel)));
        }
        let mut fixed = styled_button_width(ui, true, t.get(TranslationKey::BtnAutoSort))
            + styled_button_width(ui, true, t.get(TranslationKey::BtnSaveConfig))
            + 2.0 * GAP;
        if unsaved {
            fixed += ui
                .painter()
                .layout_no_wrap(
                    unsaved_text.to_string(),
                    egui::FontId::proportional(12.0),
                    Color32::WHITE,
                )
                .size()
                .x
                + GAP;
        }
        if scanning {
            fixed += 16.0 + GAP;
        }
        // Undo button (item 23 of the plan) while there is something to undo.
        let can_undo = app.can_undo();
        if can_undo {
            fixed += styled_button_width(ui, true, "") + GAP;
        }
        let full: f32 = library
            .iter()
            .map(|(_, text)| styled_button_width(ui, true, text) + GAP)
            .sum();
        let icons_only = library.len() as f32 * (styled_button_width(ui, true, "") + GAP);
        let avail = ui.available_width();
        let compact = fixed + full + SEARCH_MIN > avail;
        let used = fixed + if compact { icons_only } else { full };
        let search_as_button = avail - used < SEARCH_MIN;
        // Narrowest: Auto-Sort and Save Order become icons too (their names on hover).
        let main_icons = compact && used + styled_button_width(ui, true, "") > avail;
        let sort_label = t.get(TranslationKey::BtnAutoSort);
        let save_label = t.get(TranslationKey::BtnSaveConfig);

        let sort = secondary_button_icon(ui, ICON_SORT, if main_icons { "" } else { sort_label });
        if if main_icons {
            sort.on_hover_text(sort_label)
        } else {
            sort
        }
        .clicked()
        {
            app.sort_active_mods();
        }

        let save = primary_button_icon(ui, ICON_SAVE, if main_icons { "" } else { save_label });
        super::guide::mark(ui, super::guide::Place::SaveOrder, save.rect);
        if if main_icons {
            save.on_hover_text(save_label)
        } else {
            save
        }
        .clicked()
        {
            app.save_config();
        }
        if unsaved {
            ui.label(egui::RichText::new(unsaved_text).color(THEME.accent_amber).size(12.0))
                .on_hover_text(crate::i18n::tr!(
                    "Порядок модов отличается от ModsConfig.xml. Нажмите «Сохранить порядок», чтобы игра его увидела.",
                    "The load order differs from ModsConfig.xml. Press \"Save Order\" so the game sees it.",
                    "加载顺序与 ModsConfig.xml 不同。请点击「保存排序」让游戏使用它。"
                ));
        }
        if can_undo
            && secondary_button_icon(ui, ICON_UNDO, "")
                .on_hover_text(t.get(TranslationKey::UndoBtnHint))
                .clicked()
        {
            app.undo_active();
        }

        for (i, (icon, text)) in library.iter().enumerate() {
            let label = if compact { "" } else { *text };
            let busy = (i == 0 && scanning) || (i == 3 && checking_updates);
            let clicked = ui
                .add_enabled_ui(!busy, |ui| {
                    let resp = secondary_button_icon(ui, icon.clone(), label);
                    let shown_only = (i == 1 && available_filtered) || (i == 2 && active_filtered);
                    let hint = if i == 3 {
                        t.get(TranslationKey::UpdatesBtnHint)
                    } else if shown_only {
                        t.get(TranslationKey::BtnShownHint)
                    } else {
                        *text
                    };
                    if compact || i == 3 || shown_only {
                        resp.on_hover_text(hint)
                    } else {
                        resp
                    }
                    .clicked()
                })
                .inner;
            if busy {
                ui.spinner();
            }
            if clicked {
                match i {
                    0 => app.rescan_mods(),
                    1 => app.activate_all_mods(),
                    2 => app.deactivate_all_mods(),
                    3 => app.check_mod_updates(),
                    _ => {
                        app.is_details_panel_visible = true;
                    }
                }
            }
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let placeholder = t.get(TranslationKey::SearchPlaceholder);
            if !search_as_button {
                let w = ui.available_width().clamp(SEARCH_MIN, 264.0);
                search_input_width(ui, &mut app.mod_search_query, placeholder, w);
                return;
            }
            // Narrow window: a magnifier opens the search field below it; lit while a search is active.
            let style = if app.mod_search_query.trim().is_empty() {
                ButtonStyle::Secondary
            } else {
                ButtonStyle::Selected
            };
            let resp = styled_button(ui, Some(ICON_SEARCH), "", style).on_hover_text(placeholder);
            egui::Popup::from_toggle_button_response(&resp)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    ui.set_min_width(240.0);
                    // Ready to type in as soon as it opens.
                    if resp.clicked() {
                        focus_next_search(ui.ctx());
                    }
                    search_input_width(ui, &mut app.mod_search_query, placeholder, 240.0);
                });
        });
    });

    ui.add_space(8.0);

    render_dependency_alert(app, ui);

    // Duplicate copies of the same mod (e.g. Workshop + game Mods folder); ones the player
    // ignored stay hidden while they have the same copies.
    let shown_dups = app.shown_duplicates();
    let mut ignore_dup: Option<String> = None;
    if !shown_dups.is_empty() {
        card_container(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add(svg_icon(ICON_STATUS_DUPLICATE, Vec2::splat(18.0), THEME.accent_amber));
                ui.label(
                    egui::RichText::new(fmt(
                        t.get(TranslationKey::ModsDuplicatesTitle),
                        &[&shown_dups.len().to_string()],
                    ))
                    .color(THEME.accent_amber)
                    .strong(),
                );
            });
            for dup in &shown_dups {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(format!("{} ({})", dup.name, dup.package_id))
                            .color(THEME.text_primary)
                            .size(12.0),
                    );
                    if small_button(ui, t.get(TranslationKey::DuplicatesIgnore), ButtonStyle::Secondary)
                        .on_hover_text(t.get(TranslationKey::DuplicatesIgnoreHint))
                        .clicked()
                    {
                        ignore_dup = Some(dup.package_id.clone());
                    }
                });
                copy_folders(ui, dup);
            }
        });
        ui.add_space(4.0);
    }
    if let Some(id) = ignore_dup {
        app.ignore_duplicate(&id);
    }

    super::view_updated::updated_line(app, ui);
    render_version_issues(app, ui);

    // Narrow window: one list at a time, with a switch between them; the "Filters" button
    // shares its row.
    if ui.available_width() < NARROW_MODS {
        let active: std::collections::HashSet<String> = app.active_mods.iter().map(|s| s.to_lowercase()).collect();
        let available = app
            .all_mods
            .iter()
            .filter(|m| !active.contains(&m.package_id.to_lowercase()))
            .count();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let active_count = app.active_mods.len();
            if chip(
                ui,
                None,
                t.get(TranslationKey::ModsShowAvailable),
                available,
                !app.mods_show_active,
            )
            .clicked()
            {
                app.mods_show_active = false;
            }
            if chip(
                ui,
                None,
                t.get(TranslationKey::ModsShowActive),
                active_count,
                app.mods_show_active,
            )
            .clicked()
            {
                app.mods_show_active = true;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                filters_toggle(app, ui)
            });
        });
        ui.add_space(6.0);
        render_category_filter(app, ui, true);
        ui.add_space(6.0);
        let width = ui.available_width();
        let height = ui.available_height();
        super::guide::mark(ui, super::guide::Place::Lists, ui.available_rect_before_wrap());
        if app.mods_show_active {
            // A short window gives the space to the list; the details card opens from
            // the toolbar's info button.
            let details_fit = height > 420.0;
            panel_card(ui, width, height, |ui| render_active_panel(app, ui, details_fit, card));
        } else {
            panel_card(ui, width, height, |ui| render_inactive_mods_column(app, ui));
        }
        return;
    }

    render_category_filter(app, ui, false);
    ui.add_space(12.0);

    // Two panels side by side with a 16 px gap: available mods | active mods (+ details card).
    let gap = 16.0;
    let both = (full_width.min(ui.available_width()) - gap).max(2.0 * LIST_MIN);
    let left = list_width(both, app.ui_prefs.list_split);
    let total_height = ui.available_height();

    let top = ui.cursor().min;
    super::guide::mark(ui, super::guide::Place::Lists, ui.available_rect_before_wrap());
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        panel_card(ui, left, total_height, |ui| render_inactive_mods_column(app, ui));
        panel_card(ui, both - left, total_height, |ui| {
            render_active_panel(app, ui, true, card)
        });
    });
    let between = egui::Rect::from_min_size(egui::pos2(top.x + left, top.y), Vec2::new(gap, total_height));
    split_handle(app, ui, between, both);
}

/// The narrowest either list gets.
const LIST_MIN: f32 = 300.0;

/// The width of the available list when the two share `both`, and it has `share` of it.
fn list_width(both: f32, share: f32) -> f32 {
    (both * share).floor().clamp(LIST_MIN, (both - LIST_MIN).max(LIST_MIN))
}

/// The gap between the lists: dragged, it makes one wider at the cost of the other; a double
/// click makes them equal again.
fn split_handle(app: &mut App, ui: &mut Ui, between: egui::Rect, both: f32) {
    let grip = ui
        .interact(
            between,
            egui::Id::unique("mods_list_split"),
            egui::Sense::click_and_drag(),
        )
        .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
    if grip.hovered() || grip.dragged() {
        let color = if grip.dragged() {
            THEME.accent_cyan
        } else {
            THEME.border_strong
        };
        ui.painter()
            .vline(between.center().x, between.y_range(), Stroke::new(1.0_f32, color));
    }
    if grip.dragged() {
        if let Some(at) = grip.interact_pointer_pos() {
            let left = at.x - (between.left() - list_width(both, app.ui_prefs.list_split)) - between.width() / 2.0;
            app.ui_prefs.list_split = list_width(both, left / both) / both;
        }
    }
    if grip.double_clicked() {
        app.ui_prefs.list_split = 0.5;
    }
    if grip.drag_stopped() || grip.double_clicked() {
        let _ = app.ui_prefs.save();
    }
}

/// Below this width the Mods tab shows one list at a time. In narrower columns than these the
/// rows shorten the names and the headers their search.
const NARROW_MODS: f32 = 648.0;
/// Below this width the category chips fold behind a "Filters" button.
const NARROW_FILTERS: f32 = 900.0;

/// The active list with the details card at its bottom (`card`: the details aren't in the
/// strip on the right). The card gets at most 55% of the height, 40% in a short window
/// (`details_fit` false), and scrolls, so the list stays usable.
fn render_active_panel(app: &mut App, ui: &mut Ui, details_fit: bool, card: Option<super::mod_card::Place>) {
    // Details card takes exactly its own height at the bottom; the list gets the rest.
    // In a short window the summary (no mod selected) isn't worth the space.
    let wanted = app.is_details_panel_visible && (details_fit || app.selected_mod_id.is_some());
    if let Some(place) = card.filter(|_| wanted) {
        let panel = egui::Panel::bottom("mod_details_card")
            .frame(egui::Frame::NONE.inner_margin(egui::Margin::same(8)))
            .show_separator_line(false)
            .resizable(false);
        let share = if details_fit { 0.55 } else { 0.4 };
        let max_h = (ui.available_height() * share).max(90.0);
        panel.max_size(max_h).show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("mod_details_scroll")
                // Leave the panel's own margins out, so the card never covers the list.
                .max_height(max_h - 24.0)
                // A panel has the height its content had in the last frame: without this the
                // scroll area would fit itself into that, and the card would never grow.
                .min_scrolled_height(max_h - 24.0)
                .show(ui, |ui| super::mod_card::render_card(app, ui, place));
        });
    }
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show(ui, |ui| render_active_mods_column(app, ui));
}

/// Panel card: panel color, subtle border, 6 px corners, fixed size.
fn panel_card(ui: &mut Ui, width: f32, height: f32, add_contents: impl FnOnce(&mut Ui)) {
    // The card takes exactly its rect: content that comes out too wide is cut inside it
    // and can't push the next card (or its own frame) past the window.
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    // The card and its content are cut at the card's edge, so nothing too wide can spill onto
    // the next card.
    child.set_clip_rect(rect.expand(1.0).intersect(ui.clip_rect()));
    egui::Frame {
        inner_margin: egui::Margin::ZERO,
        ..raised_frame(8)
    }
    .show(&mut child, |ui| {
        ui.set_width(width - 2.0);
        ui.set_height(height - 2.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        add_contents(ui);
    });
    paint_top_highlight(&child, rect, 8);
}

/// 48 px panel header: title + muted count on the left, `right` content on the right.
fn panel_header(ui: &mut Ui, title: &str, count: usize, right: impl FnOnce(&mut Ui)) {
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(16, 0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_height(48.0);
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(egui::RichText::new(title).color(THEME.text_primary).size(13.0));
                ui.label(
                    egui::RichText::new(count.to_string())
                        .color(THEME.text_muted)
                        .size(12.0),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), right);
            });
        });
}

/// Thin muted line under a list: `left` text and optional `right` text.
fn panel_footer(
    ui: &mut Ui,
    top_border: bool,
    icon: Option<egui::ImageSource<'static>>,
    left: &str,
    right: Option<&str>,
) {
    let rect = ui.available_rect_before_wrap();
    if top_border {
        ui.painter()
            .hline(rect.x_range(), rect.top(), Stroke::new(1.0_f32, THEME.border_subtle));
    }
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(16, 0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_height(if top_border { 48.0 } else { 28.0 });
                ui.spacing_mut().item_spacing.x = 8.0;
                if let Some(icon) = icon {
                    ui.add(svg_icon(icon, Vec2::splat(16.0), THEME.text_muted));
                }
                // The right text first, then the left one in what is left, cut with "…" (whole
                // on hover): a long hint must not widen the card past its edge.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(right) = right {
                        ui.label(egui::RichText::new(right).color(THEME.text_muted).size(12.0));
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(egui::RichText::new(left).color(THEME.text_muted).size(12.0)).truncate(),
                        );
                    });
                });
            });
        });
}

/// A list row: lighter when selected, green when related to the selected mod, a little
/// lighter under the cursor (the whole row is clickable).
pub(crate) fn mod_row_frame(selected: bool, related: bool, hovered: bool) -> egui::Frame {
    let (fill, stroke) = if selected {
        (THEME.bg_surface_hover, Stroke::NONE)
    } else if related {
        (
            super::theme::mix(THEME.bg_card, THEME.accent_emerald, 0.14),
            Stroke::new(1.0_f32, super::theme::mix(THEME.bg_card, THEME.accent_emerald, 0.6)),
        )
    } else if hovered {
        (
            super::theme::mix(THEME.bg_card, THEME.bg_surface_hover, 0.55),
            Stroke::NONE,
        )
    } else {
        (THEME.bg_card, Stroke::NONE)
    };
    egui::Frame {
        inner_margin: egui::Margin::symmetric(8, 5),
        outer_margin: egui::Margin::symmetric(0, 1),
        corner_radius: CornerRadius::same(6),
        shadow: egui::epaint::Shadow::NONE,
        fill,
        stroke,
    }
}

/// Green badge on a mod related to the selected one: what it is to it.
fn relation_badge(ui: &mut Ui, relation: Option<&crate::relations::Relation>, t: crate::i18n::I18n) {
    use crate::relations::Relation;
    let Some(r) = relation else { return };
    let (label, hint) = match r {
        Relation::Translation => (TranslationKey::RelTranslation, TranslationKey::RelTranslationHint),
        Relation::Addon => (TranslationKey::RelAddon, TranslationKey::RelAddonHint),
        Relation::Original => (TranslationKey::RelOriginal, TranslationKey::RelOriginalHint),
        Relation::Dependency => (TranslationKey::RelDependency, TranslationKey::RelDependencyHint),
        Relation::Dependent => (TranslationKey::RelDependent, TranslationKey::RelDependentHint),
    };
    if let Some(resp) = tag_if_fits(ui, t.get(label), THEME.accent_emerald) {
        resp.on_hover_text(t.get(hint));
    }
}

fn paint_selection_bar(ui: &Ui, row: egui::Rect) {
    let bar = egui::Rect::from_min_max(
        egui::pos2(row.min.x, row.center().y - 11.0),
        egui::pos2(row.min.x + 3.0, row.center().y + 11.0),
    );
    ui.painter().rect_filled(bar, CornerRadius::same(2), THEME.accent_cyan);
}

/// Mod name in a list row: clickable, takes at most ~60% of the row so badges keep room,
/// and a long name ends with "…" (full name on hover) instead of being cut mid-letter.
fn mod_name_label(ui: &mut Ui, text: egui::RichText) -> egui::Response {
    let max_width = (ui.available_width() * 0.6).max(80.0);
    ui.scope(|ui| {
        ui.set_max_width(max_width);
        ui.add(egui::Label::new(text).truncate().sense(egui::Sense::click()))
    })
    .inner
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Width reserved at the right edge of a row for its buttons (24 px boxes, 4 px gaps, scrollbar room).
const ACTIVE_ROW_BUTTONS_WIDTH: f32 = 3.0 * 24.0 + 2.0 * 4.0 + 8.0 + 4.0;
const INACTIVE_ROW_BUTTONS_WIDTH: f32 = 24.0 + 8.0 + 4.0;

/// Where a row's button slot starts and ends.
struct RowSplit {
    right_x: f32,
    max_x: f32,
}

/// Splits a row: returns a child UI for the content (clipped before the button slot, so a long
/// name or many badges can never run under the buttons) and the position of the slot.
fn split_row(ui: &mut Ui, buttons_width: f32) -> (Ui, RowSplit) {
    let full = ui.available_rect_before_wrap();
    let right_x = (full.max.x - buttons_width).max(full.min.x);
    // Every row is as tall as its tallest possible content, see `row_content_height`.
    let bottom = full.max.y.max(full.min.y + row_content_height(ui));
    let left_rect = egui::Rect::from_min_max(full.min, egui::pos2(right_x - 4.0, bottom));
    let mut left = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(left_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let mut clip = ui.clip_rect();
    clip.max.x = clip.max.x.min(right_x - 4.0);
    left.set_clip_rect(clip);
    (
        left,
        RowSplit {
            right_x,
            max_x: full.max.x,
        },
    )
}

/// Reserves the content area in the row (never wider than its slot) and returns the rect
/// for the buttons, as tall as the content.
fn finish_row(ui: &mut Ui, left: &Ui, split: &RowSplit) -> egui::Rect {
    let used = left.min_rect();
    // The whole slot, not only what was drawn in it: a row without badges is as tall as
    // a row with them.
    let top = used.min.y.min(left.max_rect().min.y);
    let bottom = used.max.y.max(left.max_rect().max.y);
    let content = egui::Rect::from_min_max(egui::pos2(used.min.x, top), egui::pos2(split.right_x - 4.0, bottom));
    ui.allocate_rect(content, egui::Sense::hover());
    egui::Rect::from_min_max(egui::pos2(split.right_x, top), egui::pos2(split.max_x, bottom))
}

/// Height of a list row's content: the buttons (24) or a badge, whichever is taller with
/// the current font. Rows of different heights make a long list shake at its end:
/// `show_rows` works from one height for all rows, so the list's length would change with
/// the rows in view, the scroll position be clamped, other rows come into view, and so on.
pub(crate) fn row_content_height(ui: &Ui) -> f32 {
    badge_height(ui).max(24.0).ceil()
}

/// The row height `show_rows` uses next frame. A measurement that differs by a fraction
/// of a pixel is left alone, so the list's length can't flicker between two values.
fn settled_row_height(current: f32, measured: Option<f32>) -> f32 {
    match measured {
        Some(h) if (h - current).abs() > 0.5 => h,
        _ => current,
    }
}

/// Average height of the rows just drawn (without item spacing), for `ScrollArea::show_rows`.
/// Rows get taller with a bigger font, so the height is measured instead of hard-coded.
fn measure_row_height(ui: &Ui, rows_top: f32, rows_count: usize) -> Option<f32> {
    if rows_count == 0 {
        return None;
    }
    let total = ui.cursor().top() - rows_top;
    let per_row = total / rows_count as f32 - ui.spacing().item_spacing.y;
    (per_row > 8.0).then_some(per_row)
}

/// Hard problems of the active list for the installed game (Prepatcher / old Harmony on 1.7)
/// plus a calm one-line summary of mods that don't declare the current version.
fn render_version_issues(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    let game_mm = app.steam_paths.game_major_minor();
    let issues = crate::version_check::active_list_issues(
        &app.active_mods,
        &app.all_mods,
        app.steam_paths.engine,
        game_mm.as_deref(),
    );
    let unsupported = app
        .active_mods
        .iter()
        .filter_map(|id| lookup_mod(&app.mod_index, &app.all_mods, id))
        .filter(|m| crate::version_check::supports_version(m, game_mm.as_deref()) == Some(false))
        .count();

    // Optimizer DDS stored the wrong way up: upside down in the game
    // until flipped or rolled back on the Optimizer tab.
    let leftover = app.optimizer.wrong_orientation;
    if leftover > 0 {
        let mut open = false;
        card_container(ui, |ui| {
            // Button at the right edge first, so the text gets the rest of the width and wraps in it.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                open = secondary_button(ui, t.get(TranslationKey::ModsOpenOptimizer)).clicked();
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(svg_icon(ICON_STATUS_ERROR, Vec2::splat(18.0), THEME.accent_rose));
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(
                                t.get(TranslationKey::ModsLeftoverDds)
                                    .replace("{}", &leftover.to_string()),
                            )
                            .color(THEME.accent_rose)
                            .strong(),
                        )
                        .wrap(),
                    );
                });
            });
        });
        ui.add_space(4.0);
        if open {
            app.current_tab = crate::app::AppTab::Optimizer;
        }
    }

    if !issues.is_empty() {
        card_container(ui, |ui| {
            for issue in &issues {
                let text = match issue {
                    crate::version_check::VersionIssue::PrepatcherOnWaylith => t.get(TranslationKey::VersionPrepatcher),
                    crate::version_check::VersionIssue::HarmonyNotUpdated => t.get(TranslationKey::VersionHarmony),
                };
                ui.horizontal(|ui| {
                    ui.add(svg_icon(ICON_STATUS_ERROR, Vec2::splat(18.0), THEME.accent_rose));
                    ui.add(egui::Label::new(egui::RichText::new(text).color(THEME.accent_rose).strong()).wrap());
                });
            }
        });
        ui.add_space(4.0);
    }
    if unsupported > 0 {
        if let Some(mm) = game_mm.as_deref() {
            ui.horizontal(|ui| {
                ui.add(svg_icon(ICON_INFO, Vec2::splat(14.0), THEME.text_muted));
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(fmt(
                            t.get(TranslationKey::ModsVersionSummary),
                            &[mm, &unsupported.to_string()],
                        ))
                        .color(THEME.text_muted)
                        .size(12.0),
                    )
                    .wrap(),
                );
            });
            ui.add_space(2.0);
        }
    }
}

/// Muted "up to 1.6" badge for a mod that doesn't declare the installed game version.
/// `workshop`: the last update check, which knows whether the Workshop copy does.
pub(crate) fn version_badge(
    ui: &mut Ui,
    m: &ModInfo,
    game_mm: Option<&str>,
    workshop: Option<&crate::mod_updates::UpdateReport>,
    t: crate::i18n::I18n,
) {
    if crate::version_check::supports_version(m, game_mm) != Some(false) {
        return;
    }
    let newest = crate::version_check::newest_supported(m).unwrap_or_default();
    if let Some(resp) = tag_if_fits(
        ui,
        &fmt(t.get(TranslationKey::ModsVersionBadge), &[&newest]),
        THEME.accent_amber,
    ) {
        let game = game_mm.unwrap_or("?");
        let mut hint = fmt(t.get(TranslationKey::ModsVersionHint), &[game]);
        // The last update check found no version for this game in the Workshop either.
        if let Some(&updated) = workshop.and_then(|r| r.not_for_game.get(&m.package_id.to_lowercase())) {
            hint.push('\n');
            hint.push_str(&fmt(
                t.get(TranslationKey::ModsVersionWorkshopHint),
                &[game, &local_date_time(updated)],
            ));
        }
        resp.on_hover_text(hint);
    }
}

/// "Not in the Workshop" badge: the last update check didn't find the mod there any more.
fn gone_badge(ui: &mut Ui, m: &ModInfo, workshop: Option<&crate::mod_updates::UpdateReport>, t: crate::i18n::I18n) {
    if !workshop.is_some_and(|r| r.gone.contains_key(&m.package_id.to_lowercase())) {
        return;
    }
    if let Some(resp) = tag_if_fits(ui, t.get(TranslationKey::ModsGoneBadge), THEME.accent_rose) {
        let hint = if m.frozen {
            TranslationKey::ModsGoneFrozenHint
        } else {
            TranslationKey::ModsGoneHint
        };
        resp.on_hover_text(t.get(hint));
    }
}

/// "Frozen" badge: the user keeps this version of the mod (`freeze.rs`).
fn frozen_badge(ui: &mut Ui, m: &ModInfo, t: crate::i18n::I18n) {
    if !m.frozen {
        return;
    }
    if let Some(resp) = tag_if_fits(ui, t.get(TranslationKey::ModsFrozenBadge), THEME.accent_cyan) {
        resp.on_hover_text(t.get(TranslationKey::ModsFrozenHint));
    }
}

/// Sky-blue "update" badge: the Workshop has a newer version of the mod.
fn update_badge(
    ui: &mut Ui,
    update: Option<&crate::mod_updates::ModUpdate>,
    t: crate::i18n::I18n,
    clickable: bool,
) -> bool {
    let Some(u) = update else { return false };
    let text = if u.newer_supports_game {
        t.get(TranslationKey::UpdatesBadgeVersion)
    } else {
        t.get(TranslationKey::UpdatesBadge)
    };
    let Some(resp) = tag_if_fits(ui, text, THEME.accent_info) else {
        return false;
    };
    let mut hint = fmt(
        t.get(TranslationKey::UpdatesBadgeHint),
        &[&local_date_time(u.remote_time)],
    );
    if u.estimated {
        hint.push('\n');
        hint.push_str(t.get(TranslationKey::UpdatesEstimated));
    }
    if clickable {
        hint.push('\n');
        hint.push_str(t.get(TranslationKey::UpdatesClickHint));
        resp.interact(egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(hint)
            .clicked()
    } else {
        resp.on_hover_text(hint);
        false
    }
}

/// The "Filters" button of a narrow window: opens or folds the chips; lit when a filter is on.
fn filters_toggle(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    let selected = app.category_filter.len()
        + app.color_filter.len()
        + app.dlc_filter.len()
        + usize::from(app.filter_updates)
        + usize::from(app.filter_no_version)
        + usize::from(app.filter_local)
        + usize::from(app.filter_workshop);
    let label = if selected > 0 {
        format!("{} · {}", t.get(TranslationKey::ModsFiltersBtn), selected)
    } else {
        t.get(TranslationKey::ModsFiltersBtn).to_string()
    };
    let style = if selected > 0 || app.show_filter_chips {
        ButtonStyle::Selected
    } else {
        ButtonStyle::Secondary
    };
    if styled_button(ui, None, &label, style)
        .on_hover_text(t.get(TranslationKey::ModsFiltersHint))
        .clicked()
    {
        app.show_filter_chips = !app.show_filter_chips;
    }
}

/// T2: the modpack translation search found a translation for this mod (not subscribed yet).
/// Returns whether it was clicked (opens the results on the Translations tab).
fn translation_badge(
    ui: &mut Ui,
    title: Option<&String>,
    lang: crate::models::TranslationTargetLang,
    t: crate::i18n::I18n,
) -> bool {
    let Some(title) = title else { return false };
    let Some(resp) = tag_if_fits(
        ui,
        &fmt(t.get(TranslationKey::TransHintBadge), &[lang.code()]),
        THEME.accent_cyan,
    ) else {
        return false;
    };
    resp.interact(egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(fmt(t.get(TranslationKey::TransHintHover), &[lang.label(), title]))
        .clicked()
}

/// A mod name cut to `max` characters with "…" (for button labels).
pub(super) fn short_name(name: &str, max: usize) -> String {
    if name.chars().count() <= max {
        name.to_string()
    } else {
        format!(
            "{}…",
            name.chars().take(max.saturating_sub(1)).collect::<String>().trim_end()
        )
    }
}

/// F10: badge for a mod that produced errors in the last run's Player.log.
/// Clicking it opens the Log Analyzer tab.
fn log_error_badge(ui: &mut Ui, culprit: Option<&crate::analyzer::CrashCulprit>, t: crate::i18n::I18n) -> bool {
    let Some(c) = culprit else { return false };
    let color = match c.severity {
        crate::analyzer::ErrorSeverity::Warning => THEME.accent_amber,
        _ => THEME.accent_rose,
    };
    let Some(resp) = tag_if_fits(ui, t.get(TranslationKey::ModsLogErrorBadge), color) else {
        return false;
    };
    let sev = c.severity.badge_text(t.language());
    let hint = fmt(
        t.get(TranslationKey::ModsLogErrorHint),
        &[sev, &c.occurrences.to_string(), &c.headline],
    );
    resp.interact(egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hint)
        .clicked()
}

/// Row of category chips above the lists: "All" + every category that some mod has, with counts.
/// Clicking chips toggles them; a mod is shown if it has any selected category.
fn render_category_filter(app: &mut App, ui: &mut Ui, toggle_drawn: bool) {
    let t = app.i18n;
    let mut counts: std::collections::HashMap<ModCategory, usize> = std::collections::HashMap::new();
    for m in &app.all_mods {
        for c in &m.categories {
            *counts.entry(*c).or_insert(0) += 1;
        }
    }
    if counts.is_empty() {
        return;
    }

    let game_mm = app.steam_paths.game_major_minor();
    let no_version = app
        .all_mods
        .iter()
        .filter(|m| crate::version_check::supports_version(m, game_mm.as_deref()) == Some(false))
        .count();
    let updates = app.mod_updates.as_ref().map(|r| r.outdated_count()).unwrap_or(0);
    let local = app.all_mods.iter().filter(|m| app.is_local_mod(m)).count();
    let workshop = app.all_mods.iter().filter(|m| app.is_workshop_mod(m)).count();
    // DLCs mods require, in DLC order, with how many mods need each.
    let dlcs: Vec<(&'static str, usize)> = crate::sorter::CANON_OFFICIAL_ORDER
        .iter()
        .filter(|id| id.starts_with("ludeon.rimworld."))
        .map(|id| {
            let n = app.all_mods.iter().filter(|m| required_dlcs(m).contains(id)).count();
            (*id, n)
        })
        .filter(|(_, n)| *n > 0)
        .collect();
    let installed_dlcs: HashSet<String> = app.all_mods.iter().map(|m| m.package_id.to_lowercase()).collect();
    let colors = crate::mod_colors::counts(&app.mod_colors, app.all_mods.iter().map(|m| m.package_id.as_str()));

    // Narrow window: the chips take many rows, so they fold behind a "Filters" button
    // (drawn here, or already drawn by the caller next to the list switch).
    if toggle_drawn {
        if !app.show_filter_chips {
            return;
        }
    } else if ui.available_width() < NARROW_FILTERS {
        filters_toggle(app, ui);
        if !app.show_filter_chips {
            return;
        }
        ui.add_space(6.0);
    }

    let mut update_all = false;
    let mut delete_color: Option<ModColor> = None;
    // Mods SteamCMD can update (the Steam client updates its own subscriptions).
    let updatable = if app.steamcmd_active() {
        app.steamcmd_updatable_ids().len()
    } else {
        0
    };
    // One row: everything, the source, the problems; DLCs, categories and colour marks
    // fold into menus so the row doesn't grow into a wall of chips.
    let menu_popup = |resp: &egui::Response, ui_fn: &mut dyn FnMut(&mut Ui)| {
        egui::Popup::from_toggle_button_response(resp)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_max_width(460.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                    ui_fn(ui);
                });
            });
    };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
        if chip(
            ui,
            None,
            t.get(TranslationKey::CategoriesAll),
            app.all_mods.len(),
            !app.filters_on(),
        )
        .clicked()
        {
            app.category_filter.clear();
            app.color_filter.clear();
            app.filter_updates = false;
            app.filter_no_version = false;
            app.filter_local = false;
            app.filter_workshop = false;
            app.dlc_filter.clear();
        }
        if local > 0
            && chip(
                ui,
                Some((ICON_STATUS_LOCAL, THEME.text_secondary)),
                t.get(TranslationKey::LocalChip),
                local,
                app.filter_local,
            )
            .on_hover_text(t.get(TranslationKey::LocalChipHint))
            .clicked()
        {
            app.filter_local = !app.filter_local;
            app.filter_workshop = false;
        }
        if workshop > 0
            && chip(
                ui,
                Some((ICON_STATUS_WORKSHOP, THEME.accent_info)),
                t.get(TranslationKey::WorkshopChip),
                workshop,
                app.filter_workshop,
            )
            .on_hover_text(t.get(TranslationKey::WorkshopChipHint))
            .clicked()
        {
            app.filter_workshop = !app.filter_workshop;
            app.filter_local = false;
        }
        // Status filters: a newer Workshop version, no support for the installed game version.
        if updates > 0 {
            if chip(
                ui,
                Some((ICON_STEAM, THEME.accent_info)),
                t.get(TranslationKey::UpdatesChip),
                updates,
                app.filter_updates,
            )
            .on_hover_text(t.get(TranslationKey::UpdatesChipHint))
            .clicked()
            {
                app.filter_updates = !app.filter_updates;
            }
            if updatable > 0 {
                let label = fmt(t.get(TranslationKey::UpdatesBtnUpdateAll), &[&updatable.to_string()]);
                if small_button_if(ui, !app.steam_busy(), &label, ButtonStyle::Secondary).clicked() {
                    update_all = true;
                }
            }
        }
        if no_version > 0 {
            let label = fmt(
                t.get(TranslationKey::NoVersionChip),
                &[game_mm.as_deref().unwrap_or("?")],
            );
            if chip(
                ui,
                Some((ICON_STATUS_WARNING, THEME.accent_amber)),
                &label,
                no_version,
                app.filter_no_version,
            )
            .on_hover_text(t.get(TranslationKey::NoVersionChipHint))
            .clicked()
            {
                app.filter_no_version = !app.filter_no_version;
            }
        }
        if !dlcs.is_empty() {
            let resp = menu_chip(ui, "DLC", app.dlc_filter.len());
            menu_popup(&resp, &mut |ui| {
                // DLCs the mods require; one that isn't installed is shown in red.
                for (dlc, n) in &dlcs {
                    let selected = app.dlc_filter.contains(dlc);
                    let color = if installed_dlcs.contains(*dlc) {
                        THEME.accent_purple
                    } else {
                        THEME.accent_rose
                    };
                    let hint = if installed_dlcs.contains(*dlc) {
                        t.get(TranslationKey::DlcChipHint)
                    } else {
                        t.get(TranslationKey::DlcChipMissingHint)
                    };
                    if chip(
                        ui,
                        Some((ICON_STATUS_LOCAL, color)),
                        &fmt(t.get(TranslationKey::DlcChip), &[&dlc_name(dlc)]),
                        *n,
                        selected,
                    )
                    .on_hover_text(hint)
                    .clicked()
                    {
                        if selected {
                            app.dlc_filter.remove(dlc);
                        } else {
                            app.dlc_filter.insert(dlc);
                        }
                    }
                }
            });
        }
        let resp = menu_chip(
            ui,
            crate::i18n::tr!("Категории", "Categories", "分类"),
            app.category_filter.len(),
        );
        menu_popup(&resp, &mut |ui| {
            for cat in ModCategory::ALL {
                let Some(n) = counts.get(&cat) else {
                    continue;
                };
                let selected = app.category_filter.contains(&cat);
                let (_, fg) = cat.colors();
                let fg = Color32::from_rgb(fg[0], fg[1], fg[2]);
                if chip(
                    ui,
                    Some((category_icon(cat), fg)),
                    cat.label(t.language()),
                    *n,
                    selected,
                )
                .clicked()
                {
                    if selected {
                        app.category_filter.remove(&cat);
                    } else {
                        app.category_filter.insert(cat);
                    }
                }
            }
        });
        if !colors.is_empty() {
            let resp = menu_chip(ui, crate::i18n::tr!("Цвет", "Color", "颜色"), app.color_filter.len());
            menu_popup(&resp, &mut |ui| {
                // Colour marks: a chip per colour in use; right-click deletes the whole group.
                for (color, n) in &colors {
                    let selected = app.color_filter.contains(color);
                    let resp = chip(
                        ui,
                        Some((ICON_DOT, color_of(*color))),
                        color_name(&app.notes, *color, t),
                        *n,
                        selected,
                    )
                    .on_hover_text(t.get(TranslationKey::ColorChipHint));
                    if resp.clicked() {
                        if selected {
                            app.color_filter.remove(color);
                        } else {
                            app.color_filter.insert(*color);
                        }
                    }
                    resp.context_menu(|ui| {
                        let removable = app.mods_with_color(*color).len();
                        if removable > 0
                            && ui
                                .button(
                                    egui::RichText::new(fmt(
                                        t.get(TranslationKey::ColorDeleteAll),
                                        &[&removable.to_string()],
                                    ))
                                    .color(THEME.accent_rose),
                                )
                                .clicked()
                        {
                            delete_color = Some(*color);
                            ui.close();
                        }
                    });
                }
                if small_button(ui, name_colors_label(), ButtonStyle::Secondary).clicked() {
                    app.naming_colors = true;
                    ui.close();
                }
            });
        }
    });
    if update_all {
        app.update_outdated_mods();
    }
    if let Some(color) = delete_color {
        let ids = app.mods_with_color(color);
        app.request_mod_action(DeleteKind::Mods, &ids);
    }
}

/// Up to `max` category badges (strongest first); the rest are listed in the hover text.
pub(crate) fn category_badges(ui: &mut Ui, cats: &[ModCategory], t: crate::i18n::I18n, max: usize) {
    // In list rows a badge is drawn only if it fits completely; the ones that don't fit
    // go into the "+N" badge (with the full list on hover).
    let mut shown = 0;
    // One quiet style for every category: color in a row is kept for problems
    // (old version, missing DLC, errors), so those stand out.
    for cat in cats.iter().take(max) {
        let drawn = badge_if_fits(
            ui,
            cat.label(t.language()),
            THEME.bg_surface_hover,
            THEME.text_secondary,
        );
        if drawn.is_none() {
            break;
        }
        shown += 1;
    }
    if cats.len() > shown {
        let rest: Vec<String> = cats[shown..]
            .iter()
            .map(|c| c.label(t.language()).to_string())
            .collect();
        if let Some(resp) = tag_if_fits(ui, &format!("+{}", cats.len() - shown), THEME.text_muted) {
            resp.on_hover_text(rest.join("\n"));
        }
    }
}

/// "🏷 Categories" submenu in a mod's right-click menu: checkboxes + "detect automatically".
fn category_context_menu(
    ui: &mut Ui,
    t: crate::i18n::I18n,
    cats: &[ModCategory],
    is_manual: bool,
    pkg_id: &str,
    toggle: &mut Option<(String, ModCategory)>,
    reset: &mut Option<String>,
) {
    ui.separator();
    ui.menu_button(t.get(TranslationKey::CategoriesMenu), |ui| {
        for cat in ModCategory::ALL {
            let mut on = cats.contains(&cat);
            let (_, fg) = cat.colors();
            ui.horizontal(|ui| {
                ui.add(svg_icon(
                    category_icon(cat),
                    Vec2::splat(14.0),
                    Color32::from_rgb(fg[0], fg[1], fg[2]),
                ));
                if ui.checkbox(&mut on, cat.label(t.language())).changed() {
                    *toggle = Some((pkg_id.to_string(), cat));
                }
            });
        }
        if is_manual {
            ui.separator();
            ui.label(
                egui::RichText::new(t.get(TranslationKey::CategoriesManual))
                    .color(THEME.text_muted)
                    .size(12.0),
            );
            if ui.button(t.get(TranslationKey::CategoriesReset)).clicked() {
                *reset = Some(pkg_id.to_string());
                ui.close();
            }
        }
    });
}

fn apply_category_actions(app: &mut App, toggle: Option<(String, ModCategory)>, reset: Option<String>) {
    if let Some((pkg_id, cat)) = toggle {
        app.toggle_mod_category(&pkg_id, cat);
    }
    if let Some(pkg_id) = reset {
        app.reset_mod_categories(&pkg_id);
    }
}

/// Helper function to draw a distinctive mod icon badge or real image
/// "Steam" (Workshop) or "Local" badge with its icon.
pub(super) fn origin_badge(ui: &mut Ui, origin: ModOrigin) {
    let (icon, text, color) = match origin {
        ModOrigin::Workshop => (ICON_STATUS_WORKSHOP, "Steam", THEME.accent_info),
        ModOrigin::Local => (ICON_STATUS_LOCAL, "Local", THEME.text_muted),
    };
    icon_badge(ui, icon, text, crate::ui::theme::tint(color), color);
}

/// Small icon before a mod name: Steam Workshop or the game's Mods folder (hover says which).
fn origin_icon(ui: &mut Ui, origin: ModOrigin, t: crate::i18n::I18n) {
    let (icon, color, key) = match origin {
        ModOrigin::Workshop => (ICON_STATUS_WORKSHOP, THEME.accent_info, TranslationKey::ModsOriginSteam),
        ModOrigin::Local => (ICON_STATUS_LOCAL, THEME.text_muted, TranslationKey::ModsOriginLocal),
    };
    ui.add(svg_icon(icon, Vec2::splat(14.0), color))
        .on_hover_text(t.get(key));
}

/// Icon, background and foreground for a mod without a preview image:
/// shield for protected content, otherwise the icon of its strongest category.
pub(super) fn mod_fallback_icon(
    is_protected: bool,
    category: Option<ModCategory>,
) -> (egui::ImageSource<'static>, Color32, Color32) {
    if is_protected {
        return (
            ICON_SHIELD,
            crate::ui::theme::tint(THEME.accent_amber),
            THEME.accent_amber,
        );
    }
    match category {
        Some(cat) => {
            let (bg, fg) = cat.colors();
            (
                category_icon(cat),
                Color32::from_rgb(bg[0], bg[1], bg[2]),
                Color32::from_rgb(fg[0], fg[1], fg[2]),
            )
        }
        None => (ICON_MODS, crate::ui::theme::tint(THEME.accent_cyan), THEME.accent_cyan),
    }
}

/// 20 px mod icon: the real preview (rounded corners), or a category icon on its tinted square.
pub(crate) fn render_mod_icon_pill(
    ui: &mut Ui,
    category: Option<ModCategory>,
    is_protected: bool,
    texture: Option<&egui::TextureHandle>,
) {
    if let Some(tex) = texture {
        ui.add(
            egui::Image::new(tex)
                .corner_radius(CornerRadius::same(4))
                .fit_to_exact_size(egui::vec2(20.0, 20.0)),
        );
        return;
    }
    let (icon, bg_col, fg_col) = mod_fallback_icon(is_protected, category);
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(20.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(6), bg_col);
    egui::Image::new(icon)
        .texture_options(egui::TextureOptions::NEAREST)
        .tint(fg_col)
        .paint_at(ui, egui::Rect::from_center_size(rect.center(), Vec2::splat(16.0)));
}

/// Right column: active mods in load order.
fn render_active_mods_column(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    let game_mm = app.steam_paths.game_major_minor();
    let update_map = app.mod_updates.as_ref().map(|r| r.mods.clone()).unwrap_or_default();
    let log_culprits = app.log_culprit_map();
    // Mods related to the selected one: highlighted green, with what they are to it.
    let related = app.related_to_selected();
    let mut open_analyzer = false;
    // T2: mods the modpack translation search found a translation for.
    let trans_hints = app.translation_hints();
    let trans_lang = app.translations.batch_lang;
    let mut open_translations = false;
    let game_data = app.steam_paths.game_data_path.clone();

    // Header: title, count; on the right — search and move up / down for the selected mod.
    let active_count = app.active_mods.len();
    let mut move_selected: i32 = 0;
    let mut open_history = false;
    let search_hint = app.i18n.get(TranslationKey::ModsSearchActive);
    panel_header(ui, t.get(TranslationKey::ActiveModsTitle), active_count, |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        // The search gives way to the title in a narrow panel (details strip open): a header
        // wider than the panel would widen the whole panel and push the rows past its edge.
        // Too narrow for a 90 px field beside the arrows: they go, every row has its own.
        const BUTTON: f32 = 24.0 + 8.0;
        let arrows = ui.available_width() - 3.0 * BUTTON >= 90.0;
        let room = ui.available_width() - if arrows { 3.0 * BUTTON } else { BUTTON };
        if room >= 90.0 {
            search_input_width(ui, &mut app.active_search_query, search_hint, room.min(192.0));
        }
        if arrows
            && boxed_icon_button(ui, ICON_ARROW_DOWN)
                .on_hover_text(t.get(TranslationKey::ModsCtxMoveDown))
                .clicked()
        {
            move_selected = 1;
        }
        if arrows
            && boxed_icon_button(ui, ICON_ARROW_UP)
                .on_hover_text(t.get(TranslationKey::ModsCtxMoveUp))
                .clicked()
        {
            move_selected = -1;
        }
        if boxed_icon_button(ui, ICON_HISTORY)
            .on_hover_text(tr!(
                "История: вернуть порядок модов из прошлых сохранений",
                "History: bring back the load order from earlier saves",
                "历史：恢复之前保存的加载顺序"
            ))
            .clicked()
        {
            open_history = true;
        }
    });
    if open_history {
        app.history = true;
    }
    if move_selected != 0 {
        // The selection may come from the left list, where IDs keep the case of
        // About.xml, while ModsConfig stores them in lower case: compare ignoring case.
        let selected_pos = app
            .selected_mod_id
            .as_deref()
            .and_then(|sel| app.active_mods.iter().position(|id| id.eq_ignore_ascii_case(sel)));
        if let Some(pos) = selected_pos {
            if move_selected > 0 && pos + 1 < app.active_mods.len() {
                app.active_mods.swap(pos, pos + 1);
            } else if move_selected < 0 && pos > 0 {
                app.active_mods.swap(pos, pos - 1);
            }
        }
    }

    let mut move_up_idx = None;
    let mut move_down_idx = None;
    let mut pin_place_id: Option<String> = None;
    let mut mark_action: Option<MarkAction> = None;
    let mut forget_order_id: Option<String> = None;
    let mut restore = None;
    let mut deactivate_idx = None;
    let mut enable_dep_id = None;
    let mut download_dep_ws_id = None;
    let mut deactivate_selected = false;
    let mut toggle_ignore_id = None;
    let mut mod_action: Option<(DeleteKind, Vec<String>)> = None;
    let mut cat_toggle: Option<(String, ModCategory)> = None;
    let mut cat_reset: Option<String> = None;
    let steamcmd_active = app.steamcmd_active();
    let steam_busy = app.steam_busy();
    let workshop_index = app.workshop_index.clone();

    let visible_rows = app.visible_active_rows();
    // Visible IDs for Shift-range selection
    let visible_active_ids: Vec<String> = visible_rows.iter().map(|&i| app.active_mods[i].clone()).collect();

    // First dependency problem of each mod, by lowercase id: one lookup per row (M1).
    let mut dep_by_mod: std::collections::HashMap<String, DependencyProblem> = std::collections::HashMap::new();
    for p in &app.dependency_report.problems {
        dep_by_mod
            .entry(p.dependent_id().to_lowercase())
            .or_insert_with(|| p.clone());
    }

    let mut missing_icons = Vec::new();
    let row_height = app.active_row_height;
    let mut measured_row_height: Option<f32> = None;
    let mut shown_range = 0..0;
    let list_height = (ui.available_height() - 28.0).max(60.0);

    // Drag and drop (F1): rows drawn this frame (index in active_mods, rect) and a drag that starts now.
    let mut drawn_rows: Vec<(usize, egui::Rect)> = Vec::new();
    let mut start_drag: Option<ModDrag> = None;
    let mut sweep_from: Option<String> = None;
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt("active_mods_scroll_right")
        .auto_shrink([false, false])
        .max_height(list_height)
        .scroll_source(egui::scroll_area::ScrollSource {
            drag: egui::scroll_area::DragScroll::Never,
            ..egui::scroll_area::ScrollSource::ALL
        });
    if let Some(offset) = app.active_scroll_to.take() {
        scroll = scroll.vertical_scroll_offset(offset);
    }
    let mut scroll_offset = app.active_scroll_offset;

    // Only rows inside the visible area are built (M1): big modpacks stay smooth.
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(8, 0))
        .show(ui, |ui| {
            let output = scroll.show_rows(ui, row_height, visible_rows.len(), |ui, row_range| {
                let rows_top = ui.cursor().top();
                let rows_count = row_range.len();
                let first_pos = row_range.start;
                shown_range = row_range.clone();
                let mut sweep_rows: Vec<(usize, egui::Rect)> = Vec::new();
                for (offset, &idx) in visible_rows[row_range].iter().enumerate() {
                    let pkg_id = &app.active_mods[idx];
                    let drag_resp = row_drag_handle(
                        ui,
                        egui::Id::unique(("active_row_drag", pkg_id.to_lowercase())),
                        row_height,
                    );
                    let hovered =
                        app.mod_drag.is_none() && app.mod_sweep.is_none() && ui.rect_contains_pointer(drag_resp.rect);
                    let mut name_rect = egui::Rect::NOTHING;
                    let is_dragged = app
                        .mod_drag
                        .as_ref()
                        .is_some_and(|d| d.from_active && d.ids.iter().any(|id| id.eq_ignore_ascii_case(pkg_id)));
                    let mod_info_opt = lookup_mod(&app.mod_index, &app.all_mods, pkg_id);
                    let display_name = mod_info_opt
                        .map(|m| m.name.as_str())
                        .or_else(|| app.name_in_modpacks(pkg_id))
                        .unwrap_or(pkg_id.as_str())
                        .to_string();

                    let is_selected = app.selected_mod_ids.iter().any(|s| s.eq_ignore_ascii_case(pkg_id))
                        || app
                            .selected_mod_id
                            .as_deref()
                            .is_some_and(|s| s.eq_ignore_ascii_case(pkg_id));
                    let is_protected = is_protected_package_id(pkg_id);

                    // The installed mod's ID in lower case: an `<id>_steam` entry finds its
                    // warning, and its preview is loaded once for every list (R11, R12).
                    let mod_key = mod_info_opt.map_or_else(|| pkg_id.to_lowercase(), |m| m.package_id.to_lowercase());

                    // Dependency warning for this mod
                    let dep_problem = dep_by_mod.get(&mod_key);
                    let incompatible = matches!(dep_problem, Some(DependencyProblem::Incompatible { .. }));

                    let relation = related.get(&mod_key);
                    let row = mod_row_frame(is_selected, relation.is_some(), hovered).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            // Buttons get a fixed slot at the right edge; long names and badges are
                            // clipped before it instead of pushing the buttons over them.
                            let (mut left_ui, split) = split_row(ui, ACTIVE_ROW_BUTTONS_WIDTH);
                            {
                                let ui = &mut left_ui;
                                ui.spacing_mut().item_spacing.x = 8.0;
                                // Index in a fixed-width column, so "9." and "10." rows stay aligned.
                                ui.add_sized(
                                    Vec2::new(24.0, 20.0),
                                    egui::Label::new(
                                        egui::RichText::new(format!("{}.", idx + 1))
                                            .color(THEME.text_muted)
                                            .size(12.0),
                                    ),
                                );

                                // Mod Icon badge
                                let tex_opt = app.mod_textures.get(&mod_key);
                                if tex_opt.is_none() {
                                    missing_icons
                                        .push((mod_key.clone(), mod_info_opt.and_then(|m| m.preview_path.clone())));
                                }
                                let texture = tex_opt.and_then(|t| t.as_ref());
                                render_mod_icon_pill(
                                    ui,
                                    mod_info_opt.and_then(|m| m.categories.first().copied()),
                                    is_protected,
                                    texture,
                                );
                                if let Some(m) = mod_info_opt.filter(|m| !is_official_content(m, game_data.as_deref()))
                                {
                                    origin_icon(ui, m.origin, t);
                                }
                                color_dot(ui, app.mod_colors.get(&pkg_id.to_lowercase()).copied(), &app.notes, t);

                                // Mod Name (selectable)
                                let name_text = egui::RichText::new(&display_name)
                                    .color(if is_protected {
                                        THEME.accent_amber
                                    } else if incompatible {
                                        THEME.accent_rose
                                    } else {
                                        THEME.text_primary
                                    })
                                    .size(13.0);
                                let name_resp =
                                    mod_name_label(ui, if is_selected { name_text.strong() } else { name_text });
                                name_rect = name_resp.rect;
                                // The name and the rest of the row answer clicks, double clicks and the menu alike.
                                let label_resp = name_resp.union(drag_resp.clone());

                                // Multi-selection: Ctrl+click, Shift+click, normal click
                                if label_resp.clicked() {
                                    let ctrl = ui.input(|i| i.modifiers.ctrl || i.modifiers.mac_cmd);
                                    let shift = ui.input(|i| i.modifiers.shift);

                                    if ctrl {
                                        // Toggle this mod in multi-selection
                                        if app.selected_mod_ids.contains(pkg_id) {
                                            app.selected_mod_ids.remove(pkg_id);
                                        } else {
                                            app.selected_mod_ids.insert(pkg_id.clone());
                                        }
                                    } else if shift {
                                        // Range select from last_clicked to current
                                        if let Some(ref last_id) = app.last_clicked_mod_id.clone() {
                                            let last_pos = visible_active_ids.iter().position(|id| id == last_id);
                                            let cur_pos = visible_active_ids.iter().position(|id| id == pkg_id);
                                            if let (Some(start), Some(end)) = (last_pos, cur_pos) {
                                                let range = if start <= end { start..=end } else { end..=start };
                                                for i in range {
                                                    app.selected_mod_ids.insert(visible_active_ids[i].clone());
                                                }
                                            }
                                        }
                                    } else {
                                        // Normal click — select only this mod
                                        app.selected_mod_ids.clear();
                                        app.selected_mod_ids.insert(pkg_id.clone());
                                    }

                                    app.selected_mod_id = Some(pkg_id.clone());
                                    app.last_clicked_mod_id = Some(pkg_id.clone());
                                    app.is_details_panel_visible = true;
                                }

                                // Double-click: deactivate mod
                                if label_resp.double_clicked() && !is_protected {
                                    deactivate_idx = Some(idx);
                                }

                                // Right-click context menu
                                let dir_path_ctx = mod_info_opt.map(|m| m.dir_path.clone());
                                let steam_id_ctx = mod_info_opt.and_then(workshop_id_of);
                                label_resp.context_menu(|ui| {
                                    if !is_protected {
                                        if ui.button(app.i18n.get(TranslationKey::ModsCtxDeactivate)).clicked() {
                                            deactivate_idx = Some(idx);
                                            ui.close();
                                        }
                                        // Deactivate all selected
                                        if app.selected_mod_ids.len() > 1
                                            && ui
                                                .button(
                                                    app.i18n
                                                        .get(TranslationKey::ModsCtxDeactivateSelected)
                                                        .replace("{}", &app.selected_mod_ids.len().to_string()),
                                                )
                                                .clicked()
                                        {
                                            deactivate_selected = true;
                                            ui.close();
                                        }
                                        ui.separator();
                                    }
                                    if idx > 0 && ui.button(app.i18n.get(TranslationKey::ModsCtxMoveUp)).clicked() {
                                        move_up_idx = Some(idx);
                                        ui.close();
                                    }
                                    if idx < app.active_mods.len().saturating_sub(1)
                                        && ui.button(app.i18n.get(TranslationKey::ModsCtxMoveDown)).clicked()
                                    {
                                        move_down_idx = Some(idx);
                                        ui.close();
                                    }
                                    // Own load order rules (user_order.rs). Core and the DLCs
                                    // have a fixed place.
                                    if !crate::sorter::is_canon_official(pkg_id)
                                        && app.active_mods.len() > 1
                                        && ui
                                            .button(app.i18n.get(TranslationKey::ModsCtxPinPlace))
                                            .on_hover_text(app.i18n.get(TranslationKey::ModsCtxPinPlaceHint))
                                            .clicked()
                                    {
                                        pin_place_id = Some(pkg_id.clone());
                                        ui.close();
                                    }
                                    // Field by field: the row borrows the app's lists.
                                    let own_rules = app
                                        .community_db
                                        .user_order
                                        .iter()
                                        .filter(|r| r.involves(pkg_id))
                                        .count();
                                    if own_rules > 0
                                        && ui
                                            .button(fmt(
                                                app.i18n.get(TranslationKey::ModsCtxForgetOrder),
                                                &[&own_rules.to_string()],
                                            ))
                                            .clicked()
                                    {
                                        forget_order_id = Some(pkg_id.clone());
                                        ui.close();
                                    }
                                    ui.separator();
                                    if let Some(ref dir) = dir_path_ctx {
                                        if ui.button(app.i18n.get(TranslationKey::ModsCtxOpenFolder)).clicked() {
                                            open_external(dir);
                                            ui.close();
                                        }
                                    }
                                    if let Some(ref steam_id) = steam_id_ctx {
                                        if ui.button(app.i18n.get(TranslationKey::ModsCtxOpenWorkshop)).clicked() {
                                            open_in_workshop_tab(ui.ctx(), steam_id);
                                            ui.close();
                                        }
                                    }
                                    changelog_item(ui, app.i18n, mod_info_opt);
                                    open_selected_in_workshop_item(
                                        ui,
                                        app.i18n,
                                        ModLists {
                                            selected: &app.selected_mod_ids,
                                            active: &app.active_mods,
                                            all: &app.all_mods,
                                            index: &app.mod_index,
                                        },
                                    );
                                    if !is_protected_package_id(pkg_id)
                                        && !pkg_id.to_lowercase().starts_with("ludeon.rimworld")
                                    {
                                        ui.separator();
                                        let is_ignored = app.optimizer.ignore_list.contains(&pkg_id.to_lowercase());
                                        let ignore_text = if is_ignored {
                                            app.i18n.get(TranslationKey::ModsCtxOptSkip)
                                        } else {
                                            app.i18n.get(TranslationKey::ModsCtxOptAllow)
                                        };
                                        if ui.button(ignore_text).clicked() {
                                            toggle_ignore_id = Some(pkg_id.clone());
                                            ui.close();
                                        }
                                    }
                                    if let Some(m) = mod_info_opt
                                        .filter(|m| !m.package_id.to_lowercase().starts_with("ludeon.rimworld"))
                                    {
                                        category_context_menu(
                                            ui,
                                            t,
                                            &m.categories,
                                            app.category_overrides.contains_key(&m.package_id.to_lowercase()),
                                            &m.package_id,
                                            &mut cat_toggle,
                                            &mut cat_reset,
                                        );
                                    }
                                    marks_context_menu(
                                        ui,
                                        t,
                                        &ModLists {
                                            selected: &app.selected_mod_ids,
                                            active: &app.active_mods,
                                            all: &app.all_mods,
                                            index: &app.mod_index,
                                        },
                                        pkg_id,
                                        app.mod_colors.get(&pkg_id.to_lowercase()).copied(),
                                        &app.notes,
                                        &mut mark_action,
                                    );
                                    if let Some(m) = mod_info_opt {
                                        super::view_updated::versions_submenu(&app.updated, ui, m, &mut restore);
                                    }
                                    remove_mods_items(
                                        ui,
                                        t,
                                        &ModLists {
                                            selected: &app.selected_mod_ids,
                                            active: &app.active_mods,
                                            all: &app.all_mods,
                                            index: &app.mod_index,
                                        },
                                        pkg_id,
                                        game_data.as_deref(),
                                        steamcmd_active,
                                        &mut mod_action,
                                    );
                                });

                                note_mark(ui, app.notes.of(pkg_id));
                                // Badges: Core, categories, version, "not on disk"
                                if is_protected {
                                    tag_if_fits(ui, "Core", THEME.accent_amber);
                                }
                                relation_badge(ui, relation, t);
                                if let Some(m) = mod_info_opt {
                                    if !is_protected {
                                        category_badges(ui, &m.categories, t, 2);
                                        dlc_badges(ui, m, &app.all_mods, t);
                                    }
                                    if log_error_badge(ui, log_culprits.get(&m.package_id.to_lowercase()), t) {
                                        open_analyzer = true;
                                    }
                                    version_badge(ui, m, game_mm.as_deref(), app.mod_updates.as_ref(), t);
                                    super::view_content::replacement_badge(ui, app.content.replacement_for(&m.package_id));
                                    gone_badge(ui, m, app.mod_updates.as_ref(), t);
                                    frozen_badge(ui, m, t);
                                    if let Some(u) = update_map.get(&m.package_id.to_lowercase()) {
                                        if update_badge(
                                            ui,
                                            Some(u),
                                            t,
                                            steamcmd_active && m.origin != ModOrigin::Workshop && !m.frozen,
                                        ) {
                                            download_dep_ws_id = Some(u.workshop_id.clone());
                                        }
                                    }
                                    if translation_badge(
                                        ui,
                                        trans_hints.get(&m.package_id.to_lowercase()),
                                        trans_lang,
                                        t,
                                    ) {
                                        open_translations = true;
                                    }
                                }
                                // Listed in ModsConfig.xml but not found by the scanner: kept on save, not dropped.
                                if mod_info_opt.is_none() {
                                    tag_if_fits(ui, app.i18n.get(TranslationKey::ModsNotOnDisk), THEME.accent_rose);
                                }

                                // Dependency problems
                                if let Some(prob) = dep_problem {
                                    match prob {
                                        DependencyProblem::Disabled { required_id, .. } => {
                                            tag_if_fits(
                                                ui,
                                                app.i18n.get(TranslationKey::ModsDepNotInList),
                                                THEME.accent_amber,
                                            );
                                            if fits(ui, 60.0)
                                                && small_button(
                                                    ui,
                                                    app.i18n.get(TranslationKey::ModsDepEnable),
                                                    ButtonStyle::Secondary,
                                                )
                                                .clicked()
                                            {
                                                enable_dep_id = Some(required_id.clone());
                                            }
                                        }
                                        DependencyProblem::Missing {
                                            required_id,
                                            required_info,
                                            game_ignores,
                                            ..
                                        } => {
                                            let game_note = if *game_ignores {
                                                crate::i18n::tr!(
                                                    "\nИгра эту зависимость не проверяет: в About.xml она записана не полностью",
                                                    "\nThe game doesn't check this dependency: About.xml doesn't name it in full",
                                                    "\n游戏不检查此前置：About.xml 没有完整写出它"
                                                )
                                            } else {
                                                ""
                                            };
                                            let dep_name = if required_info.name.is_empty() {
                                                workshop_index
                                                    .as_ref()
                                                    .and_then(|idx| idx.name_for_package(required_id))
                                                    .unwrap_or(required_id.as_str())
                                            } else {
                                                required_info.name.as_str()
                                            };
                                            if let Some(resp) = tag_if_fits(
                                                ui,
                                                app.i18n.get(TranslationKey::ModsDepNotFound),
                                                THEME.accent_rose,
                                            ) {
                                                resp.on_hover_text(format!("{dep_name} ({required_id}){game_note}"));
                                            }
                                            if let Some(ws_id) = workshop_index
                                                .as_ref()
                                                .and_then(|idx| idx.lookup(required_id, None))
                                                .map(str::to_string)
                                            {
                                                if fits(ui, 72.0)
                                                    && ui
                                                        .add_enabled_ui(!steam_busy, |ui| {
                                                            small_button(
                                                                ui,
                                                                app.i18n.get(TranslationKey::ModsDepDownload),
                                                                ButtonStyle::Secondary,
                                                            )
                                                        })
                                                        .inner
                                                        .on_hover_text(format!("{dep_name} (#{ws_id})"))
                                                        .clicked()
                                                {
                                                    download_dep_ws_id = Some(ws_id);
                                                }
                                            }
                                        }
                                        DependencyProblem::WrongOrder { .. } => {
                                            tag_if_fits(
                                                ui,
                                                app.i18n.get(TranslationKey::ModsDepOrder),
                                                THEME.accent_amber,
                                            );
                                        }
                                        // Mods that need each other: no order is right.
                                        DependencyProblem::DependencyLoop { required_name, .. } => {
                                            if let Some(resp) = tag_if_fits(
                                                ui,
                                                crate::i18n::tr!("петля", "loop", "循环"),
                                                THEME.accent_amber,
                                            ) {
                                                resp.on_hover_text(crate::i18n::tr!(
                                                    "Этот мод и «{}» нужны друг другу: порядка без предупреждения нет",
                                                    "This mod and \"{}\" need each other: no order is free of the warning",
                                                    "此模组与「{}」互相依赖：没有不报警的顺序",
                                                    required_name
                                                ));
                                            }
                                        }
                                        DependencyProblem::Incompatible { other_name, .. } => {
                                            if let Some(resp) = tag_if_fits(
                                                ui,
                                                app.i18n.get(TranslationKey::ModsDepIncompatible),
                                                THEME.accent_rose,
                                            ) {
                                                resp.on_hover_text(other_name.as_str());
                                            }
                                        }
                                        // The Workshop copy of a mod whose Mods folder copy is on too.
                                        DependencyProblem::BothCopies { .. } => {
                                            if let Some(resp) = tag_if_fits(
                                                ui,
                                                crate::i18n::tr!("вторая копия", "second copy", "第二个副本"),
                                                THEME.accent_amber,
                                            ) {
                                                resp.on_hover_text(crate::i18n::tr!(
                                                    "Копия из папки Mods тоже включена: эту, из Workshop, игра при запуске выключит",
                                                    "The copy in the Mods folder is on too: the game turns this Workshop one off when it starts",
                                                    "Mods 文件夹中的副本也已启用：游戏启动时会关闭这个创意工坊副本"
                                                ));
                                            }
                                        }
                                    }
                                }
                            }
                            let right_rect = finish_row(ui, &left_ui, &split);

                            // Right action buttons (deactivate, move)
                            ui.scope_builder(
                                egui::UiBuilder::new()
                                    .max_rect(right_rect)
                                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    ui.add_space(8.0); // room for the scrollbar
                                                       // Fixed slots, so ↑ ↓ ✕ stay in the same columns on every row.
                                    if is_protected {
                                        ui.add_space(24.0 + 4.0);
                                    } else if boxed_icon_button(ui, ICON_CLOSE)
                                        .on_hover_text(t.get(TranslationKey::BtnDeactivate))
                                        .clicked()
                                    {
                                        deactivate_idx = Some(idx);
                                    }
                                    if idx + 1 >= app.active_mods.len() {
                                        ui.add_space(24.0 + 4.0);
                                    } else if boxed_icon_button(ui, ICON_ARROW_DOWN)
                                        .on_hover_text(t.get(TranslationKey::ModsCtxMoveDown))
                                        .clicked()
                                    {
                                        move_down_idx = Some(idx);
                                    }
                                    if idx == 0 {
                                        ui.add_space(24.0);
                                    } else if boxed_icon_button(ui, ICON_ARROW_UP)
                                        .on_hover_text(t.get(TranslationKey::ModsCtxMoveUp))
                                        .clicked()
                                    {
                                        move_up_idx = Some(idx);
                                    }
                                },
                            );
                        });
                    });
                    if is_selected {
                        paint_selection_bar(ui, row.response.rect);
                    }
                    if is_dragged {
                        fade_row(ui, row.response.rect);
                    }
                    drawn_rows.push((idx, row.response.rect));
                    sweep_rows.push((first_pos + offset, row.response.rect));

                    let in_selection = app.selected_mod_ids.iter().any(|s| s.eq_ignore_ascii_case(pkg_id));
                    if drag_resp.drag_started() && !drag_moves(in_selection) {
                        sweep_from = Some(pkg_id.clone());
                    } else if drag_resp.drag_started() {
                        // A selected row drags the whole selection (in load order), any other row only itself.
                        let ids: Vec<String> = if in_selection && app.selected_mod_ids.len() > 1 {
                            app.active_mods
                                .iter()
                                .filter(|a| app.selected_mod_ids.iter().any(|s| s.eq_ignore_ascii_case(a)))
                                .cloned()
                                .collect()
                        } else {
                            vec![pkg_id.clone()]
                        };
                        start_drag = Some(ModDrag {
                            label: drag_label(&display_name, ids.len()),
                            ids,
                            from_active: true,
                        });
                    }
                }
                measured_row_height = measure_row_height(ui, rows_top, rows_count);
                update_sweep(
                    ui,
                    &mut app.mod_sweep,
                    &mut app.selected_mod_ids,
                    true,
                    &visible_active_ids,
                    &sweep_rows,
                );

                if app.mod_drag.is_some() {
                    let view = ui.clip_rect();
                    if let Some(pos) = ui.ctx().pointer_interact_pos() {
                        let over_x = pos.x >= view.left() && pos.x <= view.right();
                        if over_x && pos.y >= view.top() && pos.y <= view.bottom() {
                            // Insert before the first row whose middle is below the cursor.
                            let (to, line_y) = drawn_rows
                                .iter()
                                .find(|(_, r)| pos.y < r.center().y)
                                .map(|(i, r)| (*i, r.top()))
                                .or_else(|| drawn_rows.last().map(|(i, r)| (i + 1, r.bottom())))
                                .unwrap_or((app.active_mods.len(), view.top() + 2.0));
                            app.drop_target = Some(DropTarget::Active(to));
                            let x = view.x_range().shrink(4.0);
                            let painter = ui.painter().with_clip_rect(view);
                            painter.hline(x, line_y, Stroke::new(2.0_f32, THEME.accent_cyan));
                            painter.circle_filled(egui::pos2(x.min + 3.0, line_y), 4.0, THEME.accent_cyan);
                        }
                        // Near the top or bottom edge the list scrolls by itself, faster the closer the cursor.
                        const EDGE: f32 = 36.0;
                        let speed = if pos.y < view.top() + EDGE {
                            -(view.top() + EDGE - pos.y)
                        } else if pos.y > view.bottom() - EDGE {
                            pos.y - (view.bottom() - EDGE)
                        } else {
                            0.0
                        };
                        let near = pos.y > view.top() - 80.0 && pos.y < view.bottom() + 80.0;
                        if over_x && near && speed != 0.0 {
                            let step = (speed * 0.4).clamp(-20.0, 20.0);
                            app.active_scroll_to = Some((app.active_scroll_offset + step).max(0.0));
                        }
                    }
                }
            });
            scroll_offset = output.state.clamped_offset().y;
        });
    app.active_scroll_offset = scroll_offset;
    app.active_row_height = settled_row_height(app.active_row_height, measured_row_height);
    if start_drag.is_some() {
        app.mod_drag = start_drag;
    }
    if let Some(id) = sweep_from {
        start_sweep(app, ui.ctx(), id, true);
    }

    // Footer: visible range and a reminder of how the order works.
    let showing = if visible_rows.is_empty() {
        tr!("Нет модов", "No mods", "没有模组").to_string()
    } else {
        tr!(
            "Показаны {}–{} из {}",
            "Showing {}–{} of {}",
            "显示第 {}–{} 个，共 {} 个",
            shown_range.start + 1,
            shown_range.end.min(visible_rows.len()),
            visible_rows.len()
        )
    };
    panel_footer(
        ui,
        false,
        None,
        &showing,
        Some(tr!(
            "Загрузка сверху вниз",
            "Loads from top to bottom",
            "从上到下依次加载"
        )),
    );

    // Request missing icons
    for (pkg_id, preview_opt) in missing_icons {
        app.mod_textures.insert(pkg_id.clone(), None);
        if let Some(path) = preview_opt {
            let _ = app.icon_tx.send((pkg_id, path));
        }
    }
    if open_translations {
        app.open_batch_translations();
    }
    if open_analyzer {
        app.current_tab = crate::app::AppTab::Analyzer;
    }

    if let Some(pkg_id) = toggle_ignore_id {
        app.toggle_optimizer_ignore(&pkg_id);
    }
    if let Some((kind, ids)) = mod_action {
        app.request_mod_action(kind, &ids);
    }
    if let Some(ws_id) = download_dep_ws_id {
        app.subscribe_steam_mod(&ws_id);
    }
    apply_category_actions(app, cat_toggle, cat_reset);
    if let Some(action) = mark_action {
        action.run(app);
    }
    if let Some((id, version)) = restore {
        app.ask_restore_version(&id, version);
    }

    if let Some(req_id) = enable_dep_id {
        app.activate_mod(&req_id);
        app.turn_on_translations_of(&[req_id]);
    }
    if let Some(idx) = move_up_idx {
        if idx > 0 {
            app.active_mods.swap(idx, idx - 1);
        }
    }
    if let Some(idx) = move_down_idx {
        if idx + 1 < app.active_mods.len() {
            app.active_mods.swap(idx, idx + 1);
        }
    }
    if let Some(id) = pin_place_id {
        app.pin_mod_place(&id);
    }
    if let Some(id) = forget_order_id {
        app.forget_order_rules_of(&id);
    }
    // Deactivate all selected mods (from context menu)
    if deactivate_selected {
        // Protected mods (Core) stay active even when they are part of the selection.
        let to_remove: Vec<String> = app.selected_mod_ids.drain().collect();
        app.turn_off(&to_remove);
    } else if let Some(idx) = deactivate_idx {
        let id = app.active_mods[idx].clone();
        app.turn_off(&[id]);
    }
}

/// Renders the Left Column: Inactive / Available Mods
fn render_inactive_mods_column(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    let game_data = app.steam_paths.game_data_path.clone();
    // Whole panel: drop zone for disabling dragged active mods.
    let panel_rect = ui.max_rect();
    let game_mm = app.steam_paths.game_major_minor();
    let update_map = app.mod_updates.as_ref().map(|r| r.mods.clone()).unwrap_or_default();
    let log_culprits = app.log_culprit_map();
    // Mods related to the selected one: highlighted green, with what they are to it.
    let related = app.related_to_selected();
    let mut open_analyzer = false;
    // T2: mods the modpack translation search found a translation for.
    let trans_hints = app.translation_hints();
    let trans_lang = app.translations.batch_lang;
    let mut open_translations = false;
    let (available_count, visible_rows) = app.visible_available_rows();
    let mut visible_mods: Vec<_> = visible_rows.into_iter().map(|i| &app.all_mods[i]).collect();

    // Order of the list (F9 of the plan): chosen here, applied at the end of the frame.
    let current_sort = app.inactive_sort;
    let sort_loading = app.inactive_sort_loading();
    let mut new_sort: Option<crate::app::InactiveSort> = None;
    panel_header(ui, t.get(TranslationKey::AvailableModsTitle), available_count, |ui| {
        // The search only while it fits next to the order list (the one above both lists is
        // always there): a header wider than the column would push the next column past the
        // window. With something typed in it stays, and the order list goes.
        let combo_w = ui
            .painter()
            .layout_no_wrap(
                t.get(current_sort.key()).to_string(),
                egui::FontId::proportional(12.0),
                Color32::WHITE,
            )
            .size()
            .x
            + 40.0;
        let spinner_w = if sort_loading { 24.0 } else { 0.0 };
        let room = ui.available_width() - combo_w - spinner_w - 8.0;
        let both_fit = room >= 90.0;
        if both_fit || !app.available_search_query.is_empty() {
            let width = if both_fit { room } else { ui.available_width() };
            let hint = t.get(TranslationKey::ModsSearchAvailable);
            search_input_width(ui, &mut app.available_search_query, hint, width.min(192.0));
            if !both_fit {
                return;
            }
        }
        if sort_loading {
            ui.spinner().on_hover_text(t.get(TranslationKey::SortLoading));
        }
        let combo = egui::ComboBox::from_id_salt("inactive_sort").selected_text(chip_text(t.get(current_sort.key())));
        chip_combo(ui, combo, |ui| {
            for sort in crate::app::InactiveSort::ALL {
                if ui.selectable_label(sort == current_sort, t.get(sort.key())).clicked() {
                    new_sort = Some(sort);
                }
            }
        })
        .response
        .on_hover_text(t.get(TranslationKey::SortHint));
    });

    let mut activate_id = None;
    let mut activate_selected = false;
    let mut toggle_ignore_id = None;
    let mut mod_action: Option<(DeleteKind, Vec<String>)> = None;
    let mut cat_toggle: Option<(String, ModCategory)> = None;
    let mut cat_reset: Option<String> = None;
    let mut download_dep_ws_id: Option<String> = None;
    let mut mark_action: Option<MarkAction> = None;
    let mut restore = None;
    let steamcmd_active = app.steamcmd_active();

    app.sort_inactive(&mut visible_mods);
    // What each row is sorted by, as a muted tag (rows borrow the app field by field).
    let sort_tags: Vec<Option<String>> = visible_mods.iter().map(|m| sort_value_text(app, m, t)).collect();
    // Visible IDs for Shift-range selection
    let visible_inactive_ids: Vec<String> = visible_mods.iter().map(|m| m.package_id.clone()).collect();

    let mut missing_icons = Vec::new();
    let row_height = app.inactive_row_height;
    let mut measured_row_height: Option<f32> = None;
    let list_height = (ui.available_height() - 48.0).max(60.0);
    let mut start_drag: Option<ModDrag> = None;
    let mut sweep_from: Option<String> = None;

    // Only rows inside the visible area are built (M1).
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(8, 0))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("inactive_mods_scroll_left")
                .auto_shrink([false, false])
                .scroll_source(egui::scroll_area::ScrollSource {
                    drag: egui::scroll_area::DragScroll::Never,
                    ..egui::scroll_area::ScrollSource::ALL
                })
                .max_height(list_height)
                .min_scrolled_height(list_height)
                .show_rows(ui, row_height, visible_mods.len(), |ui, row_range| {
                    let rows_top = ui.cursor().top();
                    let rows_count = row_range.len();
                    let mut sweep_rows: Vec<(usize, egui::Rect)> = Vec::new();
                    for (pos, m) in visible_mods.iter().enumerate().skip(row_range.start).take(rows_count) {
                        let drag_resp = row_drag_handle(
                            ui,
                            egui::Id::unique(("inactive_row_drag", m.package_id.to_lowercase())),
                            row_height,
                        );
                        let hovered = app.mod_drag.is_none()
                            && app.mod_sweep.is_none()
                            && ui.rect_contains_pointer(drag_resp.rect);
                        let mut name_rect = egui::Rect::NOTHING;
                        let is_dragged = app.mod_drag.as_ref().is_some_and(|d| {
                            !d.from_active && d.ids.iter().any(|id| id.eq_ignore_ascii_case(&m.package_id))
                        });
                        let is_selected = app.selected_mod_ids.contains(&m.package_id)
                            || app.selected_mod_id.as_deref() == Some(&m.package_id);

                        let relation = related.get(&m.package_id.to_lowercase());
                        let row = mod_row_frame(is_selected, relation.is_some(), hovered).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                // Fixed slot for the "+" button at the right edge (see the active list).
                                let (mut left_ui, split) = split_row(ui, INACTIVE_ROW_BUTTONS_WIDTH);
                                {
                                    let ui = &mut left_ui;
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    // Mod Icon badge
                                    let tex_key = m.package_id.to_lowercase();
                                    let tex_opt = app.mod_textures.get(&tex_key);
                                    if tex_opt.is_none() {
                                        missing_icons.push((tex_key, m.preview_path.clone()));
                                    }
                                    let texture = tex_opt.and_then(|t| t.as_ref());
                                    render_mod_icon_pill(ui, m.categories.first().copied(), false, texture);
                                    if !is_official_content(m, game_data.as_deref()) {
                                        origin_icon(ui, m.origin, t);
                                    }
                                    color_dot(
                                        ui,
                                        app.mod_colors.get(&m.package_id.to_lowercase()).copied(),
                                        &app.notes,
                                        t,
                                    );

                                    let name_text = egui::RichText::new(&m.name).color(THEME.text_primary).size(13.0);
                                    let name_resp =
                                        mod_name_label(ui, if is_selected { name_text.strong() } else { name_text });
                                    name_rect = name_resp.rect;
                                    let label_resp = name_resp.union(drag_resp.clone());

                                    // Multi-selection: Ctrl+click, Shift+click, normal click
                                    if label_resp.clicked() {
                                        let ctrl = ui.input(|i| i.modifiers.ctrl || i.modifiers.mac_cmd);
                                        let shift = ui.input(|i| i.modifiers.shift);

                                        if ctrl {
                                            if app.selected_mod_ids.contains(&m.package_id) {
                                                app.selected_mod_ids.remove(&m.package_id);
                                            } else {
                                                app.selected_mod_ids.insert(m.package_id.clone());
                                            }
                                        } else if shift {
                                            if let Some(ref last_id) = app.last_clicked_mod_id.clone() {
                                                let last_pos = visible_inactive_ids.iter().position(|id| id == last_id);
                                                let cur_pos =
                                                    visible_inactive_ids.iter().position(|id| id == &m.package_id);
                                                if let (Some(start), Some(end)) = (last_pos, cur_pos) {
                                                    let range = if start <= end { start..=end } else { end..=start };
                                                    for i in range {
                                                        app.selected_mod_ids.insert(visible_inactive_ids[i].clone());
                                                    }
                                                }
                                            }
                                        } else {
                                            app.selected_mod_ids.clear();
                                            app.selected_mod_ids.insert(m.package_id.clone());
                                        }

                                        app.selected_mod_id = Some(m.package_id.clone());
                                        app.last_clicked_mod_id = Some(m.package_id.clone());
                                        app.is_details_panel_visible = true;
                                    }

                                    // Double-click: activate mod
                                    if label_resp.double_clicked() {
                                        activate_id = Some(m.package_id.clone());
                                    }

                                    // Right-click context menu
                                    let dir_path_ctx = m.dir_path.clone();
                                    let steam_id_ctx = workshop_id_of(m);
                                    let pkg_id_ctx = m.package_id.clone();
                                    label_resp.context_menu(|ui| {
                                        if ui.button(app.i18n.get(TranslationKey::ModsCtxActivate)).clicked() {
                                            activate_id = Some(pkg_id_ctx.clone());
                                            ui.close();
                                        }
                                        if app.selected_mod_ids.len() > 1
                                            && ui
                                                .button(
                                                    app.i18n
                                                        .get(TranslationKey::ModsCtxActivateSelected)
                                                        .replace("{}", &app.selected_mod_ids.len().to_string()),
                                                )
                                                .clicked()
                                        {
                                            activate_selected = true;
                                            ui.close();
                                        }
                                        ui.separator();
                                        if ui.button(app.i18n.get(TranslationKey::ModsCtxOpenFolder)).clicked() {
                                            open_external(&dir_path_ctx);
                                            ui.close();
                                        }
                                        if let Some(ref steam_id) = steam_id_ctx {
                                            if ui.button(app.i18n.get(TranslationKey::ModsCtxOpenWorkshop)).clicked() {
                                                open_in_workshop_tab(ui.ctx(), steam_id);
                                                ui.close();
                                            }
                                        }
                                        changelog_item(ui, app.i18n, Some(m));
                                        open_selected_in_workshop_item(
                                            ui,
                                            app.i18n,
                                            ModLists {
                                                selected: &app.selected_mod_ids,
                                                active: &app.active_mods,
                                                all: &app.all_mods,
                                                index: &app.mod_index,
                                            },
                                        );

                                        if !is_protected_package_id(&pkg_id_ctx)
                                            && !pkg_id_ctx.to_lowercase().starts_with("ludeon.rimworld")
                                        {
                                            ui.separator();
                                            let is_ignored =
                                                app.optimizer.ignore_list.contains(&pkg_id_ctx.to_lowercase());
                                            let ignore_text = if is_ignored {
                                                app.i18n.get(TranslationKey::ModsCtxOptSkip)
                                            } else {
                                                app.i18n.get(TranslationKey::ModsCtxOptAllow)
                                            };
                                            if ui.button(ignore_text).clicked() {
                                                toggle_ignore_id = Some(pkg_id_ctx.clone());
                                                ui.close();
                                            }
                                        }
                                        if !pkg_id_ctx.to_lowercase().starts_with("ludeon.rimworld") {
                                            category_context_menu(
                                                ui,
                                                t,
                                                &m.categories,
                                                app.category_overrides.contains_key(&pkg_id_ctx.to_lowercase()),
                                                &pkg_id_ctx,
                                                &mut cat_toggle,
                                                &mut cat_reset,
                                            );
                                        }
                                        marks_context_menu(
                                            ui,
                                            t,
                                            &ModLists {
                                                selected: &app.selected_mod_ids,
                                                active: &app.active_mods,
                                                all: &app.all_mods,
                                                index: &app.mod_index,
                                            },
                                            &pkg_id_ctx,
                                            app.mod_colors.get(&pkg_id_ctx.to_lowercase()).copied(),
                                            &app.notes,
                                            &mut mark_action,
                                        );
                                        super::view_updated::versions_submenu(&app.updated, ui, m, &mut restore);
                                        remove_mods_items(
                                            ui,
                                            t,
                                            &ModLists {
                                                selected: &app.selected_mod_ids,
                                                active: &app.active_mods,
                                                all: &app.all_mods,
                                                index: &app.mod_index,
                                            },
                                            &pkg_id_ctx,
                                            game_data.as_deref(),
                                            steamcmd_active,
                                            &mut mod_action,
                                        );
                                    });

                                    note_mark(ui, app.notes.of(&m.package_id));
                                    relation_badge(ui, relation, t);
                                    category_badges(ui, &m.categories, t, 2);
                                    dlc_badges(ui, m, &app.all_mods, t);
                                    if log_error_badge(ui, log_culprits.get(&m.package_id.to_lowercase()), t) {
                                        open_analyzer = true;
                                    }
                                    version_badge(ui, m, game_mm.as_deref(), app.mod_updates.as_ref(), t);
                                    super::view_content::replacement_badge(
                                        ui,
                                        app.content.replacement_for(&m.package_id),
                                    );
                                    gone_badge(ui, m, app.mod_updates.as_ref(), t);
                                    frozen_badge(ui, m, t);
                                    if let Some(u) = update_map.get(&m.package_id.to_lowercase()) {
                                        if update_badge(
                                            ui,
                                            Some(u),
                                            t,
                                            steamcmd_active && m.origin != ModOrigin::Workshop && !m.frozen,
                                        ) {
                                            download_dep_ws_id = Some(u.workshop_id.clone());
                                        }
                                    }
                                    if translation_badge(
                                        ui,
                                        trans_hints.get(&m.package_id.to_lowercase()),
                                        trans_lang,
                                        t,
                                    ) {
                                        open_translations = true;
                                    }
                                    if let Some(text) = sort_tags.get(pos).and_then(Option::as_ref) {
                                        tag_if_fits(ui, text, THEME.text_muted);
                                    }
                                }
                                let right_rect = finish_row(ui, &left_ui, &split);

                                ui.scope_builder(
                                    egui::UiBuilder::new()
                                        .max_rect(right_rect)
                                        .layout(egui::Layout::right_to_left(egui::Align::Center)),
                                    |ui| {
                                        ui.add_space(8.0); // room for the scrollbar
                                        if boxed_icon_button(ui, ICON_PLUS)
                                            .on_hover_text(t.get(TranslationKey::BtnActivate))
                                            .clicked()
                                        {
                                            activate_id = Some(m.package_id.clone());
                                        }
                                    },
                                );
                            });
                        });
                        if is_selected {
                            paint_selection_bar(ui, row.response.rect);
                        }
                        if is_dragged {
                            fade_row(ui, row.response.rect);
                        }
                        sweep_rows.push((pos, row.response.rect));
                        let in_selection = app.selected_mod_ids.contains(&m.package_id);
                        if drag_resp.drag_started() && !drag_moves(in_selection) {
                            sweep_from = Some(m.package_id.clone());
                        } else if drag_resp.drag_started() {
                            let ids: Vec<String> = if in_selection && app.selected_mod_ids.len() > 1 {
                                visible_inactive_ids
                                    .iter()
                                    .filter(|id| app.selected_mod_ids.contains(*id))
                                    .cloned()
                                    .collect()
                            } else {
                                vec![m.package_id.clone()]
                            };
                            start_drag = Some(ModDrag {
                                label: drag_label(&m.name, ids.len()),
                                ids,
                                from_active: false,
                            });
                        }
                    }
                    measured_row_height = measure_row_height(ui, rows_top, rows_count);
                    update_sweep(
                        ui,
                        &mut app.mod_sweep,
                        &mut app.selected_mod_ids,
                        false,
                        &visible_inactive_ids,
                        &sweep_rows,
                    );
                });
        });
    app.inactive_row_height = settled_row_height(app.inactive_row_height, measured_row_height);
    if start_drag.is_some() {
        app.mod_drag = start_drag;
    }
    if let Some(id) = sweep_from {
        start_sweep(app, ui.ctx(), id, false);
    }

    panel_footer(
        ui,
        true,
        Some(ICON_PLUS),
        tr!(
            "Нажмите + или перетащите выделенный мод вправо.",
            "Use + or drag a selected mod to the right.",
            "点击 + 或把模组拖到右侧即可启用。"
        ),
        None,
    );

    // Active mods dragged over this panel: dropping them here disables them.
    if app.mod_drag.as_ref().is_some_and(|d| d.from_active) {
        if let Some(pos) = ui.ctx().pointer_interact_pos() {
            if panel_rect.contains(pos) {
                app.drop_target = Some(DropTarget::Available);
                ui.painter().rect_stroke(
                    panel_rect.shrink(1.0),
                    CornerRadius::same(6),
                    Stroke::new(2.0_f32, THEME.accent_cyan),
                    egui::StrokeKind::Middle,
                );
            }
        }
    }

    for (pkg_id, preview_opt) in missing_icons {
        app.mod_textures.insert(pkg_id.clone(), None);
        if let Some(path) = preview_opt {
            let _ = app.icon_tx.send((pkg_id, path));
        }
    }
    if open_translations {
        app.open_batch_translations();
    }
    if open_analyzer {
        app.current_tab = crate::app::AppTab::Analyzer;
    }

    if let Some(pkg_id) = toggle_ignore_id {
        app.toggle_optimizer_ignore(&pkg_id);
    }
    if let Some((kind, ids)) = mod_action {
        app.request_mod_action(kind, &ids);
    }
    if let Some(ws_id) = download_dep_ws_id {
        app.subscribe_steam_mod(&ws_id);
    }
    apply_category_actions(app, cat_toggle, cat_reset);
    if let Some(action) = mark_action {
        action.run(app);
    }
    if let Some((id, version)) = restore {
        app.ask_restore_version(&id, version);
    }
    if let Some(sort) = new_sort {
        app.set_inactive_sort(sort);
    }

    // Activate all selected (from context menu)
    let to_enable: Vec<String> = if activate_selected {
        app.selected_mod_ids.drain().collect()
    } else {
        activate_id.into_iter().collect()
    };
    let enabled: Vec<String> = to_enable.into_iter().filter(|id| app.activate_mod(id)).collect();
    app.turn_on_translations_of(&enabled);
    app.warn_no_version(&enabled);
}

#[cfg(test)]
mod mark_tests {
    use super::*;
    use crate::ui::test_screen::Screen;

    fn app_with_mods() -> App {
        let mut app = App::default();
        app.rescan_rx = None;
        app.steam_paths = Default::default();
        app.notes = Notes::default();
        app.all_mods = ["note.on", "note.off"]
            .map(|id| ModInfo {
                package_id: id.into(),
                name: id.into(),
                name_lower: id.into(),
                ..Default::default()
            })
            .to_vec();
        app.rebuild_mod_index();
        app.active_mods = vec!["note.on_steam".into()];
        app
    }

    #[test]
    fn a_note_is_written_in_the_card_and_found_in_both_lists() {
        let mut app = app_with_mods();
        let mut screen = Screen::new(1200.0, 800.0, 1.0);
        for (id, note) in [("note.on", "Раса Кирин"), ("note.off", "проверить КИРИНОВ")] {
            app.write_note(id);
            screen.draw(|ui| render_mods_view(&mut app, ui));
            screen.write(note, |ui| render_mods_view(&mut app, ui));
            assert_eq!(app.notes.of(id), Some(note));
            assert!(screen.shows(note), "in the card");
        }
        assert_eq!(
            app.notes.of("note.on_steam"),
            Some("Раса Кирин"),
            "the other copy of the mod"
        );
        assert_eq!(
            Notes::load(&crate::mod_notes::path()).of("note.off"),
            app.notes.of("note.off")
        );

        app.active_search_query = "кирин".into();
        app.available_search_query = "Кирин".into();
        assert_eq!(app.visible_active_rows(), [0]);
        assert_eq!(app.visible_available_rows(), (1, vec![1]));
        app.active_search_query = "проверить".into();
        assert!(app.visible_active_rows().is_empty());
    }

    #[test]
    fn the_menu_of_a_mod_writes_its_note_and_names_the_colours() {
        let mut app = app_with_mods();
        app.notes.name_color(ModColor::Red, "Races");
        let t = app.i18n;
        let mut screen = Screen::new(640.0, 480.0, 1.0);
        let mut chosen = None;
        let mut click = |app: &mut App, path: &[&str]| {
            let mut menu = |ui: &mut Ui| {
                let lists = ModLists {
                    selected: &app.selected_mod_ids,
                    active: &app.active_mods,
                    all: &app.all_mods,
                    index: &app.mod_index,
                };
                marks_context_menu(ui, t, &lists, "note.off", None, &app.notes, &mut chosen);
            };
            screen.draw(&mut menu);
            for item in path {
                let at = screen.text(item).center();
                screen.click(at, &mut menu);
            }
            chosen.take().expect("something was chosen").run(app);
        };
        click(&mut app, &[tr!("Заметка…", "Note…", "备注…")]);
        assert!(app.focus_note && app.selected_mod_id.as_deref() == Some("note.off"));
        let colour = t.get(TranslationKey::ModsCtxColor);
        click(&mut app, &[colour, "●  Races"]);
        assert_eq!(app.mod_color("note.off"), Some(ModColor::Red));
        app.set_mod_color(&["note.off".into()], None);
        click(&mut app, &[colour, name_colors_label()]);
        assert!(app.naming_colors);

        let done = tr!("Готово", "Done", "完成");
        screen.draw(|ui| render_color_names(&mut app, ui.ctx()));
        assert!(screen.shows("Races") && screen.shows(t.get(ModColor::Blue.key())));
        let at = screen.text(done).center();
        screen.click(at, |ui| render_color_names(&mut app, ui.ctx()));
        assert!(!app.naming_colors);
    }
}

#[cfg(test)]
mod dependency_alert_tests {
    use super::*;

    fn text_position(output: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
        output.shapes.iter().find_map(|clipped| {
            if let egui::Shape::Text(text) = &clipped.shape {
                if text.galley.text() == label {
                    return Some(text.visual_bounding_rect().center());
                }
            }
            None
        })
    }

    #[test]
    fn manual_dependency_actions_open_after_autofix_leaves_a_conflict() {
        let mut app = App::default();
        let preset = |id: &str, name: &str| ModInfo {
            package_id: id.into(),
            name: name.into(),
            ..Default::default()
        };
        let mut child = preset("alert.child", "Child");
        child.dependencies.push("alert.lib".into());
        child.incompatible_with.push("alert.conflict".into());
        app.all_mods = vec![
            preset("ludeon.rimworld", "Core"),
            child,
            preset("alert.lib", "Library"),
            preset("alert.conflict", "Conflict"),
        ];
        app.active_mods = ["ludeon.rimworld", "alert.child", "alert.lib", "alert.conflict"]
            .into_iter()
            .map(str::to_string)
            .collect();
        app.validate_deps();
        assert_eq!(app.dependency_report.order_count(), 1);
        assert_eq!(app.dependency_report.incompatible_count(), 1);
        let fix = app.i18n.get(TranslationKey::BtnAutoFixDependencies);
        let manual = fmt(app.i18n.get(TranslationKey::DepTurnOff), &["Conflict"]);
        let ctx = egui::Context::default();
        let mut frame = |events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 480.0))),
                    events,
                    ..Default::default()
                },
                |ui| render_dependency_alert(&mut app, ui),
            );
            output.textures_delta.clear();
            output
        };
        let collapsed = frame(vec![]);
        assert!(text_position(&collapsed, &manual).is_none());
        let pos = text_position(&collapsed, fix).expect("auto-fix button");
        let pointer = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![egui::Event::PointerMoved(pos), pointer(true)]);
        frame(vec![pointer(false)]);
        let expanded = frame(vec![]);
        assert!(text_position(&expanded, fix).is_none());
        assert!(text_position(&expanded, &manual).is_some());
        assert_eq!(app.dependency_report.order_count(), 0);
        assert_eq!(app.dependency_report.incompatible_count(), 1);
    }
}

#[cfg(test)]
mod list_mouse_tests {
    use super::*;
    use crate::ui::test_screen::Screen;

    fn page(app: &mut App, ui: &mut Ui) {
        render_mods_view(app, ui);
        app.track_active_changes();
    }

    #[test]
    fn a_selected_mod_is_dragged_by_its_name_and_escape_lets_it_go() {
        let mut app = App::default();
        app.rescan_rx = None;
        app.steam_paths = Default::default();
        app.is_details_panel_visible = false;
        app.all_mods = ["ludeon.rimworld", "drag.one", "drag.two"]
            .map(|id| ModInfo {
                package_id: id.into(),
                name: format!("Name {id}"),
                name_lower: format!("name {id}"),
                ..Default::default()
            })
            .to_vec();
        app.rebuild_mod_index();
        app.active_mods = vec!["ludeon.rimworld".into()];
        app.set_language(app.i18n.language());
        let mut screen = Screen::new(1300.0, 700.0, 1.0);
        screen.draw(|ui| page(&mut app, ui));
        let count = app.status_message.clone();
        let from = screen.text("Name drag.one").center();
        let to = screen.text("Name ludeon").center() + Vec2::new(0.0, 60.0);

        screen.click(from, |ui| page(&mut app, ui));
        assert_eq!(app.selected_mod_id.as_deref(), Some("drag.one"));
        screen.mouse(from, Some(true), |ui| page(&mut app, ui));
        for step in 1..=5 {
            screen.mouse(from + (to - from) * (step as f32 / 5.0), None, |ui| page(&mut app, ui));
        }
        screen.mouse(to, Some(false), |ui| page(&mut app, ui));
        assert_eq!(app.active_mods, ["ludeon.rimworld", "drag.one"]);
        // The line with the number of mods goes with the list.
        assert_ne!(app.status_message, count);

        app.selected_mod_ids = ["drag.one", "drag.two"].map(String::from).into();
        screen.key(egui::Key::Escape, |ui| page(&mut app, ui));
        assert!(app.selected_mod_ids.is_empty());
    }

    #[test]
    fn one_search_for_both_lists_and_one_for_each() {
        let mut app = App::default();
        app.rescan_rx = None;
        app.steam_paths = Default::default();
        app.all_mods = ["gun.on", "bed.on", "gun.off", "bed.off"]
            .map(|id| ModInfo {
                package_id: id.into(),
                name: format!("Name {id}"),
                name_lower: format!("name {id}"),
                author: "Smith".into(),
                ..Default::default()
            })
            .to_vec();
        app.rebuild_mod_index();
        app.active_mods = vec!["gun.on".into(), "bed.on".into()];
        app.mod_search_query = " Gun".into();
        assert_eq!(
            (app.visible_active_rows(), app.visible_available_rows().1),
            (vec![0], vec![2])
        );
        assert!(app.active_mods_filtered() && app.available_mods_filtered());
        // The search of one list narrows it further and leaves the other alone.
        app.available_search_query = "bed".into();
        assert_eq!(
            (app.visible_active_rows(), app.visible_available_rows().1),
            (vec![0], vec![])
        );
        app.mod_search_query.clear();
        assert_eq!(
            (app.visible_active_rows(), app.visible_available_rows().1),
            (vec![0, 1], vec![3])
        );
        app.available_search_query.clear();
        app.mod_search_query = "smith".into();
        assert_eq!(
            (app.visible_active_rows(), app.visible_available_rows().1),
            (vec![0, 1], vec![2, 3])
        );

        let hints = [
            TranslationKey::SearchPlaceholder,
            TranslationKey::ModsSearchAvailable,
            TranslationKey::ModsSearchActive,
        ]
        .map(|key| app.i18n.get(key));
        app.mod_search_query.clear();
        let mut screen = Screen::new(1500.0, 700.0, 1.0);
        screen.draw(|ui| page(&mut app, ui));
        assert!(hints.iter().all(|hint| screen.shows(hint)));
        let at = screen.text(hints[1]).center();
        screen.click(at, |ui| page(&mut app, ui));
        screen.write("gun", |ui| page(&mut app, ui));
        assert_eq!(app.available_search_query, "gun");
        assert!(screen.shows("Name gun.off") && !screen.shows("Name bed.off") && screen.shows("Name bed.on"));
    }

    #[test]
    fn the_search_behind_the_magnifier_is_ready_to_type_in() {
        let mut app = App::default();
        app.rescan_rx = None;
        app.steam_paths = Default::default();
        let mut screen = Screen::new(640.0, 700.0, 1.5);
        screen.draw(|ui| page(&mut app, ui));
        let placeholder = app.i18n.get(TranslationKey::SearchPlaceholder);
        assert!(!screen.shows(placeholder), "behind the magnifier in a narrow window");
        let mut y = 0.0;
        screen.draw(|ui| {
            page(&mut app, ui);
            y = ui.min_rect().top() + 4.0 + 16.0;
        });
        screen.click(egui::pos2(640.0 - 16.0, y), |ui| page(&mut app, ui));
        assert!(screen.shows(placeholder));
        screen.write("harm", |ui| page(&mut app, ui));
        assert_eq!(app.mod_search_query, "harm");
    }
}
