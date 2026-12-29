//! The short tour of the program for a first start: a window with the choice of a language and
//! the offer, then steps that outline a place, say what it is for, and at some ask for a click.
//! The places tell where they are themselves (`mark`), so the tour follows any layout.

use eframe::egui::{self, pos2, vec2, Align, Id, Order, Rect, Sense, Stroke, Ui, Vec2};

use super::components::*;
use super::theme::THEME;
use super::view_settings::{open_section_named, shown_section, Section};
use super::windows;
use crate::app::{App, AppTab};
use crate::i18n::{tr, Language};

/// What a step outlines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Lists,
    SaveOrder,
    Tab(AppTab),
    Page,
    SettingsSection(Section),
    /// The card of the open Settings section.
    GameFolder,
    TabSwitches,
    Feedback,
    Companion,
    Copies,
    Languages,
    SteamCmdSwitch,
    SteamCmdInstall,
    /// Where the translator's languages are downloaded.
    Translator,
    MachineTranslation,
}

/// Where the player is in the tour.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Guide {
    #[default]
    Off,
    /// The first window: the language, and whether to show the tour.
    Welcome,
    /// The steps, chosen at the start (a tab hidden meanwhile doesn't move them), and the current one.
    Tour(Vec<Place>, usize),
}

const WIDTH: f32 = 340.0;

/// What `mark` looks for, and whether the page still has to scroll to it.
fn wanted_id() -> Id {
    Id::unique("guide_wanted")
}

fn found_id() -> Id {
    Id::unique("guide_found")
}

/// Called where the places are drawn: `rect` is where `place` came out in this frame.
pub fn mark(ui: &Ui, place: Place, rect: Rect) {
    let ctx = ui.ctx();
    let wanted = ctx.data(|d| d.get_temp::<(Place, bool)>(wanted_id()));
    let Some((_, scroll)) = wanted.filter(|(wanted, _)| *wanted == place) else {
        return;
    };
    // A tab in a window of its own has other coordinates.
    if ctx.viewport_id() != egui::ViewportId::ROOT {
        return;
    }
    if scroll {
        ui.scroll_to_rect_animation(rect, Some(Align::Center), egui::style::ScrollAnimation::none());
        ctx.data_mut(|d| d.insert_temp(wanted_id(), (place, false)));
    }
    let seen = rect.intersect(ui.clip_rect());
    ctx.data_mut(|d| d.insert_temp(found_id(), seen));
}

/// The tab and the section of the settings a step is shown on.
fn page_of(place: Place) -> (AppTab, Option<Section>) {
    use AppTab::{Mods, Settings, Translations, Workshop};
    match place {
        Place::Lists | Place::SaveOrder | Place::Tab(_) => (Mods, None),
        Place::Page => (Workshop, None),
        // Not the one that is to be opened.
        Place::SettingsSection(_) | Place::Languages => (Settings, Some(Section::Appearance)),
        Place::GameFolder => (Settings, Some(Section::Paths)),
        Place::TabSwitches => (Settings, Some(Section::Tabs)),
        Place::Feedback => (Settings, Some(Section::About)),
        Place::Companion => (Settings, Some(Section::Companion)),
        Place::Copies => (Settings, Some(Section::Mods)),
        Place::SteamCmdSwitch | Place::SteamCmdInstall => (Settings, Some(Section::Steam)),
        Place::Translator => (Settings, Some(Section::Translator)),
        Place::MachineTranslation => (Translations, None),
    }
}

/// The player clicks through the outline here; elsewhere it only shows.
fn is_open(place: Place) -> bool {
    matches!(
        place,
        Place::Tab(_) | Place::SettingsSection(_) | Place::GameFolder | Place::TabSwitches | Place::Languages
    )
}

fn words(place: Place) -> (&'static str, &'static str) {
    match place {
        Place::Lists => (
            tr!("Моды", "Mods", "模组"),
            tr!(
                "Слева моды, которые скачаны, но выключены. Справа включённые, в том порядке, в каком их загрузит игра. Плюс включает мод, крестик выключает, ещё моды можно перетаскивать.",
                "On the left are the mods you have that are off. On the right are the active ones, in the order the game loads them. The plus turns a mod on, the cross turns it off, and you can drag mods too.",
                "左侧是已下载但未启用的模组，右侧是已启用的模组，按游戏加载顺序排列。加号启用模组，叉号停用模组，也可以拖动模组。"
            ),
        ),
        Place::SaveOrder => (
            tr!("Сохранить порядок", "Save order", "保存排序"),
            tr!(
                "Игра увидит изменения только после этой кнопки. Рядом «Авто-сортировка»: она сама расставит моды по правилам.",
                "The game sees your changes only after this button. Next to it is Auto-Sort: it puts the mods in the right order for you.",
                "点击此按钮后游戏才会看到更改。旁边的“自动排序”会按规则排列模组。"
            ),
        ),
        Place::Tab(AppTab::Settings) => (
            tr!("Настройки", "Settings", "设置"),
            tr!(
                "Нажмите на «Настройки».",
                "Click Settings.",
                "请点击“设置”。"
            ),
        ),
        Place::Tab(_) => (
            "Workshop",
            tr!(
                "Здесь можно искать и скачивать новые моды. Нажмите на эту вкладку.",
                "Here you look for new mods and download them. Click this tab.",
                "在这里搜索和下载新模组。请点击此标签页。"
            ),
        ),
        Place::Page => (
            tr!("Поиск модов", "Looking for mods", "搜索模组"),
            tr!(
                "Напишите название в поиске и нажмите «Скачать» у мода. Когда он скачается, он появится на вкладке «Моды» слева.",
                "Type a name in the search and press Download on a mod. Once it is downloaded, it appears on the Mods tab on the left.",
                "在搜索框中输入名称，然后在模组上点击“下载”。下载完成后，它会出现在“模组”页左侧。"
            ),
        ),
        Place::GameFolder => (
            tr!("Папка игры", "Game folder", "游戏文件夹"),
            tr!(
                "Программа не нашла RimWorld сама. Укажите папку, где лежит игра: подойдёт любая, не только из Steam.",
                "The app didn't find RimWorld by itself. Pick the folder the game is in: any will do, not only Steam's.",
                "程序未能自动找到 RimWorld。请选择游戏所在的文件夹：任何来源均可，不限于 Steam。"
            ),
        ),
        Place::SettingsSection(_) => (
            tr!("Вкладки", "Tabs", "标签页"),
            tr!(
                "Здесь выбирают, какие вкладки видны слева. Нажмите сюда.",
                "Here you choose which tabs are shown on the left. Click here.",
                "在这里选择左侧显示哪些标签页。请点击这里。"
            ),
        ),
        Place::TabSwitches => (
            tr!("Какие вкладки видны", "Which tabs are shown", "显示哪些标签页"),
            tr!(
                "Попробуйте: нажмите на переключатель у «Сборок». Вкладка появится слева, а если нажать ещё раз, пропадёт.",
                "Try it: click the switch of Modpacks. The tab appears on the left, and another click hides it.",
                "试一试：点击“模组包”的开关。标签页会出现在左侧，再次点击则会隐藏。"
            ),
        ),
        Place::Feedback => (
            tr!("Нашли баг или есть идея", "A bug or an idea", "发现错误或有建议"),
            tr!(
                "Напишите отсюда. «Нашёл баг» соберёт отчёт одним файлом, «Есть идея» откроет форму на GitHub.",
                "Write from here. Report a bug puts a report into one file, Suggest an idea opens a form on GitHub.",
                "可以从这里反馈。“报告错误”会生成一个报告文件，“提个建议”会打开 GitHub 表单。"
            ),
        ),
        Place::Companion => (
            tr!("Мод-компаньон", "Companion mod", "伴侣模组"),
            tr!(
                "Маленький мод для самой игры, ставить его необязательно. Он измеряет загрузку игры и видеопамять модов, а анализатор логов показывает, какие моды тормозят или мешают друг другу. В игре он ничего не меняет.",
                "A small mod for the game itself, you don't have to install it. It measures how long the game loads and the mods' video memory, and the Log Analyzer shows which mods are slow or get in each other's way. It changes nothing in the game.",
                "供游戏使用的小模组，可以不安装。它会测量游戏加载时间和模组占用的显存，日志分析器会显示哪些模组较慢或互相冲突。它不会改变游戏内容。"
            ),
        ),
        Place::Copies => (
            tr!("Версии и копии", "Versions and copies", "版本和副本"),
            tr!(
                "Программа следит, какие моды обновились после последнего сейва. Если обновление всё сломало, нажмите на мод правой кнопкой и верните прошлую версию. Ниже - копии одного мода, которые вы скрыли.",
                "The app watches which mods were updated after your last save. If an update broke something, right-click the mod and bring back the version before. Below are the copies of a mod you have hidden.",
                "程序会关注上次存档后更新了哪些模组。如果更新导致问题，请右键点击模组并恢复之前的版本。下方是您隐藏的模组副本。"
            ),
        ),
        Place::Languages => (
            tr!("Внешний вид", "Appearance", "外观"),
            tr!(
                "Здесь меняется язык программы. Ниже тема, цвета, шрифт и размер текста.",
                "Here you change the app's language. Below are the theme, the colors, the font and the text size.",
                "在这里更改程序语言。下方是主题、颜色、字体和文字大小。"
            ),
        ),
        Place::SteamCmdSwitch => (
            tr!("Что такое SteamCMD", "What SteamCMD is", "什么是 SteamCMD"),
            tr!(
                "Это программа Valve, которая скачивает моды из Workshop без аккаунта и без клиента Steam. Игра из Steam? Оставьте переключатель выключенным: моды скачает сам Steam. Игра из другого магазина - включите его.",
                "A program by Valve that downloads mods from the Workshop without an account and without the Steam client. Is your game from Steam? Leave this switch off: Steam downloads the mods itself. If the game is from another store, turn it on.",
                "这是 Valve 的程序，无需账号和 Steam 客户端即可从创意工坊下载模组。游戏来自 Steam？请保持关闭，由 Steam 下载模组。游戏来自其他商店时请开启。"
            ),
        ),
        Place::Translator => (
            tr!("Переводчик модов", "Mod translator", "模组翻译器"),
            tr!(
                "Если у мода нет перевода, программа переведёт его сама. Скачайте здесь язык, с которого переводить, чаще всего это английский. Ошибки в таком переводе будут, поэтому готовый перевод из Мастерской лучше.",
                "If a mod has no translation, the app can translate it for you. Download the language to translate from here, mostly it is English. Such a translation has mistakes, so a ready one from the Workshop is better.",
                "如果模组没有翻译，程序可以为您翻译。请在这里下载源语言，通常是英语。这种翻译会有错误，因此创意工坊的现成翻译更好。"
            ),
        ),
        Place::MachineTranslation => (
            tr!("Машинный перевод", "Machine translation", "机器翻译"),
            tr!(
                "Когда язык скачан, здесь список модов: отметьте нужные и нажмите «Перевести». Сами моды не меняются: перевод складывается в отдельный мод, программа включит его сама. Потом нажмите «Сохранить порядок» на вкладке «Моды».",
                "Once a language is downloaded, your mods are listed here: tick some and press Translate. The mods themselves don't change: the translation goes into a mod of its own, and the app turns it on. Then press Save Order on the Mods tab.",
                "下载语言后，这里会列出模组：勾选需要的并点击“翻译”。模组本身不会改变：翻译存放在单独的模组中，程序会自动启用它。然后在“模组”页点击“保存排序”。"
            ),
        ),
        Place::SteamCmdInstall => (
            tr!("Как пользоваться SteamCMD", "How to use SteamCMD", "如何使用 SteamCMD"),
            tr!(
                "Включите его и скачивайте моды на вкладке Workshop как обычно. SteamCMD установится сам при первой загрузке, или поставьте его заранее этой кнопкой. Обновлять такие моды нужно кнопкой «Обновления» на вкладке «Моды».",
                "Turn it on and download mods on the Workshop tab as usual. SteamCMD installs itself with the first download, or install it now with this button. Update these mods with the Updates button on the Mods tab.",
                "开启后，照常在创意工坊页下载模组。首次下载时会自动安装 SteamCMD，也可以用此按钮提前安装。这些模组需要用“模组”页的“更新”按钮来更新。"
            ),
        ),
    }
}

/// The language of the system, if the program speaks it; English for all others.
pub fn system_language() -> Language {
    language_of(&crate::platform::system_locale().unwrap_or_default())
}

/// "ru-RU", "zh_CN.UTF-8" -> the program's language.
fn language_of(locale: &str) -> Language {
    match locale.to_lowercase().split(['-', '_', '.']).next() {
        Some("ru") => Language::Russian,
        Some("zh") => Language::Chinese,
        _ => Language::English,
    }
}

impl App {
    /// From the first window, or from Settings.
    pub fn start_guide(&mut self, ctx: &egui::Context) {
        let mut steps = vec![Place::Lists, Place::SaveOrder];
        if self.tab_visible(AppTab::Workshop) {
            steps.extend([Place::Tab(AppTab::Workshop), Place::Page]);
        }
        steps.push(Place::Tab(AppTab::Settings));
        if self.steam_paths.game_path.is_none() {
            steps.push(Place::GameFolder);
        }
        steps.extend([
            Place::SettingsSection(Section::Tabs),
            Place::TabSwitches,
            Place::Feedback,
            Place::Companion,
            Place::Copies,
            Place::Languages,
            Place::SteamCmdSwitch,
            Place::SteamCmdInstall,
            Place::Translator,
        ]);
        if self.tab_visible(AppTab::Translations) {
            steps.push(Place::MachineTranslation);
        }
        self.guide = Guide::Tour(steps, 0);
        self.enter_step(ctx);
    }

    /// Opens the page of the current step.
    fn enter_step(&mut self, ctx: &egui::Context) {
        let Guide::Tour(steps, at) = &self.guide else { return };
        let place = steps[*at];
        let (tab, section) = page_of(place);
        self.current_tab = tab;
        if let Some(section) = section {
            open_section_named(ctx, section);
        }
        if place == Place::MachineTranslation {
            self.translations.section = crate::app::TranslationsSection::Machine;
        }
        ctx.data_mut(|d| {
            d.insert_temp(wanted_id(), (place, true));
            d.remove::<Rect>(found_id());
        });
        ctx.request_repaint();
    }

    fn go_to_step(&mut self, ctx: &egui::Context, to: usize) {
        let Guide::Tour(steps, at) = &mut self.guide else {
            return;
        };
        if to < steps.len() {
            *at = to;
            self.enter_step(ctx);
        } else {
            self.end_guide(ctx);
        }
    }

    /// Back to the mods, whether the tour was finished or closed.
    fn end_guide(&mut self, ctx: &egui::Context) {
        self.guide = Guide::Off;
        self.current_tab = self.first_tab();
        ctx.data_mut(|d| {
            d.remove::<(Place, bool)>(wanted_id());
            d.remove::<Rect>(found_id());
        });
        self.ask_about_seasons();
    }
}

/// After everything else of the window.
pub fn render(app: &mut App, ctx: &egui::Context) {
    match app.guide.clone() {
        Guide::Off => {}
        Guide::Welcome => welcome(app, ctx),
        Guide::Tour(steps, at) => tour(app, ctx, &steps, at),
    }
}

fn welcome(app: &mut App, ctx: &egui::Context) {
    let mut answer = None;
    let mut lang = app.i18n.language();
    let title = tr!("Добро пожаловать", "Welcome", "欢迎");
    let open = windows::dialog(ctx, "welcome", title, 400.0, |ui, _| {
        // In every language: the one that is set may be the wrong one.
        ui.label("Язык / Language / 语言");
        ui.add_space(4.0);
        segmented(ui, &mut lang, &LANGUAGES);
        ui.add_space(12.0);
        wrapped(
            ui,
            tr!(
                "Показать, что где находится? Это займёт около минуты.",
                "Shall I show you around? It takes about a minute.",
                "要快速了解各项功能吗？大约需要一分钟。"
            ),
            THEME.text_primary,
        );
        ui.add_space(12.0);
        ui.horizontal_wrapped(|ui| {
            if primary_button(ui, tr!("Да, показать", "Yes, show me", "好的")).clicked() {
                answer = Some(true);
            }
            if secondary_button(ui, tr!("Нет", "No", "不用")).clicked() {
                answer = Some(false);
            }
        });
    });
    if lang != app.i18n.language() {
        app.set_language(lang);
    }
    let Some(show) = answer.or((!open).then_some(false)) else {
        return;
    };
    app.ui_prefs.guide_asked = true;
    let _ = app.ui_prefs.save();
    if show {
        app.start_guide(ctx);
    } else {
        app.guide = Guide::Off;
        app.ask_about_seasons();
    }
}

pub const LANGUAGES: [(Language, &str); 3] = [
    (Language::Russian, "Русский"),
    (Language::English, "English"),
    (Language::Chinese, "简体中文"),
];

fn tour(app: &mut App, ctx: &egui::Context, steps: &[Place], at: usize) {
    let place = steps[at];
    // What was asked for is done: the outlined tab or section is open.
    let done = match place {
        Place::Tab(tab) => app.current_tab == tab,
        Place::SettingsSection(section) => shown_section(ctx) == section,
        _ => false,
    };
    if done {
        return app.go_to_step(ctx, at + 1);
    }
    if app.current_tab != page_of(place).0 {
        // Gone elsewhere, by a key or the search: the step takes its page back.
        return app.enter_step(ctx);
    }

    let screen = ctx.content_rect();
    let target = ctx
        .data(|d| d.get_temp::<Rect>(found_id()))
        .filter(|rect| rect.is_positive())
        .map(|rect| rect.expand(4.0).intersect(screen));
    shade(ctx, screen, target, is_open(place));

    let id = Id::unique("guide_words");
    let size = ctx.data(|d| d.get_temp::<Vec2>(id)).unwrap_or(vec2(WIDTH, 180.0));
    let (title, text) = words(place);
    let mut to = None;
    let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    let area = egui::Area::new(id)
        .order(Order::Tooltip)
        .fixed_pos(beside(screen, target, size))
        .constrain(false)
        .show(ctx, |ui| {
            let frame = egui::Frame {
                inner_margin: egui::Margin::same(16),
                stroke: Stroke::new(1.0_f32, THEME.accent_cyan),
                ..raised_frame(8)
            };
            frame.show(ui, |ui| {
                ui.set_width(WIDTH - 34.0);
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(title).color(THEME.text_primary).size(16.0).strong());
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        let count = format!("{} / {}", at + 1, steps.len());
                        ui.label(egui::RichText::new(count).color(THEME.text_muted).size(12.0));
                    });
                });
                wrapped(ui, text, THEME.text_secondary);
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let next = if at + 1 < steps.len() {
                        tr!("Далее", "Next", "下一步")
                    } else {
                        tr!("Готово", "Done", "完成")
                    };
                    if primary_button(ui, next).clicked() {
                        to = Some(at + 1);
                    }
                    if at > 0 && secondary_button(ui, tr!("Назад", "Back", "上一步")).clicked() {
                        to = Some(at - 1);
                    }
                    if at + 1 < steps.len() && secondary_button(ui, tr!("Закрыть", "Close", "关闭")).clicked()
                    {
                        close = true;
                    }
                });
            });
        });
    let now = area.response.rect.size();
    if now != size {
        ctx.data_mut(|d| d.insert_temp(id, now));
        ctx.request_repaint();
    }
    if close {
        app.end_guide(ctx);
    } else if let Some(to) = to {
        app.go_to_step(ctx, to);
    }
}

/// Dims the window around the target and takes its clicks; `open`: the target still gets them.
fn shade(ctx: &egui::Context, screen: Rect, target: Option<Rect>, open: bool) {
    let around = match target {
        Some(t) => vec![
            Rect::from_min_max(screen.min, pos2(screen.right(), t.top())),
            Rect::from_min_max(pos2(screen.left(), t.bottom()), screen.max),
            Rect::from_min_max(pos2(screen.left(), t.top()), pos2(t.left(), t.bottom())),
            Rect::from_min_max(pos2(t.right(), t.top()), pos2(screen.right(), t.bottom())),
        ],
        None => vec![screen],
    };
    let cover = |n: usize, rect: Rect, dim: bool| {
        egui::Area::new(Id::unique(("guide_shade", n)))
            .order(Order::Foreground)
            .fixed_pos(rect.min)
            .constrain(false)
            .show(ctx, |ui| {
                ui.set_clip_rect(screen);
                ui.allocate_rect(rect, Sense::click_and_drag());
                if dim {
                    ui.painter()
                        .rect_filled(rect, 0.0, egui::Color32::from_black_alpha(150));
                }
            });
    };
    for (n, rect) in around.into_iter().enumerate().filter(|(_, rect)| rect.is_positive()) {
        cover(n, rect, true);
    }
    if let Some(target) = target {
        if !open {
            cover(4, target, false);
        }
        let line = egui::LayerId::new(Order::Foreground, Id::unique("guide_outline"));
        ctx.layer_painter(line).rect_stroke(
            target,
            8.0,
            Stroke::new(2.0_f32, THEME.accent_cyan),
            egui::StrokeKind::Inside,
        );
    }
}

/// Where the words stand: on the side of the target that has room for them, or else over its
/// lower part; never past the window.
fn beside(screen: Rect, target: Option<Rect>, size: Vec2) -> egui::Pos2 {
    const GAP: f32 = 12.0;
    let inside = screen.shrink(GAP);
    let fit = |at: egui::Pos2| {
        let most = (inside.max - size).max(inside.min);
        at.clamp(inside.min, most)
    };
    let Some(t) = target else {
        return fit(screen.center() - size / 2.0);
    };
    let sides = [
        pos2(t.right() + GAP, t.top()),
        pos2(t.left() - GAP - size.x, t.top()),
        pos2(t.left(), t.bottom() + GAP),
        pos2(t.left(), t.top() - GAP - size.y),
    ];
    sides
        .into_iter()
        .map(fit)
        .find(|at| !Rect::from_min_size(*at, size).intersects(t))
        .unwrap_or_else(|| fit(pos2(t.center().x - size.x / 2.0, t.bottom() - GAP - size.y)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_screen::Screen;

    #[test]
    fn the_language_of_the_system() {
        for (locale, language) in [
            ("ru-RU", Language::Russian),
            ("zh_CN.UTF-8", Language::Chinese),
            ("zh-Hans-CN", Language::Chinese),
            ("de-DE", Language::English),
            ("C", Language::English),
            ("", Language::English),
        ] {
            assert_eq!(language_of(locale), language, "{locale}");
        }
    }

    #[test]
    fn the_words_stand_beside_the_target_inside_the_window() {
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(640.0, 480.0));
        let size = vec2(WIDTH, 200.0);
        let all = |min: (f32, f32), max: (f32, f32)| Some(Rect::from_min_max(min.into(), max.into()));
        for target in [
            None,
            all((0.0, 400.0), (60.0, 440.0)),
            all((400.0, 100.0), (620.0, 200.0)),
            all((70.0, 100.0), (630.0, 150.0)),
            all((70.0, 100.0), (630.0, 470.0)),
        ] {
            let words = Rect::from_min_size(beside(screen, target, size), size);
            assert!(screen.contains_rect(words), "{target:?}");
            // The last one leaves no room beside it.
            if let Some(target) = target.filter(|t| t.height() < 300.0) {
                assert!(!words.intersects(target), "{target:?}");
            }
        }
    }

    #[test]
    fn the_tour_goes_through_the_program_and_back_to_the_mods() {
        for (width, height, scale) in [(1360.0, 860.0, 1.0), (640.0, 480.0, 1.5)] {
            let mut app = App::default();
            app.rescan_rx = None;
            app.guide = Guide::Off;
            app.ui_prefs.season_asked = true;
            let mut screen = Screen::new(width, height, scale);
            screen.draw(|ui| app.start_guide(ui.ctx()));
            let Guide::Tour(steps, 0) = app.guide.clone() else {
                panic!("not started")
            };
            assert!(steps.contains(&Place::GameFolder), "no game in the tests");
            for (at, place) in steps.iter().enumerate() {
                let mut found = false;
                for _ in 0..4 {
                    screen.draw(|ui| {
                        app.test_window(ui);
                        render(&mut app, ui.ctx());
                        found = ui
                            .ctx()
                            .data(|d| d.get_temp::<Rect>(found_id()))
                            .is_some_and(|r| r.is_positive());
                    });
                }
                assert_eq!(app.guide, Guide::Tour(steps.clone(), at));
                assert!(found, "{place:?} isn't outlined at {width}");
                assert!(screen.shows(&words(*place).0.chars().take(10).collect::<String>()));
                let next = if at + 1 < steps.len() {
                    tr!("Далее", "Next", "下一步")
                } else {
                    tr!("Готово", "Done", "完成")
                };
                let next = screen.last_text(next).center();
                screen.click(next, |ui| {
                    app.test_window(ui);
                    render(&mut app, ui.ctx());
                });
            }
            assert_eq!((app.guide, app.current_tab), (Guide::Off, AppTab::Mods));
        }
    }
}
