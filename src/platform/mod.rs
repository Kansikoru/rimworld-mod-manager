//! What differs between operating systems: where Steam, the game and this manager keep
//! their files, the names of the game's executable and Steam library, how to tell whether
//! the game runs. The rest of the app asks here instead of reading Windows paths itself.
//!
//! Each OS has a file with the same set of items:
//! - `UNITY_EXE`, `WAYLITH_EXE`: the game's executable for 1.6 (Unity) and 1.7 (Waylith);
//! - `STEAM_API_LIB`: the file name of the Steam API library;
//! - `steam_api_in_game(game_dir)`: where the game keeps that library, most likely first;
//! - `steam_install_dir()`: the Steam client's folder;
//! - `system_locale()`: the language of the system, as the system writes it;
//! - `game_data_dirs()`: the game's user data folder (Config, Saves, ModLists, Player.log),
//!   most likely first;
//! - `manager_data_base()`: the folder that holds this manager's `RimWorldModManager` folder;
//! - `desktop_dir()`: the user's desktop;
//! - `os_version()`: the system and its version, for a bug report;
//! - `shows_one_window()`: other windows of the program would hide it, they stay inside it;
//! - `game_pid()`: the running game's process ID;
//! - `system_font(file)`, `has_system_font(file)`: a font file of the system, by its file name;
//! - `STEAMCMD_INSTALLER_URL`, `STEAMCMD_EXE`: Valve's SteamCMD for this OS and the file that
//!   starts it;
//! - `STEAMCMD_STEAM_ROOT`: the folder inside SteamCMD's own one that holds its `steamapps`
//!   (empty when it is that folder itself);
//! - `steamcmd_missing_requirement()`: what the system lacks to run SteamCMD, if anything;
//! - `CASE_INSENSITIVE_PATHS`: whether `C:\Mods` and `c:\mods` are the same folder;
//! - `reap_when_done(child)`: what to do with a started program the app doesn't wait for;
//! - `game_dir_from_choice(path)`: the game folder for a folder the user picked (on macOS
//!   the bundle `RimWorldMac.app` may be picked instead of its folder);
//! - `game_content_dirs(game_dir)`: where the game's `Data`, `Mods` and `Version.txt` may be
//!   (inside the bundle too on macOS), most likely first;
//! - `bundled_game_executable(game_dir)`: the game's program inside its bundle (macOS);
//! - `extra_log_dirs()`: folders besides the data folder where the game writes `Player.log`;
//! - `game_local_data_dirs()`: what .NET calls `LocalApplicationData` in the game (where the
//!   companion mod writes when it can't write into the game's data folder).
//!
//! `parse` has what needs no calls to the system, for every OS.

pub mod parse;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
compile_error!("Builds for Windows, Linux and macOS only.");

use std::path::PathBuf;

/// The folder name the game uses under its company folder, on every OS.
pub const GAME_DATA_NAME: &str = "RimWorld by Ludeon Studios";
/// The game's company folder.
pub const GAME_COMPANY: &str = "Ludeon Studios";

/// A path as text for comparing and as a map key: without a trailing slash, and in lower case
/// where the file system ignores case (Windows). On Linux `Mods` and `mods` are two folders.
pub fn path_key(path: &std::path::Path) -> String {
    let text = path.to_string_lossy();
    let text = text.trim_end_matches(['\\', '/']);
    if CASE_INSENSITIVE_PATHS {
        text.to_lowercase()
    } else {
        text.to_string()
    }
}

/// The user's home folder.
pub fn home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    let var = "USERPROFILE";
    #[cfg(not(windows))]
    let var = "HOME";
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// The game's user data folder that exists, else the most likely one (the game creates it
/// on its first start).
pub fn game_data_dir() -> Option<PathBuf> {
    let candidates = game_data_dirs();
    candidates
        .iter()
        .find(|p| p.is_dir())
        .cloned()
        .or_else(|| candidates.into_iter().next())
}
