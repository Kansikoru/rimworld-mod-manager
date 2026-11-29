//! macOS: Steam and the game's data in `~/Library/Application Support`, the game as the
//! `RimWorldMac.app` bundle, the running game from `ps`.
//!
//! Not checked on a real Mac yet (the port is built and tested in GitHub Actions only): the
//! names inside `RimWorldMac.app`, the data folder of 1.7 and where 1.7 keeps its log. Where
//! it isn't known, several places are tried, and the folders can be set by hand in Settings.

use std::path::{Path, PathBuf};

use super::{home_dir, GAME_COMPANY, GAME_DATA_NAME};

/// The game's bundle in its Steam folder.
pub const GAME_BUNDLE: &str = "RimWorldMac.app";
/// The executable inside the bundle of 1.6 (Unity names it after the product).
pub const UNITY_EXE: &str = "RimWorld by Ludeon Studios";
/// Not confirmed: the executable inside the bundle of 1.7.
pub const WAYLITH_EXE: &str = "RimWorld";
pub const STEAM_API_LIB: &str = "libsteam_api.dylib";
/// APFS and HFS+ ignore case by default: `Mods` and `mods` are one folder.
pub const CASE_INSENSITIVE_PATHS: bool = true;

pub const STEAMCMD_INSTALLER_URL: &str = "https://steamcdn-a.akamaihd.net/client/installer/steamcmd_osx.tar.gz";
pub const STEAMCMD_EXE: &str = "steamcmd.sh";
/// SteamCMD keeps its library in `$HOME/Library/Application Support/Steam`; it is started
/// with `HOME` set to its own folder, so everything stays in there.
pub const STEAMCMD_STEAM_ROOT: &str = "Library/Application Support/Steam";

/// `~/Library/Application Support`.
fn application_support() -> Option<PathBuf> {
    home_dir().map(|h| h.join("Library").join("Application Support"))
}

/// A started program (the game, Steam) is waited for in a thread of its own, so it leaves
/// no zombie process when it ends (see the Linux file).
pub fn reap_when_done(mut child: std::process::Child) {
    std::thread::spawn(move || {
        let _ = child.wait();
    });
}

/// SteamCMD for macOS is an Intel (x86_64) program: on Apple Silicon it runs only through
/// Rosetta 2, and without it fails with no clear message.
pub fn steamcmd_missing_requirement() -> Option<String> {
    if !cfg!(target_arch = "aarch64") || Path::new("/Library/Apple/usr/share/rosetta/rosetta").exists() {
        return None;
    }
    Some(
        crate::i18n::tr!(
            "SteamCMD для macOS работает только через Rosetta 2. Установите её командой в Терминале и попробуйте снова:\nsoftwareupdate --install-rosetta",
            "SteamCMD for macOS runs only through Rosetta 2. Install it with this command in Terminal and try again:\nsoftwareupdate --install-rosetta",
            "macOS 版 SteamCMD 只能通过 Rosetta 2 运行。请在终端中用以下命令安装后重试：\nsoftwareupdate --install-rosetta"
        )
        .to_string(),
    )
}

/// The folder the game is in when the bundle itself was picked (`.../RimWorld/RimWorldMac.app`).
pub fn game_dir_from_choice(path: PathBuf) -> PathBuf {
    let is_bundle = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("app"));
    match path.parent() {
        Some(parent) if is_bundle => parent.to_path_buf(),
        _ => path,
    }
}

/// Where the game's `Data`, `Mods` and `Version.txt` may be: 1.7 keeps `Mods` next to the
/// bundle, 1.6 keeps `Data` and `Mods` inside it.
pub fn game_content_dirs(game_dir: &Path) -> Vec<PathBuf> {
    vec![game_dir.to_path_buf(), game_dir.join(GAME_BUNDLE)]
}

/// The program inside the bundle: the known names first, else the one file in
/// `Contents/MacOS`.
pub fn bundled_game_executable(game_dir: &Path) -> Option<PathBuf> {
    let macos = game_dir.join(GAME_BUNDLE).join("Contents").join("MacOS");
    [UNITY_EXE, WAYLITH_EXE]
        .iter()
        .map(|name| macos.join(name))
        .find(|p| p.is_file())
        .or_else(|| {
            std::fs::read_dir(&macos)
                .ok()?
                .flatten()
                .map(|e| e.path())
                .find(|p| p.is_file())
        })
}

/// The Steam API library of the game. Unity (1.6) keeps it in `steam_api.bundle` among the
/// bundle's plug-ins; the other places are tried for 1.7.
pub fn steam_api_in_game(game_dir: &Path) -> Vec<PathBuf> {
    let contents = game_dir.join(GAME_BUNDLE).join("Contents");
    let plugin = |folder: &str| {
        contents
            .join(folder)
            .join("steam_api.bundle")
            .join("Contents")
            .join("MacOS")
            .join(STEAM_API_LIB)
    };
    vec![
        plugin("PlugIns"),
        plugin("Plugins"),
        contents.join("Frameworks").join(STEAM_API_LIB),
        contents.join("MacOS").join(STEAM_API_LIB),
        contents.join("Resources").join(STEAM_API_LIB),
        game_dir.join(STEAM_API_LIB),
    ]
}

/// `~/Library/Application Support/Steam` when it has a library.
pub fn steam_install_dir() -> Option<PathBuf> {
    let steam = application_support()?.join("Steam");
    steam.join("steamapps").is_dir().then_some(steam)
}

/// `~/Library/Application Support/RimWorld` (where the game keeps Config, Saves and ModLists
/// on macOS), then Unity's own `~/Library/Application Support/Ludeon Studios/RimWorld by
/// Ludeon Studios`.
pub fn game_data_dirs() -> Vec<PathBuf> {
    let Some(support) = application_support() else {
        return Vec::new();
    };
    vec![
        support.join("RimWorld"),
        support.join(GAME_COMPANY).join(GAME_DATA_NAME),
    ]
}

/// Where Unity (1.6) writes `Player.log` on macOS: `~/Library/Logs/Ludeon Studios/RimWorld
/// by Ludeon Studios`. 1.7 writes into `Logs` of the data folder, which is looked at anyway.
pub fn extra_log_dirs() -> Vec<PathBuf> {
    home_dir()
        .map(|h| vec![h.join("Library").join("Logs").join(GAME_COMPANY).join(GAME_DATA_NAME)])
        .unwrap_or_default()
}

/// `~/Library/Application Support`.
pub fn manager_data_base() -> Option<PathBuf> {
    application_support()
}

pub fn desktop_dir() -> Option<PathBuf> {
    home_dir().map(|h| h.join("Desktop"))
}

/// The running game, from `ps`: a process whose program is inside `RimWorldMac.app`, or one
/// with the game's own name. Not the manager (`rimworld-mod-manager`), and not a process
/// that has ended but not been waited for (state `Z`).
pub fn game_pid() -> Option<u32> {
    let out = std::process::Command::new("ps")
        .args(["-axo", "pid=,stat=,comm="])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    find_game_pid(&String::from_utf8_lossy(&out.stdout))
}

/// The game in `ps -axo pid=,stat=,comm=` output (`comm` is the program's full path there).
fn find_game_pid(list: &str) -> Option<u32> {
    list.lines().find_map(|line| {
        let mut cols = line.split_whitespace();
        let pid: u32 = cols.next()?.parse().ok()?;
        let stat = cols.next()?;
        let program = cols.collect::<Vec<_>>().join(" ");
        if stat.starts_with('Z') {
            return None;
        }
        let name = program.rsplit('/').next().unwrap_or(&program);
        let in_bundle = program.contains(&format!("/{GAME_BUNDLE}/Contents/MacOS/"));
        (in_bundle || name == UNITY_EXE || name == WAYLITH_EXE).then_some(pid)
    })
}

/// CPU seconds and private memory of a process, from `ps` (macOS has no `/proc`). Bytes
/// read aren't known there: 0, so the load timer goes by CPU, memory and the log.
pub fn process_usage(pid: u32) -> Option<(f64, u64, u64)> {
    let out = std::process::Command::new("ps")
        .args(["-o", "time=,rss=", "-p", &pid.to_string()])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    parse_usage(&String::from_utf8_lossy(&out.stdout))
}

/// `   1:23.45   204800` (CPU time `[[hh:]mm:]ss.ss`, resident memory in KB).
fn parse_usage(text: &str) -> Option<(f64, u64, u64)> {
    let mut cols = text.split_whitespace();
    let time = cols.next()?;
    let rss_kb: u64 = cols.next()?.parse().ok()?;
    let secs = time
        .split(':')
        .try_fold(0.0_f64, |acc, part| part.parse::<f64>().ok().map(|v| acc * 60.0 + v))?;
    Some((secs, 0, rss_kb * 1024))
}

/// Dedicated video memory from `system_profiler` ("VRAM (Total): 8 GB"); 0 on Apple Silicon,
/// whose graphics share the system memory (no limit to warn about).
pub fn dedicated_vram() -> u64 {
    std::process::Command::new("system_profiler")
        .arg("SPDisplaysDataType")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .map(|out| vram_from_profiler(&String::from_utf8_lossy(&out.stdout)))
        .unwrap_or(0)
}

/// The largest "VRAM ...: N GB/MB" of the cards listed.
fn vram_from_profiler(text: &str) -> u64 {
    text.lines()
        .filter(|l| l.trim_start().starts_with("VRAM"))
        .filter_map(|l| {
            let value = l.split(':').nth(1)?.trim();
            let mut parts = value.split_whitespace();
            let number: f64 = parts.next()?.parse().ok()?;
            let unit = match parts.next()? {
                "GB" => 1024.0 * 1024.0 * 1024.0,
                "MB" => 1024.0 * 1024.0,
                _ => return None,
            };
            Some((number * unit) as u64)
        })
        .max()
        .unwrap_or(0)
}

/// Starts the game through the Steam client (`steam://rungameid`), for a game whose program
/// wasn't found in the bundle. The launch options can't be passed that way.
pub fn launch_through_steam(app_id: u32, _args: &[String]) -> Result<(), String> {
    std::process::Command::new("open")
        .arg(format!("steam://rungameid/{app_id}"))
        .spawn()
        .map(reap_when_done)
        .map_err(|_| {
            crate::i18n::tr!(
                "Не нашлось ни программы игры в RimWorldMac.app, ни клиента Steam, чтобы её запустить",
                "Neither the game's program in RimWorldMac.app nor a Steam client to start it was found",
                "既没有在 RimWorldMac.app 中找到游戏程序，也没有找到可启动它的 Steam 客户端"
            )
            .to_string()
        })
}

/// Where fonts are installed: the system's folders and the user's own.
fn font_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![
        PathBuf::from("/System/Library/Fonts"),
        PathBuf::from("/System/Library/Fonts/Supplemental"),
        PathBuf::from("/Library/Fonts"),
    ];
    if let Some(home) = home_dir() {
        dirs.push(home.join("Library").join("Fonts"));
    }
    dirs
}

fn system_font_path(file: &str) -> Option<PathBuf> {
    font_dirs().into_iter().find_map(|dir| {
        walkdir::WalkDir::new(dir)
            .max_depth(2)
            .into_iter()
            .flatten()
            .find(|e| e.file_type().is_file() && e.file_name().to_str().is_some_and(|n| n.eq_ignore_ascii_case(file)))
            .map(|e| e.into_path())
    })
}

/// A font file of the system, read.
pub fn system_font(file: &str) -> Option<Vec<u8>> {
    std::fs::read(system_font_path(file)?).ok()
}

/// Whether the system has this font file.
pub fn has_system_font(file: &str) -> bool {
    system_font_path(file).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_game_and_not_the_manager_in_ps() {
        let list = "  101 Ss   /usr/libexec/launchd\n\
                    \x20 202 S    /Applications/RimWorldModManager.app/Contents/MacOS/RimWorldModManager\n\
                    \x20 303 Z    /Users/u/Library/Application Support/Steam/steamapps/common/RimWorld/RimWorldMac.app/Contents/MacOS/RimWorld by Ludeon Studios\n\
                    \x20 404 S    /Users/u/Library/Application Support/Steam/steamapps/common/RimWorld/RimWorldMac.app/Contents/MacOS/RimWorld by Ludeon Studios\n";
        // 303 has ended (a zombie); 404 is the game.
        assert_eq!(find_game_pid(list), Some(404));
        assert_eq!(find_game_pid("  202 S /usr/local/bin/rimworld-mod-manager\n"), None);
    }

    #[test]
    fn cpu_time_and_memory_from_ps() {
        assert_eq!(parse_usage("   1:23.50   2048\n"), Some((83.5, 0, 2048 * 1024)));
        assert_eq!(parse_usage(" 1:00:00.00 10\n"), Some((3600.0, 0, 10 * 1024)));
        assert_eq!(parse_usage(""), None);
    }

    #[test]
    fn vram_lines_from_system_profiler() {
        let intel = "Graphics/Displays:\n    Radeon Pro 560X:\n      VRAM (Total): 4 GB\n    Intel UHD 630:\n      VRAM (Dynamic, Max): 1536 MB\n";
        assert_eq!(vram_from_profiler(intel), 4 * 1024 * 1024 * 1024);
        assert_eq!(vram_from_profiler("Apple M2:\n  Total Number of Cores: 10\n"), 0);
    }

    #[test]
    fn a_picked_bundle_means_its_folder() {
        let game = PathBuf::from("/Games/RimWorld");
        assert_eq!(game_dir_from_choice(game.join(GAME_BUNDLE)), game);
        assert_eq!(game_dir_from_choice(game.clone()), game);
        assert_eq!(game_content_dirs(&game)[1], game.join("RimWorldMac.app"));
    }
}
