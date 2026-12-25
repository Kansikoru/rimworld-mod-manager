# RimWorld Mod Manager

**English** | [Русский](README.ru.md)

RimWorld Mod Manager supports RimWorld 1.6 and 1.7. Set your load order, check dependencies and keep a separate modpack for each colony. The interface is available in English, Russian and Simplified Chinese.

[Download](https://github.com/Kansikoru/rimworld-mod-manager/releases/latest) · [User guide](https://github.com/Kansikoru/rimworld-mod-manager/wiki) · [Release history](CHANGELOG.md)

![Main window](docs/screenshot.png)

## Download

Choose a file from the [latest release](https://github.com/Kansikoru/rimworld-mod-manager/releases/latest).

- **Windows** — run `rimworld-mod-manager.exe`. No installation is required.
- **Linux** — allow the `.AppImage` file to run as a program in its properties. The `.tar.gz` archive also includes an icon and a `.desktop` file. The manager supports native RimWorld and Proton. If SteamCMD needs additional 32-bit libraries, the manager suggests a package to install.
- **macOS (experimental)** — extract the `-macos.zip` archive and open `RimWorldModManager.app`. The same build runs on Intel and Apple Silicon. SteamCMD requires Rosetta 2 on Apple Silicon.

Since 2.2.8 the Windows program and the AppImage update themselves. When a new version is out, click it in the side bar, then click **Update**. To go back to the version before, open **Settings → App**. The `.tar.gz` archive and the macOS app are updated by hand.

Testing so far covers CachyOS under WSL for Linux and GitHub Actions for macOS. Testing on a Steam Deck and a physical Mac is still pending.

The macOS app is unsigned. If macOS blocks the first launch, dismiss the warning. If you trust the download, open **System Settings → Privacy & Security** and select **Open Anyway**.

## Features

Open **Mods**, enable the mods you want, click **Auto-Sort** and review the warnings. Click **Save Order**, then **Play**. Enable additional tabs in **Settings → Tabs**. Press **Ctrl+K** to search the manager.

| Wiki guide | What you can do |
|---|---|
| [Mods and Sorting](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Mods-and-Sorting) | Change load order, resolve dependencies, see what was updated since your last save and restore an older mod version. |
| [Saves](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Saves) | Restore the mods used by a saved game. |
| [Modpacks](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Modpacks) | Keep separate lists for each colony, compare them, share a pack or send it to a Steam collection. |
| [Workshop and SteamCMD](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Workshop-and-SteamCMD) | Find mods and download them through Steam or SteamCMD. |
| [Settings](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Settings) | Set game paths, choose a theme and your own colors or transfer settings to another computer. |
| [Companion Mod](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Companion-Mod) | Measure game loading times. |
| [Texture Optimizer](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Texture-Optimizer) | Reduce texture size and video memory use. |
| [Translations](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Translations) | Find translations for active mods. |
| [Log Analyzer and Broken Mod Search](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Log-Analyzer-and-Broken-Mod-Search) | Inspect the game log and narrow down the cause of a crash. |
| [Troubleshooting](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Troubleshooting) | Troubleshoot startup, downloads and load order issues. |

## Found a bug?

Open **Settings → App → Report a bug** and save the report. It puts the versions, the mod list and the logs into one file, without your account name. Attach it to a [bug report](https://github.com/Kansikoru/rimworld-mod-manager/issues/new?template=bug_report.yml) and describe how to reproduce the problem.

If the manager doesn't start, take `crash_log.txt` from the [data folder](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Settings) and check it for personal information before posting. If RimWorld itself crashes, start with the [log analyzer](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Log-Analyzer-and-Broken-Mod-Search).

## Help with translations

The Chinese translation is machine-generated. Corrections to in-game terminology are especially helpful. To translate the interface into another language, fill in a table of interface strings. No programming experience is needed.

中文界面为机器翻译。如果你的母语是中文，欢迎帮助校对。

[Offer help on GitHub](https://github.com/Kansikoru/rimworld-mod-manager/issues/new?template=translation.yml) or write in the comments on Nexus Mods.

## Building

Requires [Rust](https://rustup.rs/) 1.95 or newer.

```bash
cargo build --release
```

The program: `target/release/rimworld-mod-manager.exe` on Windows, `target/release/rimworld-mod-manager` on Linux and macOS.

On Linux the build needs a C compiler and the window libraries, e.g. on Debian or Ubuntu:

```bash
sudo apt install build-essential libxkbcommon-dev libwayland-dev libx11-dev libgl1-mesa-dev
```

## Tests

```bash
cargo test
```

Checks that use the installed game have to be run by hand:

```bash
cargo test -- --ignored --nocapture
```

## Authors

- [Kansikoru](https://github.com/Kansikoru)
- [Anry2323](https://github.com/Anry2323)

## License

MIT — see [LICENSE](LICENSE).
