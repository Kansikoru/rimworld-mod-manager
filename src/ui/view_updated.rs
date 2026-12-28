//! What was updated since the last save (`app::updated_mods`): a line on the Mods tab, and the
//! window behind it with the authors' notes and the way back to the previous version.

use eframe::egui::{self, Response, Sense, Ui, Vec2};

use super::components::*;
use super::icons::*;
use super::pack_view::{fold_mark, mod_icon, name_with_tag, under_row, wide_row, Icons, ModsAction};
use super::theme::THEME;
use super::view_changelog::{loaded_notes, note_text};
use super::view_mods::short_name;
use super::windows;
use crate::app::updated_mods::UpdatedState;
use crate::app::{App, ChangelogWindow, DeleteKind};
use crate::changelog::ChangeNote;
use crate::i18n::{tr, TranslationKey};
use crate::mod_updates::UpdatedMod;
use crate::mod_versions::Version;
use crate::models::ModInfo;

/// So many versions are offered to go back to.
const OFFERED: usize = 12;
/// Steam's record and the page of notes may name the same update some seconds apart.
const SAME_UPDATE: u64 = 10 * 60;

pub fn title() -> &'static str {
    tr!(
        "Обновились с последнего сейва",
        "Updated since the last save",
        "上次存档以来的更新"
    )
}

fn versions(game: &(String, String)) -> String {
    let (then, now) = game;
    tr!(
        "версия игры {} → {}",
        "game version {} → {}",
        "游戏版本 {} → {}",
        then,
        now
    )
}

/// The line on the Mods tab.
pub fn updated_line(app: &mut App, ui: &mut Ui) {
    let mods = app.updated_mods();
    let Some(since) = app.updated_since_save().filter(|_| app.updated_line_shown(&mods)) else {
        return;
    };
    let count = mods.len();
    let game = since.game.as_ref().map(versions);
    let mut text = if count > 0 {
        tr!(
            "С последнего сейва обновились моды: {}",
            "Mods updated since the last save: {}",
            "上次存档以来更新的模组：{}",
            count
        )
    } else {
        tr!("С последнего сейва", "Since the last save", "上次存档以来").to_string()
    };
    if let Some(game) = game {
        text.push_str(if count > 0 { " · " } else { ": " });
        text.push_str(&game);
    }
    ui.scope(|ui| {
        // As tall as the button from the start, so the text before it is level with it.
        ui.spacing_mut().interact_size.y = 24.0;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);
            ui.add(svg_icon(ICON_HISTORY, Vec2::splat(14.0), THEME.accent_info));
            ui.label(egui::RichText::new(text).color(THEME.text_secondary).size(12.0));
            if count > 0 && small_button(ui, tr!("Показать", "Show", "查看"), ButtonStyle::Secondary).clicked()
            {
                app.open_updated_window();
            }
            if icon_button(ui, ICON_CLOSE, Vec2::splat(12.0), THEME.text_muted)
                .on_hover_text(tr!(
                    "Скрыть, пока не обновится что-то ещё",
                    "Hide until something else is updated",
                    "隐藏，直到有其他更新"
                ))
                .clicked()
            {
                app.close_updated_line();
            }
        });
    });
    ui.add_space(2.0);
}

/// What was clicked in the window.
enum Action {
    /// Opens the notes of this Workshop item, or closes them.
    Notes(String),
    Restore(String, Version),
    Freeze(String),
    FindCulprit,
}

pub fn render_updated_window(app: &mut App, ctx: &egui::Context) {
    if !app.updated.window {
        return;
    }
    let mut action = None;
    let mut icons = Vec::new();
    let open = windows::dialog(ctx, "updated", title(), 640.0, |ui, room| {
        updated_page(app, ui, room, &mut icons, &mut action);
    });
    ModsAction::LoadIcons(icons).run(app);
    match action {
        Some(Action::Notes(item)) => app.toggle_updated_notes(&item),
        Some(Action::Restore(id, version)) => app.ask_restore_version(&id, version),
        Some(Action::Freeze(id)) => app.request_mod_action(DeleteKind::Freeze, &[id]),
        Some(Action::FindCulprit) => app.start_bisect_on_since_save(),
        None => {}
    }
    if !open || app.updated_mods().is_empty() {
        app.close_updated_window();
    }
}

fn updated_page(app: &App, ui: &mut Ui, room: f32, icons: &mut Icons, action: &mut Option<Action>) {
    let Some(since) = app.updated_since_save() else {
        return;
    };
    let mut from = tr!(
        "Последний сейв: «{}», {}",
        "The last save: \"{}\", {}",
        "上次存档：「{}」，{}",
        since.save,
        local_date_time(since.time)
    );
    if let Some(game) = &since.game {
        from.push_str(" · ");
        from.push_str(&versions(game));
    }
    hint(ui, &from);
    ui.add_space(6.0);

    let culprits = app.log_culprit_map();
    let notes = app.updated_notes();
    // The bar has a place of its own beside the rows.
    ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
    windows::list_above(ui, room, 44.0, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for updated in app.updated_mods() {
            let Some(m) = app.find_mod(&updated.package_id) else {
                continue;
            };
            let in_log = culprits.contains_key(&m.package_id.to_lowercase());
            let open = notes.filter(|notes| notes.workshop_id == updated.workshop_id);
            if mod_row(app, ui, m, updated, (open.is_some(), in_log), icons).clicked() {
                *action = Some(Action::Notes(updated.workshop_id.clone()));
            }
            if let Some(window) = open {
                // An update published before the save came after it: then that one.
                let after = since.time.min(updated.published.saturating_sub(SAME_UPDATE));
                opened_mod(app, ui, m, updated, window, after, action);
            }
        }
    });

    ui.add_space(8.0);
    // One search at a time: while one is under way, the button leads back to it.
    let (label, hint) = if app.bisect.session.is_some() {
        (
            tr!("Вернуться к поиску виновника", "Back to the search", "返回查找"),
            tr!(
                "Поиск сломанного мода уже идёт. Продолжить или отменить его можно в его окне",
                "A broken-mod search is already under way. Go on with it or cancel it in its window",
                "故障模组搜索正在进行。可在其窗口中继续或取消"
            ),
        )
    } else {
        (
            tr!(
                "Найти виновника среди них",
                "Find the culprit among them",
                "在其中查找问题模组"
            ),
            tr!(
                "Если игра сломалась после обновлений. Программа по очереди выключит часть этих модов, остальные останутся включены",
                "If the game broke after the updates. The app turns some of these mods off in turn, the others stay on",
                "如果更新后游戏出错。程序会轮流停用其中一部分模组，其他模组保持启用"
            ),
        )
    };
    let find = secondary_button_icon(ui, ICON_SEARCH, label);
    if find.on_hover_text(hint).clicked() {
        *action = Some(Action::FindCulprit);
    }
}

/// A mod of the list: its icon and name, a mark if the last log blames it, the date of the update.
fn mod_row(
    app: &App,
    ui: &mut Ui,
    m: &ModInfo,
    updated: &UpdatedMod,
    (open, in_log): (bool, bool),
    icons: &mut Icons,
) -> Response {
    let date = egui::RichText::new(local_date_time(updated.published)).color(THEME.text_muted);
    let end = |ui: &mut Ui| {
        fold_mark(ui, open);
        ui.label(date.size(12.0));
    };
    wide_row(ui, open, Sense::click(), end, |ui| {
        mod_icon(app, ui, m, icons);
        let mark = (app.i18n.get(TranslationKey::ModsLogErrorBadge), THEME.accent_rose);
        name_with_tag(ui, &m.name, 14.0, THEME.text_primary, in_log.then_some(mark), 0.0);
    })
}

fn versions_hint() -> &'static str {
    tr!(
        "Версии, которые стояли у вас раньше. Программа скачает выбранную у Steam и заморозит её",
        "The versions you had before. The app downloads the one you pick from Steam and freezes it",
        "您以前使用过的版本。程序会从 Steam 下载所选版本并将其冻结"
    )
}

/// What the author wrote first about the version that was here since then: often its number.
fn first_words(notes: &[ChangeNote], version: &Version) -> Option<String> {
    let note = notes.iter().find(|note| note.time <= version.since + SAME_UPDATE)?;
    let line = note.text.lines().next()?;
    Some(short_name(line, 40))
}

/// The versions to go back to, as the items of a menu; the one that was picked.
fn version_items(
    state: &UpdatedState,
    ui: &mut Ui,
    m: &ModInfo,
    older: &[&Version],
    notes: &[ChangeNote],
) -> Option<Version> {
    let of_save = state.version_of_save(m, older);
    let mut picked = None;
    for &version in older.iter().take(OFFERED) {
        let mut label = tr!("с {}", "since {}", "{} 起", local_date_time(version.since));
        if let Some(words) = first_words(notes, version) {
            label.push_str(" · ");
            label.push_str(&words);
        }
        if of_save == Some(version) {
            label.push_str(tr!(" · при последнем сейве", " · at the last save", " · 上次存档时"));
        }
        if ui.button(label).clicked() {
            picked = Some(version.clone());
        }
    }
    picked
}

/// The same as a submenu of a Workshop mod's menu, and the way to the window with every update.
pub(crate) fn versions_submenu(state: &UpdatedState, ui: &mut Ui, m: &ModInfo, out: &mut Option<(String, Version)>) {
    let Some(item) = crate::app::changelog_id_of(m) else {
        return;
    };
    let older = state.older_versions(m);
    let menu = ui.menu_button(
        tr!("Версии мода", "Versions of the mod", "模组版本"),
        |ui| {
            let picked = version_items(state, ui, m, &older, &[]);
            if older.is_empty() {
                hint(ui, none_was_here());
            }
            ui.separator();
            let all = tr!("Все обновления…", "All updates…", "所有更新…");
            if ui.button(all).clicked() {
                open_changelog_window(ui.ctx(), &item);
                ui.close();
            }
            picked
        },
    );
    if !older.is_empty() {
        menu.response.on_hover_text(versions_hint());
    }
    if let Some(version) = menu.inner.flatten() {
        *out = Some((m.package_id.clone(), version));
    }
}

fn none_was_here() -> &'static str {
    tr!(
        "Другой версии у вас ещё не было",
        "You haven't had another version yet",
        "您还没有使用过其他版本"
    )
}

/// "What changed": the version that came with the update `note`, if it was on this computer.
/// `newer`: when the next update was published.
pub(super) fn version_of_note<'a>(older: &[&'a Version], note: u64, newer: Option<u64>) -> Option<&'a Version> {
    let came = |v: &&&Version| v.since + SAME_UPDATE >= note && newer.is_none_or(|newer| v.since + SAME_UPDATE < newer);
    older.iter().find(came).copied()
}

/// "What changed", above the updates: which of them can be brought back.
pub(super) fn which_come_back(ui: &mut Ui, older: &[&Version]) {
    let text = if older.is_empty() {
        tr!(
            "Можно вернуть версию, которая уже стояла у вас: номера остальных Steam не сообщает. Другой версии этого мода у вас ещё не было.",
            "A version you already had can be brought back: Steam doesn't tell the numbers of the others. You haven't had another version of this mod yet.",
            "只能恢复您曾使用过的版本：Steam 不提供其他版本的编号。您还没有使用过该模组的其他版本。"
        )
    } else {
        tr!(
            "Можно вернуть версии, которые уже стояли у вас: номера остальных Steam не сообщает. Программа скачает выбранную и заморозит её.",
            "The versions you already had can be brought back: Steam doesn't tell the numbers of the others. The app downloads the one you pick and freezes it.",
            "只能恢复您曾使用过的版本：Steam 不提供其他版本的编号。程序会下载所选版本并将其冻结。"
        )
    };
    hint(ui, text);
}

/// Under the row that was clicked: what can be done, and what the author wrote about the updates
/// later than `after`.
fn opened_mod(
    app: &App,
    ui: &mut Ui,
    m: &ModInfo,
    updated: &UpdatedMod,
    window: &ChangelogWindow,
    after: u64,
    action: &mut Option<Action>,
) {
    let t = app.i18n;
    let older = app.updated.older_versions(m);
    under_row(ui, 38, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
            if !older.is_empty() {
                let label = tr!("Вернуть версию…", "Restore a version…", "恢复版本…");
                let button = small_button_if(ui, !app.steamcmd_busy(), label, ButtonStyle::Secondary);
                let button = button.on_hover_text(versions_hint());
                let notes = window.notes.as_ref().and_then(|notes| notes.as_deref().ok());
                egui::Popup::menu(&button).show(|ui| {
                    if let Some(version) = version_items(&app.updated, ui, m, &older, notes.unwrap_or_default()) {
                        *action = Some(Action::Restore(updated.package_id.clone(), version));
                    }
                });
            }
            if small_button(ui, t.get(TranslationKey::ModsCtxFreeze), ButtonStyle::Secondary)
                .on_hover_text(tr!(
                    "Оставить эту версию и больше её не обновлять",
                    "Keep this version and don't update it any more",
                    "保留此版本，不再更新"
                ))
                .clicked()
            {
                *action = Some(Action::Freeze(updated.package_id.clone()));
            }
            if small_button(ui, t.get(TranslationKey::WsOpenInBrowser), ButtonStyle::Secondary).clicked() {
                open_external(crate::changelog::page_url(&updated.workshop_id));
            }
        });
        if older.is_empty() {
            hint(
                ui,
                tr!(
                    "Какая версия стояла раньше, неизвестно: в журнале Steam её уже нет",
                    "Which version was here before isn't known: Steam's log doesn't go back that far",
                    "无法得知之前的版本：Steam 日志中已没有记录"
                ),
            );
        }
        ui.add_space(4.0);
        if let Some(notes) = loaded_notes(ui, t, window) {
            let since = notes.iter().filter(|note| note.time > after);
            let (written, empty): (Vec<_>, Vec<_>) = since.partition(|note| !note.text.is_empty());
            for note in written {
                note_text(ui, t, window, note);
                ui.add_space(4.0);
            }
            if !empty.is_empty() {
                let text = tr!(
                    "Обновления без описания: {}",
                    "Updates without a description: {}",
                    "没有说明的更新：{}",
                    empty.len()
                );
                hint(ui, &text);
            }
        }
    });
}
