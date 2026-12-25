//! "Saves" tab (F7): the game's saves as a list on the left; on the right the open one: how its
//! mods compare with the current load order, and buttons to load them as in the save.

use eframe::egui::{self, Color32, Rect, Response, Sense, Ui, Vec2};

use super::components::*;
use super::icons::*;
use super::pack_view::*;
use super::theme::THEME;
use crate::app::{App, AppTab, SaveDialog};
use crate::i18n::{fmt, tr, TranslationKey};
use crate::modlists::ListedMod;
use crate::saves::{folder_title, in_trash, shown_name, split_folder, SaveCompare, SaveInfo, TRASH};
use crate::workshop_browse::human_size;

/// RimSaves' picture of the map isn't taller than this.
const PICTURE_H: f32 = 240.0;

enum SaveAction {
    Select(String),
    /// Opens or closes a RimSaves folder in the list.
    Fold(String, bool),
    LoadMods(String),
    ToModlist(String),
    Dialog(SaveDialog),
    Refresh,
    OpenFolder,
    OpenBackupsFolder,
}

/// The save open on the right.
struct OpenSave<'a> {
    save: &'a SaveInfo,
    /// Its mods against the current load order.
    cmp: &'a SaveCompare,
    mods: PackMods<'a>,
}

pub fn render_saves_view(app: &mut App, ui: &mut Ui) {
    app.ensure_saves_loaded();
    // Something is always open on the right: the newest save at first.
    if app.saves.selected.is_none() {
        let newest = app.newest_save().or(app.saves.list.first());
        app.saves.selected = newest.map(|s| s.name.clone());
    }
    app.load_save_picture(ui.ctx());

    let mut actions: Vec<SaveAction> = Vec::new();
    let mut mods_actions: Vec<ModsAction> = Vec::new();
    let list_w = list_width(ui, app.i18n.get(TranslationKey::SavesTitle), 3);
    side_panel("saves_list", list_w, 12).show(ui, |ui| render_list_panel(app, ui, &mut actions));
    {
        let app: &App = app;
        let save = app.open_save();
        let cmp = save.map(|save| app.save_compare(save)).unwrap_or_default();
        let open = save.map(|save| OpenSave {
            save,
            cmp: &cmp,
            mods: save_mods(app, save, &cmp),
        });
        let mods = open.as_ref().map(|open| &open.mods);
        page(
            app,
            ui,
            "saves",
            mods,
            &mut mods_actions,
            |ui, mods_actions, with_mods| match &open {
                Some(open) => {
                    render_details(app, ui, open, &mut actions, mods_actions);
                    if with_mods {
                        open.mods.card(app, ui, mods_actions);
                    }
                }
                None if app.saves_loading() => {}
                None => render_empty(app, ui, &mut actions),
            },
        );
    }
    apply_actions(app, actions);
    for action in mods_actions {
        action.run(app);
    }
}

/// Runs what the user clicked (after drawing, when `app` is free to change).
fn apply_actions(app: &mut App, actions: Vec<SaveAction>) {
    for action in actions {
        match action {
            SaveAction::Select(name) => app.saves.selected = Some(name),
            SaveAction::Fold(folder, open) => {
                app.saves.folders.insert(folder, open);
            }
            SaveAction::LoadMods(name) => {
                app.load_save_mods(&name);
                app.current_tab = AppTab::Mods;
            }
            SaveAction::ToModlist(name) => {
                app.save_to_modlist(&name);
                if app.tab_visible(AppTab::Sets) {
                    app.current_tab = AppTab::Sets;
                }
            }
            SaveAction::Refresh => app.refresh_saves(),
            SaveAction::Dialog(dialog) => app.saves.dialog = Some(dialog),
            SaveAction::OpenFolder => {
                if let Some(dir) = app.saves_folder() {
                    open_external(dir);
                }
            }
            SaveAction::OpenBackupsFolder => {
                if let Some(dir) = app.saves_folder() {
                    let bdir = crate::saves::save_backups_dir(&dir);
                    let _ = std::fs::create_dir_all(&bdir);
                    open_external(bdir);
                }
            }
        }
    }
}

/// The left list: title with the folder and refresh icons, search, one row per save.
fn render_list_panel(app: &mut App, ui: &mut Ui, actions: &mut Vec<SaveAction>) {
    let t = app.i18n;
    list_title(ui, t.get(TranslationKey::SavesTitle), |ui| {
        let buttons = [
            (ICON_REFRESH, TranslationKey::SavesRefresh, SaveAction::Refresh),
            (
                ICON_HISTORY,
                TranslationKey::SavesBtnOpenBackups,
                SaveAction::OpenBackupsFolder,
            ),
            (ICON_FOLDER, TranslationKey::SavesBtnOpenFolder, SaveAction::OpenFolder),
        ];
        for (icon, hint, action) in buttons {
            if boxed_icon_button(ui, icon).on_hover_text(t.get(hint)).clicked() {
                actions.push(action);
            }
        }
    });
    let width = ui.available_width();
    search_input_width(ui, &mut app.saves.search, t.get(TranslationKey::SavesSearch), width);
    ui.add_space(8.0);

    let app: &App = app;
    if app.saves.list.is_empty() {
        if app.saves_loading() {
            ui.horizontal(|ui| {
                ui.spinner();
                hint(ui, t.get(TranslationKey::SavesLoading));
            });
        } else {
            hint(ui, t.get(TranslationKey::SavesNone));
        }
        return;
    }
    list_rows(ui, "saves_list_scroll", &list_lines(app), |ui, line| match line {
        Line::Folder(folder, saves, open) => {
            if folder_row(ui, *folder, *saves, *open).clicked() {
                actions.push(SaveAction::Fold(folder.unwrap_or_default().to_string(), !open));
            }
        }
        Line::Save(save, indent) => save_row(app, ui, save, *indent, actions),
    });
}

/// A row of the list: a RimSaves folder with so many saves, open or not; or a save, which in a
/// folder is moved to the right.
enum Line<'a> {
    Folder(Option<&'a str>, usize, bool),
    Save(&'a SaveInfo, f32),
}

/// The found saves in their folders: the folder played last comes first, RimSaves' trash last.
/// Without RimSaves there are only saves.
fn list_lines(app: &App) -> Vec<Line<'_>> {
    let query = app.saves.search.trim().to_lowercase();
    let found = |text: &str| text.to_lowercase().contains(&query);
    let mut folders: Vec<(Option<&str>, Vec<&SaveInfo>)> = Vec::new();
    for save in &app.saves.list {
        if !found(&shown_name(&save.name)) && !save.note.as_deref().is_some_and(found) {
            continue;
        }
        let folder = split_folder(&save.name).0;
        match folders.iter_mut().find(|(other, _)| *other == folder) {
            Some((_, saves)) => saves.push(save),
            None => folders.push((folder, vec![save])),
        }
    }
    folders.sort_by_key(|(folder, _)| *folder == Some(TRASH));
    let sorted = folders.iter().any(|(folder, _)| folder.is_some_and(|f| f != TRASH));
    let mut lines = Vec::new();
    for (folder, saves) in folders {
        let (mut open, mut indent) = (true, 0.0);
        if sorted || folder.is_some() {
            open = !query.is_empty() || app.save_folder_open(folder);
            indent = INDENT;
            lines.push(Line::Folder(folder, saves.len(), open));
        }
        if open {
            lines.extend(saves.into_iter().map(|save| Line::Save(save, indent)));
        }
    }
    lines
}

fn folder_row(ui: &mut Ui, folder: Option<&str>, saves: usize, open: bool) -> Response {
    let count = tr!("сейвов: {}", "saves: {}", "存档：{}", saves);
    let line = [(count, THEME.text_muted)];
    let row = list_row(ui, false, None, INDENT, folder_title(folder), &line, Mark::None);
    let icon = if folder == Some(TRASH) { ICON_TRASH } else { ICON_FOLDER };
    let at = Rect::from_center_size(row.rect.left_center() + Vec2::new(20.0, 0.0), Vec2::splat(16.0));
    egui::Image::new(icon).tint(THEME.text_muted).paint_at(ui, at);
    chevron(
        ui,
        row.rect.right_center() - Vec2::new(16.0, 0.0),
        open,
        THEME.text_muted,
    );
    row
}

/// One save in the list: name, "date · 1.7", and how its mods stand on the right (green dot:
/// they are the current ones; red count: not on disk). The version it was made with is amber
/// when another one is installed.
fn save_row(app: &App, ui: &mut Ui, save: &SaveInfo, indent: f32, actions: &mut Vec<SaveAction>) {
    let t = app.i18n;
    let missing = save.ids.iter().filter(|id| app.find_mod(id).is_none()).count();
    let mark = if missing > 0 {
        Mark::Missing(missing)
    } else if app.save_is_current(save) {
        Mark::Current
    } else {
        Mark::None
    };
    let other_version = app.save_other_version(save);
    let version_color = if other_version {
        THEME.accent_amber
    } else {
        THEME.text_muted
    };
    let saved = save.modified.map(local_date_time);
    let version = save.game_version.as_deref().and_then(crate::game_install::major_minor);
    let line: Vec<(String, Color32)> = saved
        .map(|text| (text, THEME.text_muted))
        .into_iter()
        .chain(version.map(|text| (text, version_color)))
        .collect();

    let selected = app.saves.selected.as_deref() == Some(save.name.as_str());
    let mut row = list_row(ui, selected, None, indent, split_folder(&save.name).1, &line, mark);
    // The marks in words.
    if mark != Mark::None || other_version {
        row = row.on_hover_ui(|ui| {
            ui.set_max_width(320.0);
            match mark {
                Mark::Missing(n) => {
                    ui.label(fmt(t.get(TranslationKey::SetsMissingTitle), &[&n.to_string()]));
                }
                Mark::Current => {
                    ui.label(t.get(TranslationKey::SavesMatches));
                }
                Mark::None => {}
            }
            if other_version {
                ui.label(other_version_text(app, save));
            }
        });
    }
    if row.clicked() {
        actions.push(SaveAction::Select(save.name.clone()));
    }
    row.context_menu(|ui| {
        ui.set_min_width(180.0);
        ui.spacing_mut().button_padding = Vec2::new(8.0, 5.0);
        rename_and_delete(app, ui, &save.name, actions);
    });
}

fn rename_and_delete(app: &App, ui: &mut Ui, name: &str, actions: &mut Vec<SaveAction>) {
    let t = app.i18n;
    if !in_trash(name) {
        if menu_item(ui, None, t.get(TranslationKey::SetsBtnRename)).clicked() {
            actions.push(SaveAction::Dialog(SaveDialog::Rename {
                from: name.to_string(),
                name: split_folder(name).1.to_string(),
                error: None,
            }));
        }
        ui.separator();
    }
    if menu_delete_item(ui, t.get(TranslationKey::SetsBtnDelete)).clicked() {
        actions.push(SaveAction::Dialog(SaveDialog::Delete { name: name.to_string() }));
    }
}

fn other_version_text(app: &App, save: &SaveInfo) -> String {
    let installed = app.steam_paths.game_version.clone().unwrap_or_default();
    let saved = save.game_version.clone().unwrap_or_default();
    fmt(app.i18n.get(TranslationKey::SavesOtherVersion), &[&saved, &installed])
}

/// No saves: what this tab is for.
fn render_empty(app: &App, ui: &mut Ui, actions: &mut Vec<SaveAction>) {
    let t = app.i18n;
    let (title, text) = (t.get(TranslationKey::SavesNone), t.get(TranslationKey::SavesHint));
    empty_page(ui, ICON_SAVE, title, text, |ui| {
        if secondary_button_icon(ui, ICON_FOLDER, t.get(TranslationKey::SavesBtnOpenFolder)).clicked() {
            actions.push(SaveAction::OpenFolder);
        }
    });
}

/// The save's mods in its order, then the enabled mods it doesn't have.
fn save_mods<'a>(app: &App, save: &'a SaveInfo, cmp: &'a SaveCompare) -> PackMods<'a> {
    let t = app.i18n;
    let disabled: std::collections::HashSet<&str> = cmp.disabled.iter().map(String::as_str).collect();
    let off = (t.get(TranslationKey::SavesTagDisabled), THEME.accent_amber);
    let extra = (t.get(TranslationKey::SavesTagExtra), THEME.text_muted);
    let own = save.mods().enumerate().map(|(i, listed)| ModLine {
        listed,
        number: Some(i + 1),
        note: disabled.contains(listed.id).then_some(off),
    });
    let others = cmp.extra.iter().map(|id| ModLine {
        listed: ListedMod {
            id,
            name: None,
            steam_id: None,
        },
        number: None,
        note: Some(extra),
    });
    PackMods {
        of: &save.name,
        title: tr!("Моды сейва", "Mods in the save", "存档中的模组"),
        lines: own.chain(others).collect(),
        missing: app.missing_mods(save.mods()),
    }
}

/// The open save: actions, details, the comparison with the current load order, missing mods.
fn render_details(
    app: &App,
    ui: &mut Ui,
    open: &OpenSave,
    actions: &mut Vec<SaveAction>,
    mods_actions: &mut Vec<ModsAction>,
) {
    let t = app.i18n;
    let OpenSave { save, cmp, mods } = open;
    let name = save.name.as_str();
    page_title(ui, split_folder(name).1);
    file_path(ui, &save.path);
    ui.add_space(8.0);

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
        if primary_button_icon(ui, ICON_CHECK_ALL, t.get(TranslationKey::SavesBtnLoad))
            .on_hover_text(t.get(TranslationKey::SavesBtnLoadHint))
            .clicked()
        {
            actions.push(SaveAction::LoadMods(name.to_string()));
        }
        if secondary_button_icon(ui, ICON_SAVE, t.get(TranslationKey::SavesBtnToSet))
            .on_hover_text(t.get(TranslationKey::SavesBtnToSetHint))
            .clicked()
        {
            actions.push(SaveAction::ToModlist(name.to_string()));
        }
        more_menu(ui, |ui| rename_and_delete(app, ui, name, actions));
    });
    ui.add_space(12.0);

    if in_trash(name) {
        let text = tr!(
            "Сейв удалён в игре и лежит в корзине RimSaves. Через несколько дней мод сотрёт его, вернуть можно в игре",
            "This save was deleted in the game and is in RimSaves' trash. The mod erases it in some days; it can be brought back in the game",
            "此存档已在游戏中删除，位于 RimSaves 回收站。几天后模组会将其清除，可在游戏中恢复"
        );
        notice_card(ui, ICON_TRASH, THEME.accent_amber, text);
    }
    if app.save_other_version(save) {
        notice_card(
            ui,
            ICON_STATUS_WARNING,
            THEME.accent_amber,
            &other_version_text(app, save),
        );
    }

    if app.saves.picture.expected() {
        let size = app.saves.picture.size();
        // As tall as it will be from the start, so what is under it doesn't jump.
        let scale = (PICTURE_H / size.y).min(ui.available_width() / size.x);
        let (rect, _) = ui.allocate_exact_size(size * scale, Sense::hover());
        app.saves.picture.paint(ui, rect);
        ui.add_space(12.0);
    }
    if let Some(note) = &save.note {
        full_card(ui, |ui| {
            group_title(ui, tr!("Заметка из RimSaves", "Note from RimSaves", "RimSaves 备注"));
            wrapped(ui, note, THEME.text_secondary);
        });
    }

    full_card(ui, |ui| {
        group_title(ui, t.get(TranslationKey::SetsDetails));
        let or_dash = |text: Option<String>| text.unwrap_or_else(|| "—".into());
        let rows = [
            (TranslationKey::SetsGameVersion, or_dash(save.game_version.clone())),
            (TranslationKey::SavesSaved, or_dash(save.modified.map(local_date_time))),
            (TranslationKey::SavesSize, human_size(save.size)),
            (TranslationKey::SetsModCount, save.ids.len().to_string()),
        ];
        let rows = rows.map(|(key, value)| (t.get(key), value, THEME.text_primary));
        details_grid(ui, "save_details_grid", &rows);
    });

    full_card(ui, |ui| {
        group_title(
            ui,
            tr!(
                "Сравнение с текущим списком",
                "Compared with the current list",
                "与当前列表比较"
            ),
        );
        if cmp.matches() {
            wrapped(ui, t.get(TranslationKey::SavesMatches), THEME.accent_emerald);
            return;
        }
        let only_order = cmp.disabled.is_empty() && cmp.missing.is_empty() && cmp.extra.is_empty();
        let summary = if only_order {
            TranslationKey::SavesOnlyOrder
        } else {
            TranslationKey::SavesDiffers
        };
        wrapped(ui, t.get(summary), THEME.accent_amber);
        ui.add_space(6.0);
        let count = |n: usize, some: Color32| (n.to_string(), if n > 0 { some } else { THEME.text_primary });
        let rows = [
            (
                TranslationKey::SavesEnabled,
                count(cmp.enabled.len(), THEME.text_primary),
            ),
            (
                TranslationKey::SavesDisabled,
                count(cmp.disabled.len(), THEME.accent_amber),
            ),
            (
                TranslationKey::SetsMissing,
                count(mods.missing.total, THEME.accent_rose),
            ),
            (TranslationKey::SavesExtra, count(cmp.extra.len(), THEME.accent_amber)),
        ];
        let rows = rows.map(|(key, (value, color))| (t.get(key), value, color));
        details_grid(ui, "save_compare_grid", &rows);
    });

    let removed = tr!(
        "Поищите замену: другую версию этих модов.",
        "Look for a replacement: another version of these mods.",
        "请换用这些模组的替代版本。"
    );
    mods.missing_card(app, ui, removed, mods_actions);
}
