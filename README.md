# RimWorld Mod Manager

**English** | [Русский](README.ru.md)

A mod manager for RimWorld 1.6 and 1.7. It puts your mods in the right order, shows what is missing and keeps a separate modpack for each colony. It is free and runs on Windows, Linux and macOS. The interface is in English, Russian and Simplified Chinese.

[Download](https://github.com/Kansikoru/rimworld-mod-manager/releases/latest) · [User guide](https://github.com/Kansikoru/rimworld-mod-manager/wiki) · [What's new](CHANGELOG.md)

![Main window](docs/screenshot.png)

## Download

Take the file for your system from the [latest release](https://github.com/Kansikoru/rimworld-mod-manager/releases/latest).

- **Windows** - `rimworld-mod-manager.exe`. Nothing to install, just run it.
- **Linux** - the `.AppImage` file. Allow it to run in the file's properties. There is a `.tar.gz` archive too. Both the native game and Proton work.
- **macOS, experimental** - the `-macos.zip` archive. Extract it and open `RimWorldModManager.app`. It runs on Intel and Apple Silicon.

The Windows program and the AppImage update themselves: click the new version in the side bar, then **Update**. The `.tar.gz` archive and the macOS app have to be downloaded again.

**SteamCMD** needs 32-bit libraries on Linux, and the program tells which package to install. On Apple Silicon it needs Rosetta 2.

**What is tested.** Windows is the main system, the program is made and tested on it. Linux was tested in CachyOS under WSL, not yet on a Steam Deck. On macOS the automatic tests pass, but nobody has run the app on a real Mac yet.

**If macOS won't open the app.** It isn't signed. Close the warning, open **System Settings → Privacy & Security** and choose **Open Anyway**.

## Getting started

1. Start the program. It finds the Steam game by itself. If your game is from another store, set its folder in **Settings → Folders and launch**.
2. On the **Mods** tab turn on the mods you want with the **+** button.
3. Click **Auto-Sort** and look at the warnings, if there are any.
4. Click **Save Order**, then **Play**.

On the first start the program offers a short tour. You can open it again in **Settings → App**. Tabs you don't need can be turned off in **Settings → Tabs**.

## What it does

| Guide | What it is for |
|---|---|
| [Mods and Sorting](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Mods-and-Sorting) | Sort your mods, fix dependencies, see what was updated since your last save and go back to an older version of a mod. |
| [Modpacks](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Modpacks) | Keep a mod list for each colony, compare two lists, send a modpack to a Steam collection. |
| [Saves](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Saves) | Turn on the mods a save was made with. |
| [Workshop and SteamCMD](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Workshop-and-SteamCMD) | Find and download mods through Steam. If the game isn't from Steam, through SteamCMD, without an account. |
| [Translations](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Translations) | Find translations for all active mods at once. If there is none, or it leaves texts out, the program translates them itself, on your computer. |
| [Log Analyzer and Broken Mod Search](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Log-Analyzer-and-Broken-Mod-Search) | Find out which mod crashes the game. |
| [Texture Optimizer](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Texture-Optimizer) | Compress textures so the game uses less video memory. |
| [Companion Mod](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Companion-Mod) | Measure how long the game loads. |
| [Settings](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Settings) | Set folders, choose a theme and colors, move your settings to another computer. |
| [Troubleshooting](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Troubleshooting) | The program doesn't start, a mod doesn't download, the order isn't saved. |

## Found a bug?

Open **Settings → App → Report a bug** and save the report. It puts the versions, the mod list and the logs into one file and leaves your account name out. Attach the file to a [bug report](https://github.com/Kansikoru/rimworld-mod-manager/issues/new?template=bug_report.yml) and write what you did before the bug.

The program doesn't start? Attach `crash_log.txt` from the [data folder](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Settings), but check it for personal data first.

The game itself crashes? Start with the [log analyzer](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Log-Analyzer-and-Broken-Mod-Search), it points to the suspicious mods.

## Help with translation

The Chinese translation was made by a machine, so corrections of game terms are very welcome. To translate the program into a new language, you fill in a table of texts. No programming needed.

中文界面为机器翻译。如果你的母语是中文，欢迎帮助校对。

[Offer help on GitHub](https://github.com/Kansikoru/rimworld-mod-manager/issues/new?template=translation.yml) or write in the comments on Nexus Mods.

## Building from source

You need [Rust](https://rustup.rs/) 1.95 or newer. The program ends up in the `target/release` folder.

```bash
cargo build --release
```

On Debian and Ubuntu install a C compiler and the window libraries first:

```bash
sudo apt install build-essential libxkbcommon-dev libwayland-dev libx11-dev libgl1-mesa-dev
```

Running the tests. The second command checks the program on the installed game:

```bash
cargo test
cargo test -- --ignored --nocapture
```

[ARCHITECTURE.md](ARCHITECTURE.md) describes how the code is organized.

## Authors

[Kansikoru](https://github.com/Kansikoru) and [Anry2323](https://github.com/Anry2323). [MIT](LICENSE) license.

Mods are translated by [fxtranslate](https://crates.io/crates/fxtranslate) with the models of Firefox by Mozilla, both under MPL-2.0.
