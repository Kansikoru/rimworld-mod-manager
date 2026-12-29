//! Unpacking Valve's installer: a `.zip` on Windows, a `.tar.gz` elsewhere. It comes from the
//! network, so nothing in it is trusted: not its sizes, not its names, not its links.

use std::path::{Path, PathBuf};

use super::exe_path;

/// What an archive may hold, unpacked.
pub(super) struct Limits {
    pub bytes: u64,
    pub files: usize,
}

/// SteamCMD's installer has a few files of a few MB.
pub(super) const LIMITS: Limits = Limits {
    bytes: 300 * 1024 * 1024,
    files: 2000,
};

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub(crate) fn unsafe_entry(name: &str) -> String {
    format!("unsafe entry in the archive: {name:?}")
}

fn too_many_files(limits: &Limits) -> String {
    format!("more than {} files in the archive", limits.files)
}

/// An entry's path inside the folder it is unpacked into. Either slash separates (an archive
/// made on Windows may have the other one).
pub(crate) fn entry_path(name: &str) -> Result<PathBuf, String> {
    let mut path = PathBuf::new();
    for (i, part) in name.split(['/', '\\']).enumerate() {
        let absolute = i == 0 && part.is_empty();
        let device = crate::fs_util::is_windows_reserved_name(part);
        // A `:` is a drive or an alternate stream on Windows.
        if absolute || part == ".." || device || part.contains([':', '\0']) {
            return Err(unsafe_entry(name));
        }
        if !part.is_empty() && part != "." {
            path.push(part);
        }
    }
    Ok(path)
}

/// Whether a link at `path` leads to something inside: some `..` first, no more than there are
/// folders above it, then only down. (A `..` further on could follow another link, and then
/// nobody knows where it leads.)
#[cfg(any(unix, test))]
fn link_stays_inside(path: &Path, target: &str) -> bool {
    let up = target.split('/').take_while(|part| *part == "..").count();
    let above = path.components().count().saturating_sub(1);
    let down = target.split('/').skip(up).collect::<Vec<_>>().join("/");
    !target.is_empty() && up <= above && (down.is_empty() || entry_path(&down).is_ok())
}

#[cfg(windows)]
pub(super) use unpack_zip as unpack;

#[cfg(unix)]
pub(super) use unpack_tar_gz as unpack;

#[cfg(any(windows, test))]
pub(super) fn unpack_zip(bytes: &[u8], stage: &Path, limits: &Limits) -> Result<(), String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(text)?;
    if zip.len() > limits.files {
        return Err(too_many_files(limits));
    }
    let mut left = limits.bytes;
    for i in 0..zip.len() {
        let file = zip.by_index(i).map_err(text)?;
        let path = stage.join(entry_path(file.name())?);
        if file.unix_mode().is_some_and(|mode| mode & 0o170_000 == 0o120_000) {
            return Err(unsafe_entry(file.name()));
        }
        if file.is_dir() {
            std::fs::create_dir_all(&path).map_err(text)?;
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(text)?;
        }
        // What really comes out, whatever size the archive claims.
        let mut content = crate::steam_web::Limited::new(file, left);
        let mut out = std::fs::File::create_new(&path).map_err(text)?;
        left -= std::io::copy(&mut content, &mut out).map_err(text)?;
    }
    Ok(())
}

/// Run permissions are kept.
#[cfg(unix)]
pub(super) fn unpack_tar_gz(bytes: &[u8], stage: &Path, limits: &Limits) -> Result<(), String> {
    use tar::EntryType;
    // The whole stream, headers and long names included.
    let stream = crate::steam_web::Limited::new(flate2::read::GzDecoder::new(bytes), limits.bytes);
    let mut archive = tar::Archive::new(stream);
    let mut links: Vec<PathBuf> = Vec::new();
    for (i, entry) in archive.entries().map_err(text)?.enumerate() {
        let mut entry = entry.map_err(text)?;
        if i >= limits.files {
            return Err(too_many_files(limits));
        }
        let name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        let path = entry_path(&name)?;
        // Not through a link of the archive, nor in place of one.
        if path.ancestors().any(|above| links.iter().any(|link| link == above)) {
            return Err(unsafe_entry(&name));
        }
        match entry.header().entry_type() {
            EntryType::Regular | EntryType::Continuous | EntryType::Directory => {}
            EntryType::Symlink => {
                let target = entry.link_name_bytes().unwrap_or_default().into_owned();
                let inside = std::str::from_utf8(&target).is_ok_and(|target| link_stays_inside(&path, target));
                if !inside {
                    return Err(unsafe_entry(&name));
                }
                links.push(path.clone());
            }
            // Names of global headers are of no file.
            EntryType::XGlobalHeader => continue,
            // Hard links, devices, sparse files: an installer has none.
            _ => return Err(unsafe_entry(&name)),
        }
        // Of its own, it refuses what would end up outside, too.
        if !path.as_os_str().is_empty() && !entry.unpack_in(stage).map_err(text)? {
            return Err(unsafe_entry(&name));
        }
    }
    Ok(())
}

/// Unpacks into a folder next to the place, and puts the files there only when all of them
/// are unpacked; the program itself goes last: until it is there, SteamCMD is not installed.
pub(super) fn install(dir: &Path, unpack: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), String> {
    // Inside `dir`: on the same disk.
    let stage = dir.join(".rwmm_unpack");
    remove(&stage)?;
    std::fs::create_dir_all(&stage).map_err(text)?;
    let done = unpack(&stage).and_then(|()| move_in(&stage, dir));
    let _ = remove(&stage);
    done
}

/// What an interrupted unpacking left.
fn remove(stage: &Path) -> Result<(), String> {
    match std::fs::remove_dir_all(stage) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

fn move_in(stage: &Path, dir: &Path) -> Result<(), String> {
    let program = exe_path(stage);
    if !program.is_file() {
        return Err(format!("{} not found in the installer", crate::platform::STEAMCMD_EXE));
    }
    let mut files = Vec::new();
    for entry in walkdir::WalkDir::new(stage).follow_links(false) {
        let entry = entry.map_err(text)?;
        if !entry.file_type().is_dir() {
            files.push(entry.into_path());
        }
    }
    files.sort_by_key(|file| *file == program);
    for file in files {
        let target = dir.join(file.strip_prefix(stage).map_err(text)?);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(text)?;
        }
        std::fs::rename(&file, &target).map_err(text)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const SMALL: Limits = Limits {
        bytes: 100_000,
        files: 3,
    };

    /// A folder of its own for a test; `inside` is where SteamCMD goes.
    fn folder(name: &str) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("rwmm_unpack_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let inside = root.join("a").join("b");
        std::fs::create_dir_all(&inside).unwrap();
        (root, inside)
    }

    fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, content) in files {
            zip.start_file(*name, options).unwrap();
            zip.write_all(content).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn files_in(dir: &Path) -> Vec<PathBuf> {
        let all = walkdir::WalkDir::new(dir).into_iter().flatten();
        all.filter(|e| !e.file_type().is_dir()).map(|e| e.into_path()).collect()
    }

    const EXE: &str = crate::platform::STEAMCMD_EXE;

    #[test]
    fn names_that_lead_out() {
        for name in [
            "../x",
            "a/../../x",
            "a/..",
            r"..\x",
            r"a\..\x",
            "/x",
            r"\x",
            "C:/x",
            "C:x",
            "//s/x",
            "a:b",
            "NUL",
            "a/con.txt",
            "a\0b",
            "",
        ] {
            assert!(entry_path(name).is_err(), "{name:?}");
        }
        for (name, path) in [
            ("a", "a"),
            ("./a//b/", "a/b"),
            (r"a\b", "a/b"),
            ("..a/b..", "..a/b.."),
            ("./", ""),
        ] {
            assert_eq!(entry_path(name), Ok(PathBuf::from(path)), "{name:?}");
        }
    }

    #[test]
    fn links_that_lead_out() {
        let link = Path::new("f/g/link");
        for target in ["A", "A/Resources", "../x", "../../x", ".."] {
            assert!(link_stays_inside(link, target), "{target}");
        }
        for target in [
            "",
            "/etc",
            "../../../x",
            "A/../../../x",
            "../a/..",
            "C:/x",
            r"..\..\..\x",
        ] {
            assert!(!link_stays_inside(link, target), "{target}");
        }
    }

    #[test]
    fn a_zip_is_unpacked_whole_or_not_at_all() {
        let (root, dir) = folder("zip");
        let install_zip = |bytes: &[u8]| install(&dir, |stage| unpack_zip(bytes, stage, &SMALL));
        let big = vec![0u8; 60_000];
        let mut link = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        link.start_file(EXE, options).unwrap();
        link.add_symlink("link", "target", options).unwrap();
        for (what, bytes) in [
            ("a way out", zip_of(&[(EXE, b"x"), ("../evil", b"x")])),
            ("an absolute path", zip_of(&[(EXE, b"x"), ("/evil", b"x")])),
            ("the other slash", zip_of(&[(EXE, b"x"), (r"..\evil", b"x")])),
            ("a link", link.finish().unwrap().into_inner()),
            // Each fits, both don't.
            ("too big", zip_of(&[(EXE, &big), ("more", &big)])),
            ("too many", zip_of(&[(EXE, b"x"), ("1", b""), ("2", b""), ("3", b"")])),
            ("no program", zip_of(&[("other", b"x")])),
            ("no archive", b"<html>".to_vec()),
        ] {
            assert!(install_zip(&bytes).is_err(), "{what}");
            assert!(files_in(&root).is_empty(), "{what}: {:?}", files_in(&root));
        }

        // Cut off while unpacking, then again: over what is left of it and of an older one.
        std::fs::create_dir_all(dir.join(".rwmm_unpack")).unwrap();
        std::fs::write(dir.join(".rwmm_unpack").join("left"), b"x").unwrap();
        std::fs::create_dir_all(dir.join("steamapps")).unwrap();
        std::fs::write(dir.join("steamapps").join("mod"), b"mine").unwrap();
        std::fs::write(exe_path(&dir), b"old").unwrap();
        install_zip(&zip_of(&[(EXE, b"new"), ("sub/file", b"f"), ("dir/", b"")])).unwrap();
        assert_eq!(std::fs::read(exe_path(&dir)).unwrap(), b"new");
        assert_eq!(std::fs::read(dir.join("sub").join("file")).unwrap(), b"f");
        assert_eq!(std::fs::read(dir.join("steamapps").join("mod")).unwrap(), b"mine");
        assert!(!dir.join(".rwmm_unpack").exists());
        assert_eq!(files_in(&root).len(), 3);
        // A broken one later takes nothing away.
        assert!(install_zip(&zip_of(&[(EXE, b"bad"), ("../evil", b"x")])).is_err());
        assert_eq!(std::fs::read(exe_path(&dir)).unwrap(), b"new");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The program is what tells an installed SteamCMD: not there before everything else is.
    #[test]
    fn the_program_comes_last() {
        let (root, dir) = folder("last");
        // A name before the program's and one after it, each with something in its way.
        for name in ["a file", "z file"] {
            let in_the_way = dir.join(name).join("x");
            std::fs::create_dir_all(&in_the_way).unwrap();
            let bytes = zip_of(&[(EXE, b"run"), ("a file", b"a"), ("z file", b"z")]);
            assert!(install(&dir, |stage| unpack_zip(&bytes, stage, &SMALL)).is_err());
            assert!(!exe_path(&dir).exists(), "{name}");
            std::fs::remove_dir_all(dir.join(name)).unwrap();
            for left in files_in(&dir) {
                std::fs::remove_file(left).unwrap();
            }
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn a_tar_is_unpacked_whole_or_not_at_all() {
        use std::os::unix::fs::PermissionsExt;
        use tar::EntryType;
        type Entry<'a> = (EntryType, &'a str, &'a str, &'a [u8]);
        // The names are put in as they are: the crate's own setters refuse the bad ones.
        let tar_of = |entries: &[Entry]| {
            let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            let mut tar = tar::Builder::new(gz);
            for (kind, name, link, content) in entries {
                let mut header = tar::Header::new_gnu();
                header.set_entry_type(*kind);
                header.set_mode(0o755);
                header.set_size(content.len() as u64);
                let old = header.as_old_mut();
                old.name[..name.len()].copy_from_slice(name.as_bytes());
                old.linkname[..link.len()].copy_from_slice(link.as_bytes());
                header.set_cksum();
                tar.append(&header, *content).unwrap();
            }
            tar.into_inner().unwrap().finish().unwrap()
        };
        const FILE: EntryType = EntryType::Regular;
        const LINK: EntryType = EntryType::Symlink;
        let exe: Entry = (FILE, EXE, "", b"run");
        let big = vec![0u8; 60_000];
        let (root, dir) = folder("tar");
        let install_tar = |entries: &[Entry]| install(&dir, |stage| unpack_tar_gz(&tar_of(entries), stage, &SMALL));
        let cases: [(&str, &[Entry]); 9] = [
            ("a way out", &[exe, (FILE, "../evil", "", b"x")]),
            ("an absolute path", &[exe, (FILE, "/evil", "", b"x")]),
            ("a link out", &[exe, (LINK, "link", "../..", b"")]),
            ("an absolute link", &[exe, (LINK, "link", "/etc", b"")]),
            (
                "through a link",
                &[exe, (LINK, "link", ".", b""), (FILE, "link/x", "", b"x")],
            ),
            ("a hard link", &[exe, (EntryType::Link, "link", EXE, b"")]),
            ("too big", &[exe, (FILE, "1", "", &big), (FILE, "2", "", &big)]),
            (
                "too many",
                &[exe, (FILE, "1", "", b""), (FILE, "2", "", b""), (FILE, "3", "", b"")],
            ),
            ("no program", &[(FILE, "other", "", b"x")]),
        ];
        for (what, entries) in cases {
            assert!(install_tar(entries).is_err(), "{what}");
            assert!(files_in(&root).is_empty(), "{what}: {:?}", files_in(&root));
        }

        install_tar(&[
            exe,
            (FILE, "linux32/steamcmd", "", b"bin"),
            (LINK, "bin", "linux32", b""),
        ])
        .unwrap();
        let mode = std::fs::metadata(exe_path(&dir)).unwrap().permissions().mode();
        assert_eq!(mode & 0o111, 0o111, "it can be run");
        assert_eq!(std::fs::read(dir.join("bin").join("steamcmd")).unwrap(), b"bin");
        assert!(!dir.join(".rwmm_unpack").exists());
        // Again, over itself.
        install_tar(&[exe, (LINK, "bin", "linux32", b"")]).unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }
}
