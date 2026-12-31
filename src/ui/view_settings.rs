use eframe::egui::{self, CornerRadius, Ui, Vec2};

use super::components::*;
use super::guide::{mark, Place, LANGUAGES};
use super::icons::*;
use super::pack_view::{row_name, wide_row};
use super::theme::THEME;
use crate::app::App;
use crate::game_install::{known_launch_flags, GameEngine};
use crate::i18n::{fmt, TranslationKey};
use crate::ui_prefs::{UiFont, TEXT_SCALE_RANGE};

/// A path and its "Browse…" button on one line: a long path is cut with "…" (the whole
/// path on hover) so the button always fits. Returns whether "Browse…" was clicked.
fn path_row(ui: &mut Ui, path: &str, browse: &str) -> bool {
    let row = |ui: &mut Ui| {
        let button_w = styled_button_width(ui, false, browse) + 8.0;
        ui.scope(|ui| {
            ui.set_max_width((ui.available_width() - button_w).max(80.0));
            super::view_backups::folder_line(ui, path.as_ref());
        });
        secondary_button(ui, browse).clicked()
    };
    // As tall as the button from the start, so the path is level with it.
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = 32.0;
        ui.horizontal(row).inner
    })
    .inner
}

/// SteamCMD: on/off, where it lives, install or update, the last download's window.
fn render_steamcmd_card(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    let dir = app.steamcmd_dir();
    let installed = crate::steamcmd::is_installed(&dir);
    let busy = app.steamcmd_busy();
    full_card(ui, |ui| {
        ui.vertical(|ui| {
            group_title(ui, t.get(TranslationKey::SteamCmdCardTitle));
            hint(ui, t.get(TranslationKey::SteamCmdCardHint));
            ui.add_space(6.0);
            let top = ui.cursor().min;
            if setting_row(ui, t.get(TranslationKey::SteamCmdUse), None, &mut app.steamcmd.enabled) {
                app.steamcmd.enabled_set = true;
            }
            mark_card(ui, Place::SteamCmdSwitch, top);
            if app.steam_paths.steam_path.is_none() && !app.steamcmd.enabled {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(t.get(TranslationKey::SteamCmdAuto))
                            .color(THEME.accent_amber)
                            .size(12.0),
                    )
                    .wrap(),
                );
            }
            ui.add_space(6.0);
            setting_row(
                ui,
                t.get(TranslationKey::SettingsWsViaSteamClient),
                Some(t.get(TranslationKey::SettingsWsViaSteamClientHint)),
                &mut app.workshop_via_steam_client,
            );
            if installed {
                ui.label(
                    egui::RichText::new(t.get(TranslationKey::SteamCmdStatusInstalled))
                        .color(THEME.accent_emerald)
                        .size(12.0),
                );
            } else {
                hint(ui, t.get(TranslationKey::SteamCmdStatusMissing));
            }
            if path_row(ui, &dir.display().to_string(), t.get(TranslationKey::SteamCmdBtnPick)) {
                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                    app.steamcmd.custom_dir = Some(folder);
                }
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::Vec2::new(8.0, 8.0);
                let label = if installed {
                    t.get(TranslationKey::SteamCmdBtnUpdate)
                } else {
                    t.get(TranslationKey::SteamCmdBtnInstall)
                };
                let install = button_if(ui, !busy, Some(ICON_STEAM), label, ButtonStyle::Secondary);
                mark(ui, Place::SteamCmdInstall, install.rect);
                if install.clicked() {
                    app.install_steamcmd();
                }
                if installed
                    && secondary_button_icon(ui, ICON_FOLDER, t.get(TranslationKey::SteamCmdBtnFolder)).clicked()
                {
                    open_external(dir.clone());
                }
                if secondary_button(ui, t.get(TranslationKey::SteamCmdBtnConsole)).clicked() {
                    app.open_steamcmd_console();
                }
                if app.steamcmd.job.is_some()
                    && secondary_button(ui, t.get(TranslationKey::SteamCmdBtnWindow)).clicked()
                {
                    app.steamcmd.console = false;
                    app.steamcmd.window = true;
                }
                if busy {
                    ui.spinner();
                }
            });
        });
    });
}

/// The companion mod (F11): what it is, whether it is in the game, install / remove.
fn render_companion_card(app: &mut App, ui: &mut Ui) {
    use crate::companion::State;
    let t = app.i18n;
    let state = app.companion_state();
    let enabled = app
        .active_mods
        .iter()
        .any(|id| id.eq_ignore_ascii_case(crate::companion::PACKAGE_ID));
    full_card(ui, |ui| {
        ui.vertical(|ui| {
            group_title(ui, t.get(TranslationKey::CompanionTitle));
            hint(ui, t.get(TranslationKey::CompanionHint));
            ui.add_space(6.0);
            let (status, color) = match (state, enabled) {
                (None, _) => (t.get(TranslationKey::SteamCmdNoMods), THEME.accent_amber),
                (Some(State::Missing), _) => (t.get(TranslationKey::CompanionStatusMissing), THEME.text_muted),
                (Some(_), false) => (t.get(TranslationKey::CompanionStatusOff), THEME.accent_amber),
                (Some(State::Outdated), true) => (t.get(TranslationKey::CompanionStatusOutdated), THEME.accent_amber),
                (Some(State::Current), true) => (t.get(TranslationKey::CompanionStatusOn), THEME.accent_emerald),
            };
            ui.add(egui::Label::new(egui::RichText::new(status).color(color).size(12.0)).wrap());
            let Some(state) = state else { return };
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::Vec2::new(8.0, 8.0);
                let install_label = match state {
                    State::Missing => Some(TranslationKey::CompanionBtnInstall),
                    State::Outdated => Some(TranslationKey::CompanionBtnUpdate),
                    State::Current if !enabled => Some(TranslationKey::CompanionBtnEnable),
                    State::Current => None,
                };
                if let Some(key) = install_label {
                    if primary_button(ui, t.get(key)).clicked() {
                        app.install_companion();
                    }
                }
                if state != State::Missing {
                    if let Some(mods_dir) = app.game_mods_dir() {
                        if secondary_button_icon(ui, ICON_FOLDER, t.get(TranslationKey::SteamCmdBtnFolder)).clicked() {
                            open_external(crate::companion::install_dir(&mods_dir));
                        }
                    }
                    if danger_button_icon(ui, ICON_TRASH, t.get(TranslationKey::CompanionBtnRemove)).clicked() {
                        app.remove_companion();
                    }
                }
            });
        });
    });
}

/// Smart Colony QoL: one mod in the place of many.
fn smart_colony_card(app: &mut App, ui: &mut Ui) {
    use crate::app::smart_colony_tab::PACKAGE_ID;
    use crate::i18n::tr;
    let folder = app.find_mod(PACKAGE_ID).map(|m| m.dir_path.clone());
    let on = app.active_mods.iter().any(|id| id.eq_ignore_ascii_case(PACKAGE_ID));
    let replaced = app.replaced_by_smart_colony().len();
    let fits = app.steam_paths.engine == GameEngine::Waylith;
    ui.add_space(8.0);
    full_card(ui, |ui| {
        group_title(ui, "Smart Colony QoL");
        hint(
            ui,
            tr!(
                "Один мод вместо десятков мелких. В нём есть то, что делают Allow Tool, Pick Up And Haul, Common Sense, Simple Sidearms, Replace Stuff, Achtung! и ещё около 30 модов. Те из них, что включены, программа выключит. Нужны RimWorld 1.7 и Harmony.",
                "One mod instead of dozens of small ones. It does what Allow Tool, Pick Up And Haul, Common Sense, Simple Sidearms, Replace Stuff, Achtung! and some 30 more mods do. The app turns off those that are on. It needs RimWorld 1.7 and Harmony.",
                "一个模组取代数十个小模组。包含 Allow Tool、Pick Up And Haul、Common Sense、Simple Sidearms、Replace Stuff、Achtung! 等约 30 多个模组的功能。程序会关闭其中已启用的模组。需要 RimWorld 1.7 和 Harmony。"
            ),
        );
        ui.add_space(6.0);
        let t = app.i18n;
        let (status, color) = match &folder {
            _ if !fits => (
                tr!(
                    "Работает только в RimWorld 1.7.",
                    "Works only in RimWorld 1.7.",
                    "仅适用于 RimWorld 1.7。"
                )
                .to_string(),
                THEME.accent_amber,
            ),
            None => (
                t.get(TranslationKey::CompanionStatusMissing).to_string(),
                THEME.text_muted,
            ),
            _ if !on => (
                t.get(TranslationKey::CompanionStatusOff).to_string(),
                THEME.accent_amber,
            ),
            _ if replaced > 0 => (
                tr!(
                    "Включён, но включены и моды, которые он заменяет: {}",
                    "On, but so are mods it replaces: {}",
                    "已启用，但仍启用了 {} 个被它取代的模组",
                    replaced
                ),
                THEME.accent_amber,
            ),
            _ => (tr!("Включён.", "On.", "已启用。").to_string(), THEME.accent_emerald),
        };
        ui.add(egui::Label::new(egui::RichText::new(status).color(color).size(12.0)).wrap());
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::new(8.0, 8.0);
            let label = if folder.is_none() {
                Some(t.get(TranslationKey::WsDownload))
            } else if !on {
                Some(t.get(TranslationKey::CompanionBtnEnable))
            } else if replaced > 0 {
                Some(tr!("Выключить их", "Turn them off", "关闭它们"))
            } else {
                None
            };
            if let Some(label) = label.filter(|_| fits) {
                let free = !app.steam_busy() && !app.checking_needs();
                if button_if(ui, free, None, label, ButtonStyle::Primary).clicked() {
                    app.turn_on_smart_colony();
                }
            }
            if let Some(folder) = folder {
                if secondary_button_icon(ui, ICON_FOLDER, t.get(TranslationKey::SteamCmdBtnFolder)).clicked() {
                    open_external(folder);
                }
            }
        });
    });
}

/// Which tabs the top bar shows (U1): four can be hidden, the Log Analyzer can get a
/// short label or an icon, Settings an icon. Mods and Settings always stay.
fn render_tabs_card(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    full_card(ui, |ui| {
        ui.vertical(|ui| {
            let before = app.ui_prefs.tabs;
            let names: Vec<(crate::app::AppTab, &str)> = crate::app::AppTab::ALL
                .into_iter()
                .filter(|tab| *tab != crate::app::AppTab::Settings)
                .map(|tab| (tab, app.tab_name(tab)))
                .collect();
            let tabs = &mut app.ui_prefs.tabs;
            // A switch per tab; Settings always stays (hidden tabs come back from here).
            for (tab, name) in names {
                use crate::app::AppTab;
                let hidden = match tab {
                    AppTab::Mods => &mut tabs.hide_mods,
                    AppTab::Workshop => &mut tabs.hide_workshop,
                    AppTab::Sets => &mut tabs.hide_sets,
                    AppTab::Saves => &mut tabs.hide_saves,
                    AppTab::Translations => &mut tabs.hide_translations,
                    AppTab::Optimizer => &mut tabs.hide_optimizer,
                    AppTab::Analyzer => &mut tabs.hide_analyzer,
                    AppTab::Settings => continue,
                };
                let mut shown = !*hidden;
                if setting_row(ui, name, None, &mut shown) {
                    *hidden = !shown;
                }
            }
            ui.add_space(6.0);
            setting_row(
                ui,
                crate::i18n::tr!("Названия в боковой панели", "Names in the side bar", "侧边栏显示名称"),
                Some(crate::i18n::tr!(
                    "Выключено — только значки, название видно при наведении. В узком окне значки всегда без названий.",
                    "Off: icons only, the name shows on hover. A narrow window always shows icons only.",
                    "关闭时只显示图标，悬停显示名称。窄窗口始终只显示图标。"
                )),
                &mut tabs.sidebar_labels,
            );
            ui.add(
                egui::Label::new(
                    egui::RichText::new(t.get(TranslationKey::SettingsTabsHint))
                        .color(THEME.text_muted)
                        .size(12.0),
                )
                .wrap(),
            );
            if app.ui_prefs.tabs != before {
                if let Err(e) = app.ui_prefs.save() {
                    app.status_message = fmt(t.get(TranslationKey::SettingsTabsSaveError), &[&e.to_string()]);
                }
            }
        });
    });
}

/// The settings sections, listed on the left like a settings dialog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Section {
    #[default]
    Appearance,
    Tabs,
    Paths,
    Launch,
    Steam,
    Companion,
    Order,
    Mods,
    Translator,
    Backups,
    About,
}

impl Section {
    const ALL: [Section; 11] = [
        Section::Appearance,
        Section::Tabs,
        Section::Paths,
        Section::Launch,
        Section::Steam,
        Section::Companion,
        Section::Order,
        Section::Mods,
        Section::Translator,
        Section::Backups,
        Section::About,
    ];

    fn title(self) -> &'static str {
        match self {
            Section::Appearance => crate::i18n::tr!("Внешний вид", "Appearance", "外观"),
            Section::Tabs => crate::i18n::tr!("Вкладки", "Tabs", "标签页"),
            Section::Paths => crate::i18n::tr!("Папки и файлы", "Folders and files", "文件夹和文件"),
            Section::Launch => crate::i18n::tr!("Запуск игры", "Game launch", "启动游戏"),
            Section::Steam => crate::i18n::tr!("Steam и SteamCMD", "Steam and SteamCMD", "Steam 和 SteamCMD"),
            Section::Companion => crate::i18n::tr!("Моды-компаньоны", "Companion mods", "伴侣模组"),
            Section::Order => crate::i18n::tr!("Порядок загрузки", "Load order", "加载顺序"),
            Section::Mods => crate::i18n::tr!("Версии и копии", "Versions and copies", "版本和副本"),
            Section::Translator => crate::i18n::tr!("Переводчик", "Translator", "翻译器"),
            Section::Backups => crate::i18n::tr!("Бэкапы", "Backups", "备份"),
            Section::About => crate::i18n::tr!("Программа", "App", "程序"),
        }
    }

    fn icon(self) -> egui::ImageSource<'static> {
        match self {
            Section::Appearance => ICON_CAT_RETEXTURE,
            Section::Tabs => ICON_MODS,
            Section::Paths => ICON_FOLDER,
            Section::Launch => ICON_PLAY,
            Section::Steam => ICON_STEAM,
            Section::Companion => ICON_CAT_FRAMEWORK,
            Section::Order => ICON_SORT,
            Section::Mods => ICON_HISTORY,
            Section::Translator => ICON_TRANSLATIONS,
            Section::Backups => ICON_SAVE,
            Section::About => ICON_INFO,
        }
    }
}

/// The left list: section groups with their items, the app's version at the bottom.
fn groups() -> [(&'static str, &'static [Section]); 4] {
    [
        (
            crate::i18n::tr!("Интерфейс", "Interface", "界面"),
            &[Section::Appearance, Section::Tabs],
        ),
        (
            crate::i18n::tr!("Игра", "Game", "游戏"),
            &[Section::Paths, Section::Launch, Section::Steam, Section::Companion],
        ),
        (
            crate::i18n::tr!("Моды", "Mods", "模组"),
            &[Section::Order, Section::Mods, Section::Translator],
        ),
        (
            crate::i18n::tr!("Общее", "General", "常规"),
            &[Section::Backups, Section::About],
        ),
    ]
}

/// Where an item's name starts, and the room kept after it.
const NAV_TEXT_LEFT: f32 = 38.0;
const NAV_TEXT_RIGHT: f32 = 10.0;

fn nav_font() -> egui::FontId {
    egui::FontId::proportional(14.0)
}

/// Width of the left list: room for its longest name in the current font and text size, but
/// never more than a bit under half the window.
fn nav_width(ui: &egui::Ui) -> f32 {
    let longest = Section::ALL
        .iter()
        .map(|s| {
            let galley = ui
                .painter()
                .layout_no_wrap(s.title().to_string(), nav_font(), THEME.text_primary);
            galley.size().x
        })
        .fold(0.0, f32::max);
    // The frame around the items: margins 10 + 10 inside, 12 outside right, a border.
    let wanted = longest + NAV_TEXT_LEFT + NAV_TEXT_RIGHT + 34.0;
    wanted.min(ui.available_width() * 0.45).max(244.0).ceil()
}

/// One item of the left list: icon and name; the chosen one on an accent-tinted pill.
fn nav_item(ui: &mut Ui, section: Section, selected: bool) -> egui::Response {
    let size = Vec2::new(ui.available_width(), 32.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        if selected {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(8), THEME.accent_cyan.gamma_multiply(0.18));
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
        let icon_rect =
            egui::Rect::from_center_size(egui::pos2(rect.left() + 20.0, rect.center().y), Vec2::splat(16.0));
        egui::Image::new(section.icon()).tint(color).paint_at(ui, icon_rect);
        // The list is made as wide as its names; a window with no room for that cuts them
        // with "…" at the pill's edge.
        let mut job = egui::text::LayoutJob::simple_singleline(section.title().to_string(), nav_font(), color);
        job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - NAV_TEXT_LEFT - NAV_TEXT_RIGHT);
        let galley = ui.painter().layout_job(job);
        let at = egui::pos2(rect.left() + NAV_TEXT_LEFT, rect.center().y - galley.size().y / 2.0);
        ui.painter().galley(at, galley, color);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Where the open section is kept (egui's memory, not the app).
fn section_id() -> egui::Id {
    egui::Id::unique("settings_section")
}

/// The sections for the app-wide search: (index, name).
pub fn search_sections() -> Vec<(usize, &'static str)> {
    Section::ALL.iter().enumerate().map(|(i, s)| (i, s.title())).collect()
}

/// Opens Settings → Appearance (the tab itself is switched by the caller).
pub fn open_appearance(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(section_id(), Section::Appearance));
}

/// Opens Settings → the section with the update check (the tab itself is switched by the caller).
pub fn open_about(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(section_id(), Section::About));
}

/// Opens Settings → Backups (the tab itself is switched by the caller).
pub fn open_backups(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(section_id(), Section::Backups));
}

pub(super) fn open_section_named(ctx: &egui::Context, section: Section) {
    ctx.data_mut(|d| d.insert_temp(section_id(), section));
}

pub(super) fn shown_section(ctx: &egui::Context) -> Section {
    ctx.data(|d| d.get_temp(section_id()).unwrap_or_default())
}

/// Opens a section by its index from `search_sections` (the tab itself is switched by the caller).
pub fn open_section(ctx: &egui::Context, index: usize) {
    if let Some(section) = Section::ALL.get(index) {
        ctx.data_mut(|d| d.insert_temp(section_id(), *section));
    }
}

pub fn render_settings_view(app: &mut App, ui: &mut Ui) {
    let section_id = section_id();
    let mut section: Section = ui.data(|d| d.get_temp(section_id).unwrap_or_default());

    let nav_w = nav_width(ui);
    side_panel("settings_nav", nav_w, 10).show(ui, |ui| {
        ui.label(
            egui::RichText::new(app.i18n.get(TranslationKey::SettingsTitle))
                .color(THEME.text_primary)
                .size(18.0)
                .strong(),
        );
        ui.add_space(10.0);
        egui::ScrollArea::vertical()
            .id_salt("settings_sections")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (name, items) in groups() {
                    ui.label(egui::RichText::new(name).color(THEME.text_muted).size(11.0).strong());
                    ui.add_space(2.0);
                    for &item in items {
                        let row = nav_item(ui, item, item == section);
                        mark(ui, Place::SettingsSection(item), row.rect);
                        if row.clicked() {
                            section = item;
                        }
                    }
                    ui.add_space(10.0);
                }
            });
    });
    ui.data_mut(|d| d.insert_temp(section_id, section));

    page_panel().show(ui, |ui| {
        egui::ScrollArea::vertical()
            .id_salt(("settings_section_scroll", section as u8))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                cap_width(ui, 780.0);
                page_title(ui, section.title());
                ui.add_space(10.0);
                let top = ui.cursor().min;
                match section {
                    Section::Appearance => appearance_section(app, ui),
                    Section::Tabs => render_tabs_card(app, ui),
                    Section::Paths => paths_section(app, ui),
                    Section::Launch => launch_section(app, ui),
                    Section::Steam => render_steamcmd_card(app, ui),
                    Section::Companion => {
                        render_companion_card(app, ui);
                        smart_colony_card(app, ui);
                    }
                    Section::Order => {
                        community_db_card(app, ui);
                        ui.add_space(8.0);
                        own_order_rules_card(app, ui);
                        ui.add_space(8.0);
                        ignored_order_card(app, ui);
                    }
                    Section::Mods => mods_section(app, ui),
                    Section::Translator => super::view_machine_translation::models_card(app, ui),
                    Section::Backups => super::view_backups::render_backups_section(app, ui),
                    Section::About => about_section(app, ui),
                }
                match section {
                    Section::Tabs => mark_card(ui, Place::TabSwitches, top),
                    Section::Companion => mark_card(ui, Place::Companion, top),
                    Section::Mods => mark_card(ui, Place::Copies, top),
                    Section::Translator => mark_card(ui, Place::Translator, top),
                    _ => {}
                }
                ui.add_space(12.0);
            });
    });
}

/// For the tour: the card that was just drawn, from `top` on.
fn mark_card(ui: &Ui, place: Place, top: egui::Pos2) {
    let end = egui::pos2(top.x + ui.available_width(), ui.min_rect().bottom());
    mark(ui, place, egui::Rect::from_min_max(top, end));
}

/// Language, theme cards with a preview, accent, font and text size.
fn appearance_section(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    let top = ui.cursor().min;
    full_card(ui, |ui| {
        group_title(ui, t.get(TranslationKey::SettingsLanguage));
        let mut lang = app.i18n.language();
        if segmented(ui, &mut lang, &LANGUAGES) {
            app.set_language(lang);
        }
    });
    mark_card(ui, Place::Languages, top);

    ui.add_space(8.0);

    // Theme and accent palette: apply at once and are saved with the font.
    full_card(ui, |ui| {
        use crate::ui::theme::ThemeKind;
        group_title(ui, t.get(TranslationKey::SettingsTheme));
        let before = app.ui_prefs;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);
            for theme in ThemeKind::ALL {
                if theme_card(ui, theme, t.get(theme.key()), app.ui_prefs.theme == theme).clicked() {
                    app.ui_prefs.theme = theme;
                }
            }
        });
        ui.add_space(10.0);
        accent_choice(app, ui);
        hint(ui, t.get(TranslationKey::SettingsThemeHint));
        if app.ui_prefs.colors() != before.colors() {
            crate::ui::theme::set_theme(app.ui_prefs.colors());
            crate::ui::theme::apply_theme(ui.ctx());
        }
        ui.add_space(12.0);
        icon_choice(app, ui);
        // While a color is dragged it changes with every frame: saved once the button is let go.
        let unsaved = egui::Id::unique("look_unsaved");
        if app.ui_prefs != before {
            ui.data_mut(|d| d.insert_temp(unsaved, true));
        }
        let let_go = !ui.input(|i| i.pointer.any_down());
        if let_go && ui.data_mut(|d| d.remove_temp::<bool>(unsaved)).is_some() {
            if let Err(e) = app.ui_prefs.save() {
                app.status_message = fmt(t.get(TranslationKey::SettingsTabsSaveError), &[&e.to_string()]);
            }
        }
    });

    ui.add_space(8.0);

    // Seasonal look: on (by the date) or off; the choice of one season all year only after
    // the logo's gear opened it (`seasons::GearClicks`). Applies at once and is saved.
    full_card(ui, |ui| {
        use crate::ui::seasons::SeasonPref;
        group_title(ui, crate::i18n::tr!("Сезонное оформление", "Seasonal look", "季节装饰"));
        let mut pref = app.ui_prefs.season;
        let changed = if app.ui_prefs.seasons_unlocked {
            let options: Vec<(SeasonPref, &str)> = SeasonPref::ALL.iter().map(|p| (*p, p.label())).collect();
            segmented(ui, &mut pref, &options)
        } else {
            let mut on = pref != SeasonPref::Off;
            let options = [
                (true, crate::i18n::tr!("Включено", "On", "开启")),
                (false, crate::i18n::tr!("Выключено", "Off", "关闭")),
            ];
            let changed = segmented(ui, &mut on, &options);
            pref = if on { SeasonPref::Auto } else { SeasonPref::Off };
            changed
        };
        if changed {
            app.ui_prefs.season = pref;
            app.ui_prefs.season_asked = true;
            crate::ui::seasons::set(app.ui_prefs.season_shown());
            if let Err(e) = app.ui_prefs.save() {
                app.status_message = fmt(t.get(TranslationKey::SettingsTabsSaveError), &[&e.to_string()]);
            }
        }
        hint(
            ui,
            crate::i18n::tr!(
                "Снег зимой, гирлянда под Новый год, лепестки весной, светлячки летом, листья осенью: по сегодняшней дате. Неоткрытые вкладки понемногу засыпает, клик стряхивает.",
                "Snow in winter, a garland around New Year, petals in spring, fireflies in summer, leaves in autumn: by today's date. Tabs left alone slowly get covered, a click shakes it off.",
                "冬季下雪，新年挂彩灯，春季飘花瓣，夏季有萤火虫，秋季落叶：按今天的日期。久未打开的标签会慢慢被覆盖，点击即可抖落。"
            ),
        );
        if app.ui_prefs.seasons_unlocked {
            hint(
                ui,
                crate::i18n::tr!(
                    "«По дате»: Новый год с 20 декабря по 10 января.",
                    "\"By date\": New Year from 20 December to 10 January.",
                    "“按日期”：新年为 12 月 20 日至 1 月 10 日。"
                ),
            );
        }
        if let Some(season) = app.ui_prefs.season_shown().season_today() {
            hint(
                ui,
                &crate::i18n::tr!("Сейчас: {}", "Now: {}", "当前：{}", season.label()),
            );
        }
    });

    ui.add_space(8.0);

    // Interface font & text size: egui draws text without hinting, so the most comfortable
    // font depends on the monitor. Changes apply immediately and are saved.
    full_card(ui, |ui| {
        group_title(ui, t.get(TranslationKey::SettingsFont));
        let before = app.ui_prefs;
        let fonts: Vec<(UiFont, &str)> = UiFont::available().iter().map(|f| (*f, f.label())).collect();
        // The font drawn is lit (the saved one may be missing here: settings from Windows).
        let mut shown = app.ui_prefs.font.in_use();
        if segmented(ui, &mut shown, &fonts) {
            app.ui_prefs.font = shown;
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(t.get(TranslationKey::SettingsTextSize));
            ui.add(
                egui::Slider::new(&mut app.ui_prefs.text_scale, TEXT_SCALE_RANGE)
                    .step_by(0.05)
                    .custom_formatter(|v, _| format!("{:.0}%", v * 100.0)),
            );
        });
        hint(ui, t.get(TranslationKey::SettingsFontHint));
        if app.ui_prefs != before {
            crate::fonts::setup_custom_fonts(ui.ctx(), &app.ui_prefs);
            if let Err(e) = app.ui_prefs.save() {
                app.status_message = crate::i18n::tr!(
                    "Не удалось сохранить настройки шрифта: {}",
                    "Could not save font settings: {}",
                    "无法保存字体设置：{}",
                    e
                );
            }
        }
    });
}
/// The accent: the theme's own, a palette, or any color. The own color is kept while another
/// accent is chosen, and at first it is the one shown.
fn accent_choice(app: &mut App, ui: &mut Ui) {
    use crate::i18n::tr;
    use crate::ui::color_picker::{choice_size, color_choice};
    use crate::ui::theme::Accent;
    let t = app.i18n;
    let prefs = &mut app.ui_prefs;
    let own_name = tr!("Свой", "Custom", "自定义");
    ui.scope(|ui| {
        // As tall as a swatch from its first word on, so everything in the row stands level.
        ui.spacing_mut().interact_size.y = choice_size(ui, own_name).y;
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new(t.get(TranslationKey::SettingsAccent))
                    .color(THEME.text_primary)
                    .strong(),
            );
            for accent in Accent::ALL {
                // A round swatch in the palette's color; the chosen one gets a ring.
                let (rect, resp) = ui.allocate_exact_size(Vec2::splat(24.0), egui::Sense::click());
                let resp = resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(t.get(accent.key()));
                let r = if resp.hovered() { 9.0 } else { 8.0 };
                ui.painter().circle_filled(rect.center(), r, accent.swatch(prefs.theme));
                if prefs.accent == accent && !prefs.use_own_accent {
                    ui.painter()
                        .circle_stroke(rect.center(), 11.0, egui::Stroke::new(1.5, THEME.text_primary));
                }
                if resp.clicked() {
                    prefs.accent = accent;
                    prefs.use_own_accent = false;
                }
            }
            let shown = prefs.colors().accent_cyan;
            let mut own = prefs.own_accent.unwrap_or([shown.r(), shown.g(), shown.b()]);
            let before = own;
            let resp = color_choice(ui, own_name, &mut own, prefs.use_own_accent);
            if resp.clicked() || own != before {
                prefs.own_accent = Some(own);
                prefs.use_own_accent = true;
            }
        });
    });
}

/// The icon of the window and the taskbar: the theme's colors, the exe's, or own ones.
fn icon_choice(app: &mut App, ui: &mut Ui) {
    use crate::i18n::tr;
    use crate::ui::app_icon::{self, Icon, IconLook, OwnIcon};
    use crate::ui::color_picker::{choice_size, color_choice};
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(48.0), egui::Sense::hover());
        app_icon::paint(ui, Icon::chosen(&app.ui_prefs), rect);
        ui.add_space(4.0);
        ui.vertical(|ui| {
            ui.label(
                egui::RichText::new(tr!("Иконка программы", "Program icon", "程序图标"))
                    .color(THEME.text_primary)
                    .strong(),
            );
            let looks = [
                (IconLook::Theme, tr!("Как в теме", "Match the theme", "跟随主题")),
                (IconLook::Classic, tr!("Классическая", "Classic", "经典")),
                (IconLook::Own, tr!("Свои цвета", "Custom colors", "自定义颜色")),
            ];
            segmented(ui, &mut app.ui_prefs.icon, &looks);
            if app.ui_prefs.icon != IconLook::Own {
                return;
            }
            let mut own = app
                .ui_prefs
                .own_icon
                .unwrap_or_else(|| OwnIcon::from_theme(&app.ui_prefs));
            let name = tr!("Фон", "Background", "背景");
            let size = choice_size(ui, name);
            // A row is as tall as a swatch, so the switch stands level with it.
            ui.spacing_mut().interact_size.y = size.y;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                color_choice(ui, tr!("Планета", "Planet", "行星"), &mut own.planet, false);
                color_choice(ui, tr!("Шестерёнка", "Gear", "齿轮"), &mut own.gear, false);
                // The switch and its color go to the next row together.
                if ui.available_size_before_wrap().x < 36.0 + 8.0 + size.x {
                    ui.end_row();
                }
                // A row of their own: in a new row the switch would stand at its top.
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    toggle_switch(ui, &mut own.with_background);
                    if !own.with_background {
                        ui.disable();
                    }
                    color_choice(ui, name, &mut own.background, false);
                });
            });
            app.ui_prefs.own_icon = Some(own);
        });
    });
    hint(
        ui,
        if cfg!(windows) {
            tr!(
                "Для логотипа слева, окна и его кнопки на панели задач. У файла программы и ярлыков остаётся обычная.",
                "For the logo on the left, the window and its taskbar button. The program file and its shortcuts keep the usual icon.",
                "用于左侧的标志、窗口及其任务栏按钮。程序文件和快捷方式仍使用原来的图标。"
            )
        } else if cfg!(target_os = "macos") {
            tr!(
                "Для логотипа слева и для Dock, пока программа запущена. В Dock меняется после её перезапуска.",
                "For the logo on the left and for the Dock while the program runs. The Dock changes after a restart of the program.",
                "用于左侧的标志和程序运行时的 Dock 图标。Dock 图标在重启程序后生效。"
            )
        } else {
            tr!(
                "Для логотипа слева, окна и его кнопки на панели задач. В Wayland система берёт иконку окна из ярлыка программы, там она не меняется.",
                "For the logo on the left, the window and its taskbar button. On Wayland the system takes the window's icon from the program's shortcut, so it doesn't change there.",
                "用于左侧的标志、窗口及其任务栏按钮。在 Wayland 上，系统使用快捷方式的图标作为窗口图标，因此不会改变。"
            )
        },
    );
}

/// A theme as a card: a small window drawn in its colors, then a radio dot and its name.
fn theme_card(ui: &mut Ui, theme: crate::ui::theme::ThemeKind, name: &str, selected: bool) -> egui::Response {
    let c = theme.colors();
    let size = Vec2::new(150.0, 104.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let hovered = response.hovered();
        p.rect_filled(rect, CornerRadius::same(10), THEME.bg_card);
        // Preview: the theme's background with a card holding a square and two text lines.
        let preview = egui::Rect::from_min_size(rect.min, Vec2::new(rect.width(), 70.0));
        p.rect_filled(
            preview,
            CornerRadius {
                nw: 10,
                ne: 10,
                sw: 0,
                se: 0,
            },
            c.bg_dark,
        );
        let window = egui::Rect::from_center_size(preview.center(), Vec2::new(96.0, 40.0));
        p.rect_filled(window, CornerRadius::same(6), c.bg_card);
        let square = egui::Rect::from_min_size(window.min + Vec2::new(8.0, 10.0), Vec2::splat(20.0));
        p.rect_filled(square, CornerRadius::same(4), c.bg_surface_hover);
        let line1 = egui::Rect::from_min_size(window.min + Vec2::new(36.0, 13.0), Vec2::new(50.0, 5.0));
        p.rect_filled(line1, CornerRadius::same(2), c.text_primary);
        let line2 = egui::Rect::from_min_size(window.min + Vec2::new(36.0, 23.0), Vec2::new(34.0, 5.0));
        p.rect_filled(line2, CornerRadius::same(2), c.accent_cyan);
        // Radio dot and name.
        let row_y = rect.bottom() - 17.0;
        let dot = egui::pos2(rect.left() + 16.0, row_y);
        p.circle_stroke(dot, 6.0, egui::Stroke::new(1.5, THEME.text_secondary));
        if selected {
            p.circle_filled(dot, 3.5, THEME.accent_cyan);
        }
        p.text(
            egui::pos2(rect.left() + 30.0, row_y),
            egui::Align2::LEFT_CENTER,
            name,
            egui::FontId::proportional(13.0),
            if selected {
                THEME.text_primary
            } else {
                THEME.text_secondary
            },
        );
        let stroke = if selected {
            egui::Stroke::new(2.0, THEME.accent_cyan)
        } else if hovered {
            egui::Stroke::new(1.0, THEME.border_strong)
        } else {
            egui::Stroke::new(1.0, THEME.border_subtle)
        };
        p.rect_stroke(rect, CornerRadius::same(10), stroke, egui::StrokeKind::Inside);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Game folder, Workshop folder and ModsConfig.xml, each with "Browse…".
fn paths_section(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    let top = ui.cursor().min;
    full_card(ui, |ui| {
        group_title(ui, t.get(TranslationKey::SettingsRimWorldPath));
        let path_str = app
            .steam_paths
            .game_path
            .as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| t.get(TranslationKey::SettingsNotFound).to_string());
        if path_row(ui, &path_str, t.get(TranslationKey::SettingsBrowse)) {
            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                app.set_game_path(folder);
            }
        }
        if app.steam_paths.game_path.is_some() {
            let version = app
                .steam_paths
                .game_version
                .clone()
                .unwrap_or_else(|| t.get(TranslationKey::SettingsNotFound).to_string());
            let found = fmt(
                t.get(TranslationKey::SettingsGameDetected),
                &[&version, app.steam_paths.engine.label()],
            );
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.add(svg_icon(ICON_STATUS_OK, Vec2::splat(14.0), THEME.accent_emerald));
                wrapped(ui, &found, THEME.accent_emerald);
            });
        }
    });
    mark_card(ui, Place::GameFolder, top);
    ui.add_space(8.0);
    full_card(ui, |ui| {
        group_title(ui, t.get(TranslationKey::SettingsWorkshopPath));
        let path_str = app
            .steam_paths
            .workshop_path
            .as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| t.get(TranslationKey::SettingsNotFound).to_string());
        if path_row(ui, &path_str, t.get(TranslationKey::SettingsBrowse)) {
            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                app.set_workshop_path(folder);
            }
        }
    });
    ui.add_space(8.0);
    full_card(ui, |ui| {
        group_title(ui, t.get(TranslationKey::SettingsConfigPath));
        let path_str = app
            .mods_config_path
            .as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| t.get(TranslationKey::SettingsNotFound).to_string());
        if path_row(ui, &path_str, t.get(TranslationKey::SettingsBrowse)) {
            if let Some(file) = rfd::FileDialog::new()
                .add_filter("ModsConfig.xml", &["xml"])
                .pick_file()
            {
                app.set_mods_config_path(file);
            }
        }
        if app.mods_config_path.is_none() {
            ui.label(
                egui::RichText::new(crate::i18n::tr!(
                    "Не найден: запустите RimWorld один раз или укажите файл вручную",
                    "Not found: start RimWorld once or pick the file by hand",
                    "未找到：先启动一次 RimWorld，或手动选择文件"
                ))
                .color(THEME.accent_amber)
                .size(12.0),
            );
        }
        // Config outside the game's own AppData folder: "Play" points the game at it.
        if let Some(dir) = app.save_data_folder() {
            hint(
                ui,
                &fmt(
                    t.get(TranslationKey::SettingsSaveDataFolder),
                    &[&dir.display().to_string()],
                ),
            );
        }
    });
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        if secondary_button_icon(ui, ICON_REFRESH, t.get(TranslationKey::SettingsAutoDetect)).clicked() {
            app.reset_paths_to_auto();
        }
        let idle = !app.steam_busy();
        if button_if(
            ui,
            idle,
            Some(ICON_STEAM),
            t.get(TranslationKey::SettingsCheckSteam),
            ButtonStyle::Secondary,
        )
        .clicked()
        {
            app.check_steam_api();
        }
    });
    hint(ui, t.get(TranslationKey::SettingsSavedHint));
}

/// Launch flags of the installed engine, extra arguments, a save backup before launch.
fn launch_section(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    full_card(ui, |ui| {
        group_title(ui, t.get(TranslationKey::SettingsLaunchTitle));
        // Flags depend on the engine: Unity (1.6) and Waylith (1.7) take different arguments.
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(6.0);
            for (flag, verified) in known_launch_flags(app.steam_paths.engine) {
                let on = app.launch_flags.contains(*flag);
                let mut resp = chip(ui, None, flag, 0, on);
                if !*verified {
                    resp = resp.on_hover_text(t.get(TranslationKey::SettingsLaunchUnverified));
                }
                if resp.clicked() && !app.launch_flags.remove(*flag) {
                    app.launch_flags.insert(flag.to_string());
                }
            }
        });
        ui.add_space(8.0);
        wrapped(ui, t.get(TranslationKey::SettingsLaunchExtraArgs), THEME.text_primary);
        ui.add(
            egui::TextEdit::singleline(&mut app.launch_extra_args)
                .margin(egui::Margin::symmetric(8, 6))
                .desired_width(ui.available_width().min(480.0)),
        );
        ui.add_space(2.0);
        if app.steam_paths.engine == GameEngine::Waylith {
            hint(ui, t.get(TranslationKey::SettingsLaunchWaylithHint));
        }
    });
}

/// The community load-order database: how many rules, update or import it.
fn community_db_card(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    full_card(ui, |ui| {
        group_title(ui, t.get(TranslationKey::SettingsDbTitle));
        ui.label(
            t.get(TranslationKey::SettingsDbCount)
                .replace("{}", &app.community_db_rules_count.to_string()),
        );
        hint(ui, t.get(TranslationKey::SettingsDbHint));
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let downloading = app.rules_rx.is_some();
            let idle = !downloading;
            let secondary = ButtonStyle::Secondary;
            if button_if(
                ui,
                idle,
                Some(ICON_REFRESH),
                t.get(TranslationKey::SettingsBtnUpdateDb),
                secondary,
            )
            .clicked()
            {
                app.update_community_rules();
            }
            if button_if(
                ui,
                idle,
                Some(ICON_FOLDER),
                t.get(TranslationKey::SettingsBtnImportDb),
                secondary,
            )
            .clicked()
            {
                let mut dialog = rfd::FileDialog::new().add_filter("communityRules.json", &["json"]);
                if let Some(dir) = crate::community_rules::find_rimpy_rules_dir() {
                    dialog = dialog.set_directory(dir);
                }
                if let Some(file) = dialog.pick_file() {
                    app.import_community_rules(&file);
                }
            }
            if downloading {
                ui.spinner();
            }
        });
    });
}

/// Updates of the mods and duplicates hidden with "Ignore".
fn mods_section(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    full_card(ui, |ui| {
        group_title(ui, t.get(TranslationKey::SettingsVersionsTitle));
        let mut watch = app.watch_mod_updates;
        if setting_row(
            ui,
            crate::i18n::tr!("Следить за обновлениями модов", "Watch for mod updates", "关注模组更新"),
            Some(crate::i18n::tr!(
                "При запуске программа сверяет моды с Workshop, а на вкладке «Моды» показывает, какие из них Steam обновил после последнего сейва.",
                "At the start the app compares the mods with the Workshop, and the Mods tab says which ones Steam has updated since the last save.",
                "启动时程序会将模组与创意工坊比较，“模组”页会显示上次存档之后 Steam 更新了哪些模组。"
            )),
            &mut watch,
        ) {
            app.set_watch_mod_updates(watch);
        }
    });

    ui.add_space(8.0);
    full_card(ui, |ui| {
        group_title(
            ui,
            crate::i18n::tr!("Скрытые копии модов", "Hidden mod copies", "已隐藏的模组副本"),
        );
        let hidden = app.hidden_duplicates().len();
        if hidden > 0 {
            let count = crate::i18n::tr!("Скрыто: {}", "Hidden: {}", "已隐藏：{}", hidden);
            let show = t.get(TranslationKey::SettingsShowDuplicates);
            let show_all = if hidden > 1 {
                crate::i18n::tr!("Показать все снова", "Show all again", "全部重新显示")
            } else {
                show
            };
            let size = Vec2::new(styled_button_width(ui, false, show_all), 32.0);
            control_row(ui, &count, None, size, |ui| {
                if secondary_button(ui, show_all).clicked() {
                    app.show_ignored_duplicates();
                }
            });
            let mut show_one = None;
            for copy in app.hidden_duplicates() {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(egui::RichText::new(&copy.name).color(THEME.text_primary).size(13.0))
                        .on_hover_text(&copy.package_id);
                    if hidden > 1 && small_button(ui, show, ButtonStyle::Secondary).clicked() {
                        show_one = Some(copy.package_id.clone());
                    }
                });
                super::view_mods::copy_folders(ui, copy);
            }
            if let Some(id) = show_one {
                app.show_ignored_duplicate(&id);
            }
        } else {
            hint(
                ui,
                crate::i18n::tr!(
                    "Нет. Копию можно скрыть кнопкой «Игнорировать» в карточке дублей на вкладке «Моды».",
                    "None. A copy can be hidden with \"Ignore\" in the duplicates card on the Mods tab.",
                    "无。可在“模组”页的重复卡片中用“忽略”隐藏副本。"
                ),
            );
        }
    });
}

/// Update check, all settings in one file, feedback, the game.
fn about_section(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    // Update check: a badge next to the version; the update itself only on a button.
    full_card(ui, |ui| {
        let mut on = app.check_updates;
        let hint_text = fmt(
            t.get(TranslationKey::SettingsUpdateCheckHint),
            &[crate::update_check::current_version()],
        );
        if setting_row(
            ui,
            t.get(TranslationKey::SettingsUpdateCheck),
            Some(&hint_text),
            &mut on,
        ) {
            app.check_updates = on;
            if on {
                app.start_update_check();
            } else {
                // An answer still on its way would bring the badge back.
                app.update_rx = None;
                app.update_available = None;
            }
        }
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            let checking = app.update_rx.is_some();
            let label = if checking {
                crate::i18n::tr!("Проверяю…", "Checking…", "正在检查…")
            } else {
                crate::i18n::tr!("Проверить сейчас", "Check now", "立即检查")
            };
            if button_if(ui, !checking, Some(ICON_REFRESH), label, ButtonStyle::Secondary).clicked() {
                app.check_for_update_now();
            }
            if secondary_button(ui, crate::i18n::tr!("Страница на GitHub", "GitHub page", "GitHub 页面"))
                .on_hover_text(crate::update_check::REPO_PAGE)
                .clicked()
            {
                open_external(crate::update_check::REPO_PAGE);
            }
            if secondary_button(ui, crate::i18n::tr!("Гайд по программе", "Tour of the app", "程序导览")).clicked()
            {
                app.start_guide(ui.ctx());
            }
        });
        update_result_row(app, ui);
    });

    // All settings in one file: to keep or to move to another computer.
    ui.add_space(8.0);
    full_card(ui, |ui| {
        group_title(ui, t.get(TranslationKey::SettingsBackupTitle));
        hint(ui, t.get(TranslationKey::SettingsBackupHint));
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if secondary_button_icon(ui, ICON_SAVE, t.get(TranslationKey::SettingsBackupExport)).clicked() {
                if let Some(target) = rfd::FileDialog::new()
                    .set_file_name("RimWorldModManager-settings.zip")
                    .add_filter("zip", &["zip"])
                    .save_file()
                {
                    app.export_settings(&target);
                }
            }
            if secondary_button_icon(ui, ICON_FOLDER, t.get(TranslationKey::SettingsBackupImport))
                .on_hover_text(t.get(TranslationKey::SettingsBackupImportHint))
                .clicked()
            {
                if let Some(source) = rfd::FileDialog::new().add_filter("zip", &["zip"]).pick_file() {
                    app.import_settings(&source);
                }
            }
        });
    });

    // Where the program keeps its own files.
    ui.add_space(8.0);
    let data_dir = crate::game_install::manager_data_dir();
    let response = full_card(ui, |ui| {
        group_title(ui, crate::i18n::tr!("Папка программы", "App folder", "程序文件夹"));
        hint(
            ui,
            crate::i18n::tr!(
                "Здесь лежат настройки, бэкапы порядка модов и кэш. Нажмите, чтобы открыть.",
                "Settings, load order backups and the cache are kept here. Click to open.",
                "这里存放设置、加载顺序备份和缓存。点击打开。"
            ),
        );
        ui.add_space(4.0);
        super::view_backups::folder_line(ui, &data_dir);
        ui.min_rect()
    });
    let card = ui.interact(
        response.expand(12.0),
        egui::Id::unique("settings_data_card"),
        egui::Sense::click(),
    );
    if card
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(data_dir.display().to_string())
        .clicked()
    {
        open_external(data_dir);
    }

    // Feedback: a bug has a report in one file first; both open their form on GitHub, the
    // versions filled in.
    ui.add_space(8.0);
    let top = ui.cursor().min;
    full_card(ui, |ui| {
        group_title(ui, crate::i18n::tr!("Обратная связь", "Feedback", "反馈"));
        hint(
            ui,
            crate::i18n::tr!(
                "Откроется форма на GitHub; версии программы и игры уже вписаны. Нужен аккаунт GitHub.",
                "Opens a form on GitHub with the app and game versions filled in. Needs a GitHub account.",
                "将在 GitHub 打开表单，程序和游戏版本已填好。需要 GitHub 账号。"
            ),
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            if danger_button_icon(
                ui,
                ICON_STATUS_ERROR,
                crate::i18n::tr!("Нашёл баг", "Report a bug", "报告错误"),
            )
            .clicked()
            {
                app.open_report();
            }
            if secondary_button_icon(
                ui,
                ICON_INFO,
                crate::i18n::tr!("Есть идея", "Suggest an idea", "提个建议"),
            )
            .clicked()
            {
                open_external(feedback_url("feature_request.yml", None));
            }
        });
    });

    mark_card(ui, Place::Feedback, top);

    // The game the app works with: its version and folder; a click opens the folder.
    ui.add_space(8.0);
    let game = app.steam_paths.game_path.clone();
    let response = full_card(ui, |ui| {
        group_title(ui, crate::i18n::tr!("Игра", "Game", "游戏"));
        match &game {
            Some(dir) => {
                let version = app
                    .steam_paths
                    .game_version
                    .clone()
                    .unwrap_or_else(|| t.get(TranslationKey::SettingsNotFound).to_string());
                ui.horizontal(|ui| {
                    let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
                    ui.painter().circle_filled(dot.center(), 4.0, THEME.accent_emerald);
                    ui.label(
                        egui::RichText::new(format!("RimWorld {version} · {}", app.steam_paths.engine.label()))
                            .color(THEME.text_primary)
                            .strong(),
                    );
                });
                super::view_backups::folder_line(ui, dir);
            }
            None => {
                ui.label(egui::RichText::new(t.get(TranslationKey::SettingsNotFound)).color(THEME.accent_amber));
            }
        }
        ui.min_rect()
    });
    if let Some(dir) = game {
        let card = ui.interact(
            response.expand(12.0),
            egui::Id::unique("settings_game_card"),
            egui::Sense::click(),
        );
        if card
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(crate::i18n::tr!(
                "Открыть папку игры",
                "Open the game folder",
                "打开游戏文件夹"
            ))
            .clicked()
        {
            open_external(dir);
        }
    }
}

/// A newer version if there is one, else how the last check ended; and the version before.
fn update_result_row(app: &mut App, ui: &mut Ui) {
    if let Some(latest) = &app.update_available {
        ui.add_space(6.0);
        let text = crate::i18n::tr!("Вышла {}.", "{} is out.", "{} 已发布。", latest.tag);
        wrapped(ui, &text, THEME.accent_emerald);
        ui.add_space(4.0);
        if small_button(
            ui,
            crate::i18n::tr!("Обновить…", "Update…", "更新…"),
            ButtonStyle::Secondary,
        )
        .clicked()
        {
            app.open_program_update();
        }
    }
    check_result_row(app, ui);
    // Not after going back to an older one: then it is the version that is out.
    let out = app.update_available.as_ref().map(|r| r.tag.trim_start_matches('v'));
    if let Some((version, _)) = app
        .program_update
        .previous
        .as_ref()
        .filter(|(v, _)| Some(v.as_str()) != out)
    {
        ui.add_space(6.0);
        let text = crate::i18n::tr!(
            "Предыдущая версия: v{}.",
            "The version before: v{}.",
            "上一个版本：v{}。",
            version
        );
        hint(ui, &text);
        ui.add_space(4.0);
        let label = crate::i18n::tr!("Вернуть её", "Bring it back", "恢复该版本");
        let obstacle = app.restart_obstacle();
        let button = small_button_if(ui, obstacle.is_none(), label, ButtonStyle::Secondary);
        if button.on_hover_text(obstacle.unwrap_or_default()).clicked() {
            app.restore_previous_program();
        }
    }
}

fn check_result_row(app: &App, ui: &mut Ui) {
    let Some(result) = app
        .update_result
        .as_ref()
        .filter(|r| r.is_err() || app.update_available.is_none())
    else {
        return;
    };
    ui.add_space(6.0);
    let (text, color, link) = match result {
        Ok(_) => (
            crate::i18n::tr!(
                "Установлена последняя версия: v{}.",
                "You have the latest version: v{}.",
                "已是最新版本：v{}。",
                crate::update_check::current_version()
            ),
            THEME.accent_emerald,
            None,
        ),
        Err(e) => (
            crate::i18n::tr!(
                "Не удалось спросить GitHub: {}. Новую версию можно посмотреть в браузере.",
                "Couldn't ask GitHub: {}. You can look for a new version in the browser.",
                "无法连接 GitHub：{}。可在浏览器中查看新版本。",
                e
            ),
            THEME.accent_amber,
            Some((
                crate::i18n::tr!("Открыть список версий", "Open the releases", "打开版本列表"),
                crate::update_check::RELEASES_PAGE,
            )),
        ),
    };
    ui.add(egui::Label::new(egui::RichText::new(text).color(color).size(12.0)).wrap());
    if let Some((label, url)) = link {
        ui.add_space(4.0);
        if small_button_if(ui, true, label, ButtonStyle::Secondary).clicked() {
            open_external(url);
        }
    }
}

/// A new GitHub issue with the given form; the app version (and the game's, for a bug) filled in.
pub(super) fn feedback_url(template: &str, game_version: Option<&str>) -> String {
    let encode = |s: &str| -> String {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
                _ => format!("%{b:02X}"),
            })
            .collect()
    };
    let mut url = format!(
        "https://github.com/Kansikoru/rimworld-mod-manager/issues/new?template={template}&manager-version={}",
        encode(crate::update_check::current_version())
    );
    if let Some(game) = game_version {
        url.push_str(&format!("&game-version={}", encode(game)));
    }
    url
}

/// Pairs of mods whose order the player hid with "Don't show again", each with a button
/// that brings the check back.
fn ignored_order_card(app: &mut App, ui: &mut Ui) {
    let mut bring_back: Option<Option<usize>> = None;
    full_card(ui, |ui| {
        ui.vertical(|ui| {
            group_title(ui, crate::i18n::tr!(
                    "Скрытые предупреждения",
                    "Hidden warnings",
                    "已隐藏的警告"
                ));
            hint(
                ui,
                crate::i18n::tr!(
                    "Пары, для которых вы нажали «Больше не показывать»: менеджер не предупреждает об их порядке и о том, что одному нужен код другого. Сортировка их всё равно учитывает.",
                    "Pairs you pressed \"Don't show again\" for: the manager doesn't warn about their order, nor that one needs the other's code. The sort still takes them into account.",
                    "你点过“不再显示”的组合：管理器不再提示它们的顺序，也不再提示其中一个需要另一个的代码。排序仍会考虑它们。"
                ),
            );
            ui.add_space(4.0);
            let pairs = &app.ignored_order;
            if pairs.is_empty() {
                ui.label(
                    egui::RichText::new(crate::i18n::tr!("Скрытых нет", "None hidden", "没有隐藏项"))
                        .color(THEME.text_muted)
                        .size(12.0),
                );
            }
            // Today's name of an installed mod, else the one it had when it was hidden.
            let name = |id: &str, stored: &str| {
                crate::app::lookup_mod(&app.mod_index, &app.all_mods, id).map_or_else(
                    || {
                        if stored.is_empty() {
                            id.to_string()
                        } else {
                            stored.to_string()
                        }
                    },
                    |m| m.name.clone(),
                )
            };
            for (i, pair) in pairs.iter().enumerate() {
                let end = |ui: &mut Ui| {
                    let again = crate::i18n::tr!(
                        "Снова проверять порядок этой пары",
                        "Check the order of this pair again",
                        "重新检查这一对的顺序"
                    );
                    if icon_button(ui, ICON_TRASH, Vec2::splat(14.0), THEME.text_muted)
                        .on_hover_text(again)
                        .clicked()
                    {
                        bring_back = Some(Some(i));
                    }
                };
                let text = format!("«{}» ⇄ «{}»", name(&pair.a, &pair.a_name), name(&pair.b, &pair.b_name));
                wide_row(ui, false, egui::Sense::hover(), end, |ui| {
                    row_name(ui, &text, THEME.text_primary)
                })
                .on_hover_text(format!("{} ⇄ {}", pair.a, pair.b));
            }
            if pairs.len() > 1 {
                ui.add_space(8.0);
                if secondary_button(
                    ui,
                    &crate::i18n::tr!(
                        "Снова проверять все ({})",
                        "Check all again ({})",
                        "全部重新检查（{}）",
                        pairs.len()
                    ),
                )
                .clicked()
                {
                    bring_back = Some(None);
                }
            }
        });
    });
    if let Some(index) = bring_back {
        app.unignore_order(index);
    }
}

/// The player's own "this mod after that one" rules, each with a button that removes it.
fn own_order_rules_card(app: &mut App, ui: &mut Ui) {
    let t = app.i18n;
    let mut remove: Option<usize> = None;
    let mut reset_all = false;
    full_card(ui, |ui| {
        ui.vertical(|ui| {
            group_title(ui, t.get(TranslationKey::SettingsOrderTitle));
            hint(ui, t.get(TranslationKey::SettingsOrderHint));
            ui.add_space(4.0);
            let rules = &app.community_db.user_order;
            if rules.is_empty() {
                ui.label(
                    egui::RichText::new(t.get(TranslationKey::SettingsOrderEmpty))
                        .color(THEME.text_muted)
                        .size(12.0),
                );
            }
            // Today's name of an installed mod, else the one it had when the rule was made.
            let name = |id: &str, stored: &str| {
                crate::app::lookup_mod(&app.mod_index, &app.all_mods, id).map_or_else(
                    || {
                        if stored.is_empty() {
                            id.to_string()
                        } else {
                            stored.to_string()
                        }
                    },
                    |m| m.name.clone(),
                )
            };
            for (i, rule) in rules.iter().enumerate() {
                let end = |ui: &mut Ui| {
                    if icon_button(ui, ICON_TRASH, Vec2::splat(14.0), THEME.text_muted)
                        .on_hover_text(t.get(TranslationKey::SettingsOrderDelete))
                        .clicked()
                    {
                        remove = Some(i);
                    }
                };
                let (after, before) = (
                    name(&rule.after, &rule.after_name),
                    name(&rule.before, &rule.before_name),
                );
                let text = fmt(t.get(TranslationKey::SettingsOrderRule), &[&after, &before]);
                wide_row(ui, false, egui::Sense::hover(), end, |ui| {
                    row_name(ui, &text, THEME.text_primary)
                })
                .on_hover_text(format!("{} → {}", rule.before, rule.after));
            }
            // Reset of every rule at the bottom of the card, asked once more before it goes.
            if !rules.is_empty() {
                ui.add_space(8.0);
                let confirm_id = egui::Id::unique("reset_own_order_rules");
                let asking = ui.data(|d| d.get_temp::<bool>(confirm_id).unwrap_or(false));
                if asking {
                    ui.label(
                        egui::RichText::new(t.get(TranslationKey::SettingsOrderResetConfirm))
                            .color(THEME.accent_rose)
                            .size(12.0),
                    );
                    ui.horizontal(|ui| {
                        if danger_button_icon(ui, ICON_TRASH, t.get(TranslationKey::SettingsOrderResetYes)).clicked() {
                            reset_all = true;
                            ui.data_mut(|d| d.remove::<bool>(confirm_id));
                        }
                        if secondary_button(ui, t.get(TranslationKey::BtnCancel)).clicked() {
                            ui.data_mut(|d| d.remove::<bool>(confirm_id));
                        }
                    });
                } else if danger_button_icon(
                    ui,
                    ICON_TRASH,
                    &fmt(
                        t.get(TranslationKey::SettingsOrderResetAll),
                        &[&rules.len().to_string()],
                    ),
                )
                .clicked()
                {
                    ui.data_mut(|d| d.insert_temp(confirm_id, true));
                }
            }
        });
    });
    if reset_all {
        app.reset_order_rules();
    } else if let Some(i) = remove {
        app.remove_order_rule(i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::tr;
    use crate::ui::test_screen::Screen;
    use crate::ui::theme::Accent;
    use crate::ui_prefs::UiPrefs;
    use eframe::egui::vec2;

    #[test]
    fn an_own_accent_is_picked_by_hand_and_waits_while_a_palette_is_chosen() {
        let mut app = App::default();
        app.ui_prefs = UiPrefs::default();
        let mut screen = Screen::new(900.0, 700.0, 1.0);
        screen.draw(|ui| accent_choice(&mut app, ui));
        let name = screen.text(tr!("Свой", "Custom", "自定义"));
        let theme = app.ui_prefs.colors().accent_cyan;

        // The first click: the color on the screen, and the picker is open.
        screen.click(name.center(), |ui| accent_choice(&mut app, ui));
        let own = |app: &App| app.ui_prefs.own_accent.filter(|_| app.ui_prefs.use_own_accent);
        assert_eq!(own(&app), Some([theme.r(), theme.g(), theme.b()]));

        // A drag over the square of shades: the accent follows the mouse.
        let field = screen.text("R ").center();
        let square = field - vec2(0.0, 13.0 + 8.0 + 18.0 + 8.0 + 75.0);
        screen.mouse(square, Some(true), |ui| accent_choice(&mut app, ui));
        let first = own(&app);
        let square = square + vec2(60.0, -40.0);
        screen.mouse(square, None, |ui| accent_choice(&mut app, ui));
        let picked = own(&app);
        screen.mouse(square, Some(false), |ui| accent_choice(&mut app, ui));
        assert!(first != Some([theme.r(), theme.g(), theme.b()]) && picked != first);
        assert_eq!(own(&app), picked, "it stays when the button is let go");

        // The last palette stands left of the own swatch.
        let last = name.left_center() - vec2(30.0 + 8.0 + 12.0, 0.0);
        screen.click(last, |ui| accent_choice(&mut app, ui));
        let prefs = &app.ui_prefs;
        assert_eq!((prefs.accent, prefs.use_own_accent), (Accent::Graphite, false));
        assert_eq!(prefs.own_accent, picked, "kept for later");
        screen.click(name.center(), |ui| accent_choice(&mut app, ui));
        assert_eq!(own(&app), picked);
    }
}

#[cfg(test)]
mod hidden_copies_tests {
    use super::*;
    use crate::models::ModOrigin;
    use crate::scanner::DuplicateModEntry;
    use crate::ui::test_screen::Screen;

    #[test]
    fn hidden_copies_are_named_and_come_back_one_by_one() {
        let mut app = App::default();
        app.rescan_rx = None;
        app.duplicate_mods = ["one", "two"]
            .map(|id| DuplicateModEntry {
                package_id: format!("copy.{id}"),
                name: format!("Copied {id}"),
                origins: vec![
                    (ModOrigin::Local, format!("Mods/{id}").into()),
                    (ModOrigin::Workshop, format!("294100/{id}").into()),
                ],
            })
            .to_vec();
        app.ignored_duplicates.clear();
        app.ignore_duplicate("copy.one");
        app.ignore_duplicate("copy.two");
        let mut screen = Screen::new(640.0, 900.0, 1.0);
        screen.draw(|ui| mods_section(&mut app, ui));
        assert!(["Copied one", "Mods/one", "294100/one", "Copied two"]
            .iter()
            .all(|text| screen.shows(text)));
        let row = screen.text("Copied one").center().y;
        let right = screen.text("Copied one").right();
        screen.click(egui::pos2(right + 30.0, row), |ui| mods_section(&mut app, ui));
        screen.draw(|ui| mods_section(&mut app, ui));
        assert!(!screen.shows("Copied one") && screen.shows("Copied two"));
        app.show_ignored_duplicates();
    }
}
