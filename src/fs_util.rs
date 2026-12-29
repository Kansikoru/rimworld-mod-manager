//! File helpers shared by several modules.

use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Why a string cannot be used as a single file/folder name component.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComponentProblem {
    Empty,
    BadCharacters,
}

/// True for Windows reserved DOS device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`..`COM9`,
/// `LPT1`..`LPT9`), with or without an extension.
pub fn is_windows_reserved_name(name: &str) -> bool {
    // Windows drops spaces before the extension: "CON .txt" is the device too.
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
            | "COM¹"
            | "COM²"
            | "COM³"
            | "LPT¹"
            | "LPT²"
            | "LPT³"
            | "CONIN$"
            | "CONOUT$"
    )
}

/// Validates and normalizes a single file or folder name component:
/// trims whitespace and trailing dots/spaces until stable, rejects empty names, `.`, `..`,
/// path separators, Windows forbidden/control characters, and Windows reserved device names,
/// and verifies the result is a single `Component::Normal`.
pub fn safe_component(raw: &str) -> Result<String, ComponentProblem> {
    let name = raw.trim().trim_end_matches(|c: char| c.is_whitespace() || c == '.');
    if name.is_empty() {
        return Err(ComponentProblem::Empty);
    }
    if name == "." || name == ".." {
        return Err(ComponentProblem::BadCharacters);
    }
    if name
        .chars()
        .any(|c| matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control())
    {
        return Err(ComponentProblem::BadCharacters);
    }
    if is_windows_reserved_name(name) {
        return Err(ComponentProblem::BadCharacters);
    }
    let mut comps = Path::new(name).components();
    if !matches!((comps.next(), comps.next()), (Some(Component::Normal(_)), None)) {
        return Err(ComponentProblem::BadCharacters);
    }
    Ok(name.to_string())
}

/// Returns `root.join(name)` only when `name` is a single safe path component (never `.`,
/// `..`, empty, or containing path separators). Protects destructive operations like
/// `remove_dir_all` against path traversal.
pub fn safe_child(root: &Path, name: &str) -> Option<PathBuf> {
    let clean = safe_component(name).ok()?;
    if clean != name {
        return None;
    }
    let child = root.join(name);
    debug_assert_eq!(child.parent(), Some(root));
    Some(child)
}

const ENCODED_PREFIX: &str = "%rmm-";

/// The folder in `root` that keeps what belongs to `name`. A name that can't be a folder name
/// everywhere (`aux.mod`, `Pack.`) is encoded, so it still has a folder of its own; `None` for
/// names of nothing but dots and spaces. A folder kept under the plain name is moved over.
pub fn storage_child(root: &Path, name: &str) -> Option<PathBuf> {
    if name.chars().all(|c| c == '.' || c.is_whitespace()) {
        return None;
    }
    if !name.starts_with(ENCODED_PREFIX) {
        if let Some(child) = safe_child(root, name) {
            return Some(child);
        }
    }
    let mut encoded = String::from(ENCODED_PREFIX);
    for c in name.chars() {
        let plain = c.is_ascii_alphanumeric() || c == '-' || c == '_' || (!c.is_ascii() && !c.is_control());
        if plain && !c.is_whitespace() {
            encoded.push(c);
        } else {
            for b in c.encode_utf8(&mut [0; 4]).bytes() {
                encoded.push_str(&format!("%{b:02X}"));
            }
        }
    }
    let child = root.join(encoded);
    // Windows would read "Pack." as "Pack", and "%rmm-..." may be the encoded folder of another
    // name: neither is certain to be this name's own.
    let ambiguous = name.starts_with(ENCODED_PREFIX) || (cfg!(windows) && name.ends_with(['.', ' ']));
    if !ambiguous && !present(&child) {
        let legacy = std::fs::read_dir(root)
            .ok()
            .and_then(|dir| dir.flatten().find(|e| e.file_name() == std::ffi::OsStr::new(name)));
        if let Some(entry) = legacy {
            let _ = std::fs::rename(entry.path(), &child);
        }
    }
    Some(child)
}

/// Something is at `path`, also a dangling link or what can't be looked at.
pub fn present(path: &Path) -> bool {
    !matches!(std::fs::symlink_metadata(path), Err(e) if e.kind() == io::ErrorKind::NotFound)
}

/// Renaming `source` to `target` would replace something else (a change of letter case alone
/// is fine where both names are the same file; that depends on the disk, not on the OS).
pub fn name_taken(source: &Path, target: &Path) -> bool {
    let lower = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase());
    present(target) && !(lower(source) == lower(target) && same_path(source, target))
}

const STAGE_PREFIX: &str = ".rwmm_stage_";

/// Tells this run's stages from those an earlier run left.
fn session() -> &'static str {
    static SESSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    SESSION.get_or_init(|| {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        format!("{}-{nanos}", std::process::id())
    })
}

/// Where the stages of the folders in `root` live: beside it, so no name in it can collide.
pub fn stage_root(root: &Path) -> PathBuf {
    let mut name = root.file_name().unwrap_or_default().to_os_string();
    name.push(".staging");
    root.with_file_name(name)
}

/// Replaces the folder `dest` as a whole. The old one is only set aside, and a note in the
/// journal folder lets `recover_stages` put it back after a crash.
pub struct Stage {
    dest: PathBuf,
    work: PathBuf,
    journal: PathBuf,
}

impl Stage {
    /// `work_parent` must be on the disk of `dest`.
    pub fn new(journal_dir: &Path, work_parent: &Path, dest: &Path) -> io::Result<Self> {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let name = format!("{STAGE_PREFIX}{}-{seq}", session());
        let stage = Stage {
            dest: dest.to_path_buf(),
            work: work_parent.join(&name),
            journal: journal_dir.join(format!("{name}.json")),
        };
        let note = serde_json::to_string(&(&stage.dest, &stage.work)).map_err(io::Error::other)?;
        write_atomic(&stage.journal, note)?;
        std::fs::create_dir_all(stage.work.join("old"))?;
        Ok(stage)
    }

    /// Where the new folder is put together. Not a direct child of the Mods folder, so the
    /// game never takes it for a mod.
    pub fn new_dir(&self) -> PathBuf {
        self.work.join("new")
    }

    /// Where the replaced folder is.
    pub fn old_dir(&self) -> PathBuf {
        self.work.join("old").join(self.dest.file_name().unwrap_or_default())
    }

    pub fn set_aside(&self) -> io::Result<()> {
        match std::fs::rename(&self.dest, self.old_dir()) {
            Err(e) if e.kind() == io::ErrorKind::NotFound && !present(&self.dest) => Ok(()),
            res => res,
        }
    }

    pub fn put_back(&self) -> io::Result<()> {
        let old = self.old_dir();
        if !present(&old) {
            return Ok(());
        }
        std::fs::rename(&old, &self.dest)
            .map_err(|e| io::Error::new(e.kind(), format!("{e} (the previous copy is in {})", old.display())))
    }

    /// `new_dir` becomes `dest`; on an error the old `dest` is back.
    pub fn swap(&self) -> io::Result<()> {
        self.set_aside()?;
        if let Err(e) = std::fs::rename(self.new_dir(), &self.dest) {
            self.put_back()?;
            return Err(e);
        }
        Ok(())
    }

    /// `swap`, and the old folder goes to `trash`; when it can't, it is back in its place.
    pub fn swap_and_trash(&self, trash: &dyn Fn(&Path) -> Result<(), String>) -> Result<(), String> {
        let fail = |path: &Path, e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
        self.swap().map_err(|e| fail(&self.dest, &e))?;
        let old = self.old_dir();
        if present(&old) {
            if let Err(e) = trash(&old) {
                // A link that is gone from the Mods folder only left its files where they are.
                if present(&old) {
                    std::fs::rename(&self.dest, self.new_dir())
                        .and_then(|()| self.put_back())
                        .map_err(|undo| fail(&old, &format!("{e}; {undo}")))?;
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    pub fn discard_old(&self) {
        let _ = std::fs::remove_dir_all(self.old_dir());
    }
}

impl Drop for Stage {
    /// An old folder that could not be put back or deleted is kept, with its note.
    fn drop(&mut self) {
        if !present(&self.old_dir()) {
            let _ = std::fs::remove_dir_all(&self.work);
            if !present(&self.work) {
                let _ = std::fs::remove_file(&self.journal);
            }
        }
    }
}

/// Finishes what an earlier run was stopped in: a folder that was set aside goes back, or, when
/// its replacement is in place, to the Recycle Bin.
pub fn recover_stages(journal_dir: &Path) {
    recover_stages_with(journal_dir, &|old| crate::cleaner::move_mod_dir_to_trash(old));
}

fn recover_stages_with(journal_dir: &Path, trash: &dyn Fn(&Path) -> Result<(), String>) {
    let Ok(entries) = std::fs::read_dir(journal_dir) else {
        return;
    };
    let own = format!("{STAGE_PREFIX}{}-", session());
    for entry in entries.flatten() {
        let file = entry.file_name().to_string_lossy().to_string();
        let Some(name) = file.strip_suffix(".json") else {
            continue;
        };
        if !name.starts_with(STAGE_PREFIX) || name.starts_with(&own) {
            continue;
        }
        let note = std::fs::read_to_string(entry.path())
            .ok()
            .and_then(|text| serde_json::from_str::<(PathBuf, PathBuf)>(&text).ok());
        let Some((dest, work)) = note else { continue };
        // Another folder than the note is for, or a disk that isn't there now.
        if work.file_name() != Some(std::ffi::OsStr::new(name)) || !work.parent().is_some_and(Path::is_dir) {
            continue;
        }
        let old = work.join("old").join(dest.file_name().unwrap_or_default());
        if present(&old) {
            if present(&dest) {
                let _ = trash(&old);
            } else {
                let _ = std::fs::rename(&old, &dest);
            }
            if present(&old) {
                continue;
            }
        } else {
            // Nothing to save; another copy of the program may still be filling it.
            let age = entry.metadata().and_then(|m| m.modified()).ok();
            if !age.is_some_and(|t| t.elapsed().is_ok_and(|d| d.as_secs() > 24 * 3600)) {
                continue;
            }
        }
        let _ = std::fs::remove_dir_all(&work);
        if !present(&work) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Whether `a` and `b` refer to the same file or directory, accounting for symlinks and
/// case-insensitive filesystems.
pub fn same_path(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    if let (Ok(ma), Ok(mb)) = (std::fs::metadata(a), std::fs::metadata(b)) {
        use std::os::unix::fs::MetadataExt;
        return ma.dev() == mb.dev() && ma.ino() == mb.ino();
    }
    if let (Ok(ca), Ok(cb)) = (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        return ca == cb;
    }
    let norm = |p: &Path| {
        let key = crate::platform::path_key(p);
        if cfg!(windows) {
            key.replace('/', "\\")
        } else {
            key
        }
    };
    norm(a) == norm(b)
}

/// Resolves `path` as closely as possible even when it does not exist yet (by canonicalizing
/// its nearest existing ancestor and re-appending the remaining components).
fn resolve_for_containment(path: &Path) -> Option<PathBuf> {
    if let Ok(c) = std::fs::canonicalize(path) {
        return Some(c);
    }
    let mut missing: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = path;
    while let Some(name) = cur.file_name() {
        missing.push(name.to_os_string());
        let Some(parent) = cur.parent() else { break };
        if parent.as_os_str().is_empty() {
            let cwd = std::env::current_dir().ok()?;
            let mut base = std::fs::canonicalize(cwd).ok()?;
            for part in missing.into_iter().rev() {
                base.push(part);
            }
            return Some(base);
        }
        if let Ok(mut base) = std::fs::canonicalize(parent) {
            for part in missing.into_iter().rev() {
                base.push(part);
            }
            return Some(base);
        }
        cur = parent;
    }
    None
}

/// Writes a zip whole or not at all; `fill` gets a function that adds a file to it.
pub fn write_zip<T>(
    target: &Path,
    fill: impl FnOnce(&mut dyn FnMut(&str, &[u8]) -> Result<(), String>) -> Result<T, String>,
) -> Result<T, String> {
    let told = |e: &dyn std::fmt::Display| e.to_string();
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir).map_err(|e| told(&e))?;
    }
    let tmp = target.with_extension("zip.tmp");
    let write = || {
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&tmp).map_err(|e| told(&e))?);
        let packed = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let done = fill(&mut |name, bytes| {
            zip.start_file(name, packed).map_err(|e| told(&e))?;
            zip.write_all(bytes).map_err(|e| told(&e))
        })?;
        zip.finish().map_err(|e| told(&e))?;
        std::fs::rename(&tmp, target).map_err(|e| told(&e))?;
        Ok(done)
    };
    write().inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Writes a small file of the program's own: whole or not at all, but without waiting for the
/// disk as `write_atomic` does, since it may be written again at every key pressed.
pub fn save_json<T: serde::Serialize + ?Sized>(path: &Path, value: &T) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(value).map_err(io::Error::other)?)?;
    std::fs::rename(&tmp, path)
}

/// Writes the file through a unique temporary file next to it, flushes to disk (`sync_all`),
/// and atomically renames it into place. A crash, full disk, or concurrent writer never
/// leaves a truncated file behind.
pub fn write_atomic(path: &Path, contents: impl AsRef<[u8]>) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.{seq}.tmp", std::process::id()));
    let tmp = path.with_file_name(name);
    let write_res = (|| -> io::Result<()> {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(contents.as_ref())?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Opens a picture by what is in the file, not by its extension. Mods ship JPEGs named
/// `Preview.png` (44 of 778 previews on one PC) and the game shows them, as it reads textures by
/// their content too; `image::open` trusted the extension and failed on every one of them.
pub fn open_image(path: &Path) -> image::ImageResult<image::DynamicImage> {
    image::ImageReader::open(path)?.with_guessed_format()?.decode()
}

/// A copy that failed, and on which file or folder.
#[derive(Debug)]
pub struct CopyError {
    pub path: PathBuf,
    pub error: io::Error,
}

impl std::fmt::Display for CopyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.path.display(), self.error)
    }
}

impl From<CopyError> for io::Error {
    fn from(e: CopyError) -> Self {
        io::Error::new(e.error.kind(), e.to_string())
    }
}

/// Removes a link to a folder, not the folder it points to: a junction on Windows (removed
/// like an empty folder), a symlink elsewhere (removed like a file).
pub fn remove_dir_link(link: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        std::fs::remove_dir(link)
    }
    #[cfg(not(windows))]
    {
        std::fs::remove_file(link)
    }
}

/// Copies a folder with everything in it. The root `from` may itself be a link/junction
/// (e.g. SteamCMD's link in the Mods folder), while symlinks inside `from` are only followed
/// when they resolve inside `from` and do not form a cycle. Anything else (a link that leads
/// out or nowhere, a special file) is an error: a copy that silently lacks files would pass
/// for a whole one. Copying a directory into itself is rejected.
pub fn copy_dir(from: &Path, to: &Path) -> Result<(), CopyError> {
    let at = |path: &Path| {
        let path = path.to_path_buf();
        move |error| CopyError { path, error }
    };
    let root_real = std::fs::canonicalize(from).map_err(at(from))?;
    if let Some(to_resolved) = resolve_for_containment(to) {
        if to_resolved == root_real || to_resolved.starts_with(&root_real) {
            return Err(CopyError {
                path: to.to_path_buf(),
                error: io::Error::new(io::ErrorKind::InvalidInput, "cannot copy directory into itself"),
            });
        }
    }
    copy_dir_inner(from, to, &root_real, &mut Vec::new())
}

fn copy_dir_inner(from: &Path, to: &Path, root_real: &Path, open: &mut Vec<PathBuf>) -> Result<(), CopyError> {
    let at = |path: &Path| {
        let path = path.to_path_buf();
        move |error| CopyError { path, error }
    };
    let real = std::fs::canonicalize(from).map_err(at(from))?;
    let uncopyable = |path: &Path, why: &str| CopyError {
        path: path.to_path_buf(),
        error: io::Error::new(io::ErrorKind::Unsupported, why.to_string()),
    };
    if !real.starts_with(root_real) {
        return Err(uncopyable(from, "the link leads out of the copied folder"));
    }
    if open.contains(&real) {
        return Ok(());
    }
    open.push(real);
    std::fs::create_dir_all(to).map_err(at(to))?;
    for entry in std::fs::read_dir(from).map_err(at(from))? {
        let entry = entry.map_err(at(from))?;
        let (src, dst) = (entry.path(), to.join(entry.file_name()));
        let ft = entry.file_type().map_err(at(&src))?;
        if ft.is_symlink() {
            let target = std::fs::canonicalize(&src).map_err(at(&src))?;
            if !target.starts_with(root_real) {
                return Err(uncopyable(&src, "the link leads out of the copied folder"));
            }
            if target.is_dir() {
                copy_dir_inner(&src, &dst, root_real, open)?;
            } else if target.is_file() {
                std::fs::copy(&src, &dst).map_err(at(&src))?;
            } else {
                return Err(uncopyable(&src, "not a file or a folder"));
            }
        } else if ft.is_dir() {
            copy_dir_inner(&src, &dst, root_real, open)?;
        } else if ft.is_file() {
            std::fs::copy(&src, &dst).map_err(at(&src))?;
        } else {
            return Err(uncopyable(&src, "not a file or a folder"));
        }
    }
    open.pop();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rwmm_fs_util_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn atomic_write_replaces_the_file_and_leaves_no_temp() {
        let dir = temp("atomic");
        let file = dir.join("state.json");
        write_atomic(&file, "old").unwrap();
        write_atomic(&file, "new").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "new");
        let entries: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().collect();
        assert_eq!(entries.len(), 1, "no leftover temp files");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn safe_component_rejects_traversal_and_reserved_names() {
        assert_eq!(safe_component(".. ."), Err(ComponentProblem::Empty));
        assert_eq!(safe_component(". ."), Err(ComponentProblem::Empty));
        assert_eq!(safe_component("..."), Err(ComponentProblem::Empty));
        assert_eq!(safe_component("   "), Err(ComponentProblem::Empty));
        assert_eq!(safe_component("CON"), Err(ComponentProblem::BadCharacters));
        assert_eq!(safe_component("nul.rml"), Err(ComponentProblem::BadCharacters));
        assert_eq!(safe_component("com1"), Err(ComponentProblem::BadCharacters));
        assert_eq!(safe_component("lpt9.txt"), Err(ComponentProblem::BadCharacters));
        assert_eq!(safe_component("a/b"), Err(ComponentProblem::BadCharacters));
        assert_eq!(safe_component(r"a\b"), Err(ComponentProblem::BadCharacters));
        assert_eq!(safe_component("Pack. "), Ok("Pack".to_string()));
        assert_eq!(safe_component("Pack.new"), Ok("Pack.new".to_string()));
        assert_eq!(safe_component("Средневековье"), Ok("Средневековье".to_string()));
        assert!(safe_child(Path::new("root"), "..").is_none());
        assert!(safe_child(Path::new("root"), ".").is_none());
        assert!(safe_child(Path::new("root"), ".. .").is_none());
        assert!(safe_child(Path::new("root"), "Pack").is_some());
    }

    #[test]
    fn copy_dir_rejects_copying_into_itself() {
        let dir = temp("into_self");
        let src = dir.join("src");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("a.txt"), "hi").unwrap();
        assert!(copy_dir(&src, &src).is_err());
        assert!(copy_dir(&src, &src.join("nested").join("dst")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A link to a folder, if this system lets us make one.
    fn link_dir(target: &Path, link: &Path) -> bool {
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link).is_ok()
        }
        #[cfg(windows)]
        {
            std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .output()
                .is_ok_and(|o| o.status.success())
        }
    }

    #[test]
    fn copy_dir_fails_on_a_link_out_or_nowhere() {
        let dir = temp("link_escape");
        let outside = dir.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("a.png"), "a").unwrap();
        let src = dir.join("src");
        std::fs::create_dir_all(&src).unwrap();
        if link_dir(&outside, &src.join("Textures")) {
            let e = copy_dir(&src, &dir.join("dst")).unwrap_err();
            assert_eq!(e.path, src.join("Textures"));
            // The same link with its folder gone.
            std::fs::remove_dir_all(&outside).unwrap();
            assert!(copy_dir(&src, &dir.join("dst2")).is_err());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn names_windows_reserves() {
        for name in ["CON .txt", "com¹", "LPT³.x", "conin$", "CONOUT$"] {
            assert_eq!(safe_component(name), Err(ComponentProblem::BadCharacters), "{name}");
        }
        assert!(safe_component("console").is_ok());
    }

    #[test]
    fn every_name_has_its_own_folder() {
        let root = temp("storage");
        assert_eq!(storage_child(&root, "Pack"), Some(root.join("Pack")));
        assert_eq!(storage_child(&root, "aux.mod"), Some(root.join("%rmm-aux%2Emod")));
        let names = ["aux.mod", "Pack.", "a:b", "a/b", "%rmm-aux%2Emod", " x"];
        let folders: std::collections::HashSet<_> = names.iter().map(|n| storage_child(&root, n).unwrap()).collect();
        assert_eq!(folders.len(), names.len());
        assert!(folders.iter().all(|f| f.parent() == Some(root.as_path())));
        for bad in ["", ".", "..", ".. ."] {
            assert_eq!(storage_child(&root, bad), None);
        }
        // What was kept under the plain name moves over.
        std::fs::create_dir_all(root.join(" x")).unwrap();
        let moved = storage_child(&root, " x").unwrap();
        assert!(moved.is_dir() && !root.join(" x").exists());
        // But never the encoded folder of another name.
        std::fs::create_dir_all(root.join("%rmm-aux%2Emod")).unwrap();
        storage_child(&root, "%rmm-aux%2Emod").unwrap();
        assert!(storage_child(&root, "aux.mod").unwrap().is_dir());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_name_is_taken_by_another_file_only() {
        let dir = temp("taken");
        let (a, b) = (dir.join("Сборка.rml"), dir.join("сборка.rml"));
        std::fs::write(&a, "a").unwrap();
        assert!(!name_taken(&a, &b), "only the letter case changes");
        std::fs::write(dir.join("other.rml"), "b").unwrap();
        assert!(name_taken(&a, &dir.join("other.rml")));
        // Where case matters, the other spelling is another file.
        std::fs::write(&b, "b").unwrap();
        let two_files = std::fs::read_to_string(&a).unwrap() == "a";
        assert_eq!(name_taken(&a, &b), two_files);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_swap_puts_the_old_folder_back() {
        let dir = temp("swap");
        let (journal, dest) = (dir.join("j"), dir.join("dest"));
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("a"), "old").unwrap();
        {
            // The new folder was never made, so its rename fails.
            let stage = Stage::new(&journal, &dir, &dest).unwrap();
            assert!(stage.swap().is_err());
            assert_eq!(std::fs::read_to_string(dest.join("a")).unwrap(), "old");
        }
        assert_eq!(std::fs::read_dir(&journal).unwrap().count(), 0);
        {
            // Putting it back fails: the old folder must outlive the stage.
            let stage = Stage::new(&journal, &dir, &dest).unwrap();
            stage.set_aside().unwrap();
            std::fs::create_dir_all(dest.join("in the way")).unwrap();
            assert!(stage.put_back().is_err());
            let old = stage.old_dir();
            drop(stage);
            assert_eq!(std::fs::read_to_string(old.join("a")).unwrap(), "old");
            assert_eq!(std::fs::read_dir(&journal).unwrap().count(), 1);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_crash_between_the_renames_is_recovered() {
        let dir = temp("recover");
        let (journal, dest) = (dir.join("j"), dir.join("dest"));
        let name = format!("{STAGE_PREFIX}1-1-1");
        let work = dir.join(&name);
        let note = journal.join(format!("{name}.json"));
        let crash = || {
            std::fs::create_dir_all(work.join("old").join("dest")).unwrap();
            std::fs::write(work.join("old").join("dest").join("a"), "old").unwrap();
            write_atomic(&note, serde_json::to_string(&(&dest, &work)).unwrap()).unwrap();
        };
        let trashed = std::cell::Cell::new(0);
        let trash = |old: &Path| {
            trashed.set(trashed.get() + 1);
            std::fs::remove_dir_all(old).map_err(|e| e.to_string())
        };
        crash();
        recover_stages_with(&journal, &trash);
        assert_eq!(std::fs::read_to_string(dest.join("a")).unwrap(), "old");
        assert!(!work.exists() && !note.exists() && trashed.get() == 0);

        // The replacement was in place already: it stays.
        std::fs::write(dest.join("a"), "new").unwrap();
        crash();
        recover_stages_with(&journal, &|_| Err("no bin".into()));
        assert!(work.exists() && note.exists(), "kept until it can be binned");
        recover_stages_with(&journal, &trash);
        assert_eq!(std::fs::read_to_string(dest.join("a")).unwrap(), "new");
        assert!(!work.exists() && !note.exists() && trashed.get() == 1);

        // A stage of this run is in use.
        let stage = Stage::new(&journal, &dir, &dest).unwrap();
        stage.set_aside().unwrap();
        recover_stages_with(&journal, &trash);
        assert!(!dest.exists());
        stage.put_back().unwrap();
        drop(stage);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn folder_is_copied_with_subfolders() {
        let dir = temp("copy");
        let src = dir.join("src");
        std::fs::create_dir_all(src.join("Textures").join("Things")).unwrap();
        std::fs::write(src.join("About.xml"), "about").unwrap();
        std::fs::write(src.join("Textures").join("Things").join("a.png"), "png").unwrap();
        copy_dir(&src, &dir.join("dst")).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("dst").join("About.xml")).unwrap(),
            "about"
        );
        assert!(dir.join("dst").join("Textures").join("Things").join("a.png").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_folder_names_itself_in_the_error() {
        let dir = temp("missing");
        let gone = dir.join("gone");
        let e = copy_dir(&gone, &dir.join("dst")).unwrap_err();
        assert_eq!(e.path, gone);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A junction inside the mod that points back at the mod itself (`mklink /J`, no admin
    /// rights needed) is copied once, not forever.
    #[cfg(windows)]
    #[test]
    fn a_link_back_into_the_folder_does_not_loop() {
        let dir = temp("loop");
        let src = dir.join("src");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("About.xml"), "about").unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(src.join("self"))
            .arg(&src)
            .output()
            .is_ok_and(|o| o.status.success());
        if made {
            copy_dir(&src, &dir.join("dst")).unwrap();
            assert!(dir.join("dst").join("About.xml").exists());
            assert!(!dir.join("dst").join("self").join("self").exists());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
