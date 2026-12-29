//! Installing a mod from a folder, a `.zip` or a `.7z` dropped on the window: a quick look whether it is a
//! mod (only About.xml is read), then a copy in the game's Mods folder.

use std::io::Read;
use std::path::{Path, PathBuf};

use crate::fs_util::Stage;
use crate::i18n::tr;

/// How deep below what was dropped a mod is looked for: an archive often has a folder in a folder.
const DEPTH: usize = 3;
/// Folders looked into before giving up: someone may drop a whole disk.
const MAX_FOLDERS: usize = 3000;
const MAX_ABOUT_BYTES: u64 = 4 * 1024 * 1024;
/// More than any mod: a `.zip` made to fill the disk stops here.
const MAX_UNPACKED: u64 = 20 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
    Folder(PathBuf),
    /// `root`: the mod's folder inside, with a `/` at the end; empty when it is the archive itself.
    Archive {
        file: PathBuf,
        root: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundMod {
    pub package_id: String,
    pub name: String,
    /// The name its folder has there.
    folder: String,
    source: Source,
}

/// The mods in what was dropped, or why there are none.
pub fn look(path: &Path) -> Result<Vec<FoundMod>, String> {
    let shown = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .to_string();
    let found = if path.is_dir() {
        look_in_folder(path)
    } else if is_7z(path) || path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
        look_in_archive(path).map_err(|e| format!("{shown}: {e}"))?
    } else {
        return Err(tr!(
            "{}: нужна папка мода, .zip или .7z",
            "{}: a mod's folder, a .zip or a .7z is needed",
            "{}：需要模组文件夹、.zip 或 .7z",
            shown
        ));
    };
    if found.is_empty() {
        return Err(tr!(
            "{}: это не мод, внутри нет About/About.xml",
            "{}: not a mod, there is no About/About.xml inside",
            "{}：不是模组，其中没有 About/About.xml",
            shown
        ));
    }
    Ok(found)
}

/// `None`: no mod's About.xml, or the game's own content.
fn found_mod(about: &[u8], folder: String, source: Source) -> Option<FoundMod> {
    let (package_id, name) = crate::scanner::about_identity(&String::from_utf8_lossy(about), &folder)?;
    let official = crate::models::is_protected_package_id(&package_id);
    (!official).then_some(FoundMod {
        package_id,
        name,
        folder,
        source,
    })
}

fn look_in_folder(path: &Path) -> Vec<FoundMod> {
    let mut found = Vec::new();
    let mut level = vec![path.to_path_buf()];
    let mut seen = 0;
    for _ in 0..=DEPTH {
        let mut below = Vec::new();
        for dir in level {
            seen += 1;
            if seen > MAX_FOLDERS {
                return found;
            }
            if let Some(about) = crate::scanner::about_xml(&dir) {
                let folder = dir.file_name().unwrap_or_default().to_string_lossy().to_string();
                let text = std::fs::read(about).unwrap_or_default();
                found.extend(found_mod(&text, folder, Source::Folder(dir)));
                // What is inside a mod belongs to it.
                continue;
            }
            let inside = std::fs::read_dir(&dir).into_iter().flatten().flatten();
            below.extend(inside.map(|e| e.path()).filter(|p| p.is_dir()));
        }
        level = below;
    }
    found
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn open_zip(file: &Path) -> Result<zip::ZipArchive<std::io::BufReader<std::fs::File>>, String> {
    let file = std::fs::File::open(file).map_err(text)?;
    zip::ZipArchive::new(std::io::BufReader::new(file)).map_err(text)
}

fn open_7z(file: &Path) -> Result<sevenz_rust2::ArchiveReader<std::io::BufReader<std::fs::File>>, String> {
    let file = std::io::BufReader::new(std::fs::File::open(file).map_err(text)?);
    sevenz_rust2::ArchiveReader::new(file, sevenz_rust2::Password::empty()).map_err(text)
}

fn is_7z(file: &Path) -> bool {
    file.extension().is_some_and(|e| e.eq_ignore_ascii_case("7z"))
}

/// The folders of the mods in an archive, by the names of its files; each with the number of its
/// About.xml.
fn roots<'a>(names: impl Iterator<Item = &'a str>) -> Vec<(String, usize)> {
    const ABOUT: &str = "about/about.xml";
    let mut found: Vec<(String, usize)> = names
        .enumerate()
        .filter_map(|(i, name)| {
            let name = name.replace('\\', "/");
            let start = name.len().checked_sub(ABOUT.len())?;
            let is_about = name.get(start..)?.eq_ignore_ascii_case(ABOUT);
            let root = name.get(..start)?;
            let whole = root.is_empty() || root.ends_with('/');
            let near = root.matches('/').count() <= DEPTH && !root.starts_with("__MACOSX/");
            (is_about && whole && near).then(|| (root.to_string(), i))
        })
        .collect();
    // An About.xml inside another mod belongs to it.
    found.sort_by_key(|(root, _)| root.len());
    let mut mods: Vec<(String, usize)> = Vec::new();
    for (root, i) in found {
        if !mods.iter().any(|(outer, _)| root.starts_with(outer.as_str())) {
            mods.push((root, i));
        }
    }
    mods
}

/// Only the list of names is read, whatever the archive's size, and the About.xml files.
fn look_in_archive(file: &Path) -> Result<Vec<FoundMod>, String> {
    let read = |entry: &mut dyn Read| -> std::io::Result<Vec<u8>> {
        let mut about = Vec::new();
        entry.take(MAX_ABOUT_BYTES).read_to_end(&mut about)?;
        Ok(about)
    };
    let mut abouts: Vec<(String, Vec<u8>)> = Vec::new();
    if is_7z(file) {
        let mut archive = open_7z(file)?;
        let names: Vec<String> = archive.archive().files.iter().map(|f| f.name.clone()).collect();
        for (root, i) in roots(names.iter().map(String::as_str)) {
            if archive.archive().files[i].size > MAX_ABOUT_BYTES {
                continue;
            }
            // Files are packed together there: everything before it is unpacked, to nowhere.
            abouts.push((root, archive.read_file(&names[i]).map_err(text)?));
        }
    } else {
        let mut zip = open_zip(file)?;
        let mods = roots((0..zip.len()).map(|i| zip.name_for_index(i).unwrap_or_default()));
        for (root, i) in mods {
            abouts.push((root, read(&mut zip.by_index(i).map_err(text)?).map_err(text)?));
        }
    }
    let found = abouts.into_iter().filter_map(|(root, about)| {
        let own = root.trim_end_matches('/').rsplit('/').next();
        let stem = || file.file_stem().unwrap_or_default().to_string_lossy().to_string();
        let folder = own.filter(|name| !name.is_empty()).map_or_else(stem, str::to_string);
        let file = file.to_path_buf();
        found_mod(&about, folder, Source::Archive { file, root })
    });
    Ok(found.collect())
}

impl FoundMod {
    /// It lies in `mods_dir` already.
    pub fn is_in(&self, mods_dir: &Path) -> bool {
        match &self.source {
            Source::Folder(dir) => dir
                .parent()
                .is_some_and(|parent| crate::fs_util::same_path(parent, mods_dir)),
            Source::Archive { .. } => false,
        }
    }

    /// Copies or unpacks the mod into `mods_dir` (blocking). `replace`: the folder there that it
    /// takes the place of; that one goes to the Recycle Bin, and is back if anything fails.
    pub fn install(&self, mods_dir: &Path, replace: Option<&Path>) -> Result<PathBuf, String> {
        self.install_with(mods_dir, replace, &crate::mod_versions::journal_dir(), &|old| {
            crate::cleaner::move_mod_dir_to_trash(old)
        })
    }

    fn install_with(
        &self,
        mods_dir: &Path,
        replace: Option<&Path>,
        journal: &Path,
        trash: &dyn Fn(&Path) -> Result<(), String>,
    ) -> Result<PathBuf, String> {
        std::fs::create_dir_all(mods_dir).map_err(|e| format!("{}: {e}", mods_dir.display()))?;
        // A folder named by its Workshop ID keeps that name: it tells where the mod is from.
        let own = if crate::modlists::is_workshop_id(&self.folder) {
            &self.folder
        } else {
            &self.name
        };
        let dest = replace.map_or_else(|| free_place(mods_dir, own), Path::to_path_buf);
        let stage = Stage::new(journal, mods_dir, &dest).map_err(|e| format!("{}: {e}", dest.display()))?;
        let fresh = stage.new_dir();
        match &self.source {
            Source::Folder(dir) => crate::fs_util::copy_dir(dir, &fresh).map_err(|e| e.to_string())?,
            Source::Archive { file, root } => unpack(file, root, &fresh)?,
        }
        stage.swap_and_trash(trash)?;
        Ok(dest)
    }
}

/// "Name", "Name (2)", ... whichever is not there yet.
fn free_place(mods_dir: &Path, name: &str) -> PathBuf {
    let base = crate::freeze::folder_name(name);
    let names = std::iter::once(base.clone()).chain((2..).map(|n| format!("{base} ({n})")));
    let mut places = names.map(|name| mods_dir.join(name));
    places.find(|p| !crate::fs_util::present(p)).unwrap_or_default()
}

/// Where the folder `root` of an archive goes. Nothing in it is trusted: not its sizes, not its
/// names, not its links.
struct Unpacking<'a> {
    root: &'a str,
    to: &'a Path,
    /// Bytes that may still come out.
    left: u64,
}

impl Unpacking<'_> {
    fn put(&mut self, name: &str, folder: bool, unix_mode: Option<u32>, content: impl Read) -> Result<(), String> {
        let name = name.replace('\\', "/");
        let Some(inside) = name.strip_prefix(self.root).filter(|inside| !inside.is_empty()) else {
            return Ok(());
        };
        if unix_mode.is_some_and(|mode| mode & 0o170_000 == 0o120_000) {
            return Err(crate::steamcmd::unpack::unsafe_entry(&name));
        }
        let path = self.to.join(crate::steamcmd::unpack::entry_path(inside)?);
        let failed = |e: std::io::Error| format!("{name}: {e}");
        // A folder made by an archiver that writes `\` isn't marked as one.
        if folder || inside.ends_with('/') {
            return std::fs::create_dir_all(&path).map_err(failed);
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(failed)?;
        }
        let mut content = crate::steam_web::Limited::new(content, self.left);
        let mut out = std::fs::File::create_new(&path).map_err(failed)?;
        self.left -= std::io::copy(&mut content, &mut out).map_err(failed)?;
        Ok(())
    }
}

fn unpack(file: &Path, root: &str, to: &Path) -> Result<(), String> {
    let left = MAX_UNPACKED;
    let mut unpacking = Unpacking { root, to, left };
    if !is_7z(file) {
        let mut zip = open_zip(file)?;
        for i in 0..zip.len() {
            let entry = zip.by_index(i).map_err(text)?;
            let (name, folder, mode) = (entry.name().to_string(), entry.is_dir(), entry.unix_mode());
            unpacking.put(&name, folder, mode, entry)?;
        }
        return Ok(());
    }
    let mut problem = None;
    let done = open_7z(file)?.for_each_entries(|entry, content| {
        // "No" only skips a block: the next one is offered all the same.
        if problem.is_some() {
            return Ok(false);
        }
        // The upper half is the Unix mode, where the archiver has marked it so.
        let attributes = entry.windows_attributes;
        let mode = (attributes & 0x8000 != 0).then_some(attributes >> 16);
        problem = unpacking.put(&entry.name, entry.is_directory, mode, content).err();
        Ok(problem.is_none())
    });
    match problem {
        Some(problem) => Err(problem),
        None => done.map_err(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rwmm_install_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn about(id: &str, name: &str) -> String {
        format!("<ModMetaData><packageId>{id}</packageId><name>{name}</name></ModMetaData>")
    }

    fn folder(dir: &Path, id: &str, name: &str) {
        std::fs::create_dir_all(dir.join("About")).unwrap();
        std::fs::create_dir_all(dir.join("Defs")).unwrap();
        std::fs::write(dir.join("About/About.xml"), about(id, name)).unwrap();
        std::fs::write(dir.join("Defs/a.xml"), "<Defs/>").unwrap();
    }

    fn zip_of(path: &Path, files: &[(&str, &str)]) {
        let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        for (name, text) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    fn ids(found: &[FoundMod]) -> Vec<&str> {
        found.iter().map(|m| m.package_id.as_str()).collect()
    }

    #[test]
    fn a_mod_is_told_from_anything_else() {
        let dir = temp("look");
        folder(&dir.join("one"), "a.one", "One");
        // A mod inside a mod is part of it; two folders deep is still found.
        folder(&dir.join("one/Extra"), "a.extra", "Extra");
        folder(&dir.join("pack/inner/two"), "a.two", "Two");
        folder(&dir.join("Core"), "Ludeon.RimWorld", "Core");
        std::fs::create_dir_all(dir.join("photos")).unwrap();
        std::fs::write(dir.join("photos/a.png"), "x").unwrap();
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        assert_eq!(ids(&look(&dir.join("one")).unwrap()), ["a.one"]);
        assert_eq!(
            ids(&look(&dir).unwrap()),
            ["a.one", "a.two"],
            "the game's own is left out"
        );
        for other in ["photos", "notes.txt", "Core", "missing"] {
            assert!(look(&dir.join(other)).unwrap_err().contains(other), "{other}");
        }
        // An About.xml that is no mod's.
        std::fs::create_dir_all(dir.join("photos/About")).unwrap();
        std::fs::write(dir.join("photos/About/About.xml"), "<html/>").unwrap();
        assert!(look(&dir.join("photos")).is_err());

        let zip = dir.join("My mod.ZIP");
        zip_of(
            &zip,
            &[("About/About.xml", &about("z.flat", "Flat")), ("Defs/a.xml", "")],
        );
        assert_eq!(ids(&look(&zip).unwrap()), ["z.flat"]);
        zip_of(
            &zip,
            &[
                ("repo-main\\about\\About.xml", &about("z.git", "Git")),
                ("repo-main\\Sub/About/About.xml", &about("z.sub", "Sub")),
                ("__MACOSX/repo-main/About/About.xml", "junk"),
                ("other/NotAbout/About.xml", "junk"),
            ],
        );
        assert_eq!(ids(&look(&zip).unwrap()), ["z.git"]);
        std::fs::write(&zip, "not an archive").unwrap();
        assert!(look(&zip).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_mod_is_put_into_the_mods_folder_and_takes_the_place_of_the_old_one() {
        let dir = temp("put");
        let (mods, journal, bin) = (dir.join("Mods"), dir.join("journal"), dir.join("bin"));
        std::fs::create_dir_all(&bin).unwrap();
        let trash = |old: &Path| std::fs::rename(old, bin.join("old")).map_err(|e| e.to_string());
        let put = |path: &Path, replace: Option<&Path>, trash: &dyn Fn(&Path) -> Result<(), String>| {
            look(path).unwrap()[0].install_with(&mods, replace, &journal, trash)
        };
        folder(&dir.join("src"), "a.one", "One: the best?");
        let first = put(&dir.join("src"), None, &trash).unwrap();
        assert_eq!(first, mods.join("One_ the best_"));
        assert!(
            first.join("Defs/a.xml").is_file() && dir.join("src/Defs/a.xml").is_file(),
            "a copy"
        );
        // Another mod of that name gets a folder of its own; a Workshop ID stays the name.
        assert_eq!(
            put(&dir.join("src"), None, &trash).unwrap(),
            mods.join("One_ the best_ (2)")
        );
        folder(&dir.join("2009463077"), "a.ws", "Workshop one");
        assert_eq!(
            put(&dir.join("2009463077"), None, &trash).unwrap(),
            mods.join("2009463077")
        );

        let zip = dir.join("new.zip");
        let new = about("a.one", "One");
        zip_of(
            &zip,
            &[
                ("m/About/About.xml", &new),
                ("m/New/b.xml", "new"),
                ("readme.txt", "outside"),
            ],
        );
        // The Recycle Bin refuses: everything is as it was.
        assert!(put(&zip, Some(&first), &|_| Err("no bin".into())).is_err());
        assert!(first.join("Defs/a.xml").is_file() && !first.join("New").exists());
        assert_eq!(put(&zip, Some(&first), &trash).unwrap(), first);
        assert_eq!(std::fs::read_to_string(first.join("New/b.xml")).unwrap(), "new");
        assert!(!first.join("Defs").exists() && !first.join("readme.txt").exists());
        assert!(
            bin.join("old/Defs/a.xml").is_file(),
            "the old one is in the Recycle Bin"
        );

        // A .7z: a folder with a Russian name, an empty file and an empty folder.
        let packed = dir.join("packed");
        folder(&packed.join("Мой мод"), "z.seven", "Seven");
        std::fs::write(packed.join("Мой мод/Defs/empty.txt"), "").unwrap();
        std::fs::create_dir_all(packed.join("Мой мод/Empty")).unwrap();
        std::fs::write(packed.join("readme.txt"), "outside").unwrap();
        let seven = dir.join("mod.7z");
        sevenz_rust2::compress_to_path(&packed, &seven).unwrap();
        let from_7z = put(&seven, None, &trash).unwrap();
        assert_eq!(from_7z, mods.join("Seven"));
        assert_eq!(std::fs::read_to_string(from_7z.join("Defs/a.xml")).unwrap(), "<Defs/>");
        assert!(from_7z.join("Defs/empty.txt").is_file() && from_7z.join("Empty").is_dir());
        assert!(!from_7z.join("readme.txt").exists());

        // Something wrong in the middle: what comes after it doesn't make the mod whole.
        let broken = dir.join("broken.7z");
        let mut writer = sevenz_rust2::ArchiveWriter::create(&broken).unwrap();
        let its = std::fs::read(from_7z.join("About/About.xml")).unwrap();
        for (name, bytes) in [
            ("About/About.xml", &its[..]),
            ("a/../../x.txt", b"x"),
            ("Defs/b.xml", b"b"),
        ] {
            let entry = sevenz_rust2::ArchiveEntry::new_file(name);
            writer.push_archive_entry(entry, Some(bytes)).unwrap();
        }
        writer.finish().unwrap();
        assert!(put(&broken, Some(&from_7z), &trash).is_err());
        assert!(from_7z.join("Defs/a.xml").is_file(), "the old one is still there");

        // Out of its folder: nothing of it is installed.
        zip_of(
            &zip,
            &[("About/About.xml", &about("a.evil", "Evil")), ("../../evil.txt", "x")],
        );
        assert!(put(&zip, None, &trash).is_err());
        assert!(!mods.join("Evil").exists() && !dir.join("evil.txt").exists());
        let left: Vec<_> = std::fs::read_dir(&mods)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(left.len(), 4, "{left:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A real folder or archive: `RWMM_MOD=<path> cargo test --lib live_look -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_look_and_install() {
        let path = PathBuf::from(std::env::var("RWMM_MOD").unwrap());
        let dir = temp("live");
        let began = std::time::Instant::now();
        let found = look(&path).unwrap();
        println!("{found:?} in {:?}", began.elapsed());
        let began = std::time::Instant::now();
        let put = found[0].install_with(&dir.join("Mods"), None, &dir.join("journal"), &|_| Ok(()));
        let put = put.unwrap();
        let files = walkdir::WalkDir::new(&put)
            .into_iter()
            .flatten()
            .filter(|e| e.file_type().is_file());
        println!(
            "{} with {} files in {:?}",
            put.display(),
            files.count(),
            began.elapsed()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
