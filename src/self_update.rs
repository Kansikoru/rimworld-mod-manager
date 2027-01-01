//! The program brings its own new version. It is downloaded from the GitHub release next to the
//! running file, checked against the SHA-256 published with it, and takes that file's place: a
//! running program can't be overwritten, but it can be renamed. The new one is started, and one
//! that ends at once gives the place back. The version before is kept in the data folder; nothing
//! of it stays next to the new one, whatever version that is.
//!
//! Only what the release has as one file is replaced: the exe on Windows, the AppImage on Linux.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::i18n::tr;
use crate::update_check::{current_version, parse_version, RELEASES_PAGE};

/// The argument the new program is started with, before the version it came after.
pub const UPDATED_FROM: &str = "--updated-from";
/// The argument that makes the program delete the file named after it and end.
const CLEAN_UP: &str = "--clean-up";
/// A release's file bigger than this is none of ours (the exe is about 24 MB).
const MAX_BYTES: u64 = 300 * 1024 * 1024;
/// A program that runs this long has started well.
const STARTS_WELL: Duration = Duration::from_secs(4);

/// The file of this copy of the program, if a release has one that can replace it.
pub fn own_file() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    if cfg!(windows) {
        return Some(exe);
    }
    let var = |name| std::env::var_os(name).map(PathBuf::from);
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return appimage_of(&exe, var("APPIMAGE"), var("APPDIR"));
    }
    None
}

/// The AppImage that `exe` runs from. The variables are inherited: a program started by another
/// AppImage has them too, and that one's file isn't ours.
fn appimage_of(exe: &Path, file: Option<PathBuf>, mounted: Option<PathBuf>) -> Option<PathBuf> {
    file.filter(|_| mounted.is_some_and(|dir| exe.starts_with(dir)))
}

/// The release's files for this system: the program, and the list with its SHA-256.
fn assets(tag: &str) -> (String, String) {
    let version = tag.trim_start_matches('v');
    if cfg!(windows) {
        let exe = "rimworld-mod-manager.exe";
        return (exe.into(), format!("{exe}.sha256"));
    }
    (
        format!("rimworld-mod-manager-{version}-x86_64.AppImage"),
        format!("rimworld-mod-manager-{version}-linux.sha256"),
    )
}

/// `app.exe` -> `app.exe.<what>`, in the same folder.
fn beside(file: &Path, what: &str) -> PathBuf {
    let mut name = file.file_name().unwrap_or_default().to_os_string();
    name.push(".");
    name.push(what);
    file.with_file_name(name)
}

/// Files can be made next to `file` (not in Program Files, not on a read-only disk).
pub fn can_replace(file: &Path) -> bool {
    let probe = beside(file, "test");
    let made = std::fs::File::create(&probe).is_ok();
    let _ = std::fs::remove_file(&probe);
    made
}

/// How much of the file has come.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The SHA-256 of `file` in a list of lines "<hash>  <file>".
fn listed_hash(list: &str, file: &str) -> Option<String> {
    list.lines().find_map(|line| {
        let (hash, name) = line.split_once(char::is_whitespace)?;
        let ours = name.trim().trim_start_matches('*') == file;
        (ours && hash.len() == 64).then(|| hash.to_lowercase())
    })
}

/// Downloads the program of the release `tag` next to `file`; it is there only if it is whole.
pub fn download(tag: &str, file: &Path, progress: &Progress, stop: &AtomicBool) -> Result<(), String> {
    // It becomes a part of an address.
    if parse_version(tag).is_none() || !tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '.') {
        return Err(tag.to_string());
    }
    let new = beside(file, "new");
    let done = fetch(
        &format!("{RELEASES_PAGE}/download/{tag}"),
        &assets(tag),
        &new,
        progress,
        stop,
    );
    if done.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    done
}

fn fetch(
    base: &str,
    (program, list): &(String, String),
    to: &Path,
    progress: &Progress,
    stop: &AtomicBool,
) -> Result<(), String> {
    // No limit on the whole time: the file is big, and a line may be slow.
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(30))
        .build();
    let get = |name: &str| {
        let answer = agent.get(&format!("{base}/{name}")).call();
        answer.map_err(|e| match e {
            ureq::Error::Status(code, _) => format!("GitHub: HTTP {code} ({name})"),
            ureq::Error::Transport(e) => format!("GitHub: {}", e.kind()),
        })
    };
    let list = get(list)?.into_string().map_err(|e| e.to_string())?;
    let expected = listed_hash(&list, program).ok_or_else(broken)?;

    let answer = get(program)?;
    let size = answer.header("Content-Length").and_then(|n| n.parse().ok());
    progress.total.store(size.unwrap_or(0), Ordering::Relaxed);
    let mut from = answer.into_reader().take(MAX_BYTES);
    let mut file = std::fs::File::create(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf = vec![0; 64 * 1024];
    let mut done = 0;
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(tr!("Отменено", "Cancelled", "已取消").to_string());
        }
        let n = from.read(&mut buf).map_err(|e| format!("GitHub: {e}"))?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        file.write_all(&buf[..n])
            .map_err(|e| format!("{}: {e}", to.display()))?;
        done += n as u64;
        progress.done.store(done, Ordering::Relaxed);
    }
    file.sync_all().map_err(|e| e.to_string())?;
    if hex(hash.finish().as_ref()) != expected {
        return Err(broken());
    }
    Ok(())
}

fn broken() -> String {
    tr!(
        "Скачанный файл не совпал с опубликованным: он не дошёл целиком или был изменён по дороге",
        "The downloaded file isn't the published one: it came incomplete or was changed on the way",
        "下载的文件与发布的不一致：可能不完整，或在途中被修改"
    )
    .to_string()
}

/// Where the version before is kept: `<data>/previous_version/<version>/<file>`.
pub fn previous_dir() -> PathBuf {
    crate::game_install::manager_data_dir().join("previous_version")
}

/// The kept version and its file.
pub fn previous(dir: &Path) -> Option<(String, PathBuf)> {
    std::fs::read_dir(dir).ok()?.flatten().find_map(|entry| {
        let version = entry.file_name().into_string().ok()?;
        parse_version(&version)?;
        let file = std::fs::read_dir(entry.path()).ok()?.flatten().next()?.path();
        file.is_file().then_some((version, file))
    })
}

/// Keeps `file`, which is of this `version`, in place of what was kept before.
fn keep(file: &Path, version: &str, dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let coming = dir.join("coming");
    let _ = std::fs::remove_dir_all(&coming);
    std::fs::create_dir(&coming)?;
    std::fs::copy(file, coming.join(file.file_name().unwrap_or_default()))?;
    // Copied whole: now the one before may go.
    if let Some((before, _)) = previous(dir) {
        std::fs::remove_dir_all(dir.join(before))?;
    }
    // A folder left without its file would be in the way.
    let place = dir.join(version);
    let _ = std::fs::remove_dir_all(&place);
    std::fs::rename(&coming, place)
}

/// Puts the kept version next to `file`, as `download` does with a new one.
pub fn bring_back(kept: &Path, file: &Path) -> Result<(), String> {
    let new = beside(file, "new");
    std::fs::copy(kept, &new)
        .map(|_| ())
        .map_err(|e| format!("{}: {e}", new.display()))
}

/// Puts the new file, which is ready next to `file`, in its place. The old one stays as
/// `<file>.old`: while it runs it can't be deleted.
fn swap(file: &Path) -> std::io::Result<()> {
    let (new, old) = (beside(file, "new"), beside(file, "old"));
    // It has to be a program too.
    #[cfg(unix)]
    std::fs::set_permissions(&new, std::fs::metadata(file)?.permissions())?;
    let _ = std::fs::remove_file(&old);
    std::fs::rename(file, &old)?;
    std::fs::rename(&new, file).inspect_err(|_| {
        let _ = std::fs::rename(&old, file);
    })
}

/// Replaces `file` by the one that is ready next to it and starts it. After an error the old
/// one is in its place again.
pub fn install(file: &Path, kept_in: &Path) -> Result<(), String> {
    install_as(file, kept_in, current_version(), STARTS_WELL)
}

fn install_as(file: &Path, kept_in: &Path, version: &str, starts_well: Duration) -> Result<(), String> {
    let told = |e: std::io::Error| format!("{}: {e}", file.display());
    keep(file, version, kept_in).map_err(told)?;
    swap(file).map_err(told)?;
    let error = match std::process::Command::new(file).args([UPDATED_FROM, version]).spawn() {
        Ok(mut child) => {
            let started = Instant::now();
            loop {
                match child.try_wait() {
                    Ok(None) if started.elapsed() < starts_well => std::thread::sleep(Duration::from_millis(100)),
                    Ok(Some(status)) => {
                        break tr!(
                            "Новая версия сразу закрылась ({})",
                            "The new version ended at once ({})",
                            "新版本立即退出（{}）",
                            status
                        )
                    }
                    _ => {
                        crate::platform::reap_when_done(child);
                        remove_old(file, kept_in);
                        return Ok(());
                    }
                }
            }
        }
        Err(e) => e.to_string(),
    };
    let _ = std::fs::remove_file(file);
    std::fs::rename(beside(file, "old"), file).map_err(told)?;
    Err(error)
}

/// Deletes the old file, which is this very program. Windows doesn't let a running one go: there
/// its kept copy waits for it to end. The new version can't be asked, it may be an earlier one.
fn remove_old(file: &Path, kept_in: &Path) {
    let old = beside(file, "old");
    if std::fs::remove_file(&old).is_ok() {
        return;
    }
    if let Some((_, kept)) = previous(kept_in) {
        let _ = std::process::Command::new(kept).arg(CLEAN_UP).arg(old).spawn();
    }
}

/// Removes what an update that was broken off has left next to `file`.
pub fn clean_up(file: &Path) {
    let _ = std::fs::remove_file(beside(file, "new"));
    delete_when_free(&beside(file, "old"));
}

/// Deletes a file as soon as the program that runs from it has ended.
fn delete_when_free(file: &Path) {
    for _ in 0..120 {
        if !file.exists() || std::fs::remove_file(file).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Started by `remove_old`: does its work. False: this is an ordinary start.
pub fn cleaned_up() -> bool {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_none_or(|a| a != CLEAN_UP) {
        return false;
    }
    let file = args.next().map(PathBuf::from);
    // Only what an update leaves.
    if let Some(file) = file.filter(|f| f.extension().is_some_and(|e| e == "old")) {
        delete_when_free(&file);
    }
    true
}

/// The version this program was started after, by an update or by going back.
pub fn updated_from() -> Option<String> {
    let mut args = std::env::args().skip(1);
    args.find(|a| a == UPDATED_FROM)?;
    args.next().filter(|v| parse_version(v).is_some())
}

/// What is new in the release `tag`, in the language of the interface (background thread). From the
/// list of changes of that version: the API has it too, but answers only 60 times an hour for
/// everyone behind one address (a provider, a VPN).
pub fn notes(tag: &str, russian: bool) -> Result<String, String> {
    let url = format!("https://raw.githubusercontent.com/Kansikoru/rimworld-mod-manager/{tag}/CHANGELOG.md");
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).build();
    let answer = agent.get(&url).call().map_err(|e| match e {
        ureq::Error::Status(code, _) => format!("HTTP {code}"),
        ureq::Error::Transport(e) => e.kind().to_string(),
    })?;
    let changes = answer.into_string().map_err(|e| e.to_string())?;
    let ours = changes_of(&changes, tag).ok_or_else(|| {
        tr!(
            "описания этой версии нет",
            "this version has no description",
            "此版本没有说明"
        )
    })?;
    Ok(notes_in(&ours, russian))
}

/// The part of CHANGELOG.md about the version `tag`.
fn changes_of(changes: &str, tag: &str) -> Option<String> {
    let changes = changes.replace('\r', "");
    let (_, rest) = changes.split_once(&format!("## [{tag}]"))?;
    let (_, rest) = rest.split_once('\n')?;
    let part = rest.split("\n## [").next()?.trim();
    (!part.is_empty()).then(|| part.to_string())
}

/// The notes are written in English, then in Russian; the link to all changes isn't for reading.
fn notes_in(body: &str, russian: bool) -> String {
    let body = body.replace('\r', "");
    let parts: Vec<&str> = body
        .split("\n\n")
        .map(str::trim)
        .filter(|p| !p.is_empty() && !p.starts_with("[Full changelog") && !p.starts_with("<!--"))
        .collect();
    // By most of its letters: a button or a mod may be named in the other language.
    let is_russian = |p: &str| {
        let letters = p.chars().filter(|c| c.is_alphabetic());
        let (own, all) = letters.fold((0, 0), |(own, all), c| (own + usize::from(!c.is_ascii()), all + 1));
        own * 2 > all
    };
    let ours = |p: &&&str| is_russian(p) == russian;
    let mut chosen: Vec<&str> = parts.iter().filter(ours).copied().collect();
    if chosen.is_empty() {
        chosen = parts;
    }
    chosen.join("\n\n").replace("**", "")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rwmm_self_update_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A server that has these files, for as long as the test runs.
    fn serve(files: Vec<(&'static str, Vec<u8>)>) -> String {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", server.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in server.incoming() {
                let mut stream = stream.unwrap();
                let mut asked = [0; 1024];
                let n = stream.read(&mut asked).unwrap();
                let asked = String::from_utf8_lossy(&asked[..n]).into_owned();
                let name = asked.split(' ').nth(1).unwrap().trim_start_matches('/').to_string();
                let found = files.iter().find(|(file, _)| *file == name);
                let (code, body) = found.map_or(("404 Not Found", &[][..]), |(_, body)| ("200 OK", body));
                let head = format!(
                    "HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(body));
            }
        });
        address
    }

    const HELLO: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

    #[test]
    fn only_the_published_file_is_taken() {
        let dir = temp_dir("fetch");
        let to = dir.join("app.exe.new");
        let names = ("app.exe".to_string(), "app.exe.sha256".to_string());
        let (progress, stop) = (Progress::default(), AtomicBool::new(false));
        let list = format!("{}  other.exe\n{}  app.exe\r\n", "0".repeat(64), HELLO.to_uppercase());
        let get = |files| fetch(&serve(files), &names, &to, &progress, &stop);

        get(vec![
            ("app.exe", b"hello".to_vec()),
            ("app.exe.sha256", list.clone().into()),
        ])
        .unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"hello");
        let load = |n: &AtomicU64| n.load(Ordering::Relaxed);
        assert_eq!((load(&progress.done), load(&progress.total)), (5, 5));

        let error = get(vec![
            ("app.exe", b"hell0".to_vec()),
            ("app.exe.sha256", list.clone().into()),
        ]);
        assert_eq!(error, Err(broken()));
        assert_eq!(
            get(vec![
                ("app.exe", b"hello".to_vec()),
                ("app.exe.sha256", "no list".into())
            ]),
            Err(broken())
        );
        assert!(get(vec![("app.exe", b"hello".to_vec())]).unwrap_err().contains("404"));
        stop.store(true, Ordering::Relaxed);
        assert!(get(vec![("app.exe", b"hello".to_vec()), ("app.exe.sha256", list.into())]).is_err());
        // Never a part of an address.
        for tag in ["v1.0-x/../../y", "latest", "v2.2.8?x"] {
            assert!(download(tag, &dir.join("app.exe"), &progress, &stop).is_err(), "{tag}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_appimage_of_another_program_is_left_alone() {
        let (file, dir) = (
            Some(PathBuf::from("/home/me/app.AppImage")),
            Some("/tmp/.mount_app".into()),
        );
        let ours = Path::new("/tmp/.mount_app/usr/bin/rimworld-mod-manager");
        assert_eq!(appimage_of(ours, file.clone(), dir.clone()), file);
        assert_eq!(
            appimage_of(Path::new("/usr/bin/rimworld-mod-manager"), file.clone(), dir),
            None
        );
        assert_eq!(appimage_of(ours, file, None), None);
    }

    /// A program that ends at once, or (not on Windows) runs for some seconds.
    fn program(seconds: u32) -> Vec<u8> {
        if cfg!(windows) {
            let name = "where.exe";
            return std::fs::read(
                Path::new(&std::env::var("SystemRoot").unwrap())
                    .join("System32")
                    .join(name),
            )
            .unwrap();
        }
        format!("#!/bin/sh\nsleep {seconds}\n").into_bytes()
    }

    #[test]
    fn a_version_that_ends_at_once_gives_the_place_back() {
        let dir = temp_dir("install");
        let kept = dir.join("kept");
        let file = dir.join(format!("app{}", std::env::consts::EXE_SUFFIX));
        let put = |path: &Path, bytes: &[u8]| {
            std::fs::write(path, bytes).unwrap();
            #[cfg(unix)]
            std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        };
        put(&file, b"version one");
        put(&beside(&file, "new"), &program(0));
        // Long enough for a busy computer to start and end it; no longer than that is waited.
        let error = install_as(&file, &kept, "1.0.0", Duration::from_secs(60)).unwrap_err();
        assert_eq!(std::fs::read(&file).unwrap(), b"version one", "{error}");
        assert!(!beside(&file, "old").exists() && !beside(&file, "new").exists());

        // Nothing to put there: nothing moved.
        assert!(install_as(&file, &kept, "1.0.0", Duration::from_secs(5)).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"version one");
        assert_eq!(previous(&kept).unwrap().0, "1.0.0");

        if cfg!(unix) {
            put(&beside(&file, "new"), &program(2));
            install_as(&file, &kept, "1.0.0", Duration::from_millis(500)).unwrap();
            assert_eq!(std::fs::read(&file).unwrap(), program(2));
            assert!(!beside(&file, "old").exists(), "nothing of the old one is left");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_version_before_is_kept_and_comes_back() {
        let dir = temp_dir("keep");
        let (kept, file) = (dir.join("kept"), dir.join("app.exe"));
        assert_eq!(previous(&kept), None);
        for (version, text) in [("2.2.6", "six"), ("2.2.7", "seven")] {
            std::fs::write(&file, text).unwrap();
            keep(&file, version, &kept).unwrap();
        }
        let (version, before) = previous(&kept).unwrap();
        assert_eq!(
            (version.as_str(), std::fs::read_to_string(&before).unwrap()),
            ("2.2.7", "seven".into())
        );
        assert_eq!(std::fs::read_dir(&kept).unwrap().count(), 1, "only one is kept");
        // Somebody deleted the file, but not its folder.
        std::fs::remove_file(&before).unwrap();
        assert_eq!(previous(&kept), None);
        keep(&file, "2.2.7", &kept).unwrap();

        std::fs::write(&file, "eight").unwrap();
        bring_back(&before, &file).unwrap();
        swap(&file).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "seven");
        assert_eq!(std::fs::read_to_string(beside(&file, "old")).unwrap(), "eight");
        clean_up(&file);
        assert!(!beside(&file, "old").exists());
        assert!(can_replace(&file) && !can_replace(&dir.join("no such folder/app.exe")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_notes_are_shown_in_one_language() {
        let body =
            "New **button** («Да»).\r\n\r\nНовая **кнопка** (OK).\r\n\r\n[Full changelog / Все изменения](https://x)";
        assert_eq!(notes_in(body, true), "Новая кнопка (OK).");
        assert_eq!(notes_in(body, false), "New button («Да»).");
        assert_eq!(notes_in("Only English.", true), "Only English.");
        assert_eq!(notes_in("", true), "");
    }

    #[test]
    fn the_notes_of_a_version_are_found_in_the_list_of_changes() {
        let changes = "# History\r\n\r\n## [v2.4.1](https://x)\r\n\r\nNewer.\r\n\r\n## [v2.4](https://x)\r\n\r\nOne.\r\n\r\nTwo.\r\n\r\n## [v2.3](https://x)\r\n\r\nOlder.\r\n";
        assert_eq!(changes_of(changes, "v2.4").unwrap(), "One.\n\nTwo.");
        assert_eq!(changes_of(changes, "v2.3").unwrap(), "Older.");
        assert!(changes_of(changes, "v2.5").is_none());
        // The program's own list: this version is in it, in both languages.
        let own = changes_of(include_str!("../CHANGELOG.md"), concat!("v", env!("CARGO_PKG_VERSION"))).unwrap();
        assert!(notes_in(&own, true) != notes_in(&own, false));
    }
}
