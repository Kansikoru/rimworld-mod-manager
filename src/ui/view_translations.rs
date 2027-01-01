//! Translations tab: the mods that need a translation with what was found for them, a Workshop
//! search by text, and the installed translations with the mods they are for.

use std::collections::HashMap;

use eframe::egui::{self, Color32, Response, Sense, Ui, Vec2};

use super::components::*;
use super::icons::*;
use super::pack_view::{fold_mark, mod_icon, name_with_tag, wide_row, wide_row_height, Icons, ModsAction};
use super::theme::THEME;
use super::view_mods::render_mod_icon_pill;
use crate::app::{App, ListedMods, ModTranslations, NoTranslations, Translated, TranslationsSection as Section};
use crate::i18n::{fmt, tr, TranslationKey};
use crate::models::{ModInfo, TranslationTargetLang};
use crate::workshop_search::WorkshopItemResult;

impl Section {
    fn title(self) -> &'static str {
        match self {
            Section::Mods => tr!("Для сборки", "For my mods", "为我的模组"),
            Section::Search => tr!("Поиск в Workshop", "Workshop search", "创意工坊搜索"),
            Section::Machine => tr!("Машинный перевод", "Machine translation", "机器翻译"),
            Section::Installed => tr!("Установленные", "Installed", "已安装"),
        }
    }

    fn icon(self) -> egui::ImageSource<'static> {
        match self {
            Section::Mods => ICON_MODS,
            Section::Search => ICON_SEARCH,
            Section::Machine => ICON_CAT_FRAMEWORK,
            Section::Installed => ICON_TRANSLATIONS,
        }
    }
}

/// What was clicked in the lists.
enum Action {
    /// Shows the translations found for a mod, or hides them.
    Fold(String, bool),
    Find(String),
    FindByHand(String),
    Tick(String, bool),
    Subscribe(String),
    Delete(String),
    /// Turns an installed translation on or off.
    Turn(String, bool),
}

/// The least width of the section list on the left.
const NAV_W: f32 = 244.0;

pub fn render_translations_view(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    let installed = app.translations_for_target_lang().len();
    let found = app.translations.batch_results.len();

    let searched = app.translations.search_results.len();
    let count_of = |item: Section| match item {
        Section::Mods => (found > 0).then_some(found),
        Section::Search => (searched > 0).then_some(searched),
        Section::Machine => None,
        Section::Installed => (installed > 0).then_some(installed),
    };
    let sections = [Section::Mods, Section::Search, Section::Machine, Section::Installed];
    let nav_w = side_nav_width(ui, sections.map(|i| (i.title(), count_of(i))), 34.0, NAV_W, 0.4);

    side_panel("translations_nav", nav_w, 10).show(ui, |ui| {
        ui.label(
            egui::RichText::new(t.get(TranslationKey::TransTitle))
                .color(THEME.text_primary)
                .size(18.0)
                .strong(),
        );
        ui.add_space(10.0);
        ui.label(
            egui::RichText::new(t.get(TranslationKey::TransTargetLang))
                .color(THEME.text_muted)
                .size(11.0)
                .strong(),
        );
        ui.add_space(2.0);
        // Dropdown of the most common languages, most popular first.
        // The language can't change under a running modpack search.
        let lang_text = |l: TranslationTargetLang| format!("{} ({})", l.label(), l.code());
        let before = app.translations.target_lang;
        let busy = app.is_batch_searching() || app.is_machine_translating() || app.model_download().is_some();
        ui.add_enabled_ui(!busy, |ui| {
            let combo = egui::ComboBox::from_id_salt("translation_target_language")
                .selected_text(chip_text(lang_text(app.translations.target_lang)))
                .width(ui.available_width() - 4.0);
            chip_combo(ui, combo, |ui| {
                for lang in TranslationTargetLang::POPULAR {
                    ui.selectable_value(&mut app.translations.target_lang, lang, lang_text(lang));
                }
            });
        });
        if app.translations.target_lang != before {
            // Results of another language would only confuse.
            app.translations.forget_found();
            app.machine.ticked.clear();
        }
        ui.add_space(4.0);
        ui.spacing_mut().item_spacing.y = 2.0;
        side_nav_group(ui, tr!("Переводы", "Translations", "翻译"), false);
        for item in sections {
            let count = count_of(item);
            let on = item == app.translations.section;
            if side_nav_item(ui, item.icon(), item.title(), on, false, count).clicked() {
                app.translations.section = item;
            }
        }
    });

    let mut icons = Vec::new();
    let mut actions = Vec::new();
    page_panel().show(ui, |ui| {
        cap_width(ui, 920.0);
        let section = app.translations.section;
        page_title(ui, section.title());
        ui.add_space(8.0);
        match section {
            Section::Mods => render_mods_section(app, ui, &mut icons, &mut actions),
            Section::Search => render_search_section(app, ui, &mut actions),
            Section::Machine => super::view_machine_translation::render(app, ui, &mut icons),
            Section::Installed => render_installed_section(app, ui, &mut icons, &mut actions),
        }
    });
    ModsAction::LoadIcons(icons).run(app);
    for action in actions {
        match action {
            Action::Fold(id, open) => {
                app.translations.folded.insert(id, open);
            }
            Action::Find(id) => app.find_translations_of(&id),
            Action::FindByHand(name) => app.find_translations_by_hand(&name),
            Action::Tick(id, on) => app.tick_translation(&id, on),
            Action::Subscribe(id) => app.subscribe_translation(&id),
            Action::Delete(id) => app.request_delete_single(&id),
            Action::Turn(id, on) => app.turn_translation(&id, on),
        }
    }
}

/// A list in a card as tall as the window leaves it: a line of controls, and the rows.
pub(super) fn list_card(
    ui: &mut Ui,
    app: &mut App,
    controls: impl FnOnce(&mut App, &mut Ui),
    rows: impl FnOnce(&mut App, &mut Ui),
) {
    let frame = egui::Frame {
        inner_margin: egui::Margin::same(8),
        ..raised_frame(8)
    };
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        controls(app, ui);
        ui.add_space(8.0);
        // The bar has a place of its own beside the rows.
        ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
        ui.spacing_mut().item_spacing.y = 2.0;
        rows(app, ui);
    });
}

/// A search field that takes what is left of the row, or a row of its own.
pub(super) fn list_search(ui: &mut Ui, query: &mut String, placeholder: &str) {
    // `available_width` tells the width of the next row.
    if ui.available_size_before_wrap().x < 180.0 {
        ui.end_row();
    }
    let width = ui.available_size_before_wrap().x.min(300.0);
    search_input_width(ui, query, placeholder, width);
}

/// The short label where a button with the long one would be wider than the window: it would
/// widen everything under it.
fn fitting<'a>(ui: &Ui, long: &'a str, short: &'a str) -> &'a str {
    if styled_button_width(ui, true, long) <= ui.available_width() {
        long
    } else {
        short
    }
}

fn subscribe_label(app: &App) -> &'static str {
    // SteamCMD downloads, the Steam client subscribes.
    let key = if app.steamcmd_active() {
        TranslationKey::TransBtnDownload
    } else {
        TranslationKey::TransBtnSubscribe
    };
    app.i18n.get(key)
}

fn workshop_button(ui: &mut Ui, id: &str) {
    if icon_button(ui, ICON_STEAM, Vec2::splat(14.0), THEME.text_muted)
        .on_hover_text(tr!("Открыть в Workshop", "Open on the Workshop", "在创意工坊中打开"))
        .clicked()
    {
        open_in_workshop_tab(ui.ctx(), id);
    }
}

/// The end of a row with a Workshop item: its page, and "Subscribe" unless it was pressed.
fn item_buttons(app: &App, ui: &mut Ui, id: &str, actions: &mut Vec<Action>) {
    workshop_button(ui, id);
    if app.translations.batch_subscribed.contains(id) {
        let text = tr!("подписка отправлена", "subscribed", "已订阅");
        tag(ui, text, THEME.accent_emerald);
    } else if small_button_if(ui, !app.steam_busy(), subscribe_label(app), ButtonStyle::Secondary).clicked() {
        actions.push(Action::Subscribe(id.to_string()));
    }
}

// ----- For my mods -----

fn render_mods_section(app: &mut App, ui: &mut Ui, icons: &mut Icons, actions: &mut Vec<Action>) {
    render_batch_search(app, ui);
    if app.translations.batch_searched || !app.translations.batch_checked.is_empty() {
        ui.add_space(6.0);
        render_batch_summary(app, ui);
    }
    ui.add_space(8.0);
    let controls = |app: &mut App, ui: &mut Ui| mods_controls(app, ui);
    list_card(ui, app, controls, |app, ui| mod_rows(app, ui, icons, actions));
}

/// Which mods to list, and a search by name through all of them.
fn mods_controls(app: &mut App, ui: &mut Ui) {
    let mods = app.mods_to_translate(false);
    let untranslated = mods.iter().filter(|(_, has)| has.is_none()).count();
    let (all, found) = (mods.len(), app.translations.batch_results.len());
    let choices = [
        (
            ListedMods::Untranslated,
            tr!("Без перевода", "Untranslated", "未翻译"),
            untranslated,
        ),
        (ListedMods::Found, tr!("Найдены", "Found", "已找到"), found),
        (ListedMods::All, tr!("Все", "All", "全部"), all),
    ];
    let tr = &mut app.translations;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(8.0);
        for (listed, label, count) in choices {
            let on = tr.mod_query.trim().is_empty() && tr.listed == listed;
            if chip(ui, None, label, count, on).clicked() {
                tr.listed = listed;
                tr.mod_query.clear();
            }
        }
        list_search(ui, &mut tr.mod_query, tr!("Поиск мода", "Search mods", "搜索模组"));
    });
}

fn mod_rows(app: &App, ui: &mut Ui, icons: &mut Icons, actions: &mut Vec<Action>) {
    let tr = &app.translations;
    let query = tr.mod_query.trim().to_lowercase();
    // What is searched for is found whatever it has, and turned off too.
    let listed = if query.is_empty() { tr.listed } else { ListedMods::All };
    let found: HashMap<&str, &ModTranslations> = tr.batch_results.iter().map(|r| (r.package_id.as_str(), r)).collect();
    let mut mods: Vec<ModRow> = app
        .mods_to_translate(!query.is_empty())
        .into_iter()
        .map(|(m, has)| {
            let id = m.package_id.to_lowercase();
            let found = found.get(id.as_str()).copied();
            ModRow { m, id, has, found }
        })
        .filter(|row| match listed {
            ListedMods::Untranslated => row.has.is_none(),
            ListedMods::Found | ListedMods::Renewed | ListedMods::Partly => row.found.is_some(),
            ListedMods::All => row.m.name.to_lowercase().contains(&query) || row.id.contains(&query),
        })
        .collect();
    mods.sort_by_cached_key(|row| row.m.name.to_lowercase());
    egui::ScrollArea::vertical()
        .id_salt("translations_mods")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if mods.is_empty() {
                hint(ui, nothing_listed(app, listed));
            }
            for row in &mods {
                // Found for the whole modpack: all of them to look through at once.
                let open = tr.folded.get(&row.id).copied().unwrap_or(listed == ListedMods::Found);
                if row.show(app, ui, open, icons).clicked() {
                    actions.push(Action::Fold(row.id.clone(), !open));
                    if !open && row.found.is_none() && !tr.answers.contains_key(&row.id) {
                        actions.push(Action::Find(row.id.clone()));
                    }
                }
                if open {
                    row.show_found(app, ui, actions);
                }
            }
        });
}

fn nothing_listed(app: &App, listed: ListedMods) -> &'static str {
    if listed == ListedMods::All {
        return tr!("Таких модов нет.", "No such mods.", "没有这样的模组。");
    }
    if listed == ListedMods::Untranslated {
        return tr!(
            "У всех включённых модов этот язык уже есть.",
            "Every enabled mod has this language already.",
            "所有已启用的模组都已有该语言。"
        );
    }
    match app.translations.why_empty() {
        NoTranslations::NotSearched => tr!(
            "Нажмите «Найти переводы для сборки»: программа проверит все активные моды и покажет найденные переводы здесь.",
            "Press \"Find translations for my mods\": the program checks every active mod and lists the translations it finds here.",
            "点击「为我的模组查找翻译」：程序会检查所有已启用的模组，并在此列出找到的翻译。"
        ),
        NoTranslations::Searching => tr!(
            "Ищу... Найденные переводы появятся здесь сразу.",
            "Searching... Found translations show up here right away.",
            "搜索中... 找到的翻译会立即显示在这里。"
        ),
        NoTranslations::NothingToSearch => tr!(
            "Искать нечего: нет активных модов, которым нужен перевод на этот язык.",
            "Nothing to search: no active mod needs a translation into this language.",
            "无需搜索：没有需要该语言翻译的已启用模组。"
        ),
        NoTranslations::NoAnswer => tr!(
            "Steam не ответил ни на один запрос. Проверьте интернет и запустите поиск ещё раз.",
            "Steam didn't answer a single request. Check your internet connection and search again.",
            "Steam 没有响应任何请求。请检查网络连接后重新搜索。"
        ),
        NoTranslations::NotFound => tr!(
            "Для проверенных модов подходящих переводов не нашлось.",
            "No matching translations found for the checked mods.",
            "未找到已检查模组的匹配翻译。"
        ),
    }
}

/// A mod of the list.
struct ModRow<'a> {
    m: &'a ModInfo,
    /// Its package ID in lower case.
    id: String,
    has: Option<Translated>,
    found: Option<&'a ModTranslations>,
}

impl ModRow<'_> {
    fn show(&self, app: &App, ui: &mut Ui, open: bool, icons: &mut Icons) -> Response {
        let tr = &app.translations;
        let answer = tr.answers.get(&self.id);
        let end = |ui: &mut Ui| {
            if tr.asked.contains_key(&self.id) {
                ui.add(egui::Spinner::new().size(14.0));
                return;
            }
            if open || self.found.is_some() || answer.is_some() {
                fold_mark(ui, open);
            } else {
                ui.add(svg_icon(ICON_SEARCH, Vec2::splat(14.0), THEME.text_muted));
            }
            let state = match (self.found, answer, self.has) {
                (Some(found), ..) => {
                    let text = tr!("найдено: {}", "found: {}", "找到：{}", found.items.len());
                    tag(ui, &text, THEME.accent_cyan);
                    return;
                }
                (_, Some(Ok(())), _) => tr!("не найдено", "none found", "未找到"),
                (_, Some(Err(_)), _) => tr!("Steam не ответил", "no answer from Steam", "Steam 无响应"),
                (.., Some(Translated::BuiltIn)) => tr!("есть в моде", "in the mod itself", "模组自带"),
                (.., Some(Translated::Installed)) => tr!("переведён", "translated", "已翻译"),
                (.., Some(Translated::TurnedOff)) => tr!("перевод выключен", "translation is off", "翻译未启用"),
                _ => return,
            };
            ui.label(egui::RichText::new(state).color(THEME.text_muted).size(12.0));
        };
        let row = wide_row(ui, open, Sense::click(), end, |ui| {
            mod_icon(app, ui, self.m, icons);
            // In a narrow window the name is worth more.
            let room = ui.available_width() - 120.0;
            let chosen = self.chosen(app).filter(|(text, _)| badge_width(ui, text) < room);
            name_with_tag(ui, &self.m.name, 14.0, THEME.text_primary, chosen, 0.0);
        });
        if self.found.is_some() || answer.is_some() {
            return row;
        }
        row.on_hover_text(tr!(
            "Найти перевод этого мода",
            "Find a translation of this mod",
            "查找此模组的翻译"
        ))
    }

    /// Of the found translations: one is installed already, or too many are ticked.
    fn chosen(&self, app: &App) -> Option<(&'static str, Color32)> {
        let found = self.found?;
        let tr = &app.translations;
        let taken = |id: &String| tr.batch_checked.contains(id) || tr.batch_subscribed.contains(id);
        let n = found.items.iter().filter(|i| taken(&i.id)).count();
        if n + usize::from(found.has_installed) > 1 {
            // Two translations of one mod are a duplicate.
            let text = tr!("выбрано больше одного", "more than one chosen", "选择了多个");
            return Some((text, THEME.accent_amber));
        }
        let text = tr!("перевод уже установлен", "already translated", "已安装翻译");
        found.has_installed.then_some((text, THEME.accent_emerald))
    }

    /// Under the row: the translations, or why there are none.
    fn show_found(&self, app: &App, ui: &mut Ui, actions: &mut Vec<Action>) {
        let tr = &app.translations;
        let margin = egui::Margin {
            left: 38,
            right: 10,
            top: 2,
            bottom: 8,
        };
        egui::Frame::NONE.inner_margin(margin).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(found) = self.found {
                for item in &found.items {
                    found_item(app, ui, item, actions);
                }
                return;
            }
            let again = |ui: &mut Ui, text: &str, button: &str| {
                hint(ui, text);
                small_button(ui, button, ButtonStyle::Secondary).clicked()
            };
            match tr.answers.get(&self.id) {
                _ if tr.asked.contains_key(&self.id) => hint(ui, tr!("Ищу перевод...", "Searching...", "正在搜索...")),
                Some(Ok(())) => {
                    let text = tr!(
                        "Подходящих переводов в Workshop не нашлось.",
                        "No matching translations on the Workshop.",
                        "创意工坊中没有匹配的翻译。"
                    );
                    if again(ui, text, tr!("Искать вручную", "Search by hand", "手动搜索")) {
                        actions.push(Action::FindByHand(self.m.name.clone()));
                    }
                }
                Some(Err(e)) => {
                    if again(ui, e, tr!("Повторить", "Try again", "重试")) {
                        actions.push(Action::Find(self.id.clone()));
                    }
                }
                None => {
                    if small_button(
                        ui,
                        tr!("Найти перевод", "Find a translation", "查找翻译"),
                        ButtonStyle::Secondary,
                    )
                    .clicked()
                    {
                        actions.push(Action::Find(self.id.clone()));
                    }
                }
            }
        });
    }
}

/// A found translation: a tick for the common button, or a button of its own.
fn found_item(app: &App, ui: &mut Ui, item: &WorkshopItemResult, actions: &mut Vec<Action>) {
    let size = Vec2::new(ui.available_width(), badge_height(ui).max(24.0) + 4.0);
    ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        item_buttons(app, ui, &item.id, actions);
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            if !app.translations.batch_subscribed.contains(&item.id) {
                let mut on = app.translations.batch_checked.contains(&item.id);
                if ui.checkbox(&mut on, "").changed() {
                    actions.push(Action::Tick(item.id.clone(), on));
                }
            }
            let title = egui::RichText::new(&item.title).color(THEME.text_primary);
            ui.add(egui::Label::new(title).truncate());
        });
    });
}

/// "Find translations for my mods", or how far the search is.
fn render_batch_search(app: &mut App, ui: &mut Ui) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if app.is_batch_searching() {
            if danger_button_icon(ui, ICON_STOP, tr!("Остановить", "Stop", "停止")).clicked() {
                app.stop_batch_translation_search();
            }
            let (done, total) = app.translations.batch_progress;
            ui.add(
                egui::ProgressBar::new(if total > 0 { done as f32 / total as f32 } else { 0.0 })
                    .desired_width(240.0)
                    .fill(THEME.accent_purple)
                    .text(format!("{done} / {total}")),
            );
            return;
        }
        let lang = app.translations.target_lang.label();
        // Not before the mods are read: there would seem to be none to search for.
        let ready = !app.all_mods.is_empty();
        let label = tr!("Найти переводы для сборки", "Find translations for my mods", "为我的模组查找翻译");
        let label = fitting(ui, label, tr!("Найти переводы", "Find translations", "查找翻译"));
        if button_if(ui, ready, Some(ICON_SEARCH), label, ButtonStyle::Primary)
            .on_hover_text(tr!(
                "Ищет перевод на {} для каждого активного мода. Показывает только переводы, в названии которых есть название мода. Моды, где этот язык уже есть, пропускаются. Уже скачанные, но выключенные переводы сначала включаются.",
                "Looks for a {} translation of every active mod. Shows only translations whose title has the mod's name. Mods that already have this language are skipped. Translations already on disk but off are turned on first.", "为每个已启用的模组查找 {} 翻译。只显示标题中含有该模组名称的翻译。已经有该语言的模组会被跳过。本地已有但未启用的翻译会先被启用。",
                lang
            ))
            .clicked()
        {
            app.start_batch_translation_search();
        }
    });
}

/// The modpack-wide search in numbers, and the buttons for the ticked translations.
fn render_batch_summary(app: &mut App, ui: &mut Ui) {
    let lang = app.translations.batch_lang.label();
    let (done, total) = app.translations.batch_progress;
    let found_items: usize = app.translations.batch_results.iter().map(|r| r.items.len()).sum();

    let mut summary = tr!(
        "Модов с переводом на {}: {} (проверено {} из {})",
        "Mods with a {} translation: {} (checked {} of {})",
        "有 {} 翻译的模组：{}（已检查 {}/{}）",
        lang,
        app.translations.batch_results.len(),
        done,
        total
    );
    if app.translations.batch_skipped > 0 {
        summary.push_str(&tr!(
            " · пропущено {}: язык уже есть",
            " · {} skipped: language already there",
            " · 已跳过 {} 个：已有该语言",
            app.translations.batch_skipped
        ));
    }
    if app.translations.batch_errors > 0 {
        summary.push_str(&tr!(
            " · без ответа Steam: {}",
            " · no answer from Steam: {}",
            " · Steam 无响应：{}",
            app.translations.batch_errors
        ));
    }
    ui.label(egui::RichText::new(summary).color(THEME.text_secondary).size(12.0));

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(8.0);
        let n = app.translations.batch_checked.len();
        let key = if app.steamcmd_active() {
            TranslationKey::NameSearchDownload
        } else {
            TranslationKey::NameSearchSubscribe
        };
        let label = fmt(app.i18n.get(key), &[&n.to_string()]);
        let short = format!("{} ({n})", subscribe_label(app));
        let label = fitting(ui, &label, &short);
        ui.add_enabled_ui(n > 0 && !app.steam_busy(), |ui| {
            if secondary_button_icon(ui, ICON_PLUS, label).clicked() {
                app.subscribe_checked_translations();
            }
        });
        if found_items > 0 && !app.is_batch_searching() {
            let text = tr!("Отметить лучшие", "Tick the best", "选择最佳");
            let hint = tr!(
                "По одному переводу на каждый мод, у которого его ещё нет. Галочки, которые вы сняли сами, не возвращаются.",
                "One translation for each mod that has none yet. The ticks you removed yourself don't come back.",
                "为每个尚无翻译的模组选择一个翻译。您手动取消的勾选不会恢复。"
            );
            if small_button(ui, text, ButtonStyle::Secondary).on_hover_text(hint).clicked() {
                app.tick_best_translations();
            }
            if small_button(ui, tr!("Снять все", "Untick all", "全不选"), ButtonStyle::Secondary).clicked() {
                app.translations.batch_checked.clear();
            }
        }
    });
    ui.add_space(4.0);
}

// ----- Workshop search -----

fn render_search_section(app: &mut App, ui: &mut Ui, actions: &mut Vec<Action>) {
    let t = app.i18n;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        // Leave room for the "Search" button (icon + label + padding), whatever the language.
        let button_w = 12.0 * 2.0 + 16.0 + 8.0 + badge_width(ui, t.get(TranslationKey::TransBtnSearch)) + 4.0;
        let field_w = (ui.available_width() - button_w - 16.0).max(120.0);
        let placeholder = t.get(TranslationKey::TransSearchPlaceholder);
        search_input_width(ui, &mut app.translations.search_query, placeholder, field_w);
        let idle = app.translations.search_rx.is_none();
        let label = t.get(TranslationKey::TransBtnSearch);
        if button_if(ui, idle, Some(ICON_SEARCH), label, ButtonStyle::Secondary).clicked() {
            app.search_workshop_custom();
        }
    });
    ui.add_space(8.0);
    if app.translations.search_results.is_empty() {
        full_card(ui, |ui| hint(ui, t.get(TranslationKey::TransSearchHint)));
        return;
    }
    let installed = app.installed_workshop_ids();
    // Taken out for a moment: a row asks for its picture as it is drawn.
    let items = std::mem::take(&mut app.translations.search_results);
    let rows = |app: &mut App, ui: &mut Ui| {
        egui::ScrollArea::vertical()
            .id_salt("translations_search")
            .auto_shrink([false, false])
            .show_rows(ui, wide_row_height(ui), items.len(), |ui, range| {
                for item in &items[range] {
                    let url = item.preview_url.as_deref();
                    let picture = url.and_then(|url| app.workshop_preview(url, 64));
                    let end = |ui: &mut Ui| {
                        if installed.contains(&item.id) {
                            let text = tr!("установлен", "installed", "已安装");
                            tag(ui, text, THEME.accent_emerald);
                        } else {
                            item_buttons(app, ui, &item.id, actions);
                        }
                    };
                    wide_row(ui, false, Sense::hover(), end, |ui| {
                        render_mod_icon_pill(ui, None, false, picture.as_ref());
                        name_with_tag(ui, &item.title, 14.0, THEME.text_primary, None, 0.0);
                    });
                }
            });
    };
    list_card(ui, app, |_, _| {}, rows);
    app.translations.search_results = items;
}

// ----- Installed translations -----

fn render_installed_section(app: &mut App, ui: &mut Ui, icons: &mut Icons, actions: &mut Vec<Action>) {
    let t = app.i18n;
    // The list that "Delete all translations" acts on: the chosen language only.
    let count = app.translations_for_target_lang().len();
    if count == 0 {
        let text = t.get(TranslationKey::TransCleanNotice);
        full_card(ui, |ui| hint(ui, text));
        return;
    }
    let controls = |app: &mut App, ui: &mut Ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(8.0);
            let placeholder = tr!("Мод или перевод", "Mod or translation", "模组或翻译");
            list_search(ui, &mut app.translations.installed_query, placeholder);
            let label = t.get(TranslationKey::TransBtnDeleteAll);
            let room = ui.available_size_before_wrap().x - styled_button_width(ui, true, label) - 8.0;
            ui.add_space(room.max(0.0));
            if danger_button_icon(ui, ICON_TRASH, label).clicked() {
                app.request_delete_translations();
            }
        });
    };
    list_card(ui, app, controls, |app, ui| installed_rows(app, ui, icons, actions));
}

/// The translations by the names of the mods they are for.
fn installed_rows(app: &App, ui: &mut Ui, icons: &mut Icons, actions: &mut Vec<Action>) {
    let query = app.translations.installed_query.trim().to_lowercase();
    let mut rows: Vec<(&str, &ModInfo)> = app
        .translations_for_target_lang()
        .into_iter()
        .map(|m| {
            let of = m.parent_package_id.as_deref().and_then(|id| app.find_mod(id));
            (of.unwrap_or(m).name.as_str(), m)
        })
        .filter(|(of, m)| of.to_lowercase().contains(&query) || m.name.to_lowercase().contains(&query))
        .collect();
    rows.sort_by_cached_key(|(of, _)| of.to_lowercase());
    egui::ScrollArea::vertical()
        .id_salt("translations_installed")
        .auto_shrink([false, false])
        .show_rows(ui, wide_row_height(ui), rows.len(), |ui, range| {
            for (of, m) in &rows[range] {
                installed_row(app, ui, of, m, icons, actions);
            }
        });
}

/// The picture of a translation is mostly the one of its mod with a flag: it tells both.
fn installed_row(app: &App, ui: &mut Ui, of: &str, m: &ModInfo, icons: &mut Icons, actions: &mut Vec<Action>) {
    let end = |ui: &mut Ui| {
        if icon_button(ui, ICON_TRASH, Vec2::splat(14.0), THEME.text_muted)
            .on_hover_text(tr!("Удалить и отписаться", "Delete and unsubscribe", "删除并取消订阅"))
            .clicked()
        {
            actions.push(Action::Delete(m.package_id.clone()));
        }
        if let Some(item) = crate::app::workshop_id_of(m) {
            workshop_button(ui, &item);
        }
        let was = app.active_mods.iter().any(|id| id.eq_ignore_ascii_case(&m.package_id));
        let mut on = was;
        // Without its mod it does nothing and would only ask for it.
        let of_use = was || app.original_is_on(m);
        ui.add_enabled_ui(of_use, |ui| {
            let switch = row_switch(ui, &m.package_id, &mut on).on_disabled_hover_text(tr!(
                "Сначала включите сам мод",
                "Turn on the mod itself first",
                "请先启用模组本身"
            ));
            switch.on_hover_text(if was {
                tr!("Выключить перевод", "Turn the translation off", "关闭翻译")
            } else {
                tr!("Включить перевод", "Turn the translation on", "启用翻译")
            });
        });
        if on != was {
            actions.push(Action::Turn(m.package_id.clone(), on));
        }
    };
    // Two columns where there is room: the mod, its translation. By the whole row, so they
    // stand in one line whatever a row has at its end.
    let row = ui.available_width();
    wide_row(ui, false, Sense::hover(), end, |ui| {
        mod_icon(app, ui, m, icons);
        let (left, width) = (ui.cursor().left(), ui.available_width());
        let both = of != m.name && row > 540.0;
        let column = if both { row * 0.38 } else { width };
        name_with_tag(ui, of, 14.0, THEME.text_primary, None, width - column);
        if both {
            ui.add_space(left + column - ui.cursor().left());
            let title = egui::RichText::new(&m.name).color(THEME.text_muted).size(12.0);
            ui.add(egui::Label::new(title).truncate());
        }
    });
}
