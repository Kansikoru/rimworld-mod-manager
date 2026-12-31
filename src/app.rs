use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;

use eframe::egui::{self, CornerRadius};

use crate::analyzer::{analyze_rimworld_log, detect_rimworld_log_paths, LogReport};
use crate::categories::ModCategory;
use crate::cleaner::{delete_mods, delete_translation_mods, unsubscribe_and_delete_single};
use crate::community_rules::CommunityDatabase;
use crate::dependencies::{validate_dependencies, DependencyProblem, DependencyReport};
use crate::game_install::known_launch_flags;
use crate::i18n::{fmt, tr, I18n, Language, TranslationKey};
use crate::matcher::{classify_and_link_translations, filter_and_rank_workshop_translations};
use crate::models::{is_optimizer_blacklisted, is_protected_package_id, ModInfo, TranslationTargetLang};
use crate::mods_config::{get_default_mods_config_path, read_active_mods, save_active_mods};
use crate::optimizer::{
    default_cpu_threads, dirs_from_mods, rollback_dds_async, run_optimization, texture_summary_async,
    total_system_threads, ConvertOptions, OptimizationMsg, OptimizeScope, RollbackResult, TextureSummary,
};
use crate::scanner::scan_mods;
use crate::sorter::sort_load_order_with_db;
use crate::steam::{detect_steam_paths, launch_rimworld, SteamPaths};
use crate::ui::components::{button_if, primary_button, secondary_button, wrapped, ButtonStyle, NavEnd};
use crate::ui::icons::*;
use crate::ui::theme::THEME;
use crate::ui::windows;
use crate::workshop_search::{search_steam_workshop, WorkshopItemResult};

mod analyzer_tab;
pub mod backups_tab;
mod bisect_tab;
pub mod collection_export;
pub mod content_check;
pub mod drop_install;
mod machine_translation;
mod modpacks_tab;
mod mods;
mod optimizer_tab;
pub mod pack_delete;
mod picture;
mod program_update;
mod report;
mod saves_tab;
pub mod smart_colony_tab;
mod steamcmd_tab;
mod tab_windows;
mod translations_tab;
pub mod updated_mods;
mod workshop_tab;

pub use analyzer_tab::AnalyzerState;
pub use bisect_tab::BisectUiState;
pub use machine_translation::{MachineTranslation, Made};
pub use modpacks_tab::{MissingMods, ModpacksState};
pub use mods::ActiveHistory;
pub use optimizer_tab::OptimizerState;
pub use picture::Picture;
pub use program_update::{ProgramUpdate, UpdateStep};
pub use report::ReportState;
pub use saves_tab::SavesState;
pub use steamcmd_tab::SteamCmdState;
pub use translations_tab::{ListedMods, NoTranslations, Translated, TranslationsSection, TranslationsState};
pub use workshop_tab::WorkshopTabState;

/// The icon a tab gets in a narrow window.
fn tab_icon(tab: AppTab) -> egui::ImageSource<'static> {
    match tab {
        AppTab::Mods => ICON_MODS,
        AppTab::Workshop => ICON_STEAM,
        AppTab::Sets => ICON_COPY,
        AppTab::Saves => ICON_SAVE,
        AppTab::Translations => ICON_TRANSLATIONS,
        AppTab::Optimizer => ICON_OPTIMIZER,
        AppTab::Analyzer => ICON_SEARCH,
        AppTab::Settings => ICON_SETTINGS,
    }
}

fn ignored_duplicates_path() -> PathBuf {
    crate::game_install::manager_data_dir().join("ignored_duplicates.json")
}

fn load_ignored_duplicates(path: &Path) -> HashMap<String, Vec<PathBuf>> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save_ignored_duplicates(path: &Path, ignored: &HashMap<String, Vec<PathBuf>>) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let text = serde_json::to_string_pretty(ignored).map_err(std::io::Error::other)?;
    crate::fs_util::write_atomic(path, text)
}

/// Runs its function when dropped: at the end of a job, however it ends (a panic too).
struct OnDrop<F: FnMut()>(F);

impl<F: FnMut()> Drop for OnDrop<F> {
    fn drop(&mut self) {
        (self.0)();
    }
}

/// Wakes the window up when a background job ends. Must outlive the job's `Sender`, or the
/// window would look before the channel is closed.
fn repaint_on_drop(ctx: Option<egui::Context>) -> OnDrop<impl FnMut()> {
    OnDrop(move || {
        if let Some(ctx) = &ctx {
            ctx.request_repaint();
        }
    })
}

/// A background job that ended without a result: it panicked.
#[derive(Debug, PartialEq, Eq)]
struct TaskLost;

fn task_lost() -> String {
    tr!(
        "фоновая задача прервалась из-за внутренней ошибки",
        "the background task was cut short by an internal error",
        "后台任务因内部错误而中断"
    )
    .to_string()
}

/// The result of a job with one, once it has ended; `rx` is empty from then on, also when the
/// job broke down (a receiver kept after that would keep its feature "busy" for good).
fn take_finished<T>(rx: &mut Option<Receiver<T>>) -> Option<Result<T, TaskLost>> {
    let result = match rx.as_ref()?.try_recv() {
        Ok(value) => Ok(value),
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => Err(TaskLost),
    };
    *rx = None;
    Some(result)
}

/// What a job has sent so far, and whether its channel is closed.
fn drain<T>(rx: &Receiver<T>) -> (Vec<T>, bool) {
    let mut messages = Vec::new();
    loop {
        match rx.try_recv() {
            Ok(message) => messages.push(message),
            Err(e) => return (messages, e == TryRecvError::Disconnected),
        }
    }
}

/// Finds an installed mod by package ID: case-insensitive, and understands the `_steam`
/// suffix RimWorld adds to a Workshop copy when a local copy with the same ID also exists.
pub fn find_mod_in<'a>(all_mods: &'a [ModInfo], id: &str) -> Option<&'a ModInfo> {
    let by_id = |needle: &str| all_mods.iter().find(|m| m.package_id.eq_ignore_ascii_case(needle));
    by_id(id).or_else(|| {
        let lower = id.to_lowercase();
        lower.strip_suffix("_steam").and_then(by_id)
    })
}

/// Empty filter shows everything; otherwise the mod needs at least one of the categories.
/// Mods that are not on disk (`None`) are hidden while a filter is active.
pub fn passes_category_filter(filter: &std::collections::HashSet<ModCategory>, m: Option<&ModInfo>) -> bool {
    filter.is_empty()
        || m.map(|m| m.categories.iter().any(|c| filter.contains(c)))
            .unwrap_or(false)
}

/// Order of the available mods list (F9 of the plan). `Default` keeps the scan order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InactiveSort {
    #[default]
    Default,
    Name,
    /// Workshop subscribers, most first (fetched from Steam when chosen).
    Subscribers,
    /// Latest Workshop update, newest first.
    Updated,
    /// Folder size on disk, largest first.
    Size,
    /// Folder created (mod downloaded or copied), newest first.
    Added,
}

impl InactiveSort {
    pub const ALL: [InactiveSort; 6] = [
        InactiveSort::Default,
        InactiveSort::Name,
        InactiveSort::Subscribers,
        InactiveSort::Updated,
        InactiveSort::Size,
        InactiveSort::Added,
    ];

    pub fn key(self) -> TranslationKey {
        match self {
            InactiveSort::Default => TranslationKey::SortDefault,
            InactiveSort::Name => TranslationKey::SortName,
            InactiveSort::Subscribers => TranslationKey::SortSubscribers,
            InactiveSort::Updated => TranslationKey::SortUpdated,
            InactiveSort::Size => TranslationKey::SortSize,
            InactiveSort::Added => TranslationKey::SortAdded,
        }
    }

    /// Needs Steam's data of the Workshop items.
    pub fn needs_workshop(self) -> bool {
        matches!(self, InactiveSort::Subscribers | InactiveSort::Updated)
    }
}

/// DLCs a mod requires in its About.xml (F9 of the plan), lowercase IDs in DLC order.
pub fn required_dlcs(m: &ModInfo) -> Vec<&'static str> {
    crate::sorter::CANON_OFFICIAL_ORDER
        .iter()
        .copied()
        .filter(|dlc| dlc.starts_with("ludeon.rimworld."))
        .filter(|dlc| m.dependencies.iter().any(|d| d.trim().eq_ignore_ascii_case(dlc)))
        .collect()
}

/// "ludeon.rimworld.biotech" -> "Biotech" (DLC names are the same in every language).
pub fn dlc_name(id: &str) -> String {
    let short = id.rsplit('.').next().unwrap_or(id);
    let mut chars = short.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// Mods of `before` that are not in `now` and that a save's `save_ids` lists (Core is never
/// turned off, so it is left out). Letter case doesn't matter.
pub fn turned_off_from_save(before: &[String], now: &[String], save_ids: &[String]) -> Vec<String> {
    let now: std::collections::HashSet<String> = now.iter().map(|id| id.to_lowercase()).collect();
    before
        .iter()
        .filter(|id| !now.contains(&id.to_lowercase()) && !is_protected_package_id(id))
        .filter(|id| save_ids.iter().any(|s| s.eq_ignore_ascii_case(id)))
        .cloned()
        .collect()
}

/// Folder size in bytes (all files below it).
pub fn folder_size(dir: &Path) -> u64 {
    walkdir::WalkDir::new(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .filter(|md| md.is_file())
        .map(|md| md.len())
        .sum()
}

/// When the folder was created (Unix seconds), or modified where creation isn't known.
pub fn folder_added(dir: &Path) -> Option<u64> {
    let md = std::fs::metadata(dir).ok()?;
    let t = md.created().or_else(|_| md.modified()).ok()?;
    t.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteKind {
    /// "Delete all translations" for the selected language
    Translations,
    /// A single mod (trash icon)
    Single,
    /// Mods chosen in the mod lists' context menu
    Mods,
    /// Unsubscribe only: Steam removes the files itself
    Unsubscribe,
    /// Folders to the Recycle Bin, then the mods are downloaded again
    Reinstall,
    /// Not a deletion: keep the installed version (`freeze.rs`)
    Freeze,
    /// Not a deletion either: let the mod update again
    Unfreeze,
}

/// A mod a background deletion works on: package ID, folder, Workshop ID.
type DeleteTarget = (String, PathBuf, Option<String>);

/// What a finished background deletion reports back.
#[derive(Debug, Default)]
pub struct DeleteDone {
    pub message: String,
    /// The Steam step worked (for `Unsubscribe`: the mods are unsubscribed).
    pub steam_ok: bool,
    /// Workshop IDs Steam unsubscribed from, and those it didn't answer about (`Unsubscribe`).
    pub unsubscribed: Vec<String>,
    pub not_yet: Vec<String>,
}

/// A Workshop collection's ID and its mods (or why they didn't load).
pub type CollectionMods = (String, Result<Vec<crate::workshop_browse::WorkshopItem>, String>);

/// Workshop ID of a mod: from the Workshop folder, or a local copy kept in a folder named
/// by its ID (SteamCMD downloads).
pub fn workshop_id_of(m: &ModInfo) -> Option<String> {
    m.workshop_id()
}

/// The Workshop items that are installed, by subscription or by SteamCMD.
pub fn workshop_ids_of(mods: &[ModInfo]) -> HashSet<String> {
    mods.iter().filter_map(workshop_id_of).collect()
}

/// Workshop ID to read a mod's change notes by: `workshop_id_of`, and for a frozen copy
/// (its folder has the mod's name) the ID its freeze mark remembers.
pub fn changelog_id_of(m: &ModInfo) -> Option<String> {
    workshop_id_of(m).or_else(|| {
        m.frozen
            .then(|| crate::freeze::read(&m.dir_path))
            .flatten()
            .and_then(|f| f.workshop_id)
    })
}

/// A mod that came from the Workshop and isn't frozen yet can be frozen.
pub fn can_freeze(m: &ModInfo) -> bool {
    !m.frozen && workshop_id_of(m).is_some()
}

/// Deletion waiting for the user's confirmation in a modal window.
#[derive(Debug, Clone)]
pub struct PendingDelete {
    pub kind: DeleteKind,
    pub ids: Vec<String>,
    pub names: Vec<String>,
    /// Set-aside copies of these mods, which no package ID leads to.
    pub copies: Vec<ModInfo>,
    /// The modpack or collection that goes with its mods.
    pub pack: Option<pack_delete::Pack>,
}

/// Question shown in a modal window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingQuestion {
    /// "Play" pressed with an unsaved load order.
    LaunchUnsaved,
    /// Window closed with an unsaved load order.
    CloseUnsaved,
    /// Rollback found DDS files that are not in the manager's log (old optimizer, RimPy
    /// or the mod author). Each has a PNG/JPG next to it.
    LegacyDds(Vec<PathBuf>),
    /// An older version of a mod (package ID) is to be brought back.
    RestoreVersion(String, crate::mod_versions::Version),
    /// An edit turned off mods the newest save is made with (F9 of the plan, item 24).
    RemovedFromSave { save: String, names: Vec<String> },
    /// A mod the log points at (the first) and what goes off with it.
    TurnOff(Vec<String>),
    /// Machine translations of several mods, by the mods' IDs.
    RemoveTranslations(Vec<String>),
    /// Smart Colony QoL is to be turned on; these active mods go off for it.
    SmartColony(Vec<String>),
    /// Mods dropped on the window, some of them installed already.
    InstallDropped(Vec<drop_install::Incoming>),
    /// A mod of the Workshop is to be downloaded, and others it needs aren't here.
    DownloadNeeds {
        id: String,
        title: String,
        needs: Vec<crate::workshop_browse::WorkshopItem>,
    },
    /// Settings were loaded from a file: restart now or later (item 22).
    RestartAfterImport,
    /// The first start: turn the seasonal look on or not (asked once).
    Seasons,
    /// Active mod textures exceed ~80% of dedicated video memory (V2).
    VramWarning {
        estimated_bytes: u64,
        total_vram_bytes: u64,
        heavy_mods: Vec<(String, u64)>,
        /// Measured in the game (companion), not estimated from the files.
        measured: bool,
    },
}

/// Window for a mod set action that needs a name or a confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModListDialog {
    /// Save the current load order as a new set.
    SaveAs {
        name: String,
        error: Option<String>,
    },
    Rename {
        from: String,
        name: String,
        error: Option<String>,
    },
    Delete {
        name: String,
    },
    /// F5: import a Steam Workshop collection by URL (or a list of Workshop links).
    Collection {
        url: String,
        error: Option<String>,
    },
}

/// What a modpack is compared with in the "Compare" window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompareWith {
    /// The list on the Mods tab.
    Current,
    Modpack(String),
    Save(String),
}

/// The "Compare" window of the Modpacks tab: a modpack against another list.
#[derive(Debug, Clone)]
pub struct SetCompare {
    pub first: String,
    pub with: CompareWith,
    pub result: crate::modlists::Comparison,
    /// Mod names by lowercase package ID.
    pub names: HashMap<String, String>,
}

/// The "What changed" window: a Workshop mod's change notes.
#[derive(Debug, Clone)]
pub struct ChangelogWindow {
    pub workshop_id: String,
    pub title: String,
    /// When the installed copy was published (unix seconds), if the mod is installed and
    /// Steam's record (or the freeze mark) says so: later notes are what an update brings.
    pub installed: Option<u64>,
    /// `None` while the page is downloaded.
    pub notes: Option<Result<Vec<crate::changelog::ChangeNote>, String>>,
    /// Shown in the list of updated mods instead of a window of their own.
    pub in_list: bool,
}

/// A downloaded change notes page: Workshop ID, the installed copy's time, the notes.
type ChangelogLoaded = (String, Option<u64>, Result<Vec<crate::changelog::ChangeNote>, String>);

/// F7: window for renaming or deleting a save file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveDialog {
    Rename {
        from: String,
        name: String,
        error: Option<String>,
    },
    Delete {
        name: String,
    },
}

/// Translations of one mod found by the modpack-wide search.
#[derive(Debug, Clone)]
pub struct ModTranslations {
    /// The mod's package ID (lowercase): its row in the mod list gets a hint (T2).
    pub package_id: String,
    pub mod_name: String,
    pub items: Vec<WorkshopItemResult>,
    /// The mod has a translation on disk already.
    pub has_installed: bool,
}

/// Messages from the modpack-wide translation search.
pub enum BatchSearchMsg {
    Progress {
        done: usize,
        total: usize,
    },
    /// What Steam knows about one mod; often nothing.
    Answer(ModTranslations),
    Done {
        searched: usize,
        errors: usize,
        cancelled: bool,
    },
}

/// A Workshop preview image: being downloaded, shown, or not available.
pub enum PreviewSlot {
    Loading,
    Ready(egui::TextureHandle),
    Failed,
}

/// Messages from the "find by name" search (D1).
pub enum NameSearchMsg {
    Found(usize, Vec<crate::name_search::NameMatch>),
    Failed(usize),
    Done,
}

/// Mods being dragged with the mouse (F1).
#[derive(Debug, Clone)]
pub struct ModDrag {
    /// Dragged mods in list order: IDs from the active list, or package IDs from the available list.
    pub ids: Vec<String>,
    pub from_active: bool,
    /// Text of the label that follows the cursor: the mod name, "+N" for a group.
    pub label: String,
}

/// Counts per mod and the new cache entries (`optimizer::non_power_of_two_by_mod`).
type OddTexturesResult = (HashMap<String, (u32, u32)>, Vec<crate::optimizer::TextureSidesEntry>);

/// Mods being selected by holding the button and sweeping over the rows.
#[derive(Debug, Clone)]
pub struct ModSweep {
    pub from_active: bool,
    /// The row the sweep started on; the selection runs from it to the row under the cursor.
    pub anchor: String,
    /// What stays selected besides the swept rows (the selection before a Ctrl-sweep).
    pub base: Vec<String>,
}

/// Where the dragged mods land if the mouse button is released now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropTarget {
    /// Insert before this index of the active list (`len` = at the end).
    Active(usize),
    /// Back to the available list (disable).
    Available,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppTab {
    Mods,
    Workshop,
    Sets,
    Saves,
    Translations,
    Optimizer,
    Analyzer,
    Settings,
}

impl AppTab {
    /// Every tab, in the side bar's order.
    pub const ALL: [AppTab; 8] = [
        AppTab::Mods,
        AppTab::Workshop,
        AppTab::Sets,
        AppTab::Saves,
        AppTab::Translations,
        AppTab::Optimizer,
        AppTab::Analyzer,
        AppTab::Settings,
    ];
}

pub struct App {
    pub current_tab: AppTab,
    tab_windows: HashMap<AppTab, tab_windows::TabWindow>,
    pub i18n: I18n,
    pub is_russian: bool,

    // Mods State
    pub all_mods: Vec<ModInfo>,
    pub active_mods: Vec<String>,
    pub selected_mod_id: Option<String>,
    pub selected_mod_ids: std::collections::HashSet<String>,
    pub last_clicked_mod_id: Option<String>,
    /// The search above both lists; each list has its own as well.
    pub mod_search_query: String,
    pub available_search_query: String,
    pub active_search_query: String,
    /// "Keep them off" was chosen for mods the last save needs: no more asking until the order
    /// is saved.
    pub(crate) keep_off_until_saved: bool,
    pub dependency_report: DependencyReport,
    /// Problems the player hid with "Ignore" on the dependency alert. The alert stays hidden
    /// while it has no other problems, until the next sort or the end of the session.
    pub dep_alert_ignored: Vec<DependencyProblem>,
    /// Pairs of mods whose order the player hid for good (`ignored_order_warnings.json`).
    pub ignored_order: Vec<crate::dependency_ignore::IgnoredPair>,
    /// "Move after it" clicks of this session: (the moved mod, the one it went after), lower
    /// case. A warning that comes back for a pair already moved means the moves go round.
    pub order_moves: Vec<(String, String)>,
    /// The preview in the window of the mod's card.
    pub card_picture: Picture,
    pub is_details_panel_visible: bool,
    /// The tour of the program.
    pub guide: crate::ui::guide::Guide,

    // Icons State
    pub icon_cache: crate::icon_cache::IconDiskCache,
    pub mod_textures: std::collections::HashMap<String, Option<egui::TextureHandle>>,
    pub icon_tx: std::sync::mpsc::Sender<(String, std::path::PathBuf)>,
    pub icon_rx: std::sync::mpsc::Receiver<(String, egui::ColorImage)>,

    // Translations tab: the manual Workshop search and the modpack-wide one.
    pub translations: TranslationsState,
    pub machine: MachineTranslation,

    // Start views for screenshots (RWMM_TAB).
    /// RWMM_TAB=saves-findname: "find by name" for the selected save once the mods and the
    /// saves are read (screenshots).
    name_search_after_load: bool,
    /// RWMM_TAB=mods-updates: check the Workshop for updates once the mods are scanned (screenshots).
    updates_after_scan: bool,

    // Optimizer tab and the VRAM check.
    pub optimizer: OptimizerState,

    // Log Analyzer: the log report, the companion's reports, the last working run.
    pub analyzer: AnalyzerState,

    // Settings & Paths State
    pub steam_paths: SteamPaths,
    pub mods_config_path: Option<PathBuf>,
    /// Checked launch flags (from `known_launch_flags` of the detected engine).
    pub launch_flags: std::collections::HashSet<String>,
    /// Free-form extra launch arguments, split on whitespace.
    pub launch_extra_args: String,
    /// Backup latest save before launching the game (F12).
    pub backup_save_before_launch: bool,
    /// Number of save backups to retain per save stem (F12).
    pub save_backups_to_keep: usize,
    /// Paths picked by hand in Settings (None = auto-detected). Saved between runs.
    pub custom_game_path: Option<PathBuf>,
    pub custom_workshop_path: Option<PathBuf>,
    pub custom_config_path: Option<PathBuf>,
    /// Last settings written to disk; saved again whenever something differs.
    last_saved_settings: crate::settings::AppSettings,
    pub community_db_rules_count: usize,
    /// Built-in rules + RimSort/RimPy community rules (S14), used by the sorter.
    pub community_db: CommunityDatabase,
    /// Background download of the community rules.
    pub rules_rx: Option<Receiver<Result<usize, String>>>,
    /// Background Steam subscribe request; yields the status message.
    pub steam_rx: Option<Receiver<String>>,
    /// Progress of the running Steam client download (`GetItemDownloadInfo`).
    pub steam_progress: Option<crate::steam::SteamDownloadProgress>,
    /// Notices mods that come and go on disk; the folders as they were when the mods were read
    /// last, when that was, how long it took.
    mod_watch: crate::mod_watch::ModWatch,
    scanned_mods: Option<Arc<crate::mod_watch::Snapshot>>,
    scan_started: std::time::Instant,
    scan_took: std::time::Duration,
    /// The status line shows the mods count: a rescan in the background renews it.
    status_is_count: bool,
    /// Workshop downloads and removals that go on by themselves until they're done.
    pub steam_queue: crate::steam_queue::SteamQueue,
    /// What the mods' own files tell about the list.
    pub content: content_check::ContentState,
    /// History of game loading times and changes (F11).
    pub load_time_history: crate::load_time::LoadTimeHistory,
    /// Wall-clock timestamp when RimWorld was launched from the manager, used to verify
    /// that `Player.log` on disk was actually produced by this launch (F9 / F11).
    pub game_launch_time: Option<std::time::SystemTime>,
    /// Active mods at the time of the launch.
    pub game_launch_active_mods: Vec<String>,
    /// Background watcher waiting for RimWorld to exit after a normal launch, then analyzing Player.log.
    launch_watch_rx: Option<Receiver<Option<LogReport>>>,
    /// Save backup made before a launch (F12), running in the background.
    save_backup_rx: Option<Receiver<Result<(), String>>>,

    /// Deletion waiting for confirmation (modal window).
    pub pending_delete: Option<PendingDelete>,
    /// Active list as it is in ModsConfig.xml on disk (lower case): detects unsaved changes.
    pub saved_active_mods: Vec<String>,
    /// The next rescan reads the active list from disk even with unsaved changes
    /// (another ModsConfig.xml was picked).
    reload_active_from_disk: bool,
    /// ModsConfig.xml could not be read: when to try again, and how many times are left.
    config_unread: Option<(std::time::Instant, u8)>,
    /// Question shown in a modal window.
    pub pending_question: Option<PendingQuestion>,
    /// Closing the window was confirmed: don't ask again.
    allow_close: bool,
    /// Background delete (Steam unsubscribe + Recycle Bin); yields the status message.
    pub delete_rx: Option<Receiver<DeleteDone>>,
    /// The window about deleting a modpack with its mods, and the one being deleted.
    pub pack_delete: Option<pack_delete::PackDelete>,
    deleting_pack: Option<pack_delete::Pack>,
    /// RWMM_TAB=workshop-delete: the window for the first downloaded collection (screenshots).
    pack_delete_after_scan: bool,
    /// What the running deletion does, and to which mods (ID, folder, Workshop ID).
    delete_job: Option<(DeleteKind, Vec<DeleteTarget>)>,
    /// Background reset of the 1.7 game cache.
    pub cache_rx: Option<Receiver<String>>,
    /// Background removal of DDS files that are not in the manager's log.
    pub legacy_rx: Option<Receiver<String>>,
    /// Modpacks tab (F4): the sets, their pictures, tags and dialogs.
    pub modpacks: ModpacksState,
    /// Mods already warned about in this session: enabled without declaring the game version.
    warned_no_version: std::collections::HashSet<String>,
    /// The "What changed" window of a Workshop mod, and its notes being downloaded.
    pub changelog: Option<ChangelogWindow>,
    changelog_rx: Option<Receiver<ChangelogLoaded>>,

    // Saves (F7): headers of the game's saves, read in the background.
    pub saves: SavesState,

    /// Settings → Backups.
    pub backups: backups_tab::BackupsState,

    // Mod updates (F10): the last Workshop check, and the list filters for it.
    pub mod_updates: Option<crate::mod_updates::UpdateReport>,
    mod_updates_rx: Option<Receiver<Result<crate::mod_updates::UpdateReport, String>>>,
    /// Nobody asked for the running check: it says something only when there are updates.
    mod_updates_quiet: bool,

    /// D1: package ID -> Workshop ID (RimSort's database), for mods the game saved with ID 0.
    pub workshop_index: Option<std::sync::Arc<crate::workshop_db::WorkshopIndex>>,
    /// (downloaded now, result): loading the saved index at start, or a download.
    workshop_index_rx: Option<Receiver<(bool, Result<crate::workshop_db::WorkshopIndex, String>)>>,
    /// It was looked at this start whether the index is there and fresh.
    workshop_index_checked: bool,
    /// Workshop items asked about (missing mods of a modpack), and the answers: the title of
    /// each one that's there; one Steam doesn't return is removed or hidden.
    pub ws_item_checked: HashSet<String>,
    pub ws_item_titles: HashMap<String, String>,
    ws_item_rx: Option<Receiver<WorkshopItemsAnswer>>,
    /// D1: the "find by name" window for missing mods with no Workshop link.
    pub name_search: Option<crate::name_search::NameSearch>,
    name_search_rx: Option<Receiver<NameSearchMsg>>,
    name_search_stop: Arc<AtomicBool>,

    /// Show only mods with a newer Workshop version.
    pub filter_updates: bool,
    /// Show only mods that don't declare the installed game version.
    pub filter_no_version: bool,
    /// Show only mods from the game's Mods folder (not Workshop, not Core/DLC).
    pub filter_local: bool,
    /// Show only Workshop subscriptions (not Core/DLC). Never on together with `filter_local`.
    pub filter_workshop: bool,
    /// Colour marks of mods (`mod_colors.rs`) and the colours shown (empty: all).
    pub mod_colors: crate::mod_colors::Marks,
    /// The player's notes on mods and names of the colours.
    pub notes: crate::mod_notes::Notes,
    /// The note of the selected mod gets the cursor.
    pub focus_note: bool,
    /// The window with the names of the colours is open.
    pub naming_colors: bool,
    pub color_filter: std::collections::HashSet<crate::mod_colors::ModColor>,
    /// DLCs shown (lowercase IDs; empty: all): mods that require one of them.
    pub dlc_filter: std::collections::HashSet<&'static str>,
    /// Copies in the duplicates card the player hid (`ignored_duplicates.json`): lowercase
    /// package ID -> the folders it had then. A new copy shows the mod again.
    pub ignored_duplicates: HashMap<String, Vec<PathBuf>>,
    /// Order of the available mods list and the data it needs, loaded when first chosen:
    /// Steam's details of the Workshop items (by Workshop ID), folder sizes and creation
    /// dates (by lowercase package ID).
    pub inactive_sort: InactiveSort,
    pub workshop_stats: Option<HashMap<String, crate::mod_updates::RemoteItem>>,
    workshop_stats_rx: Option<Receiver<Result<HashMap<String, crate::mod_updates::RemoteItem>, String>>>,
    pub mod_sizes: Option<HashMap<String, u64>>,
    mod_sizes_rx: Option<Receiver<HashMap<String, u64>>>,
    pub mod_added: Option<HashMap<String, u64>>,
    /// Look for updates at the start and tell what was updated since the last save (on unless
    /// turned off).
    pub watch_mod_updates: bool,
    pub updated: updated_mods::UpdatedState,
    /// Undo / redo of the active list (F9 of the plan, item 23).
    active_history: ActiveHistory,
    /// The next change replaces the whole list on purpose (a modpack, a save, a backup):
    /// no "used by the last save" warning (item 24).
    skip_save_check: bool,
    dropped: drop_install::DropInstall,
    /// Settings were imported from a file (item 22): they apply after a restart.
    pub settings_imported: bool,
    /// Narrow window: the Mods tab shows one list; this says which one.
    pub mods_show_active: bool,
    /// Narrow window: the category chips are folded behind a "Filters" button.
    pub show_filter_chips: bool,

    // Broken-mod search (F8).
    pub bisect: BisectUiState,

    /// The window with the load orders kept before each save is open.
    pub history: bool,
    /// Look for a new version on GitHub once a day (Settings).
    pub check_updates: bool,
    /// Workshop tab may ask the Steam client when the website refuses (Settings).
    pub workshop_via_steam_client: bool,
    /// SteamCMD downloads: settings, the running job, its window.
    pub steamcmd: SteamCmdState,

    // Workshop tab.
    pub workshop: WorkshopTabState,

    /// A newer release than this build: shown as a badge next to the version.
    pub update_available: Option<crate::update_check::LatestRelease>,
    pub update_rx: Option<Receiver<Result<crate::update_check::LatestRelease, String>>>,
    /// How the last check of this run ended (an error as text), for Settings.
    pub update_result: Option<Result<crate::update_check::LatestRelease, String>>,
    pub program_update: ProgramUpdate,
    pub report: ReportState,
    pub collection_export: collection_export::CollectionExport,

    /// Mods found more than once on disk (same packageId in several folders).
    pub duplicate_mods: Vec<crate::scanner::DuplicateModEntry>,

    /// Categories set by the user (lowercase packageId -> categories), saved to disk.
    pub category_overrides: std::collections::HashMap<String, Vec<ModCategory>>,
    /// Mod list filter: show only mods with any of these categories (empty = all).
    pub category_filter: std::collections::HashSet<ModCategory>,

    /// Interface font and text size (Settings), saved to ui_prefs.json.
    pub ui_prefs: crate::ui_prefs::UiPrefs,
    /// Quick clicks on the logo's gear (`seasons::GearClicks`).
    gear_clicks: crate::ui::seasons::GearClicks,

    // Background tasks (S5): the UI never waits for disk or network.
    /// Lets background threads wake the UI when they finish.
    pub repaint_ctx: Option<egui::Context>,
    pub rescan_rx: Option<Receiver<RescanResult>>,
    /// Keep the current status message when the running rescan finishes.
    rescan_keep_status: bool,
    /// A rescan was requested while one was running: run again when it finishes.
    rescan_again: bool,
    /// The paths changed during this scan, so its result must be discarded.
    rescan_paths_changed: bool,

    /// Lowercase packageId -> index in `all_mods` (M1: no linear search per row).
    pub mod_index: std::collections::HashMap<String, usize>,
    /// Measured row heights of the two mod lists (for drawing only the visible rows).
    pub active_row_height: f32,
    pub inactive_row_height: f32,

    /// Drag and drop of mods (F1): what is dragged and where it lands this frame.
    pub mod_drag: Option<ModDrag>,
    pub drop_target: Option<DropTarget>,
    pub mod_sweep: Option<ModSweep>,
    /// Scroll position of the active list, and a new one requested by auto-scroll while dragging.
    pub active_scroll_offset: f32,
    pub active_scroll_to: Option<f32>,

    // Status Message
    pub status_message: String,
}

impl Default for App {
    fn default() -> Self {
        Self::build(None)
    }
}

impl App {
    /// Creates the app. The context lets background threads (icon loading) wake the UI
    /// when they finish, so icons appear without moving the mouse.
    pub fn new(ctx: &egui::Context) -> Self {
        Self::build(Some(ctx.clone()))
    }

    fn build(repaint_ctx: Option<egui::Context>) -> Self {
        // Settings from the previous run (S13). Hand-picked paths win over auto-detection.
        let saved = crate::settings::AppSettings::load_from(&crate::settings::AppSettings::path());
        let mut s = saved.clone().unwrap_or_default();
        // The first start speaks the language of the system.
        if saved.is_none() && cfg!(not(test)) {
            s.language = crate::ui::guide::system_language();
        }

        let i18n = I18n::new(s.language);
        let mut steam_paths = detect_steam_paths();
        let custom_game_path = s.game_path.clone().filter(|p| p.is_dir());
        if let Some(ref game) = custom_game_path {
            steam_paths.set_game_dir(game.clone());
        }
        let custom_workshop_path = s.workshop_path.clone().filter(|p| p.is_dir());
        if let Some(ref ws) = custom_workshop_path {
            steam_paths.workshop_path = Some(ws.clone());
        }
        let custom_config_path = s.mods_config_path.clone().filter(|p| p.is_file());
        let mods_config_path = custom_config_path.clone().or_else(get_default_mods_config_path);
        // The tests must not know the game on this computer: its lists and saves are next to it.
        #[cfg(test)]
        let (mods_config_path, steam_paths) = {
            let _ = (mods_config_path, steam_paths);
            let config = crate::game_install::manager_data_dir()
                .join("game")
                .join("Config")
                .join("ModsConfig.xml");
            (Some(config), SteamPaths::default())
        };
        let downloaded_copy = mods_config_path
            .as_deref()
            .and_then(crate::workshop_browse::downloaded_copy_path);
        let downloaded = crate::workshop_browse::load_downloaded(
            &crate::workshop_browse::downloaded_path(),
            downloaded_copy.as_deref(),
        );
        let max_system_threads = total_system_threads();
        let default_threads = s
            .opt_threads
            .map(|n| n.clamp(1, max_system_threads))
            .unwrap_or_else(default_cpu_threads);
        let launch_flags: std::collections::HashSet<String> = if saved.is_some() {
            s.launch_flags.iter().cloned().collect()
        } else {
            ["-logfile".to_string()].into_iter().collect()
        };
        let last_check_updates = s.check_updates;
        let workshop_via_steam_client = s.workshop_via_steam_client;
        let translate_into = s.translate_into.unwrap_or(match s.language {
            crate::i18n::Language::Russian => TranslationTargetLang::Ru,
            crate::i18n::Language::English => TranslationTargetLang::En,
            _ => TranslationTargetLang::Zh,
        });
        let watch_mod_updates = s.watch_mod_updates;
        let custom_steamcmd_dir = s.steamcmd_dir.clone();
        let use_steamcmd_set = s.use_steamcmd.is_some();
        // Never set: SteamCMD installed means downloads go through it.
        let use_steamcmd = s.use_steamcmd.unwrap_or_else(|| {
            crate::steamcmd::is_installed(&custom_steamcmd_dir.clone().unwrap_or_else(crate::steamcmd::default_dir))
        });
        let community_db = crate::community_rules::load_effective_db();
        let db_rules_count = community_db.rules.len();

        let mut opt_ignore_list = std::collections::HashSet::new();
        {
            let ignore_path = crate::game_install::manager_data_dir().join("optimizer_ignore.txt");
            if let Ok(content) = std::fs::read_to_string(&ignore_path) {
                for line in content.lines() {
                    let trimmed = line.trim();
                    if !trimmed.is_empty() {
                        opt_ignore_list.insert(trimmed.to_lowercase());
                    }
                }
            }
        }

        let (icon_tx, icon_thread_rx) = channel::<(String, PathBuf)>();
        let (icon_thread_tx, icon_rx) = channel::<(String, egui::ColorImage)>();
        let icon_cache = crate::icon_cache::IconDiskCache::new(crate::icon_cache::IconDiskCache::default_cache_dir());

        let cache_clone = crate::icon_cache::IconDiskCache::new(crate::icon_cache::IconDiskCache::default_cache_dir());
        let icon_repaint = repaint_ctx.clone();
        std::thread::spawn(move || {
            while let Ok((pkg_id, path)) = icon_thread_rx.recv() {
                // One broken picture must not end the thread: no icon would load after it.
                let load = || crate::icon_cache::load_or_cache_image(&cache_clone, &path, 64);
                let img = std::panic::catch_unwind(std::panic::AssertUnwindSafe(load));
                if let Some(img) = img.ok().flatten() {
                    if icon_thread_tx.send((pkg_id, img)).is_err() {
                        break;
                    }
                    if let Some(ref ctx) = icon_repaint {
                        ctx.request_repaint();
                    }
                }
            }
        });

        // RWMM_TAB=settings|settings-about|settings-backups|optimizer|analyzer|analyzer-companion|analyzer-overrides|translations|
        // history|mods-updated opens that tab (or that window) first, for screenshots.
        let start_view = std::env::var("RWMM_TAB").unwrap_or_default().to_lowercase();
        let start_tab = match start_view.as_str() {
            "sets" => AppTab::Sets,
            "saves" | "saves-findname" => AppTab::Saves,
            "workshop" | "workshop-downloaded" | "workshop-delete" => AppTab::Workshop,
            "translations" | "translations-batch" => AppTab::Translations,
            "bisect" => AppTab::Analyzer,
            "optimizer" => AppTab::Optimizer,
            "analyzer" | "analyzer-companion" | "analyzer-overrides" => AppTab::Analyzer,
            "settings" | "settings-about" | "settings-backups" => AppTab::Settings,
            _ => AppTab::Mods,
        };

        let bisect_session = bisect_tab::load_bisect_session();
        let mut app = Self {
            current_tab: start_tab,
            tab_windows: HashMap::new(),
            i18n,
            is_russian: s.language == Language::Russian,

            all_mods: Vec::new(),
            active_mods: Vec::new(),
            selected_mod_id: None,
            selected_mod_ids: std::collections::HashSet::new(),
            last_clicked_mod_id: None,
            mod_search_query: String::new(),
            available_search_query: String::new(),
            active_search_query: String::new(),
            keep_off_until_saved: false,
            dependency_report: DependencyReport::default(),
            dep_alert_ignored: Vec::new(),
            ignored_order: crate::dependency_ignore::load(&crate::dependency_ignore::path()),
            order_moves: Vec::new(),
            card_picture: Picture::default(),
            is_details_panel_visible: true,
            guide: Default::default(),

            icon_cache,
            mod_textures: std::collections::HashMap::new(),
            icon_tx,
            icon_rx,

            translations: TranslationsState {
                target_lang: translate_into,
                ..Default::default()
            },
            machine: MachineTranslation::default(),
            bisect: BisectUiState {
                open_after_scan: false,
                // An unfinished search opens again where it stopped.
                open: bisect_session.is_some(),
                session: bisect_session,
                keep: None,
                filter: String::new(),
                note: None,
                watch_rx: None,
            },
            analyzer: AnalyzerState {
                report: None,
                companion_report: crate::companion_report::load(mods_config_path.as_deref()),
                tick_profile: crate::tick_profile::load(mods_config_path.as_deref()),
                measure_next_launch: false,
                odd_textures: HashMap::new(),
                odd_textures_rx: None,
                odd_textures_for: None,
                texture_sides_cache: None,
                custom_log_path: None,
                last_good: crate::last_good::LastGoodSnapshot::load(),
                last_good_diff: None,
                last_good_rx: None,
                last_good_save_rx: None,
                last_good_rerun: false,
                filter_text: String::new(),
                level_filter: crate::analyzer::LogLevelFilter::default(),
                scroll_to_companion_report: false,
                rx: None,
                silent: false,
                initial_log_checked: false,
            },
            name_search_after_load: false,
            updates_after_scan: false,

            optimizer: OptimizerState {
                scope: OptimizeScope::AllInstalled,
                picker: Default::default(),
                max_size: s.opt_max_size.unwrap_or_default(),
                force: false,
                delete_source: false,
                threads: default_threads,
                max_system_threads,
                is_running: false,
                done: 0,
                total: 0,
                errors: 0,
                current_file: String::new(),
                stop_flag: Arc::new(AtomicBool::new(false)),
                rx: None,
                ignore_list: opt_ignore_list,
                wrong_orientation: 0,
                orient_rx: None,
                scan_rx: None,
                rollback_rx: None,
                vram_report: None,
                vram_rx: None,
                vram_cache: HashMap::new(),
                vram_recheck: false,
                launch_after_vram_check: false,
            },

            steam_paths,
            mods_config_path,
            launch_flags,
            launch_extra_args: s.launch_extra_args.clone(),
            backup_save_before_launch: s.backup_save_before_launch,
            save_backups_to_keep: s.save_backups_to_keep,
            custom_game_path,
            custom_workshop_path,
            custom_config_path,
            last_saved_settings: s,
            community_db_rules_count: db_rules_count,
            community_db,
            rules_rx: None,
            steam_rx: None,
            steam_progress: None,
            mod_watch: match repaint_ctx.clone() {
                Some(ctx) => crate::mod_watch::ModWatch::start(move || ctx.request_repaint()),
                None => crate::mod_watch::ModWatch::default(),
            },
            scanned_mods: None,
            scan_started: std::time::Instant::now(),
            scan_took: std::time::Duration::ZERO,
            status_is_count: false,
            steam_queue: match repaint_ctx.clone() {
                // Not in the tests, nor for a screenshot.
                Some(ctx) if !taking_picture() => {
                    crate::steam_queue::SteamQueue::start(crate::steam_queue::queue_path(), move || {
                        ctx.request_repaint()
                    })
                }
                _ => crate::steam_queue::SteamQueue::idle(),
            },
            load_time_history: crate::load_time::LoadTimeHistory::load(),
            game_launch_time: None,
            game_launch_active_mods: Vec::new(),
            launch_watch_rx: None,
            save_backup_rx: None,

            pending_delete: None,
            saved_active_mods: Vec::new(),
            reload_active_from_disk: true,
            config_unread: None,
            pending_question: None,
            allow_close: false,
            delete_rx: None,
            pack_delete: None,
            pack_delete_after_scan: start_view == "workshop-delete",
            deleting_pack: None,
            delete_job: None,
            cache_rx: None,
            legacy_rx: None,
            history: false,
            modpacks: ModpacksState {
                lists: Vec::new(),
                pictures: HashMap::new(),
                tags: crate::modlist_tags::load(&crate::modlist_tags::tags_path()),
                tag_filter: std::collections::HashSet::new(),
                current: None,
                // RWMM_SET=<name> opens that modpack on the Modpacks tab (screenshots).
                selected: std::env::var("RWMM_SET").ok().filter(|s| !s.is_empty()),
                search: String::new(),
                dialog: None,
                collection_rx: None,
                settings: HashMap::new(),
                compare: None,
            },
            warned_no_version: std::collections::HashSet::new(),
            changelog: None,
            changelog_rx: None,
            backups: Default::default(),
            saves: SavesState {
                list: Vec::new(),
                rx: None,
                loaded_at: None,
                // RWMM_SAVE=<name> opens that save on the Saves tab (screenshots).
                selected: std::env::var("RWMM_SAVE").ok().filter(|s| !s.is_empty()),
                search: String::new(),
                dialog: None,
                folders: HashMap::new(),
                picture: Default::default(),
            },
            mod_updates: None,
            mod_updates_rx: None,
            mod_updates_quiet: false,
            workshop_index: None,
            workshop_index_rx: None,
            workshop_index_checked: false,
            ws_item_checked: HashSet::new(),
            ws_item_titles: HashMap::new(),
            ws_item_rx: None,
            name_search: None,
            name_search_rx: None,
            name_search_stop: Arc::new(AtomicBool::new(false)),
            filter_updates: false,
            filter_no_version: false,
            filter_local: false,
            filter_workshop: false,
            mod_colors: crate::mod_colors::load(&crate::mod_colors::marks_path()),
            notes: crate::mod_notes::Notes::load(&crate::mod_notes::path()),
            focus_note: false,
            naming_colors: false,
            color_filter: std::collections::HashSet::new(),
            dlc_filter: std::collections::HashSet::new(),
            ignored_duplicates: load_ignored_duplicates(&ignored_duplicates_path()),
            inactive_sort: InactiveSort::Default,
            workshop_stats: None,
            workshop_stats_rx: None,
            mod_sizes: None,
            mod_sizes_rx: None,
            mod_added: None,
            watch_mod_updates,
            updated: Default::default(),
            active_history: ActiveHistory::default(),
            skip_save_check: false,
            dropped: Default::default(),
            settings_imported: false,
            mods_show_active: true,
            show_filter_chips: false,
            check_updates: last_check_updates,
            workshop_via_steam_client,
            steamcmd: SteamCmdState {
                enabled: use_steamcmd,
                enabled_set: use_steamcmd_set,
                custom_dir: custom_steamcmd_dir,
                job: None,
                rx: None,
                kill: crate::steamcmd::KillSwitch::default(),
                window: false,
                fresh_install: false,
                left_frozen: Vec::new(),
                console: false,
                console_input: String::new(),
            },
            workshop: WorkshopTabState {
                query: crate::workshop_browse::BrowseQuery {
                    page: 1,
                    section: if matches!(start_view.as_str(), "workshop-downloaded" | "workshop-delete") {
                        crate::workshop_browse::Section::Downloaded
                    } else {
                        Default::default()
                    },
                    ..Default::default()
                },
                search: String::new(),
                items: Vec::new(),
                selected: None,
                error: None,
                rx: None,
                source: crate::workshop_browse::Source::Web,
                loaded: false,
                collection: None,
                collection_rx: None,
                requested: std::collections::HashSet::new(),
                downloaded,
                downloaded_rx: None,
                downloaded_asked: false,
                needs_rx: None,
                previews: std::collections::HashMap::new(),
                preview_tx: None,
                preview_rx: None,
            },
            update_available: None,
            update_rx: None,
            program_update: ProgramUpdate::default(),
            report: ReportState::default(),
            collection_export: Default::default(),
            update_result: None,
            duplicate_mods: Vec::new(),

            category_overrides: crate::categories::load_overrides(&crate::categories::overrides_path()),
            category_filter: std::collections::HashSet::new(),
            // The tests share one file: what one of them saves mustn't change what others draw.
            ui_prefs: if cfg!(test) {
                Default::default()
            } else {
                crate::ui_prefs::UiPrefs::load()
            },
            gear_clicks: Default::default(),
            content: Default::default(),

            repaint_ctx: repaint_ctx.clone(),
            rescan_rx: None,
            rescan_keep_status: false,
            rescan_again: false,
            rescan_paths_changed: false,
            mod_index: std::collections::HashMap::new(),
            active_row_height: 34.0,
            inactive_row_height: 34.0,
            mod_drag: None,
            mod_sweep: None,
            drop_target: None,
            active_scroll_offset: 0.0,
            active_scroll_to: None,

            status_message: tr!("Готов к работе", "Ready", "就绪").to_string(),
        };

        // Scans in the background: the window opens at once and fills in when the scan is done.
        // The tests bring their own mods: reading the ones of this computer would only be slow.
        if cfg!(not(test)) {
            app.rescan_mods();
            app.start_update_check();
            app.look_at_program_update();
        }
        if start_view == "history" {
            app.history = true;
        }
        // Screenshots of the Log Analyzer: the last log read, its errors shown.
        if start_view == "analyzer" {
            app.run_log_analysis();
        }
        if let Some(ctx) = app.repaint_ctx.as_ref().filter(|_| start_view == "analyzer-overrides") {
            crate::ui::view_analyzer::open_overlaps(ctx);
        }
        if let Some(ctx) = app.repaint_ctx.as_ref() {
            match start_view.as_str() {
                "settings-about" => crate::ui::view_settings::open_about(ctx),
                "settings-backups" => crate::ui::view_settings::open_backups(ctx),
                _ => {}
            }
        }
        app.translations.batch_search_after_scan = start_view == "translations-batch";
        app.bisect.open_after_scan = start_view == "bisect";
        app.name_search_after_load = start_view == "saves-findname";
        // Every start looks for updates of the mods. Not in the tests, nor for a screenshot
        // that doesn't show them.
        let screenshot = taking_picture();
        app.updates_after_scan =
            start_view == "mods-updates" || (app.watch_mod_updates && !screenshot && cfg!(not(test)));
        // And for what the authors changed in the downloaded collections.
        if app.watch_mod_updates && !screenshot {
            app.ask_downloaded_collections();
        }
        app.updated.open_when_found = start_view == "mods-updated";
        // The tests keep their own histories.
        if cfg!(not(test)) {
            app.updated.history_file = crate::mod_versions::history_path();
            crate::fs_util::recover_stages(&crate::mod_versions::journal_dir());
            // Up to 2.2.7 the app copied mods before an update. Steam gives their old versions.
            let copies = crate::game_install::manager_data_dir().join("mod_versions");
            if copies.is_dir() {
                std::thread::spawn(move || crate::cleaner::move_mod_dir_to_trash(&copies));
            }
        }
        app.analyzer.scroll_to_companion_report = start_view == "analyzer-companion";
        // The Workshop ID index downloaded earlier (a few MB): read in the background.
        app.workshop_index_rx = Some(app.spawn_task(|| (false, crate::workshop_db::load().ok_or_else(String::new))));
        // A measured launch whose game closed after the manager did: verbose logging off now.
        // (Not in the tests: they start many of these, and share one note about the launch.)
        if cfg!(not(test))
            && crate::load_profile::measured_launch_pending()
            && crate::game_install::game_pid().is_none()
        {
            crate::load_profile::finish_measured_launch();
        }
        // One of the two files isn't there (the first start with a copy, a clean program folder).
        let there = [Some(crate::workshop_browse::downloaded_path()), downloaded_copy];
        if !app.workshop.downloaded.is_empty() && there.iter().flatten().any(|path| !path.is_file()) {
            app.save_downloaded_collections();
        }
        // The start tab is hidden (Mods can be): open the first one shown instead.
        if start_view.is_empty() && !app.tab_visible(app.current_tab) {
            app.current_tab = app.first_tab();
        }
        // The first start (and the first one after the update that brought the seasonal look)
        // asks once whether to show it; it is already on behind the question. Not in the tests
        // or a screenshot.
        // The very first start begins with the language and a tour of the program.
        if cfg!(not(test)) && !taking_picture() {
            if app.ui_prefs.guide_asked {
                app.ask_about_seasons();
            } else {
                app.guide = crate::ui::guide::Guide::Welcome;
            }
        }
        app
    }

    pub(crate) fn ask_about_seasons(&mut self) {
        if !self.ui_prefs.season_asked {
            self.pending_question = Some(PendingQuestion::Seasons);
        }
    }

    /// The fifth quick click on the logo's gear: Settings show the choice of a season from now
    /// on, and Settings → Appearance opens on it.
    fn open_all_seasons(&mut self, ctx: &egui::Context) {
        if !self.ui_prefs.seasons_unlocked {
            self.ui_prefs.seasons_unlocked = true;
            if let Err(e) = self.ui_prefs.save() {
                self.status_message = fmt(self.i18n.get(TranslationKey::SettingsTabsSaveError), &[&e.to_string()]);
            }
        }
        self.current_tab = AppTab::Settings;
        crate::ui::view_settings::open_appearance(ctx);
    }

    /// Shows the last known newer release at once and asks GitHub again if an hour has passed.
    pub fn start_update_check(&mut self) {
        use crate::update_check::{cache_path, current_version, is_newer, load_cache, needs_check, now_secs};
        if !self.check_updates || self.update_rx.is_some() {
            return;
        }
        let cache = load_cache(&cache_path());
        self.update_available = cache.latest.clone().filter(|r| is_newer(&r.tag, current_version()));
        if needs_check(&cache, now_secs()) {
            self.check_for_update_now();
        }
    }

    /// Asks GitHub right away, also when the check at the start is turned off.
    pub fn check_for_update_now(&mut self) {
        if self.update_rx.is_some() {
            return;
        }
        let path = crate::update_check::cache_path();
        self.update_result = None;
        self.update_rx = Some(self.spawn_task(move || crate::update_check::check_now(&path)));
    }

    /// Takes GitHub's answer. After an error the badge keeps what the cache said.
    fn poll_update_check(&mut self) {
        let Some(result) = take_finished(&mut self.update_rx) else {
            return;
        };
        let result = result.unwrap_or_else(|TaskLost| Err(task_lost()));
        if let Ok(latest) = &result {
            let newer = crate::update_check::is_newer(&latest.tag, crate::update_check::current_version());
            self.update_available = newer.then(|| latest.clone());
        }
        self.update_result = Some(result);
    }

    /// Runs `job` on a background thread; the result arrives on the returned channel
    /// and the UI is woken up to show it.
    fn spawn_task<T: Send + 'static>(&self, job: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
        let (tx, rx) = channel();
        let ctx = self.repaint_ctx.clone();
        std::thread::spawn(move || {
            let _repaint = repaint_on_drop(ctx);
            // Dropped before `_repaint` (locals go in reverse order; a captured one would go last).
            let tx = tx;
            let _ = tx.send(job());
        });
        rx
    }

    /// Picks up finished background tasks (called every frame).
    fn poll_background_tasks(&mut self) {
        self.poll_config_unread();
        // Data for the order of the available mods: what failed sorts as missing.
        if let Some(result) = take_finished(&mut self.workshop_stats_rx) {
            match result.unwrap_or_else(|TaskLost| Err(task_lost())) {
                Ok(stats) => self.workshop_stats = Some(stats),
                Err(e) => {
                    self.status_message = fmt(self.i18n.get(TranslationKey::SortWorkshopError), &[&e]);
                    self.workshop_stats = Some(HashMap::new());
                }
            }
        }
        if let Some(sizes) = take_finished(&mut self.mod_sizes_rx) {
            self.mod_sizes = Some(sizes.unwrap_or_default());
        }
        match take_finished(&mut self.ws_item_rx) {
            Some(Ok((_, Ok(items)))) => {
                for item in items {
                    self.ws_item_titles.insert(item.id, item.title);
                }
            }
            // No answer at all (offline): ask again next time, mark nothing as removed.
            Some(Ok((asked, Err(_)))) => {
                for id in &asked {
                    self.ws_item_checked.remove(id);
                }
            }
            // Which ones it asked about is lost with it.
            Some(Err(TaskLost)) => {
                let titles = &self.ws_item_titles;
                self.ws_item_checked.retain(|id| titles.contains_key(id));
            }
            None => {}
        }
        if let Some(result) = take_finished(&mut self.workshop_index_rx) {
            let (downloaded, result) = result.unwrap_or_else(|TaskLost| (true, Err(task_lost())));
            let t = self.i18n;
            match result {
                Ok(index) => {
                    if downloaded {
                        self.status_message = fmt(t.get(TranslationKey::WorkshopDbReady), &[&index.len().to_string()]);
                    }
                    self.workshop_index = Some(std::sync::Arc::new(index));
                }
                // Nothing saved yet is not an error; a failed download is.
                Err(e) if downloaded => {
                    self.status_message = fmt(t.get(TranslationKey::WorkshopDbError), &[&e]);
                }
                Err(_) => {}
            }
            // Nobody has to know there is a button for it: it comes by itself, quietly.
            let first = !std::mem::replace(&mut self.workshop_index_checked, true);
            if first && !cfg!(test) && (self.workshop_index.is_none() || crate::workshop_db::is_old()) {
                self.workshop_index_rx = Some(self.spawn_task(|| (false, crate::workshop_db::download())));
            }
        }
        if let Some(result) = take_finished(&mut self.mod_updates_rx) {
            let t = self.i18n;
            let quiet = std::mem::take(&mut self.mod_updates_quiet);
            match result.unwrap_or_else(|TaskLost| Err(task_lost())) {
                Ok(report) => {
                    let n = report.outdated_count();
                    if n > 0 {
                        self.status_message = fmt(
                            t.get(TranslationKey::UpdatesFound),
                            &[&n.to_string(), &report.checked.to_string()],
                        );
                        if report.mods.keys().any(|id| !self.can_update_with_steamcmd(id)) {
                            self.status_message.push_str(tr!(
                                ". Steam скачает их сам",
                                ". Steam downloads them by itself",
                                "。Steam 会自动下载"
                            ));
                        }
                    } else {
                        self.filter_updates = false;
                        if !quiet {
                            self.status_message =
                                fmt(t.get(TranslationKey::UpdatesNone), &[&report.checked.to_string()]);
                        }
                    }
                    if !report.gone.is_empty() && !quiet {
                        self.status_message.push_str(" | ");
                        self.status_message.push_str(&fmt(
                            t.get(TranslationKey::UpdatesGone),
                            &[&report.gone.len().to_string()],
                        ));
                    }
                    self.mod_updates = Some(report);
                }
                Err(_) if quiet => {}
                Err(e) => self.status_message = fmt(t.get(TranslationKey::UpdatesError), &[&e]),
            }
        }
        self.poll_saves();
        self.poll_rescan();
        self.poll_translation_search();
        // Before the queue is told whether mods are being deleted.
        self.poll_delete_job();
        self.poll_steam_queue();
        self.poll_mod_watch();
        if let Some(msg) = take_finished(&mut self.steam_rx) {
            self.status_message = msg.unwrap_or_else(|TaskLost| task_lost());
        }
        if let Some(res) = take_finished(&mut self.rules_rx) {
            self.finish_rules_update(res.unwrap_or_else(|TaskLost| Err(task_lost())));
        }
        if let Some(result) = take_finished(&mut self.analyzer.rx) {
            // F9 / F11 are recorded only from the launch watcher, once the game has
            // closed: a log analyzed by hand may be of a game still loading.
            let silent = std::mem::take(&mut self.analyzer.silent);
            match result {
                Ok(report) => {
                    if !silent {
                        self.status_message = crate::analyzer::summary_for(&report, self.i18n.language());
                    }
                    self.analyzer.report = Some(report);
                    self.analyzer.reload_companion_files(self.mods_config_path.as_deref());
                }
                Err(TaskLost) if !silent => self.status_message = task_lost(),
                Err(TaskLost) => {}
            }
        }
        match take_finished(&mut self.launch_watch_rx) {
            Some(Ok(Some(report))) => {
                self.handle_verified_launch_report(&report);
                self.status_message = crate::analyzer::summary_for(&report, self.i18n.language());
                self.analyzer.report = Some(report);
                self.analyzer.reload_companion_files(self.mods_config_path.as_deref());
            }
            Some(Err(TaskLost)) => {
                self.game_launch_time = None;
                self.status_message = task_lost();
            }
            Some(Ok(None)) | None => {}
        }
        self.poll_bisect_watch();
        if let Some(msg) = take_finished(&mut self.cache_rx) {
            self.status_message = msg.unwrap_or_else(|TaskLost| task_lost());
        }
        if let Some(msg) = take_finished(&mut self.legacy_rx) {
            self.status_message = msg.unwrap_or_else(|TaskLost| task_lost());
        }
        if let Some(res) = take_finished(&mut self.modpacks.collection_rx) {
            self.finish_collection_import(res.unwrap_or_else(|TaskLost| Err(task_lost())));
        }
        self.poll_batch_search();
        self.poll_name_search();
        self.poll_steamcmd();
        self.poll_workshop();
        self.poll_odd_textures();
        if let Some(ids) = self
            .repaint_ctx
            .as_ref()
            .and_then(crate::ui::components::take_workshop_request)
        {
            self.open_workshop_items(ids);
        }
        if let Some(id) = self
            .repaint_ctx
            .as_ref()
            .and_then(crate::ui::components::take_changelog_request)
        {
            self.open_changelog(&id);
        }
        self.poll_changelog();
        self.poll_last_good_diff();
        self.poll_last_good_save();
        self.poll_updated_mods();
        self.poll_save_backup();
        self.poll_save_restore();
        self.poll_content();
        self.poll_update_check();
    }

    fn poll_delete_job(&mut self) {
        let Some(result) = take_finished(&mut self.delete_rx) else {
            return;
        };
        self.steam_queue.hold(false);
        // Broken down half-way: what is gone from the disk is gone, nothing more is assumed.
        let done = result.unwrap_or_else(|TaskLost| DeleteDone {
            message: task_lost(),
            steam_ok: false,
            ..Default::default()
        });
        self.status_message.clone_from(&done.message);
        if let Some((kind, targets)) = self.delete_job.take() {
            self.finish_delete_job(kind, targets, &done);
        }
        // Steam did not take it: the modpack stays too, to try again.
        if let Some(pack) = self.deleting_pack.take().filter(|_| done.steam_ok) {
            self.forget_pack(&pack);
            self.status_message.clone_from(&done.message);
        }
        self.rescan_mods_keep_status();
    }

    pub fn is_rescanning(&self) -> bool {
        self.rescan_rx.is_some()
    }

    pub(crate) fn rebuild_mod_index(&mut self) {
        self.mod_index = self
            .all_mods
            .iter()
            .enumerate()
            .map(|(i, m)| (m.package_id.to_lowercase(), i))
            .collect();
        for (i, m) in self.all_mods.iter().enumerate() {
            if let Some(ws_id) = workshop_id_of(m) {
                self.mod_index.entry(format!("workshop.{ws_id}")).or_insert(i);
            }
        }
        // The other copies of a duplicated mod: a modpack may name the one that was set
        // aside ("workshop.<its item>"), it's still the same mod on disk.
        for dup in &self.duplicate_mods {
            let Some(&i) = self.mod_index.get(&dup.package_id.to_lowercase()) else {
                continue;
            };
            for (_, dir) in &dup.origins {
                if let Some(ws_id) = dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .filter(|n| crate::modlists::is_workshop_id(n))
                {
                    self.mod_index.entry(format!("workshop.{ws_id}")).or_insert(i);
                }
            }
        }
    }
}

/// The program draws a picture of itself (see `promo_screenshot`), off screen.
pub fn taking_picture() -> bool {
    std::env::var_os("RWMM_SCREENSHOT").is_some_and(|p| !p.is_empty())
}

/// Screenshots for the README and the mod pages: with `RWMM_SCREENSHOT=<file.png>` the app
/// sets its window to `RWMM_WINDOW` (`1282x834`, the inside of the window), waits for the
/// scan and the icons, saves what it drew to that file and closes. The picture is the app's
/// own frame, so screen scaling and other windows don't get into it.
fn promo_screenshot(ctx: &egui::Context) {
    use std::sync::atomic::{AtomicU8, Ordering};
    // 0: not started, 1: size set, 2: screenshot asked for.
    static STAGE: AtomicU8 = AtomicU8::new(0);
    let Some(path) = std::env::var_os("RWMM_SCREENSHOT").filter(|p| !p.is_empty()) else {
        return;
    };
    let time = ctx.input(|i| i.time);
    match STAGE.load(Ordering::Relaxed) {
        0 => {
            let size = std::env::var("RWMM_WINDOW").ok().and_then(|s| {
                let (w, h) = s.split_once('x')?;
                Some(egui::vec2(w.trim().parse().ok()?, h.trim().parse().ok()?))
            });
            if let Some(size) = size {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
            }
            STAGE.store(1, Ordering::Relaxed);
        }
        // RWMM_WAIT: seconds before the shot (pages that load from the Workshop need longer).
        1 if time
            > std::env::var("RWMM_WAIT")
                .ok()
                .and_then(|w| w.parse::<f64>().ok())
                .unwrap_or(8.0) =>
        {
            STAGE.store(2, Ordering::Relaxed);
            let path = std::path::PathBuf::from(path);
            let closer = ctx.clone();
            ctx.request_screenshot(move |image| {
                let _ = image::save_buffer(
                    &path,
                    image.as_raw(),
                    image.size[0] as u32,
                    image.size[1] as u32,
                    image::ExtendedColorType::Rgba8,
                );
                closer.send_viewport_cmd(egui::ViewportCommand::Close);
                closer.request_repaint();
            });
        }
        _ => {}
    }
    ctx.request_repaint();
}

/// The Workshop items asked about and what Steam returned for them.
type WorkshopItemsAnswer = (Vec<String>, Result<Vec<crate::workshop_browse::WorkshopItem>, String>);

/// Result of a background Workshop search: (items, status text) or an error message.
pub type WorkshopSearchOutcome = Result<(Vec<WorkshopItemResult>, String), String>;

/// Result of a background mod scan.
pub struct RescanResult {
    pub mods: Vec<ModInfo>,
    pub duplicates: Vec<crate::scanner::DuplicateModEntry>,
    /// Optimizer DDS on disk stored the wrong way up for the installed game.
    pub optimizer_dds: usize,
}

/// Index-based lookup (M1); understands the `_steam` suffix like `find_mod_in`.
pub fn lookup_mod<'a>(
    index: &std::collections::HashMap<String, usize>,
    mods: &'a [ModInfo],
    id: &str,
) -> Option<&'a ModInfo> {
    let lower = id.to_lowercase();
    index
        .get(&lower)
        .or_else(|| lower.strip_suffix("_steam").and_then(|base| index.get(base)))
        .and_then(|&i| mods.get(i))
}

/// Half-second looks for a game that was just started.
const GAME_START_TRIES: u32 = if cfg!(test) { 1 } else { 40 };

/// Verbose logging off again after a measured launch, unless the game runs: it would overwrite
/// Prefs.xml (then the manager's next start does it).
fn end_measured_launch() {
    if crate::game_install::game_pid().is_none() {
        crate::load_profile::finish_measured_launch();
    }
}

/// How often and how long a ModsConfig.xml that can't be read is tried again.
const CONFIG_READ_TRIES: u8 = 5;
const CONFIG_READ_PAUSE: std::time::Duration = std::time::Duration::from_secs(1);

/// Active list after a rescan: an unsaved load order survives (rescan button, mod deleted, …);
/// without unsaved changes, or when another ModsConfig.xml was picked, the file wins, so
/// outside edits show up. `None` = keep the current list.
pub fn active_after_rescan(unsaved: bool, force_reload: bool, on_disk: &[String]) -> Option<Vec<String>> {
    (force_reload || !unsaved).then(|| on_disk.to_vec())
}

/// Core and DLC: Ludeon package IDs or anything in the game's Data folder.
pub fn is_official_content(m: &ModInfo, game_data: Option<&std::path::Path>) -> bool {
    let id = m.package_id.to_lowercase();
    if is_protected_package_id(&id) || id.starts_with("ludeon.rimworld") {
        return true;
    }
    game_data.is_some_and(|data| m.dir_path.starts_with(data))
}

/// A Workshop collection as a modpack: Core and the DLCs installed with the game go in
/// (a collection can't list them, and the game doesn't start without Core), and the whole
/// list is put in load order. Mods that aren't downloaded yet are sorted by the community
/// rules alone, so the order is worth another sort once they are on disk.
pub fn modpack_from_collection(
    entries: Vec<crate::modlists::ModListEntry>,
    all_mods: &[ModInfo],
    db: Option<&crate::community_rules::CommunityDatabase>,
) -> Vec<crate::modlists::ModListEntry> {
    let listed = |id: &str| entries.iter().any(|e| e.id.eq_ignore_ascii_case(id));
    let mut all: Vec<crate::modlists::ModListEntry> = all_mods
        .iter()
        .filter(|m| m.package_id.to_lowercase().starts_with("ludeon.rimworld"))
        .filter(|m| !listed(&m.package_id))
        .map(|m| crate::modlists::ModListEntry {
            id: m.package_id.to_lowercase(),
            name: m.name.clone(),
            steam_id: None,
        })
        .collect();
    all.extend(entries);
    let ids: Vec<String> = all.iter().map(|e| e.id.clone()).collect();
    let place: std::collections::HashMap<String, usize> = sort_load_order_with_db(&ids, all_mods, db)
        .into_iter()
        .enumerate()
        .map(|(i, id)| (id.to_lowercase(), i))
        .collect();
    all.sort_by_key(|e| place.get(&e.id.to_lowercase()).copied().unwrap_or(usize::MAX));
    all
}

/// Adds `id` (lower case) unless the list already has it in any letter case.
pub fn add_active_id(active: &mut Vec<String>, id: &str) -> bool {
    if active.iter().any(|a| a.eq_ignore_ascii_case(id)) {
        return false;
    }
    active.push(id.to_lowercase());
    true
}

/// Moves `ids` so they start at `to` (an index in the list before the move), keeping their
/// order. IDs that are not in the list yet are inserted in lower case, so the same call
/// enables mods dragged in from the available list. Case of IDs doesn't matter.
pub fn move_mods(active: &mut Vec<String>, ids: &[String], to: usize) {
    let mut wanted: Vec<String> = Vec::with_capacity(ids.len());
    for id in ids {
        let lower = id.to_lowercase();
        if !wanted.contains(&lower) {
            wanted.push(lower);
        }
    }
    let to = to.min(active.len());
    let before_target = active[..to]
        .iter()
        .filter(|a| wanted.contains(&a.to_lowercase()))
        .count();
    let mut moving = Vec::with_capacity(wanted.len());
    for id in &wanted {
        match active.iter().position(|a| a.eq_ignore_ascii_case(id)) {
            Some(pos) => moving.push(active.remove(pos)),
            None => moving.push(id.clone()),
        }
    }
    let at = to - before_target;
    active.splice(at..at, moving);
}

/// Removes `ids` from the active list; Core and DLC stay. Returns how many were removed.
pub fn remove_mods(active: &mut Vec<String>, ids: &[String]) -> usize {
    let before = active.len();
    active.retain(|a| is_protected_package_id(a) || !ids.iter().any(|id| id.eq_ignore_ascii_case(a)));
    before - active.len()
}

/// Enables installed-but-disabled dependencies until none are left, so the
/// dependencies of newly enabled mods are enabled too. Returns how many were added.
pub fn enable_dependencies_recursive(active: &mut Vec<String>, all_mods: &[ModInfo]) -> usize {
    let mut added = 0;
    // Each pass enables at least one mod, so the number of passes is bounded.
    for _ in 0..=all_mods.len() {
        let report = validate_dependencies(active, all_mods);
        let mut changed = false;
        for prob in report.problems {
            if let DependencyProblem::Disabled { required_id, .. } = prob {
                if add_active_id(active, &required_id) {
                    added += 1;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    added
}

impl App {
    pub fn set_language(&mut self, lang: Language) {
        self.is_russian = lang == Language::Russian;
        self.i18n = I18n::new(lang);
        if let Some(ref report) = self.analyzer.report {
            self.status_message = crate::analyzer::summary_for(report, self.i18n.language());
        } else {
            self.status_message = self.mods_count_status();
        }
    }

    fn mods_count_status(&self) -> String {
        self.mods_count(self.active_mods.len())
    }

    fn mods_count(&self, active: usize) -> String {
        fmt(
            self.i18n.get(TranslationKey::StatusModsCount),
            &[&self.all_mods.len().to_string(), &active.to_string()],
        )
    }

    /// Finds an installed mod by package ID: case-insensitive, and understands the
    /// `_steam` suffix RimWorld adds to a Workshop copy when a local copy also exists.
    pub fn find_mod(&self, id: &str) -> Option<&ModInfo> {
        lookup_mod(&self.mod_index, &self.all_mods, id)
    }

    /// Official content (Core/DLC in the game's Data folder) — never touched by the optimizer or deletion.
    pub fn is_official_mod(&self, m: &ModInfo) -> bool {
        is_official_content(m, self.steam_paths.game_data_path.as_deref())
    }

    /// Whether a mod passes the category filter of the mod list.
    pub fn passes_category_filter(&self, m: Option<&ModInfo>) -> bool {
        passes_category_filter(&self.category_filter, m)
    }

    /// Adds or removes a category of a mod by hand (right-click menu). Saved to disk.
    pub fn toggle_mod_category(&mut self, pkg_id: &str, cat: ModCategory) {
        let key = pkg_id.to_lowercase();
        let current = self.find_mod(pkg_id).map(|m| m.categories.clone()).unwrap_or_default();
        let mut cats = self.category_overrides.get(&key).cloned().unwrap_or(current);
        if let Some(pos) = cats.iter().position(|c| *c == cat) {
            cats.remove(pos);
        } else {
            cats.push(cat);
        }
        self.category_overrides.insert(key, cats);
        self.apply_category_overrides();
    }

    /// Drops the manual categories of a mod and goes back to the automatic ones.
    pub fn reset_mod_categories(&mut self, pkg_id: &str) {
        self.category_overrides.remove(&pkg_id.to_lowercase());
        self.apply_category_overrides();
    }

    fn apply_category_overrides(&mut self) {
        crate::categories::assign_categories(&mut self.all_mods, &self.category_overrides);
        if let Err(e) =
            crate::categories::save_overrides(&crate::categories::overrides_path(), &self.category_overrides)
        {
            self.status_message = tr!(
                "Не удалось сохранить категории: {}",
                "Could not save categories: {}",
                "无法保存分类：{}",
                e
            );
        }
    }

    /// Switches the game folder from Settings: recomputes engine, exe, Steam DLL, Mods/Data and rescans.
    pub fn set_game_path(&mut self, folder: PathBuf) {
        self.custom_game_path = Some(folder.clone());
        self.steam_paths.set_game_dir(folder);
        self.forget_saves_and_history();
        self.rescan_after_path_change();
    }

    /// Another folder: its saves are other ones, and "undo" must not bring back a list of the
    /// old one.
    fn forget_saves_and_history(&mut self) {
        self.saves.list.clear();
        // A list of the old folder may still be on its way.
        self.saves.rx = None;
        self.saves.loaded_at = None;
        self.saves.selected = None;
        self.saves.dialog = None;
        self.active_history = ActiveHistory::default();
        // Otherwise the list that comes with the new folder would count as an edit.
        self.active_history.settle(&self.active_mods);
    }

    pub fn set_workshop_path(&mut self, folder: PathBuf) {
        self.custom_workshop_path = Some(folder.clone());
        self.steam_paths.workshop_path = Some(folder);
        self.forget_saves_and_history();
        self.rescan_after_path_change();
    }

    pub fn set_mods_config_path(&mut self, file: PathBuf) {
        self.custom_config_path = Some(file.clone());
        self.mods_config_path = Some(file);
        self.forget_saves_and_history();
        self.reload_active_from_disk = true;
        self.config_unread = None;
        self.rescan_after_path_change();
    }

    /// Forgets hand-picked paths and detects everything again via Steam.
    pub fn reset_paths_to_auto(&mut self) {
        self.custom_game_path = None;
        self.custom_workshop_path = None;
        self.custom_config_path = None;
        self.steam_paths = detect_steam_paths();
        self.mods_config_path = get_default_mods_config_path();
        self.forget_saves_and_history();
        self.reload_active_from_disk = true;
        self.config_unread = None;
        self.rescan_after_path_change();
    }

    fn settings_snapshot(&self) -> crate::settings::AppSettings {
        let mut flags: Vec<String> = self.launch_flags.iter().cloned().collect();
        flags.sort();
        crate::settings::AppSettings {
            game_path: self.custom_game_path.clone(),
            workshop_path: self.custom_workshop_path.clone(),
            mods_config_path: self.custom_config_path.clone(),
            language: self.i18n.lang,
            launch_flags: flags,
            launch_extra_args: self.launch_extra_args.clone(),
            opt_threads: Some(self.optimizer.threads),
            opt_max_size: Some(self.optimizer.max_size),
            check_updates: self.check_updates,
            use_steamcmd: self.steamcmd.enabled_set.then_some(self.steamcmd.enabled),
            steamcmd_dir: self.steamcmd.custom_dir.clone(),
            backup_save_before_launch: self.backup_save_before_launch,
            save_backups_to_keep: self.save_backups_to_keep,
            workshop_via_steam_client: self.workshop_via_steam_client,
            translate_into: Some(self.translations.target_lang),
            watch_mod_updates: self.watch_mod_updates,
        }
    }

    /// Saves settings when anything changed (called every frame; writes only on change).
    fn save_settings_if_changed(&mut self) {
        // Imported settings wait for the restart: this run must not write its own over them.
        if self.settings_imported {
            return;
        }
        let snap = self.settings_snapshot();
        let mut last = self.last_saved_settings.clone();
        last.launch_flags.sort();
        if snap != last {
            match snap.save_to(&crate::settings::AppSettings::path()) {
                Ok(()) => self.last_saved_settings = snap,
                Err(e) => {
                    self.status_message = tr!(
                        "Не удалось сохранить настройки: {}",
                        "Could not save settings: {}",
                        "无法保存设置：{}",
                        e
                    );
                    self.last_saved_settings = snap; // don't retry every frame
                }
            }
        }
    }

    /// Launch arguments: checked flags valid for the detected engine + extra arguments.
    pub fn launch_args(&self) -> Vec<String> {
        let mut args: Vec<String> = known_launch_flags(self.steam_paths.engine)
            .iter()
            .filter(|(flag, _)| self.launch_flags.contains(*flag))
            .map(|(flag, _)| flag.to_string())
            .collect();
        args.extend(self.launch_extra_args.split_whitespace().map(str::to_string));
        // The game reads Config and Saves from its AppData folder unless told otherwise. When
        // the ModsConfig.xml chosen in Settings is elsewhere (e.g. inside the game folder),
        // point the game there, so it loads the same mod list (otherwise it ignores it).
        if let Some(dir) = self.save_data_folder() {
            if !args.iter().any(|a| a.to_lowercase().starts_with("-savedatafolder")) {
                args.push(format!("-savedatafolder={}", dir.display()));
            }
        }
        args
    }

    /// The `-savedatafolder` the game needs for the chosen ModsConfig.xml, if not the default.
    pub fn save_data_folder(&self) -> Option<PathBuf> {
        let config = self.mods_config_path.as_deref()?;
        crate::mods_config::save_data_folder_for(config, crate::mods_config::default_save_data_dir().as_deref())
    }

    fn rescan_after_path_change(&mut self) {
        self.rescan_paths_changed = self.is_rescanning();
        self.rescan_mods();
    }

    /// Starts a background scan of the mod folders (S5). If one is already running,
    /// another scan follows right after it, so the newest disk state always wins.
    pub fn rescan_mods(&mut self) {
        if self.rescan_rx.is_some() {
            self.rescan_again = true;
            return;
        }
        if !self.rescan_keep_status {
            self.status_message = tr!(
                "Сканирование модов на диске...",
                "Scanning mods on disk...",
                "正在扫描磁盘上的模组..."
            )
            .to_string();
        }

        self.watch_mod_folders();
        self.scanned_mods = self.mod_watch.seen().map(|(mods, _)| mods);
        self.scan_started = std::time::Instant::now();
        let workshop = self.steam_paths.workshop_path.clone();
        let local = self.steam_paths.local_mods_path.clone();
        let data = self.steam_paths.game_data_path.clone();
        let overrides = self.category_overrides.clone();
        let game_mm = self.steam_paths.game_major_minor();
        self.rescan_rx = Some(self.spawn_task(move || {
            let scanned = scan_mods(workshop.as_deref(), local.as_deref(), data.as_deref());
            // Two copies with the same packageId show up twice in the game's mod list: keep one, warn about it.
            let (mut unique, duplicates) = crate::scanner::dedupe_mods(scanned);
            // `*ByVersion` blocks of About.xml for the installed game version (S16).
            crate::scanner::resolve_versioned_fields(&mut unique, game_mm.as_deref());
            classify_and_link_translations(&mut unique);
            crate::categories::assign_categories(&mut unique, &overrides);
            let optimizer_dds = crate::optimizer::count_wrong_orientation(
                &crate::optimizer::manifest_path(),
                crate::optimizer::GAME_READS_FLIPPED,
            );
            RescanResult {
                mods: unique,
                duplicates,
                optimizer_dds,
            }
        }));
    }

    fn watch_mod_folders(&self) {
        let dirs = [&self.steam_paths.workshop_path, &self.steam_paths.local_mods_path];
        self.mod_watch.set_dirs(dirs.map(|d| d.as_deref()));
    }

    /// Reads the mods again when they changed on disk by themselves (a download, a removal,
    /// anything outside the manager): soon after it's over, now and then while it goes on.
    fn poll_mod_watch(&mut self) {
        self.watch_mod_folders();
        if self.rescan_rx.is_some() {
            return;
        }
        let Some((mods, changed)) = self.mod_watch.seen() else {
            return;
        };
        let Some(scanned) = &self.scanned_mods else {
            // The first look: the mods were read just before it.
            self.scanned_mods = Some(mods);
            return;
        };
        if Arc::ptr_eq(scanned, &mods) || *scanned == mods {
            return;
        }
        // Not under the user's hand, nor under a job on the mods' files.
        let dragging = self.repaint_ctx.as_ref().is_some_and(|c| c.dragged_id().is_some());
        let busy = dragging || self.delete_rx.is_some() || self.optimizer_busy();
        // These orders measure every mod's folder after each reading: once, at the end.
        let costly = matches!(self.inactive_sort, InactiveSort::Size | InactiveSort::Added);
        let wait_for_end = costly && changed < std::time::Duration::from_secs(10);
        if !busy && !wait_for_end && crate::mod_watch::rescan_due(changed, self.scan_started.elapsed(), self.scan_took)
        {
            self.status_is_count = self.status_message == self.mods_count_status();
            self.rescan_mods_keep_status();
        } else if let Some(ctx) = &self.repaint_ctx {
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
    }

    /// Reads the enabled mods from ModsConfig.xml. When it can't be read, the list stays as it
    /// was and the file is read again a little later (the game may be writing it right now).
    fn read_config(&mut self, tries_left: u8) -> Result<(), String> {
        let Some(config_p) = self.mods_config_path.clone() else {
            self.config_unread = None;
            return Ok(());
        };
        // Keep IDs that were not found on disk: they stay in ModsConfig.xml on save
        // and are shown as "not on disk" instead of being silently dropped.
        let on_disk = match read_active_mods(&config_p) {
            Ok(on_disk) => self.ids_for_folder_names(on_disk),
            Err(e) => {
                self.config_unread = Some((std::time::Instant::now() + CONFIG_READ_PAUSE, tries_left));
                return Err(e);
            }
        };
        self.config_unread = None;
        if let Some(list) = active_after_rescan(self.has_unsaved_changes(), self.reload_active_from_disk, &on_disk) {
            // Read from disk, not an edit: nothing to undo.
            self.active_history.settle(&list);
            self.active_mods = list;
        }
        self.reload_active_from_disk = false;
        self.remember_saved_order(&on_disk);
        Ok(())
    }

    /// The game takes a mod's folder name in ModsConfig.xml for the mod when no mod has it as its
    /// ID (`ModsConfig`, at the game's start), and writes the ID in its place: the same here.
    fn ids_for_folder_names(&self, list: Vec<String>) -> Vec<String> {
        list.into_iter()
            .map(|id| {
                if self.find_mod(&id).is_some() {
                    return id;
                }
                let by_folder = self.all_mods.iter().find(|m| {
                    m.dir_path
                        .file_name()
                        .is_some_and(|name| name.to_string_lossy() == id.as_str())
                });
                by_folder.map_or(id, |m| m.package_id.to_lowercase())
            })
            .collect()
    }

    /// Another try at a ModsConfig.xml that could not be read.
    fn poll_config_unread(&mut self) {
        let Some((at, tries_left)) = self.config_unread else {
            return;
        };
        // A running scan reads it at its end.
        if tries_left == 0 || self.rescan_rx.is_some() {
            return;
        }
        if std::time::Instant::now() < at {
            if let Some(ctx) = &self.repaint_ctx {
                ctx.request_repaint_after(CONFIG_READ_PAUSE);
            }
            return;
        }
        match self.read_config(tries_left - 1) {
            Ok(()) => {
                self.validate_deps();
                self.status_message = self.mods_count_status();
            }
            Err(e) => self.status_message = e,
        }
    }

    fn poll_rescan(&mut self) {
        let Some(result) = take_finished(&mut self.rescan_rx) else {
            return;
        };
        if !std::mem::take(&mut self.rescan_paths_changed) {
            match result {
                Ok(res) => self.apply_rescan(res),
                Err(TaskLost) => {
                    self.scan_took = self.scan_started.elapsed();
                    self.status_is_count = false;
                    self.rescan_keep_status = false;
                    self.status_message = task_lost();
                }
            }
        }
        if std::mem::take(&mut self.rescan_again) {
            self.rescan_mods();
        }
    }

    fn apply_rescan(&mut self, res: RescanResult) {
        self.scan_took = self.scan_started.elapsed();
        // Overrides may have changed while scanning: apply the current ones.
        let mut mods = res.mods;
        crate::categories::assign_categories(&mut mods, &self.category_overrides);
        let before = workshop_ids_of(&self.all_mods);
        self.all_mods = mods;
        // Sizes and dates of the old folders: loaded again for the chosen order.
        self.mod_sizes = None;
        self.mod_sizes_rx = None;
        self.mod_added = None;
        if matches!(self.inactive_sort, InactiveSort::Size | InactiveSort::Added) {
            self.set_inactive_sort(self.inactive_sort);
        }
        self.duplicate_mods = res.duplicates;
        self.optimizer.wrong_orientation = res.optimizer_dds;
        self.optimizer.picker.stale = true;
        self.machine.made = None;
        if let Some(root) = self.game_mods_dir().filter(|_| !cfg!(test)) {
            crate::translator::pack::bring_up_to_date(&crate::translator::pack::root(&root));
        }
        // Sets can be added or changed in the game itself: re-read them with the mods.
        self.refresh_modlists();
        self.rebuild_mod_index();

        // Drop cached thumbnails of mods that are gone (the cache folder doesn't grow forever).
        let previews: std::collections::HashSet<PathBuf> =
            self.all_mods.iter().filter_map(|m| m.preview_path.clone()).collect();
        std::thread::spawn(move || {
            crate::icon_cache::IconDiskCache::new(crate::icon_cache::IconDiskCache::default_cache_dir())
                .cleanup_unreferenced(&previews);
        });

        let config_error = self.read_config(CONFIG_READ_TRIES).err();
        self.forget_gone_mods(&before);
        self.content_after_rescan();

        self.update_companion_if_outdated();
        // Steam may have answered about the collections before the mods were read.
        let linked = self.linked_collection_ids();
        if self.active_mods.iter().any(|id| linked.contains(&id.to_lowercase())) {
            self.drop_linked_collections();
        }
        self.validate_deps();
        if std::mem::take(&mut self.translations.batch_search_after_scan) {
            self.start_batch_translation_search();
        }
        if std::mem::take(&mut self.pack_delete_after_scan) {
            if let Some(id) = self.workshop.downloaded.first().map(|i| i.id.clone()) {
                self.workshop.selected = Some(id.clone());
                self.request_pack_delete(pack_delete::Pack::Collection(id));
            }
        }
        if std::mem::take(&mut self.bisect.open_after_scan) {
            self.open_bisect();
        }
        if std::mem::take(&mut self.updates_after_scan) {
            self.look_for_mod_updates();
        }
        self.refresh_updated_mods();
        if !self.analyzer.initial_log_checked && self.analyzer.report.is_none() && self.analyzer.rx.is_none() {
            self.analyzer.initial_log_checked = true;
            let log_target = self
                .analyzer
                .custom_log_path
                .clone()
                .or_else(|| detect_rimworld_log_paths().into_iter().next().map(|(_, p)| p));
            if let Some(path) = log_target {
                let (mods, active) = (self.all_mods.clone(), self.active_mods.clone());
                self.analyzer.silent = true;
                let job = move || analyzer_tab::analyze_log(&path, &mods, &active, false);
                self.analyzer.rx = Some(self.spawn_task(job));
            }
        }
        self.name_search_when_ready();
        let renew_count = std::mem::take(&mut self.status_is_count);
        if !std::mem::take(&mut self.rescan_keep_status) || renew_count {
            // The first count after an update of the program gives way to the news of it.
            let news = self.program_update.news.take();
            self.status_message = news.unwrap_or_else(|| self.mods_count_status());
        }
        if let Some(e) = config_error {
            self.status_message = e;
        }
    }

    /// After a rescan: nothing is kept about mods that are gone. `before`: the Workshop IDs on
    /// disk until now.
    fn forget_gone_mods(&mut self, before: &HashSet<String>) {
        let items: HashSet<String> = self.all_mods.iter().filter_map(workshop_id_of).collect();
        if items.is_subset(before) {
            if let Some(stats) = self.workshop_stats.as_mut() {
                stats.retain(|id, _| items.contains(id));
            }
        } else {
            // New mods: asked about with the others. An answer still on its way lacks them.
            self.workshop_stats = None;
            self.workshop_stats_rx = None;
            if self.inactive_sort.needs_workshop() {
                self.set_inactive_sort(self.inactive_sort);
            }
        }

        let installed: HashSet<String> = self.all_mods.iter().map(|m| m.package_id.to_lowercase()).collect();
        if let Some(report) = self.mod_updates.as_mut() {
            report.mods.retain(|id, _| installed.contains(id));
            report.gone.retain(|id, _| installed.contains(id));
            report.not_for_game.retain(|id, _| installed.contains(id));
            if report.outdated_count() == 0 {
                self.filter_updates = false;
            }
        }

        // A mod that is enabled has its row also when it isn't on disk.
        let active: HashSet<String> = self.active_mods.iter().map(|id| id.to_lowercase()).collect();
        let has_row = |id: &String| {
            let id = id.to_lowercase();
            installed.contains(&id) || active.contains(&id)
        };
        self.selected_mod_ids.retain(has_row);
        self.selected_mod_id = self.selected_mod_id.take().filter(has_row);
    }

    // ----- Change notes of a Workshop mod (`changelog.rs`) -----

    /// Steam's records of installed Workshop items: the Steam client's and SteamCMD's.
    fn workshop_records(&self) -> Vec<PathBuf> {
        let mut acfs = Vec::new();
        if let Some(p) = self
            .steam_paths
            .workshop_path
            .as_deref()
            .and_then(crate::mod_updates::acf_path)
        {
            acfs.push(p);
        }
        let steamcmd_acf = self
            .steamcmd_dir()
            .join("steamapps")
            .join("workshop")
            .join("appworkshop_294100.acf");
        if steamcmd_acf.is_file() {
            acfs.push(steamcmd_acf);
        }
        acfs
    }

    /// Opens the "What changed" window for a Workshop mod and downloads its change notes.
    pub fn open_changelog(&mut self, workshop_id: &str) {
        let installed_mod = self
            .all_mods
            .iter()
            .find(|m| {
                workshop_id_of(m).as_deref() == Some(workshop_id)
                    || (m.frozen
                        && crate::freeze::read(&m.dir_path)
                            .is_some_and(|f| f.workshop_id.as_deref() == Some(workshop_id)))
            })
            .cloned();
        let title = installed_mod
            .as_ref()
            .map(|m| m.name.clone())
            .or_else(|| {
                self.workshop
                    .items
                    .iter()
                    .find(|i| i.id == workshop_id)
                    .map(|i| i.title.clone())
            })
            .unwrap_or_else(|| format!("#{workshop_id}"));
        self.changelog = Some(ChangelogWindow {
            workshop_id: workshop_id.to_string(),
            title,
            installed: None,
            notes: None,
            in_list: false,
        });
        let id = workshop_id.to_string();
        let records = self.workshop_records();
        self.changelog_rx = Some(self.spawn_task(move || {
            // A frozen copy is as old as its freeze; otherwise Steam's record knows.
            let installed = installed_mod.and_then(|m| {
                if m.frozen {
                    return crate::freeze::read(&m.dir_path).map(|f| f.frozen_at);
                }
                records
                    .iter()
                    .filter_map(|p| std::fs::read_to_string(p).ok())
                    .filter_map(|text| crate::mod_updates::parse_acf_installed(&text).get(&id).copied())
                    .max()
            });
            let notes = crate::changelog::fetch(&id);
            (id, installed, notes)
        }));
    }

    fn poll_changelog(&mut self) {
        let (id, installed, notes) = match take_finished(&mut self.changelog_rx) {
            Some(Ok(loaded)) => loaded,
            // The job of the window that is open: an older one's receiver was replaced.
            Some(Err(TaskLost)) => {
                if let Some(window) = self.changelog.as_mut() {
                    window.notes = Some(Err(task_lost()));
                }
                return;
            }
            None => return,
        };
        if let Some(window) = self.changelog.as_mut().filter(|w| w.workshop_id == id) {
            window.installed = installed;
            window.notes = Some(notes);
        }
    }

    /// Asks Steam (in the background, once per item per run) about Workshop items not on disk:
    /// the answer tells which are removed or hidden, so they aren't offered for download.
    pub fn check_workshop_items(&mut self, ids: &[String]) {
        if self.ws_item_rx.is_some() {
            return;
        }
        let new: Vec<String> = ids
            .iter()
            .filter(|id| crate::modlists::is_workshop_id(id) && !self.ws_item_checked.contains(*id))
            .cloned()
            .collect();
        if new.is_empty() {
            return;
        }
        self.ws_item_checked.extend(new.iter().cloned());
        let asked = new.clone();
        self.ws_item_rx = Some(self.spawn_task(move || (asked, crate::workshop_browse::fetch_items(&new))));
    }

    /// The item was asked about and Steam returned nothing: removed by its author or hidden.
    pub fn workshop_item_gone(&self, id: &str) -> bool {
        self.ws_item_checked.contains(id) && self.ws_item_rx.is_none() && !self.ws_item_titles.contains_key(id)
    }

    /// D1: a mod's Workshop ID: the one its file remembers, else from the Workshop ID index
    /// (the mod's name tells re-uploads apart).
    pub fn workshop_id_for(&self, package_id: &str, known: Option<&str>, name_hint: Option<&str>) -> Option<String> {
        // "workshop.<ID>" (a collection's mod that wasn't on disk yet) carries its ID itself.
        let own = package_id
            .strip_prefix("workshop.")
            .filter(|id| crate::modlists::is_workshop_id(id));
        known.or(own).map(str::to_string).or_else(|| {
            self.workshop_index
                .as_ref()?
                .lookup(package_id, name_hint)
                .map(str::to_string)
        })
    }

    /// Downloads RimSort's Workshop database (~4 MB) in the background and keeps an index.
    pub fn download_workshop_index(&mut self) {
        if self.workshop_index_rx.is_some() {
            return;
        }
        self.status_message = self.i18n.get(TranslationKey::WorkshopDbDownloading).to_string();
        self.workshop_index_rx = Some(self.spawn_task(|| (true, crate::workshop_db::download())));
    }

    /// The index is being read or downloaded.
    pub fn workshop_index_busy(&self) -> bool {
        self.workshop_index_rx.is_some()
    }

    /// Subscribes to Workshop items in one Steam session in the background.
    pub fn subscribe_workshop_ids(&mut self, ids: Vec<String>) {
        self.download_workshop_ids(ids, false);
    }

    /// Downloads Workshop items: SteamCMD when it is on, else the Steam client.
    /// `reinstall`: the old files were just removed, so Steam is asked to download again.
    fn download_workshop_ids(&mut self, ids: Vec<String>, reinstall: bool) {
        if self.steam_busy() || ids.is_empty() {
            return;
        }
        if self.steamcmd_active() {
            self.start_steamcmd_job(ids);
            return;
        }
        let t = self.i18n;
        if self.steam_paths.steam_dll_path.is_none() {
            self.status_message = fmt(t.get(TranslationKey::SetsNoSteamDll), &[crate::platform::STEAM_API_LIB]);
            return;
        }
        self.status_message = fmt(t.get(TranslationKey::SetsSubscribing), &[&ids.len().to_string()]);
        self.start_steam_client_download(ids, reinstall);
    }

    /// Hands the items to the background queue (`steam_queue`), which downloads them through
    /// the Steam client and sees the download through.
    fn start_steam_client_download(&mut self, ids: Vec<String>, force_download: bool) {
        self.steam_progress = Some(crate::steam::SteamDownloadProgress {
            total: ids.len(),
            active: true,
            ..Default::default()
        });
        self.workshop.requested.extend(ids.iter().cloned());
        self.steam_queue.set_dll(self.steam_queue_dll().as_deref());
        self.steam_queue.download(&ids, force_download);
    }

    /// The library the queue may reach Steam through: none while SteamCMD does the downloads.
    fn steam_queue_dll(&self) -> Option<PathBuf> {
        (!self.steamcmd_active())
            .then(|| self.steam_paths.steam_dll_path.clone())
            .flatten()
    }

    /// Stops the download for good: what Steam has taken, it still downloads by itself.
    pub fn stop_steam_wait(&mut self) {
        self.steam_queue.cancel_downloads();
        self.workshop.requested.clear();
        self.steam_rx = None;
        self.steam_progress = None;
        self.status_message = self.i18n.get(TranslationKey::SteamStoppedWaiting).to_string();
        self.rescan_mods_keep_status();
    }

    /// What the background queue has to say (called every frame).
    fn poll_steam_queue(&mut self) {
        use crate::steam_queue::Event;
        let dll = self.steam_queue_dll();
        self.steam_queue.set_dll(dll.as_deref());
        self.steam_queue.hold(self.delete_rx.is_some());
        let t = self.i18n;
        while let Some(event) = self.steam_queue.next_event() {
            match event {
                Event::Progress(prog) => {
                    self.status_message = if prog.bytes_total > 0 || prog.installed > 0 {
                        fmt(
                            t.get(TranslationKey::SteamDownloadProgress),
                            &[
                                &prog.installed.to_string(),
                                &prog.total.to_string(),
                                &prog.percent().to_string(),
                            ],
                        )
                    } else {
                        fmt(
                            t.get(TranslationKey::SteamDownloadProgressNoPct),
                            &[&prog.installed.to_string(), &prog.total.to_string()],
                        )
                    };
                    self.steam_progress = Some(prog);
                }
                Event::Session {
                    installed,
                    refused,
                    left,
                    goes_on,
                    error,
                } => {
                    self.steam_progress = None;
                    self.workshop.requested = self.steam_queue.download_ids();
                    let mut msg = if left == 0 {
                        tr!(
                            "Загрузка в Steam завершена, установлено модов: {}",
                            "Steam download finished, mods installed: {}",
                            "Steam 下载完成，已安装模组：{}",
                            installed
                        )
                    } else if goes_on {
                        tr!(
                            "Осталось скачать модов: {} — загрузка продолжится сама",
                            "Mods left to download: {} — the download goes on by itself",
                            "剩余待下载模组：{} — 将自动继续下载",
                            left
                        )
                    } else {
                        tr!(
                            "Осталось скачать модов: {}. Steam не отвечает: загрузка продолжится при следующем запуске менеджера",
                            "Mods left to download: {}. Steam does not answer: the download goes on at the manager's next start",
                            "剩余待下载模组：{}。Steam 没有响应：下次启动管理器时继续下载",
                            left
                        )
                    };
                    if refused > 0 {
                        msg.push_str(&tr!(
                            " | Удалены или скрыты в Workshop: {}",
                            " | Deleted or hidden on the Workshop: {}",
                            " | 在创意工坊中已删除或隐藏：{}",
                            refused
                        ));
                    }
                    if let Some(e) = error {
                        msg = format!("{} | {msg}", fmt(t.get(TranslationKey::SetsSubscribeError), &[&e]));
                    }
                    self.status_message = msg;
                    if installed > 0 {
                        self.rescan_mods_keep_status();
                    }
                }
                Event::Cancelled => {
                    self.steam_progress = None;
                    self.rescan_mods_keep_status();
                }
                Event::WaitsForRemoval { left, taken } if taken > 0 => {
                    self.status_message = tr!(
                        "Steam удаляет одни моды и докачивает другие одной пачкой: появятся все сразу (осталось: {})",
                        "Steam removes some mods and downloads the others in one go: they all appear at once (left: {})",
                        "Steam 正在一次性删除部分模组并下载其余模组：将同时出现（剩余：{}）",
                        left
                    );
                }
                Event::WaitsForRemoval { left, .. } => {
                    self.status_message = tr!(
                        "Steam удаляет файлы других модов, потом начнётся загрузка (модов: {})",
                        "Steam is removing the files of other mods, the download starts after that (mods: {})",
                        "Steam 正在删除其他模组的文件，之后开始下载（模组：{}）",
                        left
                    );
                }
                Event::WaitsForGame { left } => {
                    self.status_message = tr!(
                        "Осталось скачать модов: {} — загрузка продолжится после закрытия игры",
                        "Mods left to download: {} — the download goes on once the game closes",
                        "剩余待下载模组：{} — 关闭游戏后继续下载",
                        left
                    );
                }
                Event::Removed { done, left: 0 } => {
                    self.status_message = tr!(
                        "Steam удалил файлы модов: {}",
                        "Steam removed the files of mods: {}",
                        "Steam 已删除模组文件：{}",
                        done
                    );
                    self.rescan_mods_keep_status();
                }
                Event::Removed { done, left } => {
                    self.status_message = tr!(
                        "Steam удаляет файлы модов: {} из {}",
                        "Steam is removing the files of mods: {} of {}",
                        "Steam 正在删除模组文件：{} / {}",
                        done,
                        done + left
                    );
                }
                Event::NotRemoved(n) => {
                    self.status_message = tr!(
                        "Steam так и не удалил файлы модов: {}. Перезапустите Steam",
                        "Steam has not removed the files of mods: {}. Restart Steam",
                        "Steam 仍未删除模组文件：{}。请重启 Steam",
                        n
                    );
                    self.rescan_mods_keep_status();
                }
            }
        }
    }

    /// The game's Mods folder, where links to downloaded mods go.
    pub fn game_mods_dir(&self) -> Option<PathBuf> {
        self.steam_paths
            .local_mods_path
            .clone()
            .or_else(|| self.steam_paths.game_path.as_ref().map(|g| g.join("Mods")))
    }

    // ----- Find missing mods by name (D1) -----

    /// A missing mod with no Workshop link, to look for by name. Core and DLC are left out.
    fn wanted(&self, package_id: &str, known: Option<&str>, name: Option<&str>) -> Option<crate::name_search::Wanted> {
        let lower = package_id.to_lowercase();
        if self.find_mod(package_id).is_some()
            || lower == "ludeon.rimworld"
            || lower.starts_with("ludeon.rimworld.")
            || self.workshop_id_for(package_id, known, name).is_some()
        {
            return None;
        }
        let db = self
            .workshop_index
            .as_ref()
            .and_then(|i| i.by_package.get(&lower))
            .map(|items| items.iter().map(|(id, _)| id.clone()).collect())
            .unwrap_or_default();
        Some(crate::name_search::Wanted {
            package_id: package_id.to_string(),
            name: name.filter(|n| !n.trim().is_empty()).unwrap_or(package_id).to_string(),
            known: db,
        })
    }

    /// Opens the "find by name" window and searches the Workshop for each mod in the
    /// background (3 requests at a time, like the modpack translation search).
    pub fn start_name_search(&mut self, source: String, wanted: Vec<crate::name_search::Wanted>) {
        if wanted.is_empty() {
            return;
        }
        self.name_search_stop.store(true, Ordering::Relaxed);
        let stop = Arc::new(AtomicBool::new(false));
        self.name_search_stop = stop.clone();
        let installed = workshop_ids_of(&self.all_mods);
        self.name_search = Some(crate::name_search::NameSearch::new(source, wanted.clone()));
        let (tx, rx) = channel();
        self.name_search_rx = Some(rx);
        let ctx = self.repaint_ctx.clone();
        let route = self.workshop_route();
        std::thread::spawn(move || {
            use std::sync::atomic::AtomicUsize;
            let _repaint = repaint_on_drop(ctx.clone());
            let tx = tx;
            let next = AtomicUsize::new(0);
            std::thread::scope(|s| {
                for _ in 0..3 {
                    s.spawn(|| loop {
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(w) = wanted.get(i) else { break };
                        let query = crate::name_search::clean_name(&w.name);
                        let msg = match search_steam_workshop(&query, &route) {
                            Ok(raw) => NameSearchMsg::Found(i, crate::name_search::matches_for(raw, w, &installed)),
                            Err(_) => NameSearchMsg::Failed(i),
                        };
                        let _ = tx.send(msg);
                        if let Some(ctx) = &ctx {
                            ctx.request_repaint();
                        }
                    });
                }
            });
            let _ = tx.send(NameSearchMsg::Done);
        });
    }

    /// RWMM_TAB=saves-findname: starts the search once both the mods and the saves are read.
    fn name_search_when_ready(&mut self) {
        if !self.name_search_after_load || self.all_mods.is_empty() || self.saves.list.is_empty() {
            return;
        }
        self.name_search_after_load = false;
        let name = self
            .saves
            .selected
            .clone()
            .or_else(|| self.saves.list.first().map(|s| s.name.clone()));
        let Some(save) = name.and_then(|n| self.saves.list.iter().find(|s| s.name == n)) else {
            return;
        };
        let (source, wanted) = (save.name.clone(), self.missing_mods(save.mods()).wanted);
        self.start_name_search(source, wanted);
    }

    pub fn stop_name_search(&mut self) {
        self.name_search_stop.store(true, Ordering::Relaxed);
    }

    pub fn close_name_search(&mut self) {
        self.stop_name_search();
        self.name_search = None;
        self.name_search_rx = None;
    }

    fn poll_name_search(&mut self) {
        let Some(rx) = &self.name_search_rx else { return };
        let (messages, mut done) = drain(rx);
        for msg in messages {
            let Some(search) = self.name_search.as_mut() else { break };
            match msg {
                NameSearchMsg::Found(i, matches) => search.set_matches(i, matches),
                NameSearchMsg::Failed(i) => search.set_failed(i),
                NameSearchMsg::Done => done = true,
            }
        }
        if done {
            self.name_search_rx = None;
            if let Some(search) = self.name_search.as_mut() {
                search.running = false;
            }
        }
    }

    /// Subscribes to the ticked items of the "find by name" window in one Steam session.
    pub fn subscribe_name_search_checked(&mut self) {
        if self.steam_busy() {
            return;
        }
        let Some(search) = self.name_search.as_mut() else {
            return;
        };
        let mut ids: Vec<String> = search.checked.drain().collect();
        ids.sort();
        search.subscribed.extend(ids.iter().cloned());
        self.subscribe_workshop_ids(ids);
    }

    // ----- Top bar tabs (U1) -----

    /// Whether the tab is in the top bar. A hidden tab can still be opened by a button
    /// that leads to it (e.g. leftover DDS files -> Optimizer).
    pub fn tab_visible(&self, tab: AppTab) -> bool {
        let p = &self.ui_prefs.tabs;
        match tab {
            AppTab::Workshop => !p.hide_workshop,
            AppTab::Sets => !p.hide_sets,
            AppTab::Saves => !p.hide_saves,
            AppTab::Translations => !p.hide_translations,
            AppTab::Optimizer => !p.hide_optimizer,
            AppTab::Mods => !p.hide_mods,
            AppTab::Analyzer => !p.hide_analyzer,
            AppTab::Settings => true,
        }
    }

    /// The tabs the side bar shows, as the user set them up in Settings (Settings always).
    pub fn visible_tabs(&self) -> Vec<AppTab> {
        AppTab::ALL.into_iter().filter(|tab| self.tab_visible(*tab)).collect()
    }

    /// Counts next to the tabs' names: active mods, modpacks, saves, downloaded collections.
    fn nav_count(&self, tab: AppTab) -> Option<usize> {
        let there = |s: &&crate::saves::SaveInfo| !crate::saves::in_trash(&s.name);
        let n = match tab {
            AppTab::Mods => return Some(self.active_mods.len()),
            AppTab::Sets => self.modpacks.lists.len(),
            AppTab::Saves => self.saves.list.iter().filter(there).count(),
            AppTab::Workshop => self.workshop.downloaded.len(),
            _ => return None,
        };
        (n > 0).then_some(n)
    }

    /// A tab's name.
    pub fn tab_name(&self, tab: AppTab) -> &'static str {
        Self::tab_title(self.i18n, tab)
    }

    /// A tab's name in the given language set (no borrow of the app).
    pub fn tab_title(t: I18n, tab: AppTab) -> &'static str {
        let key = match tab {
            AppTab::Mods => TranslationKey::TabMods,
            AppTab::Workshop => TranslationKey::TabWorkshop,
            AppTab::Sets => TranslationKey::TabSets,
            AppTab::Saves => TranslationKey::TabSaves,
            AppTab::Translations => TranslationKey::TabTranslations,
            AppTab::Optimizer => TranslationKey::TabOptimizer,
            AppTab::Analyzer => TranslationKey::TabAnalyzer,
            AppTab::Settings => TranslationKey::TabSettings,
        };
        t.get(key)
    }

    // ----- Mod updates (F10) -----

    /// "Updates": asks the Workshop which installed mods have a newer version.
    pub fn check_mod_updates(&mut self) {
        // The check at the start may still be running: its answer will do, told in full.
        self.mod_updates_quiet = false;
        if self.mod_updates_rx.is_some() {
            return;
        }
        let t = self.i18n;
        self.status_message = match self.start_mods_check() {
            0 => t.get(TranslationKey::UpdatesNothing).to_string(),
            n => fmt(t.get(TranslationKey::UpdatesChecking), &[&n.to_string()]),
        };
    }

    /// The same without being asked: only updates that were found are told.
    fn look_for_mod_updates(&mut self) {
        if self.mod_updates_rx.is_none() {
            self.mod_updates_quiet = self.start_mods_check() > 0;
        }
    }

    /// The check, in the background; how many mods it is about. Covers Workshop mods and, on a
    /// game without Steam, local copies kept in folders named by their Workshop ID.
    fn start_mods_check(&mut self) -> usize {
        let items: Vec<crate::mod_updates::CheckItem> = self
            .all_mods
            .iter()
            .filter(|m| !self.is_official_mod(m))
            .filter_map(|m| {
                let workshop_id = workshop_id_of(m)?;
                Some(crate::mod_updates::CheckItem {
                    package_id: m.package_id.clone(),
                    workshop_id,
                    dir: m.dir_path.clone(),
                    local_versions: m.supported_versions.clone(),
                })
            })
            .collect();
        let count = items.len();
        if count > 0 {
            let acfs = self.workshop_records();
            let game = self.steam_paths.game_major_minor();
            self.mod_updates_rx = Some(self.spawn_task(move || crate::mod_updates::check(items, acfs, game)));
            self.update_replacements();
        }
        count
    }

    pub fn checking_mod_updates(&self) -> bool {
        self.mod_updates_rx.is_some()
    }

    /// SC1: downloads the outdated mods of the game's Mods folder again (SteamCMD).
    pub fn update_outdated_mods(&mut self) {
        let ids = self.steamcmd_updatable_ids();
        self.subscribe_workshop_ids(ids);
    }

    /// What the last check found for a mod (only mods with a newer version).
    pub fn mod_update(&self, package_id: &str) -> Option<&crate::mod_updates::ModUpdate> {
        self.mod_updates
            .as_ref()
            .and_then(|r| r.mods.get(&package_id.to_lowercase()))
    }

    // ----- Duplicates the player hid (F9 of the plan) -----

    /// Duplicates to show: not hidden, or hidden with other folders than now.
    pub fn shown_duplicates(&self) -> Vec<&crate::scanner::DuplicateModEntry> {
        self.duplicate_mods
            .iter()
            .filter(|d| !self.is_duplicate_ignored(d))
            .collect()
    }

    fn is_duplicate_ignored(&self, d: &crate::scanner::DuplicateModEntry) -> bool {
        self.ignored_duplicates
            .get(&d.package_id.to_lowercase())
            .is_some_and(|dirs| d.origins.iter().all(|(_, dir)| dirs.contains(dir)))
    }

    /// The duplicates that are hidden now (Settings).
    pub fn hidden_duplicates(&self) -> Vec<&crate::scanner::DuplicateModEntry> {
        self.duplicate_mods
            .iter()
            .filter(|d| self.is_duplicate_ignored(d))
            .collect()
    }

    /// "Ignore" on a duplicate: hidden while it has these copies.
    pub fn ignore_duplicate(&mut self, package_id: &str) {
        let Some(d) = self
            .duplicate_mods
            .iter()
            .find(|d| d.package_id.eq_ignore_ascii_case(package_id))
        else {
            return;
        };
        let dirs = d.origins.iter().map(|(_, dir)| dir.clone()).collect();
        self.ignored_duplicates.insert(package_id.to_lowercase(), dirs);
        self.save_ignored_duplicates();
    }

    // ----- Settings in one file (F9 of the plan, item 22) -----

    /// "Save settings to a file": the current settings go to disk first, then into the zip.
    pub fn export_settings(&mut self, target: &Path) {
        self.save_settings_if_changed();
        let t = self.i18n;
        self.status_message = match crate::settings_backup::export(&crate::game_install::manager_data_dir(), target) {
            Ok(n) => fmt(
                t.get(TranslationKey::SettingsBackupExported),
                &[&n.to_string(), &target.display().to_string()],
            ),
            Err(e) => fmt(t.get(TranslationKey::SettingsBackupError), &[&e]),
        };
    }

    /// "Load settings from a file": replaces the settings files, then offers a restart.
    pub fn import_settings(&mut self, source: &Path) {
        let t = self.i18n;
        match crate::settings_backup::import(source, &crate::game_install::manager_data_dir()) {
            Ok(n) => {
                self.settings_imported = true;
                self.status_message = fmt(t.get(TranslationKey::SettingsBackupImported), &[&n.to_string()]);
                self.pending_question = Some(PendingQuestion::RestartAfterImport);
            }
            Err(e) => self.status_message = fmt(t.get(TranslationKey::SettingsBackupError), &[&e]),
        }
    }

    /// Starts the program again and closes this window (imported settings load at start).
    fn restart(&mut self, ctx: &egui::Context) {
        let t = self.i18n;
        // An unsaved load order would be lost without the usual question.
        if self.has_unsaved_changes() {
            self.status_message = t.get(TranslationKey::SettingsBackupRestartUnsaved).to_string();
            return;
        }
        match std::env::current_exe().and_then(|exe| std::process::Command::new(exe).spawn()) {
            Ok(_) => {
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Err(e) => self.status_message = fmt(t.get(TranslationKey::SettingsBackupError), &[&e.to_string()]),
        }
    }

    /// Shows every hidden duplicate again.
    pub fn show_ignored_duplicates(&mut self) {
        self.ignored_duplicates.clear();
        self.save_ignored_duplicates();
    }

    /// Shows one hidden duplicate again.
    pub fn show_ignored_duplicate(&mut self, package_id: &str) {
        self.ignored_duplicates.remove(&package_id.to_lowercase());
        self.save_ignored_duplicates();
    }

    fn save_ignored_duplicates(&mut self) {
        if let Err(e) = save_ignored_duplicates(&ignored_duplicates_path(), &self.ignored_duplicates) {
            self.status_message = fmt(self.i18n.get(TranslationKey::DuplicatesSaveFailed), &[&e.to_string()]);
        }
    }

    // ----- Watching the game after a launch -----

    /// Spawns a background task that waits for RimWorld to exit and then analyzes a fresh Player.log.
    /// It is also what ends a measured launch, so it runs even when there is no log yet.
    fn spawn_game_log_watch(&self) -> Receiver<Option<LogReport>> {
        let custom_log = self.analyzer.custom_log_path.clone();
        let find_log = move || {
            custom_log
                .clone()
                .or_else(|| detect_rimworld_log_paths().into_iter().next().map(|(_, p)| p))
        };
        let mods = self.all_mods.clone();
        let active = self.active_mods.clone();
        let launched_at = std::time::SystemTime::now()
            .checked_sub(std::time::Duration::from_secs(2))
            .unwrap_or(std::time::UNIX_EPOCH);
        let launch_clock = std::time::Instant::now();
        self.spawn_task(move || {
            // A measured launch: verbose logging off again, however the watch ends. Not while
            // the game runs: it would overwrite Prefs.xml (then the manager's next start does it).
            let measured = OnDrop(end_measured_launch);
            // The game may make its first log only now.
            let mut live_log = find_log();
            // Wait up to 20 s for RimWorld to appear in the process list.
            let mut pid = None;
            for _ in 0..GAME_START_TRIES {
                pid = crate::game_install::game_pid();
                if pid.is_some() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            let mut pid = pid?;
            // F11: measure the loading while the game runs. When Steam restarts the game the
            // PID changes: the CPU time and disk reads of the first process carry over.
            let mut probe = crate::load_time::LoadProbe::default();
            // The samples of the last launch, to see why a time was or was not measured.
            let mut probe_log = std::fs::File::create(crate::load_time::probe_log_path()).ok();
            if let Some(f) = probe_log.as_mut() {
                use std::io::Write;
                let _ = writeln!(f, "{}", crate::load_time::ProbeSample::CSV_HEADER);
            }
            let mut base = crate::game_install::ProcessStats::default();
            let mut last = base;
            let mut measurable = true;
            loop {
                if measurable && probe.result().is_none() {
                    match crate::game_install::process_stats(pid) {
                        Some(stats) => {
                            last = stats;
                            if live_log.is_none() {
                                live_log = find_log();
                            }
                            let log_len = live_log.as_ref().and_then(|p| std::fs::metadata(p).ok());
                            let sample = crate::load_time::ProbeSample {
                                cpu_secs: base.cpu_secs + stats.cpu_secs,
                                read_bytes: base.read_bytes + stats.read_bytes,
                                private_bytes: stats.private_bytes,
                                log_len: log_len.map_or(0, |m| m.len()),
                                responsive: stats.responsive,
                            };
                            let secs = launch_clock.elapsed().as_secs_f32();
                            let done = probe.push(secs, sample);
                            if let Some(f) = probe_log.as_mut() {
                                use std::io::Write;
                                let _ = writeln!(f, "{}", sample.csv_row(secs, done));
                            }
                        }
                        None => measurable = false,
                    }
                }
                std::thread::sleep(std::time::Duration::from_secs(1));
                match crate::game_install::game_pid() {
                    Some(p) if p == pid => {}
                    Some(p) => {
                        base.cpu_secs += last.cpu_secs;
                        base.read_bytes += last.read_bytes;
                        last = crate::game_install::ProcessStats::default();
                        pid = p;
                    }
                    None => break,
                }
            }
            // Give the game a moment to flush Player.log (and write Prefs.xml) on exit.
            std::thread::sleep(std::time::Duration::from_millis(600));
            drop(measured);
            let path = find_log()?;
            let fresh = std::fs::metadata(&path)
                .and_then(|m| m.modified())
                .is_ok_and(|t| t >= launched_at);
            if !fresh {
                return None;
            }
            let mut report = analyzer_tab::analyze_log(&path, &mods, &active, true);
            // The companion mod's own time (from the log) beats the guess from outside.
            report.load_time_secs = report.load_time_secs.or(probe.result());
            Some(report)
        })
    }

    /// Watches for RimWorld to exit after a normal launch so F9 / F11 only record verified runs.
    fn start_launch_game_watch(&mut self) {
        self.launch_watch_rx = Some(self.spawn_game_log_watch());
    }

    /// Mods related to the selected one (highlighted in both lists).
    pub fn related_to_selected(&self) -> std::collections::HashMap<String, crate::relations::Relation> {
        self.selected_mod_id
            .as_deref()
            .and_then(|id| self.find_mod(id))
            .map(|sel| crate::relations::related_mods(sel, &self.all_mods))
            .unwrap_or_default()
    }

    /// A mod's display name: the installed mod's name, else its ID.
    pub fn mod_display_name(&self, id: &str) -> String {
        self.find_mod(id)
            .map(|m| m.name.clone())
            .or_else(|| self.name_in_modpacks(id).map(str::to_string))
            .unwrap_or_else(|| id.to_string())
    }

    /// What a modpack calls a mod that isn't on disk.
    pub fn name_in_modpacks(&self, id: &str) -> Option<&str> {
        self.modpacks.lists.iter().find_map(|list| {
            let place = list.ids.iter().position(|known| known.eq_ignore_ascii_case(id))?;
            list.names
                .get(place)
                .map(|name| name.trim())
                .filter(|name| !name.is_empty())
        })
    }

    /// Whether a Steam request (subscribe, check) is running now.
    /// A Steam subscription or a SteamCMD download is running.
    pub fn steam_busy(&self) -> bool {
        self.steam_rx.is_some() || self.steamcmd.rx.is_some() || self.steam_queue.downloading()
    }

    /// Loads a backup into the list as unsaved changes: ModsConfig.xml changes only on "Save".
    pub fn restore_backup(&mut self, backup: &crate::mods_config::ConfigBackup) {
        self.skip_save_check = true;
        self.active_mods = backup.mods.clone();
        self.validate_deps();
        self.status_message = tr!(
            "Загружен порядок от {} — нажмите «Сохранить порядок», чтобы его увидела игра",
            "Loaded the order from {} — press \"Save Order\" so the game sees it",
            "已从 {} 加载排序 — 请点击「保存排序」让游戏使用它",
            crate::ui::components::local_date_time(backup.saved_at)
        );
    }

    /// Workshop IDs of the missing dependencies: from the About.xml of the mod that needs
    /// one (`steamWorkshopUrl`), else from the Workshop database when it's downloaded.
    pub fn missing_dependency_workshop_ids(&self) -> Vec<String> {
        let index = self.workshop_index.as_ref();
        let mut ids: Vec<String> = Vec::new();
        for problem in &self.dependency_report.problems {
            if let DependencyProblem::Missing {
                required_id,
                required_info,
                ..
            } = problem
            {
                let ws = required_info
                    .workshop_id
                    .clone()
                    .or_else(|| index.and_then(|idx| idx.lookup(required_id, None)).map(str::to_string));
                if let Some(ws) = ws {
                    if !ids.contains(&ws) {
                        ids.push(ws);
                    }
                }
            }
        }
        ids
    }

    /// Downloads every missing dependency the Workshop database knows, in one go.
    pub fn download_missing_dependencies(&mut self) {
        let ids = self.missing_dependency_workshop_ids();
        self.subscribe_workshop_ids(ids);
    }

    /// Mods the user just enabled by hand (double click, menu, drag): says once per session
    /// which of them do not declare the installed game version.
    pub fn warn_no_version(&mut self, ids: &[String]) {
        let game_mm = self.steam_paths.game_major_minor();
        let found: Vec<(String, String)> = ids
            .iter()
            .filter_map(|id| self.find_mod(id))
            .filter(|m| crate::version_check::supports_version(m, game_mm.as_deref()) == Some(false))
            .map(|m| (m.package_id.to_lowercase(), m.name.clone()))
            .filter(|(id, _)| !self.warned_no_version.contains(id))
            .collect();
        if found.is_empty() {
            return;
        }
        let version = game_mm.unwrap_or_else(|| "?".to_string());
        let t = self.i18n;
        self.status_message = if let [(_, name)] = found.as_slice() {
            fmt(t.get(TranslationKey::ModsNoVersionWarnOne), &[name, &version])
        } else {
            let mut names: Vec<&str> = found.iter().take(3).map(|(_, n)| n.as_str()).collect();
            if found.len() > 3 {
                names.push("…");
            }
            fmt(
                t.get(TranslationKey::ModsNoVersionWarnMany),
                &[&found.len().to_string(), &version, &names.join(", ")],
            )
        };
        self.warned_no_version.extend(found.into_iter().map(|(id, _)| id));
    }

    /// Enables every missing dependency, including dependencies of the mods it just
    /// enabled, then sorts the load order once.
    pub fn auto_fix_dependencies(&mut self) {
        let dropped = self.drop_translations_of_conflicting();
        let added = enable_dependencies_recursive(&mut self.active_mods, &self.all_mods);
        let translations = match self.game_language() {
            Some(folder) => {
                let active = self.active_mods.clone();
                self.add_translations_of(&active, |m| mods::has_language_folder(m, &folder))
            }
            None => Vec::new(),
        };
        self.active_mods = sort_load_order_with_db(&self.active_mods, &self.all_mods, Some(&self.community_db));
        self.dep_alert_ignored.clear();
        self.validate_deps();
        self.status_message = if added > 0 {
            tr!(
                "Включено зависимостей: {}, порядок загрузки отсортирован",
                "Enabled dependencies: {}, load order sorted",
                "已启用前置：{}，加载顺序已排序",
                added
            )
        } else {
            self.i18n.get(TranslationKey::AppSortedMsg).to_string()
        };
        if !translations.is_empty() {
            self.status_message.push_str(" | ");
            self.status_message.push_str(&tr!(
                "включено скачанных переводов: {}",
                "turned on translations already on disk: {}",
                "已启用本地已有的翻译：{}",
                translations.len()
            ));
        }
        if !dropped.is_empty() {
            self.status_message.push_str(" | ");
            self.status_message.push_str(&tr!(
                "выключены переводы модов, которые конфликтуют с включёнными: {}",
                "turned off translations of mods that conflict with the active ones: {}",
                "已关闭与已启用模组冲突的模组的翻译：{}",
                dropped.len()
            ));
        }
        let missing = self.dependency_report.missing_list().len();
        if missing > 0 {
            self.status_message.push_str(" | ");
            self.status_message.push_str(&fmt(
                self.i18n.get(TranslationKey::DepMissingManual),
                &[&missing.to_string()],
            ));
        }
        if self.dependency_report.incompatible_count() > 0 {
            self.status_message.push_str(" | ");
            self.status_message
                .push_str(self.i18n.get(TranslationKey::DepIncompatibleManual));
        }
    }

    pub fn request_delete_single(&mut self, pkg_id: &str) {
        let Some(m) = self.find_mod(pkg_id) else {
            return;
        };
        if self.is_official_mod(m) {
            self.status_message = tr!(
                "Защищённый мод '{}' нельзя удалить",
                "Protected mod '{}' can't be deleted",
                "受保护的模组「{}」不能删除",
                m.package_id
            );
            return;
        }
        let pending = PendingDelete {
            kind: DeleteKind::Single,
            ids: vec![m.package_id.clone()],
            names: vec![m.name.clone()],
            copies: Vec::new(),
            pack: None,
        };
        self.pending_delete = Some(pending);
    }

    /// Asks for confirmation of a context menu action on mods (delete, unsubscribe,
    /// reinstall); only the mods it applies to are listed. Core and DLC are left out.
    pub fn request_mod_action(&mut self, kind: DeleteKind, ids: &[String]) {
        let mods: Vec<&ModInfo> = ids
            .iter()
            .filter_map(|id| self.find_mod(id))
            .filter(|m| !self.is_official_mod(m))
            .filter(|m| match kind {
                DeleteKind::Unsubscribe => m.steam_item_id.is_some(),
                DeleteKind::Reinstall => self.can_reinstall(m),
                DeleteKind::Freeze => can_freeze(m),
                DeleteKind::Unfreeze => m.frozen,
                _ => true,
            })
            .collect();
        if mods.is_empty() {
            return;
        }
        let pending = PendingDelete {
            kind,
            ids: mods.iter().map(|m| m.package_id.clone()).collect(),
            names: mods.iter().map(|m| m.name.clone()).collect(),
            copies: Vec::new(),
            pack: None,
        };
        self.pending_delete = Some(pending);
    }

    /// A mod can be downloaded again: a Steam subscription, or a copy in the Mods folder
    /// named by its Workshop ID while SteamCMD downloads mods.
    pub fn can_reinstall(&self, m: &ModInfo) -> bool {
        if self.is_official_mod(m) {
            return false;
        }
        // A frozen mod keeps its version: unfreeze it first.
        !m.frozen && (m.steam_item_id.is_some() || (self.steamcmd_active() && workshop_id_of(m).is_some()))
    }

    /// After a background deletion: deleted mods leave the active list, unsubscribed ones
    /// too; reinstalled ones stay and are downloaded again.
    fn finish_delete_job(&mut self, kind: DeleteKind, targets: Vec<DeleteTarget>, done: &DeleteDone) {
        match kind {
            DeleteKind::Unsubscribe => {
                if done.steam_ok {
                    let ids: Vec<String> = targets.iter().map(|(id, _, _)| id.clone()).collect();
                    self.turn_off(&ids);
                    let removals = targets.into_iter().filter_map(|(_, dir, ws)| {
                        let ws = ws?;
                        let accepted = done.unsubscribed.contains(&ws);
                        (accepted || done.not_yet.contains(&ws)).then_some(())?;
                        let id = ws.parse().ok()?;
                        Some(crate::steam_queue::Removal { id, dir, accepted })
                    });
                    self.steam_queue.removing(removals.collect());
                }
            }
            DeleteKind::Reinstall => {
                let ws_ids: Vec<String> = targets
                    .into_iter()
                    .filter(|(_, dir, _)| !dir.exists())
                    .filter_map(|(_, _, ws)| ws)
                    .collect();
                if !ws_ids.is_empty() {
                    if self.steam_busy() {
                        self.status_message = self.i18n.get(TranslationKey::ModsReinstallBusy).to_string();
                    } else {
                        self.download_workshop_ids(ws_ids, true);
                    }
                }
            }
            // The mods stay installed and enabled; the rescan picks up the new folders.
            DeleteKind::Freeze | DeleteKind::Unfreeze => {}
            _ => {
                let gone: Vec<String> = targets
                    .into_iter()
                    .filter(|(_, dir, _)| !dir.exists())
                    .map(|(id, _, _)| id)
                    .collect();
                self.turn_off(&gone);
            }
        }
    }

    /// Runs the deletion the user confirmed in the modal window.
    /// Runs the deletion the user confirmed in the modal window — in the background: the
    /// Steam request and moving big folders to the Recycle Bin take seconds (R4).
    pub fn confirm_pending_delete(&mut self) {
        // Another deletion runs: the question stays, to be answered after it.
        if self.delete_rx.is_some() {
            return;
        }
        let Some(pending) = self.pending_delete.take() else {
            return;
        };
        let targets: Vec<ModInfo> = pending
            .ids
            .iter()
            .filter_map(|id| self.find_mod(id))
            .filter(|m| !self.is_official_mod(m))
            .cloned()
            .chain(pending.copies.iter().cloned())
            .collect();
        if targets.is_empty() {
            return;
        }
        self.deleting_pack.clone_from(&pending.pack);
        let steam_paths = self.steam_paths.clone();
        let freezing = matches!(pending.kind, DeleteKind::Freeze | DeleteKind::Unfreeze);
        let mods_dir = self.game_mods_dir();
        self.status_message = if freezing {
            self.i18n.get(TranslationKey::FreezeWorking).to_string()
        } else {
            tr!("Удаление...", "Deleting...", "正在删除...").to_string()
        };
        self.delete_job = Some((
            pending.kind,
            targets
                .iter()
                .map(|m| (m.package_id.clone(), m.dir_path.clone(), workshop_id_of(m)))
                .collect(),
        ));
        let t = self.i18n;
        let done = |message: String| DeleteDone {
            message,
            steam_ok: true,
            ..Default::default()
        };
        // Steam is needed for this one, a download goes on after it. And these mods are not
        // to be downloaded any more (a reinstall asks for them again itself).
        if !freezing {
            let ids: Vec<String> = targets.iter().filter_map(workshop_id_of).collect();
            self.steam_queue.hold(true);
            self.steam_queue.forget_downloads(&ids);
            self.steam_queue.interrupt(std::time::Duration::from_secs(5));
        }

        self.delete_rx = Some(self.spawn_task(move || match pending.kind {
            DeleteKind::Freeze | DeleteKind::Unfreeze => {
                let freeze = pending.kind == DeleteKind::Freeze;
                let results: Vec<Result<(), String>> = targets
                    .iter()
                    .map(|m| {
                        if freeze {
                            crate::freeze::freeze(m, workshop_id_of(m), mods_dir.as_deref()).map(|_| ())
                        } else {
                            crate::freeze::unfreeze(&m.dir_path, steam_paths.workshop_path.as_deref()).map(|_| ())
                        }
                    })
                    .collect();
                let ok = results.iter().filter(|r| r.is_ok()).count();
                let key = if freeze {
                    TranslationKey::FreezeDone
                } else {
                    TranslationKey::UnfreezeDone
                };
                let mut msg = fmt(t.get(key), &[&ok.to_string()]);
                if let Some(err) = results.iter().find_map(|r| r.as_ref().err()) {
                    msg.push_str(&fmt(
                        t.get(TranslationKey::FreezeErrors),
                        &[&(results.len() - ok).to_string(), err],
                    ));
                }
                done(msg)
            }
            DeleteKind::Unsubscribe => {
                let refs: Vec<&ModInfo> = targets.iter().collect();
                match crate::cleaner::unsubscribe_mods(&refs, &steam_paths) {
                    Ok(unsubscribed) => {
                        let n = unsubscribed.done.len();
                        DeleteDone {
                            message: fmt(t.get(TranslationKey::ModsUnsubscribed), &[&n.to_string()]),
                            steam_ok: true,
                            unsubscribed: unsubscribed.done.iter().map(u64::to_string).collect(),
                            not_yet: unsubscribed.left.iter().map(u64::to_string).collect(),
                        }
                    }
                    Err(e) => DeleteDone {
                        message: fmt(t.get(TranslationKey::ModsUnsubscribeFailed), &[&e]),
                        steam_ok: false,
                        ..Default::default()
                    },
                }
            }
            DeleteKind::Translations | DeleteKind::Mods | DeleteKind::Reinstall => {
                let refs: Vec<&ModInfo> = targets.iter().collect();
                let res = match pending.kind {
                    DeleteKind::Translations => delete_translation_mods(&refs, &steam_paths),
                    DeleteKind::Reinstall => crate::cleaner::trash_mods(&refs),
                    _ => delete_mods(&refs, &steam_paths),
                };
                let mut msg = tr!(
                    "Перемещено в Корзину: {} | Отписано в Steam: {}",
                    "Moved to Recycle Bin: {} | Unsubscribed in Steam: {}",
                    "已移至回收站：{} | 已在 Steam 取消订阅：{}",
                    res.deleted_count,
                    res.unsubscribed_count
                );
                if let Some(err) = res.errors.first() {
                    msg.push_str(&tr!(
                        " | Ошибок: {} ({})",
                        " | Errors: {} ({})",
                        " | 错误：{}（{}）",
                        res.errors.len(),
                        err
                    ));
                }
                DeleteDone {
                    message: msg,
                    steam_ok: res.errors.is_empty(),
                    ..Default::default()
                }
            }
            DeleteKind::Single => {
                let m = &targets[0];
                done(match unsubscribe_and_delete_single(m, &steam_paths) {
                    Ok(()) => tr!(
                        "Мод {} перемещён в Корзину",
                        "Mod {} moved to the Recycle Bin",
                        "模组 {} 已移至回收站",
                        m.name
                    ),
                    Err(e) => tr!(
                        "Мод {} не удалён: {}",
                        "Mod {} not deleted: {}",
                        "模组 {} 未删除：{}",
                        m.name,
                        e
                    ),
                })
            }
        }));
    }

    /// Rescan without replacing the current status message (e.g. "moved to Recycle Bin").
    fn rescan_mods_keep_status(&mut self) {
        self.rescan_keep_status = true;
        self.rescan_mods();
    }

    /// Read-only Steam API diagnostics (Settings): starts the API, counts subscriptions.
    pub fn check_steam_api(&mut self) {
        if self.steam_busy() {
            return;
        }
        let Some(dll) = self.steam_paths.steam_dll_path.clone() else {
            self.status_message = tr!(
                "{} не найден — проверьте папку игры",
                "{} not found — check the game folder",
                "找不到 {} — 请检查游戏文件夹",
                crate::platform::STEAM_API_LIB
            );
            return;
        };
        self.status_message = tr!(
            "Проверка Steam API...",
            "Checking the Steam API...",
            "正在检查 Steam API..."
        )
        .to_string();
        self.steam_rx = Some(self.spawn_task(move || match crate::steam::steam_api_check(&dll) {
            Ok(n) => tr!(
                "Steam API работает: подписок на моды RimWorld — {}",
                "Steam API works: RimWorld mod subscriptions — {}",
                "Steam API 正常：RimWorld 模组订阅 — {}",
                n
            ),
            Err(e) => tr!(
                "Steam API не работает: {}",
                "Steam API doesn't work: {}",
                "Steam API 不可用：{}",
                e
            ),
        }));
    }

    /// Subscribes via the Steam API in the background (the request needs ~1.5 s to reach Steam).
    pub fn subscribe_steam_mod(&mut self, item_id: &str) {
        if self.steam_busy() {
            return;
        }
        if self.steamcmd_active() {
            self.start_steamcmd_job(vec![item_id.to_string()]);
            return;
        }
        if self.steam_paths.steam_dll_path.is_some() {
            let id = item_id.to_string();
            self.status_message = tr!(
                "Отправка запроса на подписку #{}...",
                "Sending subscribe request #{}...",
                "正在发送订阅请求 #{}...",
                id
            );
            self.start_steam_client_download(vec![id], false);
        } else {
            crate::ui::components::open_external(crate::steam::workshop_url(item_id));
            self.status_message = tr!(
                "Открыта страница Steam Workshop #{}",
                "Opened Steam Workshop page #{}",
                "已打开 Steam 创意工坊页面 #{}",
                item_id
            );
        }
    }

    /// "Play": with an unsaved load order, asks first; then checks VRAM before launch (V2).
    pub fn launch_game(&mut self) {
        if self.has_unsaved_changes() {
            self.pending_question = Some(PendingQuestion::LaunchUnsaved);
        } else {
            self.check_vram_and_launch();
        }
    }

    /// Backs up the latest save before launching RimWorld, if enabled in settings (F12).
    pub fn backup_latest_save_if_enabled(&mut self) {
        if !self.backup_save_before_launch {
            return;
        }
        let Some(saves_dir) = self.saves_folder() else {
            return;
        };
        // In the background: a save can be 100+ MB. The game does not write saves while it loads.
        let keep = self.save_backups_to_keep;
        self.save_backup_rx = Some(self.spawn_task(move || {
            crate::saves::backup_latest_save(&saves_dir, keep)
                .map(|_| ())
                .map_err(|e| e.to_string())
        }));
    }

    fn poll_save_backup(&mut self) {
        let Some(res) = take_finished(&mut self.save_backup_rx) else {
            return;
        };
        if let Err(e) = res.unwrap_or_else(|TaskLost| Err(task_lost())) {
            self.status_message = fmt(self.i18n.get(TranslationKey::SaveBackupFailed), &[&e]);
        }
    }

    /// "Measure and play" holds for the launch it was pressed for: once nothing waits to start
    /// the game (the question was cancelled, the order not saved), it is forgotten.
    fn settle_measured_launch(&mut self) {
        let asked = matches!(
            self.pending_question,
            Some(PendingQuestion::LaunchUnsaved | PendingQuestion::VramWarning { .. })
        );
        if !asked && !self.optimizer.launch_after_vram_check {
            self.analyzer.measure_next_launch = false;
        }
    }

    fn launch_game_now(&mut self) {
        self.backup_latest_save_if_enabled();
        let measured = std::mem::take(&mut self.analyzer.measure_next_launch);
        if measured {
            // The game's Prefs.xml lives next to the ModsConfig.xml it reads.
            let config_dir = self.mods_config_path.as_deref().and_then(Path::parent);
            if let Some(Err(e)) = config_dir.map(crate::load_profile::start_measured_launch) {
                self.status_message = fmt(self.i18n.get(TranslationKey::LoadProfileStartFailed), &[&e]);
            }
        }
        // A download lets go of Steam for the game, and goes on after it.
        self.steam_queue.interrupt_for_game();
        let args = self.launch_args();
        match launch_rimworld(&self.steam_paths, &args) {
            Ok(_) => {
                self.game_launch_time = Some(
                    std::time::SystemTime::now()
                        .checked_sub(std::time::Duration::from_secs(2))
                        .unwrap_or_else(std::time::SystemTime::now),
                );
                self.game_launch_active_mods = if !self.saved_active_mods.is_empty() {
                    self.saved_active_mods.clone()
                } else {
                    self.active_mods.clone()
                };
                // The watch is what ends a measured launch, also during a broken-mod search.
                if self.bisect.session.is_none() || measured {
                    self.start_launch_game_watch();
                }
                self.status_message = tr!("RimWorld запущен", "RimWorld started", "RimWorld 已启动").to_string();
            }
            Err(e) => {
                if measured {
                    end_measured_launch();
                }
                self.status_message = tr!(
                    "Ошибка запуска игры: {}",
                    "Could not start the game: {}",
                    "无法启动游戏：{}",
                    e
                );
            }
        }
    }

    /// Downloads the RimSort community rules in the background (S14).
    pub fn update_community_rules(&mut self) {
        if self.rules_rx.is_some() {
            return;
        }
        self.status_message = tr!(
            "Загрузка базы правил RimSort с GitHub...",
            "Downloading RimSort rules from GitHub...",
            "正在从 GitHub 下载 RimSort 规则..."
        )
        .to_string();
        self.rules_rx = Some(self.spawn_task(crate::community_rules::download_rules));
    }

    /// Imports a communityRules.json (RimPy / RimSort) from disk (S14).
    pub fn import_community_rules(&mut self, file: &std::path::Path) {
        let res = crate::community_rules::import_rules_file(file);
        self.finish_rules_update(res);
    }

    fn finish_rules_update(&mut self, res: Result<usize, String>) {
        match res {
            Ok(imported) => {
                let code_order = std::mem::take(&mut self.community_db.code_order);
                self.community_db = crate::community_rules::load_effective_db();
                self.community_db.code_order = code_order;
                self.community_db_rules_count = self.community_db.rules.len();
                self.status_message = tr!(
                    "База правил обновлена: правил сообщества {}, всего с встроенными {}",
                    "Rules updated: {} community rules, {} including built-in ones",
                    "规则已更新：社区规则 {} 条，含内置规则共 {} 条",
                    imported,
                    self.community_db_rules_count
                );
            }
            Err(e) => {
                self.status_message = tr!(
                    "Не удалось обновить базу правил: {}",
                    "Could not update the rules: {}",
                    "无法更新规则：{}",
                    e
                )
            }
        }
    }
}

impl eframe::App for App {
    /// The window of the mod's card was moved: it opens there the next time.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if self.ui_prefs.card_window {
            let _ = self.ui_prefs.save();
        }
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        windows::before_frame(ctx);
    }

    /// One frame: the panels of the main window go into `root` (the whole window); windows
    /// and popups still open on the context.
    fn ui(&mut self, root: &mut egui::Ui, frame: &mut eframe::Frame) {
        crate::ui::app_icon::show_on_window(root.ctx(), frame, &self.ui_prefs);
        windows::begin_frame(root, frame);
        promo_screenshot(&root.ctx().clone());
        let ctx = root.ctx().clone();
        let ctx = &ctx;
        // Process loaded mod icons
        while let Ok((pkg_id, img)) = self.icon_rx.try_recv() {
            let handle = ctx.load_texture(&pkg_id, img, Default::default());
            self.mod_textures.insert(pkg_id, Some(handle));
        }

        let shown = self.current_tab;
        self.poll_background_tasks();
        self.poll_optimizer_tasks();
        self.poll_optimizer_run();
        self.poll_dropped();
        self.poll_machine_translation(ctx);
        self.poll_needs();
        self.accept_drops(ctx);
        if self.optimizer.scan_rx.is_some() || self.optimizer.rollback_rx.is_some() || self.optimizer.vram_rx.is_some()
        {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }

        // Navigation sidebar: logo, "Play", the tabs as icon + name, Settings at the bottom.
        // Icons only (names on hover) unless names are turned on in Settings → Tabs; a window
        // narrower than 1200 px gets icons only anyway.
        let compact = !self.ui_prefs.tabs.sidebar_labels || root.available_width() < 1200.0;
        let nav_frame = egui::Frame {
            inner_margin: egui::Margin::same(12),
            fill: THEME.bg_surface,
            ..Default::default()
        };
        let tabs = self.visible_tabs();
        let search_label = tr!("Поиск  (Ctrl+K)", "Search  (Ctrl+K)", "搜索 (Ctrl+K)");
        let nav_w = if compact {
            64.0
        } else {
            // The button that takes a tab out comes in place of its count.
            let ends = |tab: AppTab| [self.nav_count(tab).into(), NavEnd::Button];
            let items = tabs
                .iter()
                .flat_map(|&tab| ends(tab).map(|end| (self.tab_name(tab), end)));
            let others = [self.tab_name(AppTab::Settings), search_label];
            let items = items.chain(others.map(|name| (name, NavEnd::Nothing)));
            crate::ui::components::side_nav_width(root, items, 24.0, 212.0, 0.25)
        };
        egui::Panel::left("nav_sidebar")
            .resizable(false)
            .default_size(nav_w)
            .size_range(nav_w..=nav_w)
            .frame(nav_frame)
            .show(root, |ui| {
                let rows = 2.0 * crate::ui::components::SIDE_NAV_ITEM_HEIGHT + 2.0;
                let footer_height = rows + if compact { 0.0 } else { NAV_GAME_CARD_HEIGHT + 16.0 };
                ui.spacing_mut().item_spacing.y = 2.0;
                egui::Panel::bottom("nav_footer")
                    .exact_size(footer_height)
                    .resizable(false)
                    .show_separator_line(false)
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| self.render_nav_footer(ui, compact, search_label));
                egui::ScrollArea::vertical()
                    .id_salt("nav_items")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let t = self.i18n;
                        let title = "RimWorld Mod Manager";
                        let version = concat!("v", env!("CARGO_PKG_VERSION"));

                        // Logo (and the name with the version when there is room).
                        ui.horizontal(|ui| {
                            if compact {
                                ui.add_space((ui.available_width() - 36.0).max(0.0) / 2.0);
                            }
                            // The logo is the program's icon, in the colors chosen in Settings.
                            // The gear turns a fifth of a circle on each click on it.
                            use crate::ui::app_icon::{paint_logo, Icon, LOGO_GEAR};
                            let (logo_rect, logo) =
                                ui.allocate_exact_size(egui::vec2(36.0, 36.0), egui::Sense::click());
                            let gear_center = logo_rect.min + LOGO_GEAR * logo_rect.size();
                            if logo.clicked()
                                && logo
                                    .interact_pointer_pos()
                                    .is_some_and(|p| p.distance(gear_center) <= 9.0)
                            {
                                let now = ui.input(|i| i.time);
                                if self.gear_clicks.click(now) {
                                    self.open_all_seasons(ui.ctx());
                                }
                            }
                            let angle = ui.ctx().animate_value_with_time(
                                egui::Id::unique("logo_gear_turn"),
                                self.gear_clicks.angle(),
                                0.35,
                            );
                            paint_logo(ui, Icon::chosen(&self.ui_prefs), logo_rect, angle);
                            if compact {
                                logo.on_hover_text(format!("{title} {version}"));
                            } else {
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 0.0;
                                    ui.label(
                                        egui::RichText::new("RimWorld")
                                            .color(THEME.text_primary)
                                            .size(16.0)
                                            .strong(),
                                    );
                                    ui.label(
                                        egui::RichText::new(format!("Mod Manager {version}"))
                                            .color(THEME.text_muted)
                                            .size(11.0),
                                    );
                                });
                            }
                        });
                        ui.add_space(16.0);

                        // "Play": a full-width filled button.
                        let play_label = t.get(TranslationKey::AppPlayBtn);
                        let (rect, play) =
                            ui.allocate_exact_size(egui::vec2(ui.available_width(), 36.0), egui::Sense::click());
                        let fill = if play.hovered() {
                            THEME.accent_emerald.gamma_multiply(1.15)
                        } else {
                            THEME.accent_emerald
                        };
                        ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
                        if compact {
                            let icon_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(18.0, 18.0));
                            egui::Image::new(ICON_PLAY).tint(THEME.bg_dark).paint_at(ui, icon_rect);
                        } else {
                            let galley = ui.painter().layout_no_wrap(
                                play_label.to_string(),
                                egui::FontId::proportional(14.0),
                                THEME.bg_dark,
                            );
                            let total = 18.0 + 8.0 + galley.size().x;
                            let left = rect.center().x - total / 2.0;
                            let icon_rect = egui::Rect::from_min_size(
                                egui::pos2(left, rect.center().y - 9.0),
                                egui::vec2(18.0, 18.0),
                            );
                            egui::Image::new(ICON_PLAY).tint(THEME.bg_dark).paint_at(ui, icon_rect);
                            ui.painter().galley(
                                egui::pos2(left + 26.0, rect.center().y - galley.size().y / 2.0),
                                galley,
                                THEME.bg_dark,
                            );
                        }
                        let play = play.on_hover_cursor(egui::CursorIcon::PointingHand);
                        let play = if compact { play.on_hover_text(play_label) } else { play };
                        if play.clicked() {
                            self.launch_game();
                        }

                        // A new release and a running broken-mod search, as tags under "Play".
                        let update_text = self
                            .update_available
                            .as_ref()
                            .map(|l| tr!("Вышла {} →", "{} is out →", "{} 已发布 →", l.tag));
                        let bisect_text = (self.bisect.session.is_some() && !self.bisect.open).then(|| {
                            let step = self.bisect.session.as_ref().map_or(1, |s| s.stage.answers + 1);
                            fmt(t.get(TranslationKey::BisectHeaderTag), &[&step.to_string()])
                        });
                        if let Some(text) = update_text.as_deref() {
                            ui.add_space(8.0);
                            let hint = tr!(
                                "Что нового и обновление программы",
                                "What is new, and the update of the app",
                                "更新内容与程序更新"
                            );
                            let hint = if compact {
                                format!("{text}\n{hint}")
                            } else {
                                hint.to_string()
                            };
                            let shown = if compact { "↑" } else { text };
                            if crate::ui::components::side_nav_tag(ui, shown, THEME.accent_emerald)
                                .on_hover_text(hint)
                                .clicked()
                            {
                                self.open_program_update();
                            }
                        }
                        if let Some(text) = bisect_text.as_deref() {
                            ui.add_space(8.0);
                            let shown = if compact { "?" } else { text };
                            if crate::ui::components::side_nav_tag(ui, shown, THEME.accent_amber)
                                .on_hover_text(text)
                                .clicked()
                            {
                                self.open_bisect();
                            }
                        }
                        ui.add_space(8.0);

                        // The tabs; Settings goes to the bottom of the bar.
                        let name_of = move |tab: AppTab| App::tab_title(t, tab);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let groups: [(String, &[AppTab]); 2] = [
                            (
                                tr!("Библиотека", "Library", "库").to_string(),
                                &[AppTab::Mods, AppTab::Sets, AppTab::Saves, AppTab::Workshop],
                            ),
                            (
                                tr!("Инструменты", "Tools", "工具").to_string(),
                                &[AppTab::Translations, AppTab::Optimizer, AppTab::Analyzer],
                            ),
                        ];
                        for (title, members) in groups {
                            let shown: Vec<AppTab> = members.iter().copied().filter(|m| tabs.contains(m)).collect();
                            if shown.is_empty() {
                                continue;
                            }
                            crate::ui::components::side_nav_group(ui, &title, compact);
                            for tab in shown {
                                let icon = if tab == AppTab::Analyzer {
                                    ICON_ANALYZER
                                } else {
                                    tab_icon(tab)
                                };
                                let on = self.current_tab == tab;
                                let height = crate::ui::components::SIDE_NAV_ITEM_HEIGHT;
                                let size = egui::vec2(ui.available_width(), height);
                                let under_mouse =
                                    ui.rect_contains_pointer(egui::Rect::from_min_size(ui.cursor().min, size));
                                let button = !compact && (under_mouse || self.tab_in_window(tab));
                                let end = if button {
                                    NavEnd::Button
                                } else {
                                    self.nav_count(tab).into()
                                };
                                let item =
                                    crate::ui::components::side_nav_item(ui, icon, name_of(tab), on, compact, end);
                                crate::ui::guide::mark(ui, crate::ui::guide::Place::Tab(tab), item.rect);
                                if item.clicked() {
                                    self.current_tab = tab;
                                }
                                self.tab_window_button(ui, tab, &item, button);
                            }
                        }
                    });
            });

        // Status bar (28 px): last status on the left, game version on the right.
        let status_frame = egui::Frame {
            inner_margin: egui::Margin::symmetric(16, 6),
            fill: THEME.bg_surface,
            ..Default::default()
        };
        egui::Panel::bottom("bottom_status_bar")
            .frame(status_frame)
            .show(root, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(&self.status_message)
                            .color(THEME.text_secondary)
                            .size(12.0),
                    );
                    if self.steam_progress.is_some() || self.steam_queue.has_downloads() {
                        ui.add_space(8.0);
                        if crate::ui::components::small_button(
                            ui,
                            self.i18n.get(TranslationKey::SteamBtnStopWaiting),
                            crate::ui::components::ButtonStyle::Secondary,
                        )
                        .clicked()
                        {
                            self.stop_steam_wait();
                        }
                    }
                });
            });

        egui::CentralPanel::default().frame(page_frame()).show(root, |ui| {
            crate::ui::guide::mark(ui, crate::ui::guide::Place::Page, ui.max_rect().expand(8.0));
            self.render_tab(self.current_tab, ui);
        });
        self.render_tab_windows(ctx);
        // Snow (petals, fireflies, leaves) over the panels, under windows and menus.
        crate::ui::seasons::paint_backdrop(root);

        // The app-wide search (Ctrl+K or the side bar's magnifier) over everything else.
        crate::ui::view_search::render(self, &root.ctx().clone());

        self.go_to_tab_window(ctx, shown);
        self.track_active_changes();
        // The newest save tells what its mods are ("used by the last save") and since when they
        // were updated. Back from the game there may be a new one.
        let back = ctx.input(|i| i.events.contains(&egui::Event::WindowFocused(true)));
        if back || self.saves.loaded_at.is_none() {
            self.ensure_saves_loaded();
        }

        // Closing the window with an unsaved load order: ask first.
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close && self.has_unsaved_changes() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.pending_question = Some(PendingQuestion::CloseUnsaved);
        }

        // Before the questions its buttons ask.
        crate::ui::view_updated::render_updated_window(self, ctx);
        crate::ui::view_mods::render_color_names(self, ctx);
        crate::ui::mod_card::render_card_window(self, ctx);
        self.poll_program_update(ctx);
        crate::ui::view_program_update::render_program_update(self, ctx);
        self.poll_report();
        crate::ui::view_report::render_report(self, ctx);
        self.poll_collection_export();
        crate::ui::view_collection_export::render_collection_export(self, ctx);
        self.render_delete_confirmation(ctx);
        self.render_question(ctx);
        crate::ui::view_backups::render_history_window(self, ctx);
        self.render_modlist_dialog(ctx);
        self.render_pack_delete(ctx);
        crate::ui::view_sets::render_compare_window(self, ctx);
        self.render_save_dialog(ctx);
        crate::ui::view_bisect::render_bisect_window(self, ctx);
        crate::ui::view_name_search::render_name_search_window(self, ctx);
        crate::ui::view_changelog::render_changelog_window(self, ctx);
        crate::ui::view_steamcmd::render_steamcmd_window(self, ctx);
        crate::ui::guide::render(self, ctx);
        windows::end_frame(ctx, frame);
        self.save_settings_if_changed();

        if self.optimizer.is_running {
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
impl App {
    /// The side bar's places and the open tab, for the test of the tour.
    pub(crate) fn test_window(&mut self, root: &mut egui::Ui) {
        egui::Panel::left("test_nav").exact_size(64.0).show(root, |ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(40.0, 40.0), egui::Sense::hover());
            for tab in [AppTab::Workshop, AppTab::Settings] {
                crate::ui::guide::mark(ui, crate::ui::guide::Place::Tab(tab), rect);
            }
        });
        egui::CentralPanel::default().frame(page_frame()).show(root, |ui| {
            crate::ui::guide::mark(ui, crate::ui::guide::Place::Page, ui.max_rect().expand(8.0));
            self.render_tab(self.current_tab, ui);
        });
    }
}

const NAV_GAME_CARD_HEIGHT: f32 = 48.0;

/// Around a tab: the window background with 16 px at the sides.
fn page_frame() -> egui::Frame {
    egui::Frame {
        inner_margin: egui::Margin {
            left: 16,
            right: 16,
            top: 8,
            bottom: 12,
        },
        fill: THEME.bg_dark,
        ..Default::default()
    }
}

impl App {
    fn render_tab(&mut self, tab: AppTab, ui: &mut egui::Ui) {
        match tab {
            AppTab::Mods => crate::ui::view_mods::render_mods_view(self, ui),
            AppTab::Sets => crate::ui::view_sets::render_sets_view(self, ui),
            AppTab::Saves => crate::ui::view_saves::render_saves_view(self, ui),
            AppTab::Workshop => crate::ui::view_workshop::render_workshop_view(self, ui),
            AppTab::Translations => crate::ui::view_translations::render_translations_view(self, ui),
            AppTab::Optimizer => crate::ui::view_optimizer::render_optimizer_view(self, ui),
            AppTab::Analyzer => crate::ui::view_analyzer::render_analyzer_view(self, ui),
            AppTab::Settings => crate::ui::view_settings::render_settings_view(self, ui),
        }
    }

    fn render_nav_footer(&mut self, ui: &mut egui::Ui, compact: bool, search_label: &str) {
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            let settings = crate::ui::components::side_nav_item(
                ui,
                ICON_SETTINGS,
                Self::tab_title(self.i18n, AppTab::Settings),
                self.current_tab == AppTab::Settings,
                compact,
                None,
            );
            let place = crate::ui::guide::Place::Tab(AppTab::Settings);
            crate::ui::guide::mark(ui, place, settings.rect);
            if settings.clicked() {
                self.current_tab = AppTab::Settings;
            }
            // Search over the whole app (also Ctrl+K), right above Settings.
            if crate::ui::components::side_nav_item(ui, ICON_SEARCH, search_label, false, compact, None).clicked() {
                crate::ui::view_search::open(ui.ctx());
            }
            if !compact {
                ui.add_space(12.0);
                // "RimWorld 1.7" on top, the full build and the engine under it.
                let (version, ok) = match self.steam_paths.game_major_minor() {
                    Some(v) => (format!("RimWorld {v}"), true),
                    None => (
                        tr!("Игра не найдена", "Game not found", "未找到游戏").to_string(),
                        false,
                    ),
                };
                // Its own top-down box: a frame laid out bottom-up gets its margins wrong.
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), NAV_GAME_CARD_HEIGHT),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        egui::Frame::NONE
                            .fill(THEME.bg_dark)
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(egui::Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    let (dot, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                                    ui.painter().circle_filled(
                                        dot.center(),
                                        4.0,
                                        if ok { THEME.accent_emerald } else { THEME.accent_amber },
                                    );
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 0.0;
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(version).color(THEME.text_primary).size(12.0),
                                            )
                                            .truncate(),
                                        );
                                        if ok {
                                            let build = self.steam_paths.game_version.clone().unwrap_or_default();
                                            let line = format!("{build} · {}", self.steam_paths.engine.label());
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(line).color(THEME.text_muted).size(11.0),
                                                )
                                                .truncate(),
                                            );
                                        }
                                    });
                                });
                            });
                    },
                );
            }
        });
    }

    /// Modal window: lists the mods that will be unsubscribed and moved to the Recycle Bin.
    fn render_delete_confirmation(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_delete.as_ref() else {
            return;
        };
        let t = self.i18n;
        let idle = self.delete_rx.is_none();
        let mut confirm = false;
        let mut cancel = false;

        let (title, body, button) = match pending.kind {
            DeleteKind::Unsubscribe => (
                TranslationKey::ConfirmUnsubscribeTitle,
                TranslationKey::ConfirmUnsubscribeBody,
                TranslationKey::ConfirmUnsubscribeBtn,
            ),
            DeleteKind::Reinstall => (
                TranslationKey::ConfirmReinstallTitle,
                TranslationKey::ConfirmReinstallBody,
                TranslationKey::ConfirmReinstallBtn,
            ),
            DeleteKind::Freeze => (
                TranslationKey::ConfirmFreezeTitle,
                TranslationKey::ConfirmFreezeBody,
                TranslationKey::ConfirmFreezeBtn,
            ),
            DeleteKind::Unfreeze => (
                TranslationKey::ConfirmUnfreezeTitle,
                TranslationKey::ConfirmUnfreezeBody,
                TranslationKey::ConfirmUnfreezeBtn,
            ),
            _ => (
                TranslationKey::ConfirmDeleteTitle,
                TranslationKey::ConfirmDeleteBody,
                TranslationKey::ConfirmDeleteBtn,
            ),
        };
        let style = match pending.kind {
            DeleteKind::Freeze | DeleteKind::Unfreeze => ButtonStyle::Primary,
            _ => ButtonStyle::Danger,
        };
        let open = windows::dialog(ctx, "delete", t.get(title), 560.0, |ui, room| {
            ui.add(egui::Label::new(fmt(t.get(body), &[&pending.names.len().to_string()])).wrap());
            ui.add_space(8.0);
            windows::list_above(ui, room, 48.0, |ui| {
                for (name, id) in pending.names.iter().zip(&pending.ids) {
                    let name = egui::RichText::new(name).color(THEME.text_secondary).size(12.0);
                    ui.add(egui::Label::new(name).wrap()).on_hover_text(id);
                }
            });
            ui.add_space(12.0);
            ui.horizontal_wrapped(|ui| {
                confirm |= button_if(ui, idle, None, t.get(button), style).clicked();
                cancel |= secondary_button(ui, t.get(TranslationKey::BtnCancel)).clicked();
            });
        });

        if confirm {
            self.confirm_pending_delete();
        } else if cancel || !open {
            self.pending_delete = None;
        }
    }

    /// Modal window for `pending_question`: unsaved load order (Play / close) and DDS files
    /// that are not in the manager's log after a rollback.
    pub(crate) fn render_question(&mut self, ctx: &egui::Context) {
        let Some(question) = self.pending_question.clone() else {
            return;
        };
        let vram_waylith = self.steam_paths.engine == crate::game_install::GameEngine::Waylith;
        #[derive(PartialEq)]
        enum Answer {
            None,
            Primary,
            Secondary,
            Cancel,
        }
        let mut answer = Answer::None;

        let (title, body, primary, secondary): (&str, String, &str, &str) = match &question {
            PendingQuestion::LaunchUnsaved => (
                tr!("Порядок модов не сохранён", "Load order not saved", "加载顺序未保存"),
                tr!(
                    "Игра загрузит порядок из ModsConfig.xml, а ваши изменения ещё не сохранены.",
                    "The game loads the order from ModsConfig.xml, and your changes are not saved yet.", "游戏从 ModsConfig.xml 读取加载顺序，而你的修改还没有保存。"
                )
                .to_string(),
                tr!("Сохранить и играть", "Save and play", "保存并运行游戏"),
                tr!("Играть без сохранения", "Play without saving", "不保存直接运行"),
            ),
            PendingQuestion::CloseUnsaved => (
                tr!("Порядок модов не сохранён", "Load order not saved", "加载顺序未保存"),
                tr!(
                    "Если закрыть программу сейчас, изменения порядка модов пропадут.",
                    "If you close the app now, your load order changes are lost.", "如果现在关闭程序，加载顺序的修改将会丢失。"
                )
                .to_string(),
                tr!("Сохранить и выйти", "Save and exit", "保存并退出"),
                tr!("Выйти без сохранения", "Exit without saving", "不保存直接退出"),
            ),
            PendingQuestion::LegacyDds(paths) => (
                tr!("DDS не из журнала программы", "DDS files not in the manager's log", "不在程序记录中的 DDS 文件"),
                tr!(
                    "Откат удалил все DDS, которые создала эта программа. Найдено ещё {}: их сделала старая версия оптимизатора, RimPy или автор мода. У каждого рядом лежит PNG/JPG, поэтому моды будут работать и без них. Авторские DDS лучше оставить.",
                    "Rollback removed every DDS this manager created. {} more were found: made by an older optimizer version, RimPy or the mod author. Each has a PNG/JPG next to it, so mods work without them. Better keep the author's DDS.", "回滚已删除本程序创建的所有 DDS。另外还找到 {} 个：来自旧版优化器、RimPy 或模组作者。它们旁边都有 PNG/JPG，所以没有它们模组也能正常工作。作者自带的 DDS 最好保留。",
                    paths.len()
                ),
                tr!("Оставить", "Keep them", "保留"),
                tr!("Удалить их тоже", "Delete them too", "也一起删除"),
            ),
            PendingQuestion::RestoreVersion(id, version) => {
                let subscription = self
                    .find_mod(id)
                    .is_some_and(|m| m.origin == crate::models::ModOrigin::Workshop);
                let body = if subscription {
                    TranslationKey::VersionsRestoreBodyWorkshop
                } else {
                    TranslationKey::VersionsRestoreBodyLocal
                };
                let since = crate::ui::components::local_date_time(version.since);
                let mut body = fmt(self.i18n.get(body), &[&self.mod_display_name(id), &since]);
                if !crate::steamcmd::is_installed(&self.steamcmd_dir()) {
                    body.push_str(tr!(
                        " Сначала она скачает сам SteamCMD от Valve, около 45 МБ.",
                        " It downloads Valve's SteamCMD itself first, about 45 MB.",
                        "程序会先下载 Valve 的 SteamCMD，约 45 MB。"
                    ));
                }
                (
                    self.i18n.get(TranslationKey::VersionsRestoreTitle),
                    body,
                    self.i18n.get(TranslationKey::VersionsRestoreBtn),
                    self.i18n.get(TranslationKey::BtnCancel),
                )
            }
            PendingQuestion::RemovedFromSave { save, names } => (
                self.i18n.get(TranslationKey::SaveModsOffTitle),
                fmt(
                    self.i18n.get(TranslationKey::SaveModsOffBody),
                    &[save, &names.len().to_string()],
                ),
                self.i18n.get(TranslationKey::SaveModsOffUndo),
                self.i18n.get(TranslationKey::SaveModsOffKeep),
            ),
            PendingQuestion::TurnOff(ids) => (
                tr!("Отключить мод?", "Turn the mod off?", "关闭该模组？"),
                if ids.len() > 1 {
                    tr!(
                        "«{}» отключится вместе с модами, которым он нужен ({}). Файлы останутся на диске, включить всё обратно можно кнопкой «Отменить» или Ctrl+Z.",
                        "\"{}\" goes off together with the mods that need it ({}). The files stay on disk; Undo or Ctrl+Z turns everything back on.",
                        "「{}」将与依赖它的模组（{}）一起关闭。文件仍保留在磁盘上，可用撤销或 Ctrl+Z 恢复。",
                        self.mod_display_name(&ids[0]),
                        ids.len() - 1
                    )
                } else {
                    tr!(
                        "«{}» отключится, другим включённым модам он не нужен. Файлы останутся на диске.",
                        "\"{}\" goes off; no other active mod needs it. Its files stay on disk.",
                        "「{}」将被关闭，没有其他已启用的模组需要它。文件仍保留在磁盘上。",
                        self.mod_display_name(&ids[0])
                    )
                },
                tr!("Отключить", "Turn off", "关闭"),
                self.i18n.get(TranslationKey::BtnCancel),
            ),
            PendingQuestion::SmartColony(_) => (
                tr!("Заменить моды?", "Replace the mods?", "替换这些模组？"),
                tr!(
                    "Smart Colony QoL умеет то же, что эти моды. Программа выключит их и включит его. Файлы останутся на диске.",
                    "Smart Colony QoL does what these mods do. The app turns them off and turns it on. Their files stay on disk.",
                    "Smart Colony QoL 包含这些模组的功能。程序会关闭它们并启用它。文件仍保留在磁盘上。"
                )
                .to_string(),
                tr!("Заменить", "Replace", "替换"),
                self.i18n.get(TranslationKey::BtnCancel),
            ),
            PendingQuestion::RemoveTranslations(ids) => (
                tr!("Удалить переводы?", "Delete the translations?", "删除这些翻译？"),
                tr!(
                    "Машинные переводы модов ({}) отправятся в Корзину вместе с вашими правками в них. Сами моды останутся.",
                    "The machine translations of {} mods go to the Recycle Bin, with your changes in them. The mods themselves stay.",
                    "{} 个模组的机器翻译（包括您的修改）将移至回收站。模组本身会保留。",
                    ids.len()
                ),
                tr!("Удалить", "Delete", "删除"),
                self.i18n.get(TranslationKey::BtnCancel),
            ),
            PendingQuestion::InstallDropped(incoming) => {
                let known = incoming.iter().filter(|i| i.known).count();
                if known > 0 {
                    (
                        tr!("Моды уже установлены", "Mods already installed", "模组已安装"),
                        tr!(
                            "Из перетащенного уже установлено: {}. Старая папка из Mods уйдёт в Корзину. Подписка Steam останется, но игра возьмёт новую копию.",
                            "Installed already: {}. The old folder in Mods goes to the Recycle Bin. A Steam subscription stays, but the game takes the new copy.",
                            "已安装：{}。Mods 中的旧文件夹将移至回收站。Steam 订阅会保留，但游戏会使用新副本。",
                            known
                        ),
                        tr!("Заменить", "Replace", "替换"),
                        tr!("Только новые", "Only the new ones", "仅安装新的"),
                    )
                } else {
                    (
                        tr!("Установить моды?", "Install the mods?", "安装这些模组？"),
                        tr!("Найдено модов: {}", "Mods found: {}", "找到的模组：{}", incoming.len()),
                        tr!("Установить", "Install", "安装"),
                        self.i18n.get(TranslationKey::BtnCancel),
                    )
                }
            }
            PendingQuestion::DownloadNeeds { title, .. } => (
                tr!("Нужны ещё моды", "More mods are needed", "还需要其他模组"),
                tr!(
                    "Для «{}» нужны и эти моды, у вас их нет. Скачать всё вместе?",
                    "\"{}\" needs these mods too, and you don't have them. Download everything together?",
                    "「{}」还需要以下模组，而您尚未安装。要一起下载吗？",
                    title
                ),
                tr!("Скачать всё", "Download all", "全部下载"),
                tr!("Только этот мод", "Only this mod", "仅此模组"),
            ),
            PendingQuestion::Seasons => (
                tr!("Сезонное оформление", "Seasonal look", "季节装饰"),
                tr!(
                    "Показывать оформление по времени года? Зимой идёт снег, под Новый год висит гирлянда, весной летят лепестки, летом светлячки, осенью листья. Выключить можно в любой момент: Настройки → Внешний вид.",
                    "Show a look for the time of year? Snow in winter, a garland around New Year, petals in spring, fireflies in summer, leaves in autumn. You can turn it off any time: Settings → Appearance.",
                    "要按季节显示装饰吗？冬季下雪，新年挂彩灯，春季飘花瓣，夏季有萤火虫，秋季落叶。随时可以在 设置 → 外观 中关闭。"
                )
                .to_string(),
                tr!("Включить", "Turn on", "开启"),
                tr!("Не включать", "Keep it off", "不开启"),
            ),
            PendingQuestion::RestartAfterImport => (
                self.i18n.get(TranslationKey::SettingsBackupRestartTitle),
                self.i18n.get(TranslationKey::SettingsBackupRestartBody).to_string(),
                self.i18n.get(TranslationKey::SettingsBackupRestartNow),
                self.i18n.get(TranslationKey::SettingsBackupRestartLater),
            ),
            PendingQuestion::VramWarning {
                estimated_bytes,
                total_vram_bytes,
                measured,
                ..
            } => {
                let est_gb = (*estimated_bytes as f64) / 1_073_741_824.0;
                let tot_gb = (*total_vram_bytes as f64) / 1_073_741_824.0;
                let pct = ((*estimated_bytes as f64 / *total_vram_bytes as f64) * 100.0).round() as u64;
                // On 1.7 the optimizer is off (the game compresses textures itself).
                let (body, primary, secondary) = if vram_waylith {
                    (
                        TranslationKey::VramWarningBodyWaylith,
                        TranslationKey::VramBtnLaunchAnyway,
                        TranslationKey::BtnCancel,
                    )
                } else {
                    (
                        if *measured {
                            TranslationKey::VramWarningBodyMeasured
                        } else {
                            TranslationKey::VramWarningBody
                        },
                        TranslationKey::VramBtnOptimize,
                        TranslationKey::VramBtnLaunchAnyway,
                    )
                };
                (
                    self.i18n.get(TranslationKey::VramWarningTitle),
                    fmt(
                        self.i18n.get(body),
                        &[&format!("{:.1}", est_gb), &format!("{:.1}", tot_gb), &pct.to_string()],
                    ),
                    self.i18n.get(primary),
                    self.i18n.get(secondary),
                )
            }
        };

        let open = windows::dialog(ctx, "question", title, 560.0, |ui, room| {
            ui.add(egui::Label::new(&body).wrap());
            // What there is to say in detail, over the buttons.
            let small = |ui: &mut egui::Ui, text: &str| wrapped(ui, text, THEME.text_secondary);
            match &question {
                PendingQuestion::LegacyDds(paths) => {
                    ui.add_space(8.0);
                    windows::list_above(ui, room, 48.0, |ui| {
                        for p in paths {
                            small(ui, &p.display().to_string());
                        }
                    });
                }
                PendingQuestion::TurnOff(ids) if ids.len() > 1 => {
                    ui.add_space(8.0);
                    windows::list_above(ui, room, 48.0, |ui| {
                        for id in &ids[1..] {
                            small(ui, &self.mod_display_name(id));
                        }
                    });
                }
                PendingQuestion::RemoveTranslations(ids) | PendingQuestion::SmartColony(ids) => {
                    ui.add_space(8.0);
                    windows::list_above(ui, room, 48.0, |ui| {
                        for id in ids {
                            small(ui, &self.mod_display_name(id));
                        }
                    });
                }
                PendingQuestion::InstallDropped(incoming) => {
                    ui.add_space(8.0);
                    let any_known = incoming.iter().any(|i| i.known);
                    windows::list_above(ui, room, 48.0, |ui| {
                        for i in incoming.iter().filter(|i| i.known || !any_known) {
                            small(ui, &i.found.name);
                        }
                    });
                }
                PendingQuestion::DownloadNeeds { needs, .. } => {
                    ui.add_space(8.0);
                    windows::list_above(ui, room, 48.0, |ui| {
                        for need in needs {
                            small(ui, &need.title);
                        }
                    });
                }
                PendingQuestion::RemovedFromSave { names, .. } => {
                    ui.add_space(8.0);
                    windows::list_above(ui, room, 48.0, |ui| {
                        for name in names {
                            small(ui, name);
                        }
                        crate::ui::view_content::save_loss(ui, &self.content.loss);
                    });
                }
                PendingQuestion::VramWarning { heavy_mods, .. } if !heavy_mods.is_empty() => {
                    ui.add_space(8.0);
                    let title = self.i18n.get(TranslationKey::VramHeavyModsTitle);
                    wrapped(ui, title, THEME.accent_amber);
                    windows::list_above(ui, room, 48.0, |ui| {
                        for (name, bytes) in heavy_mods {
                            let mb = (*bytes as f64 / 1_048_576.0).round() as u64;
                            let size = fmt(self.i18n.get(TranslationKey::VramModMb), &[&mb.to_string()]);
                            small(ui, &format!("{name} {size}"));
                        }
                    });
                }
                _ => {}
            }
            ui.add_space(12.0);
            ui.horizontal_wrapped(|ui| {
                if primary_button(ui, primary).clicked() {
                    answer = Answer::Primary;
                }
                // Without a new one among the dropped mods there is nothing for it to do.
                let all_known = matches!(&question, PendingQuestion::InstallDropped(i) if i.iter().all(|i| i.known));
                if !all_known && secondary_button(ui, secondary).clicked() {
                    answer = Answer::Secondary;
                }
                let own_cancel = matches!(
                    question,
                    PendingQuestion::LegacyDds(_) | PendingQuestion::RestoreVersion(..) | PendingQuestion::Seasons
                ) || (vram_waylith && matches!(question, PendingQuestion::VramWarning { .. }))
                    || matches!(&question, PendingQuestion::InstallDropped(i) if !i.iter().any(|i| i.known))
                    || matches!(
                        question,
                        PendingQuestion::TurnOff(_)
                            | PendingQuestion::RemoveTranslations(_)
                            | PendingQuestion::SmartColony(_)
                    );
                if !own_cancel && secondary_button(ui, self.i18n.get(TranslationKey::BtnCancel)).clicked() {
                    answer = Answer::Cancel;
                }
            });
        });
        if !open && answer == Answer::None {
            answer = Answer::Cancel;
        }

        if answer == Answer::None {
            return;
        }
        self.pending_question = None;
        match (question, answer) {
            (PendingQuestion::LaunchUnsaved, Answer::Primary) => {
                if self.save_config() {
                    self.check_vram_and_launch();
                }
            }
            (PendingQuestion::LaunchUnsaved, Answer::Secondary) => self.check_vram_and_launch(),
            (PendingQuestion::CloseUnsaved, Answer::Primary) => {
                if self.save_config() {
                    self.allow_close = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            (PendingQuestion::CloseUnsaved, Answer::Secondary) => {
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            (PendingQuestion::LegacyDds(paths), Answer::Secondary) => self.delete_unlogged_dds(paths),
            (PendingQuestion::RestoreVersion(id, version), Answer::Primary) => self.restore_version(&id, version),
            (PendingQuestion::RemovedFromSave { .. }, Answer::Primary) => self.undo_active(),
            (PendingQuestion::RemovedFromSave { .. }, Answer::Secondary) => self.keep_off_until_saved = true,
            (PendingQuestion::TurnOff(ids), Answer::Primary) => self.turn_off_asked(&ids),
            (PendingQuestion::SmartColony(off), Answer::Primary) => self.smart_colony_asked(&off),
            (PendingQuestion::RemoveTranslations(ids), Answer::Primary) => self.remove_translations_asked(&ids),
            (PendingQuestion::InstallDropped(incoming), Answer::Primary) => self.install_dropped(incoming),
            (PendingQuestion::InstallDropped(mut incoming), Answer::Secondary) => {
                // The second button is "Cancel" when all of them are new.
                if incoming.iter().any(|i| i.known) {
                    incoming.retain(|i| !i.known);
                    self.install_dropped(incoming);
                }
            }
            (PendingQuestion::DownloadNeeds { id, needs, .. }, Answer::Primary) => {
                let needs = needs.into_iter().map(|need| need.id);
                self.download_workshop_items(needs.chain([id]).collect());
            }
            (PendingQuestion::DownloadNeeds { id, .. }, Answer::Secondary) => {
                self.download_workshop_items(vec![id]);
            }
            (PendingQuestion::RestartAfterImport, Answer::Primary) => self.restart(ctx),
            // Escape keeps the look as it is (on): the question isn't asked again either way.
            (PendingQuestion::Seasons, answer) => {
                use crate::ui::seasons::SeasonPref;
                match answer {
                    // "Turn on" is by the date (a season picked by an older version included).
                    Answer::Primary if !self.ui_prefs.seasons_unlocked || self.ui_prefs.season == SeasonPref::Off => {
                        self.ui_prefs.season = SeasonPref::Auto;
                    }
                    Answer::Secondary => self.ui_prefs.season = SeasonPref::Off,
                    _ => {}
                }
                self.ui_prefs.season_asked = true;
                crate::ui::seasons::set(self.ui_prefs.season_shown());
                if let Err(e) = self.ui_prefs.save() {
                    self.status_message = fmt(self.i18n.get(TranslationKey::SettingsTabsSaveError), &[&e.to_string()]);
                }
            }
            (PendingQuestion::VramWarning { .. }, Answer::Primary) if vram_waylith => self.launch_game_now(),
            (PendingQuestion::VramWarning { .. }, Answer::Primary) => {
                self.current_tab = AppTab::Optimizer;
            }
            (PendingQuestion::VramWarning { .. }, Answer::Secondary) if !vram_waylith => {
                self.launch_game_now();
            }
            _ => {}
        }
        self.settle_measured_launch();
    }
}

/// "+3 −1 · different order" relative to the current list, or "same as now".
pub(crate) fn history_diff_label(ui: &mut egui::Ui, diff: crate::mods_config::ListDiff) {
    if diff.is_same() {
        ui.label(
            egui::RichText::new(tr!("как сейчас", "same as now", "与当前相同"))
                .color(THEME.text_muted)
                .size(12.0),
        );
        return;
    }
    let mut parts = Vec::new();
    if diff.added > 0 {
        parts.push(format!("+{}", diff.added));
    }
    if diff.removed > 0 {
        parts.push(format!("−{}", diff.removed));
    }
    if diff.reordered {
        parts.push(tr!("другой порядок", "different order", "顺序不同").to_string());
    }
    ui.label(
        egui::RichText::new(parts.join(" · "))
            .color(THEME.accent_amber)
            .size(12.0),
    )
    .on_hover_text(tr!(
        "По сравнению с текущим списком: + моды, которые вернутся, − моды, которые уберутся",
        "Compared with the current list: + mods that come back, − mods that go away",
        "与当前列表对比：+ 将恢复的模组，− 将移除的模组"
    ));
}

/// A run good enough to be the "last working" one (F9): no crash, no graphics card or memory
/// failure, no broken Prepatcher / Harmony patch. Ordinary errors are allowed.
pub fn is_working_run(report: &LogReport) -> bool {
    !report.has_hard_crash
        && report.failure.is_none()
        && report.system_issue.is_none()
        && report
            .culprits
            .iter()
            .all(|c| c.severity < crate::analyzer::ErrorSeverity::PrepatcherHarmonyError)
}

/// Returns whether `log_path` belongs to a RimWorld run launched during this session.
pub fn is_verified_launch_log(
    game_launch_time: Option<std::time::SystemTime>,
    bisect_active: bool,
    has_custom_log: bool,
    log_path: &Path,
) -> bool {
    let Some(launched_at) = game_launch_time else {
        return false;
    };
    if bisect_active || has_custom_log {
        return false;
    }
    std::fs::metadata(log_path)
        .and_then(|m| m.modified())
        .is_ok_and(|mtime| mtime >= launched_at)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A receiver whose job panicked: nothing sent, the channel closed.
    fn lost<T>() -> Option<Receiver<T>> {
        Some(channel().1)
    }

    #[test]
    fn a_job_that_ended_leaves_no_receiver() {
        let mut none: Option<Receiver<u8>> = None;
        assert_eq!(take_finished(&mut none), None);
        let (tx, rx) = channel();
        let mut slot = Some(rx);
        assert_eq!(take_finished(&mut slot), None);
        assert!(slot.is_some(), "still running");
        tx.send(1).unwrap();
        assert_eq!(take_finished(&mut slot), Some(Ok(1)));
        assert!(slot.is_none());
        let mut slot: Option<Receiver<u8>> = lost();
        assert_eq!(take_finished(&mut slot), Some(Err(TaskLost)));
        assert!(slot.is_none());

        let (tx, rx) = channel();
        tx.send(1).unwrap();
        tx.send(2).unwrap();
        assert_eq!(drain(&rx), (vec![1, 2], false));
        drop(tx);
        assert_eq!(drain(&rx), (vec![], true));
    }

    #[test]
    fn an_update_check_shows_its_result_and_an_error_keeps_the_badge() {
        use crate::update_check::{current_version, LatestRelease};
        let mut app = App::build(None);
        let release = |tag: &str| LatestRelease {
            tag: tag.to_string(),
            url: "https://example.org".to_string(),
        };
        let answer = |app: &mut App, result: Result<LatestRelease, String>| {
            let (tx, rx) = channel();
            tx.send(result).unwrap();
            app.update_rx = Some(rx);
            app.poll_update_check();
            assert!(app.update_rx.is_none());
        };

        // The button works with the check at the start turned off too.
        app.check_updates = false;
        answer(&mut app, Ok(release("v999.0.0")));
        assert_eq!(app.update_available, Some(release("v999.0.0")));

        answer(&mut app, Err("no network".to_string()));
        assert_eq!(app.update_result, Some(Err("no network".to_string())));
        assert_eq!(app.update_available, Some(release("v999.0.0")), "known from before");

        answer(&mut app, Ok(release(current_version())));
        assert_eq!(app.update_available, None);
        assert!(matches!(app.update_result, Some(Ok(_))));

        app.update_rx = lost();
        app.poll_update_check();
        assert!(matches!(app.update_result, Some(Err(_))), "a broken check doesn't hang");
    }

    #[test]
    fn a_panicking_job_closes_its_channel_before_it_wakes_the_window() {
        let ctx = egui::Context::default();
        let (woken_tx, woken) = channel();
        let woken_tx = std::sync::Mutex::new(woken_tx);
        ctx.set_request_repaint_callback(move |_| {
            let _ = woken_tx.lock().unwrap().send(());
        });
        let mut app = App::build(None);
        app.repaint_ctx = Some(ctx);
        let rx = app.spawn_task(|| -> u8 { panic!("a job breaks down (expected in this test)") });
        woken
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("woken up");
        assert_eq!(rx.try_recv(), Err(TryRecvError::Disconnected));
    }

    #[test]
    fn broken_jobs_keep_nothing_busy() {
        let mut app = App::build(None);
        // A scan still running. The lost restore below asks for one: with no mods to read it could
        // end within this very poll and reset the sizes checked here.
        let (_scanning, scan) = channel();
        app.rescan_rx = Some(scan);
        app.workshop_stats_rx = lost();
        app.mod_sizes_rx = lost();
        app.ws_item_rx = lost();
        app.ws_item_checked = ["1".to_string(), "2".to_string()].into();
        app.ws_item_titles = [("2".to_string(), "Two".to_string())].into();
        app.mod_updates_rx = lost();
        app.steam_rx = lost();
        app.rules_rx = lost();
        app.analyzer.rx = lost();
        app.analyzer.silent = true;
        app.launch_watch_rx = lost();
        app.game_launch_time = Some(std::time::SystemTime::now());
        app.bisect.watch_rx = lost();
        app.cache_rx = lost();
        app.legacy_rx = lost();
        app.modpacks.collection_rx = lost();
        app.save_backup_rx = lost();
        app.update_rx = lost();
        app.saves.rx = lost();
        app.translations.search_rx = lost();
        app.translations.batch_rx = lost();
        app.analyzer.odd_textures_rx = lost();
        app.analyzer.last_good_rx = lost();
        app.analyzer.last_good_save_rx = lost();
        app.workshop.rx = lost();
        app.workshop.selected = Some("7".into());
        app.workshop.collection_rx = lost();
        app.workshop.preview_rx = lost();
        app.workshop.previews.insert("x".into(), PreviewSlot::Loading);
        app.changelog = Some(ChangelogWindow {
            workshop_id: "1".into(),
            title: String::new(),
            installed: None,
            notes: None,
            in_list: false,
        });
        app.changelog_rx = lost();
        app.name_search = Some(crate::name_search::NameSearch::new(String::new(), Vec::new()));
        app.name_search_rx = lost();
        app.poll_background_tasks();

        assert!(app.workshop_stats.is_some() && app.mod_sizes.is_some());
        assert!(app.workshop_stats_rx.is_none() && app.mod_sizes_rx.is_none());
        assert!(!app.workshop_item_gone("1"), "nobody answered about it");
        assert!(app.ws_item_rx.is_none() && app.mod_updates_rx.is_none() && !app.steam_busy());
        assert!(app.rules_rx.is_none() && app.cache_rx.is_none() && app.legacy_rx.is_none());
        assert!(app.analyzer.rx.is_none() && !app.analyzer.silent);
        assert!(app.launch_watch_rx.is_none() && app.game_launch_time.is_none());
        assert!(!app.bisect_watching_game() && app.modpacks.collection_rx.is_none());
        assert!(app.save_backup_rx.is_none() && app.update_rx.is_none() && !app.saves_loading());
        assert!(app.translations.search_rx.is_none() && !app.is_batch_searching());
        assert!(!app.odd_textures_counting() && app.analyzer.last_good_rx.is_none());
        assert!(app.analyzer.last_good_save_rx.is_none());
        assert!(!app.workshop_loading() && app.workshop.error.is_some());
        assert!(matches!(&app.workshop.collection, Some((id, Err(_))) if id == "7"));
        assert!(app.workshop.preview_rx.is_none() && app.workshop.preview_tx.is_none());
        assert!(matches!(app.workshop.previews["x"], PreviewSlot::Failed));
        assert!(app.changelog_rx.is_none() && app.changelog.unwrap().notes.unwrap().is_err());
        assert!(app.name_search_rx.is_none() && !app.name_search.unwrap().running);
    }

    /// 23.12.2026: the number was of mods with updates, on yellow whatever the accent, and was
    /// taken for the number of collections.
    #[test]
    fn the_workshop_tab_counts_the_downloaded_collections() {
        let mut app = App::build(None);
        let update = crate::mod_updates::ModUpdate {
            workshop_id: "7".into(),
            outdated: true,
            estimated: false,
            newer_supports_game: false,
            remote_time: 1,
        };
        app.mod_updates = Some(crate::mod_updates::UpdateReport {
            mods: [("a.mod".to_string(), update)].into(),
            ..Default::default()
        });
        app.workshop.downloaded.clear();
        assert_eq!(app.nav_count(AppTab::Workshop), None);
        app.workshop.downloaded = vec![Default::default(); 2];
        assert_eq!(app.nav_count(AppTab::Workshop), Some(2));
    }

    #[test]
    fn a_broken_rescan_is_over() {
        let mut app = App::build(None);
        app.rescan_rx = lost();
        app.rescan_keep_status = true;
        app.rescan_again = false;
        app.poll_background_tasks();
        assert!(!app.is_rescanning() && !app.rescan_keep_status);
    }

    #[test]
    fn a_broken_deletion_lets_the_queue_go() {
        let mut app = App::build(None);
        app.rescan_rx = None;
        app.steam_queue.hold(true);
        app.delete_rx = lost();
        app.deleting_pack = Some(pack_delete::Pack::Collection("1".into()));
        app.active_mods = vec!["a.mod".into()];
        app.delete_job = Some((
            DeleteKind::Unsubscribe,
            vec![("a.mod".into(), PathBuf::from("no_such_folder"), Some("1".into()))],
        ));
        app.poll_background_tasks();
        assert!(app.delete_rx.is_none() && app.delete_job.is_none() && app.deleting_pack.is_none());
        assert!(!app.steam_queue.held());
        assert_eq!(app.active_mods, ["a.mod"], "nobody knows whether Steam took it");
    }

    #[test]
    fn nothing_is_kept_about_mods_that_are_gone() {
        let mut app = App::build(None);
        app.rescan_rx = None;
        let workshop = |id: &str, item: &str| ModInfo {
            package_id: id.into(),
            steam_item_id: Some(item.into()),
            ..Default::default()
        };
        let update = |id: &str| crate::mod_updates::ModUpdate {
            workshop_id: id.into(),
            outdated: true,
            estimated: false,
            newer_supports_game: false,
            remote_time: 0,
        };
        app.all_mods = vec![workshop("A.Stays", "1")];
        app.active_mods = vec!["not.on.disk".into()];
        let before: HashSet<String> = ["1".to_string(), "2".to_string()].into();
        let stats = |id: &str| crate::mod_updates::RemoteItem {
            time_updated: 0,
            versions: Vec::new(),
            title: id.into(),
            subscriptions: 0,
            favorited: 0,
            file_size: 0,
        };
        app.workshop_stats = Some(["1", "2"].map(|id| (id.to_string(), stats(id))).into());
        app.mod_updates = Some(crate::mod_updates::UpdateReport {
            mods: [("a.gone".to_string(), update("2"))].into(),
            gone: [("a.gone".to_string(), "2".to_string())].into(),
            not_for_game: [("a.stays".to_string(), 1), ("a.gone".to_string(), 2)].into(),
            ..Default::default()
        });
        app.filter_updates = true;
        app.selected_mod_ids = ["A.Stays", "a.gone", "Not.On.Disk"].map(String::from).into();
        app.selected_mod_id = Some("a.gone".into());
        app.forget_gone_mods(&before);

        let stats = app.workshop_stats.as_ref().unwrap();
        assert!(stats.len() == 1 && stats.contains_key("1"));
        let report = app.mod_updates.as_ref().unwrap();
        assert!(report.mods.is_empty() && report.gone.is_empty() && !app.filter_updates);
        assert!(report.not_for_game.len() == 1 && report.not_for_game.contains_key("a.stays"));
        assert_eq!(
            app.selected_mod_ids,
            ["A.Stays", "Not.On.Disk"].map(String::from).into()
        );
        assert_eq!(app.selected_mod_id, None);

        // A new mod on disk: the numbers are asked for again when they are needed.
        app.inactive_sort = InactiveSort::Name;
        app.forget_gone_mods(&HashSet::new());
        assert!(app.workshop_stats.is_none() && app.workshop_stats_rx.is_none());
    }

    #[test]
    fn another_path_has_other_saves_and_no_undo() {
        let mut app = App::build(None);
        app.active_history.settle(&["a".to_string()]);
        app.active_history.observe(&["b".to_string()]);
        app.active_mods = vec!["b".into()];
        assert!(app.active_history.can_undo());
        app.saves.rx = Some(channel().1);
        app.saves.loaded_at = Some(std::time::Instant::now());
        app.saves.selected = Some("Colony".into());
        app.forget_saves_and_history();
        assert!(!app.active_history.can_undo());
        assert!(app.active_history.observe(&app.active_mods).is_none(), "no edit");
        assert!(!app.saves_loading() && app.saves.loaded_at.is_none() && app.saves.selected.is_none());
    }

    /// SteamCMD's mods have no subscription, but a Workshop ID: the name of their folder.
    #[test]
    fn a_folder_named_by_its_item_has_a_workshop_id() {
        let local = |dir: &str| ModInfo {
            dir_path: PathBuf::from(dir),
            ..Default::default()
        };
        assert_eq!(workshop_id_of(&local("Mods/818773962")).as_deref(), Some("818773962"));
        assert_eq!(workshop_id_of(&local("Mods/My Mod")), None);
        let mut app = App::build(None);
        app.rescan_rx = None;
        app.all_mods = vec![ModInfo {
            package_id: "a.mod".into(),
            ..local("Mods/818773962")
        }];
        app.active_mods = vec!["a.mod".into()];
        app.rebuild_mod_index();
        assert_eq!(app.modlist_entries()[0].steam_id.as_deref(), Some("818773962"));
    }

    #[test]
    fn a_modpack_from_a_collection_is_compared_by_real_ids() {
        let mut app = App::build(None);
        app.rescan_rx = None;
        app.all_mods = vec![ModInfo {
            package_id: "A.Mod".into(),
            name: "Mod A".into(),
            steam_item_id: Some("7".into()),
            ..Default::default()
        }];
        app.duplicate_mods.clear();
        app.rebuild_mod_index();
        let list = |name: &str, ids: &[&str], names: &[&str]| crate::modlists::ModList {
            name: name.into(),
            path: PathBuf::new(),
            game_version: None,
            ids: ids.iter().map(|s| s.to_string()).collect(),
            names: names.iter().map(|s| s.to_string()).collect(),
            modified: None,
            steam_ids: HashMap::new(),
        };
        let pack = list("Pack", &["ludeon.rimworld", "workshop.7"], &["Core", "Item 7"]);
        app.saved_active_mods = vec!["ludeon.rimworld".into(), "a.mod".into()];
        assert!(app.modlist_diff(&pack).is_same());
        // Not downloaded yet: it stays what it is. Named twice, it is still one mod.
        let more = list("More", &["workshop.8", "a.mod", "workshop.7"], &["Item 8"]);
        assert_eq!(app.modlist_diff(&more).added, 1);

        app.modpacks.lists = vec![pack, more];
        app.active_mods = app.saved_active_mods.clone();
        app.open_set_compare("Pack", CompareWith::Current);
        let compare = app.modpacks.compare.take().unwrap();
        assert!(compare.result.is_same());
        assert_eq!(compare.names["a.mod"], "Mod A");
        app.open_set_compare("Pack", CompareWith::Modpack("More".into()));
        let compare = app.modpacks.compare.take().unwrap();
        assert_eq!(compare.result.shared, 1);
        assert_eq!(compare.result.only_second, ["workshop.8"]);
        assert_eq!(compare.names["workshop.8"], "Item 8");
    }

    #[test]
    fn a_question_waits_for_the_deletion_that_runs() {
        let mut app = App::build(None);
        let (_tx, rx) = channel();
        app.delete_rx = Some(rx);
        app.pending_delete = Some(PendingDelete {
            kind: DeleteKind::Mods,
            ids: vec!["a.mod".into()],
            names: vec!["A".into()],
            copies: Vec::new(),
            pack: None,
        });
        app.confirm_pending_delete();
        assert!(app.pending_delete.is_some() && app.delete_rx.is_some());
    }

    #[test]
    fn a_cancelled_launch_is_not_measured_later() {
        let mut app = App::build(None);
        app.analyzer.measure_next_launch = true;
        app.pending_question = Some(PendingQuestion::LaunchUnsaved);
        app.settle_measured_launch();
        assert!(app.analyzer.measure_next_launch, "still being asked");
        // "Play" goes on to the video memory check, then to its warning.
        app.pending_question = None;
        app.optimizer.launch_after_vram_check = true;
        app.settle_measured_launch();
        assert!(app.analyzer.measure_next_launch);
        app.optimizer.launch_after_vram_check = false;
        app.pending_question = Some(PendingQuestion::VramWarning {
            estimated_bytes: 2,
            total_vram_bytes: 1,
            heavy_mods: Vec::new(),
            measured: false,
        });
        app.settle_measured_launch();
        assert!(app.analyzer.measure_next_launch);
        app.pending_question = None;
        app.settle_measured_launch();
        assert!(!app.analyzer.measure_next_launch);
    }

    #[test]
    fn the_end_of_a_job_is_reached_by_every_way_out() {
        let ends = std::cell::Cell::new(0);
        let job = |how: u8| {
            let _end = OnDrop(|| ends.set(ends.get() + 1));
            (how != 1).then_some(())?;
            assert!(how != 2, "a job breaks down (expected in this test)");
            Some(())
        };
        assert_eq!((job(0), job(1)), (Some(()), None));
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job(2))).is_err());
        assert_eq!(ends.get(), 3);
    }

    #[test]
    fn mods_the_last_save_needs() {
        let list = |ids: &[&str]| ids.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let before = list(&["Ludeon.RimWorld", "a.mod", "B.Mod", "c.mod"]);
        let now = list(&["ludeon.rimworld", "c.mod"]);
        let save = list(&["ludeon.rimworld", "b.mod", "c.mod", "z.mod"]);
        assert_eq!(
            turned_off_from_save(&before, &now, &save),
            ["B.Mod"],
            "a.mod isn't in the save"
        );
        assert!(
            turned_off_from_save(&now, &before, &save).is_empty(),
            "turning mods on is fine"
        );
        assert!(
            turned_off_from_save(&before, &[], &save)
                .iter()
                .all(|id| id != "Ludeon.RimWorld"),
            "Core is never in the warning"
        );
    }

    #[test]
    fn folder_size_and_date_for_sorting() {
        let dir = std::env::temp_dir().join(format!("rmm_folder_size_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Textures")).unwrap();
        std::fs::write(dir.join("About.xml"), [0u8; 100]).unwrap();
        std::fs::write(dir.join("Textures").join("a.dds"), [0u8; 400]).unwrap();
        assert_eq!(folder_size(&dir), 500, "files below the folder count too");
        assert!(folder_added(&dir).is_some_and(|t| t > 1_700_000_000));
        assert_eq!(folder_size(&dir.join("missing")), 0);
        assert_eq!(folder_added(&dir.join("missing")), None);
        let _ = std::fs::remove_dir_all(&dir);

        assert!(InactiveSort::Subscribers.needs_workshop() && InactiveSort::Updated.needs_workshop());
        assert!(!InactiveSort::Size.needs_workshop());
    }

    #[test]
    fn dlcs_a_mod_requires() {
        let m = ModInfo {
            dependencies: vec![
                " Ludeon.RimWorld.Biotech ".into(),
                "brrainz.harmony".into(),
                "ludeon.rimworld.royalty".into(),
                "ludeon.rimworld".into(),
            ],
            ..Default::default()
        };
        assert_eq!(
            required_dlcs(&m),
            ["ludeon.rimworld.royalty", "ludeon.rimworld.biotech"],
            "DLC order, Core is not a DLC"
        );
        assert_eq!(dlc_name("ludeon.rimworld.biotech"), "Biotech");
        assert!(required_dlcs(&ModInfo::default()).is_empty());
    }

    #[test]
    fn a_translation_leaves_with_its_mod_and_auto_fix_doesnt_bring_the_mod_back() {
        let preset = |id: &str, needs: &[&str]| ModInfo {
            package_id: id.into(),
            name: id.into(),
            dependencies: ids(needs),
            ..Default::default()
        };
        let mut qol = preset("My.Qol", &[]);
        qol.incompatible_with = ids(&["Pete.Arms"]);
        let mut ru = preset("arms.ru", &["Pete.Arms"]);
        ru.is_translation_mod = true;
        ru.translation_of = Some("Pete.Arms".into());
        let mut app = App {
            all_mods: vec![
                preset("ludeon.rimworld", &[]),
                qol,
                preset("Pete.Arms", &[]),
                ru,
                preset("addon", &["Pete.Arms"]),
            ],
            ..Default::default()
        };
        let clean = ids(&["ludeon.rimworld", "my.qol"]);
        let full = ids(&["ludeon.rimworld", "my.qol", "pete.arms", "arms.ru"]);

        app.rebuild_mod_index();
        // The button in the conflict row.
        app.active_mods = full.clone();
        app.validate_deps();
        assert_eq!(app.dependency_report.incompatible_count(), 1);
        app.deactivate_mod("Pete.Arms");
        assert_eq!(app.active_mods, clean);
        assert!(app.dependency_report.is_empty());
        assert!(app.status_message.contains("arms.ru"));

        // Turned on again, the mod brings the translation: only into the game's language.
        let dir = std::env::temp_dir().join(format!("rwmm_translations_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        app.mods_config_path = Some(dir.join("ModsConfig.xml"));
        app.all_mods[3].languages = ids(&["Russian"]);
        let speak = |lang: &str| {
            let text = format!("<PrefsData><langFolderName>{lang}</langFolderName></PrefsData>");
            std::fs::write(dir.join("Prefs.xml"), text).unwrap();
        };
        for (lang, expected) in [
            ("English", &full[..3]),
            ("German (Deutsch)", &full[..3]),
            ("Russian (Русский)", &full[..]),
        ] {
            speak(lang);
            app.active_mods = clean.clone();
            app.activate_mod("Pete.Arms");
            app.turn_on_translations_of(&ids(&["Pete.Arms"]));
            assert_eq!(app.active_mods, expected, "{lang}");
        }
        // Auto-fix does it for the mods that are on already, and so does the search.
        app.active_mods = ids(&["ludeon.rimworld", "pete.arms"]);
        app.auto_fix_dependencies();
        assert_eq!(app.active_mods, ids(&["ludeon.rimworld", "pete.arms", "arms.ru"]));
        app.active_mods = ids(&["ludeon.rimworld", "pete.arms"]);
        app.start_batch_translation_search();
        assert_eq!(app.active_mods, ids(&["ludeon.rimworld", "pete.arms", "arms.ru"]));
        app.mods_config_path = None;
        let _ = std::fs::remove_dir_all(&dir);

        // A list where the translation is already alone.
        app.active_mods = ids(&["ludeon.rimworld", "my.qol", "arms.ru"]);
        app.validate_deps();
        assert!(app.dependency_report.auto_fixable());
        app.auto_fix_dependencies();
        assert_eq!(app.active_mods, clean);
        assert!(app.dependency_report.is_empty());

        // Without the conflict auto-fix still turns on the mod a translation is for, and so
        // it does when another mod needs it.
        app.active_mods = ids(&["ludeon.rimworld", "arms.ru"]);
        app.validate_deps();
        app.auto_fix_dependencies();
        assert_eq!(app.active_mods, ids(&["ludeon.rimworld", "pete.arms", "arms.ru"]));
        app.active_mods = ids(&["ludeon.rimworld", "my.qol", "arms.ru", "addon"]);
        app.validate_deps();
        app.auto_fix_dependencies();
        assert_eq!(app.active_mods.len(), 5);
    }

    /// "Auto-fix" on the real mods and the saved list, in memory only (run by hand:
    /// `cargo test live_auto_fix -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn live_auto_fix() {
        let paths = detect_steam_paths();
        let scanned = scan_mods(
            paths.workshop_path.as_deref(),
            paths.local_mods_path.as_deref(),
            paths.game_data_path.as_deref(),
        );
        let (mut mods, _) = crate::scanner::dedupe_mods(scanned);
        crate::scanner::resolve_versioned_fields(&mut mods, paths.game_major_minor().as_deref());
        classify_and_link_translations(&mut mods);
        let config = get_default_mods_config_path().expect("ModsConfig.xml");
        let mut active = read_active_mods(&config).expect("a readable ModsConfig.xml");
        let db = crate::community_rules::load_effective_db();
        let show = |label: &str, active: &[String]| {
            let report = validate_dependencies(active, &mods);
            println!(
                "{label}: {} mods | missing {} disabled {} order {} incompatible {} | button shown: {}",
                active.len(),
                report.missing_count(),
                report.disabled_count(),
                report.order_count(),
                report.incompatible_count(),
                report.auto_fixable()
            );
            for p in report.problems.iter().take(12) {
                println!("  {p:?}");
            }
        };
        show("before", &active);
        for id in &active {
            let mut rest = active.clone();
            remove_mods(&mut rest, std::slice::from_ref(id));
            let left = crate::relations::translations_left_alone(&rest, std::slice::from_ref(id), &mods);
            if !left.is_empty() {
                println!("  {id} takes along: {}", left.join(", "));
            }
        }
        let russian = |m: &ModInfo| crate::app::mods::has_language_folder(m, "Russian (Русский)");
        let on = crate::relations::translations_to_turn_on(&active, &active, &mods, russian, |_| true);
        println!("  translations on disk to turn on: {on:#?}");
        let added = enable_dependencies_recursive(&mut active, &mods);
        let sorted = sort_load_order_with_db(&active, &mods, Some(&db));
        println!("enabled {added}");
        show("after one click", &sorted);
        let mut again = sorted.clone();
        enable_dependencies_recursive(&mut again, &mods);
        let again = sort_load_order_with_db(&again, &mods, Some(&db));
        println!("second click changes the order: {}", again != sorted);
    }

    #[test]
    fn a_collection_becomes_a_modpack_with_core_and_dlc_in_load_order() {
        let installed = |id: &str, name: &str| ModInfo {
            package_id: id.into(),
            name: name.into(),
            ..Default::default()
        };
        let all_mods = vec![
            installed("Ludeon.RimWorld.Royalty", "Royalty"),
            installed("brrainz.harmony", "Harmony"),
            installed("Ludeon.RimWorld", "Core"),
        ];
        let entry = |id: &str| crate::modlists::ModListEntry {
            id: id.into(),
            name: id.into(),
            steam_id: Some("1".into()),
        };
        // The second mod isn't downloaded yet.
        let pack = modpack_from_collection(vec![entry("author.mod"), entry("brrainz.harmony")], &all_mods, None);
        let ids: Vec<&str> = pack.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "brrainz.harmony",
                "ludeon.rimworld",
                "ludeon.rimworld.royalty",
                "author.mod"
            ]
        );
        assert_eq!((pack[1].name.as_str(), &pack[1].steam_id), ("Core", &None));

        // A list that already has Core keeps its one entry.
        let pack = modpack_from_collection(vec![entry("Ludeon.RimWorld"), entry("author.mod")], &all_mods, None);
        assert_eq!(
            pack.iter()
                .filter(|e| e.id.eq_ignore_ascii_case("ludeon.rimworld"))
                .count(),
            1
        );
    }

    #[test]
    fn lookup_by_index_understands_case_and_steam_suffix() {
        let mods = vec![
            ModInfo {
                package_id: "Brrainz.Harmony".into(),
                ..Default::default()
            },
            ModInfo {
                package_id: "UnlimitedHugs.HugsLib".into(),
                ..Default::default()
            },
        ];
        let index: std::collections::HashMap<String, usize> = mods
            .iter()
            .enumerate()
            .map(|(i, m)| (m.package_id.to_lowercase(), i))
            .collect();
        assert_eq!(
            lookup_mod(&index, &mods, "brrainz.harmony").map(|m| m.package_id.as_str()),
            Some("Brrainz.Harmony")
        );
        assert_eq!(
            lookup_mod(&index, &mods, "unlimitedhugs.hugslib_steam").map(|m| m.package_id.as_str()),
            Some("UnlimitedHugs.HugsLib")
        );
        assert!(lookup_mod(&index, &mods, "someone.missing").is_none());
    }

    fn with_deps(id: &str, deps: &[&str]) -> ModInfo {
        ModInfo {
            package_id: id.into(),
            name: id.into(),
            dependencies: deps.iter().map(|d| d.to_string()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn unsaved_order_survives_rescan() {
        let disk = vec!["brrainz.harmony".to_string(), "ludeon.rimworld".to_string()];
        assert_eq!(
            active_after_rescan(true, false, &disk),
            None,
            "unsaved changes are kept"
        );
        assert_eq!(
            active_after_rescan(false, false, &disk),
            Some(disk.clone()),
            "no changes: follow the file"
        );
        assert_eq!(
            active_after_rescan(true, true, &disk),
            Some(disk),
            "other config picked: file wins"
        );
    }

    #[test]
    fn add_active_id_ignores_case_and_stores_lowercase() {
        let mut active = vec!["ludeon.rimworld".to_string()];
        assert!(!add_active_id(&mut active, "Ludeon.RimWorld"));
        assert!(add_active_id(&mut active, "Author.CoolMod"));
        assert!(!add_active_id(&mut active, "author.coolmod"));
        assert_eq!(active, ["ludeon.rimworld", "author.coolmod"]);
    }

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn bulk_mod_actions_use_each_lists_search_and_the_shared_chips() {
        let (mut app, config) = app_in("bulk_mod_actions");
        let core = "ludeon.rimworld";
        let local = "test.local";
        let workshop = "test.workshop";
        let active_copy = "test.copy_steam";
        app.all_mods = vec![
            ModInfo {
                author: "Match".into(),
                origin: crate::models::ModOrigin::Local,
                ..with_deps(local, &[])
            },
            ModInfo {
                origin: crate::models::ModOrigin::Workshop,
                ..with_deps(workshop, &[])
            },
            with_deps("test.copy", &[]),
        ];
        app.rebuild_mod_index();
        app.active_mods = ids(&[core, active_copy]);

        app.available_search_query = " MATCH ".into();
        assert!(app.available_mods_filtered());
        assert!(!app.active_mods_filtered());
        app.activate_all_mods();
        assert_eq!(app.active_mods, ids(&[core, active_copy, local]));

        app.active_search_query = " local ".into();
        app.active_mods.push(workshop.into());
        app.deactivate_all_mods();
        assert_eq!(app.active_mods, ids(&[core, active_copy, workshop]));

        app.filter_workshop = true;
        app.active_mods.retain(|id| id != workshop);
        app.activate_all_mods();
        assert_eq!(app.active_mods, ids(&[core, active_copy]));
        app.available_search_query.clear();
        app.activate_all_mods();
        assert_eq!(app.active_mods, ids(&[core, active_copy, workshop]));

        app.active_search_query.clear();
        app.deactivate_all_mods();
        assert_eq!(app.active_mods, ids(&[core, active_copy]));
        app.filter_workshop = false;
        app.activate_all_mods();
        assert_eq!(app.active_mods, ids(&[core, active_copy, local, workshop]));
        app.deactivate_all_mods();
        assert_eq!(app.active_mods, ids(&[core]));
        let _ = std::fs::remove_dir_all(config.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn mods_the_last_save_needs_are_asked_about_until_kept_off() {
        let (mut app, config) = app_in("keep_off");
        app.reload_active_from_disk = false;
        std::fs::write(&config, config_text(&["ludeon.rimworld"])).unwrap();
        app.saves.list = vec![crate::saves::SaveInfo {
            name: "Colony".into(),
            path: config.with_file_name("Colony.rws"),
            ids: ids(&["ludeon.rimworld", "a.mod", "b.mod", "c.mod", "d.mod"]),
            ..Default::default()
        }];
        app.active_mods = app.saves.list[0].ids.clone();
        app.track_active_changes();
        let mut screen = crate::ui::test_screen::Screen::new(900.0, 700.0, 1.0);
        let mut turn_off = |app: &mut App, id: &str, answer: Option<TranslationKey>| {
            app.active_mods.retain(|m| m != id);
            app.track_active_changes();
            let asked = matches!(app.pending_question, Some(PendingQuestion::RemovedFromSave { .. }));
            if let Some(answer) = answer {
                let label = app.i18n.get(answer);
                screen.draw(|ui| app.render_question(ui.ctx()));
                screen.draw(|ui| app.render_question(ui.ctx()));
                let at = screen.text(label).center();
                screen.click(at, |ui| app.render_question(ui.ctx()));
                assert!(app.pending_question.is_none());
                app.track_active_changes();
            }
            asked
        };
        // Turned back on: a slip, so the next one is asked about too.
        assert!(turn_off(&mut app, "a.mod", Some(TranslationKey::SaveModsOffUndo)));
        assert!(app.active_mods.contains(&"a.mod".to_string()));
        assert!(turn_off(&mut app, "a.mod", Some(TranslationKey::SaveModsOffKeep)));
        assert!(!turn_off(&mut app, "b.mod", None), "already answered");
        assert!(app.save_config());
        assert!(turn_off(&mut app, "c.mod", Some(TranslationKey::SaveModsOffKeep)));
        assert!(!turn_off(&mut app, "d.mod", None));
        let _ = std::fs::remove_dir_all(config.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn move_one_mod_down_and_up() {
        let mut active = ids(&["a", "b", "c", "d"]);
        // "a" dropped between "c" and "d" (before index 3)
        move_mods(&mut active, &ids(&["a"]), 3);
        assert_eq!(active, ids(&["b", "c", "a", "d"]));
        // "d" dropped at the top
        move_mods(&mut active, &ids(&["D"]), 0);
        assert_eq!(active, ids(&["d", "b", "c", "a"]));
        // dropped onto its own place: nothing changes
        move_mods(&mut active, &ids(&["b"]), 1);
        assert_eq!(active, ids(&["d", "b", "c", "a"]));
        move_mods(&mut active, &ids(&["b"]), 2);
        assert_eq!(active, ids(&["d", "b", "c", "a"]));
    }

    #[test]
    fn move_group_keeps_its_order() {
        let mut active = ids(&["a", "b", "c", "d", "e"]);
        // "b" and "d" dropped at the end
        move_mods(&mut active, &ids(&["b", "d"]), 5);
        assert_eq!(active, ids(&["a", "c", "e", "b", "d"]));
        // and back to the top, past the end index
        move_mods(&mut active, &ids(&["b", "d"]), 0);
        assert_eq!(active, ids(&["b", "d", "a", "c", "e"]));
        move_mods(&mut active, &ids(&["a", "e"]), 99);
        assert_eq!(active, ids(&["b", "d", "c", "a", "e"]));
    }

    #[test]
    fn mods_from_the_available_list_are_inserted() {
        let mut active = ids(&["core", "x"]);
        move_mods(&mut active, &ids(&["Author.New", "author.new", "Other.Mod"]), 1);
        assert_eq!(active, ids(&["core", "author.new", "other.mod", "x"]));
    }

    #[test]
    fn removing_keeps_core() {
        let mut active = ids(&["ludeon.rimworld", "a", "b"]);
        assert_eq!(remove_mods(&mut active, &ids(&["Ludeon.RimWorld", "A"])), 1);
        assert_eq!(active, ids(&["ludeon.rimworld", "b"]));
    }

    #[test]
    fn dependencies_are_enabled_on_every_level() {
        // A needs B, B needs C, C needs D: enabling A's dependencies must bring all three.
        let mods = vec![
            with_deps("Test.A", &["Test.B"]),
            with_deps("Test.B", &["Test.C"]),
            with_deps("Test.C", &["Test.D"]),
            with_deps("Test.D", &[]),
            with_deps("Test.Unrelated", &[]),
        ];
        let mut active = vec!["test.a".to_string()];
        assert_eq!(enable_dependencies_recursive(&mut active, &mods), 3);
        for id in ["test.b", "test.c", "test.d"] {
            assert!(active.iter().any(|a| a == id), "{id} not enabled: {active:?}");
        }
        assert!(!active.iter().any(|a| a == "test.unrelated"));
        // Nothing left to enable: a second run adds nothing.
        assert_eq!(enable_dependencies_recursive(&mut active, &mods), 0);
    }

    #[test]
    fn verified_launch_log_rejects_unlaunched_or_stale_logs() {
        let dir = std::env::temp_dir().join(format!("rwmm_test_log_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let log_path = dir.join("Player.log");
        std::fs::write(&log_path, "Mono path[0] = ...\n").unwrap();
        let mtime = std::fs::metadata(&log_path).unwrap().modified().unwrap();

        // Not launched in this session -> never verified (e.g. startup auto-check).
        assert!(!is_verified_launch_log(None, false, false, &log_path));

        // Log file older than launch timestamp -> stale log from a previous run.
        let future_launch = mtime + std::time::Duration::from_secs(10);
        assert!(!is_verified_launch_log(Some(future_launch), false, false, &log_path));

        // Fresh log after launch -> verified, unless bisect or custom log is active.
        let past_launch = mtime - std::time::Duration::from_secs(2);
        assert!(is_verified_launch_log(Some(past_launch), false, false, &log_path));
        assert!(!is_verified_launch_log(Some(past_launch), true, false, &log_path));
        assert!(!is_verified_launch_log(Some(past_launch), false, true, &log_path));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An app that reads and writes only a temporary game data folder.
    fn app_in(name: &str) -> (App, PathBuf) {
        let dir = std::env::temp_dir().join(format!("rwmm_app_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let config = dir.join("Config").join("ModsConfig.xml");
        std::fs::create_dir_all(config.parent().unwrap()).unwrap();
        let mut app = App::build(None);
        app.rescan_rx = None;
        app.steam_paths = SteamPaths::default();
        app.mods_config_path = Some(config.clone());
        app.backup_save_before_launch = false;
        app.analyzer.initial_log_checked = true;
        app.inactive_sort = InactiveSort::Name;
        app.active_mods.clear();
        app.saved_active_mods.clear();
        (app, config)
    }

    fn scanned(mods: &[ModInfo]) -> RescanResult {
        RescanResult {
            mods: mods.to_vec(),
            duplicates: Vec::new(),
            optimizer_dds: 0,
        }
    }

    fn config_text(ids: &[&str]) -> String {
        let list: String = ids.iter().map(|id| format!("<li>{id}</li>")).collect();
        format!("<ModsConfigData><activeMods>{list}</activeMods></ModsConfigData>")
    }

    #[test]
    fn an_unreadable_config_keeps_the_list() {
        let (mut app, config) = app_in("unread");
        let full = config_text(&["ludeon.rimworld", "a.mod"]);
        let cut = &full[..full.len() - 20];
        std::fs::write(&config, &full).unwrap();
        app.apply_rescan(scanned(&[]));
        assert_eq!(app.active_mods, ["ludeon.rimworld", "a.mod"]);
        assert!(app.config_unread.is_none());

        // The game is just writing it: what was there stays, and nothing counts as an edit.
        for broken in [cut, ""] {
            std::fs::write(&config, broken).unwrap();
            app.apply_rescan(scanned(&[]));
            assert_eq!(app.active_mods, ["ludeon.rimworld", "a.mod"]);
            assert_eq!(app.saved_active_mods, ["ludeon.rimworld", "a.mod"]);
            assert!(!app.has_unsaved_changes() && app.config_unread.is_some());
            assert_eq!(app.status_message, read_active_mods(&config).unwrap_err());
        }

        // Read again a little later, a few times; a try that is not due yet does nothing.
        let due = |app: &mut App| {
            if let Some((at, _)) = &mut app.config_unread {
                *at = std::time::Instant::now();
            }
            app.poll_background_tasks();
        };
        app.poll_background_tasks();
        assert_eq!(app.config_unread.unwrap().1, CONFIG_READ_TRIES);
        due(&mut app);
        assert_eq!(app.config_unread.unwrap().1, CONFIG_READ_TRIES - 1);
        std::fs::write(&config, config_text(&["ludeon.rimworld", "b.mod"])).unwrap();
        due(&mut app);
        assert_eq!(app.active_mods, ["ludeon.rimworld", "b.mod"]);
        assert!(app.config_unread.is_none() && !app.has_unsaved_changes());

        // For good: the tries come to an end.
        std::fs::write(&config, cut).unwrap();
        app.apply_rescan(scanned(&[]));
        for _ in 0..10 {
            due(&mut app);
        }
        assert_eq!(app.config_unread.unwrap().1, 0);
        assert_eq!(app.active_mods, ["ludeon.rimworld", "b.mod"]);
        let _ = std::fs::remove_dir_all(config.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn edits_outlive_an_unreadable_config() {
        let (mut app, config) = app_in("unread_edits");
        std::fs::write(&config, config_text(&["ludeon.rimworld", "a.mod"])).unwrap();
        app.apply_rescan(scanned(&[]));
        app.active_mods.push("edit.mod".into());
        std::fs::write(&config, "").unwrap();
        app.apply_rescan(scanned(&[]));
        assert_eq!(app.active_mods, ["ludeon.rimworld", "a.mod", "edit.mod"]);
        assert!(app.has_unsaved_changes());
        let _ = std::fs::remove_dir_all(config.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn the_list_of_one_config_is_not_saved_into_another() {
        let (mut app, config) = app_in("unread_other");
        // Nothing read yet (the manager's start, or another file was picked).
        app.active_mods = vec!["ludeon.rimworld".into(), "of.the.other.file".into()];
        app.reload_active_from_disk = true;
        std::fs::write(&config, "").unwrap();
        app.apply_rescan(scanned(&[]));
        assert!(!app.save_config());
        assert_eq!(std::fs::read_to_string(&config).unwrap(), "");
        let text = config_text(&["ludeon.rimworld", "b.mod"]);
        std::fs::write(&config, &text).unwrap();
        assert!(!app.save_config(), "read first");
        assert_eq!(std::fs::read_to_string(&config).unwrap(), text);
        assert_eq!(app.active_mods, ["ludeon.rimworld", "b.mod"]);
        assert!(app.save_config());
        assert_eq!(read_active_mods(&config).unwrap(), ["ludeon.rimworld", "b.mod"]);

        // The first scan of a new file can fail before it ever tries to read the config.
        app.active_mods = ids(&["ludeon.rimworld", "of.the.other.file"]);
        app.reload_active_from_disk = true;
        assert!(app.config_unread.is_none());
        assert!(!app.save_config());
        assert_eq!(read_active_mods(&config).unwrap(), ["ludeon.rimworld", "b.mod"]);
        assert_eq!(app.active_mods, ["ludeon.rimworld", "of.the.other.file"]);

        // Core out of the list (whatever took it out): the file stays as it is.
        let saved = std::fs::read_to_string(&config).unwrap();
        app.apply_rescan(scanned(&[]));
        app.active_mods.clear();
        assert!(!app.save_config());
        assert_eq!(std::fs::read_to_string(&config).unwrap(), saved);
        let _ = std::fs::remove_dir_all(config.parent().unwrap().parent().unwrap());
    }

    /// A folder name in ModsConfig.xml stands for the mod in that folder, as in the game.
    #[test]
    fn a_folder_name_in_the_config_is_its_mod() {
        let (mut app, config) = app_in("folder_names");
        std::fs::write(
            &config,
            config_text(&["ludeon.rimworld", "2009463077", "Gone", "a.mod"]),
        )
        .unwrap();
        let installed = |id: &str, folder: &str| ModInfo {
            package_id: id.into(),
            name: id.into(),
            dir_path: PathBuf::from("mods").join(folder),
            ..Default::default()
        };
        // A mod whose folder has another mod's ID as its name keeps its own.
        let mods = [
            installed("brrainz.Harmony", "2009463077"),
            installed("a.mod", "a.mod.folder"),
            installed("b.mod", "a.mod"),
        ];
        app.apply_rescan(scanned(&mods));
        assert_eq!(app.active_mods, ["ludeon.rimworld", "brrainz.harmony", "Gone", "a.mod"]);
        assert!(!app.has_unsaved_changes(), "the game writes it so itself");
        let _ = std::fs::remove_dir_all(config.parent().unwrap().parent().unwrap());
    }

    /// The game was switched to another version: what is saved now is for that one.
    #[test]
    fn a_saved_list_is_for_the_installed_game() {
        let (mut app, config) = app_in("game_version");
        let text = config_text(&["ludeon.rimworld", "b.mod"])
            .replace("<activeMods>", "<version>1.6.4871 rev591</version><activeMods>");
        std::fs::write(&config, &text).unwrap();
        app.apply_rescan(scanned(&[]));
        app.steam_paths.game_version = Some("1.7.5031 rev1344".into());
        assert!(app.save_config());
        let saved = std::fs::read_to_string(&config).unwrap();
        assert!(saved.contains("<version>1.7.5031 rev1344</version>"), "{saved}");
        let _ = std::fs::remove_dir_all(config.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn a_rescan_forgets_the_mods_that_are_gone() {
        let (mut app, config) = app_in("gone");
        std::fs::write(&config, config_text(&["ludeon.rimworld"])).unwrap();
        let workshop = |id: &str, item: &str| ModInfo {
            package_id: id.into(),
            steam_item_id: Some(item.into()),
            ..Default::default()
        };
        let mods = [workshop("a.stays", "1"), workshop("a.gone", "2")];
        app.apply_rescan(scanned(&mods));
        app.selected_mod_id = Some("a.gone".into());
        app.selected_mod_ids = ["a.stays", "a.gone"].map(String::from).into();
        app.apply_rescan(scanned(&mods[..1]));
        assert_eq!(app.selected_mod_id, None);
        assert_eq!(app.selected_mod_ids, ["a.stays".to_string()].into());
        let _ = std::fs::remove_dir_all(config.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn another_config_or_workshop_folder_starts_anew() {
        for which in ["config", "workshop"] {
            let (mut app, config) = app_in(&format!("path_{which}"));
            // A scan that never ends: the one the new path asks for waits, and reads nothing.
            let (_tx, rx) = channel();
            app.rescan_rx = Some(rx);
            app.active_history.settle(&["a".to_string()]);
            app.active_history.observe(&["b".to_string()]);
            app.active_mods = vec!["b".into()];
            app.saves.selected = Some("Colony".into());
            app.saves.loaded_at = Some(std::time::Instant::now());
            app.reload_active_from_disk = false;
            if which == "config" {
                app.set_mods_config_path(config.clone());
            } else {
                app.set_workshop_path(config.parent().unwrap().to_path_buf());
            }
            assert!(!app.active_history.can_undo(), "{which}");
            assert!(app.saves.selected.is_none() && app.saves.loaded_at.is_none(), "{which}");
            assert_eq!(app.reload_active_from_disk, which == "config");
            assert!(app.rescan_again);
            let _ = std::fs::remove_dir_all(config.parent().unwrap().parent().unwrap());
        }
    }

    #[test]
    fn a_scan_from_the_old_paths_cannot_update_the_new_config_or_open_the_bisect() {
        let (mut app, config) = app_in("scan_path_change");
        let new_config = config.with_file_name("new.xml");
        let workshop = config.parent().unwrap().join("Workshop");
        let about = workshop.join("123456").join("About");
        std::fs::create_dir_all(&about).unwrap();
        std::fs::write(
            about.join("About.xml"),
            "<ModMetaData><name>New Mod</name><packageId>test.new</packageId></ModMetaData>",
        )
        .unwrap();
        let text = config_text(&["ludeon.rimworld", "123456"]);
        std::fs::write(&new_config, &text).unwrap();
        app.active_mods = ids(&["ludeon.rimworld", "test.old"]);
        app.bisect.open_after_scan = true;
        app.bisect.open = false;

        let (old_tx, old_rx) = channel();
        app.rescan_rx = Some(old_rx);
        app.set_workshop_path(workshop);
        app.set_mods_config_path(new_config.clone());
        assert!(!app.save_config());
        assert_eq!(std::fs::read_to_string(&new_config).unwrap(), text);

        let obsolete = ModInfo {
            dir_path: PathBuf::from("old-workshop").join("123456"),
            ..with_deps("test.obsolete", &[])
        };
        old_tx.send(scanned(&[obsolete])).unwrap();
        app.poll_rescan();
        assert_eq!(app.active_mods, ["ludeon.rimworld", "test.old"]);
        assert!(app.find_mod("test.obsolete").is_none());
        assert!(app.bisect.open_after_scan && !app.bisect.open);
        assert!(app.reload_active_from_disk);
        assert!(!app.save_config());
        assert_eq!(std::fs::read_to_string(&new_config).unwrap(), text);

        let fresh = app
            .rescan_rx
            .take()
            .expect("queued scan")
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        let (new_tx, new_rx) = channel();
        new_tx.send(fresh).unwrap();
        app.rescan_rx = Some(new_rx);
        app.poll_rescan();
        assert_eq!(app.active_mods, ["ludeon.rimworld", "test.new"]);
        assert!(app.find_mod("test.new").is_some());
        assert!(!app.bisect.open_after_scan && app.bisect.open);
        assert!(!app.is_rescanning());
        let _ = std::fs::remove_dir_all(config.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn the_mods_of_steamcmd_are_installed_items() {
        let mods = [
            ModInfo {
                steam_item_id: Some("7".into()),
                ..Default::default()
            },
            ModInfo {
                dir_path: PathBuf::from("Mods/818773962"),
                ..Default::default()
            },
            ModInfo {
                dir_path: PathBuf::from("Mods/Some mod"),
                ..Default::default()
            },
        ];
        assert_eq!(workshop_ids_of(&mods), ["7", "818773962"].map(String::from).into());
    }

    /// One test for both: the note about a measured launch is one file.
    #[test]
    fn a_measured_launch_ends_however_it_goes() {
        // Neither a launch nor a note ends while the game runs.
        if crate::game_install::game_pid().is_some() {
            return;
        }
        let (mut app, config) = app_in("measured");
        let prefs = config.with_file_name("Prefs.xml");
        let off = "<PrefsData><logVerbose>False</logVerbose></PrefsData>";
        std::fs::write(&prefs, off).unwrap();
        let verbose = || std::fs::read_to_string(&prefs).unwrap() != off;

        // The game can't be started at all (there is no game folder).
        app.analyzer.measure_next_launch = true;
        app.launch_game_now();
        assert!(app.launch_watch_rx.is_none());
        assert!(!verbose() && !crate::load_profile::measured_launch_pending());

        // Started, but it never shows up.
        app.analyzer.custom_log_path = Some(config.with_file_name("no.log"));
        crate::load_profile::start_measured_launch(config.parent().unwrap()).unwrap();
        assert!(verbose() && crate::load_profile::measured_launch_pending());
        let rx = app.spawn_game_log_watch();
        assert!(rx.recv_timeout(std::time::Duration::from_secs(120)).unwrap().is_none());
        assert!(!verbose() && !crate::load_profile::measured_launch_pending());
        let _ = std::fs::remove_dir_all(config.parent().unwrap().parent().unwrap());
    }
}
