//! What the platform files make of texts and names: no calls to the system here, so it is the
//! same on every OS and tested on every OS.

use std::path::{Path, PathBuf};

use super::{GAME_COMPANY, GAME_DATA_NAME};

const APP_ID: &str = "294100";

// ----- Steam's folders -----

/// The libraries in `libraryfolders.vdf`, existing or not: `"1" { "path" "D:\\Games" ... }`, in
/// old files `"1" "D:\\Games"`.
pub fn vdf_library_paths(content: &str) -> Vec<PathBuf> {
    use crate::vdf::Value;
    let mut libs = Vec::new();
    let file = crate::vdf::parse(content);
    let folders = file.block("libraryfolders");
    for (key, value) in folders.map(|b| b.0.as_slice()).unwrap_or_default() {
        let path = match value {
            Value::Text(path) => Some(path.as_str()),
            Value::Block(library) => library.text("path"),
        };
        let numbered = !key.is_empty() && key.bytes().all(|c| c.is_ascii_digit());
        if let Some(path) = path.filter(|p| numbered && p.contains(['/', '\\'])) {
            push_new(&mut libs, PathBuf::from(path));
        }
    }
    libs
}

/// Each Steam folder and the libraries it knows, also on other disks (the Steam Deck's microSD
/// card). `read`: a file's text.
pub fn steam_libraries(steam_dirs: &[PathBuf], read: &dyn Fn(&Path) -> Option<String>) -> Vec<PathBuf> {
    let mut libs = Vec::new();
    for dir in steam_dirs {
        push_new(&mut libs, dir.clone());
    }
    for dir in steam_dirs {
        for folder in ["steamapps", "config"] {
            let Some(text) = read(&dir.join(folder).join("libraryfolders.vdf")) else {
                continue;
            };
            for lib in vdf_library_paths(&text) {
                push_new(&mut libs, lib);
            }
        }
    }
    libs
}

fn push_new(list: &mut Vec<PathBuf>, path: PathBuf) {
    if !list.contains(&path) {
        list.push(path);
    }
}

/// `AppData` of the game's Windows build under Proton, in the library the game is in.
pub fn proton_app_data(library: &Path) -> PathBuf {
    library
        .join("steamapps")
        .join("compatdata")
        .join(APP_ID)
        .join("pfx")
        .join("drive_c")
        .join("users")
        .join("steamuser")
        .join("AppData")
}

/// The home folders of the Flatpak and Snap Steam, as the game started from them sees it.
fn sandbox_homes(home: &Path) -> [PathBuf; 2] {
    [
        home.join(".var").join("app").join("com.valvesoftware.Steam"),
        home.join("snap").join("steam").join("common"),
    ]
}

/// Where the game may keep its data on Linux, most likely first: Unity's `unity3d` folder (in
/// `config`, in `~/.config`, inside the Flatpak and Snap Steam), then each Proton prefix.
pub fn linux_game_data_dirs(config: Option<&Path>, home: Option<&Path>, libraries: &[PathBuf]) -> Vec<PathBuf> {
    let in_config = |config: &Path| config.join("unity3d").join(GAME_COMPANY).join(GAME_DATA_NAME);
    let mut dirs = Vec::new();
    if let Some(config) = config {
        push_new(&mut dirs, in_config(config));
    }
    if let Some(home) = home {
        push_new(&mut dirs, in_config(&home.join(".config")));
        for sandbox in sandbox_homes(home) {
            push_new(&mut dirs, in_config(&sandbox.join(".config")));
        }
    }
    for lib in libraries {
        let low = proton_app_data(lib).join("LocalLow");
        push_new(&mut dirs, low.join(GAME_COMPANY).join(GAME_DATA_NAME));
    }
    dirs
}

/// What .NET's `LocalApplicationData` is for the game on Linux, wherever it was started from.
pub fn linux_local_data_dirs(data: Option<&Path>, home: Option<&Path>, libraries: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(data) = data {
        push_new(&mut dirs, data.to_path_buf());
    }
    if let Some(home) = home {
        let share = |home: &Path| home.join(".local").join("share");
        push_new(&mut dirs, share(home));
        for sandbox in sandbox_homes(home) {
            push_new(&mut dirs, share(&sandbox));
            // Flatpak's own `XDG_DATA_HOME`.
            push_new(&mut dirs, sandbox.join("data"));
        }
    }
    for lib in libraries {
        push_new(&mut dirs, proton_app_data(lib).join("Local"));
    }
    dirs
}

/// The same on macOS: `Library/Application Support` for .NET (1.7), but Mono (1.6) goes by the
/// Linux rules there too.
pub fn macos_local_data_dirs(home: &Path) -> Vec<PathBuf> {
    vec![
        home.join("Library").join("Application Support"),
        home.join(".local").join("share"),
    ]
}

// ----- The running game -----

/// The last part of a path of either kind, in lower case.
fn program_name(path: &str) -> String {
    let path = path.trim().trim_matches('"');
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_lowercase()
}

/// The game's Windows build under Proton, by `/proc/<pid>/cmdline` (arguments end with a zero
/// byte). Only the game's own process: Steam's reaper, the `proton` script, the container and
/// `steam.exe` have the game's path among their arguments as well, but are other programs.
pub fn is_proton_game(cmdline: &[u8]) -> bool {
    const GAMES: [&str; 2] = ["rimworldwin64.exe", "rimworld.exe"];
    let mut args = cmdline
        .split(|b| *b == 0)
        .map(|arg| String::from_utf8_lossy(arg).into_owned());
    let program = args.next().unwrap_or_default();
    // Wine may have put the whole Windows command line into one argument.
    let end = program
        .to_ascii_lowercase()
        .find(".exe")
        .map_or(program.len(), |i| i + 4);
    let program = program_name(&program[..end]);
    if GAMES.contains(&program.as_str()) {
        return true;
    }
    // Just started: still Wine's loader with the game as its program.
    let is_wine = matches!(
        program.as_str(),
        "wine" | "wine64" | "wine-preloader" | "wine64-preloader"
    );
    is_wine
        && args
            .next()
            .is_some_and(|arg| GAMES.contains(&program_name(&arg).as_str()))
}

/// The game in `ps -axo pid=,stat=,comm=` output of macOS (`comm` is the program's full path
/// there): a program inside `bundle`, or one with one of the game's own names. Not a process
/// that has ended but not been waited for (state `Z`).
pub fn game_in_ps(list: &str, bundle: &str, names: &[&str]) -> Option<u32> {
    list.lines().find_map(|line| {
        let mut cols = line.split_whitespace();
        let pid: u32 = cols.next()?.parse().ok()?;
        let stat = cols.next()?;
        let program = cols.collect::<Vec<_>>().join(" ");
        if stat.starts_with('Z') {
            return None;
        }
        let name = program.rsplit('/').next().unwrap_or(&program);
        let in_bundle = program.contains(&format!("/{bundle}/Contents/MacOS/"));
        (in_bundle || names.contains(&name)).then_some(pid)
    })
}

/// A number as some language writes it: "1.5", "1,5", "1,536" (a thousands separator).
fn number(text: &str) -> Option<f64> {
    let grouped = text
        .split_once(',')
        .is_some_and(|(whole, rest)| !text.contains('.') && rest.len() == 3 && !matches!(whole, "" | "0"));
    let plain = if grouped || text.contains('.') {
        text.replace(',', "")
    } else {
        text.replace(',', ".")
    };
    plain.parse().ok().filter(|n: &f64| n.is_finite() && *n >= 0.0)
}

/// `   1:23.45   204800` of `ps -o time=,rss=` (CPU time `[[hh:]mm:]ss.ss`, resident memory in
/// KB): CPU seconds, bytes read (not known), memory in bytes.
pub fn usage_from_ps(text: &str) -> Option<(f64, u64, u64)> {
    let mut cols = text.split_whitespace();
    let time = cols.next()?;
    let rss_kb: u64 = cols.next()?.parse().ok()?;
    let secs = time.split(':').try_fold(0.0_f64, |acc, part| {
        // A time has no thousands: its comma is always the decimal one.
        let value: f64 = part.replace(',', ".").parse().ok()?;
        Some(acc * 60.0 + value)
    })?;
    Some((secs, 0, rss_kb * 1024))
}

// ----- Video memory -----

/// The largest "VRAM ...: N GB/MB" of the cards in `system_profiler SPDisplaysDataType`.
pub fn vram_from_profiler(text: &str) -> u64 {
    text.lines()
        .filter(|l| l.trim_start().starts_with("VRAM"))
        .filter_map(|l| {
            let mut parts = l.split(':').nth(1)?.split_whitespace();
            let number = number(parts.next()?)?;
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

/// The largest card in `nvidia-smi --query-gpu=memory.total` output (MiB, one per line), in bytes.
pub fn vram_from_nvidia_smi(text: &str) -> Option<u64> {
    let largest = text.lines().filter_map(|l| l.trim().parse::<u64>().ok()).max()?;
    largest.checked_mul(1024 * 1024)
}

/// The card the game runs on: a laptop with an AMD processor and an NVIDIA card has both, and
/// the memory the processor's graphics set aside is not the game's.
pub fn largest_vram(amd: &[u64], nvidia: Option<u64>) -> u64 {
    amd.iter().copied().chain(nvidia).max().unwrap_or(0)
}

// ----- A macOS bundle -----

/// `CFBundleExecutable` of an `Info.plist` (the XML kind; a binary one says nothing here). A
/// file name only: it must not lead out of the bundle's program folder.
pub fn bundle_executable_name(plist: &str) -> Option<String> {
    let (_, rest) = plist.split_once("<key>CFBundleExecutable</key>")?;
    let (value, _) = rest.trim_start().strip_prefix("<string>")?.split_once("</string>")?;
    let name = quick_xml::escape::unescape(value.trim()).ok()?.into_owned();
    (!name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\'])).then_some(name)
}

/// The program among the `files` of `Contents/MacOS` (name, whether it may be executed): the
/// one `Info.plist` names, else one of the `known` names, else the first that may be executed
/// and is no library or hidden file.
pub fn pick_bundle_executable(named: Option<&str>, known: &[&str], files: &[(String, bool)]) -> Option<String> {
    let there = |name: &&str| files.iter().any(|(file, _)| file == name);
    if let Some(name) = named.into_iter().chain(known.iter().copied()).find(there) {
        return Some(name.to_string());
    }
    let is_program = |(name, executable): &&(String, bool)| {
        let lower = name.to_lowercase();
        let library = [".dylib", ".so", ".dll", ".bundle"].iter().any(|e| lower.ends_with(e));
        *executable && !library && !name.starts_with('.')
    };
    files.iter().filter(is_program).map(|(name, _)| name.clone()).min()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn libraries_of_new_and_old_steam() {
        let new = r#""libraryfolders"
{
	"0"
	{
		"path"		"/home/deck/.local/share/Steam"
		"label"		""
		"apps"
		{
			"294100"		"1234567890"
		}
	}
	"1"
	{
		"path"		"/run/media/mmcblk0p1"
		"apps" { }
	}
}"#;
        let paths = |list: &[&str]| list.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert_eq!(
            vdf_library_paths(new),
            paths(&["/home/deck/.local/share/Steam", "/run/media/mmcblk0p1"])
        );
        let old =
            "\"LibraryFolders\"\n{\n\t\"TimeNextStatsReport\"\t\"1600000000\"\n\t\"1\"\t\t\"D:\\\\Games\\\\Steam\"\n}";
        assert_eq!(vdf_library_paths(old), paths(&[r"D:\Games\Steam"]));
        assert!(vdf_library_paths("").is_empty());
        // Quotes in a label, a "path" that is not the library's own, the same library twice.
        let odd = r#""libraryfolders" {
            "contentstatsid" "/1/2"
            "0" { "label" "my \"path\" \"/no\"" "apps" { "path" "/no" "1" "/no" } "path" "/games/a \"b\"" }
            "1" { "path" "E:\\Steam\\" "label" "}" }
            "2" { "path" "/games/a \"b\"" }
        }"#;
        assert_eq!(vdf_library_paths(odd), paths(&["/games/a \"b\"", r"E:\Steam\"]));

        let (a, b) = (PathBuf::from("/a/Steam"), PathBuf::from("/b/Steam"));
        let read = |path: &Path| (path == a.join("config").join("libraryfolders.vdf")).then(|| new.to_string());
        let libs = steam_libraries(&[a.clone(), b.clone(), a.clone()], &read);
        assert_eq!(libs[..2], [a.clone(), b.clone()]);
        assert_eq!(libs[2..], vdf_library_paths(new));
        // Either place is enough, for any of the Steam folders.
        for folder in ["steamapps", "config"] {
            for steam in [&a, &b] {
                let read =
                    |path: &Path| (path == steam.join(folder).join("libraryfolders.vdf")).then(|| new.to_string());
                let libs = steam_libraries(&[a.clone(), b.clone()], &read);
                assert_eq!(libs[2..], vdf_library_paths(new), "{folder}");
            }
        }
    }

    #[test]
    fn the_data_of_the_game_on_linux() {
        let (home, card) = (Path::new("/home/deck"), PathBuf::from("/run/media/card"));
        let dirs = linux_game_data_dirs(Some(&home.join(".config")), Some(home), std::slice::from_ref(&card));
        let native = |config: &str| {
            home.join(config)
                .join("unity3d")
                .join(GAME_COMPANY)
                .join(GAME_DATA_NAME)
        };
        let proton = card
            .join("steamapps/compatdata/294100/pfx/drive_c/users/steamuser/AppData/LocalLow")
            .join(GAME_COMPANY)
            .join(GAME_DATA_NAME);
        assert_eq!(
            dirs,
            [
                native(".config"),
                native(".var/app/com.valvesoftware.Steam/.config"),
                native("snap/steam/common/.config"),
                proton,
            ]
        );
        assert!(linux_game_data_dirs(None, None, &[]).is_empty());
    }

    #[test]
    fn where_the_companion_writes_without_the_games_folder() {
        let (home, card) = (Path::new("/home/deck"), PathBuf::from("/run/media/card"));
        let share = home.join(".local/share");
        let dirs = linux_local_data_dirs(Some(&share), Some(home), std::slice::from_ref(&card));
        assert_eq!(dirs[0], share);
        for dir in [
            home.join(".var/app/com.valvesoftware.Steam/.local/share"),
            home.join(".var/app/com.valvesoftware.Steam/data"),
            home.join("snap/steam/common/.local/share"),
            card.join("steamapps/compatdata/294100/pfx/drive_c/users/steamuser/AppData/Local"),
        ] {
            assert!(dirs.contains(&dir), "{}", dir.display());
        }
        let home = Path::new("/Users/u");
        assert_eq!(
            macos_local_data_dirs(home),
            [home.join("Library/Application Support"), home.join(".local/share")]
        );
    }

    #[test]
    fn the_game_under_proton_and_nothing_else() {
        let cmd = |args: &[&str]| args.iter().flat_map(|a| a.bytes().chain([0])).collect::<Vec<u8>>();
        const GAME: &str = "/run/media/card/steamapps/common/RimWorld/RimWorldWin64.exe";
        const WIN: &str = r"Z:\run\media\card\steamapps\common\RimWorld\RimWorldWin64.exe";
        for game in [
            &[WIN][..],
            &[WIN, "-savedatafolder=Z:\\data"],
            &[GAME],
            &["RimWorldWin64.exe"],
            &[r#""Z:\Rim World\RimWorldWin64.exe" -quicktest"#],
            &[r"S:\common\RimWorld\RimWorld.exe"],
            &["/opt/proton/files/bin/wine64-preloader", GAME],
        ] {
            assert!(is_proton_game(&cmd(game)), "{game:?}");
        }
        for other in [
            &[
                "/home/deck/.local/share/Steam/ubuntu12_32/reaper",
                "SteamLaunch",
                "AppId=294100",
                "--",
                GAME,
            ][..],
            &["python3", "/opt/proton/proton", "waitforexitandrun", GAME],
            &[
                "/usr/libexec/steam-runtime-tools-0/pv-adverb",
                "--",
                "/opt/proton/proton",
                GAME,
            ],
            &[r"c:\windows\system32\steam.exe", GAME],
            &["/opt/proton/files/bin/wine64", r"c:\windows\system32\steam.exe", GAME],
            &["/usr/bin/rimworld-mod-manager"],
            &[r"Z:\tools\RimWorldModManager.exe"],
            &[r"Z:\tools\MyRimWorldWin64.exe"],
            &["/usr/bin/less", GAME],
            &["UnityCrashHandler64.exe", "--attach", "1", WIN],
        ] {
            assert!(!is_proton_game(&cmd(other)), "{other:?}");
        }
        assert!(!is_proton_game(b"") && !is_proton_game(b"\xff\xfe\0"));
    }

    #[test]
    fn the_game_and_not_the_manager_in_ps() {
        let names = ["RimWorld by Ludeon Studios", "RimWorld"];
        let find = |list: &str| game_in_ps(list, "RimWorldMac.app", &names);
        let game = "/Users/u/Library/Application Support/Steam/steamapps/common/RimWorld/RimWorldMac.app/Contents/MacOS/RimWorld by Ludeon Studios";
        let list = format!(
            "  101 Ss   /usr/libexec/launchd\n  202 S    /Applications/RimWorldModManager.app/Contents/MacOS/RimWorldModManager\n  303 Z    {game}\n  404 S    {game}\n"
        );
        // 303 has ended (a zombie); 404 is the game.
        assert_eq!(find(&list), Some(404));
        assert_eq!(find("  202 S /usr/local/bin/rimworld-mod-manager\n"), None);
        assert_eq!(find("7 S /Games/RimWorld\n"), Some(7));
    }

    #[test]
    fn cpu_time_and_memory_from_ps() {
        assert_eq!(usage_from_ps("   1:23.50   2048\n"), Some((83.5, 0, 2048 * 1024)));
        assert_eq!(usage_from_ps("   1:23,50   2048\n"), Some((83.5, 0, 2048 * 1024)));
        assert_eq!(usage_from_ps(" 1:00:00.00 10\n"), Some((3600.0, 0, 10 * 1024)));
        assert_eq!(usage_from_ps(""), None);
    }

    #[test]
    fn video_memory_of_every_kind() {
        const GB: u64 = 1024 * 1024 * 1024;
        let intel = "Graphics/Displays:\n    Radeon Pro 560X:\n      VRAM (Total): 4 GB\n    Intel UHD 630:\n      VRAM (Dynamic, Max): 1536 MB\n";
        assert_eq!(vram_from_profiler(intel), 4 * GB);
        assert_eq!(vram_from_profiler("VRAM (Total): 1,5 GB\n"), GB / 2 * 3);
        assert_eq!(vram_from_profiler("VRAM (Total): 1.5 GB\n"), GB / 2 * 3);
        assert_eq!(vram_from_profiler("VRAM (Total): 1,536 MB\n"), GB / 2 * 3);
        assert_eq!(vram_from_profiler("Apple M2:\n  Total Number of Cores: 10\n"), 0);

        assert_eq!(vram_from_nvidia_smi("8192\n6144\n"), Some(8 * GB));
        assert_eq!(vram_from_nvidia_smi("[N/A]\n"), None);

        // A hybrid laptop: 512 MB set aside for the processor's graphics, 8 GB on the card.
        assert_eq!(largest_vram(&[GB / 2], Some(8 * GB)), 8 * GB);
        assert_eq!(largest_vram(&[GB / 2, 16 * GB], Some(8 * GB)), 16 * GB);
        assert_eq!(largest_vram(&[16 * GB], None), 16 * GB);
        assert_eq!(largest_vram(&[], Some(8 * GB)), 8 * GB);
        assert_eq!(largest_vram(&[], None), 0);
    }

    #[test]
    fn the_program_of_a_bundle() {
        let plist = |value: &str| {
            format!(
                "<?xml version=\"1.0\"?>\n<plist version=\"1.0\"><dict>\n\t<key>CFBundleName</key>\n\t<string>Other</string>\n\
                 \t<key>CFBundleExecutable</key>\n\t<string>{value}</string>\n</dict></plist>"
            )
        };
        let name = |value: &str| bundle_executable_name(&plist(value));
        assert_eq!(
            name("RimWorld by Ludeon Studios").as_deref(),
            Some("RimWorld by Ludeon Studios")
        );
        assert_eq!(name("Rim &amp; World").as_deref(), Some("Rim & World"));
        for bad in ["", "../evil", "/bin/sh", ".hidden"] {
            assert_eq!(name(bad), None, "{bad}");
        }
        assert_eq!(bundle_executable_name("bplist00..."), None);
        assert_eq!(
            bundle_executable_name("<key>CFBundleExecutable</key><true/><string>No</string>"),
            None
        );

        let files = [
            (".DS_Store", true),
            ("libsteam_api.dylib", true),
            ("notes.txt", false),
            ("Game", true),
            ("RimWorld", false),
        ]
        .map(|(name, executable)| (name.to_string(), executable));
        let pick = |named, known: &[&str]| pick_bundle_executable(named, known, &files);
        assert_eq!(pick(Some("Game"), &["RimWorld"]).as_deref(), Some("Game"));
        // The plist names a file that isn't there: the known names, then what can be executed.
        assert_eq!(pick(Some("Gone"), &["RimWorld"]).as_deref(), Some("RimWorld"));
        assert_eq!(pick(None, &["Unknown"]).as_deref(), Some("Game"));
        assert_eq!(pick_bundle_executable(None, &[], &files[..3]), None);
    }
}
