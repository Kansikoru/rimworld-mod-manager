# Что за что отвечает

[English](ARCHITECTURE.md) · **Русский**

RimWorld Mod Manager: программа на Rust (окно на egui/eframe), которая управляет модами RimWorld 1.6 и 1.7. Здесь описано, где что лежит и что делает каждый файл.

- [Как всё устроено в целом](#как-всё-устроено-в-целом)
- [Где искать, если нужно поменять…](#где-искать-если-нужно-поменять)
- [Запуск и ядро](#запуск-и-ядро)
- [Моды на диске](#моды-на-диске)
- [Порядок загрузки и зависимости](#порядок-загрузки-и-зависимости)
- [Steam и Workshop](#steam-и-workshop)
- [Сборки, сохранения, версии модов](#сборки-сохранения-версии-модов)
- [Диагностика](#диагностика)
- [Текстуры](#текстуры)
- [Настройки и мелочи](#настройки-и-мелочи)
- [Экраны](#экраны)
- [Операционные системы](#операционные-системы)
- [Мод-компаньон](#мод-компаньон)
- [Файлы программы на диске](#файлы-программы-на-диске)
- [Остальные папки проекта](#остальные-папки-проекта)
- [Сборка, проверки, релиз](#сборка-проверки-релиз)
- [Правила, которые легко нарушить](#правила-которые-легко-нарушить)

## Как всё устроено в целом

```
 экраны               src/ui/view_*.rs      рисуют вкладки и окна, сами ничего не решают
    │ вызывают
 приложение           src/app.rs, src/app/  состояние программы и действия пользователя
    │ запускает в фоне
 логика               src/*.rs              сканирование, сортировка, Steam, анализ логов…
    │ спрашивает
 операционная система src/platform/         пути, имена файлов, запущена ли игра
```

- **Всё состояние** хранится в одной структуре `App` (`src/app.rs`). У больших областей своя часть состояния и свой файл в `src/app/`.
- **Долгая работа** идёт в фоновых потоках: `App::spawn_task` запускает, `App::poll_background_tasks` каждый кадр забирает результат. Окно при этом не зависает.
- **Со Steam** программа разговаривает через отдельный невидимый процесс: тот же exe, запущенный с `--steam-helper`. Почему, см. [Steam и Workshop](#steam-и-workshop).
- **Остальные окна** рисует `ui::windows`: `dialog` — вопрос или список, `ask` — вопрос с полем, `pane` — открепленная часть программы. Это окна системы; внутри программы они остаются только в тестах и в игровом режиме Steam Deck.
- **Тексты** на трёх языках: русский, английский, китайский.

## Где искать, если нужно поменять…

| Что | Где |
|---|---|
| Автосортировку | [sorter.rs](src/sorter.rs) |
| Встроенные правила порядка | [default_community_rules.json](data/default_community_rules.json) |
| Категории модов (Перевод, Патч, Фреймворк…) | [categories.rs](src/categories.rs), для переводов ещё [matcher.rs](src/matcher.rs) |
| Скачивание и отписку через Steam | [steam_queue.rs](src/steam_queue.rs), [steam.rs](src/steam.rs), [steam/helper.rs](src/steam/helper.rs) |
| Скачивание через SteamCMD | [steamcmd.rs](src/steamcmd.rs) |
| Удаление модов | [cleaner.rs](src/cleaner.rs), запуск из `App::confirm_pending_delete` |
| Удаление сборки вместе с модами | [app/pack_delete.rs](src/app/pack_delete.rs) |
| Обновление счётчиков само по себе | [mod_watch.rs](src/mod_watch.rs) |
| «Обновились с последнего сейва» | [mod_updates.rs](src/mod_updates.rs), [app/updated_mods.rs](src/app/updated_mods.rs), [ui/view_updated.rs](src/ui/view_updated.rs) |
| Вкладку Workshop и «Скачанные» | [workshop_browse.rs](src/workshop_browse.rs), [app/workshop_tab.rs](src/app/workshop_tab.rs), [ui/view_workshop.rs](src/ui/view_workshop.rs) |
| Поиск переводов | [matcher.rs](src/matcher.rs), [app/translations_tab.rs](src/app/translations_tab.rs) |
| Машинный перевод модов | [translator.rs](src/translator.rs), [translator/](src/translator), [app/machine_translation.rs](src/app/machine_translation.rs) |
| Разбор логов и вылетов | [analyzer.rs](src/analyzer.rs) |
| Тексты и переводы интерфейса | [i18n.rs](src/i18n.rs) и макрос `tr!` прямо в коде |
| Цвета и темы | [ui/theme.rs](src/ui/theme.rs) |
| Сезонное оформление (снег, листья, гирлянда) | [ui/seasons.rs](src/ui/seasons.rs) |
| Кнопки, метки, карточки | [ui/components.rs](src/ui/components.rs) |
| Окна с вопросами и списками | [ui/windows.rs](src/ui/windows.rs) |
| Пути и особенности Windows, Linux, macOS | [platform/](src/platform) |
| Номер версии | [Cargo.toml](Cargo.toml) |

## Запуск и ядро

| Файл | За что отвечает |
|---|---|
| [main.rs](src/main.rs) | Точка входа. Пишет падения в `crash_log.txt`, с `--steam-helper` становится помощником Steam, иначе открывает окно. В режиме снимков окно за экраном |
| [lib.rs](src/lib.rs) | Список всех модулей |
| [app.rs](src/app.rs) | Структура `App`, сканирование, удаление, запуск игры, боковая панель и окна подтверждения |
| [models.rs](src/models.rs) | Общие типы: `ModInfo` (один мод), языки переводов, признаки перевода в названии, защищённые моды |
| [i18n.rs](src/i18n.rs) | Тексты интерфейса на трёх языках, макрос `tr!` |
| [fs_util.rs](src/fs_util.rs) | Безопасная запись файла (через временный), копирование папок, удаление ссылок |

Области приложения, `src/app/`:

| Файл | За что отвечает |
|---|---|
| [mods.rs](src/app/mods.rs) | Видимые строки обоих списков модов, массовые команды, сохранение порядка, отмена и повтор |
| [workshop_tab.rs](src/app/workshop_tab.rs) | Вкладка Workshop: поиск, коллекции, «Скачанные», картинки, кнопки «Скачать» |
| [modpacks_tab.rs](src/app/modpacks_tab.rs) | Сборки: создать, включить, переименовать, сравнить, объединить, импорт и экспорт |
| [pack_delete.rs](src/app/pack_delete.rs) | «Удалить вместе с модами»: что удалится, что останется и кто это держит |
| [saves_tab.rs](src/app/saves_tab.rs) | Сохранения: моды из сохранения, сравнение, переименование, удаление |
| [translations_tab.rs](src/app/translations_tab.rs) | Каким модам нужен перевод, поиск для одного мода и для всей сборки, галочки, подписка |
| [machine_translation.rs](src/app/machine_translation.rs) | Машинный перевод: скачивание языков, отмеченные моды, ход работы |
| [optimizer_tab.rs](src/app/optimizer_tab.rs) | Запуск и откат оптимизации текстур, проверка видеопамяти перед игрой |
| [analyzer_tab.rs](src/app/analyzer_tab.rs) | Анализ лога, компаньон, последний рабочий порядок |
| [backups_tab.rs](src/app/backups_tab.rs) | Копии порядка модов, сейвов и настроек: список и восстановление |
| [updated_mods.rs](src/app/updated_mods.rs) | Какие моды Steam обновил после последнего сейва, возврат прошлой версии |
| [program_update.rs](src/app/program_update.rs) | Кнопка «Обновить»: скачивание, перезапуск, когда ничего не мешает, возврат прошлой версии программы |
| [report.rs](src/app/report.rs) | Что входит в отчёт об ошибке |
| [collection_export.rs](src/app/collection_export.rs) | Сборка в коллекцию Steam: чего в ней не хватает, что лишнее, заполнение |
| [content_check.rs](src/app/content_check.rs) | Проверка списка по файлам модов: недостающий чужой код, перекрытия, потери сейва, причины места, замены |
| [copies.rs](src/app/copies.rs) | Несколько копий одного мода: у каждой своя строка |
| [smart_colony_tab.rs](src/app/smart_colony_tab.rs) | Smart Colony QoL: загрузка из Workshop, отключение модов, которые он заменяет |
| [bisect_tab.rs](src/app/bisect_tab.rs) | Поиск сломанного мода по шагам |
| [steamcmd_tab.rs](src/app/steamcmd_tab.rs) | Установка SteamCMD и загрузки через него |
| [tab_windows.rs](src/app/tab_windows.rs) | Вкладки, вынесенные из программы в отдельные окна |
| [picture.rs](src/app/picture.rs) | Большая картинка открытого: карта сохранения, превью мода |

## Моды на диске

| Файл | За что отвечает |
|---|---|
| [scanner.rs](src/scanner.rs) | Читает папки модов и `About.xml`, определяет содержимое и языки, копии одного мода перечисляет так же, как игра |
| [mod_watch.rs](src/mod_watch.rs) | Следит за папками модов и за записью Steam об их версиях: взгляд раз в 2 секунды двигает счётчики, полное сканирование само запускается изредка |
| [categories.rs](src/categories.rs) | Категория мода по тому, что у него внутри. Ручные категории пользователя важнее |
| [matcher.rs](src/matcher.rs) | Что является переводом и чей он, подбор переводов по названию |
| [game_install.rs](src/game_install.rs) | Какая игра установлена (1.6 Unity или 1.7 Waylith), где её файлы, запущена ли, очистка кэша |
| [cleaner.rs](src/cleaner.rs) | Отписка и перемещение папок в Корзину. Core и DLC не удаляет никогда |
| [freeze.rs](src/freeze.rs) | «Заморозка»: оставить текущую версию мода |
| [mod_colors.rs](src/mod_colors.rs) | Цветные метки модов |
| [mod_notes.rs](src/mod_notes.rs) | Заметки игрока о модах и его названия цветов |
| [relations.rs](src/relations.rs) | Связанные моды: подсветка и то, какие переводы включаются и выключаются вместе с модом |
| [icon_cache.rs](src/icon_cache.rs) | Кэш картинок модов |
| [mod_content.rs](src/mod_content.rs) | Что игра загрузит из каждого мода при этом списке: DLL, предметы (Defs), заменяющие патчи. Прочитанное хранится в кэше |
| [dotnet.rs](src/dotnet.rs) | Чтение DLL без .NET: имя сборки, какие сборки ей нужны, какие в ней классы |
| [replacements.rs](src/replacements.rs) | Кто продолжает заброшенный мод: список мода «Use This Instead» (Mlie, лицензия MIT) |

## Порядок загрузки и зависимости

| Файл | За что отвечает |
|---|---|
| [sorter.rs](src/sorter.rs) | Автосортировка |
| [dependencies.rs](src/dependencies.rs) | Проверка зависимостей: нет, выключена, стоит не там, несовместима, моды нужны друг другу |
| [community_rules.rs](src/community_rules.rs) | Правила порядка: встроенные и база RimSort |
| [user_order.rs](src/user_order.rs) | Правила пользователя: «Запомнить место в порядке» |
| [dependency_ignore.rs](src/dependency_ignore.rs) | Пары модов, чей порядок пользователь скрыл кнопкой «Больше не показывать» |
| [hidden_needs.rs](src/hidden_needs.rs) | Моды, чей код построен на чужом, а в `About.xml` об этом ни слова |
| [overrides.rs](src/overrides.rs) | Какие моды меняют одно и то же и чьё слово последнее |
| [version_check.rs](src/version_check.rs) | Подходит ли мод к версии игры |
| [mods_config.rs](src/mods_config.rs) | Чтение и запись `ModsConfig.xml`, резервные копии. Файл, который не читается, не считается пустым списком, а список без Core не записывается |

**Как работает сортировка.** Моды связываются правилами «этот раньше того». Правила добавляются от сильных к слабым, и правило, которое замкнуло бы круг, не добавляется:

1. `About.xml` модов: сначала force-правила, потом `loadAfter`/`loadBefore`, потом зависимости. Это же проверяет сама игра. За ними порядок по коду: DLL, на которой построен мод, загружается раньше него (`hidden_needs.rs`).
2. Core и DLC в своём порядке. Выше них встают моды, которые сами об этом просят (Loading Progress, Faster Game Loading), ниже все остальные.
3. Правила пользователя.
4. Переводы после своего мода.
5. Правила сообщества.
6. HugsLib и VEF повыше.

Среди модов, которым порядок безразличен, решает группа (фреймворки, расы, предметы, патчи…), внутри группы остаётся порядок пользователя. У каждого правила в графе записана причина (`OrderWhy`): по ней `explain_place` объясняет, почему мод стоит на своём месте.

## Steam и Workshop

| Файл | За что отвечает |
|---|---|
| [steam.rs](src/steam.rs) | Где Steam и игра, вызовы Steam API: подписка, отписка, запросы к Workshop. Запуск игры |
| [steam/helper.rs](src/steam/helper.rs) | Отдельный короткий процесс для Steam API и общение с ним (ответы идут через временный файл, stdout занят выводом самой библиотеки) |
| [steamcmd/unpack.rs](src/steamcmd/unpack.rs) | Безопасная распаковка установщика SteamCMD |
| [vdf.rs](src/vdf.rs) | Разбор файлов Steam `.vdf` и `.acf` |
| [steam_queue.rs](src/steam_queue.rs) | Фоновый «сторож»: доводит загрузки и удаления до конца |
| [steam_web.rs](src/steam_web.rs) | Общий HTTP-клиент и адреса сайта Steam |
| [workshop_browse.rs](src/workshop_browse.rs) | Каталог Workshop: страницы, коллекции, описания, картинки, список «Скачанных» |
| [workshop_search.rs](src/workshop_search.rs) | Поиск в Workshop по названию |
| [workshop_db.rs](src/workshop_db.rs) | База «packageId ↔ номер в Workshop» |
| [name_search.rs](src/name_search.rs) | Поиск недостающих модов по названию |
| [mod_updates.rs](src/mod_updates.rs) | Какие моды устарели, какие Steam уже обновил, загрузка состава коллекций |
| [changelog.rs](src/changelog.rs) | Список изменений мода со страницы Workshop |
| [steamcmd.rs](src/steamcmd.rs) | Загрузка модов без клиента Steam |

**Почему нужен отдельный процесс.** Steam считает запущенной игрой тот процесс, который включил Steam API, и до его завершения не удаляет файлы модов. Поэтому менеджер сам Steam API не включает: это делает помощник, который выполняет одну задачу и выходит.

**Что делает сторож** (`steam_queue.rs`):
- отправляет запросы пачками по 50 и ждёт ответ на каждый: около сотни запросов подряд Steam принимает, остальные молча теряет;
- хранит очередь в `steam_queue.json` и продолжает после перезапуска менеджера;
- сначала удаления, потом загрузки; пока запущена игра, ждёт;
- если Steam занят делом, не вмешивается;
- побеждает последнее действие пользователя: от чего отписался, заново не скачает; что попросил снова, не удалит.

## Сборки, сохранения, версии модов

| Файл | За что отвечает |
|---|---|
| [modlists.rs](src/modlists.rs) | Сборки: файлы `.rml` самой игры, чтение, запись, сравнение, архивы |
| [modlist_settings.rs](src/modlist_settings.rs) | Настройки модов, сохранённые вместе со сборкой |
| [modlist_images.rs](src/modlist_images.rs) | Картинки сборок |
| [modlist_tags.rs](src/modlist_tags.rs) | Метки сборок |
| [saves.rs](src/saves.rs) | Список модов из сохранения, резервные копии сохранений. Читает сейвы, сжатые модами (gzip, zstd), папки, снимки карты и заметки мода RimSaves |
| [save_content.rs](src/save_content.rs) | Что из модов есть в сохранении: существа, предметы, прочее |
| [mod_versions.rs](src/mod_versions.rs) | Какие версии мода стояли раньше (по журналу и записи Steam) и возврат одной из них. Скачивает её [steamcmd.rs](src/steamcmd.rs) по номеру |
| [last_good.rs](src/last_good.rs) | Последний рабочий набор модов: что изменилось с тех пор |

## Диагностика

| Файл | За что отвечает |
|---|---|
| [analyzer.rs](src/analyzer.rs) | Разбор `Player.log`: ошибки, виновные моды, причина вылета, отчёты |
| [bisect.rs](src/bisect.rs) | Поиск сломанного мода делением пополам |
| [load_time.rs](src/load_time.rs) | Сколько грузится игра, история запусков |
| [load_profile.rs](src/load_profile.rs) | Время загрузки по модам |
| [tick_profile.rs](src/tick_profile.rs) | Нагрузка модов во время игры |
| [companion.rs](src/companion.rs) | Установка и обновление мода-компаньона |
| [companion_report.rs](src/companion_report.rs) | Чтение отчёта компаньона |

## Текстуры

| Файл | За что отвечает |
|---|---|
| [mod_install.rs](src/mod_install.rs) | Мод, перетащенный в окно папкой, .zip или .7z: проверка, мод ли это, и копия в Mods |
| [optimizer.rs](src/optimizer.rs) | Сжатие текстур в DDS, откат, расчёт видеопамяти, исправление перевёрнутых текстур |
| [load_folders.rs](src/optimizer/load_folders.rs) | Папки и текстуры, которые загружает установленная версия RimWorld, с учётом `LoadFolders.xml` |

## Настройки и мелочи

| Файл | За что отвечает |
|---|---|
| [settings.rs](src/settings.rs) | Настройки программы: пути, язык, параметры запуска, SteamCMD |
| [ui_prefs.rs](src/ui_prefs.rs) | Внешний вид: тема, акцент, цвета иконки, шрифт, размер текста, видимые вкладки, где карточка мода |
| [settings_backup.rs](src/settings_backup.rs) | Перенос настроек одним файлом |
| [fonts.rs](src/fonts.rs) | Загрузка шрифтов |
| [update_check.rs](src/update_check.rs) | Проверка новой версии на GitHub при запуске (не чаще раза в час) и по кнопке. Только спрашивает |
| [self_update.rs](src/self_update.rs) | Обновление самой программы: скачать из релиза, сверить SHA-256, занять место работающего файла, перезапуститься. Прошлая версия хранится для возврата |
| [bug_report.rs](src/bug_report.rs) | Отчёт об ошибке одним zip: версии, список модов, их `About.xml`, журналы. Имя пользователя и Steam ID убираются |

## Экраны

Всё в `src/ui/`. Экраны только рисуют и вызывают методы `App`.

| Файл | Что показывает |
|---|---|
| [view_mods.rs](src/ui/view_mods.rs) | Моды: списки доступных и активных |
| [guide.rs](src/ui/guide.rs) | Первый запуск: язык и гайд с обводкой мест окна |
| [mod_card.rs](src/ui/mod_card.rs) | Карточка выбранного мода: под списком активных, справа или в отдельном окне с картинкой мода |
| [view_workshop.rs](src/ui/view_workshop.rs) | Workshop: моды, коллекции, скачанные |
| [view_sets.rs](src/ui/view_sets.rs) | Сборки |
| [view_saves.rs](src/ui/view_saves.rs) | Сохранения |
| [pack_view.rs](src/ui/pack_view.rs) | Общее у «Сборок» и «Сохранений»: список слева, моды открытой сборки или сейва, карточка с недостающими |
| [view_translations.rs](src/ui/view_translations.rs) | Переводы |
| [view_machine_translation.rs](src/ui/view_machine_translation.rs) | Машинный перевод и его карточка в Настройках |
| [view_optimizer.rs](src/ui/view_optimizer.rs) | Оптимизация |
| [view_analyzer.rs](src/ui/view_analyzer.rs) | Анализатор логов и все его разделы |
| [view_backups.rs](src/ui/view_backups.rs) | Настройки → Бэкапы |
| [view_settings.rs](src/ui/view_settings.rs) | Настройки |
| [view_bisect.rs](src/ui/view_bisect.rs) | Окно «Поиск сломанного мода» |
| [view_name_search.rs](src/ui/view_name_search.rs) | Окно «Найти моды по названию» |
| [view_changelog.rs](src/ui/view_changelog.rs) | Окно «Что изменилось» |
| [view_updated.rs](src/ui/view_updated.rs) | Строка на вкладке «Моды» и окно «Обновились с последнего сейва» |
| [view_program_update.rs](src/ui/view_program_update.rs) | Окно новой версии программы |
| [view_report.rs](src/ui/view_report.rs) | Окно «Сообщить об ошибке» |
| [view_collection_export.rs](src/ui/view_collection_export.rs) | Окно «В коллекцию Steam» |
| [view_content.rs](src/ui/view_content.rs) | Всё, что показывает `content_check`: строки в предупреждении о зависимостях, заметки в карточке мода, раздел анализатора «Что чем перекрыто», потери сейва |
| [view_steamcmd.rs](src/ui/view_steamcmd.rs) | Окно SteamCMD |
| [view_search.rs](src/ui/view_search.rs) | Общий поиск (Ctrl+K) |
| [components.rs](src/ui/components.rs) | Общие элементы: кнопки, метки, карточки, строки настроек, пункты меню |
| [windows.rs](src/ui/windows.rs) | Все окна, кроме самой программы: вопросы, списки, открепленные вкладки. Это настоящие окна системы, их размер, место и заголовки |
| [theme.rs](src/ui/theme.rs) | Темы и цвета |
| [app_icon.rs](src/ui/app_icon.rs) | Иконка окна и панели задач и логотип в боковой панели: в цветах темы, обычных или своих |
| [color_picker.rs](src/ui/color_picker.rs) | Выбор любого цвета RGB |
| [seasons.rs](src/ui/seasons.rs) | Сезонное оформление по дате: снег и гирлянда, лепестки, светлячки, листья. Снег на неоткрытых вкладках, сценка в пустой колонке Workshop |
| [icons.rs](src/ui/icons.rs) | Значки |

## Операционные системы

| Файл | За что отвечает |
|---|---|
| [platform/mod.rs](src/platform/mod.rs) | Список того, что у каждой системы своё |
| [platform/windows.rs](src/platform/windows.rs) | Windows: реестр, AppData, `tasklist` |
| [platform/linux.rs](src/platform/linux.rs) | Linux: папки Steam, XDG, `/proc`. Проверено только в WSL |
| [platform/macos.rs](src/platform/macos.rs) | macOS: экспериментально, на настоящем Mac не проверялось |
| [platform/parse.rs](src/platform/parse.rs) | Разбор текстов и имён для всех систем: без вызовов системы, поэтому одинаков и проверяется везде |

Остальной код не должен знать про конкретную систему: всё спрашивается здесь.

## Мод-компаньон

Маленький мод для игры (C#), папка `companion/`. Менеджер хранит его внутри себя и ставит по кнопке. Игру не меняет, только читает.

| Файл | За что отвечает |
|---|---|
| [LoadTimeReporter.cs](companion/Source/LoadTimeReporter.cs) | Пишет в лог точное время загрузки |
| [CompanionReport.cs](companion/Source/CompanionReport.cs) | Отчёт: что моды заменили друг у друга, какие методы патчат несколько модов |
| [TextureMemory.cs](companion/Source/TextureMemory.cs) | Видеопамять текстур по модам (только 1.6) |
| [TickProfiler.cs](companion/Source/TickProfiler.cs) | Замер нагрузки модов в игре по запросу менеджера |
| [JsonWriter.cs](companion/Source/JsonWriter.cs) | Запись JSON |
| [AtomicFile.cs](companion/Source/AtomicFile.cs) | Запись файла для менеджера за один раз: никогда не половина файла |
| [Exchange.cs](companion/Source/Exchange.cs) | Папка обмена файлами с менеджером: внутри папки данных игры, на любой системе |
| [build.ps1](companion/build.ps1) | Сборка dll для 1.6 и 1.7. Готовые dll лежат в репозитории |

## Файлы программы на диске

В Windows всё в `%LOCALAPPDATA%\RimWorldModManager`, в Linux в `~/.local/share/RimWorldModManager`, в macOS в `~/Library/Application Support/RimWorldModManager`.

| Файл или папка | Что внутри |
|---|---|
| `settings.json`, `ui_prefs.json` | Настройки и внешний вид |
| `steam_queue.json` | Что ещё скачать и удалить. Есть, только пока есть работа |
| `downloaded_collections.json` | Раздел «Скачанные» |
| `category_overrides.json`, `mod_colors.json` | Категории и цвета, выбранные вручную |
| `mod_notes.json` | Заметки о модах и названия цветов |
| `user_order_rules.json` | Свои правила порядка |
| `ignored_order_warnings.json` | Пары модов, о порядке которых не предупреждать |
| `community_rules.json` | Скачанные правила сообщества |
| `optimizer_ignore.txt` | Что пользователь попросил не трогать |
| `modlist_tags.json`, `modlist_images\`, `modlist_settings\` | Метки, картинки и настройки сборок |
| `mod_settings_backup\` | Настройки модов до замены настройками сборки |
| `backups\` | Копии `ModsConfig.xml` |
| `mod_versions.json` | Номера версий, которые стояли у модов |
| `texture_backup\`, `dds_manifest.tsv` | Для отката оптимизации текстур |
| `last_good.json`, `load_times.json`, `bisect.json` | Последний рабочий порядок, история загрузок, незаконченный поиск сломанного мода |
| `load_probe.csv`, `verbose_log_for_load_profile.txt` | Замеры загрузки |
| `companion_report.json`, `tick_profile.json`, `tick_profile.request` | Обмен с компаньоном; лежат в `RimWorldModManager` внутри папки данных игры (рядом с `Config`), здесь — запасное место |
| `replacements.json.gz` | Список замен заброшенных модов, обновляется вместе с проверкой обновлений |
| `workshop_ids.json`, `category_cache.json`, `texture_sides_cache.tsv`, `cache\` | Кэши, восстанавливаются сами |
| `update_check.json` | Последняя проверка новой версии |
| `previous_version\` | Прошлая версия программы, для возврата |
| `steamcmd\` | SteamCMD и его загрузки |
| `crash_log.txt` | Падения программы |

Порядок модов и сборки хранит сама игра: `ModsConfig.xml` и папка `ModLists`.

## Остальные папки проекта

| Путь | Что это |
|---|---|
| `assets/` | Значки, иконка, шрифты Montserrat |
| `data/` | Встроенные правила порядка |
| `tests/` | [steam_helper.rs](tests/steam_helper.rs): проверка процесса-помощника. `data/`: образцы логов и отчётов. Остальные тесты лежат внутри самих модулей; [test_screen.rs](src/ui/test_screen.rs) рисует для них страницу без окна. Настоящие данные менеджера и игры они не трогают: у них своя папка рядом с программой тестов (ручным `live_*` тестам нужна переменная `RWMM_REAL_DATA=1`) |
| `packaging/` | Упаковка для Linux и macOS |
| `docs/` | Скриншоты для README, план |
| `.github/workflows/` | Проверки и релизы |
| [build.rs](build.rs) | Иконка в exe, библиотеки C++ для Linux и macOS |
| [README.md](README.md), [README.ru.md](README.ru.md) | Описание для пользователей |
| `target/` | Результат сборки, в git не попадает |

## Сборка, проверки, релиз

```powershell
cargo build --release
```

```powershell
cargo fmt --check
```

```powershell
cargo clippy --all-targets -- -D warnings
```

```powershell
cargo test
```

Готовая программа: `target\release\rimworld-mod-manager.exe`.

Проверки на настоящих данных компьютера запускаются отдельно, они только читают. Например, нарушения порядка в текущем списке модов:

```powershell
cargo test --lib real_order_complaints -- --ignored --nocapture
```

| Файл | Когда срабатывает |
|---|---|
| [ci.yml](.github/workflows/ci.yml) | На push в `main` и на pull request: Windows, Linux, macOS |
| [release.yml](.github/workflows/release.yml) | На тег `v*`: exe, страница релиза, Nexus (если в коммите версии нет `Skip-Nexus: true`), затем Linux и macOS |
| [linux-release.yml](.github/workflows/linux-release.yml) | AppImage и tar.gz. Можно запустить вручную |
| [macos-release.yml](.github/workflows/macos-release.yml) | zip с приложением. Можно запустить вручную |

Снимки экрана делает сама программа, окно при этом за экраном: `RWMM_SCREENSHOT` (файл), `RWMM_WINDOW` (размер), `RWMM_TAB` (вкладка), `RWMM_WAIT` (секунды), `RWMM_SET` и `RWMM_SAVE` (какую сборку или сохранение открыть), `RWMM_SEASON` (сезонное оформление: newyear, winter, spring, summer, autumn; без неё на снимках его нет).

## Правила, которые легко нарушить

1. **Не включать Steam API в самом менеджере**, только через `steam/helper.rs`. Иначе Steam решит, что запущена игра, и перестанет удалять и обновлять моды.
2. **«Удалить все переводы» работает по строгому признаку** `is_translation_mod`. Мягкий `translation_like` годится только для категории: по нему удалять нельзя.
3. **Сначала отписка, потом удаление папки.** Если Steam отписку не принял, папку не трогать: он скачает мод заново.
4. **Удалять в Корзину**, а не насовсем.
5. **Файлы писать через `fs_util::write_atomic`**, чтобы сбой не оставил половину файла.
6. **Пути и имена для разных систем** только через `platform`.
7. **Каждый текст на трёх языках.**
8. **Долгую работу** выносить в фон, в отрисовке её быть не должно.
9. **Новое правило порядка** добавлять через `LoadGraph::add`, он сам не даст замкнуть круг.
