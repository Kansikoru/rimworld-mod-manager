use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::i18n::tr;
use crate::models::ModInfo;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OptimizeScope {
    #[default]
    AllInstalled,
    ActiveOnly,
    SelectedOnly,
}

/// Texture dimension ceiling (V1). Textures exceeding this dimension along width or height
/// are downscaled preserving aspect ratio and rounded to multiples of 4 for block compression.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MaxTextureSize {
    #[default]
    #[serde(rename = "none")]
    NoLimit,
    #[serde(rename = "2048")]
    S2048,
    #[serde(rename = "1024")]
    S1024,
    #[serde(rename = "512")]
    S512,
}

impl MaxTextureSize {
    pub fn pixels(self) -> Option<u32> {
        match self {
            Self::NoLimit => None,
            Self::S2048 => Some(2048),
            Self::S1024 => Some(1024),
            Self::S512 => Some(512),
        }
    }
}

// Messages
/// Result of a finished conversion run.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct OptimizationSummary {
    pub bc7: usize,
    pub bc1: usize,
    /// Left as PNG: side not a multiple of 4, or too small.
    pub skipped: usize,
    pub errors: usize,
    /// Sources moved to the backup folder.
    pub sources_backed_up: usize,
    /// DDS files not made by this tool (author's or left by an old version) — untouched.
    pub foreign_dds: usize,
    /// Our DDS that were already up to date.
    pub up_to_date: usize,
    /// Our DDS removed: a mod update made the picture one that stays PNG.
    pub outdated: usize,
}

/// Messages sent from the optimizer worker thread to the UI.
pub enum OptimizationMsg {
    /// Progress update: (done, total, skipped, current_file)
    Progress {
        done: usize,
        total: usize,
        skipped: usize,
        current_file: String,
    },
    /// Single file error (non-fatal, processing continues)
    FileError(String),
    /// Optimization finished
    Done(OptimizationSummary),
    /// Optimization was cancelled by user
    Cancelled,
}

// Texture Scanning
/// Check whether a path contains a directory named "textures" (case-insensitive)
pub fn is_in_textures_folder(path: &Path) -> bool {
    path.components().any(|c| {
        c.as_os_str()
            .to_str()
            .map(|s| s.eq_ignore_ascii_case("textures"))
            .unwrap_or(false)
    })
}

/// Check whether a path is inside an About/ folder.
pub fn is_in_about_folder(path: &Path) -> bool {
    path.components().any(|c| {
        c.as_os_str()
            .to_str()
            .map(|s| s.eq_ignore_ascii_case("about"))
            .unwrap_or(false)
    })
}

/// Check whether a path is inside a dangerous folder (UI, GUI, Icons, Defs, Pawn).
pub fn is_in_dangerous_folder(path: &Path) -> bool {
    path.components().any(|c| {
        c.as_os_str()
            .to_str()
            .map(|s| {
                let lower = s.to_ascii_lowercase();
                matches!(
                    lower.as_str(),
                    "ui" | "gui" | "icons" | "defs" | "pawn" | "pawns" | "hair" | "heads" | "bodies" | "apparel"
                )
            })
            .unwrap_or(false)
    })
}

/// Walk a mod directory and collect all candidate texture files (PNG/JPG inside any Textures folder).
/// Skips non-texture directories for high performance.
fn walk_mod_textures(mod_dir: &Path) -> impl Iterator<Item = PathBuf> {
    WalkDir::new(mod_dir)
        .into_iter()
        .filter_entry(|entry| {
            if entry.file_type().is_dir() {
                let name = entry.file_name().to_string_lossy().to_lowercase();
                name != "assemblies"
                    && name != "source"
                    && name != ".git"
                    && name != "languages"
                    && name != "defs"
                    && name != "patches"
                    && name != "about"
            } else {
                true
            }
        })
        .filter_map(|e| e.ok())
        .filter(|entry| {
            if !entry.file_type().is_file() {
                return false;
            }
            let path = entry.path();
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
            if ext != "png" && ext != "jpg" && ext != "jpeg" {
                return false;
            }
            is_in_textures_folder(path) && !is_in_about_folder(path) && !is_in_dangerous_folder(path)
        })
        .map(|entry| entry.into_path())
}

// Single File Conversion
/// Options for converting one texture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ConvertOptions {
    /// Store the picture flipped vertically: needed on RimWorld 1.7, which draws DDS upside
    /// down; not on 1.6 (like ToDDS). Chosen from the game version, see `engine_wants_flipped`.
    pub flip_vertical: bool,
    /// Maximum texture side (width or height). Larger textures are downscaled preserving
    /// aspect ratio (and rounded to multiples of 4 for block compression).
    pub max_size: Option<u32>,
}

/// Textures smaller than this on both sides are left as PNG: no gain, only risk.
pub const MIN_TEXTURE_SIDE: u32 = 64;

/// Compute target dimensions for a texture with maximum side limit,
/// preserving aspect ratio and rounding both sides to multiples of 4 (required by BC compression).
pub fn target_dimensions(w: u32, h: u32, max_side: Option<u32>) -> (u32, u32) {
    let Some(max_s) = max_side else {
        return (w, h);
    };
    if w <= max_s && h <= max_s {
        return (w, h);
    }
    // Scale factor so that max(w, h) fits within max_s
    let scale = (max_s as f64) / (w.max(h) as f64);
    let new_w = (w as f64 * scale).round() as u32;
    let new_h = (h as f64 * scale).round() as u32;

    // Round to nearest multiple of 4, minimum 4, never exceeding max_s
    let round_m4 = |v: u32| -> u32 {
        let rem = v % 4;
        let rounded = if rem < 2 { v - rem } else { v + (4 - rem) };
        rounded.clamp(4, max_s)
    };

    (round_m4(new_w), round_m4(new_h))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConvertOutcome {
    /// BC7 (texture has transparency) with mipmaps.
    Bc7,
    /// BC1 (fully opaque, half the size of BC7) with mipmaps.
    Bc1,
    /// Not converted: a side is not a multiple of 4 (block compression needs 4x4 blocks).
    /// The texture is never stretched — it stays PNG.
    SkippedSize,
    /// Not converted: smaller than MIN_TEXTURE_SIDE on both sides.
    SkippedSmall,
}

/// Picks the DDS format: BC7 when any pixel is transparent, BC1 otherwise.
pub fn choose_format(rgba: &image::RgbaImage) -> image_dds::ImageFormat {
    if rgba.pixels().any(|p| p.0[3] < 255) {
        image_dds::ImageFormat::BC7RgbaUnorm
    } else {
        image_dds::ImageFormat::BC1RgbaUnorm
    }
}

/// BC1 with a DX10 extended header -> classic "DXT1" header that every loader understands.
/// BC7 has no classic FourCC, so its DX10 header stays.
fn legacy_dxt1_header(mut dds_bytes: Vec<u8>) -> Vec<u8> {
    if dds_bytes.len() >= 148 && &dds_bytes[84..88] == b"DX10" {
        dds_bytes[84..88].copy_from_slice(b"DXT1");
        let mut fixed = Vec::with_capacity(dds_bytes.len() - 20);
        fixed.extend_from_slice(&dds_bytes[0..128]);
        fixed.extend_from_slice(&dds_bytes[148..]);
        return fixed;
    }
    dds_bytes
}

/// Converts one PNG/JPG to DDS next to it, the way ToDDS does it:
/// BC7 (with alpha) or BC1 (opaque), full mipmap chain, original size, no flip unless asked.
pub fn optimize_single_texture(source: &Path, opts: ConvertOptions) -> Result<ConvertOutcome, String> {
    encode_texture(source, &source.with_extension("dds"), opts)
}

/// Why a picture of this size is left as PNG, if it is.
fn stays_png(w: u32, h: u32, max_size: Option<u32>) -> Option<ConvertOutcome> {
    if w < MIN_TEXTURE_SIDE && h < MIN_TEXTURE_SIDE {
        return Some(ConvertOutcome::SkippedSmall);
    }
    let (w, h) = target_dimensions(w, h, max_size);
    (w % 4 != 0 || h % 4 != 0).then_some(ConvertOutcome::SkippedSize)
}

/// Encodes `source` into `dds_path` (which may live elsewhere, e.g. when the source was moved
/// to the backup folder).
pub fn encode_texture(source: &Path, dds_path: &Path, opts: ConvertOptions) -> Result<ConvertOutcome, String> {
    let mut img = image::open(source).map_err(|e| format!("{}: {}", source.display(), e))?;

    let (w, h) = (img.width(), img.height());
    if let Some(skipped) = stays_png(w, h, opts.max_size) {
        return Ok(skipped);
    }

    let (target_w, target_h) = target_dimensions(w, h, opts.max_size);
    if target_w != w || target_h != h {
        img = img.resize_exact(target_w, target_h, image::imageops::FilterType::Lanczos3);
    }

    if opts.flip_vertical {
        img = img.flipv();
    }

    let rgba = img.to_rgba8();
    let format = choose_format(&rgba);

    let dds = image_dds::dds_from_image(
        &rgba,
        format,
        image_dds::Quality::Normal,
        image_dds::Mipmaps::GeneratedAutomatic,
    )
    .map_err(|e| format!("{}: encode error: {}", source.display(), e))?;

    let mut dds_bytes = Vec::new();
    dds.write(&mut dds_bytes)
        .map_err(|e| format!("{}: buffer write error: {}", source.display(), e))?;

    let outcome = if format == image_dds::ImageFormat::BC1RgbaUnorm {
        dds_bytes = legacy_dxt1_header(dds_bytes);
        ConvertOutcome::Bc1
    } else {
        ConvertOutcome::Bc7
    };

    // Write to a temp file and rename: a cancelled or crashed run never leaves a truncated .dds
    // (a truncated file would look "newer than the PNG" and be loaded by the game). The temp
    // file's name is each write's own: two threads never write into one file.
    if !dds_path.parent().is_some_and(Path::is_dir) {
        // Removed meanwhile (a mod being updated or deleted): not made again for one DDS.
        return Err(format!("{}: the folder is gone", dds_path.display()));
    }
    crate::fs_util::write_atomic(dds_path, &dds_bytes)
        .map_err(|e| format!("{}: write error: {}", dds_path.display(), e))?;

    Ok(outcome)
}

// Manifest & source backups
/// One DDS created by the optimizer. `backup` is where the source PNG/JPG was moved, if it was.
/// `source_fp` is the source file's "size:mtime" at conversion time: when a mod update changes
/// the PNG, the fingerprint differs and the DDS is re-encoded instead of shadowing the new art.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestEntry {
    pub dds: PathBuf,
    pub source: PathBuf,
    pub backup: Option<PathBuf>,
    pub source_fp: Option<String>,
    /// The picture is stored flipped vertically. `None`: written before this was logged
    /// (those were made without flipping).
    pub flipped: Option<bool>,
    /// The maximum texture dimension applied at encoding time, if any.
    pub max_size: Option<u32>,
    /// What the DDS has in it (`content_fingerprint`). `None`: written before this was logged.
    pub dds_fp: Option<String>,
}

impl ManifestEntry {
    /// The DDS is stored the other way up than the installed game expects.
    pub fn wrong_orientation(&self, want_flipped: bool) -> bool {
        self.flipped.unwrap_or(false) != want_flipped
    }

    /// Whether the DDS on disk is still the one made here: a mod update may have put the author's
    /// own in its place, and that one is not ours to change. `None`: nobody can tell.
    fn dds_is_ours(&self) -> Option<bool> {
        let logged = self.dds_fp.as_ref()?;
        Some(content_fingerprint(&self.dds)? == *logged)
    }

    /// The same where it isn't logged: made long before the picture that came with an update
    /// (the author's own would have come with it).
    fn dds_is_older_than_its_picture(&self) -> bool {
        const ONE_UPDATE: Duration = Duration::from_secs(10 * 60);
        let modified = |path: &Path| std::fs::metadata(path).and_then(|m| m.modified()).ok();
        let (Some(dds), Some(source)) = (modified(&self.dds), modified(&self.source)) else {
            return false;
        };
        source.duration_since(dds).is_ok_and(|later| later > ONE_UPDATE)
    }

    /// The DDS would come out another size with the requested max_size. A texture smaller
    /// than both limits stays as it is: changing the setting does not re-encode it.
    pub fn wrong_max_size(&self, source: &Path, wanted_max_size: Option<u32>) -> bool {
        if self.max_size == wanted_max_size {
            return false;
        }
        match image::image_dimensions(source) {
            Ok((w, h)) => target_dimensions(w, h, self.max_size) != target_dimensions(w, h, wanted_max_size),
            Err(_) => true,
        }
    }
}

/// RimWorld 1.6 reads DDS the same way up as the PNG; 1.7 (Waylith) draws them upside down,
/// so on 1.7 the picture has to be stored flipped.
pub fn engine_wants_flipped(engine: crate::game_install::GameEngine) -> bool {
    engine == crate::game_install::GameEngine::Waylith
}

/// "size:hash" of what a file has in it (FNV-1a), whenever it was written.
fn content_fingerprint(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, b| {
        (hash ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    });
    Some(format!("{}:{hash:016x}", bytes.len()))
}

/// "size:mtime_secs" of a file.
pub fn source_fingerprint(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    let secs = meta
        .modified()
        .ok()?
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()?
        .as_secs();
    Some(format!("{}:{}", meta.len(), secs))
}

/// A path as a map key (lower case where the file system ignores case).
fn path_key(p: &Path) -> String {
    crate::platform::path_key(p)
}

/// Manifest as a map by DDS path (the latest entry wins).
pub fn manifest_index(entries: Vec<ManifestEntry>) -> HashMap<String, ManifestEntry> {
    entries.into_iter().map(|e| (path_key(&e.dds), e)).collect()
}

/// Adds or replaces entries (by DDS path) and rewrites the manifest without duplicates.
pub fn merge_manifest(path: &Path, new_entries: &[ManifestEntry]) -> std::io::Result<()> {
    update_manifest(path, new_entries, &HashSet::new())
}

/// `merge_manifest` that also takes entries out (`dropped`: `path_key` of their DDS).
fn update_manifest(path: &Path, new_entries: &[ManifestEntry], dropped: &HashSet<String>) -> std::io::Result<()> {
    if new_entries.is_empty() && dropped.is_empty() {
        return Ok(());
    }
    let mut index = manifest_index(try_read_manifest(path)?);
    index.retain(|key, _| !dropped.contains(key));
    for e in new_entries {
        index.insert(path_key(&e.dds), e.clone());
    }
    let mut all: Vec<ManifestEntry> = index.into_values().collect();
    all.sort_by(|a, b| a.dds.cmp(&b.dds));
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    write_manifest(path, &all)
}

/// Puts a picture back into its place from the backup, if it isn't there.
fn put_picture_back(entry: &ManifestEntry) -> Result<(), String> {
    if entry.source.is_file() {
        return Ok(());
    }
    let backup = entry.backup.as_deref().filter(|b| b.is_file());
    let backup = backup.ok_or_else(|| format!("{}: source image not found", entry.dds.display()))?;
    move_file(backup, &entry.source).map_err(|e| format!("{}: {}", entry.source.display(), e))
}

/// Removes a DDS whose picture now stays PNG: it would go on showing the old one. The picture
/// must be in its place first (from the backup if need be), so the mod keeps a texture. `false`:
/// the DDS is the mod author's (or may be) and stays; it is nothing for the log any more.
fn drop_outdated_dds(entry: &ManifestEntry) -> Result<bool, String> {
    put_picture_back(entry)?;
    let is_there = entry.dds.is_file();
    let ours = || {
        let known = entry.dds_is_ours();
        known.unwrap_or_else(|| entry.dds_is_older_than_its_picture())
    };
    if is_there && !ours() {
        return Ok(false);
    }
    match std::fs::remove_file(&entry.dds) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {}", entry.dds.display(), e)),
        _ => Ok(true),
    }
}

/// A picture was not converted: our DDS of it, made before a mod update, goes, and so does its
/// place in the log (added to `dropped`). Whether a DDS went.
fn settle_skipped(
    source: &Path,
    manifest: &HashMap<String, ManifestEntry>,
    dropped: &std::sync::Mutex<HashSet<String>>,
) -> Result<bool, String> {
    let key = path_key(&source.with_extension("dds"));
    let Some(entry) = manifest.get(&key) else {
        return Ok(false);
    };
    let removed = drop_outdated_dds(entry)?;
    dropped.lock().unwrap_or_else(|e| e.into_inner()).insert(key);
    Ok(removed)
}

// Planning
/// What a conversion run would do.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TexturePlan {
    /// No DDS yet, or our DDS is stale (source changed), or "force" for our DDS.
    pub to_convert: Vec<PathBuf>,
    /// Our DDS exists and matches its source.
    pub up_to_date: usize,
    /// A DDS exists that this tool did not make (shipped by the mod author, or left by an old
    /// version before the manifest existed). Never overwritten; "Rollback" cleans old ones.
    pub foreign_dds: usize,
    /// Sources that share one DDS name (`icon.png` + `icon.jpg` -> `icon.dds`). Left alone:
    /// converting one would change which picture the game shows, and both would race for
    /// the same file.
    pub same_name: usize,
}

/// `want_flipped`: the way up the installed game needs (see `engine_wants_flipped`); our DDS
/// stored the other way up are re-encoded like stale ones.
pub fn plan_textures(
    mod_dirs: &[PathBuf],
    force: bool,
    want_flipped: bool,
    want_max_size: Option<u32>,
    manifest: &HashMap<String, ManifestEntry>,
) -> TexturePlan {
    let mut plan = TexturePlan::default();
    for mod_dir in mod_dirs {
        // Sources grouped by the DDS they would become, in the order they were found.
        let mut groups: Vec<Vec<PathBuf>> = Vec::new();
        let mut group_of: HashMap<String, usize> = HashMap::new();
        for path in walk_mod_textures(mod_dir) {
            let key = path_key(&path.with_extension("dds"));
            match group_of.get(&key) {
                Some(&i) => groups[i].push(path),
                None => {
                    group_of.insert(key, groups.len());
                    groups.push(vec![path]);
                }
            }
        }
        for group in groups {
            if group.len() > 1 {
                plan.same_name += group.len();
                continue;
            }
            let Some(path) = group.into_iter().next() else { continue };
            let dds = path.with_extension("dds");
            if !dds.exists() {
                plan.to_convert.push(path);
                continue;
            }
            match manifest.get(&path_key(&dds)) {
                Some(entry) => {
                    let fresh = entry.source_fp.is_some()
                        && entry.source_fp == source_fingerprint(&path)
                        && !entry.wrong_orientation(want_flipped)
                        && !entry.wrong_max_size(&path, want_max_size);
                    if force || !fresh {
                        plan.to_convert.push(path);
                    } else {
                        plan.up_to_date += 1;
                    }
                }
                None => plan.foreign_dds += 1,
            }
        }
    }
    plan
}

/// How many DDS files from the manifest are on disk and stored the wrong way up for the
/// installed game (e.g. made for 1.6, now played on 1.7).
pub fn count_wrong_orientation(manifest: &Path, want_flipped: bool) -> usize {
    manifest_index(read_manifest(manifest))
        .values()
        .filter(|e| e.wrong_orientation(want_flipped) && e.dds.is_file())
        .count()
}

/// Which way up a DDS stores its picture compared with the source image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    AsSource,
    Flipped,
    /// The picture is the same both ways (symmetric or flat), and the DDS shows it: there is
    /// nothing to turn.
    Symmetric,
    /// No telling: hardly any difference, or the DDS is of another picture.
    Unclear,
}

/// A pixel as it is seen: the color under full transparency is not (and the encoder is free
/// to change it), while the alpha of a one-color picture is its whole shape.
fn seen(p: &image::Rgba<u8>) -> [u8; 4] {
    let [r, g, b, a] = p.0;
    let shown = |c: u8| (u16::from(c) * u16::from(a) / 255) as u8;
    [shown(r), shown(g), shown(b), a]
}

/// How much two pictures of one size differ, over all four channels (0..255).
fn mean_abs_diff(a: &image::RgbaImage, b: &image::RgbaImage) -> f64 {
    let mut sum = 0u64;
    for (p, q) in a.pixels().zip(b.pixels()) {
        let (p, q) = (seen(p), seen(q));
        sum += (0..4).map(|c| u64::from(p[c].abs_diff(q[c]))).sum::<u64>();
    }
    sum as f64 / (a.width() as f64 * a.height() as f64 * 4.0).max(1.0)
}

/// The same upside down, but for the rounding of a resize.
fn is_symmetric(img: &image::RgbaImage) -> bool {
    let (w, h) = img.dimensions();
    (0..h / 2).all(|y| {
        (0..w).all(|x| {
            let (top, bottom) = (seen(img.get_pixel(x, y)), seen(img.get_pixel(x, h - 1 - y)));
            (0..4).all(|c| top[c].abs_diff(bottom[c]) <= 2)
        })
    })
}

/// What compression alone changes is far below this.
const SAME_PICTURE_DIFF: f64 = 16.0;

/// Compares a decoded DDS with its source (of the same size).
pub fn compare_orientation(decoded: &image::RgbaImage, source: &image::RgbaImage) -> Orientation {
    let same = mean_abs_diff(decoded, source);
    let flipped = mean_abs_diff(decoded, &image::imageops::flip_vertical(source));
    if same <= SAME_PICTURE_DIFF && is_symmetric(source) {
        Orientation::Symmetric
    } else if same * 2.0 < flipped {
        Orientation::AsSource
    } else if flipped * 2.0 < same {
        Orientation::Flipped
    } else {
        Orientation::Unclear
    }
}

/// Decodes the top mip of `dds` and compares it with `source`.
pub fn detect_orientation(dds: &Path, source: &Path) -> Result<Orientation, String> {
    let file = std::fs::File::open(dds).map_err(|e| format!("{}: {}", dds.display(), e))?;
    let dds_file = image_dds::ddsfile::Dds::read(file).map_err(|e| format!("{}: {}", dds.display(), e))?;
    let decoded = image_dds::image_from_dds(&dds_file, 0).map_err(|e| format!("{}: {}", dds.display(), e))?;
    let mut src = image::open(source)
        .map_err(|e| format!("{}: {}", source.display(), e))?
        .to_rgba8();
    // A DDS made smaller (`max_size`): the source the way it was made smaller then.
    let (w, h) = decoded.dimensions();
    if src.dimensions() != (w, h) {
        src = image::imageops::resize(&src, w, h, image::imageops::FilterType::Lanczos3);
    }
    Ok(compare_orientation(&decoded, &src))
}

/// Result of "Flip textures".
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct OrientationSummary {
    /// Re-encoded the other way up.
    pub fixed: usize,
    /// Already the right way up, or the same both ways (only the log was updated).
    pub already_ok: usize,
    /// DDS removed: their pictures stay PNG since a mod update.
    pub outdated: usize,
    /// Could not be read or written: the log is left as it was, they stay to be fixed.
    pub errors: usize,
    pub cancelled: bool,
}

/// What became of one DDS in the pass.
enum Turned {
    /// Re-encoded; the fingerprint of the source it was made from, if that is in its place.
    Fixed(Option<String>),
    AlreadyOk,
    Outdated,
    /// The mod author's own DDS in the place of ours: left alone, and no longer in the log.
    NotOurs,
}

/// Puts one DDS the right way up. Where the way up can't be told it is simply made again from
/// its source: after that it is known. Errors are errors, nothing is assumed about them.
fn turn_dds(e: &ManifestEntry, want_flipped: bool) -> Result<Turned, String> {
    if e.dds_is_ours() == Some(false) {
        put_picture_back(e)?;
        return Ok(Turned::NotOurs);
    }
    let drop_it = || {
        Ok(if drop_outdated_dds(e)? {
            Turned::Outdated
        } else {
            Turned::NotOurs
        })
    };
    // The source is next to the DDS, or in the backup folder if it was moved there.
    let in_place = e.source.is_file();
    let source = if in_place {
        e.source.as_path()
    } else {
        let backup = e.backup.as_deref().filter(|b| b.is_file());
        backup.ok_or_else(|| format!("{}: source image not found", e.dds.display()))?
    };
    let (w, h) = image::image_dimensions(source).map_err(|err| format!("{}: {}", source.display(), err))?;
    if stays_png(w, h, e.max_size).is_some() {
        return drop_it();
    }
    match detect_orientation(&e.dds, source)? {
        Orientation::Symmetric => return Ok(Turned::AlreadyOk),
        Orientation::AsSource if !want_flipped => return Ok(Turned::AlreadyOk),
        Orientation::Flipped if want_flipped => return Ok(Turned::AlreadyOk),
        Orientation::AsSource | Orientation::Flipped | Orientation::Unclear => {}
    }
    let source_fp = if in_place {
        source_fingerprint(source)
    } else {
        e.source_fp.clone()
    };
    let opts = ConvertOptions {
        flip_vertical: want_flipped,
        max_size: e.max_size,
    };
    match encode_texture(source, &e.dds, opts)? {
        ConvertOutcome::Bc7 | ConvertOutcome::Bc1 => Ok(Turned::Fixed(source_fp)),
        ConvertOutcome::SkippedSize | ConvertOutcome::SkippedSmall => drop_it(),
    }
}

pub enum OrientationMsg {
    Progress {
        done: usize,
        total: usize,
        current_file: String,
    },
    Done(OrientationSummary),
}

/// "Flip textures": for every logged DDS not known to be the right way up for the game,
/// compares it with its source and re-encodes it the right way up if needed. Background.
pub fn fix_orientation_async(
    want_flipped: bool,
    max_threads: usize,
    tx: mpsc::Sender<OrientationMsg>,
    stop: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        let summary = fix_orientation_with_manifest(&manifest_path(), want_flipped, max_threads, &tx, &stop);
        let _ = tx.send(OrientationMsg::Done(summary));
    });
}

pub fn fix_orientation_with_manifest(
    manifest: &Path,
    want_flipped: bool,
    max_threads: usize,
    tx: &mpsc::Sender<OrientationMsg>,
    stop: &AtomicBool,
) -> OrientationSummary {
    use std::sync::atomic::AtomicUsize;
    let Ok(entries) = try_read_manifest(manifest) else {
        return OrientationSummary {
            errors: 1,
            ..Default::default()
        };
    };
    // Each DDS once, by its last entry: two threads on one file would undo each other's work.
    let mut todo: Vec<ManifestEntry> = manifest_index(entries)
        .into_values()
        .filter(|e| e.flipped != Some(want_flipped) && e.dds.is_file())
        .collect();
    todo.sort_by(|a, b| a.dds.cmp(&b.dds));
    let total = todo.len();
    let done = AtomicUsize::new(0);
    let fixed = AtomicUsize::new(0);
    let already_ok = AtomicUsize::new(0);
    let errors = AtomicUsize::new(0);
    let outdated = AtomicUsize::new(0);
    let updated = std::sync::Mutex::new(Vec::new());
    let dropped = std::sync::Mutex::new(HashSet::new());

    let work = || {
        todo.par_iter().for_each(|e| {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| turn_dds(e, want_flipped)));
            let record = |source_fp: Option<String>, dds_fp: Option<String>| {
                let entry = ManifestEntry {
                    flipped: Some(want_flipped),
                    source_fp,
                    dds_fp,
                    ..e.clone()
                };
                updated.lock().unwrap_or_else(|e| e.into_inner()).push(entry);
            };
            match result {
                Ok(Ok(Turned::Fixed(source_fp))) => {
                    fixed.fetch_add(1, Ordering::Relaxed);
                    record(source_fp, content_fingerprint(&e.dds));
                }
                Ok(Ok(Turned::AlreadyOk)) => {
                    already_ok.fetch_add(1, Ordering::Relaxed);
                    record(e.source_fp.clone(), e.dds_fp.clone());
                }
                Ok(Ok(turned @ (Turned::Outdated | Turned::NotOurs))) => {
                    if matches!(turned, Turned::Outdated) {
                        outdated.fetch_add(1, Ordering::Relaxed);
                    }
                    let mut dropped = dropped.lock().unwrap_or_else(|e| e.into_inner());
                    dropped.insert(path_key(&e.dds));
                }
                Ok(Err(_)) | Err(_) => {
                    errors.fetch_add(1, Ordering::Relaxed);
                }
            }
            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            if n.is_multiple_of(10) || n == total {
                let current_file = e
                    .dds
                    .file_name()
                    .map(|f| f.to_string_lossy().to_string())
                    .unwrap_or_default();
                let _ = tx.send(OrientationMsg::Progress {
                    done: n,
                    total,
                    current_file,
                });
            }
        });
    };
    match rayon::ThreadPoolBuilder::new()
        .num_threads(max_threads.clamp(1, total_system_threads()))
        .build()
    {
        Ok(pool) => pool.install(work),
        Err(_) => work(),
    }

    // Record the new orientation, also after a cancel (what was done stays done).
    let updated = updated.into_inner().unwrap_or_else(|e| e.into_inner());
    let dropped = dropped.into_inner().unwrap_or_else(|e| e.into_inner());
    if update_manifest(manifest, &updated, &dropped).is_err() {
        errors.fetch_add(1, Ordering::Relaxed);
    }
    OrientationSummary {
        fixed: fixed.load(Ordering::Relaxed),
        already_ok: already_ok.load(Ordering::Relaxed),
        outdated: outdated.load(Ordering::Relaxed),
        errors: errors.load(Ordering::Relaxed),
        cancelled: stop.load(Ordering::Relaxed),
    }
}

/// `%LOCALAPPDATA%\RimWorldModManager\dds_manifest.tsv`: every DDS this tool created.
pub fn manifest_path() -> PathBuf {
    crate::game_install::manager_data_dir().join("dds_manifest.tsv")
}

/// The log, or nothing when it can't be read: only for showing. Whoever writes the log back
/// or decides by it reads it with `try_read_manifest`.
pub fn read_manifest(path: &Path) -> Vec<ManifestEntry> {
    try_read_manifest(path).unwrap_or_default()
}

/// The log; empty only when there is no such file.
fn try_read_manifest(path: &Path) -> std::io::Result<Vec<ManifestEntry>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let entries = text
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\t');
            let dds = parts.next()?.trim();
            let source = parts.next()?.trim();
            let backup = parts.next().map(str::trim).filter(|s| !s.is_empty());
            let source_fp = parts.next().map(str::trim).filter(|s| !s.is_empty());
            let flipped = match parts.next().map(str::trim) {
                Some("1") => Some(true),
                Some("0") => Some(false),
                _ => None,
            };
            let max_size = parts.next().map(str::trim).and_then(|s| s.parse::<u32>().ok());
            let dds_fp = parts.next().map(str::trim).filter(|s| !s.is_empty());
            if dds.is_empty() || source.is_empty() {
                return None;
            }
            Some(ManifestEntry {
                dds: PathBuf::from(dds),
                source: PathBuf::from(source),
                backup: backup.map(PathBuf::from),
                source_fp: source_fp.map(str::to_string),
                flipped,
                max_size,
                dds_fp: dds_fp.map(str::to_string),
            })
        })
        .collect();
    Ok(entries)
}

fn manifest_line(e: &ManifestEntry) -> String {
    format!(
        "{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
        e.dds.display(),
        e.source.display(),
        e.backup.as_ref().map(|b| b.display().to_string()).unwrap_or_default(),
        e.source_fp.clone().unwrap_or_default(),
        match e.flipped {
            Some(true) => "1",
            Some(false) => "0",
            None => "",
        },
        e.max_size.map(|s| s.to_string()).unwrap_or_default(),
        e.dds_fp.as_deref().unwrap_or_default()
    )
}

pub fn append_manifest(path: &Path, entries: &[ManifestEntry]) -> std::io::Result<()> {
    if entries.is_empty() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    let text: String = entries.iter().map(manifest_line).collect();
    std::io::Write::write_all(&mut file, text.as_bytes())
}

fn write_manifest(path: &Path, entries: &[ManifestEntry]) -> std::io::Result<()> {
    if entries.is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    // Through a temporary file, fsync, and rename: a crash mid-write never leaves a cut log,
    // which rollback needs to find the DDS files and the moved sources.
    let text: String = entries.iter().map(manifest_line).collect();
    crate::fs_util::write_atomic(path, text)
}

/// `F:\Steam\...\tex.png` -> `<backup_root>\F\Steam\...\tex.png`
pub fn backup_path_for(backup_root: &Path, source: &Path) -> PathBuf {
    let mut out = backup_root.to_path_buf();
    for comp in source.components() {
        match comp {
            std::path::Component::Prefix(p) => {
                let s: String = p
                    .as_os_str()
                    .to_string_lossy()
                    .chars()
                    .filter(|c| c.is_alphanumeric())
                    .collect();
                out.push(s);
            }
            std::path::Component::Normal(n) => out.push(n),
            _ => {}
        }
    }
    out
}

/// Moves a file, falling back to copy + delete across drives.
fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let mut source = std::fs::File::open(from)?;
    let meta = source.metadata()?;
    copy_whole(&mut source, meta.modified().ok(), to)?;
    let _ = std::fs::set_permissions(to, meta.permissions());
    drop(source);
    std::fs::remove_file(from)
}

/// Writes `to` through a temporary file beside it: half a picture must never pass for the
/// picture, or the next rollback would delete the DDS that is left.
fn copy_whole(source: &mut dyn std::io::Read, modified: Option<SystemTime>, to: &Path) -> std::io::Result<()> {
    let mut name = to.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.rwmm_part", std::process::id()));
    let part = to.with_file_name(name);
    let mut write = || -> std::io::Result<()> {
        let mut file = std::fs::File::create(&part)?;
        std::io::copy(source, &mut file)?;
        if let Some(time) = modified {
            let _ = file.set_modified(time);
        }
        file.sync_all()?;
        drop(file);
        std::fs::rename(&part, to)
    };
    write().inspect_err(|_| {
        let _ = std::fs::remove_file(&part);
    })
}

fn texture_backup_root() -> PathBuf {
    crate::game_install::manager_data_dir().join("texture_backup")
}

// Background Worker
/// Total logical CPU threads available on this system.
pub fn total_system_threads() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4)
}

pub fn calc_threads_for_percentage(total: usize, pct: usize) -> usize {
    if total <= 1 {
        1
    } else if pct >= 100 {
        total
    } else if total == 2 {
        1
    } else {
        let threads = (total * pct) / 100;
        threads.clamp(1, total.saturating_sub(1))
    }
}

pub fn default_cpu_threads() -> usize {
    calc_threads_for_percentage(total_system_threads(), 75)
}

pub fn dirs_from_mods(mods: &[ModInfo]) -> Vec<PathBuf> {
    mods.iter().map(|m| m.dir_path.clone()).collect()
}

pub fn run_optimization(
    mod_dirs: Vec<PathBuf>,
    force: bool,
    delete_source: bool,
    opts: ConvertOptions,
    max_threads: usize,
    tx: mpsc::Sender<OptimizationMsg>,
    stop_flag: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        let manifest = match try_read_manifest(&manifest_path()) {
            Ok(entries) => manifest_index(entries),
            Err(e) => {
                let _ = tx.send(OptimizationMsg::FileError(tr!(
                    "Не удалось прочитать журнал DDS {}: {}",
                    "Could not read the DDS log {}: {}",
                    "无法读取 DDS 记录 {}：{}",
                    manifest_path().display(),
                    e
                )));
                let _ = tx.send(OptimizationMsg::Done(OptimizationSummary {
                    errors: 1,
                    ..Default::default()
                }));
                return;
            }
        };
        let plan = plan_textures(&mod_dirs, force, opts.flip_vertical, opts.max_size, &manifest);
        let textures = plan.to_convert;
        let total = textures.len();

        if total == 0 {
            let _ = tx.send(OptimizationMsg::Done(OptimizationSummary {
                foreign_dds: plan.foreign_dds,
                up_to_date: plan.up_to_date,
                ..Default::default()
            }));
            return;
        }

        use std::sync::atomic::AtomicUsize;
        let done_count = Arc::new(AtomicUsize::new(0));
        let error_count = Arc::new(AtomicUsize::new(0));
        let deleted_count = Arc::new(AtomicUsize::new(0));
        let bc7_count = Arc::new(AtomicUsize::new(0));
        let bc1_count = Arc::new(AtomicUsize::new(0));
        let skipped_count = Arc::new(AtomicUsize::new(0));
        let created: Arc<std::sync::Mutex<Vec<ManifestEntry>>> = Arc::new(std::sync::Mutex::new(Vec::new()));
        let outdated_count = AtomicUsize::new(0);
        let not_ours_count = AtomicUsize::new(0);
        let dropped = std::sync::Mutex::new(HashSet::new());
        let backup_root = texture_backup_root();
        let log_path = manifest_path();
        let log_lock = std::sync::Mutex::new(());
        let tx_clone = tx.clone();
        let stop = stop_flag.clone();

        let worker_threads = max_threads.clamp(1, total_system_threads());
        let pool_res = rayon::ThreadPoolBuilder::new()
            .num_threads(worker_threads)
            .thread_name(|i| format!("tex-opt-{}", i))
            .start_handler(|_| {
                #[cfg(windows)]
                {
                    extern "system" {
                        fn GetCurrentThread() -> isize;
                        fn SetThreadPriority(h_thread: isize, priority: i32) -> i32;
                    }
                    unsafe {
                        SetThreadPriority(GetCurrentThread(), -1);
                    }
                }
            })
            .build();

        let process_textures = || {
            textures.par_iter().for_each(|path| {
                if stop.load(Ordering::Relaxed) {
                    return;
                }

                let current_file = path
                    .file_name()
                    .map(|f| f.to_string_lossy().to_string())
                    .unwrap_or_default();

                let source_fp = source_fingerprint(path);
                let key = path_key(&path.with_extension("dds"));
                let not_ours = manifest.get(&key).is_some_and(|e| e.dds_is_ours() == Some(false));
                let conv_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if not_ours {
                        return Ok(None);
                    }
                    optimize_single_texture(path, opts).map(Some)
                }));

                match conv_res {
                    // A mod update put the author's own DDS in the place of ours.
                    Ok(Ok(None)) => {
                        not_ours_count.fetch_add(1, Ordering::Relaxed);
                        dropped.lock().unwrap_or_else(|e| e.into_inner()).insert(key);
                    }
                    Ok(Ok(Some(ConvertOutcome::SkippedSize | ConvertOutcome::SkippedSmall))) => {
                        skipped_count.fetch_add(1, Ordering::Relaxed);
                        match settle_skipped(path, &manifest, &dropped) {
                            Ok(true) => {
                                outdated_count.fetch_add(1, Ordering::Relaxed);
                            }
                            Ok(false) => {}
                            Err(e) => {
                                error_count.fetch_add(1, Ordering::Relaxed);
                                let _ = tx_clone.send(OptimizationMsg::FileError(e));
                            }
                        }
                    }
                    Ok(Ok(Some(outcome))) => {
                        if outcome == ConvertOutcome::Bc7 {
                            bc7_count.fetch_add(1, Ordering::Relaxed);
                        } else {
                            bc1_count.fetch_add(1, Ordering::Relaxed);
                        }
                        let dds_path = path.with_extension("dds");
                        let dds_fp = content_fingerprint(&dds_path);
                        let mut backup_target =
                            (delete_source && dds_path.exists()).then(|| backup_path_for(&backup_root, path));
                        // Log the DDS right away, before the source is moved: if the app is closed or
                        // crashes mid-run, rollback still knows this DDS and where its source went (R3).
                        {
                            let _guard = log_lock.lock().unwrap_or_else(|e| e.into_inner());
                            let entry = ManifestEntry {
                                dds: dds_path.clone(),
                                source: path.clone(),
                                backup: backup_target.clone(),
                                source_fp: source_fp.clone(),
                                flipped: Some(opts.flip_vertical),
                                max_size: opts.max_size,
                                dds_fp: dds_fp.clone(),
                            };
                            if let Err(e) = append_manifest(&log_path, &[entry]) {
                                // Not logged: rollback would not know where the source went.
                                backup_target = None;
                                let _ = tx_clone.send(OptimizationMsg::FileError(tr!(
                                    "Не удалось записать журнал DDS {}: {}",
                                    "Could not write the DDS log {}: {}",
                                    "无法写入 DDS 记录 {}：{}",
                                    log_path.display(),
                                    e
                                )));
                            }
                        }
                        let mut backup = None;
                        // Sources are never deleted: they are moved to a backup folder so rollback can restore them.
                        if let Some(target) = backup_target {
                            match move_file(path, &target) {
                                Ok(()) => {
                                    deleted_count.fetch_add(1, Ordering::Relaxed);
                                    backup = Some(target);
                                }
                                Err(e) => {
                                    let _ = tx_clone.send(OptimizationMsg::FileError(tr!(
                                        "{}: не удалось перенести исходник в бэкап: {}",
                                        "{}: could not move the source to the backup: {}",
                                        "{}：无法将源文件移到备份：{}",
                                        path.display(),
                                        e
                                    )));
                                }
                            }
                        }
                        if let Ok(mut list) = created.lock() {
                            list.push(ManifestEntry {
                                dds: dds_path,
                                source: path.clone(),
                                backup,
                                source_fp,
                                flipped: Some(opts.flip_vertical),
                                max_size: opts.max_size,
                                dds_fp,
                            });
                        }
                    }
                    Ok(Err(e)) => {
                        error_count.fetch_add(1, Ordering::Relaxed);
                        let _ = tx_clone.send(OptimizationMsg::FileError(e));
                    }
                    Err(_panic) => {
                        error_count.fetch_add(1, Ordering::Relaxed);
                        let _ = tx_clone.send(OptimizationMsg::FileError(tr!(
                            "{}: сбой при конвертации (panic)",
                            "{}: conversion crashed (panic)",
                            "{}：转换崩溃 (panic)",
                            path.display()
                        )));
                    }
                }

                let current_done = done_count.fetch_add(1, Ordering::Relaxed) + 1;

                if current_done.is_multiple_of(5) || current_done == total {
                    let _ = tx_clone.send(OptimizationMsg::Progress {
                        done: current_done,
                        total,
                        skipped: 0,
                        current_file,
                    });
                }
            });
        };

        if let Ok(pool) = pool_res {
            pool.install(process_textures);
        } else {
            process_textures();
        }

        // Rewrite the log without duplicates, with the final backup paths (a failed move
        // leaves the source in place, so its entry gets no backup).
        if let Ok(list) = created.lock() {
            let dropped = dropped.lock().unwrap_or_else(|e| e.into_inner());
            if let Err(e) = update_manifest(&manifest_path(), &list, &dropped) {
                let _ = tx.send(OptimizationMsg::FileError(tr!(
                    "Не удалось записать журнал DDS {}: {}",
                    "Could not write the DDS log {}: {}",
                    "无法写入 DDS 记录 {}：{}",
                    manifest_path().display(),
                    e
                )));
            }
        }

        if stop_flag.load(Ordering::Relaxed) {
            let _ = tx.send(OptimizationMsg::Cancelled);
        } else {
            let _ = tx.send(OptimizationMsg::Done(OptimizationSummary {
                bc7: bc7_count.load(Ordering::Relaxed),
                bc1: bc1_count.load(Ordering::Relaxed),
                skipped: skipped_count.load(Ordering::Relaxed),
                errors: error_count.load(Ordering::Relaxed),
                sources_backed_up: deleted_count.load(Ordering::Relaxed),
                foreign_dds: plan.foreign_dds + not_ours_count.load(Ordering::Relaxed),
                up_to_date: plan.up_to_date,
                outdated: outdated_count.load(Ordering::Relaxed),
            }));
        }
    });
}

/// Counts for the "Scan" button — the same plan a conversion run would use
/// (same folders, same exclusions, same manifest), so the numbers match what will happen.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct TextureSummary {
    pub to_convert: usize,
    pub up_to_date: usize,
    pub foreign_dds: usize,
    pub same_name: usize,
    /// Pixels of the textures that will really be compressed (O2: video memory estimate).
    pub pixels: u64,
    /// Pixels after applying the max_size limit (for calculating VRAM savings).
    pub resized_pixels: u64,
}

impl TextureSummary {
    /// Video memory of those textures as plain RGBA with mipmaps, and as DDS (at most: BC7,
    /// 1 byte per pixel; opaque ones become BC1, half that), in bytes. Mipmaps add a third.
    pub fn vram_estimate(&self) -> (u64, u64) {
        let with_mips = |bytes: u64| bytes + bytes / 3;
        let dds_px = if self.resized_pixels > 0 {
            self.resized_pixels
        } else {
            self.pixels
        };
        (with_mips(self.pixels * 4), with_mips(dds_px))
    }

    /// Video memory saved specifically by the max_size limit (in DDS bytes).
    pub fn vram_saved_by_limit(&self) -> u64 {
        if self.resized_pixels > 0 && self.pixels > self.resized_pixels {
            let with_mips = |bytes: u64| bytes + bytes / 3;
            with_mips(self.pixels - self.resized_pixels)
        } else {
            0
        }
    }
}

/// Pixels a texture adds to the estimate: (original, resized).
/// 0 if it stays PNG (same rules as `encode_texture`). Only the file header is read.
pub fn compressed_pixels_with_limit(path: &Path, max_size: Option<u32>) -> (u64, u64) {
    match image::image_dimensions(path) {
        Ok((w, h)) if !(w < MIN_TEXTURE_SIDE && h < MIN_TEXTURE_SIDE) => {
            let (tw, th) = target_dimensions(w, h, max_size);
            if tw % 4 == 0 && th % 4 == 0 {
                let orig = u64::from(w) * u64::from(h);
                let resized = u64::from(tw) * u64::from(th);
                (orig, resized)
            } else {
                (0, 0)
            }
        }
        _ => (0, 0),
    }
}

/// Pixels a texture adds to the estimate: 0 if it stays PNG (same rules as `encode_texture`).
/// Only the file header is read.
#[cfg(test)]
fn compressed_pixels(path: &Path) -> u64 {
    compressed_pixels_with_limit(path, None).0
}

pub fn texture_summary(
    mod_dirs: &[PathBuf],
    force: bool,
    want_flipped: bool,
    want_max_size: Option<u32>,
) -> TextureSummary {
    let manifest = manifest_index(read_manifest(&manifest_path()));
    let plan = plan_textures(mod_dirs, force, want_flipped, want_max_size, &manifest);
    let (pixels, resized_pixels) = plan
        .to_convert
        .par_iter()
        .map(|p| compressed_pixels_with_limit(p, want_max_size))
        .reduce(|| (0, 0), |a, b| (a.0 + b.0, a.1 + b.1));

    TextureSummary {
        to_convert: plan.to_convert.len(),
        up_to_date: plan.up_to_date,
        foreign_dds: plan.foreign_dds,
        same_name: plan.same_name,
        pixels,
        resized_pixels,
    }
}

/// Runs `texture_summary` in a background thread (walking big mod folders takes a while).
pub fn texture_summary_async(
    mod_dirs: Vec<PathBuf>,
    force: bool,
    want_flipped: bool,
    want_max_size: Option<u32>,
    tx: mpsc::Sender<TextureSummary>,
) {
    std::thread::spawn(move || {
        let _ = tx.send(texture_summary(&mod_dirs, force, want_flipped, want_max_size));
    });
}

// V2: VRAM Detection & Memory Check
/// Report on active mod texture VRAM usage vs GPU capacity (V2).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VramReport {
    /// Dedicated video memory of the graphics card in bytes (0 if unknown).
    pub total_vram_bytes: u64,
    /// Estimated memory used by active mod textures in bytes.
    pub estimated_used_bytes: u64,
    /// Heaviest mods sorted descending by texture memory: (mod_name, vram_bytes).
    pub heavy_mods: Vec<(String, u64)>,
    /// When the newest texture file of the active mods was written (Unix seconds): a
    /// measurement from a game run before that no longer describes these textures.
    pub newest_texture_unix: u64,
    /// The numbers come from the game itself (the companion's report), not from the files.
    pub measured: bool,
}

/// A mod is listed among the heaviest from this much texture memory.
pub const HEAVY_MOD_BYTES: u64 = 25 * 1024 * 1024;
/// How many of the heaviest mods the warning lists.
pub const HEAVY_MODS_SHOWN: usize = 8;

impl VramReport {
    /// Whether texture memory exceeds ~80% of dedicated video memory.
    pub fn is_critical(&self) -> bool {
        self.total_vram_bytes > 0 && self.estimated_used_bytes > (self.total_vram_bytes * 8) / 10
    }
}

pub type VramCheckResult = (VramReport, Vec<(PathBuf, u64, u64)>);

/// Detects dedicated video memory in bytes. Uses DXGI on Windows, falling back to registry.
#[cfg(windows)]
pub fn detect_dedicated_vram() -> u64 {
    if let Some(vram) = detect_vram_dxgi() {
        if vram > 0 {
            return vram;
        }
    }
    detect_vram_registry().unwrap_or(0)
}

/// Linux: the `amdgpu` driver's numbers or `nvidia-smi`.
#[cfg(not(windows))]
pub fn detect_dedicated_vram() -> u64 {
    crate::platform::dedicated_vram()
}

#[cfg(windows)]
fn detect_vram_dxgi() -> Option<u64> {
    unsafe {
        extern "system" {
            fn LoadLibraryA(name: *const std::ffi::c_char) -> *mut std::ffi::c_void;
            fn GetProcAddress(module: *mut std::ffi::c_void, name: *const std::ffi::c_char) -> *mut std::ffi::c_void;
            fn FreeLibrary(module: *mut std::ffi::c_void) -> i32;
        }

        let module = LoadLibraryA(c"dxgi.dll".as_ptr());
        if module.is_null() {
            return None;
        }
        let proc = GetProcAddress(module, c"CreateDXGIFactory".as_ptr());
        if proc.is_null() {
            FreeLibrary(module);
            return None;
        }

        type CreateDXGIFactoryFn =
            unsafe extern "system" fn(riid: *const [u8; 16], pp_factory: *mut *mut std::ffi::c_void) -> i32;
        let create_factory: CreateDXGIFactoryFn = std::mem::transmute(proc);

        // IID_IDXGIFactory = {7b7166ec-21c7-44ae-b21a-c9ae321ae369}
        let iid_idxgi_factory: [u8; 16] = [
            0xec, 0x66, 0x71, 0x7b, 0xc7, 0x21, 0xae, 0x44, 0xb2, 0x1a, 0xc9, 0xae, 0x32, 0x1a, 0xe3, 0x69,
        ];

        let mut factory: *mut std::ffi::c_void = std::ptr::null_mut();
        if create_factory(&iid_idxgi_factory, &mut factory) != 0 || factory.is_null() {
            FreeLibrary(module);
            return None;
        }

        let factory_vtable = *(factory as *const *const usize);
        let release_fn: unsafe extern "system" fn(*mut std::ffi::c_void) -> u32 =
            std::mem::transmute(*factory_vtable.add(2));
        let enum_adapters_fn: unsafe extern "system" fn(*mut std::ffi::c_void, u32, *mut *mut std::ffi::c_void) -> i32 =
            std::mem::transmute(*factory_vtable.add(7));

        #[repr(C)]
        struct DxgiAdapterDesc {
            description: [u16; 128],
            vendor_id: u32,
            device_id: u32,
            sub_sys_id: u32,
            revision: u32,
            dedicated_video_memory: usize,
            dedicated_system_memory: usize,
            shared_system_memory: usize,
            adapter_luid: [u32; 2],
        }

        let mut max_vram = 0u64;
        let mut adapter_idx = 0u32;
        loop {
            let mut adapter: *mut std::ffi::c_void = std::ptr::null_mut();
            if enum_adapters_fn(factory, adapter_idx, &mut adapter) != 0 || adapter.is_null() {
                break;
            }
            adapter_idx += 1;

            let adapter_vtable = *(adapter as *const *const usize);
            let adapter_release: unsafe extern "system" fn(*mut std::ffi::c_void) -> u32 =
                std::mem::transmute(*adapter_vtable.add(2));
            let get_desc_fn: unsafe extern "system" fn(*mut std::ffi::c_void, *mut DxgiAdapterDesc) -> i32 =
                std::mem::transmute(*adapter_vtable.add(8));

            let mut desc = std::mem::zeroed::<DxgiAdapterDesc>();
            if get_desc_fn(adapter, &mut desc) == 0 {
                let vram = desc.dedicated_video_memory as u64;
                if vram > max_vram {
                    max_vram = vram;
                }
            }
            adapter_release(adapter);
        }

        release_fn(factory);
        FreeLibrary(module);

        Some(max_vram)
    }
}

#[cfg(windows)]
fn detect_vram_registry() -> Option<u64> {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;

    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let class_key = hklm
        .open_subkey(r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}")
        .ok()?;

    let mut max_vram = 0u64;
    for subkey_name in class_key.enum_keys().filter_map(|k| k.ok()) {
        if !subkey_name.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if let Ok(card) = class_key.open_subkey(&subkey_name) {
            let qw: Option<u64> = card.get_value("HardwareInformation.qwMemorySize").ok();
            let dword: Option<u32> = card.get_value("HardwareInformation.MemorySize").ok();
            let vram = qw.unwrap_or_else(|| dword.map(|d| d as u64).unwrap_or(0));
            if vram > max_vram {
                max_vram = vram;
            }
        }
    }
    (max_vram > 0).then_some(max_vram)
}

/// A version as the game compares them (`System.Version`): a missing part counts as less than
/// any number, so 1.7 < 1.7.0 < 1.7.5031.
type GameVersion = [i64; 4];

/// `VersionControl.TryParseVersionString`: the first two numbers ("1.6", "1.6.4633" -> 1.6).
fn two_numbers(text: &str) -> Option<GameVersion> {
    let mut parts = text.split('.');
    let major = parts.next()?.trim().parse::<u32>().ok()?;
    let minor = parts.next()?.trim().parse::<u32>().ok()?;
    Some([i64::from(major), i64::from(minor), -1, -1])
}

/// `VersionControl.VersionFromString`: up to three numbers, the missing ones 0.
fn up_to_three_numbers(text: &str) -> Option<GameVersion> {
    let parts: Vec<&str> = text.split('.').collect();
    if text.is_empty() || parts.len() > 3 {
        return None;
    }
    let mut v = [0, 0, 0, -1];
    for (i, part) in parts.iter().enumerate() {
        v[i] = i64::from(part.trim().parse::<u32>().ok()?);
    }
    Some(v)
}

/// One `<li>` of `loadFolders.xml`, with its conditions on other mods.
#[derive(Debug, Clone, PartialEq)]
struct LoadFolder {
    /// As written ("" for the mod's own folder).
    folder: String,
    any_of: Option<Vec<String>>,
    all_of: Option<Vec<String>>,
    none_of: Option<Vec<String>>,
}

impl LoadFolder {
    /// `LoadFolder.ShouldLoad`. `active`: the IDs of the mods on, in lower case and without
    /// `_steam`; without it every folder is taken.
    fn should_load(&self, active: Option<&HashSet<String>>) -> bool {
        let Some(active) = active else {
            return true;
        };
        let on = |id: &String| active.contains(&id.trim().to_lowercase());
        let any = self
            .any_of
            .as_ref()
            .is_none_or(|ids| ids.is_empty() || ids.iter().any(on));
        let all = self
            .all_of
            .as_ref()
            .is_none_or(|ids| ids.is_empty() || ids.iter().all(on));
        let none = self
            .none_of
            .as_ref()
            .is_none_or(|ids| ids.is_empty() || !ids.iter().any(on));
        any && all && none
    }
}

/// `ModLoadFolders.LoadDataFromXmlCustom`: the version names (lower case, without a leading
/// "v") in the file's order, each with its folders. `None`: not a file the game can read.
fn parse_load_folders(xml: &str) -> Option<Vec<(String, Vec<LoadFolder>)>> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(xml.trim_start_matches('\u{feff}'));
    let mut sections: Vec<(String, Vec<LoadFolder>)> = Vec::new();
    let mut depth = 0usize;
    let mut current: Option<usize> = None;
    let mut folder: Option<(LoadFolder, usize)> = None;
    /// A version's element (depth 2) becomes `current`; a folder's (depth 3) is returned.
    fn start(
        e: &quick_xml::events::BytesStart,
        depth: usize,
        sections: &mut Vec<(String, Vec<LoadFolder>)>,
        current: &mut Option<usize>,
    ) -> Option<LoadFolder> {
        let ids = |name: &str| -> Option<Vec<String>> {
            let value = e.try_get_attribute(name).ok()??.unescape_value().ok()?;
            Some(value.split(',').map(|s| s.trim().to_string()).collect())
        };
        if depth == 2 {
            let name = String::from_utf8_lossy(e.name().as_ref()).to_lowercase();
            let key = name.strip_prefix('v').unwrap_or(&name).to_string();
            *current = Some(match sections.iter().position(|(k, _)| *k == key) {
                Some(i) => i,
                None => {
                    sections.push((key, Vec::new()));
                    sections.len() - 1
                }
            });
        }
        (depth == 3).then(|| LoadFolder {
            folder: String::new(),
            any_of: ids("IfModActive"),
            all_of: ids("IfModActiveAll"),
            none_of: ids("IfModNotActive"),
        })
    }
    loop {
        match reader.read_event().ok()? {
            Event::Start(e) => {
                depth += 1;
                if let Some(f) = start(&e, depth, &mut sections, &mut current) {
                    folder = Some((f, depth));
                }
            }
            Event::Empty(e) => {
                if let Some(f) = start(&e, depth + 1, &mut sections, &mut current) {
                    if let Some(i) = current {
                        sections[i].1.push(f);
                    }
                }
            }
            Event::Text(text) => {
                if let Some((f, _)) = folder.as_mut() {
                    f.folder.push_str(&text.unescape().ok()?);
                }
            }
            Event::CData(text) => {
                if let Some((f, _)) = folder.as_mut() {
                    f.folder.push_str(&String::from_utf8_lossy(&text));
                }
            }
            Event::End(_) => {
                if folder.as_ref().is_some_and(|(_, d)| *d == depth) {
                    let (mut f, _) = folder.take()?;
                    // The mod's own folder; else its path with this system's separators.
                    if f.folder == "/" || f.folder == "\\" {
                        f.folder.clear();
                    }
                    if let Some(i) = current {
                        sections[i].1.push(f);
                    }
                }
                depth = depth.saturating_sub(1);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Some(sections)
}

/// The folders the game loads from a mod, most important first (`ModContentPack.InitLoadFolders`):
/// those `loadFolders.xml` names for this game (the exact version, else the newest one not after
/// it, else `default`), else the folder of the game's version (or the best other one), `Common`
/// and the mod's own folder. `active`: see `LoadFolder::should_load`.
pub fn mod_load_folders(mod_dir: &Path, game_version: Option<&str>, active: Option<&HashSet<String>>) -> Vec<PathBuf> {
    // "1.7.5031 rev1344" -> "1.7.5031" (`CurrentVersionString`) and 1.7.5031.
    let full = game_version.and_then(|v| v.split_whitespace().next()).unwrap_or("");
    let current = up_to_three_numbers(full).map(|[a, b, c, _]| [a, b, c, 0]);
    let join = |folder: &str| {
        if folder.is_empty() {
            mod_dir.to_path_buf()
        } else {
            mod_dir.join(folder)
        }
    };
    let xml = std::fs::read_dir(mod_dir)
        .into_iter()
        .flatten()
        .flatten()
        .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case("loadfolders.xml"))
        .and_then(|e| std::fs::read_to_string(e.path()).ok());
    let sections = xml.and_then(|x| parse_load_folders(&x)).unwrap_or_default();
    if !sections.is_empty() {
        let get = |key: &str| sections.iter().find(|(k, _)| k == key).map(|(_, f)| f);
        let exact = get(full).filter(|folders| !folders.is_empty());
        let not_after = || {
            sections
                .iter()
                .filter(|(k, _)| k != "default" && k.contains('.'))
                .filter(|(k, _)| match (up_to_three_numbers(k), current) {
                    (Some(v), Some(cur)) => v <= cur,
                    (Some(_), None) => true,
                    _ => false,
                })
                .max_by(|(a, _), (b, _)| a.cmp(b))
                .map(|(_, f)| f)
        };
        if let Some(folders) = exact.or_else(not_after).or_else(|| get("default")) {
            // Added from the last to the first: the last one wins.
            return folders
                .iter()
                .rev()
                .filter(|f| f.should_load(active))
                .map(|f| join(&f.folder))
                .collect();
        }
    }
    let mut out = Vec::new();
    let own = full.split('.').take(2).collect::<Vec<_>>().join(".");
    if !own.is_empty() && mod_dir.join(&own).is_dir() {
        out.push(mod_dir.join(&own));
    } else {
        // The newest not after the game, else the oldest after it.
        let mut versions: Vec<(GameVersion, PathBuf)> = std::fs::read_dir(mod_dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|e| Some((two_numbers(&e.file_name().to_string_lossy())?, e.path())))
            .collect();
        versions.sort();
        let current = current.unwrap_or([i64::MAX; 4]);
        let mut best: Option<(GameVersion, PathBuf)> = None;
        for (v, dir) in versions {
            let chosen = best.as_ref().map_or([0, 0, -1, -1], |(b, _)| *b);
            if (v > chosen || chosen > current) && (v <= current || chosen[0] == 0) {
                best = Some((v, dir));
            }
        }
        if let Some((_, dir)) = best.filter(|(v, _)| v[0] > 0) {
            out.push(dir);
        }
    }
    let common = mod_dir.join("Common");
    if common.is_dir() {
        out.push(common);
    }
    out.push(mod_dir.to_path_buf());
    out
}

/// Texture files the game loads from one mod: everything under `<load folder>/Textures`
/// (apparel, bodies and UI too: they fill video memory like any other).
fn mod_texture_files(
    mod_dir: &Path,
    game_version: Option<&str>,
    active: Option<&HashSet<String>>,
) -> Vec<(PathBuf, std::fs::Metadata)> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for folder in mod_load_folders(mod_dir, game_version, active) {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        let textures = entries
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case("textures"));
        let Some(textures) = textures else { continue };
        for entry in WalkDir::new(textures.path()).into_iter().flatten() {
            if !entry.file_type().is_file() {
                continue;
            }
            let ext = entry
                .path()
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_lowercase();
            if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "dds") {
                continue;
            }
            if seen.insert(path_key(entry.path())) {
                if let Ok(meta) = entry.metadata() {
                    out.push((entry.into_path(), meta));
                }
            }
        }
    }
    out
}

/// Whether the game compresses PNG/JPG textures itself: its "Texture compression" option
/// (`<textureCompression>` in `Prefs.xml`, in the folder of ModsConfig.xml). The game writes
/// every option there, so no file or no line means a fresh install, where the option is on.
pub fn game_compresses_textures(config_dir: Option<&Path>) -> bool {
    config_dir
        .and_then(|d| std::fs::read_to_string(d.join("Prefs.xml")).ok())
        .and_then(|xml| prefs_texture_compression(&xml))
        .unwrap_or(true)
}

/// `<textureCompression>` of a Prefs.xml: `None` when it isn't there.
fn prefs_texture_compression(xml: &str) -> Option<bool> {
    const TAG: &str = "<textureCompression>";
    let start = xml.find(TAG)? + TAG.len();
    let len = xml[start..].find('<')?;
    Some(!xml[start..start + len].trim().eq_ignore_ascii_case("false"))
}

/// Video memory per pixel of a PNG/JPG, before mipmaps. RimWorld 1.6 compresses it to DXT
/// itself when its "Texture compression" option is on and both sides divide by 4 (else it
/// stays plain RGBA); 1.7 (Waylith) always compresses to BC7. The DXT/BC7 upper bound is
/// 1 byte (opaque DXT1 is half that).
fn image_bytes_per_px(w: u32, h: u32, engine: crate::game_install::GameEngine, game_compresses: bool) -> u64 {
    let compressed = engine == crate::game_install::GameEngine::Waylith
        || (game_compresses && w.is_multiple_of(4) && h.is_multiple_of(4));
    if compressed {
        1
    } else {
        4
    }
}

/// Changes when a texture is added, removed or rewritten anywhere in the mod's texture folders,
/// or when the way the game stores PNG/JPG in video memory changes.
fn texture_fingerprint(
    files: &[(PathBuf, std::fs::Metadata)],
    engine: crate::game_install::GameEngine,
    game_compresses: bool,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (engine == crate::game_install::GameEngine::Waylith).hash(&mut h);
    game_compresses.hash(&mut h);
    files.len().hash(&mut h);
    for (path, meta) in files {
        path_key(path).hash(&mut h);
        meta.len().hash(&mut h);
        meta.modified()
            .ok()
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .hash(&mut h);
    }
    h.finish()
}

/// Estimated VRAM used by textures of one mod in bytes (V2).
/// DDS files are counted at their file length (compressed data + mipmaps); a PNG/JPG next to
/// a DDS is not loaded. PNG/JPG: see `image_bytes_per_px`.
fn estimate_texture_bytes(
    files: &[(PathBuf, std::fs::Metadata)],
    engine: crate::game_install::GameEngine,
    game_compresses: bool,
) -> u64 {
    let with_mips = |b: u64| b + b / 3;
    let dds: std::collections::HashSet<String> = files
        .iter()
        .filter(|(p, _)| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dds")))
        .map(|(p, _)| path_key(&p.with_extension("")))
        .collect();
    files
        .iter()
        .map(|(path, meta)| {
            let is_dds = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("dds"));
            if is_dds {
                meta.len()
            } else if dds.contains(&path_key(&path.with_extension(""))) {
                0
            } else {
                image::image_dimensions(path)
                    .map(|(w, h)| {
                        with_mips(u64::from(w) * u64::from(h) * image_bytes_per_px(w, h, engine, game_compresses))
                    })
                    .unwrap_or(0)
            }
        })
        .sum()
}

/// PNG/JPG textures of a mod with a side that isn't a power of two, out of all its PNG/JPG
/// textures (one with a DDS next to it isn't loaded). RimWorld 1.7 loads such a texture a
/// second time with fewer mipmaps: slower to load and blurrier from afar ("…is being reloaded
/// with reduced mipmap count…" in a verbose log).
pub fn non_power_of_two_textures(mod_dir: &Path, game_version: Option<&str>) -> (u32, u32) {
    count_non_power_of_two(&mod_texture_files(mod_dir, game_version, None))
}

fn count_non_power_of_two(files: &[(PathBuf, std::fs::Metadata)]) -> (u32, u32) {
    let dds: std::collections::HashSet<String> = files
        .iter()
        .filter(|(p, _)| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dds")))
        .map(|(p, _)| path_key(&p.with_extension("")))
        .collect();
    let (mut odd, mut all) = (0, 0);
    for (path, _) in files {
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("dds"))
            || dds.contains(&path_key(&path.with_extension("")))
        {
            continue;
        }
        if let Ok((w, h)) = image::image_dimensions(path) {
            all += 1;
            if !w.is_power_of_two() || !h.is_power_of_two() {
                odd += 1;
            }
        }
    }
    (odd, all)
}

/// Estimated VRAM used by textures of one mod in bytes (V2).
pub fn estimate_mod_vram(
    mod_dir: &Path,
    engine: crate::game_install::GameEngine,
    game_version: Option<&str>,
    game_compresses: bool,
) -> u64 {
    estimate_texture_bytes(&mod_texture_files(mod_dir, game_version, None), engine, game_compresses)
}

/// Evaluates active mod texture memory against dedicated video memory (V2).
/// `game_compresses`: the game's own texture compression is on (`game_compresses_textures`).
/// A mod's estimate is reused while its texture files stay the same (cache: dir ->
/// (fingerprint, bytes)); returns the new cache entries too.
pub fn check_vram_usage(
    active_mods: &[(String, PathBuf)],
    active_ids: &HashSet<String>,
    engine: crate::game_install::GameEngine,
    game_version: Option<&str>,
    game_compresses: bool,
    cache: &HashMap<PathBuf, (u64, u64)>,
) -> (VramReport, Vec<(PathBuf, u64, u64)>) {
    let total_vram = detect_dedicated_vram();
    // Per mod: its bytes and, when estimated anew, the cache entry (dir, fingerprint, bytes).
    type CacheEntry = (PathBuf, u64, u64);
    // Also the time the newest texture file of the mod was written (Unix seconds).
    let per_mod: Vec<(u64, Option<CacheEntry>, u64)> = active_mods
        .par_iter()
        .map(|(_, dir)| {
            let files = mod_texture_files(dir, game_version, Some(active_ids));
            let newest = files
                .iter()
                .filter_map(|(_, meta)| meta.modified().ok())
                .filter_map(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .max()
                .unwrap_or(0);
            let fp = texture_fingerprint(&files, engine, game_compresses);
            match cache.get(dir) {
                Some(&(cached_fp, bytes)) if cached_fp == fp => (bytes, None, newest),
                _ => {
                    let bytes = estimate_texture_bytes(&files, engine, game_compresses);
                    (bytes, Some((dir.clone(), fp, bytes)), newest)
                }
            }
        })
        .collect();

    let total_used = per_mod.iter().map(|(b, _, _)| b).sum();
    let newest_texture_unix = per_mod.iter().map(|(_, _, t)| *t).max().unwrap_or(0);
    let mut heavy_mods: Vec<(String, u64)> = active_mods
        .iter()
        .zip(&per_mod)
        .filter(|(_, (bytes, _, _))| *bytes >= HEAVY_MOD_BYTES)
        .map(|((name, _), (bytes, _, _))| (name.clone(), *bytes))
        .collect();
    heavy_mods.sort_by_key(|b| std::cmp::Reverse(b.1));
    heavy_mods.truncate(HEAVY_MODS_SHOWN);
    let updated_cache = per_mod.into_iter().filter_map(|(_, c, _)| c).collect();

    (
        VramReport {
            total_vram_bytes: total_vram,
            estimated_used_bytes: total_used,
            heavy_mods,
            newest_texture_unix,
            measured: false,
        },
        updated_cache,
    )
}

/// A counted mod for the cache: (folder, fingerprint, odd, all).
pub type TextureSidesEntry = (PathBuf, u64, u32, u32);

/// `non_power_of_two_textures` of several mods (id, folder), in parallel. Every texture header
/// is read, so a mod is counted again only when its texture files changed (cache: folder ->
/// (fingerprint, odd, all)). Returns id -> (odd, all) and the new cache entries.
pub fn non_power_of_two_by_mod(
    mods: &[(String, PathBuf)],
    game_version: Option<&str>,
    cache: &HashMap<PathBuf, (u64, u32, u32)>,
) -> (HashMap<String, (u32, u32)>, Vec<TextureSidesEntry>) {
    let engine = crate::game_install::GameEngine::Waylith;
    let per_mod: Vec<(String, (u32, u32), Option<TextureSidesEntry>)> = mods
        .par_iter()
        .map(|(id, dir)| {
            let files = mod_texture_files(dir, game_version, None);
            let fp = texture_fingerprint(&files, engine, true);
            match cache.get(dir) {
                Some(&(cached_fp, odd, all)) if cached_fp == fp => (id.clone(), (odd, all), None),
                _ => {
                    let (odd, all) = count_non_power_of_two(&files);
                    (id.clone(), (odd, all), Some((dir.clone(), fp, odd, all)))
                }
            }
        })
        .collect();
    let mut counts = HashMap::new();
    let mut fresh = Vec::new();
    for (id, count, entry) in per_mod {
        counts.insert(id, count);
        fresh.extend(entry);
    }
    (counts, fresh)
}

/// The cache of `non_power_of_two_by_mod`: "fingerprint\todd\tall\tfolder" lines.
pub fn texture_sides_cache_path() -> PathBuf {
    crate::game_install::manager_data_dir().join("texture_sides_cache.tsv")
}

pub fn read_texture_sides_cache(path: &Path) -> HashMap<PathBuf, (u64, u32, u32)> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(4, '\t');
            let fp = parts.next()?.parse().ok()?;
            let odd = parts.next()?.parse().ok()?;
            let all = parts.next()?.parse().ok()?;
            Some((PathBuf::from(parts.next()?), (fp, odd, all)))
        })
        .collect()
}

pub fn write_texture_sides_cache(path: &Path, cache: &HashMap<PathBuf, (u64, u32, u32)>) -> std::io::Result<()> {
    let mut text = String::new();
    for (dir, (fp, odd, all)) in cache {
        text.push_str(&format!("{fp}\t{odd}\t{all}\t{}\n", dir.display()));
    }
    crate::fs_util::write_atomic(path, text)
}

/// Asynchronous VRAM check for active mods (V2).
pub fn check_vram_async(
    active_mods: Vec<(String, PathBuf)>,
    active_ids: HashSet<String>,
    engine: crate::game_install::GameEngine,
    game_version: Option<String>,
    game_compresses: bool,
    cache: HashMap<PathBuf, (u64, u64)>,
    tx: mpsc::Sender<VramCheckResult>,
) {
    std::thread::spawn(move || {
        let res = check_vram_usage(
            &active_mods,
            &active_ids,
            engine,
            game_version.as_deref(),
            game_compresses,
            &cache,
        );
        let _ = tx.send(res);
    });
}
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RollbackResult {
    /// .dds files removed
    pub removed: usize,
    /// source PNG/JPG files restored from backup
    pub restored: usize,
    pub errors: usize,
    /// DDS files with a PNG/JPG twin that are NOT in the manager's log: made by an older
    /// version of this optimizer, by RimPy, or shipped by the mod author. Not deleted here —
    /// the user decides after seeing the list (R2).
    pub unlogged: Vec<PathBuf>,
}

/// Undoes texture optimization:
/// 1. every DDS listed in the manifest is removed and its backed-up source restored;
/// 2. DDS files that are not in the manifest but have a PNG/JPG twin inside a Textures
///    folder are only listed (`unlogged`); `delete_files` removes them if the user agrees.
pub fn rollback_with_manifest(mod_dirs: &[PathBuf], manifest: &Path) -> RollbackResult {
    rollback_in(mod_dirs, manifest, false)
}

/// `folder\` in lower case with `\` separators, to tell whether a path is inside it.
fn dir_prefix(dir: &Path) -> String {
    let mut key = path_key(dir).replace('/', "\\");
    if !key.ends_with('\\') {
        key.push('\\');
    }
    key
}

/// Rollback; with `only_these`, only the DDS inside `mod_dirs` (e.g. one mod) are undone
/// and the rest of the log is kept as it is (O1).
pub fn rollback_in(mod_dirs: &[PathBuf], manifest: &Path, only_these: bool) -> RollbackResult {
    let mut res = RollbackResult::default();
    // Without the log nothing can be undone, and every DDS of ours would look like a foreign one.
    let Ok(raw_entries) = try_read_manifest(manifest) else {
        res.errors = 1;
        return res;
    };
    let mut entries: Vec<ManifestEntry> = manifest_index(raw_entries).into_values().collect();
    entries.sort_by(|a, b| a.dds.cmp(&b.dds));
    // Entries that stay in the log: failed ones, and (with `only_these`) other mods'.
    let mut failed: Vec<ManifestEntry> = Vec::new();
    let roots: Vec<String> = mod_dirs.iter().map(|d| dir_prefix(d)).collect();
    let inside = |p: &Path| {
        let key = path_key(p).replace('/', "\\");
        roots.iter().any(|root| key.starts_with(root.as_str()))
    };

    for entry in entries {
        if only_these && !inside(&entry.dds) {
            failed.push(entry);
            continue;
        }
        let mut ok = true;
        if let Some(ref backup) = entry.backup {
            if backup.is_file() && !entry.source.exists() {
                match move_file(backup, &entry.source) {
                    Ok(()) => res.restored += 1,
                    Err(_) => ok = false,
                }
            }
        }
        // Only remove the DDS once the source is back in place, so the mod keeps a texture. The
        // author's own, which an update put in the place of ours, stays.
        if ok && entry.dds.is_file() && entry.dds_is_ours() != Some(false) {
            if entry.source.exists() {
                match std::fs::remove_file(&entry.dds) {
                    Ok(()) => res.removed += 1,
                    Err(_) => ok = false,
                }
            } else {
                // Neither source nor backup is available: report an error and keep tracking the DDS.
                ok = false;
            }
        }
        if !ok {
            res.errors += 1;
            failed.push(entry);
        }
    }
    if write_manifest(manifest, &failed).is_err() {
        res.errors += 1;
    }

    let mut stems = ImageStems::new();
    for mod_dir in mod_dirs {
        for entry in WalkDir::new(mod_dir).into_iter().filter_map(|e| e.ok()) {
            let path = entry.path();
            if !entry.file_type().is_file() || !is_in_textures_folder(path) {
                continue;
            }
            let is_dds = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("dds"))
                .unwrap_or(false);
            if !is_dds {
                continue;
            }
            if has_sibling_image_source(path, &mut stems) {
                res.unlogged.push(path.to_path_buf());
            }
        }
    }

    res
}

/// The pictures of each folder looked into, by name without the extension.
type ImageStems = HashMap<PathBuf, std::collections::HashSet<std::ffi::OsString>>;

/// True when a `.png`/`.jpg`/`.jpeg` file (any letter case) sits next to `dds_path`. A folder
/// is listed once (`stems`), not for each of its DDS files.
fn has_sibling_image_source(dds_path: &Path, stems: &mut ImageStems) -> bool {
    if ["png", "jpg", "jpeg"]
        .iter()
        .any(|ext| dds_path.with_extension(ext).is_file())
    {
        return true;
    }
    if crate::platform::CASE_INSENSITIVE_PATHS {
        return false;
    }
    let (Some(parent), Some(stem)) = (dds_path.parent(), dds_path.file_stem()) else {
        return false;
    };
    if !stems.contains_key(parent) {
        let is_image = |p: &PathBuf| {
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
            ["png", "jpg", "jpeg"].iter().any(|i| ext.eq_ignore_ascii_case(i)) && p.is_file()
        };
        let found = std::fs::read_dir(parent)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(is_image)
            .filter_map(|p| p.file_stem().map(|s| s.to_os_string()))
            .collect();
        stems.insert(parent.to_path_buf(), found);
    }
    stems.get(parent).is_some_and(|names| names.contains(stem))
}

/// Deletes the given files; returns (removed, errors).
pub fn delete_files(paths: &[PathBuf]) -> (usize, usize) {
    paths.iter().fold((0, 0), |(ok, err), p| match std::fs::remove_file(p) {
        Ok(()) => (ok + 1, err),
        Err(_) => (ok, err + 1),
    })
}

/// Rollback in a background thread; `only_these`: see `rollback_in`.
pub fn rollback_dds_async(mod_dirs: Vec<PathBuf>, only_these: bool, tx: mpsc::Sender<RollbackResult>) {
    std::thread::spawn(move || {
        let res = rollback_in(&mod_dirs, &manifest_path(), only_these);
        let _ = tx.send(res);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rwmm_opt_{}_{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Live check of the user's optimizer DDS against their PNG sources:
    /// `cargo test --lib live_dds_orientation -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_dds_orientation() {
        let entries: Vec<_> = manifest_index(read_manifest(&manifest_path())).into_values().collect();
        let step = (entries.len() / 40).max(1);
        let mut counts = [0usize; 4];
        for e in entries.iter().step_by(step).take(40) {
            match detect_orientation(&e.dds, &e.source) {
                Ok(o) => {
                    counts[o as usize] += 1;
                    println!("{o:?}  {}", e.dds.display());
                }
                Err(err) => println!("skip: {err}"),
            }
        }
        println!(
            "--- as source: {}, flipped: {}, symmetric: {}, unclear: {}",
            counts[0], counts[1], counts[2], counts[3]
        );
    }

    /// Runs the flip pass on copies of real optimizer DDS (originals untouched):
    /// `cargo test --release --lib live_flip_on_copies -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_flip_on_copies() {
        let dir = temp_dir("live_flip");
        let entries: Vec<_> = manifest_index(read_manifest(&manifest_path())).into_values().collect();
        let step = (entries.len() / 30).max(1);
        let mut copies = Vec::new();
        for (i, e) in entries.iter().step_by(step).take(30).enumerate() {
            let (dds, png) = (dir.join(format!("{i}.dds")), dir.join(format!("{i}.png")));
            if std::fs::copy(&e.dds, &dds).is_ok() && std::fs::copy(&e.source, &png).is_ok() {
                copies.push(ManifestEntry {
                    dds,
                    source: png,
                    backup: None,
                    source_fp: None,
                    flipped: e.flipped,
                    max_size: e.max_size,
                    dds_fp: None,
                });
            }
        }
        let manifest = dir.join("dds_manifest.tsv");
        append_manifest(&manifest, &copies).unwrap();
        let (tx, _rx) = mpsc::channel();
        let s = fix_orientation_with_manifest(&manifest, true, 8, &tx, &AtomicBool::new(false));
        println!(
            "copies: {}, flipped: {}, already right: {}, errors: {}",
            copies.len(),
            s.fixed,
            s.already_ok,
            s.errors
        );
        let mut wrong = 0;
        for c in &copies {
            match detect_orientation(&c.dds, &c.source) {
                Ok(Orientation::AsSource) => wrong += 1,
                Ok(_) => {}
                Err(e) => println!("check failed: {e}"),
            }
        }
        println!("still the PNG way up after the pass: {wrong}");
        assert_eq!(wrong, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn counts_logged_dds_stored_the_wrong_way_up() {
        let dir = temp_dir("leftover");
        let kept = dir.join("a.dds");
        let flipped = dir.join("b.dds");
        std::fs::write(&kept, b"DDS ").unwrap();
        std::fs::write(&flipped, b"DDS ").unwrap();
        let entry = |dds: PathBuf, f: Option<bool>| ManifestEntry {
            source: dds.with_extension("png"),
            dds,
            backup: None,
            source_fp: None,
            flipped: f,
            max_size: None,
            dds_fp: None,
        };
        let manifest = dir.join("dds_manifest.tsv");
        append_manifest(
            &manifest,
            &[
                entry(kept, None),
                entry(flipped, Some(true)),
                entry(dir.join("gone.dds"), None),
            ],
        )
        .unwrap();
        // On 1.7 the old (unflipped) one is wrong, on 1.6 the flipped one; missing files don't count.
        assert_eq!(count_wrong_orientation(&manifest, true), 1);
        assert_eq!(count_wrong_orientation(&manifest, false), 1);
        assert_eq!(count_wrong_orientation(&dir.join("missing.tsv"), true), 0);
        assert_eq!(
            read_manifest(&manifest)[1].flipped,
            Some(true),
            "orientation survives a save/load"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn flip_pass_turns_only_wrong_textures_and_is_repeatable() {
        let dir = temp_dir("flip");
        let png = dir.join("Textures").join("tex.png");
        std::fs::create_dir_all(png.parent().unwrap()).unwrap();
        write_png(&png, 64, 64, 255);
        optimize_single_texture(&png, ConvertOptions::default()).unwrap();
        let dds = png.with_extension("dds");
        assert_eq!(detect_orientation(&dds, &png).unwrap(), Orientation::AsSource);

        let manifest = dir.join("dds_manifest.tsv");
        let entry = ManifestEntry {
            dds: dds.clone(),
            source: png.clone(),
            backup: None,
            source_fp: None,
            flipped: None,
            max_size: None,
            dds_fp: None,
        };
        append_manifest(&manifest, &[entry]).unwrap();
        let (tx, _rx) = mpsc::channel();
        let stop = AtomicBool::new(false);

        // For 1.7: the DDS gets the picture upside down, the log remembers it.
        let first = fix_orientation_with_manifest(&manifest, true, 2, &tx, &stop);
        assert_eq!((first.fixed, first.already_ok, first.errors), (1, 0, 0));
        assert_eq!(detect_orientation(&dds, &png).unwrap(), Orientation::Flipped);
        assert_eq!(read_manifest(&manifest)[0].flipped, Some(true));
        assert_eq!(count_wrong_orientation(&manifest, true), 0);

        // Pressing again does nothing; switching back to 1.6 turns it back.
        let again = fix_orientation_with_manifest(&manifest, true, 2, &tx, &stop);
        assert_eq!(again.fixed + again.already_ok, 0);
        let back = fix_orientation_with_manifest(&manifest, false, 2, &tx, &stop);
        assert_eq!(back.fixed, 1);
        assert_eq!(detect_orientation(&dds, &png).unwrap(), Orientation::AsSource);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What the game loads, as decompiled from 1.7.5031 (`ModContentPack.InitLoadFolders`,
    /// `ModLoadFolders`, `LoadFolder.ShouldLoad`).
    #[test]
    fn the_folders_the_game_loads() {
        let dir = temp_dir("load_folders");
        let m = dir.join("Mod");
        for sub in ["1.5", "1.6", "1.8", "Common", "a", "b", "c"] {
            std::fs::create_dir_all(m.join(sub)).unwrap();
        }
        let names = |game: Option<&str>, active: Option<&[&str]>| -> Vec<String> {
            let active: Option<HashSet<String>> = active.map(|a| a.iter().map(|s| s.to_string()).collect());
            mod_load_folders(&m, game, active.as_ref())
                .into_iter()
                .map(|p| {
                    let rel = p.strip_prefix(&m).unwrap().to_string_lossy().replace('\\', "/");
                    if rel.is_empty() {
                        "/".to_string()
                    } else {
                        rel
                    }
                })
                .collect()
        };
        const G: Option<&str> = Some("1.7.5031 rev1344");
        // No loadFolders.xml: the newest version folder not after the game, Common, the mod.
        assert_eq!(names(G, None), ["1.6", "Common", "/"]);
        assert_eq!(names(Some("1.5.4409"), None), ["1.5", "Common", "/"]);
        // Only newer ones: the oldest of them.
        assert_eq!(names(Some("1.4.1"), None), ["1.5", "Common", "/"]);

        let write = |xml: &str| std::fs::write(m.join("LOADFOLDERS.xml"), xml).unwrap();
        // The newest section not after the game wins over `default`; the last folder first.
        write("<loadFolders><default><li>c</li></default><v1.5><li>a</li></v1.5><v1.6><li>/</li><li>b</li></v1.6><v1.8><li>c</li></v1.8></loadFolders>");
        assert_eq!(names(G, None), ["b", "/"]);
        // `default` only without any.
        write("<loadFolders><default><li>c</li></default><v1.8><li>a</li></v1.8></loadFolders>");
        assert_eq!(names(G, None), ["c"]);
        // A section of the full version ("1.7.5031") goes first, when it has folders.
        write("<loadFolders><v1.7.5031><li>a</li></v1.7.5031><v1.7><li>b</li></v1.7></loadFolders>");
        assert_eq!(names(G, None), ["a"]);
        // ...and when it has none, it is still the newest section not after the game (as text,
        // "1.7.5031" > "1.7"): the mod loads nothing.
        write("<loadFolders><v1.7.5031/><v1.7><li>b</li></v1.7></loadFolders>");
        assert!(names(G, None).is_empty());
        // An empty section of the full version is no first choice: "1.7.6" comes after it as text.
        write("<loadFolders><v1.7.5031/><v1.7.6><li>b</li></v1.7.6></loadFolders>");
        assert_eq!(names(G, None), ["b"]);
        // An empty section is one: the mod then loads nothing.
        write("<loadFolders><v1.6/><v1.5><li>a</li></v1.5></loadFolders>");
        assert!(names(G, None).is_empty());
        // Sections are compared as text, as the game sorts them: 1.5 comes after 1.06.
        write("<loadFolders><v1.06><li>a</li></v1.06><v1.5><li>b</li></v1.5></loadFolders>");
        assert_eq!(names(G, None), ["b"]);

        // Conditions on other mods (IDs without `_steam`, in lower case).
        write(
            r#"<loadFolders><v1.7>
              <li>/</li>
              <li IfModActive="X.Y, z.w">a</li>
              <li IfModActiveAll="x.y,z.w">b</li>
              <li IfModNotActive="x.y">c</li>
            </v1.7></loadFolders>"#,
        );
        assert_eq!(names(G, Some(&[])), ["c", "/"]);
        assert_eq!(names(G, Some(&["x.y"])), ["a", "/"]);
        assert_eq!(names(G, Some(&["x.y", "z.w"])), ["b", "a", "/"]);
        // Unknown which mods are on: all of them.
        assert_eq!(names(G, None), ["c", "b", "a", "/"]);
        // None of a section's folders loads: nothing is.
        write(r#"<loadFolders><v1.7><li IfModActive="x.y">a</li></v1.7></loadFolders>"#);
        assert!(names(G, Some(&[])).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn write_png(path: &Path, w: u32, h: u32, alpha: u8) {
        let img = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba([(x * 4) as u8, (y * 4) as u8, 120, alpha]));
        img.save(path).unwrap();
    }

    fn logged(png: &Path, flipped: Option<bool>, max_size: Option<u32>) -> ManifestEntry {
        ManifestEntry {
            dds: png.with_extension("dds"),
            source: png.to_path_buf(),
            backup: None,
            source_fp: source_fingerprint(png),
            flipped,
            max_size,
            dds_fp: content_fingerprint(&png.with_extension("dds")),
        }
    }

    /// The flip pass over a log.
    fn flip_pass(manifest: &Path, want_flipped: bool) -> OrientationSummary {
        let (tx, _rx) = mpsc::channel();
        fix_orientation_with_manifest(manifest, want_flipped, 4, &tx, &AtomicBool::new(false))
    }

    fn save_png(path: &Path, w: u32, h: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) {
        let img = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba(pixel(x, y)));
        img.save(path).unwrap();
    }

    #[test]
    fn a_texture_made_smaller_is_compared_and_turned() {
        let dir = temp_dir("flip_smaller");
        let png = dir.join("big.png");
        save_png(&png, 256, 128, |x, y| [x as u8, (y * 2) as u8, 90, 255]);
        let small = ConvertOptions {
            flip_vertical: false,
            max_size: Some(128),
        };
        optimize_single_texture(&png, small).unwrap();
        let dds = png.with_extension("dds");
        assert_eq!(detect_orientation(&dds, &png), Ok(Orientation::AsSource));
        let log = dir.join("log.tsv");
        append_manifest(&log, &[logged(&png, None, Some(128))]).unwrap();
        let s = flip_pass(&log, true);
        assert_eq!((s.fixed, s.already_ok, s.outdated, s.errors), (1, 0, 0, 0));
        assert_eq!(detect_orientation(&dds, &png), Ok(Orientation::Flipped));
        // Still the smaller size.
        let bytes = std::fs::read(&dds).unwrap();
        assert_eq!(bytes[16..20], 128u32.to_le_bytes());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_shape_in_the_alpha_alone_has_a_way_up() {
        let dir = temp_dir("flip_alpha");
        let png = dir.join("mask.png");
        save_png(&png, 64, 64, |_, y| [255, 255, 255, if y < 24 { 255 } else { 0 }]);
        let dds = png.with_extension("dds");
        for (flip_vertical, expected) in [(false, Orientation::AsSource), (true, Orientation::Flipped)] {
            let opts = ConvertOptions {
                flip_vertical,
                max_size: None,
            };
            assert_eq!(optimize_single_texture(&png, opts).unwrap(), ConvertOutcome::Bc7);
            assert_eq!(detect_orientation(&dds, &png), Ok(expected));
        }
        // Black: without the alpha there is nothing at all.
        save_png(&png, 64, 64, |_, y| [0, 0, 0, if y < 24 { 255 } else { 0 }]);
        optimize_single_texture(&png, ConvertOptions::default()).unwrap();
        assert_eq!(detect_orientation(&dds, &png), Ok(Orientation::AsSource));
        // The color under full transparency is not seen: it decides nothing.
        let noisy = image::RgbaImage::from_fn(8, 8, |x, y| image::Rgba([(x * 30) as u8, (y * 30) as u8, 0, 0]));
        assert_eq!(mean_abs_diff(&noisy, &image::RgbaImage::new(8, 8)), 0.0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_symmetric_texture_is_settled_once() {
        let dir = temp_dir("flip_symmetric");
        let log = dir.join("log.tsv");
        for (name, max_size) in [("stripes", None), ("smaller", Some(64))] {
            let png = dir.join(format!("{name}.png"));
            save_png(&png, 128, 128, |x, _| [(x * 2) as u8, 40, 90, 255]);
            let opts = ConvertOptions {
                flip_vertical: false,
                max_size,
            };
            optimize_single_texture(&png, opts).unwrap();
            assert_eq!(
                detect_orientation(&png.with_extension("dds"), &png),
                Ok(Orientation::Symmetric)
            );
            append_manifest(&log, &[logged(&png, None, max_size)]).unwrap();
        }
        let before = std::fs::read(dir.join("stripes.dds")).unwrap();
        assert_eq!(count_wrong_orientation(&log, true), 2);
        let s = flip_pass(&log, true);
        assert_eq!((s.fixed, s.already_ok, s.errors), (0, 2, 0));
        assert_eq!(count_wrong_orientation(&log, true), 0, "not wrong for good");
        assert_eq!(flip_pass(&log, true), OrientationSummary::default());
        assert_eq!(
            std::fs::read(dir.join("stripes.dds")).unwrap(),
            before,
            "nothing to turn"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A DDS of another picture (a mod update) tells nothing about the new one: it is made again.
    #[test]
    fn what_can_not_be_told_is_made_again() {
        let dir = temp_dir("flip_unclear");
        let log = dir.join("log.tsv");
        let png = dir.join("tex.png");
        write_png(&png, 64, 64, 255);
        optimize_single_texture(&png, ConvertOptions::default()).unwrap();
        append_manifest(&log, &[logged(&png, None, None)]).unwrap();
        save_png(&png, 64, 64, |x, y| {
            if x < 32 && y < 8 {
                [255, 255, 255, 255]
            } else {
                [200, 0, 0, 255]
            }
        });
        let dds = png.with_extension("dds");
        assert_eq!(detect_orientation(&dds, &png), Ok(Orientation::Unclear));
        let s = flip_pass(&log, true);
        assert_eq!((s.fixed, s.errors), (1, 0));
        assert_eq!(detect_orientation(&dds, &png), Ok(Orientation::Flipped));
        // The log knows which picture it is of now.
        let left = read_manifest(&log);
        assert_eq!(
            (left[0].flipped, &left[0].source_fp),
            (Some(true), &source_fingerprint(&png))
        );

        // The same for a flat new picture, which has no way up at all.
        save_png(&png, 64, 64, |_, _| [0, 255, 0, 255]);
        assert_eq!(flip_pass(&log, false).fixed, 1);
        assert_eq!(detect_orientation(&dds, &png), Ok(Orientation::Symmetric));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_error_is_not_recorded_as_the_right_way_up() {
        let dir = temp_dir("flip_error");
        let log = dir.join("log.tsv");
        let (broken, no_source) = (dir.join("broken.png"), dir.join("no_source.png"));
        write_png(&broken, 64, 64, 255);
        std::fs::write(broken.with_extension("dds"), b"DDS garbage").unwrap();
        std::fs::write(no_source.with_extension("dds"), b"DDS ").unwrap();
        append_manifest(&log, &[logged(&broken, None, None), logged(&no_source, None, None)]).unwrap();
        for _ in 0..2 {
            let s = flip_pass(&log, true);
            assert_eq!((s.fixed, s.already_ok, s.outdated, s.errors), (0, 0, 0, 2));
        }
        assert!(read_manifest(&log).iter().all(|e| e.flipped.is_none()));
        assert_eq!(count_wrong_orientation(&log, true), 2);

        // A log that can't be read is an error too, and stays as it is.
        std::fs::write(&log, b"\xff\xfe").unwrap();
        assert_eq!(flip_pass(&log, true).errors, 1);
        assert_eq!(std::fs::read(&log).unwrap(), b"\xff\xfe");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_last_entry_of_a_dds_counts() {
        let dir = temp_dir("duplicates");
        let log = dir.join("log.tsv");
        let png = dir.join("tex.png");
        write_png(&png, 64, 64, 255);
        optimize_single_texture(&png, ConvertOptions::default()).unwrap();
        append_manifest(&log, &[logged(&png, None, None), logged(&png, Some(true), None)]).unwrap();
        assert_eq!(count_wrong_orientation(&log, true), 0);
        assert_eq!(
            flip_pass(&log, true),
            OrientationSummary::default(),
            "nothing to do by the last one"
        );

        // The other way round: one DDS to turn, once.
        append_manifest(&log, &[logged(&png, None, None)]).unwrap();
        assert_eq!(count_wrong_orientation(&log, true), 1);
        let s = flip_pass(&log, true);
        assert_eq!((s.fixed, s.already_ok, s.errors), (1, 0, 0));
        let left = read_manifest(&log);
        assert_eq!((left.len(), left[0].flipped), (1, Some(true)));

        // Rolled back once, too.
        append_manifest(&log, &left).unwrap();
        let res = rollback_with_manifest(std::slice::from_ref(&dir), &log);
        assert_eq!((res.removed, res.errors), (1, 0));
        assert!(!log.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn threads_do_not_share_a_temporary_file() {
        let dir = temp_dir("parallel");
        // Two pictures of one DDS at once, and many of their own.
        let (a, b, dds) = (dir.join("a.png"), dir.join("b.png"), dir.join("shared.dds"));
        write_png(&a, 64, 64, 255);
        save_png(&b, 128, 128, |x, y| [x as u8, 0, y as u8, 255]);
        let valid: Vec<Vec<u8>> = [&a, &b]
            .map(|png| {
                encode_texture(png, &dds, ConvertOptions::default()).unwrap();
                std::fs::read(&dds).unwrap()
            })
            .into();
        let start = std::sync::Barrier::new(9);
        let over = AtomicBool::new(false);
        std::thread::scope(|s| {
            let writers: Vec<_> = (0..8)
                .map(|i| {
                    let (source, expected) = if i % 2 == 0 { (&a, &valid[0]) } else { (&b, &valid[1]) };
                    let (dds, dir, start) = (&dds, &dir, &start);
                    s.spawn(move || {
                        start.wait();
                        for n in 0..25 {
                            if let Err(e) = encode_texture(source, dds, ConvertOptions::default()) {
                                // Windows may refuse to replace a file somebody has open: access
                                // denied, or a sharing violation. Nothing else may go wrong.
                                let refused = ["(os error 5)", "(os error 32)"].iter().any(|text| e.contains(text));
                                assert!(cfg!(windows) && refused, "{e}");
                            }
                            if n % 5 == 0 {
                                let own = dir.join(format!("own_{i}_{n}.dds"));
                                encode_texture(source, &own, ConvertOptions::default()).unwrap();
                                assert_eq!(&std::fs::read(own).unwrap(), expected);
                            }
                        }
                    })
                })
                .collect();
            // Whoever looks meanwhile sees one or the other, whole.
            let reader = s.spawn(|| {
                start.wait();
                while !over.load(Ordering::Relaxed) {
                    if let Ok(bytes) = std::fs::read(&dds) {
                        assert!(valid.contains(&bytes), "{} bytes", bytes.len());
                    }
                }
            });
            let results: Vec<_> = writers.into_iter().map(|w| w.join()).collect();
            over.store(true, Ordering::Relaxed);
            let seen = reader.join();
            for result in results.into_iter().chain([seen]) {
                if let Err(panic) = result {
                    std::panic::resume_unwind(panic);
                }
            }
        });
        assert!(valid.contains(&std::fs::read(&dds).unwrap()), "one or the other, whole");
        let mut names = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name());
        assert!(names.all(|n| !n.to_string_lossy().ends_with(".tmp")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_that_is_gone_is_not_made_again() {
        let dir = temp_dir("gone_folder");
        let png = dir.join("tex.png");
        write_png(&png, 64, 64, 255);
        let gone = dir.join("removed mod");
        let dds = gone.join("tex.dds");
        assert!(encode_texture(&png, &dds, ConvertOptions::default()).is_err());
        assert!(!gone.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn set_age(path: &Path, secs: u64) {
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(secs))
            .unwrap();
    }

    /// The whole run, with the log in the tests' own folder (no other test may use that one).
    #[test]
    fn a_run_settles_what_mod_updates_changed() {
        let dir = temp_dir("run");
        let textures = dir.join("Mod").join("Textures");
        std::fs::create_dir_all(&textures).unwrap();
        let file = |name: &str| textures.join(name);
        let log = manifest_path();
        let _ = std::fs::remove_file(&log);
        let run = || {
            let (tx, rx) = mpsc::channel();
            let stop = Arc::new(AtomicBool::new(false));
            run_optimization(
                vec![dir.join("Mod")],
                false,
                false,
                ConvertOptions::default(),
                4,
                tx,
                stop,
            );
            rx.iter()
                .find_map(|msg| match msg {
                    OptimizationMsg::Done(s) => Some(s),
                    OptimizationMsg::FileError(e) => panic!("{e}"),
                    _ => None,
                })
                .unwrap()
        };
        let in_log = || {
            let mut names: Vec<String> = read_manifest(&log)
                .iter()
                .map(|e| e.source.file_stem().unwrap().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        };
        for name in ["kept.png", "small.png", "author.png", "author_small.png"] {
            write_png(&file(name), 64, 64, 255);
        }
        assert_eq!(run().bc1, 4);
        assert_eq!(in_log(), ["author", "author_small", "kept", "small"]);
        assert!(read_manifest(&log).iter().all(|e| e.dds_is_ours() == Some(true)));

        // The update: new pictures, two of them small, two with the author's own DDS.
        write_png(&file("small.png"), 32, 32, 255);
        write_png(&file("author_small.png"), 32, 32, 255);
        write_png(&file("author.png"), 128, 128, 255);
        for name in ["author.dds", "author_small.dds"] {
            std::fs::write(file(name), b"the author's").unwrap();
        }
        let s = run();
        assert_eq!((s.bc1, s.bc7, s.errors), (0, 0, 0), "{s:?}");
        assert_eq!((s.outdated, s.up_to_date, s.foreign_dds), (1, 1, 2), "{s:?}");
        assert!(!file("small.dds").exists());
        for name in ["author.dds", "author_small.dds"] {
            assert_eq!(std::fs::read(file(name)).unwrap(), b"the author's", "{name}");
        }
        assert_eq!(in_log(), ["kept"]);
        // From now on they are the author's like any other.
        let s = run();
        assert_eq!(
            (s.outdated, s.up_to_date, s.foreign_dds, s.skipped),
            (0, 1, 2, 1),
            "{s:?}"
        );
        let _ = std::fs::remove_file(&log);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_authors_dds_is_neither_turned_nor_removed() {
        let dir = temp_dir("authors_dds");
        let (log, png) = (dir.join("log.tsv"), dir.join("tex.png"));
        let dds = png.with_extension("dds");
        let backup = dir.join("backup").join("tex.png");
        for size in [64, 32] {
            write_png(&png, 64, 64, 255);
            optimize_single_texture(&png, ConvertOptions::default()).unwrap();
            let mut entry = logged(&png, None, None);
            // The picture is in the backup only.
            move_file(&png, &backup).unwrap();
            write_png(&backup, size, size, 255);
            entry.backup = Some(backup.clone());
            let _ = std::fs::remove_file(&log);
            append_manifest(&log, std::slice::from_ref(&entry)).unwrap();
            assert_eq!(read_manifest(&log), [entry.clone()]);
            std::fs::write(&dds, b"the author's").unwrap();
            assert_eq!(flip_pass(&log, true), OrientationSummary::default(), "{size}");
            assert_eq!(std::fs::read(&dds).unwrap(), b"the author's");
            assert!(png.is_file() && read_manifest(&log).is_empty(), "nothing is lost");
            // Nor by a rollback.
            append_manifest(&log, &[entry]).unwrap();
            let res = rollback_with_manifest(std::slice::from_ref(&dir), &log);
            assert_eq!((res.removed, res.errors), (0, 0));
            assert_eq!(std::fs::read(&dds).unwrap(), b"the author's");
            let _ = std::fs::remove_file(&png);
        }

        // As long as ours was, too: pictures of one size make DDS of one size.
        write_png(&png, 64, 64, 255);
        optimize_single_texture(&png, ConvertOptions::default()).unwrap();
        let entry = logged(&png, None, None);
        let mut bytes = std::fs::read(&dds).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        std::fs::write(&dds, bytes).unwrap();
        assert_eq!(entry.dds_is_ours(), Some(false));

        // Turned, it is still known as ours.
        write_png(&png, 64, 64, 255);
        optimize_single_texture(&png, ConvertOptions::default()).unwrap();
        append_manifest(&log, &[logged(&png, None, None)]).unwrap();
        assert_eq!(flip_pass(&log, true).fixed, 1);
        assert_eq!(read_manifest(&log)[0].dds_is_ours(), Some(true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Logged by an older version, nobody knows what was in the DDS: one much older than the
    /// picture can't have come with it.
    #[test]
    fn without_a_fingerprint_the_dates_decide() {
        let dir = temp_dir("dates");
        let png = dir.join("tex.png");
        let dds = png.with_extension("dds");
        write_png(&png, 32, 32, 255);
        let old = "{dds}\t{png}\t\t1:1\t1\t64";
        let line = old
            .replace("{dds}", &dds.display().to_string())
            .replace("{png}", &png.display().to_string());
        let log = dir.join("log.tsv");
        std::fs::write(&log, line).unwrap();
        let entry = read_manifest(&log).remove(0);
        assert_eq!((entry.max_size, &entry.dds_fp), (Some(64), &None));
        for (dds_age, png_age, goes) in [(0, 0, false), (500, 0, false), (0, 5000, false), (5000, 0, true)] {
            std::fs::write(&dds, b"DDS ").unwrap();
            set_age(&dds, dds_age);
            set_age(&png, png_age);
            assert_eq!(drop_outdated_dds(&entry), Ok(goes), "{dds_age} {png_age}");
            assert_eq!(dds.exists(), !goes);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A mod update made the picture smaller than 64 px, or not a multiple of 4: the old DDS
    /// would go on hiding it.
    #[test]
    fn the_dds_of_a_picture_that_stays_png_goes() {
        for (name, w, h) in [("small", 32, 32), ("odd", 66, 64)] {
            let dir = temp_dir(&format!("outdated_{name}"));
            let log = dir.join("log.tsv");
            let (png, other) = (dir.join("tex.png"), dir.join("other.png"));
            let dds = png.with_extension("dds");
            let make = || {
                for p in [&png, &other] {
                    write_png(p, 64, 64, 255);
                    optimize_single_texture(p, ConvertOptions::default()).unwrap();
                }
                let _ = std::fs::remove_file(&log);
                append_manifest(&log, &[logged(&png, None, None), logged(&other, Some(true), None)]).unwrap();
                write_png(&png, w, h, 255);
            };
            let only_other_is_left = || {
                assert!(!dds.exists() && png.is_file(), "{name}");
                let left = read_manifest(&log);
                assert!(left.len() == 1 && left[0].source == other, "{name}: {left:?}");
            };

            // The flip pass: counted apart, not as turned.
            make();
            let s = flip_pass(&log, true);
            assert_eq!((s.fixed, s.already_ok, s.outdated, s.errors), (0, 0, 1, 0), "{name}");
            only_other_is_left();

            // A conversion run.
            make();
            let outcome = optimize_single_texture(&png, ConvertOptions::default()).unwrap();
            assert!(matches!(
                outcome,
                ConvertOutcome::SkippedSize | ConvertOutcome::SkippedSmall
            ));
            let index = manifest_index(read_manifest(&log));
            let dropped = std::sync::Mutex::new(HashSet::new());
            assert_eq!(settle_skipped(&png, &index, &dropped), Ok(true));
            update_manifest(&log, &[], &dropped.into_inner().unwrap()).unwrap();
            only_other_is_left();

            // Not ours: the author's DDS stays.
            std::fs::write(&dds, b"author").unwrap();
            let dropped = std::sync::Mutex::new(HashSet::new());
            let index = manifest_index(read_manifest(&log));
            assert_eq!(settle_skipped(&png, &index, &dropped), Ok(false));
            assert!(dds.exists() && dropped.into_inner().unwrap().is_empty());
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn an_outdated_dds_goes_only_once_its_picture_is_back() {
        let dir = temp_dir("outdated_backup");
        let png = dir.join("tex.png");
        let backup = dir.join("backup").join("tex.png");
        std::fs::create_dir_all(backup.parent().unwrap()).unwrap();
        std::fs::write(png.with_extension("dds"), b"DDS ").unwrap();
        let mut entry = logged(&png, None, None);
        assert!(drop_outdated_dds(&entry).is_err(), "it is all the mod has");
        assert!(entry.dds.exists());
        write_png(&backup, 32, 32, 255);
        entry.backup = Some(backup.clone());
        drop_outdated_dds(&entry).unwrap();
        assert!(png.is_file() && !backup.exists() && !entry.dds.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Reads (fourcc, mipmap count) from a DDS header.
    fn dds_info(path: &Path) -> (String, u32) {
        let b = std::fs::read(path).unwrap();
        assert_eq!(&b[0..4], b"DDS ");
        let mips = u32::from_le_bytes([b[28], b[29], b[30], b[31]]);
        (String::from_utf8_lossy(&b[84..88]).to_string(), mips)
    }

    #[test]
    fn converts_like_todds_bc7_bc1_with_mipmaps() {
        let dir = temp_dir("convert");
        let opaque = dir.join("opaque.png");
        let transparent = dir.join("transparent.png");
        let odd = dir.join("odd.png");
        let tiny = dir.join("tiny.png");
        write_png(&opaque, 128, 64, 255);
        write_png(&transparent, 64, 64, 128);
        write_png(&odd, 66, 64, 255);
        write_png(&tiny, 32, 32, 255);

        let opts = ConvertOptions::default();
        assert_eq!(optimize_single_texture(&opaque, opts).unwrap(), ConvertOutcome::Bc1);
        let (fourcc, mips) = dds_info(&opaque.with_extension("dds"));
        assert_eq!(fourcc, "DXT1", "BC1 uses the classic DXT1 header");
        assert_eq!(mips, 8, "128x64 -> full chain down to 1x1");

        assert_eq!(
            optimize_single_texture(&transparent, opts).unwrap(),
            ConvertOutcome::Bc7
        );
        let (fourcc, mips) = dds_info(&transparent.with_extension("dds"));
        assert_eq!(fourcc, "DX10", "BC7 needs the DX10 header");
        assert_eq!(mips, 7);

        assert_eq!(
            optimize_single_texture(&odd, opts).unwrap(),
            ConvertOutcome::SkippedSize
        );
        assert!(!odd.with_extension("dds").exists(), "never stretched, left as PNG");
        assert_eq!(
            optimize_single_texture(&tiny, opts).unwrap(),
            ConvertOutcome::SkippedSmall
        );
        let mut names = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name());
        assert!(names.all(|n| !n.to_string_lossy().ends_with(".tmp")));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn same_name_sources_are_left_alone() {
        let dir = temp_dir("same_name");
        let tex = dir.join("Mod").join("Textures").join("Things");
        std::fs::create_dir_all(&tex).unwrap();
        // icon.png and icon.JPG would both become icon.dds; solo.png is on its own.
        write_png(&tex.join("icon.png"), 64, 64, 255);
        std::fs::copy(tex.join("icon.png"), tex.join("icon.JPG")).unwrap();
        write_png(&tex.join("solo.png"), 64, 64, 255);

        let plan = plan_textures(&[dir.join("Mod")], true, false, None, &HashMap::new());
        let names: Vec<String> = plan
            .to_convert
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert_eq!(names, ["solo.png"], "neither icon source is converted");
        assert_eq!(plan.same_name, 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn manifest_rewrite_leaves_no_temp_file() {
        let dir = temp_dir("manifest_tmp");
        let log = dir.join("dds_manifest.tsv");
        let entry = |name: &str| ManifestEntry {
            dds: dir.join(format!("{name}.dds")),
            source: dir.join(format!("{name}.png")),
            backup: None,
            source_fp: Some("1:1".into()),
            flipped: Some(false),
            max_size: None,
            dds_fp: None,
        };
        merge_manifest(&log, &[entry("a"), entry("b")]).unwrap();
        merge_manifest(&log, &[entry("c")]).unwrap();
        assert_eq!(read_manifest(&log).len(), 3);
        assert!(!log.with_extension("tsv.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plan_detects_stale_and_foreign_dds() {
        let dir = temp_dir("plan");
        let tex = dir.join("Mod").join("Textures").join("Things");
        std::fs::create_dir_all(&tex).unwrap();
        let ours_fresh = tex.join("a.png");
        let ours_stale = tex.join("b.png");
        let foreign = tex.join("c.png");
        let new_tex = tex.join("d.png");
        for p in [&ours_fresh, &ours_stale, &foreign, &new_tex] {
            write_png(p, 64, 64, 255);
        }
        for p in [&ours_fresh, &ours_stale, &foreign] {
            std::fs::write(p.with_extension("dds"), b"dds").unwrap();
        }
        let entries = vec![
            ManifestEntry {
                dds: ours_fresh.with_extension("dds"),
                source: ours_fresh.clone(),
                backup: None,
                source_fp: source_fingerprint(&ours_fresh),
                flipped: None,
                max_size: None,
                dds_fp: None,
            },
            ManifestEntry {
                dds: ours_stale.with_extension("dds"),
                source: ours_stale.clone(),
                backup: None,
                source_fp: Some("1:1".into()),
                flipped: None,
                max_size: None,
                dds_fp: None,
            },
        ];
        let manifest = manifest_index(entries);

        let plan = plan_textures(&[dir.join("Mod")], false, false, None, &manifest);
        let mut names: Vec<String> = plan
            .to_convert
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec!["b.png", "d.png"],
            "stale ours + brand new; fresh ours and foreign skipped"
        );
        assert_eq!((plan.up_to_date, plan.foreign_dds), (1, 1));

        let forced = plan_textures(&[dir.join("Mod")], true, false, None, &manifest);
        assert_eq!(
            forced.to_convert.len(),
            3,
            "force re-encodes ours, never the author's DDS"
        );

        // On 1.7 the fresh but unflipped DDS is the wrong way up: re-encoded too.
        let on_waylith = plan_textures(&[dir.join("Mod")], false, true, None, &manifest);
        assert_eq!(
            on_waylith.to_convert.len(),
            3,
            "wrong-way-up ours are redone, the author's DDS still never"
        );
        assert_eq!(on_waylith.up_to_date, 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn backup_path_keeps_folders() {
        let root = PathBuf::from("/backup");
        let p = backup_path_for(&root, Path::new("/mnt/games/Steam/294100/123/Textures/a.png"));
        assert_eq!(p, PathBuf::from("/backup/mnt/games/Steam/294100/123/Textures/a.png"));
    }

    #[cfg(windows)]
    #[test]
    fn backup_path_keeps_drive_and_folders() {
        let root = PathBuf::from(r"C:\backup");
        let p = backup_path_for(&root, Path::new(r"F:\Steam\294100\123\Textures\a.png"));
        assert_eq!(p, PathBuf::from(r"C:\backup\F\Steam\294100\123\Textures\a.png"));
    }

    #[test]
    fn rollback_restores_backup_and_removes_dds() {
        let dir = temp_dir("rollback");
        let tex = dir.join("Mod").join("Textures").join("UI");
        std::fs::create_dir_all(&tex).unwrap();
        let source = tex.join("icon.png");
        let dds = tex.join("icon.dds");
        let backup = dir.join("backup").join("icon.png");
        std::fs::create_dir_all(backup.parent().unwrap()).unwrap();
        std::fs::write(&backup, b"png").unwrap();
        std::fs::write(&dds, b"dds").unwrap();

        // Legacy DDS (no manifest entry) in an excluded UI folder, with its PNG twin.
        let legacy_png = tex.join("legacy.png");
        let legacy_dds = tex.join("legacy.dds");
        std::fs::write(&legacy_png, b"png").unwrap();
        std::fs::write(&legacy_dds, b"dds").unwrap();

        let manifest = dir.join("manifest.tsv");
        append_manifest(
            &manifest,
            &[ManifestEntry {
                dds: dds.clone(),
                source: source.clone(),
                backup: Some(backup.clone()),
                source_fp: None,
                flipped: None,
                max_size: None,
                dds_fp: None,
            }],
        )
        .unwrap();

        let res = rollback_with_manifest(&[dir.join("Mod")], &manifest);
        assert_eq!(res.restored, 1);
        assert_eq!(res.removed, 1, "only the logged DDS is removed");
        assert_eq!(res.errors, 0);
        assert!(source.is_file(), "source restored");
        assert!(!dds.exists(), "logged dds removed");
        assert!(legacy_dds.exists(), "unlogged dds is kept until the user agrees");
        assert_eq!(res.unlogged, vec![legacy_dds.clone()]);
        assert!(!manifest.exists(), "manifest cleared");

        assert_eq!(delete_files(&res.unlogged), (1, 0));
        assert!(!legacy_dds.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn vram_estimate_counts_only_textures_that_get_compressed() {
        let dir = temp_dir("vram");
        write_png(&dir.join("big.png"), 256, 128, 255); // compressed: 32768 px
        write_png(&dir.join("tiny.png"), 32, 32, 255); // < 64 px: stays PNG
        write_png(&dir.join("odd.png"), 130, 64, 255); // not a multiple of 4: stays PNG
        assert_eq!(compressed_pixels(&dir.join("big.png")), 256 * 128);
        assert_eq!(compressed_pixels(&dir.join("tiny.png")), 0);
        assert_eq!(compressed_pixels(&dir.join("odd.png")), 0);

        let summary = TextureSummary {
            pixels: 3 * 1024 * 1024,
            ..Default::default()
        };
        // RGBA: 4 bytes per pixel + a third for mipmaps; BC7: 1 byte per pixel + a third.
        assert_eq!(summary.vram_estimate(), (16 * 1024 * 1024, 4 * 1024 * 1024));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rollback_of_one_mod_keeps_the_others() {
        let dir = temp_dir("rollback_one");
        let manifest = dir.join("manifest.tsv");
        // Two mods, one of them a prefix of the other's name ("Mod" / "Mod2").
        let mut entries = Vec::new();
        let mut files = Vec::new();
        for name in ["Mod", "Mod2"] {
            let tex = dir.join(name).join("Textures").join("Things");
            std::fs::create_dir_all(&tex).unwrap();
            let (source, dds) = (tex.join("a.png"), tex.join("a.dds"));
            let backup = dir.join("backup").join(name).join("a.png");
            std::fs::create_dir_all(backup.parent().unwrap()).unwrap();
            std::fs::write(&backup, b"png").unwrap();
            std::fs::write(&dds, b"dds").unwrap();
            entries.push(ManifestEntry {
                dds: dds.clone(),
                source: source.clone(),
                backup: Some(backup),
                source_fp: None,
                flipped: Some(false),
                max_size: None,
                dds_fp: None,
            });
            files.push((source, dds));
        }
        append_manifest(&manifest, &entries).unwrap();

        let res = rollback_in(&[dir.join("Mod")], &manifest, true);
        assert_eq!((res.restored, res.removed, res.errors), (1, 1, 0));
        assert!(files[0].0.is_file() && !files[0].1.exists(), "Mod rolled back");
        assert!(!files[1].0.exists() && files[1].1.is_file(), "Mod2 untouched");
        let left = read_manifest(&manifest);
        assert_eq!(left.len(), 1, "Mod2 stays in the log");
        assert_eq!(left[0].dds, files[1].1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn target_dimensions_preserves_aspect_ratio_and_guarantees_multiples_of_4() {
        assert_eq!(target_dimensions(4096, 4096, Some(2048)), (2048, 2048));
        assert_eq!(target_dimensions(3840, 2160, Some(2048)), (2048, 1152));
        assert_eq!(target_dimensions(2500, 1500, Some(1024)), (1024, 616));
        assert_eq!(target_dimensions(100, 3000, Some(512)), (16, 512));
        assert_eq!(target_dimensions(1024, 1024, Some(2048)), (1024, 1024));
        assert_eq!(target_dimensions(1024, 1024, None), (1024, 1024));
        // Clamp to max_s and minimum 4
        let (w, h) = target_dimensions(5000, 2, Some(512));
        assert_eq!(w, 512);
        assert_eq!(h, 4);
    }

    #[test]
    fn encode_texture_with_max_size_downscales_to_requested_limit() {
        let dir = temp_dir("encode_max_size");
        let png = dir.join("wide.png");
        write_png(&png, 512, 256, 255);
        let dds = png.with_extension("dds");

        let opts = ConvertOptions {
            flip_vertical: false,
            max_size: Some(256),
        };
        assert_eq!(optimize_single_texture(&png, opts).unwrap(), ConvertOutcome::Bc1);
        assert!(dds.is_file());

        let bytes = std::fs::read(&dds).unwrap();
        let height = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
        let width = u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        assert_eq!((width, height), (256, 128), "downscaled 512x256 -> 256x128");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plan_textures_re_encodes_when_max_size_setting_differs() {
        let dir = temp_dir("plan_max_size");
        let tex = dir.join("Mod").join("Textures").join("Things");
        std::fs::create_dir_all(&tex).unwrap();
        let png = tex.join("art.png");
        write_png(&png, 1600, 800, 255);
        let dds = png.with_extension("dds");
        std::fs::write(&dds, b"dds").unwrap();

        let manifest = manifest_index(vec![ManifestEntry {
            dds: dds.clone(),
            source: png.clone(),
            backup: None,
            source_fp: source_fingerprint(&png),
            flipped: Some(false),
            max_size: Some(2048),
            dds_fp: None,
        }]);

        // Same size setting -> up to date
        let plan_same = plan_textures(&[dir.join("Mod")], false, false, Some(2048), &manifest);
        assert_eq!(plan_same.up_to_date, 1);
        assert_eq!(plan_same.to_convert.len(), 0);

        // Different size setting -> to_convert (re-encode)
        let plan_smaller = plan_textures(&[dir.join("Mod")], false, false, Some(1024), &manifest);
        assert_eq!(plan_smaller.up_to_date, 0);
        assert_eq!(plan_smaller.to_convert.len(), 1);

        // No limit: 1600 px fits under 2048 too, it comes out the same, nothing to redo.
        let plan_none = plan_textures(&[dir.join("Mod")], false, false, None, &manifest);
        assert_eq!(plan_none.up_to_date, 1);
        assert_eq!(plan_none.to_convert.len(), 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn vram_saved_by_limit_calculates_correct_savings() {
        let summary = TextureSummary {
            pixels: 4096 * 4096,
            resized_pixels: 2048 * 2048,
            ..Default::default()
        };
        // 16M px -> 4M px. Saved 12M px. With mips (+ 1/3) = 16M bytes = 16 MB.
        assert_eq!(summary.vram_saved_by_limit(), 16 * 1024 * 1024);
    }

    #[test]
    fn vram_critical_threshold_test() {
        let rep_critical = VramReport {
            total_vram_bytes: 10_000_000_000,
            estimated_used_bytes: 8_500_000_000, // 85%
            heavy_mods: vec![("Heavy Mod".into(), 4_000_000_000)],
            ..Default::default()
        };
        assert!(rep_critical.is_critical());

        let rep_ok = VramReport {
            total_vram_bytes: 10_000_000_000,
            estimated_used_bytes: 7_500_000_000, // 75%
            heavy_mods: vec![],
            ..Default::default()
        };
        assert!(!rep_ok.is_critical());

        let rep_no_total = VramReport {
            total_vram_bytes: 0,
            estimated_used_bytes: 999_999_999,
            heavy_mods: vec![],
            ..Default::default()
        };
        assert!(!rep_no_total.is_critical());
    }

    #[test]
    fn detect_dedicated_vram_smoke() {
        let vram = detect_dedicated_vram();
        #[cfg(target_os = "windows")]
        {
            // On a dev PC with a dedicated GPU (e.g. RX 5700 XT), this returns the VRAM in bytes.
            // In headless CI or VMs it may be 0, so we check that it runs safely and returns a valid value.
            assert!(vram < u64::MAX);
        }
        #[cfg(not(target_os = "windows"))]
        assert_eq!(vram, 0);
    }

    #[test]
    fn check_vram_usage_and_cache_test() {
        use crate::game_install::GameEngine;
        let dir = temp_dir("vram_check");
        let mod_dir = dir.join("TestMod");
        let tex_dir = mod_dir.join("Textures");
        std::fs::create_dir_all(&tex_dir).unwrap();
        let png = tex_dir.join("test.png");
        write_png(&png, 64, 64, 255);
        let dds = tex_dir.join("test.dds");
        std::fs::write(&dds, vec![0u8; 1024]).unwrap();

        let mods = vec![("Test Mod".to_string(), mod_dir.clone())];
        let mut cache = HashMap::new();

        // 1st pass: cache miss, calculates usage
        let (report1, new_cache) = check_vram_usage(&mods, &HashSet::new(), GameEngine::Unity, None, false, &cache);
        assert!(report1.estimated_used_bytes > 0);
        assert_eq!(new_cache.len(), 1);

        for (p, mtime, bytes) in new_cache {
            cache.insert(p, (mtime, bytes));
        }

        // 2nd pass: cache hit, gives exact same used bytes
        let (report2, new_cache2) = check_vram_usage(&mods, &HashSet::new(), GameEngine::Unity, None, false, &cache);
        assert_eq!(report1.estimated_used_bytes, report2.estimated_used_bytes);
        assert_eq!(new_cache2.len(), 0, "no new items should be cached on cache hit");

        // A texture changed deep inside a subfolder: estimated again.
        let deep = tex_dir.join("Things").join("Item");
        std::fs::create_dir_all(&deep).unwrap();
        write_png(&deep.join("new.png"), 128, 128, 255);
        let (report3, new_cache3) = check_vram_usage(&mods, &HashSet::new(), GameEngine::Unity, None, false, &cache);
        assert_eq!(new_cache3.len(), 1);
        assert!(report3.estimated_used_bytes > report2.estimated_used_bytes);
        for (p, mtime, bytes) in new_cache3 {
            cache.insert(p, (mtime, bytes));
        }

        // The game's texture compression turned on: the same files are estimated anew.
        let (report4, new_cache4) = check_vram_usage(&mods, &HashSet::new(), GameEngine::Unity, None, true, &cache);
        assert_eq!(new_cache4.len(), 1);
        assert!(report4.estimated_used_bytes < report3.estimated_used_bytes);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn png_the_game_compresses_counts_a_quarter() {
        use crate::game_install::GameEngine;
        let dir = temp_dir("vram_game_compression");
        let tex = dir.join("Mod").join("Textures").join("Things").join("Pawn");
        std::fs::create_dir_all(&tex).unwrap();
        // Divisible by 4: compressed by the game. 130x130: not, it stays RGBA.
        write_png(&tex.join("body.png"), 256, 128, 128);
        write_png(&tex.join("odd.png"), 130, 130, 128);
        let mips = |b: u64| b + b / 3;
        let m = dir.join("Mod");
        assert_eq!(
            estimate_mod_vram(&m, GameEngine::Unity, None, false),
            mips(256 * 128 * 4) + mips(130 * 130 * 4)
        );
        assert_eq!(
            estimate_mod_vram(&m, GameEngine::Unity, None, true),
            mips(256 * 128) + mips(130 * 130 * 4)
        );
        // 1.7 compresses everything, whatever the option.
        assert_eq!(
            estimate_mod_vram(&m, GameEngine::Waylith, None, false),
            mips(256 * 128) + mips(130 * 130)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn texture_compression_option_is_read_from_prefs() {
        assert_eq!(
            prefs_texture_compression("<PrefsData>\n  <textureCompression>False</textureCompression>\n</PrefsData>"),
            Some(false)
        );
        assert_eq!(
            prefs_texture_compression("<PrefsData><textureCompression> True </textureCompression></PrefsData>"),
            Some(true)
        );
        assert_eq!(
            prefs_texture_compression("<PrefsData><uiScale>1</uiScale></PrefsData>"),
            None
        );

        let dir = temp_dir("vram_prefs");
        // No Prefs.xml yet: the game's default, on.
        assert!(game_compresses_textures(Some(&dir)));
        assert!(game_compresses_textures(None));
        std::fs::write(
            dir.join("Prefs.xml"),
            "<PrefsData><textureCompression>False</textureCompression></PrefsData>",
        )
        .unwrap();
        assert!(!game_compresses_textures(Some(&dir)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn vram_estimate_counts_only_loaded_folders_and_all_texture_kinds() {
        use crate::game_install::GameEngine;
        let dir = temp_dir("vram_folders");
        let m = dir.join("Mod");
        // Old and current version folders, an apparel texture (skipped by the optimizer,
        // still in video memory).
        for (sub, side) in [
            ("1.5/Textures", 256u32),
            ("1.6/Textures/Things/Apparel", 128),
            ("Textures", 64),
        ] {
            std::fs::create_dir_all(m.join(sub)).unwrap();
            write_png(&m.join(sub).join("t.png"), side, side, 255);
        }
        let px = |s: u64| (s * s * 4) + (s * s * 4) / 3;
        // 1.6: root + 1.6, not 1.5.
        assert_eq!(
            estimate_mod_vram(&m, GameEngine::Unity, Some("1.6.4633 rev1261"), false),
            px(128) + px(64)
        );
        // 1.5: root + 1.5.
        assert_eq!(
            estimate_mod_vram(&m, GameEngine::Unity, Some("1.5.4409"), false),
            px(256) + px(64)
        );

        // loadFolders.xml decides, for this version.
        std::fs::write(
            m.join("loadFolders.xml"),
            "<loadFolders>\n  <v1.5>\n    <li>/</li>\n  </v1.5>\n  <v1.6>\n    <li>1.5</li>\n    <li IfModActive=\"x.y\">/</li>\n  </v1.6>\n</loadFolders>",
        )
        .unwrap();
        assert_eq!(
            estimate_mod_vram(&m, GameEngine::Unity, Some("1.6.1"), false),
            px(256) + px(64)
        );
        assert_eq!(estimate_mod_vram(&m, GameEngine::Unity, Some("1.5.1"), false), px(64));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unreadable_log_is_left_alone() {
        let dir = temp_dir("bad_log");
        let textures = dir.join("Mod").join("Textures");
        std::fs::create_dir_all(&textures).unwrap();
        std::fs::write(textures.join("a.dds"), b"DDS ").unwrap();
        std::fs::write(textures.join("a.png"), b"png").unwrap();
        let log = dir.join("log.tsv");
        let bytes = b"C:\\a.dds\tC:\\a.png\n\xff\xfe\n";
        std::fs::write(&log, bytes).unwrap();

        let res = rollback_with_manifest(&[dir.join("Mod")], &log);
        assert_eq!((res.errors, res.removed), (1, 0));
        assert!(res.unlogged.is_empty(), "nobody knows whose the DDS are");
        let entry = ManifestEntry {
            dds: "b.dds".into(),
            source: "b.png".into(),
            backup: None,
            source_fp: None,
            flipped: None,
            max_size: None,
            dds_fp: None,
        };
        assert!(merge_manifest(&log, &[entry]).is_err());
        assert_eq!(std::fs::read(&log).unwrap(), bytes);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_copy_never_looks_like_the_picture() {
        struct Breaks(bool);
        impl std::io::Read for Breaks {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if std::mem::replace(&mut self.0, true) {
                    return Err(std::io::Error::other("disk gone"));
                }
                buf[..4].copy_from_slice(b"half");
                Ok(4)
            }
        }
        let dir = temp_dir("broken_copy");
        let to = dir.join("a.png");
        assert!(copy_whole(&mut Breaks(false), None, &to).is_err());
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            0,
            "no half file, no temp file"
        );

        let time = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        copy_whole(&mut &b"whole"[..], Some(time), &to).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"whole");
        assert_eq!(source_fingerprint(&to).as_deref(), Some("5:1700000000"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sibling_pictures_in_any_letter_case() {
        let dir = temp_dir("siblings");
        for name in ["a.PNG", "b.jpeg", "c.txt"] {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        let mut stems = ImageStems::new();
        let found = ["a", "b", "c", "d"].map(|n| has_sibling_image_source(&dir.join(format!("{n}.dds")), &mut stems));
        assert_eq!(found, [true, true, false, false]);
        assert!(stems.len() <= 1, "the folder is listed once");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rollback_keeps_manifest_entry_when_backup_is_missing() {
        let dir = temp_dir("rollback_missing_backup");
        let tex_dir = dir.join("Mod").join("Textures");
        std::fs::create_dir_all(&tex_dir).unwrap();
        let dds = tex_dir.join("wall.dds");
        let src = tex_dir.join("wall.png");
        let missing_backup = dir.join("backup").join("wall.png");
        std::fs::write(&dds, b"DDS ").unwrap();

        let manifest = dir.join("dds_manifest.tsv");
        append_manifest(
            &manifest,
            &[ManifestEntry {
                dds: dds.clone(),
                source: src,
                backup: Some(missing_backup),
                source_fp: None,
                flipped: Some(false),
                max_size: None,
                dds_fp: None,
            }],
        )
        .unwrap();

        let res = rollback_in(&[dir.join("Mod")], &manifest, true);
        assert_eq!(res.errors, 1, "missing backup must be reported as an error");
        assert!(dds.is_file(), "DDS must not be deleted without its source");
        assert_eq!(
            read_manifest(&manifest).len(),
            1,
            "manifest entry must be retained when rollback could not restore source"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
