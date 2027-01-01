# What does what

**English** · [Русский](ARCHITECTURE.ru.md)

RimWorld Mod Manager: a Rust program (window on egui/eframe) that manages mods for RimWorld 1.6 and 1.7. This page says where everything is and what each file does.

- [How it fits together](#how-it-fits-together)
- [Where to look to change…](#where-to-look-to-change)
- [Start-up and core](#start-up-and-core)
- [Mods on disk](#mods-on-disk)
- [Load order and dependencies](#load-order-and-dependencies)
- [Steam and the Workshop](#steam-and-the-workshop)
- [Modpacks, saves, mod versions](#modpacks-saves-mod-versions)
- [Diagnostics](#diagnostics)
- [Textures](#textures)
- [Settings and small things](#settings-and-small-things)
- [Screens](#screens)
- [Operating systems](#operating-systems)
- [Companion mod](#companion-mod)
- [The program's files on disk](#the-programs-files-on-disk)
- [Other project folders](#other-project-folders)
- [Building, checks, release](#building-checks-release)
- [Rules that are easy to break](#rules-that-are-easy-to-break)

## How it fits together

```
 screens            src/ui/view_*.rs      draw the tabs and windows, decide nothing themselves
    │ call
 application        src/app.rs, src/app/  the program's state and the user's actions
    │ runs in the background
 logic              src/*.rs              scanning, sorting, Steam, log analysis…
    │ asks
 operating system   src/platform/         paths, file names, whether the game is running
```

- **All state** lives in one struct, `App` (`src/app.rs`). Big areas have their own part of the state and their own file in `src/app/`.
- **Long work** runs on background threads: `App::spawn_task` starts it, `App::poll_background_tasks` collects the result every frame. The window never freezes.
- **Steam** is talked to through a separate invisible process: the same exe started with `--steam-helper`. For why, see [Steam and the Workshop](#steam-and-the-workshop).
- **Other windows** are drawn by `ui::windows`: `dialog` for a question or a list, `ask` for a question with a field, `pane` for a detached part of the program. They are windows of the system, but for tests and Steam Deck's Game Mode, where they stay inside the program's.
- **Texts** come in three languages: Russian, English, Chinese.

## Where to look to change…

| What | Where |
|---|---|
| Auto-sort | [sorter.rs](src/sorter.rs) |
| Built-in load order rules | [default_community_rules.json](data/default_community_rules.json) |
| Mod categories (Translation, Patch, Framework…) | [categories.rs](src/categories.rs), for translations also [matcher.rs](src/matcher.rs) |
| Downloading and unsubscribing through Steam | [steam_queue.rs](src/steam_queue.rs), [steam.rs](src/steam.rs), [steam/helper.rs](src/steam/helper.rs) |
| Downloading through SteamCMD | [steamcmd.rs](src/steamcmd.rs) |
| Deleting mods | [cleaner.rs](src/cleaner.rs), started from `App::confirm_pending_delete` |
| Deleting a modpack with its mods | [app/pack_delete.rs](src/app/pack_delete.rs) |
| Counters that update by themselves | [mod_watch.rs](src/mod_watch.rs) |
| "Updated since the last save" | [mod_updates.rs](src/mod_updates.rs), [app/updated_mods.rs](src/app/updated_mods.rs), [ui/view_updated.rs](src/ui/view_updated.rs) |
| The Workshop tab and "Downloaded" | [workshop_browse.rs](src/workshop_browse.rs), [app/workshop_tab.rs](src/app/workshop_tab.rs), [ui/view_workshop.rs](src/ui/view_workshop.rs) |
| Finding translations | [matcher.rs](src/matcher.rs), [app/translations_tab.rs](src/app/translations_tab.rs) |
| Translating mods by machine | [translator.rs](src/translator.rs), [translator/](src/translator), [app/machine_translation.rs](src/app/machine_translation.rs) |
| Reading logs and crashes | [analyzer.rs](src/analyzer.rs) |
| Interface texts and their translations | [i18n.rs](src/i18n.rs) and the `tr!` macro right in the code |
| Colours and themes | [ui/theme.rs](src/ui/theme.rs) |
| Seasonal look (snow, leaves, garland) | [ui/seasons.rs](src/ui/seasons.rs) |
| Buttons, tags, cards | [ui/components.rs](src/ui/components.rs) |
| Windows with questions and lists | [ui/windows.rs](src/ui/windows.rs) |
| Paths and quirks of Windows, Linux, macOS | [platform/](src/platform) |
| Version number | [Cargo.toml](Cargo.toml) |

## Start-up and core

| File | What it does |
|---|---|
| [main.rs](src/main.rs) | Entry point. Writes crashes to `crash_log.txt`; with `--steam-helper` it becomes the Steam helper, otherwise it opens the window. In screenshot mode the window is off screen |
| [lib.rs](src/lib.rs) | List of all modules |
| [app.rs](src/app.rs) | The `App` struct, scanning, deleting, starting the game, the side bar and confirmation windows |
| [models.rs](src/models.rs) | Shared types: `ModInfo` (one mod), translation languages, translation markers in names, protected mods |
| [i18n.rs](src/i18n.rs) | Interface texts in three languages, the `tr!` macro |
| [fs_util.rs](src/fs_util.rs) | Safe file writing (through a temporary file), copying folders, removing links |

Areas of the application, `src/app/`:

| File | What it does |
|---|---|
| [mods.rs](src/app/mods.rs) | The visible rows of both mod lists, bulk commands, saving the order, undo and redo |
| [workshop_tab.rs](src/app/workshop_tab.rs) | The Workshop tab: search, collections, "Downloaded", pictures, "Download" buttons |
| [modpacks_tab.rs](src/app/modpacks_tab.rs) | Modpacks: create, enable, rename, compare, merge, import and export |
| [pack_delete.rs](src/app/pack_delete.rs) | "Delete with its mods": what goes, what stays and who keeps it |
| [saves_tab.rs](src/app/saves_tab.rs) | Saves: a save's mods, comparing, renaming, deleting |
| [translations_tab.rs](src/app/translations_tab.rs) | Which mods need a translation, finding one for a mod or for the whole modpack, ticks, subscribing |
| [machine_translation.rs](src/app/machine_translation.rs) | Machine translation: downloading languages, the ticked mods, progress |
| [optimizer_tab.rs](src/app/optimizer_tab.rs) | Running and rolling back texture optimization, the video memory check before playing |
| [analyzer_tab.rs](src/app/analyzer_tab.rs) | Log analysis, the companion, the last working order |
| [backups_tab.rs](src/app/backups_tab.rs) | Copies of the load order, saves and settings: listing them and putting them back |
| [updated_mods.rs](src/app/updated_mods.rs) | Which mods Steam has updated since the last save, going back to an older version |
| [program_update.rs](src/app/program_update.rs) | "Update": the download, the restart once nothing is in the way, going back to the version before |
| [report.rs](src/app/report.rs) | What goes into a bug report |
| [collection_export.rs](src/app/collection_export.rs) | A modpack into a Steam collection: what it lacks, what it has besides, filling it |
| [content_check.rs](src/app/content_check.rs) | Checking a list by the mods' files: code that is missing, overrides, what a save would lose, reasons for a place, replacements |
| [copies.rs](src/app/copies.rs) | Several copies of one mod: a row for each |
| [smart_colony_tab.rs](src/app/smart_colony_tab.rs) | Smart Colony QoL: downloading it from the Workshop, turning off the mods it replaces |
| [bisect_tab.rs](src/app/bisect_tab.rs) | Finding the broken mod step by step |
| [steamcmd_tab.rs](src/app/steamcmd_tab.rs) | Installing SteamCMD and downloading through it |
| [tab_windows.rs](src/app/tab_windows.rs) | Tabs taken out of the program into windows of their own |
| [picture.rs](src/app/picture.rs) | The large picture of what is open: a save's map, a mod's preview |

## Mods on disk

| File | What it does |
|---|---|
| [scanner.rs](src/scanner.rs) | Reads mod folders and `About.xml`, works out content and languages, lists copies of a mod as the game does |
| [mod_watch.rs](src/mod_watch.rs) | Watches the mod folders and Steam's record of the versions in them: a look every 2 seconds moves the counters, a full scan starts by itself now and then |
| [categories.rs](src/categories.rs) | A mod's category from what is inside it. The user's own categories win |
| [matcher.rs](src/matcher.rs) | What is a translation and of which mod, matching translations by name |
| [game_install.rs](src/game_install.rs) | Which game is installed (1.6 Unity or 1.7 Waylith), where its files are, whether it runs, clearing its cache |
| [cleaner.rs](src/cleaner.rs) | Unsubscribing and moving folders to the Recycle Bin. Never deletes Core or DLCs |
| [freeze.rs](src/freeze.rs) | "Freeze": keep the current version of a mod |
| [mod_colors.rs](src/mod_colors.rs) | Colour marks of mods |
| [mod_notes.rs](src/mod_notes.rs) | The player's notes on mods and names for the colours |
| [relations.rs](src/relations.rs) | Related mods: highlighting them, and which translations go on and off with a mod |
| [icon_cache.rs](src/icon_cache.rs) | Cache of mod pictures |
| [mod_content.rs](src/mod_content.rs) | What the game loads from each mod with this list: DLLs, defs, replacing patches. What was read is cached |
| [dotnet.rs](src/dotnet.rs) | Reading a DLL without .NET: its assembly name, the assemblies it needs, its classes |
| [replacements.rs](src/replacements.rs) | Who continues an abandoned mod: the list of the mod "Use This Instead" (Mlie, MIT licence) |

## Load order and dependencies

| File | What it does |
|---|---|
| [sorter.rs](src/sorter.rs) | Auto-sort |
| [dependencies.rs](src/dependencies.rs) | Dependency check: missing, disabled, in the wrong place, incompatible, mods that need each other |
| [community_rules.rs](src/community_rules.rs) | Load order rules: built-in ones and the RimSort database |
| [user_order.rs](src/user_order.rs) | The user's own rules: "Remember this place in the load order" |
| [dependency_ignore.rs](src/dependency_ignore.rs) | Pairs of mods whose order the user hid with "Don't show again" |
| [hidden_needs.rs](src/hidden_needs.rs) | Mods whose code is built on another mod's though their `About.xml` doesn't say so |
| [overrides.rs](src/overrides.rs) | Which mods change the same thing, and whose word is the last |
| [version_check.rs](src/version_check.rs) | Whether a mod is made for the game's version |
| [mods_config.rs](src/mods_config.rs) | Reading and writing `ModsConfig.xml`, backups. A file that can't be read is not an empty list, and a list without Core is never written |

**How sorting works.** Mods are linked by rules "this one before that one". Rules are added from the strongest to the weakest, and a rule that would close a circle is not added:

1. The mods' own `About.xml`: force rules first, then `loadAfter`/`loadBefore`, then dependencies. The game checks these too. After them the order by code: the DLL a mod is built on is loaded before it (`hidden_needs.rs`).
2. Core and the DLCs in their order. Above them go the mods that ask for it (Loading Progress, Faster Game Loading), below them all the others.
3. The user's own rules.
4. Translations after their mod.
5. Community rules.
6. HugsLib and VEF higher up.

Among mods whose order doesn't matter, the group decides (frameworks, races, items, patches…); within a group the user's order stays. Each rule in the graph carries its reason (`OrderWhy`): by it `explain_place` tells why a mod stands where it does.

## Steam and the Workshop

| File | What it does |
|---|---|
| [steam.rs](src/steam.rs) | Where Steam and the game are, Steam API calls: subscribing, unsubscribing, Workshop queries. Starting the game |
| [steam/helper.rs](src/steam/helper.rs) | A separate short-lived process for the Steam API, and talking to it (answers go through a temporary file: stdout is taken by the library's own output) |
| [steamcmd/unpack.rs](src/steamcmd/unpack.rs) | Safe unpacking of the SteamCMD installer |
| [vdf.rs](src/vdf.rs) | Parsing Steam's `.vdf` and `.acf` files |
| [steam_queue.rs](src/steam_queue.rs) | The background "keeper": sees downloads and removals through to the end |
| [steam_web.rs](src/steam_web.rs) | The shared HTTP client and the Steam website's addresses |
| [workshop_browse.rs](src/workshop_browse.rs) | The Workshop catalogue: pages, collections, descriptions, pictures, the "Downloaded" list |
| [workshop_search.rs](src/workshop_search.rs) | Searching the Workshop by name |
| [workshop_db.rs](src/workshop_db.rs) | The "packageId ↔ Workshop number" database |
| [name_search.rs](src/name_search.rs) | Finding missing mods by name |
| [mod_updates.rs](src/mod_updates.rs) | Which mods are out of date, which ones Steam has already updated, loading what collections contain |
| [changelog.rs](src/changelog.rs) | A mod's change notes from its Workshop page |
| [steamcmd.rs](src/steamcmd.rs) | Downloading mods without the Steam client |

**Why a separate process.** Steam treats the process that started the Steam API as a running game, and until it ends Steam doesn't delete mod files. So the manager never starts the Steam API itself: a helper does it, does one job and quits.

**What the keeper does** (`steam_queue.rs`):
- sends requests in batches of 50 and waits for an answer to each: Steam takes about a hundred requests in a row and silently drops the rest;
- keeps its queue in `steam_queue.json` and carries on after the manager restarts;
- removals first, then downloads; while the game runs, it waits;
- if Steam is busy with something, it doesn't step in;
- the user's last action wins: what they unsubscribed from isn't downloaded again; what they asked for again isn't removed.

## Modpacks, saves, mod versions

| File | What it does |
|---|---|
| [modlists.rs](src/modlists.rs) | Modpacks: the game's own `.rml` files, reading, writing, comparing, archives |
| [modlist_settings.rs](src/modlist_settings.rs) | Mod settings kept with a modpack |
| [modlist_images.rs](src/modlist_images.rs) | Modpack pictures |
| [modlist_tags.rs](src/modlist_tags.rs) | Modpack tags |
| [saves.rs](src/saves.rs) | A save's mod list, save backups. Reads saves packed by mods (gzip, zstd), and the folders, map pictures and notes of the RimSaves mod |
| [save_content.rs](src/save_content.rs) | What of the mods is in a save: creatures, items, the rest |
| [mod_versions.rs](src/mod_versions.rs) | Which versions of a mod were here before (by Steam's log and record), and bringing one back. [steamcmd.rs](src/steamcmd.rs) downloads it by its number |
| [last_good.rs](src/last_good.rs) | The last working set of mods: what has changed since |

## Diagnostics

| File | What it does |
|---|---|
| [analyzer.rs](src/analyzer.rs) | Reading `Player.log`: errors, guilty mods, the cause of a crash, reports |
| [bisect.rs](src/bisect.rs) | Finding the broken mod by halving the list |
| [load_time.rs](src/load_time.rs) | How long the game takes to load, history of starts |
| [load_profile.rs](src/load_profile.rs) | Load time per mod |
| [tick_profile.rs](src/tick_profile.rs) | Mods' load on the game while playing |
| [companion.rs](src/companion.rs) | Installing and updating the companion mod |
| [companion_report.rs](src/companion_report.rs) | Reading the companion's report |

## Textures

| File | What it does |
|---|---|
| [mod_install.rs](src/mod_install.rs) | A mod dropped on the window as a folder, a .zip or a .7z: is it a mod, and its copy in Mods |
| [optimizer.rs](src/optimizer.rs) | Compressing textures to DDS, rollback, video memory estimate, fixing textures stored the wrong way up |
| [load_folders.rs](src/optimizer/load_folders.rs) | The folders and textures the installed RimWorld loads, `LoadFolders.xml` included |

## Settings and small things

| File | What it does |
|---|---|
| [settings.rs](src/settings.rs) | The program's settings: paths, language, launch options, SteamCMD |
| [ui_prefs.rs](src/ui_prefs.rs) | Appearance: theme, accent, icon colours, font, text size, visible tabs, where the mod's card is |
| [settings_backup.rs](src/settings_backup.rs) | Moving the settings as one file |
| [fonts.rs](src/fonts.rs) | Loading fonts |
| [update_check.rs](src/update_check.rs) | Asks GitHub for a new version at the start (at most once an hour) and on a button. It only asks |
| [self_update.rs](src/self_update.rs) | The program's own update: downloads it from the release, checks the SHA-256, takes the place of the running file, restarts. The version before is kept for going back |
| [bug_report.rs](src/bug_report.rs) | A bug report as one zip: versions, the mod list, the mods' `About.xml`, logs. The account name and Steam IDs are taken out |

## Screens

All in `src/ui/`. Screens only draw and call `App`'s methods.

| File | What it shows |
|---|---|
| [view_mods.rs](src/ui/view_mods.rs) | Mods: the available and the active list |
| [guide.rs](src/ui/guide.rs) | The first start: the language and the tour that outlines places of the window |
| [mod_card.rs](src/ui/mod_card.rs) | The card of the chosen mod: under the active list, on the right, or in a window of its own with the mod's picture |
| [view_workshop.rs](src/ui/view_workshop.rs) | Workshop: mods, collections, downloaded |
| [view_sets.rs](src/ui/view_sets.rs) | Modpacks |
| [view_saves.rs](src/ui/view_saves.rs) | Saves |
| [pack_view.rs](src/ui/pack_view.rs) | What Modpacks and Saves share: the list on the left, the mods of the open one, the card with the missing ones |
| [view_translations.rs](src/ui/view_translations.rs) | Translations |
| [view_machine_translation.rs](src/ui/view_machine_translation.rs) | Machine translation and its card in Settings |
| [view_optimizer.rs](src/ui/view_optimizer.rs) | Optimization |
| [view_analyzer.rs](src/ui/view_analyzer.rs) | The Log Analyzer and all its sections |
| [view_backups.rs](src/ui/view_backups.rs) | Settings → Backups |
| [view_settings.rs](src/ui/view_settings.rs) | Settings |
| [view_bisect.rs](src/ui/view_bisect.rs) | The "Find the broken mod" window |
| [view_name_search.rs](src/ui/view_name_search.rs) | The "Find mods by name" window |
| [view_changelog.rs](src/ui/view_changelog.rs) | The "What changed" window |
| [view_updated.rs](src/ui/view_updated.rs) | The line on the Mods tab and the "Updated since the last save" window |
| [view_program_update.rs](src/ui/view_program_update.rs) | The window of a new version of the program |
| [view_report.rs](src/ui/view_report.rs) | The "Report a bug" window |
| [view_collection_export.rs](src/ui/view_collection_export.rs) | The "To a Steam collection" window |
| [view_content.rs](src/ui/view_content.rs) | All that `content_check` tells: lines of the dependency alert, notes in a mod's card, the analyzer's "What overrides what", what a save would lose |
| [view_steamcmd.rs](src/ui/view_steamcmd.rs) | The SteamCMD window |
| [view_search.rs](src/ui/view_search.rs) | App-wide search (Ctrl+K) |
| [components.rs](src/ui/components.rs) | Shared elements: buttons, tags, cards, rows of settings, menu items |
| [windows.rs](src/ui/windows.rs) | Every window besides the program's own: questions, lists, detached tabs. Real windows of the system, their size and place, their title bars |
| [theme.rs](src/ui/theme.rs) | Themes and colours |
| [app_icon.rs](src/ui/app_icon.rs) | The icon of the window and the taskbar and the logo in the side bar: in the theme's colours, the usual ones, or custom ones |
| [color_picker.rs](src/ui/color_picker.rs) | The choice of any RGB colour |
| [seasons.rs](src/ui/seasons.rs) | The seasonal look by the date: snow and a garland, petals, fireflies, leaves. Snow on tabs left unopened, a small scene in the Workshop's empty column |
| [icons.rs](src/ui/icons.rs) | Icons |

## Operating systems

| File | What it does |
|---|---|
| [platform/mod.rs](src/platform/mod.rs) | The list of what each system does its own way |
| [platform/windows.rs](src/platform/windows.rs) | Windows: registry, AppData, `tasklist` |
| [platform/linux.rs](src/platform/linux.rs) | Linux: Steam folders, XDG, `/proc`. Checked only in WSL |
| [platform/macos.rs](src/platform/macos.rs) | macOS: experimental, not checked on a real Mac |
| [platform/parse.rs](src/platform/parse.rs) | Reading texts and names for every system: no calls to the system, so it is the same everywhere and tested everywhere |

The rest of the code must not know about a particular system: it asks here.

## Companion mod

A small mod for the game (C#), folder `companion/`. The manager carries it inside itself and installs it at the press of a button. It doesn't change the game, it only reads.

| File | What it does |
|---|---|
| [LoadTimeReporter.cs](companion/Source/LoadTimeReporter.cs) | Writes the exact load time to the log |
| [CompanionReport.cs](companion/Source/CompanionReport.cs) | The report: what mods replaced of each other, which methods several mods patch |
| [TextureMemory.cs](companion/Source/TextureMemory.cs) | Texture video memory per mod (1.6 only) |
| [TickProfiler.cs](companion/Source/TickProfiler.cs) | Measuring mods' load in the game when the manager asks |
| [JsonWriter.cs](companion/Source/JsonWriter.cs) | Writing JSON |
| [AtomicFile.cs](companion/Source/AtomicFile.cs) | Writing a file for the manager in one go: never half of a file |
| [Exchange.cs](companion/Source/Exchange.cs) | The folder for exchanging files with the manager: inside the game's data folder, on every system |
| [build.ps1](companion/build.ps1) | Builds the dlls for 1.6 and 1.7. The built dlls are in the repository |

## The program's files on disk

On Windows everything is in `%LOCALAPPDATA%\RimWorldModManager`, on Linux in `~/.local/share/RimWorldModManager`, on macOS in `~/Library/Application Support/RimWorldModManager`.

| File or folder | What is inside |
|---|---|
| `settings.json`, `ui_prefs.json` | Settings and appearance |
| `steam_queue.json` | What is still to download and remove. Exists only while there is work |
| `downloaded_collections.json` | The "Downloaded" section |
| `category_overrides.json`, `mod_colors.json` | Categories and colours chosen by hand |
| `mod_notes.json` | Notes on mods and names of the colours |
| `user_order_rules.json` | The user's own order rules |
| `ignored_order_warnings.json` | Pairs of mods whose order isn't warned about |
| `community_rules.json` | Downloaded community rules |
| `optimizer_ignore.txt` | What the user asked not to touch |
| `modlist_tags.json`, `modlist_images\`, `modlist_settings\` | Modpack tags, pictures and settings |
| `mod_settings_backup\` | Mod settings before a modpack's settings replaced them |
| `backups\` | Copies of `ModsConfig.xml` |
| `mod_versions.json` | The numbers of the versions the mods had |
| `texture_backup\`, `dds_manifest.tsv` | For rolling back texture optimization |
| `last_good.json`, `load_times.json`, `bisect.json` | The last working order, load history, an unfinished broken-mod search |
| `load_probe.csv`, `verbose_log_for_load_profile.txt` | Load measurements |
| `companion_report.json`, `tick_profile.json`, `tick_profile.request` | Exchange with the companion; they live in `RimWorldModManager` inside the game's data folder (next to `Config`), this is the fallback place |
| `replacements.json.gz` | The list of replacements for abandoned mods, updated with the check of mod updates |
| `workshop_ids.json`, `category_cache.json`, `texture_sides_cache.tsv`, `cache\` | Caches, rebuilt by themselves |
| `update_check.json` | The last new-version check |
| `previous_version\` | The version of the program before the last update |
| `steamcmd\` | SteamCMD and its downloads |
| `crash_log.txt` | The program's crashes |

The game itself keeps the mod order and modpacks: `ModsConfig.xml` and the `ModLists` folder.

## Other project folders

| Path | What it is |
|---|---|
| `assets/` | Icons, the app icon, Montserrat fonts |
| `data/` | Built-in load order rules |
| `tests/` | [steam_helper.rs](tests/steam_helper.rs): checks the helper process. `data/`: sample logs and reports. The other tests live inside the modules themselves; [test_screen.rs](src/ui/test_screen.rs) draws a page for them without a window. They don't touch the manager's or the game's real data: they have their own folder next to the test program (the manual `live_*` tests need the variable `RWMM_REAL_DATA=1`) |
| `packaging/` | Packaging for Linux and macOS |
| `docs/` | Screenshots for the README, the roadmap |
| `.github/workflows/` | Checks and releases |
| [build.rs](build.rs) | The icon in the exe, C++ libraries for Linux and macOS |
| [README.md](README.md), [README.ru.md](README.ru.md) | Description for users |
| `target/` | Build output, not in git |

## Building, checks, release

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

The built program: `target\release\rimworld-mod-manager.exe`.

Checks on this computer's real data run separately and only read. For example, the order problems of the current mod list:

```powershell
cargo test --lib real_order_complaints -- --ignored --nocapture
```

| File | When it runs |
|---|---|
| [ci.yml](.github/workflows/ci.yml) | On a push to `main` and on pull requests: Windows, Linux, macOS |
| [release.yml](.github/workflows/release.yml) | On a `v*` tag: the exe, the release page, Nexus (unless the version commit says `Skip-Nexus: true`), then Linux and macOS |
| [linux-release.yml](.github/workflows/linux-release.yml) | AppImage and tar.gz. Can be run by hand |
| [macos-release.yml](.github/workflows/macos-release.yml) | A zip with the app. Can be run by hand |

The program takes its own screenshots, with the window off screen: `RWMM_SCREENSHOT` (file), `RWMM_WINDOW` (size), `RWMM_TAB` (tab), `RWMM_WAIT` (seconds), `RWMM_SET` and `RWMM_SAVE` (which modpack or save to open), `RWMM_SEASON` (the seasonal look: newyear, winter, spring, summer, autumn; without it the pictures have none).

## Rules that are easy to break

1. **Never start the Steam API in the manager itself**, only through `steam/helper.rs`. Otherwise Steam thinks the game is running and stops deleting and updating mods.
2. **"Delete all translations" uses the strict test** `is_translation_mod`. The loose `translation_like` is only for the category: nothing may be deleted by it.
3. **Unsubscribe first, then delete the folder.** If Steam didn't accept the unsubscribe, leave the folder alone: Steam would download the mod again.
4. **Delete to the Recycle Bin**, not for good.
5. **Write files through `fs_util::write_atomic`**, so a failure never leaves half a file.
6. **Paths and names for different systems** only through `platform`.
7. **Every text in three languages.**
8. **Long work** goes to the background; it has no place in drawing.
9. **A new order rule** goes through `LoadGraph::add`, which won't let a circle close.
