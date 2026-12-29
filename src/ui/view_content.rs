//! What the mods' own files tell (`app::content_check`): lines of the dependency alert, notes
//! in a mod's details, the page of mods that cover each other, and what a save would lose.

use eframe::egui::{self, Color32, Ui, Vec2};

use super::components::*;
use super::pack_view::{fold_row, row_end, row_name};
use super::theme::THEME;
use crate::app::content_check::{NeedGroup, OverlapRow, SaveLoss};
use crate::app::App;
use crate::hidden_needs::NeedState;
use crate::i18n::tr;
use crate::models::ModInfo;
use crate::sorter::{ModTier, OrderWhy};

fn line(ui: &mut Ui, text: impl Into<String>, color: Color32) -> egui::Response {
    ui.add(egui::Label::new(egui::RichText::new(text).color(color).size(12.0)).wrap())
}

/// "A, B, C and 5 more".
fn names(list: &[(String, String)], shown: usize) -> String {
    let first: Vec<&str> = list.iter().take(shown).map(|(_, name)| name.as_str()).collect();
    let first = first.join(", ");
    match list.len().saturating_sub(shown) {
        0 => first,
        more => tr!("{} и ещё {}", "{} and {} more", "{} 等另外 {} 个", first, more),
    }
}

fn why_code() -> &'static str {
    tr!(
        "Это видно по самим DLL мода: его код построен на коде другого мода. В About.xml об этом не сказано, поэтому игра промолчит, а мод не заработает.",
        "The mod's own DLLs show it: its code is built on the other mod's. Its About.xml doesn't say so, so the game stays silent and the mod doesn't work.",
        "从模组的 DLL 可以看出：它的代码建立在另一个模组的代码之上。About.xml 没有说明这一点，所以游戏不会提示，而模组无法工作。"
    )
}

/// Mods that can't work without another mod's code, though nobody said so: a line for each
/// library, in the dependency alert.
pub fn need_rows(app: &mut App, ui: &mut Ui) {
    let groups = app.need_groups();
    let mut put_first: Option<&NeedGroup> = None;
    let mut turn_off: Option<&str> = None;
    let mut find: Option<&str> = None;
    let mut hide: Option<&NeedGroup> = None;
    for group in groups.iter().take(5) {
        let who = names(&group.mods, 3);
        let text = match (&group.provider, group.state) {
            (Some((_, provider)), NeedState::Below) => tr!(
                "«{}» стоит ниже модов, чей код на нём построен: {}. Игра не загрузит их DLL",
                "\"{}\" is below the mods whose code is built on it: {}. The game won't load their DLLs",
                "「{}」位于以它的代码为基础的模组之下：{}。游戏不会加载它们的 DLL",
                provider,
                who
            ),
            (Some((_, provider)), _) => tr!(
                "«{}» выключен, а без него не заработают: {}. Авторы этого не указали",
                "\"{}\" is off, and these won't work without it: {}. Their authors don't say so",
                "「{}」已停用，缺少它这些模组无法工作：{}。作者没有说明",
                provider,
                who
            ),
            (None, _) => tr!(
                "Нет библиотеки «{}», без неё не заработают: {}. Её нет ни в одном установленном моде",
                "The library \"{}\" is missing, and these won't work without it: {}. No installed mod has it",
                "缺少库「{}」，没有它这些模组无法工作：{}。已安装的模组中都没有它",
                group.assembly,
                who
            ),
        };
        let everyone: Vec<String> = group.mods.iter().map(|(_, name)| format!("• {name}")).collect();
        let hint = format!("{}.dll\n{}\n\n{}", group.assembly, everyone.join("\n"), why_code());
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
            ui.label(egui::RichText::new(text).color(THEME.text_secondary).size(12.0))
                .on_hover_text(hint);
            let label = match (&group.provider, group.state) {
                (None, _) => None,
                (_, NeedState::Below) => Some(tr!("Поставить выше", "Move it above", "移到其上")),
                _ => Some(tr!("Включить", "Turn on", "启用")),
            };
            if let Some(label) = label {
                if small_button(ui, label, ButtonStyle::Secondary).clicked() {
                    put_first = Some(group);
                }
            } else {
                let label = tr!("Найти в Workshop", "Find on the Workshop", "在创意工坊中查找");
                if small_button(ui, label, ButtonStyle::Secondary).clicked() {
                    find = Some(&group.assembly);
                }
                if let [(id, _)] = group.mods.as_slice() {
                    let label = tr!("Выключить мод", "Turn the mod off", "停用该模组");
                    if small_button(ui, label, ButtonStyle::Secondary).clicked() {
                        turn_off = Some(id);
                    }
                }
            }
            let label = tr!("Больше не показывать", "Don't show again", "不再显示");
            if small_button(ui, label, ButtonStyle::Secondary)
                .on_hover_text(tr!(
                    "Менеджер запомнит это. Вернуть можно в Настройках, «Порядок загрузки».",
                    "The manager remembers it. Take it back in Settings, \"Load order\".",
                    "管理器会记住此选择。可在设置的“加载顺序”中恢复。"
                ))
                .clicked()
            {
                hide = Some(group);
            }
        });
    }
    if let Some(group) = put_first {
        app.put_library_first(group);
    }
    if let Some(group) = hide {
        app.ignore_needs_for_good(group);
    }
    if let Some(id) = turn_off {
        app.deactivate_mod(id);
    }
    if let Some(name) = find {
        app.workshop.search = name.to_string();
        app.current_tab = crate::app::AppTab::Workshop;
        app.search_workshop_tab();
    }
}

/// In a mod's details: its replacement, the code it lacks, why it stands where it does, and
/// what it changes of other mods.
pub fn mod_notes(app: &mut App, ui: &mut Ui, m: &ModInfo) {
    replacement_note(app, ui, m);
    let plain = crate::mod_content::plain_id;
    let id = app
        .active_mods
        .iter()
        .find(|a| plain(a) == plain(&m.package_id))
        .cloned();
    let Some(id) = id else { return };
    for need in app.needs_of(&m.package_id) {
        let from = names(&need.providers, 2);
        let (text, color) = match (need.hard, need.state) {
            (true, NeedState::Nowhere) => (
                tr!(
                    "Не заработает: нужна библиотека «{}», её нет ни в одном установленном моде",
                    "Won't work: it needs the library \"{}\", which no installed mod has",
                    "无法工作：需要库「{}」，已安装的模组中都没有",
                    need.assembly
                ),
                THEME.accent_rose,
            ),
            (true, NeedState::Off) => (
                tr!(
                    "Не заработает без «{}»: мод выключен",
                    "Won't work without \"{}\", which is off",
                    "缺少「{}」无法工作：该模组已停用",
                    from
                ),
                THEME.accent_rose,
            ),
            (true, NeedState::Below) => (
                tr!(
                    "Не заработает: «{}» должен стоять выше",
                    "Won't work: \"{}\" has to be above it",
                    "无法工作：「{}」必须位于其上方",
                    from
                ),
                THEME.accent_rose,
            ),
            (false, _) => (
                tr!(
                    "Умеет работать с «{}» (выключен): часть возможностей может не действовать",
                    "Can work with \"{}\" (off): some of its features may not work",
                    "可与「{}」配合使用（已停用）：部分功能可能无效",
                    from
                ),
                THEME.text_muted,
            ),
        };
        let hint = if need.hard {
            format!("{}.dll\n\n{}", need.assembly, why_code())
        } else {
            let soft = tr!(
                "Код этого мода обращается к коду другого. Часто это только совместимость, без которой мод работает.",
                "This mod's code calls the other's. Often that is only compatibility, and the mod works without it.",
                "此模组的代码会调用另一个模组的代码。通常只是兼容功能，缺少它模组仍可工作。"
            );
            format!("{}.dll\n\n{soft}", need.assembly)
        };
        line(ui, text, color).on_hover_text(hint);
    }
    overlap_notes(app, ui, &m.package_id);
    place_note(app, ui, &id);
}

fn replacement_note(app: &mut App, ui: &mut Ui, m: &ModInfo) {
    let Some(new) = app.content.replacement_for(&m.package_id).cloned() else {
        return;
    };
    let mut replace = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);
        let text = tr!(
            "Этот мод не обновлён для вашей версии игры. Есть замена: «{}», автор {}",
            "This mod isn't updated for your version of the game. There is a replacement: \"{}\" by {}",
            "该模组未针对你的游戏版本更新。有替代模组：「{}」，作者 {}",
            new.new_name,
            new.new_author
        );
        ui.label(egui::RichText::new(text).color(THEME.accent_amber).size(12.0))
            .on_hover_text(tr!(
                "Список замен: мод «Use This Instead» (Mlie и сообщество). Обновляется вместе с проверкой обновлений модов.",
                "The list of replacements is the one of the mod \"Use This Instead\" (Mlie and the community). It is updated with the check of mod updates.",
                "替代列表来自模组“Use This Instead”（Mlie 与社区），随模组更新检查一起更新。"
            ));
        if small_button(ui, "Workshop", ButtonStyle::Secondary).clicked() {
            open_in_workshop_tab(ui.ctx(), &new.new_workshop_id);
        }
        let installed = app.replacement_installed(&new);
        if app.swap_waiting(&m.package_id) {
            line(ui, tr!("Скачивается…", "Downloading…", "正在下载…"), THEME.text_muted);
        } else if new.same_package() {
            let label = tr!("Скачать замену", "Download the replacement", "下载替代模组");
            let hint = tr!(
                "У замены тот же packageId, поэтому вместе они не работают. После загрузки удалите старую копию в карточке дубликатов.",
                "The replacement has the same packageId, so the two don't work together. After the download delete the old copy in the card of duplicates.",
                "替代模组使用相同的 packageId，因此两者不能同时使用。下载后请在重复模组卡片中删除旧副本。"
            );
            replace = !installed && small_button(ui, label, ButtonStyle::Secondary).on_hover_text(hint).clicked();
        } else {
            let label = if installed {
                tr!("Переключить на замену", "Switch to the replacement", "切换到替代模组")
            } else {
                tr!("Скачать и заменить", "Download and replace", "下载并替换")
            };
            let hint = tr!(
                "Новый мод встанет в списке на место старого. Старый выключится, но останется на диске. Для начатой игры сначала сделайте копию сейва.",
                "The new mod takes the old one's place in the list. The old one is turned off but stays on disk. For a game already started, copy the save first.",
                "新模组会占据旧模组在列表中的位置。旧模组会被停用，但仍保留在磁盘上。已开始的游戏请先备份存档。"
            );
            replace = small_button(ui, label, ButtonStyle::Secondary).on_hover_text(hint).clicked();
        }
    });
    if replace {
        app.replace_mod(&m.package_id);
    }
}

/// The tag in both lists of mods.
pub fn replacement_badge(ui: &mut Ui, replacement: Option<&crate::replacements::Replacement>) {
    let Some(new) = replacement else { return };
    if let Some(tag) = tag_if_fits(ui, tr!("есть замена", "replaced", "有替代"), THEME.accent_amber) {
        tag.on_hover_text(tr!(
            "Не обновлён для этой версии игры. Замена: «{}», автор {}. Кнопка в подробностях мода",
            "Not updated for this version of the game. Replacement: \"{}\" by {}. The button is in the mod's details",
            "未针对此游戏版本更新。替代模组：「{}」，作者 {}。按钮在模组详情中",
            new.new_name,
            new.new_author
        ));
    }
}

/// The first lines of what two mods change, for a hint.
fn first_lines(row: &OverlapRow) -> String {
    let mut text = row.lines.iter().take(30).cloned().collect::<Vec<_>>().join("\n");
    if row.lines.len() > 30 {
        text.push_str("\n…");
    }
    text
}

fn overlap_notes(app: &App, ui: &mut Ui, id: &str) {
    let (over, under) = app.overlaps_of(id);
    for (rows, is_over) in [(over, true), (under, false)] {
        for row in rows.iter().filter(|r| !r.intended).take(3) {
            let text = if is_over {
                tr!(
                    "Перекрывает «{}»: {}",
                    "Overrides \"{}\": {}",
                    "覆盖「{}」：{}",
                    row.loser.1,
                    row.lines.len()
                )
            } else {
                tr!(
                    "Перекрыт модом «{}»: {}",
                    "Overridden by \"{}\": {}",
                    "被「{}」覆盖：{}",
                    row.winner.1,
                    row.lines.len()
                )
            };
            line(ui, text, THEME.text_secondary).on_hover_text(first_lines(row));
        }
    }
}

fn tier_name(tier: ModTier) -> &'static str {
    match tier {
        ModTier::Tier0Prepatcher => tr!("до игры", "before the game", "游戏之前"),
        ModTier::Tier1CoreOfficial => tr!("игра и DLC", "the game and DLCs", "游戏本体与 DLC"),
        ModTier::Tier2Frameworks => tr!("библиотеки и фреймворки", "libraries and frameworks", "库与框架"),
        ModTier::Tier3Overhauls => tr!("крупные переработки", "overhauls", "大型改造"),
        ModTier::Tier4FactionsRaces => tr!("фракции и расы", "factions and races", "派系与种族"),
        ModTier::Tier5ContentItems => tr!("предметы и постройки", "items and buildings", "物品与建筑"),
        ModTier::Tier6BiomesAnimals => tr!("биомы и животные", "biomes and animals", "生物群系与动物"),
        ModTier::Tier7UiCamera => tr!("интерфейс", "interface", "界面"),
        ModTier::Tier8QolBehaviors => tr!("удобства и поведение", "comfort and behaviour", "便利与行为"),
        ModTier::Tier9Patches => tr!("патчи", "patches", "补丁"),
        ModTier::Tier10Translations => tr!("переводы", "translations", "翻译"),
        ModTier::Tier11Optimizers => tr!("в самом конце", "at the very end", "最后"),
    }
}

/// "Below X: its About.xml asks for it".
fn reason_text(other: &str, below: bool, why: OrderWhy) -> String {
    let side = if below {
        tr!("Ниже «{}»", "Below \"{}\"", "在「{}」之下", other)
    } else {
        tr!("Выше «{}»", "Above \"{}\"", "在「{}」之上", other)
    };
    // Whose About.xml: the lower mod's for `LowerAsks`, and this mod is the lower one if `below`.
    let own = tr!(
        "так просит его About.xml",
        "its About.xml asks for it",
        "其 About.xml 的要求"
    );
    let others = tr!(
        "так просит About.xml того мода",
        "that mod's About.xml asks for it",
        "那个模组的 About.xml 的要求"
    );
    let why = match (why, below) {
        (OrderWhy::LowerAsks, true) | (OrderWhy::UpperAsks, false) => own,
        (OrderWhy::LowerAsks, false) | (OrderWhy::UpperAsks, true) => others,
        (OrderWhy::Needs, true) => tr!("он ему нужен", "it needs that mod", "需要那个模组"),
        (OrderWhy::Needs, false) => tr!("нужен тому моду", "that mod needs it", "那个模组需要它"),
        (OrderWhy::Code, true) => tr!(
            "построен на его коде",
            "it is built on that mod's code",
            "基于那个模组的代码"
        ),
        (OrderWhy::Code, false) => tr!(
            "тот построен на его коде",
            "that mod is built on its code",
            "那个模组基于它的代码"
        ),
        (OrderWhy::Own, _) => tr!("ваше правило", "your own rule", "你自己的规则"),
        (OrderWhy::Translation, true) => tr!("это его перевод", "it is that mod's translation", "它是那个模组的翻译"),
        (OrderWhy::Translation, false) => tr!("тот — его перевод", "that is its translation", "那是它的翻译"),
        (OrderWhy::Community, _) => tr!("правило сообщества", "a community rule", "社区规则"),
        (OrderWhy::Official | OrderWhy::Framework, _) => tr!("общее правило", "a general rule", "通用规则"),
    };
    format!("{side}: {why}")
}

/// The rules that give the mod its place, the nearest mods first.
fn place_note(app: &mut App, ui: &mut Ui, id: &str) {
    const SHOWN: usize = 6;
    let title = tr!("Почему мод стоит здесь", "Why the mod is here", "模组为何在此位置");
    fold(ui, "why_this_place", title, false, |ui| {
        // Worked out only while the list is open.
        let reasons = app.place_reasons(id);
        let place = |id: &str| app.active_mods.iter().position(|a| a.eq_ignore_ascii_case(id));
        let here = place(id);
        let below: Vec<_> = reasons.below.iter().rev().collect();
        let above: Vec<_> = reasons.above.iter().collect();
        for (rules, is_below) in [(below, true), (above, false)] {
            let text = |(other, why): &&(String, OrderWhy)| reason_text(&app.mod_display_name(other), is_below, *why);
            for rule in rules.iter().take(SHOWN) {
                let broken = if is_below {
                    place(&rule.0) > here
                } else {
                    place(&rule.0) < here
                };
                if broken {
                    let now = tr!("сейчас не так", "not so now", "目前并非如此");
                    line(ui, format!("{} ({now})", text(rule)), THEME.accent_amber);
                } else {
                    line(ui, text(rule), THEME.text_secondary);
                }
            }
            if rules.len() > SHOWN {
                let rest: Vec<String> = rules[SHOWN..].iter().take(40).map(text).collect();
                let more = tr!("и ещё {}", "and {} more", "以及另外 {} 个", rules.len() - SHOWN);
                line(ui, more, THEME.text_muted).on_hover_text(rest.join("\n"));
            }
        }
        if let Some(tier) = reasons.tier {
            let text = tr!(
                "Остальное решает группа: {}. Внутри группы сохраняется ваш порядок",
                "The group decides the rest: {}. Within a group your own order stays",
                "其余由分组决定：{}。组内保持你自己的顺序",
                tier_name(tier)
            );
            line(ui, text, THEME.text_muted);
        }
    });
}

/// The page "Overrides" of the Log Analyzer: which active mods change the same things.
pub fn overlaps_page(app: &App, ui: &mut Ui) {
    let page = &app.content;
    full_card(ui, |ui| {
        hint(
            ui,
            tr!(
                "Если два мода по-разному задают одно и то же (предмет, рецепт, значение), игра берёт то, что ниже в списке. Здесь показано, кто кого перекрывает в текущем списке. Это видно по файлам модов, запускать игру не нужно. То, что моды меняют кодом, сюда не входит.",
                "When two mods define the same thing (an item, a recipe, a value) differently, the game takes the one lower in the list. Here is who overrides whom in the current list. It is read from the mods' files, without starting the game. What mods change by code isn't included.",
                "当两个模组对同一内容（物品、配方、数值）有不同定义时，游戏采用列表中靠下的那个。这里显示当前列表中谁覆盖了谁。数据来自模组文件，无需启动游戏。不包括模组通过代码所做的修改。"
            ),
        );
        ui.add_space(6.0);
        if !page.checked_once() {
            ui.horizontal(|ui| {
                ui.spinner();
                hint(
                    ui,
                    tr!(
                        "Читаю файлы модов. В первый раз это может занять минуту",
                        "Reading the mods' files. The first time may take a minute",
                        "正在读取模组文件。首次可能需要一分钟"
                    ),
                );
            });
            return;
        }
        let (intended, others): (Vec<&OverlapRow>, Vec<&OverlapRow>) = page.overlaps.iter().partition(|o| o.intended);
        if others.is_empty() {
            let none = tr!(
                "Моды не перекрывают друг друга",
                "No mod overrides another",
                "没有模组互相覆盖"
            );
            wrapped(ui, none, THEME.accent_emerald);
        }
        ui.spacing_mut().item_spacing.y = 2.0;
        for row in &others {
            overlap_row(ui, row);
        }
        if intended.is_empty() {
            return;
        }
        ui.add_space(8.0);
        let title = tr!(
            "Сделано нарочно: {}",
            "Made on purpose: {}",
            "有意为之：{}",
            intended.len()
        );
        fold(ui, "overlaps_intended", &title, false, |ui| {
            hint(
                ui,
                tr!(
                    "Один из модов сам называет другой в About.xml: скорее всего, он и создан, чтобы его менять.",
                    "One of the mods names the other in its About.xml: most likely it is made to change it.",
                    "其中一个模组在 About.xml 中提到了另一个：很可能就是为修改它而制作的。"
                ),
            );
            for row in &intended {
                overlap_row(ui, row);
            }
        });
    });
}

fn overlap_row(ui: &mut Ui, row: &OverlapRow) {
    let title = tr!(
        "«{}» перекрывает «{}»",
        "\"{}\" overrides \"{}\"",
        "「{}」覆盖「{}」",
        row.winner.1,
        row.loser.1
    );
    let count = row.lines.len().to_string();
    fold_row(
        ui,
        (&row.winner.0, &row.loser.0),
        |ui| row_end(ui, &count, THEME.text_muted),
        |ui| row_name(ui, &title, THEME.text_primary),
        |ui| {
            if row.outdated {
                hint(
                    ui,
                    tr!(
                        "Это перевод для другой версии игры, и он возвращает старые объекты поверх новых. Скорее всего, его стоит выключить или обновить.",
                        "This is a translation for another version of the game, and it puts old objects back over the new ones. Most likely it should be turned off or updated.",
                        "这是适用于其他游戏版本的翻译，它会用旧对象覆盖新对象。很可能应将其关闭或更新。"
                    ),
                );
            }
            lines(ui, row.lines.iter().map(String::as_str));
        },
    );
}

/// What an open row has to tell, at most a hundred lines of it.
pub(super) fn lines<'a>(ui: &mut Ui, all: impl ExactSizeIterator<Item = &'a str>) {
    let more = all.len().saturating_sub(100);
    for text in all.take(100) {
        hint(ui, text);
    }
    if more > 0 {
        hint(ui, &tr!("и ещё {}", "and {} more", "以及另外 {} 个", more));
    }
}

/// In the question about mods of the newest save that were just turned off.
pub fn save_loss(ui: &mut Ui, loss: &SaveLoss) {
    const SHOWN: usize = 10;
    ui.add_space(8.0);
    let title = tr!("Что пропадёт из сейва", "What the save would lose", "存档会失去什么");
    ui.label(egui::RichText::new(title).strong().color(THEME.accent_amber));
    let rows = match &loss.rows {
        None => {
            ui.horizontal(|ui| {
                ui.spinner();
                line(ui, tr!("Считаю…", "Counting…", "正在统计…"), THEME.text_muted);
            });
            return;
        }
        Some(Err(e)) => {
            line(
                ui,
                tr!("Не удалось посчитать: {}", "Could not count: {}", "无法统计：{}", e),
                THEME.text_muted,
            );
            return;
        }
        Some(Ok(rows)) => rows,
    };
    let used: Vec<_> = rows.iter().filter(|(_, u)| !u.is_empty()).collect();
    for (name, u) in used.iter().take(SHOWN) {
        let parts = [
            (u.pawns, tr!("существа", "creatures", "生物")),
            (
                u.things,
                tr!("предметы и постройки", "items and buildings", "物品与建筑"),
            ),
            (
                u.other,
                tr!(
                    "гены, болезни, навыки и прочее",
                    "genes, illnesses, abilities and more",
                    "基因、疾病、能力等"
                ),
            ),
        ];
        let parts = parts.iter().filter(|(n, _)| *n > 0);
        let parts: Vec<String> = parts.map(|(n, what)| format!("{what}: {n}")).collect();
        line(ui, format!("• {name}: {}", parts.join(", ")), THEME.text_primary);
    }
    if used.len() > SHOWN {
        let more = tr!("и ещё {}", "and {} more", "以及另外 {} 个", used.len() - SHOWN);
        line(ui, more, THEME.text_muted);
    }
    if used.is_empty() {
        line(
            ui,
            tr!(
                "Предметов, существ и прочего из этих модов в сейве не нашлось.",
                "No items, creatures or anything else of these mods were found in the save.",
                "存档中没有找到这些模组的物品、生物或其他内容。"
            ),
            THEME.accent_emerald,
        );
    }
}
