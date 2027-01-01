//! The "Machine translation" section of the Translations tab, and the translator's card in Settings.

use eframe::egui::{self, Response, Sense, Ui, Vec2};

use super::components::*;
use super::icons::*;
use super::pack_view::{menu_delete_item, menu_item, mod_icon, name_with_tag, wide_row, Icons};
use super::theme::THEME;
use super::view_mods::update_sweep;
use super::view_translations::{list_card, list_search};
use crate::app::{App, AppTab, ListedMods, Made, Translated};
use crate::i18n::tr;
use crate::models::TranslationTargetLang;

fn from_language(code: &str) -> &'static str {
    match code {
        "zh" => tr!("С китайского", "From Chinese", "从中文"),
        "ja" => tr!("С японского", "From Japanese", "从日语"),
        "ko" => tr!("С корейского", "From Korean", "从韩语"),
        "ru" => tr!("С русского", "From Russian", "从俄语"),
        _ => tr!("С английского", "From English", "从英语"),
    }
}

/// What the translator needs for the chosen language: downloaded, or a button for it.
pub fn models_card(app: &mut App, ui: &mut Ui) {
    let sources = app.machine_sources();
    let download = app.model_download();
    full_card(ui, |ui| {
        group_title(ui, tr!("Переводчик модов", "Mod translator", "模组翻译器"));
        if !crate::translator::models::processor_fits() {
            wrapped(
                ui,
                tr!(
                    "Процессор этого компьютера слишком старый для переводчика.",
                    "This computer's processor is too old for the translator.",
                    "此电脑的处理器过旧，无法使用翻译器。"
                ),
                THEME.accent_amber,
            );
            return;
        }
        hint(
            ui,
            tr!(
                "Если у мода нет перевода, программа переведёт его сама. Скачайте язык, с которого переводить: чаще всего нужен английский. Весит он 20-60 МБ, качается с сервера Mozilla.\nПеревод машинный, ошибки будут, особенно в коротких надписях. Если в Workshop есть готовый перевод, берите его.",
                "If a mod has no translation, the app can translate it for you. Download the language to translate from: mostly it is English. It is 20-60 MB and comes from Mozilla's server.\nIt is a machine translation, so expect mistakes, above all in short labels. If the Workshop has a ready translation, take that one.",
                "如果模组没有翻译，程序可以为您翻译。请下载源语言：通常是英语。大小为 20-60 MB，从 Mozilla 服务器下载。\n这是机器翻译，难免有错误，尤其是短标签。如果创意工坊有现成的翻译，请优先使用。"
            ),
        );
        ui.add_space(6.0);
        let text = |l: TranslationTargetLang| format!("{} ({})", l.label(), l.code());
        ui.horizontal(|ui| {
            ui.set_min_height(30.0);
            ui.label(tr!("Переводить на", "Translate into", "翻译为"));
            let before = app.translations.target_lang;
            let free = download.is_none() && !app.is_machine_translating() && !app.is_batch_searching();
            ui.add_enabled_ui(free, |ui| {
                let combo = egui::ComboBox::from_id_salt("machine_language").selected_text(chip_text(text(before)));
                chip_combo(ui, combo, |ui| {
                    for lang in TranslationTargetLang::POPULAR {
                        ui.selectable_value(&mut app.translations.target_lang, lang, text(lang));
                    }
                });
            });
            if app.translations.target_lang != before {
                app.translations.forget_found();
                app.machine.ticked.clear();
            }
        });
        ui.add_space(6.0);
        let (mut wanted, mut unwanted) = (None, None);
        let busy = download.is_some() || app.is_machine_translating();
        for (from, there) in sources {
            let size = Vec2::new(ui.available_width(), 30.0);
            ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if let Some(bytes) = app.model_size(from) {
                    let remove = icon_button(ui, ICON_TRASH, Vec2::splat(14.0), THEME.text_muted);
                    let about = if from == "en" {
                        tr!(
                            "Удалить с диска. Другие языки переводятся через английский и без него не работают",
                            "Delete from the disk. The other languages go through English and don't work without it",
                            "从磁盘删除。其他语言都要经过英语翻译，没有它就无法使用"
                        )
                    } else {
                        tr!("Удалить с диска", "Delete from the disk", "从磁盘删除")
                    };
                    if remove.on_hover_text(about).clicked() && !busy {
                        unwanted = Some(from);
                    }
                    let size = tr!("{} МБ", "{} MB", "{} MB", (bytes as f64 / 1_048_576.0).ceil());
                    ui.label(egui::RichText::new(size).color(THEME.text_muted).size(12.0));
                }
                match download {
                    _ if there => {
                        tag(ui, tr!("скачан", "downloaded", "已下载"), THEME.accent_emerald);
                    }
                    Some((this, done, total)) if this == from => {
                        if small_button_if(ui, true, tr!("Отменить", "Cancel", "取消"), ButtonStyle::Secondary)
                            .clicked()
                        {
                            app.stop_model_download();
                        }
                        let share = if total > 0 { done as f32 / total as f32 } else { 0.0 };
                        let mb = |bytes: u64| bytes as f32 / 1_048_576.0;
                        ui.add(
                            egui::ProgressBar::new(share)
                                .desired_width(160.0)
                                .fill(THEME.accent_purple)
                                .text(format!("{:.0} / {:.0} MB", mb(done), mb(total))),
                        );
                    }
                    _ => {
                        let label = tr!("Скачать", "Download", "下载");
                        if small_button_if(ui, download.is_none(), label, ButtonStyle::Secondary).clicked() {
                            wanted = Some(from);
                        }
                    }
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.label(egui::RichText::new(from_language(from)).color(THEME.text_primary));
                });
            });
        }
        if let Some(from) = wanted {
            app.download_model(from);
        }
        if let Some(from) = unwanted {
            app.remove_model(from);
        }
    });
}

enum Action {
    Tick(String),
    /// Everything from the row clicked last to this one.
    TickTo(String),
    Sweep(String),
    /// These are ticked and no others.
    Only(Vec<String>),
    Translate(Vec<String>),
    Remove(Vec<String>),
}

pub fn render(app: &mut App, ui: &mut Ui, icons: &mut Icons) {
    super::guide::mark(
        ui,
        super::guide::Place::MachineTranslation,
        ui.available_rect_before_wrap(),
    );
    let main_there = app.machine_sources().first().is_some_and(|(_, there)| *there);
    if !main_there {
        full_card(ui, |ui| {
            hint(
                ui,
                tr!(
                    "Сначала скачайте язык, с которого переводить: чаще всего нужен английский.",
                    "First download the language to translate from: mostly it is English.",
                    "请先下载源语言：通常是英语。"
                ),
            );
            ui.add_space(6.0);
            languages_button(app, ui);
        });
        return;
    }
    hint(
        ui,
        tr!(
            "Отметьте моды и нажмите «Перевести». Перевод хранится отдельно, сами моды не меняются. Ошибки будут, особенно в коротких надписях: если в Workshop есть готовый перевод, берите его.",
            "Tick mods and press Translate. The translation is kept apart, the mods themselves don't change. Expect mistakes, above all in short labels: if the Workshop has a ready translation, take that one.",
            "勾选模组并点击「翻译」。翻译单独保存，模组本身不会改变。难免有错误，尤其是短标签：如果创意工坊有现成的翻译，请优先使用。"
        ),
    );
    ui.add_space(6.0);
    words_row(app, ui);
    ui.add_space(6.0);
    work_row(app, ui);
    for problem in &app.machine.problems {
        wrapped(ui, problem, THEME.accent_amber);
    }
    ui.add_space(8.0);
    mods_list(app, ui, icons);
}

/// The player's own words not to translate.
fn words_row(app: &mut App, ui: &mut Ui) {
    let busy = app.is_machine_translating();
    ui.horizontal(|ui| {
        ui.label(tr!("Не переводить:", "Don't translate:", "不翻译："));
        let width = ui.available_width();
        let field = egui::TextEdit::singleline(app.machine_words())
            .hint_text("Black Widow, Starlight, -Poncho")
            .desired_width(width);
        let field = ui.add_enabled(!busy, field).on_hover_text(tr!(
            "Слова и названия через запятую. Модели вроде AK-47 и придуманные имена программа оставляет сама. Если она приняла за имя обычное слово, впишите его с минусом: -Poncho. Потом переведите мод ещё раз: изменятся только строки с этими словами.",
            "Words and names, by commas. Models like AK-47 and made-up names are left alone without that. If an ordinary word was taken for a name, put it here with a minus: -Poncho. Then translate the mod again: only the lines with these words change.",
            "用逗号分隔的词和名称。AK-47 之类的型号和自创名称会自动保留。如果普通词被误认为名称，请加减号写在这里：-Poncho。然后重新翻译该模组：只有含这些词的行会改变。"
        ));
        if field.lost_focus() {
            app.save_machine_words();
        }
    });
}

/// To the languages in Settings.
fn languages_button(app: &mut App, ui: &mut Ui) {
    let there = tr!(
        "Открыть в Настройках: там скачиваются языки",
        "Open in Settings: languages are downloaded there",
        "在设置中打开：可在那里下载语言"
    );
    if secondary_button(ui, tr!("Языки", "Languages", "语言"))
        .on_hover_text(there)
        .clicked()
    {
        app.current_tab = AppTab::Settings;
        super::view_settings::open_section_named(ui.ctx(), super::view_settings::Section::Translator);
    }
}

/// "Translate", or how far it is.
fn work_row(app: &mut App, ui: &mut Ui) {
    let progress = app.machine_job().map(|job| (job.name.clone(), job.mods, job.texts));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(8.0);
        if let Some((name, (at, mods), (done, texts))) = progress {
            if danger_button_icon(ui, ICON_STOP, tr!("Остановить", "Stop", "停止")).clicked() {
                app.stop_machine_translation();
            }
            if texts == 0 {
                ui.spinner();
                ui.label(tr!("Читаю моды...", "Reading the mods...", "正在读取模组..."));
                return;
            }
            let share = done as f32 / texts as f32;
            let bar = egui::ProgressBar::new(share)
                .desired_width(200.0)
                .fill(THEME.accent_purple);
            ui.add(bar.text(format!("{done} / {texts}")));
            ui.add(egui::Label::new(format!("{at}/{mods}  {name}")).truncate());
            return;
        }
        let n = app.machine.ticked.len();
        let label = tr!("Перевести: {}", "Translate: {}", "翻译：{}", n);
        if button_if(ui, n > 0, Some(ICON_TRANSLATIONS), &label, ButtonStyle::Primary).clicked() {
            app.start_machine_translation();
        }
        languages_button(app, ui);
        if n > 0 && secondary_button(ui, tr!("Снять отметки", "Clear", "清除勾选")).clicked() {
            app.machine.ticked.clear();
        }
    });
}

struct Row {
    m: crate::models::ModInfo,
    id: String,
    has: Option<Translated>,
    made: Option<usize>,
    /// Texts that came into the mod after it was translated here.
    new: usize,
    /// Texts that somebody else's translation leaves out.
    left_out: usize,
}

fn mods_list(app: &mut App, ui: &mut Ui, icons: &mut Icons) {
    let made = app.machine_made();
    let missing = app.machine_missing();
    let language = app.translations.target_lang.game_folder();
    let query = app.machine.query.trim().to_lowercase();
    let listed = if query.is_empty() {
        app.machine.listed
    } else {
        ListedMods::All
    };
    let own = |m: &crate::models::ModInfo| m.package_id.eq_ignore_ascii_case(crate::translator::pack::PACKAGE_ID);
    let row_of = |(m, has): (&crate::models::ModInfo, Option<Translated>)| {
        let id = m.package_id.to_lowercase();
        let made = made.iter().position(|one| one.id == id && one.language == language);
        let plain = crate::mod_content::plain_id(&id);
        let new = made.and_then(|_| missing.new.get(&plain).copied());
        let left_out = missing.partly.get(&plain).filter(|_| made.is_none()).copied();
        (!own(m)).then(|| Row {
            new: new.unwrap_or(0),
            left_out: left_out.unwrap_or(0),
            m: m.clone(),
            id,
            has,
            made,
        })
    };
    let rows_of =
        |off_too: bool| -> Vec<Row> { app.mods_to_translate(off_too).into_iter().filter_map(row_of).collect() };
    // The numbers are of the modpack; a search looks through the mods that are off, too.
    let all = rows_of(false);
    let fits = |row: &Row, listed: ListedMods| match listed {
        ListedMods::Untranslated => row.has.is_none() && row.made.is_none(),
        ListedMods::Found => row.made.is_some(),
        ListedMods::Renewed => row.new > 0,
        ListedMods::Partly => row.left_out > 0,
        ListedMods::All => true,
    };
    let searched = |row: &Row| row.m.name.to_lowercase().contains(&query) || row.id.contains(&query);
    let choices = [
        (ListedMods::Untranslated, tr!("Без перевода", "Untranslated", "未翻译")),
        (
            ListedMods::Found,
            tr!("Переведены здесь", "Translated here", "在此翻译"),
        ),
        (ListedMods::Renewed, tr!("Есть новый текст", "New texts", "有新文本")),
        (
            ListedMods::Partly,
            tr!("Переведены не полностью", "Translated in part", "部分翻译"),
        ),
        (ListedMods::All, tr!("Все", "All", "全部")),
    ]
    .map(|(l, label)| (l, label, all.iter().filter(|row| fits(row, l)).count()));
    let mut rows: Vec<Row> = if query.is_empty() {
        all.into_iter().filter(|row| fits(row, listed)).collect()
    } else {
        rows_of(true).into_iter().filter(searched).collect()
    };
    rows.sort_by_cached_key(|row| row.m.name.to_lowercase());

    let ids: Vec<String> = rows.iter().map(|row| row.id.clone()).collect();
    let busy = app.is_machine_translating();
    let controls = |app: &mut App, ui: &mut Ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(8.0);
            for (l, label, count) in choices {
                if matches!(l, ListedMods::Renewed | ListedMods::Partly) && count == 0 && listed != l {
                    continue;
                }
                if chip(ui, None, label, count, query.is_empty() && listed == l).clicked() {
                    app.machine.listed = l;
                    app.machine.query.clear();
                }
            }
            let label = tr!("Отметить все", "Tick all", "全部勾选");
            if chip_button(ui, !busy && !ids.is_empty(), label).clicked() {
                app.machine.ticked.extend(ids.iter().cloned());
            }
            list_search(ui, &mut app.machine.query, tr!("Поиск мода", "Search mods", "搜索模组"));
        });
    };
    let mut actions = Vec::new();
    list_card(ui, app, controls, |app, ui| {
        egui::ScrollArea::vertical()
            .id_salt("machine_mods")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if rows.is_empty() {
                    hint(ui, tr!("Здесь пусто.", "Nothing here.", "这里是空的。"));
                }
                // What the menu of a ticked row is for: the ticked ones, in the order of the list.
                let ticked: Vec<&Row> = rows.iter().filter(|row| app.machine.ticked.contains(&row.id)).collect();
                let mut places = Vec::new();
                for (at, row) in rows.iter().enumerate() {
                    let here = row.made.map(|at| &made[at]);
                    let response = show_row(app, ui, row, here, busy, icons, &mut actions);
                    places.push((at, response.rect));
                    if busy {
                        continue;
                    }
                    response.context_menu(|ui| {
                        let one = [row];
                        let for_rows = if ticked.iter().any(|t| t.id == row.id) {
                            &ticked[..]
                        } else {
                            &one[..]
                        };
                        row_menu(app, ui, for_rows, &mut actions);
                    });
                }
                if ui.input(|i| !i.pointer.primary_down()) {
                    app.machine.sweep = None;
                }
                let machine = &mut app.machine;
                update_sweep(ui, &mut machine.sweep, &mut machine.ticked, true, &ids, &places);
            });
    });
    for action in actions {
        let machine = &mut app.machine;
        match action {
            Action::Tick(id) => {
                if !machine.ticked.remove(&id) {
                    machine.ticked.insert(id.clone());
                }
                machine.last_clicked = Some(id);
            }
            Action::TickTo(id) => {
                let place = |id: &String| ids.iter().position(|other| other == id);
                let from = machine.last_clicked.as_ref().and_then(place);
                if let Some(to) = place(&id) {
                    let from = from.unwrap_or(to);
                    machine.ticked.extend(ids[from.min(to)..=from.max(to)].iter().cloned());
                }
                machine.last_clicked = Some(id);
            }
            Action::Sweep(id) => {
                machine.last_clicked = Some(id.clone());
                machine.sweep = Some(crate::app::ModSweep {
                    from_active: true,
                    anchor: id,
                    base: machine.ticked.iter().cloned().collect(),
                });
            }
            Action::Only(ids) => machine.ticked = ids.into_iter().collect(),
            Action::Translate(ids) => {
                machine.ticked = ids.into_iter().collect();
                app.start_machine_translation();
            }
            Action::Remove(ids) => app.remove_machine_translations(ids),
        }
    }
}

/// The menu of a row, or of all the ticked ones.
fn row_menu(app: &App, ui: &mut Ui, rows: &[&Row], actions: &mut Vec<Action>) {
    ui.set_min_width(220.0);
    ui.spacing_mut().button_padding = Vec2::new(8.0, 5.0);
    let ids = || rows.iter().map(|row| row.id.clone()).collect::<Vec<_>>();
    let made: Vec<String> = rows
        .iter()
        .filter(|row| row.made.is_some())
        .map(|row| row.id.clone())
        .collect();
    let many = |label: &str, n: usize| {
        if rows.len() > 1 {
            format!("{label} ({n})")
        } else {
            label.to_string()
        }
    };
    let translate = many(tr!("Перевести", "Translate", "翻译"), rows.len());
    if menu_item(ui, Some(ICON_TRANSLATIONS), &translate).clicked() {
        actions.push(Action::Translate(ids()));
    }
    if let ([id], [_]) = (&made[..], rows) {
        let label = tr!("Открыть файлы перевода", "Open the translation's files", "打开翻译文件");
        if menu_item(ui, Some(ICON_FOLDER), label).clicked() {
            if let Some(folder) = app.machine_folder(id) {
                open_external(folder);
            }
        }
    }
    if rows.len() > 1 {
        if menu_item(ui, None, tr!("Снять отметки", "Clear", "清除勾选")).clicked() {
            actions.push(Action::Only(Vec::new()));
        }
    } else if !rows.iter().all(|row| app.machine.ticked.contains(&row.id))
        && menu_item(
            ui,
            None,
            tr!("Отметить только этот", "Tick only this one", "仅勾选此项"),
        )
        .clicked()
    {
        actions.push(Action::Only(ids()));
    }
    if !made.is_empty() {
        ui.separator();
        let label = many(tr!("Удалить перевод", "Delete the translation", "删除翻译"), made.len());
        if menu_delete_item(ui, &label).clicked() {
            actions.push(Action::Remove(made));
        }
    }
}

fn show_row(
    app: &App,
    ui: &mut Ui,
    row: &Row,
    made: Option<&Made>,
    busy: bool,
    icons: &mut Icons,
    actions: &mut Vec<Action>,
) -> Response {
    let ticked = app.machine.ticked.contains(&row.id);
    let (mut on_button, mut remove_it, mut toggled) = (false, false, false);
    let end = |ui: &mut Ui| {
        if let Some(made) = made {
            let remove = icon_button(ui, ICON_TRASH, Vec2::splat(14.0), THEME.text_muted).on_hover_text(tr!(
                "Удалить этот перевод",
                "Delete this translation",
                "删除此翻译"
            ));
            if remove.clicked() && !busy {
                remove_it = true;
            }
            let open = icon_button(ui, ICON_FOLDER, Vec2::splat(14.0), THEME.text_muted).on_hover_text(tr!(
                "Открыть файлы перевода. Ваши правки в них останутся и после нового перевода",
                "Open the files of the translation. What you change there stays after another translation",
                "打开翻译文件。您的修改在重新翻译后仍会保留"
            ));
            if open.clicked() {
                if let Some(folder) = app.machine_folder(&row.id) {
                    open_external(folder);
                }
            }
            on_button = remove.hovered() || open.hovered();
            if row.new > 0 {
                let text = tr!("новых текстов: {}", "new texts: {}", "新文本：{}", row.new);
                tag(ui, &text, THEME.accent_amber).on_hover_text(tr!(
                    "Мод обновился, и в нём есть текст без перевода. Переведите мод ещё раз: остальное не изменится",
                    "The mod was updated and has texts without a translation. Translate it again: the rest won't change",
                    "模组已更新，有未翻译的文本。请重新翻译该模组：其余部分不会改变"
                ));
            }
            let text = tr!(
                "переведено {} из {}",
                "{} of {} translated",
                "已翻译 {} / {}",
                made.done,
                made.all
            );
            let label = ui.label(egui::RichText::new(text).color(THEME.text_muted).size(12.0));
            if !made.names.is_empty() {
                let names = made.names.join(", ");
                label.on_hover_text(tr!(
                    "Оставлено как есть: {}",
                    "Left as it is: {}",
                    "保留原样：{}",
                    names
                ));
            }
            return;
        }
        if row.left_out > 0 {
            let text = tr!("без перевода: {}", "not translated: {}", "未翻译：{}", row.left_out);
            tag(ui, &text, THEME.accent_amber).on_hover_text(tr!(
                "В переводе этого мода не хватает строк. Отметьте мод и переведите: добавится только то, чего нет",
                "The translation of this mod lacks some lines. Tick the mod and translate it: only what is missing is added",
                "该模组的翻译缺少部分文本。勾选并翻译该模组：只会补充缺少的内容"
            ));
        }
        let state = match row.has {
            Some(Translated::BuiltIn) => tr!("есть в моде", "in the mod itself", "模组自带"),
            Some(Translated::Installed) => tr!("переведён", "translated", "已翻译"),
            Some(Translated::TurnedOff) => tr!("перевод выключен", "translation is off", "翻译未启用"),
            None => return,
        };
        ui.label(egui::RichText::new(state).color(THEME.text_muted).size(12.0));
    };
    let response = wide_row(ui, ticked, Sense::click_and_drag(), end, |ui| {
        let mut on = ticked;
        ui.add_enabled_ui(!busy, |ui| {
            if ui.checkbox(&mut on, "").changed() {
                toggled = true;
            }
        });
        mod_icon(app, ui, &row.m, icons);
        name_with_tag(ui, &row.m.name, 14.0, THEME.text_primary, None, 0.0);
    });
    let shift = ui.input(|i| i.modifiers.shift);
    if remove_it {
        actions.push(Action::Remove(vec![row.id.clone()]));
    } else if busy || on_button {
    } else if response.drag_started_by(egui::PointerButton::Primary) {
        actions.push(Action::Sweep(row.id.clone()));
    } else if response.clicked() && shift {
        actions.push(Action::TickTo(row.id.clone()));
    } else if toggled || response.clicked() {
        actions.push(Action::Tick(row.id.clone()));
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_screen::Screen;

    #[test]
    fn rows_are_ticked_by_shift_and_sweeping_and_have_a_menu() {
        let mut app = App::default();
        app.rescan_rx = None;
        app.all_mods = ["a", "b", "c", "d"]
            .map(|id| crate::models::ModInfo {
                package_id: format!("own.{id}"),
                name: format!("Mod {id}"),
                ..Default::default()
            })
            .into();
        app.active_mods = app.all_mods.iter().map(|m| m.package_id.clone()).collect();
        app.rebuild_mod_index();
        let mut screen = Screen::new(1000.0, 700.0, 1.0);
        let draw = |app: &mut App, ui: &mut Ui| mods_list(app, ui, &mut Icons::default());
        let ticked = |app: &App| {
            let mut ids: Vec<&str> = app.machine.ticked.iter().map(|id| &id[4..]).collect();
            ids.sort_unstable();
            ids.concat()
        };
        screen.draw(|ui| draw(&mut app, ui));
        let place = ["a", "b", "c", "d"].map(|id| screen.text(&format!("Mod {id}")).center());

        screen.click(place[0], |ui| draw(&mut app, ui));
        assert_eq!(ticked(&app), "a");
        screen.held = egui::Modifiers::SHIFT;
        screen.click(place[2], |ui| draw(&mut app, ui));
        assert_eq!(ticked(&app), "abc");
        screen.held = egui::Modifiers::NONE;
        screen.click(place[1], |ui| draw(&mut app, ui));
        assert_eq!(ticked(&app), "ac", "a click takes one row off again");

        // The button held from the last row up to the second: with what was ticked.
        app.machine.ticked = ["own.a".to_string()].into();
        screen.mouse(place[3], Some(true), |ui| draw(&mut app, ui));
        screen.mouse(place[2], None, |ui| draw(&mut app, ui));
        screen.mouse(place[1], None, |ui| draw(&mut app, ui));
        assert_eq!(ticked(&app), "abcd");
        screen.mouse(place[2], None, |ui| draw(&mut app, ui));
        assert_eq!(ticked(&app), "acd", "the frame got smaller");
        screen.mouse(place[2], Some(false), |ui| draw(&mut app, ui));
        assert!(app.machine.sweep.is_none() && ticked(&app) == "acd");

        // The menu of a ticked row is for all the ticked ones, of another row for it alone.
        screen.button = egui::PointerButton::Secondary;
        screen.click(place[2], |ui| draw(&mut app, ui));
        let translate = tr!("Перевести", "Translate", "翻译");
        assert!(screen.shows(&format!("{translate} (3)")));
        assert_eq!(ticked(&app), "acd", "the right button ticks nothing");
        screen.key(egui::Key::Escape, |ui| draw(&mut app, ui));
        screen.click(place[1], |ui| draw(&mut app, ui));
        assert!(!screen.shows(&format!("{translate} (")));
        assert!(screen.shows(tr!("Отметить только этот", "Tick only this one", "仅勾选此项")));
    }
}
