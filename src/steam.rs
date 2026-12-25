pub mod helper;

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::game_install::{self, GameEngine};
use crate::i18n::tr;

pub const RIMWORLD_APP_ID: u32 = 294100;

#[derive(Debug, Clone, Default)]
pub struct SteamPaths {
    pub steam_path: Option<PathBuf>,
    pub workshop_path: Option<PathBuf>,
    pub local_mods_path: Option<PathBuf>,
    pub game_data_path: Option<PathBuf>,
    pub game_path: Option<PathBuf>,
    pub steam_dll_path: Option<PathBuf>,
    /// Unity (1.6 and older) or Waylith (1.7+).
    pub engine: GameEngine,
    /// Contents of Version.txt, e.g. "1.7.4985 rev1269".
    pub game_version: Option<String>,
    pub exe_path: Option<PathBuf>,
}

impl SteamPaths {
    /// Recomputes everything that depends on the game folder (Mods, Data, exe, Steam DLL, engine).
    pub fn set_game_dir(&mut self, game: PathBuf) {
        // On macOS the bundle may be picked instead of its folder, and Data, Mods and
        // Version.txt may be inside it: each is taken from the first place that has it.
        let game = crate::platform::game_dir_from_choice(game);
        let content = crate::platform::game_content_dirs(&game);
        let first_dir = |name: &str| content.iter().map(|d| d.join(name)).find(|p| p.is_dir());
        self.local_mods_path = first_dir("Mods");
        self.game_data_path = first_dir("Data");

        self.game_version = content.iter().find_map(|d| game_install::read_game_version(d));
        self.engine = match game_install::detect_engine(&game) {
            // No engine files at the top (macOS bundle): the version tells it.
            GameEngine::Unknown => game_install::engine_of_version(self.game_version.as_deref()),
            engine => engine,
        };
        self.exe_path =
            game_install::game_exe_path(&game, self.engine).or_else(|| crate::platform::bundled_game_executable(&game));
        self.steam_dll_path = game_install::game_steam_dll_path(&game).or_else(fallback_steam_dll);
        self.game_path = Some(game);
    }

    /// "1.7", "1.6", ... from Version.txt.
    pub fn game_major_minor(&self) -> Option<String> {
        self.game_version.as_deref().and_then(game_install::major_minor)
    }
}

/// The Steam API library (`steam_api64.dll` / `libsteam_api.so`) next to Steam itself or
/// next to this manager's executable.
fn fallback_steam_dll() -> Option<PathBuf> {
    let lib = crate::platform::STEAM_API_LIB;
    let mut candidates = Vec::new();
    if let Some(s_dir) = get_steam_install_dir() {
        candidates.push(s_dir.join(lib));
    }
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
    {
        candidates.push(exe_dir.join(lib));
    }
    candidates.into_iter().find(|p| p.is_file())
}

pub fn detect_steam_paths() -> SteamPaths {
    let mut paths = SteamPaths::default();

    let steam_dir = get_steam_install_dir();
    paths.steam_path.clone_from(&steam_dir);

    let mut libraries = Vec::new();
    if let Some(ref s_dir) = steam_dir {
        libraries.push(s_dir.clone());
        let vdf_path = s_dir.join("steamapps").join("libraryfolders.vdf");
        if vdf_path.exists() {
            if let Ok(content) = std::fs::read_to_string(&vdf_path) {
                for lib in parse_libraryfolders_vdf(&content) {
                    if !libraries.contains(&lib) {
                        libraries.push(lib);
                    }
                }
            }
        }
    }

    for lib in &libraries {
        let game = lib.join("steamapps").join("common").join("RimWorld");
        let acf = lib
            .join("steamapps")
            .join("workshop")
            .join(format!("appworkshop_{RIMWORLD_APP_ID}.acf"));

        if game.is_dir() || acf.is_file() {
            if paths.game_path.is_none() && game.is_dir() {
                paths.set_game_dir(game.clone());
            }

            let workshop = lib
                .join("steamapps")
                .join("workshop")
                .join("content")
                .join(RIMWORLD_APP_ID.to_string());
            if workshop.is_dir() && paths.workshop_path.is_none() {
                paths.workshop_path = Some(workshop);
            }
        }
    }

    if paths.steam_dll_path.is_none() {
        paths.steam_dll_path = fallback_steam_dll();
    }

    paths
}

fn get_steam_install_dir() -> Option<PathBuf> {
    crate::platform::steam_install_dir()
}

/// The libraries in `libraryfolders.vdf` that are there.
pub fn parse_libraryfolders_vdf(content: &str) -> Vec<PathBuf> {
    let mut libs = crate::platform::parse::vdf_library_paths(content);
    libs.retain(|lib| lib.is_dir());
    libs
}

/// One Steam API session (one helper process) at a time.
static STEAM_API_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// What a Steam API session is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Session {
    /// Requests the Steam client carries out on its own (subscribe, unsubscribe...): waits
    /// for the API however long, and gives Steam a moment to receive them before shutdown.
    Requests,
    /// A query that waits for its own answer: gives up when another session keeps the API
    /// (a download holds it for minutes).
    Query,
}

/// How long a query waits for another Steam API session to end.
const QUERY_LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

fn session_lock(session: Session) -> Result<std::sync::MutexGuard<'static, ()>, String> {
    session_lock_within(session, QUERY_LOCK_WAIT)
}

fn session_lock_within(
    session: Session,
    wait: std::time::Duration,
) -> Result<std::sync::MutexGuard<'static, ()>, String> {
    if session == Session::Requests {
        return Ok(STEAM_API_LOCK.lock().unwrap_or_else(|e| e.into_inner()));
    }
    let started = std::time::Instant::now();
    loop {
        match STEAM_API_LOCK.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(std::sync::TryLockError::Poisoned(e)) => return Ok(e.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) if started.elapsed() < wait => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(std::sync::TryLockError::WouldBlock) => {
                return Err(crate::i18n::text(crate::i18n::TranslationKey::WsSteamBusy).to_string());
            }
        }
    }
}

struct SteamShutdownGuard<'a> {
    lib: &'a libloading::Library,
}

impl Drop for SteamShutdownGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            if let Ok(shutdown) = self.lib.get::<unsafe extern "C" fn()>(b"SteamAPI_Shutdown") {
                shutdown();
            }
        }
    }
}

/// Steam API return code meaning "OK" for `SteamAPI_InitFlat` (ESteamAPIInitResult).
const STEAM_INIT_OK: i32 = 0;

/// How long to pump `SteamAPI_RunCallbacks` after sending requests, so they reach the
/// Steam client before `SteamAPI_Shutdown` (the calls are asynchronous).
const CALLBACK_PUMP: std::time::Duration = std::time::Duration::from_millis(1500);

type UgcFn = unsafe extern "C" fn(*mut std::ffi::c_void, u64) -> u64;

/// Only in the helper process (see `helper`): whatever process runs this counts as the
/// running game for Steam until it exits.
///
/// Starts the Steam API with the game's app id, gets the UGC (Workshop) interface,
/// runs `action`, lets Steam process the requests and shuts the API down.
///
/// Handles both DLL generations:
/// - new SDKs export `SteamAPI_InitFlat`, which returns an error code (0 = OK, not a bool);
/// - older ones (RimWorld 1.6 and 1.7 ship 6.91.21.57) export `SteamAPI_InitSafe` / `SteamAPI_Init`.
///
/// The UGC accessor is versioned (`SteamAPI_SteamUGC_v016` today); several versions are tried.
/// `action` gets the version it was found under, if it was under one.
unsafe fn with_steam_ugc<F, R>(dll_path: &Path, session: Session, action: F) -> Result<R, String>
where
    F: FnOnce(*mut std::ffi::c_void, &libloading::Library, Option<u32>) -> Result<R, String>,
{
    let lib = libloading::Library::new(dll_path).map_err(|e| e.to_string())?;

    unsafe {
        std::env::set_var("SteamAppId", RIMWORLD_APP_ID.to_string());
    }

    if let Ok(init_flat) = lib.get::<unsafe extern "C" fn(*mut u8) -> i32>(b"SteamAPI_InitFlat") {
        let mut err_buf = [0u8; 1024];
        let code = init_flat(err_buf.as_mut_ptr());
        if code != STEAM_INIT_OK {
            let len = err_buf.iter().position(|&b| b == 0).unwrap_or(err_buf.len());
            let msg = String::from_utf8_lossy(&err_buf[..len]).to_string();
            return Err(tr!(
                "Steam API не запустился (код {}): {}",
                "Steam API failed to start (code {}): {}",
                "Steam API 启动失败（代码 {}）：{}",
                code,
                msg
            ));
        }
    } else {
        let init: libloading::Symbol<unsafe extern "C" fn() -> bool> = lib
            .get(b"SteamAPI_InitSafe")
            .or_else(|_| lib.get(b"SteamAPI_Init"))
            .map_err(|e| e.to_string())?;
        if !init() {
            return Err(tr!(
                "Не удалось запустить Steam API (возможно, клиент Steam закрыт)",
                "Could not start the Steam API (is the Steam client running?)",
                "无法启动 Steam API（Steam 客户端是否在运行？）"
            )
            .to_string());
        }
    }

    let _guard = SteamShutdownGuard { lib: &lib };

    let found = newest_interface(|version| {
        let name = format!("SteamAPI_SteamUGC_v{version:03}\0");
        let f = lib
            .get::<unsafe extern "C" fn() -> *mut std::ffi::c_void>(name.as_bytes())
            .ok()?;
        Some(f()).filter(|p| !p.is_null())
    });
    let version = found.map(|(version, _)| version);
    let mut ugc_ptr = found.map_or(std::ptr::null_mut(), |(_, ugc)| ugc);
    if ugc_ptr.is_null() {
        if let Ok(f) = lib.get::<unsafe extern "C" fn() -> *mut std::ffi::c_void>(b"SteamAPI_SteamUGC") {
            ugc_ptr = f();
        }
    }
    if ugc_ptr.is_null() {
        return Err(tr!(
            "Интерфейс Steam Workshop (UGC) недоступен в этой версии {}",
            "The Steam Workshop (UGC) interface is not available in this {}",
            "此 {} 中没有 Steam 创意工坊 (UGC) 接口",
            crate::platform::STEAM_API_LIB
        ));
    }

    let result = action(ugc_ptr, &lib, version);

    // Requests are asynchronous: give Steam a moment to receive them before shutting down.
    if session == Session::Requests {
        if let Ok(run_callbacks) = lib.get::<unsafe extern "C" fn()>(b"SteamAPI_RunCallbacks") {
            let started = std::time::Instant::now();
            while started.elapsed() < CALLBACK_PUMP {
                run_callbacks();
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
    }

    result
}

/// The newest ISteamUGC that `get` has, and its version. One that gives nothing (the Steam
/// client is older than the library) leaves the turn to the one before it.
fn newest_interface<T>(mut get: impl FnMut(u32) -> Option<T>) -> Option<(u32, T)> {
    (12..=40).rev().find_map(|version| Some((version, get(version)?)))
}

/// The first ISteamUGC whose `GetNumSubscribedItems` asks whether to count the locally disabled.
const UGC_WITH_LOCALLY_DISABLED: u32 = 21;

/// Without a version in its name the interface may be of any: the argument is passed then too,
/// as a function that doesn't know it doesn't look at it.
fn counts_take_locally_disabled(version: Option<u32>) -> bool {
    version.is_none_or(|v| v >= UGC_WITH_LOCALLY_DISABLED)
}

fn parse_ids(item_ids: &[&str]) -> Vec<u64> {
    item_ids.iter().filter_map(|s| s.trim().parse().ok()).collect()
}

/// Requests sent at once. Steam takes about 100 of them and silently drops the rest for the
/// next 20 seconds or so (their calls fail only after that long; seen on 30.11.2026), so the
/// next batch goes out once Steam has answered this one, and what it dropped is sent again.
const REQUEST_BATCH: usize = 50;

/// How long to wait for Steam to answer one batch.
const BATCH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// Batches in a row that Steam may leave unanswered before the session gives up.
const FRUITLESS_BATCHES: u32 = 3;

/// `RemoteStorageSubscribePublishedFileResult_t` / `RemoteStorageUnsubscribePublishedFileResult_t`.
const SUBSCRIBE_RESULT_CALLBACK: i32 = 1313;
const UNSUBSCRIBE_RESULT_CALLBACK: i32 = 1315;

/// Steam's answer to one request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reply {
    Done,
    /// Asking again is no use (the item is deleted or hidden).
    Refused,
    /// No answer, or Steam is busy: ask again.
    Later,
}

/// `EResult` of a subscribe or unsubscribe request.
fn reply_of(result: i32) -> Reply {
    match result {
        // OK, DuplicateRequest.
        E_RESULT_OK | 29 => Reply::Done,
        // Fail, NoConnection, Busy, Timeout, ServiceUnavailable, NotLoggedOn, Pending,
        // LimitExceeded, Cancelled, RateLimitExceeded.
        2 | 3 | 10 | 16 | 20 | 21 | 22 | 25 | 52 | 84 => Reply::Later,
        _ => Reply::Refused,
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Sent {
    done: Vec<u64>,
    refused: Vec<u64>,
    /// Not answered: to be sent again in another session.
    left: Vec<u64>,
}

/// Sends the requests batch by batch; what Steam didn't answer goes to the end of the line.
/// `go_on` runs before each batch with the number of unanswered batches in a row.
fn send_in_batches(ids: &[u64], go_on: impl FnMut(u32) -> bool, ask: impl FnMut(&[u64]) -> Vec<Reply>) -> Sent {
    send_by(REQUEST_BATCH, ids, go_on, ask)
}

/// `send_in_batches` with batches of this size.
fn send_by(
    size: usize,
    ids: &[u64],
    mut go_on: impl FnMut(u32) -> bool,
    mut ask: impl FnMut(&[u64]) -> Vec<Reply>,
) -> Sent {
    let mut line: std::collections::VecDeque<u64> = ids.iter().copied().collect();
    let mut sent = Sent::default();
    let mut fruitless = 0;
    while !line.is_empty() && fruitless < FRUITLESS_BATCHES && go_on(fruitless) {
        let batch: Vec<u64> = line.drain(..line.len().min(size)).collect();
        fruitless += 1;
        for (id, reply) in batch.iter().zip(ask(&batch)) {
            match reply {
                Reply::Done => sent.done.push(*id),
                Reply::Refused => sent.refused.push(*id),
                Reply::Later => {
                    line.push_back(*id);
                    continue;
                }
            }
            fruitless = 0;
        }
    }
    sent.left = line.into();
    sent
}

/// A pause before the next batch, longer after unanswered ones; false once `stop` is set.
fn wait_before_batch(fruitless: u32, stop: Option<&AtomicBool>) -> bool {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(u64::from(fruitless) * 3);
    let stopped = || stop.is_some_and(|f| f.load(Ordering::Relaxed));
    while std::time::Instant::now() < until && !stopped() {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    !stopped()
}

/// The calls that send subscribe / unsubscribe requests and read Steam's answers.
struct RequestApi {
    ugc: Ptr,
    utils: Option<Ptr>,
    call: Request,
    is_completed: Option<unsafe extern "C" fn(Ptr, u64, *mut bool) -> bool>,
    call_result: Option<CallResultFn>,
    callback: i32,
}

/// A call with one item: alone, or together with the collection it goes into or out of.
#[derive(Clone, Copy)]
enum Request {
    Item(UgcFn),
    InCollection(unsafe extern "C" fn(Ptr, u64, u64) -> u64, u64),
}

impl RequestApi {
    unsafe fn load(ugc: Ptr, lib: &libloading::Library, name: &[u8], callback: i32) -> Result<Self, String> {
        Ok(Self {
            ugc,
            utils: steam_utils(lib),
            call: Request::Item(symbol(lib, name)?),
            is_completed: symbol(lib, b"SteamAPI_ISteamUtils_IsAPICallCompleted\0").ok(),
            call_result: symbol(lib, b"SteamAPI_ISteamUtils_GetAPICallResult\0").ok(),
            callback,
        })
    }

    /// Calls that change a `collection`.
    unsafe fn load_for(
        ugc: Ptr,
        lib: &libloading::Library,
        name: &[u8],
        callback: i32,
        collection: u64,
    ) -> Result<Self, String> {
        // Its answer has the same first field, which is all that is read.
        let mut api = Self::load(ugc, lib, name, callback)?;
        api.call = Request::InCollection(symbol(lib, name)?, collection);
        Ok(api)
    }

    /// Sends one request per item and waits for the answers.
    unsafe fn ask(&self, ids: &[u64]) -> Vec<Reply> {
        let send = |id: &u64| match self.call {
            Request::Item(call) => call(self.ugc, *id),
            Request::InCollection(call, collection) => call(self.ugc, collection, *id),
        };
        let calls: Vec<u64> = ids.iter().map(send).collect();
        let (Some(utils), Some(is_completed)) = (self.utils, self.is_completed) else {
            // No way to read the answers: give Steam time to take the batch.
            std::thread::sleep(CALLBACK_PUMP);
            return calls
                .iter()
                .map(|&c| {
                    if c == API_CALL_INVALID {
                        Reply::Later
                    } else {
                        Reply::Done
                    }
                })
                .collect();
        };
        let mut replies = vec![Reply::Later; ids.len()];
        let mut waiting: Vec<usize> = (0..ids.len()).filter(|&i| calls[i] != API_CALL_INVALID).collect();
        let started = std::time::Instant::now();
        while !waiting.is_empty() && started.elapsed() < BATCH_TIMEOUT {
            waiting.retain(|&i| {
                let mut failed = false;
                if !is_completed(utils, calls[i], &mut failed) {
                    return true;
                }
                if !failed {
                    replies[i] = self.read(utils, calls[i]);
                }
                false
            });
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        replies
    }

    unsafe fn read(&self, utils: Ptr, call: u64) -> Reply {
        // { EResult, PublishedFileId_t, and for a collection one more }: Steam packs its structs
        // at 8 on Windows, at 4 elsewhere. In u64s, for the alignment of the first.
        let mut answer = [0u64; 3];
        let ids = if matches!(self.call, Request::Item(_)) { 1 } else { 2 };
        let size = if cfg!(windows) { 8 } else { 4 } + ids * 8;
        let mut failed = false;
        let known = self.call_result.is_some_and(|read| {
            read(
                utils,
                call,
                answer.as_mut_ptr().cast(),
                size,
                self.callback,
                &mut failed,
            ) && !failed
        });
        reply_from(known, &answer)
    }
}

/// An answer that could not be read is no answer: taken for "done", an item Steam refused
/// would count as subscribed to (or an unsubscribe that failed as done).
fn reply_from(known: bool, answer: &[u64]) -> Reply {
    if !known {
        return Reply::Later;
    }
    // The EResult is the first four bytes.
    let [a, b, c, d, ..] = answer[0].to_ne_bytes();
    reply_of(i32::from_ne_bytes([a, b, c, d]))
}

/// Helper process: unsubscribes from the items, batch by batch. `on_batch` is called after
/// each; `done` gets the items unsubscribed and the ones Steam didn't answer about, and the
/// Steam API is shut down only after it.
fn unsubscribe_here(
    dll_path: &Path,
    ids: &[u64],
    mut on_batch: impl FnMut(),
    done: impl FnOnce(Vec<u64>, Vec<u64>),
) -> Result<(), String> {
    unsafe {
        with_steam_ugc(dll_path, Session::Requests, |ugc, lib, _| {
            let name = b"SteamAPI_ISteamUGC_UnsubscribeItem\0";
            let api = RequestApi::load(ugc, lib, name, UNSUBSCRIBE_RESULT_CALLBACK)?;
            let sent = send_in_batches(
                ids,
                |fruitless| wait_before_batch(fruitless, None),
                |batch| {
                    let replies = api.ask(batch);
                    on_batch();
                    replies
                },
            );
            // A refused unsubscribe is of an item that no longer exists: nothing left to undo.
            let unsubscribed = [sent.done, sent.refused].concat();
            if unsubscribed.is_empty() && !sent.left.is_empty() {
                return Err(no_answer());
            }
            done(unsubscribed, sent.left);
            Ok(())
        })
    }
}

/// The Steam API kept open by a helper process after an unsubscribe. While it is, Steam
/// doesn't touch the mods' files; once dropped, it removes them.
pub struct SteamHold {
    _helper: helper::Helper,
    _session: std::sync::MutexGuard<'static, ()>,
}

/// What became of an unsubscribe.
#[derive(Default)]
pub struct Unsubscribed {
    pub done: Vec<u64>,
    /// Steam didn't answer about these: still subscribed.
    pub left: Vec<u64>,
    /// To be dropped when Steam may remove the files.
    pub hold: Option<SteamHold>,
}

/// Unsubscribes from Workshop items in one Steam API session.
pub fn unsubscribe_workshop_items(dll_path: &Path, item_ids: &[&str]) -> Result<Unsubscribed, String> {
    let ids = parse_ids(item_ids);
    if ids.is_empty() {
        return Ok(Unsubscribed::default());
    }
    let session = session_lock(Session::Requests)?;
    let mut helper = helper::Helper::start(dll_path, helper::Job::Unsubscribe { ids })?;
    match helper.result(None, |_| {})? {
        helper::Answer::Unsubscribed { done, left } => Ok(Unsubscribed {
            done,
            left,
            hold: Some(SteamHold {
                _helper: helper,
                _session: session,
            }),
        }),
        _ => Err(no_answer()),
    }
}

/// Read-only check that the Steam API works: starts it and asks how many Workshop items
/// the user is subscribed to for RimWorld. Changes nothing.
pub fn steam_api_check(dll_path: &Path) -> Result<u32, String> {
    let _session = session_lock(Session::Requests)?;
    match helper::run(dll_path, helper::Job::Check)? {
        helper::Answer::Count(n) => Ok(n),
        _ => Err(no_answer()),
    }
}

fn steam_api_check_here(dll_path: &Path) -> Result<u32, String> {
    unsafe {
        with_steam_ugc(dll_path, Session::Query, |ugc, lib, version| {
            let name = b"SteamAPI_ISteamUGC_GetNumSubscribedItems\0";
            if counts_take_locally_disabled(version) {
                let count: unsafe extern "C" fn(Ptr, bool) -> u32 = symbol(lib, name)?;
                Ok(count(ugc, false))
            } else {
                let count: unsafe extern "C" fn(Ptr) -> u32 = symbol(lib, name)?;
                Ok(count(ugc))
            }
        })
    }
}

/// Steam `EItemState` flags returned by `SteamAPI_ISteamUGC_GetItemState`.
const ITEM_STATE_SUBSCRIBED: u32 = 1;
const ITEM_STATE_INSTALLED: u32 = 4;
const ITEM_STATE_NEEDS_UPDATE: u32 = 8;
const ITEM_STATE_DOWNLOADING: u32 = 16;
const ITEM_STATE_DOWNLOAD_PENDING: u32 = 32;

/// Live download progress reported by the Steam client (`GetItemState` + `GetItemDownloadInfo`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteamDownloadProgress {
    pub installed: usize,
    pub total: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub active: bool,
}

impl SteamDownloadProgress {
    /// 0..=100 percentage if byte counts are known, else by item count.
    pub fn percent(&self) -> u32 {
        if let Some(p) = self.bytes_done.saturating_mul(100).checked_div(self.bytes_total) {
            p.min(100) as u32
        } else if let Some(p) = (self.installed * 100).checked_div(self.total) {
            p.min(100) as u32
        } else {
            0
        }
    }
}

/// An item to subscribe to and download.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadItem {
    pub id: u64,
    /// Steam took the subscription in an earlier session: if it's gone by now, the user has
    /// unsubscribed, and the item isn't subscribed to again.
    pub accepted: bool,
    /// A reinstall: the files were just removed, Steam is asked to download them again.
    pub force: bool,
    /// Which of the user's requests it belongs to.
    #[serde(default)]
    pub round: u64,
}

/// What became of a download session.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadOutcome {
    /// Subscribed to now (the installed ones too).
    pub accepted: Vec<u64>,
    pub installed: Vec<u64>,
    /// Steam doesn't give these: deleted or hidden.
    pub refused: Vec<u64>,
    /// The user has unsubscribed from these meanwhile.
    pub dropped: Vec<u64>,
}

/// Subscribes to the items and follows the Steam client downloading them, calling
/// `on_progress` with updates. Items that stop moving are asked for again. `stop` ends the
/// session early, which lets go of Steam (it still downloads what it has taken).
pub fn download_workshop_items(
    dll_path: &Path,
    items: Vec<DownloadItem>,
    stop: &AtomicBool,
    on_progress: impl FnMut(SteamDownloadProgress),
) -> Result<DownloadOutcome, String> {
    if items.is_empty() {
        return Ok(DownloadOutcome::default());
    }
    let _session = session_lock(Session::Requests)?;
    let mut helper = helper::Helper::start(dll_path, helper::Job::Subscribe { items })?;
    match helper.result(Some(stop), on_progress)? {
        helper::Answer::Subscribed(outcome) => Ok(outcome),
        _ => Err(no_answer()),
    }
}

/// How long a download may stand still before Steam is asked for it again: while Steam says
/// it is busy with it, and while it says nothing is going on.
const STALL_ACTIVE: std::time::Duration = std::time::Duration::from_secs(60);
const STALL_IDLE: std::time::Duration = std::time::Duration::from_secs(10);
/// How many times in a row it is asked before the session ends.
const STALL_POKES: u32 = 3;

fn subscribe_here(
    dll_path: &Path,
    items: &[DownloadItem],
    stop: &AtomicBool,
    mut on_progress: impl FnMut(SteamDownloadProgress),
) -> Result<DownloadOutcome, String> {
    type GetStateFn = unsafe extern "C" fn(Ptr, u64) -> u32;
    type GetDlInfoFn = unsafe extern "C" fn(Ptr, u64, *mut u64, *mut u64) -> bool;
    type DownloadFn = unsafe extern "C" fn(Ptr, u64, bool) -> bool;
    const BUSY: u32 = ITEM_STATE_DOWNLOADING | ITEM_STATE_DOWNLOAD_PENDING | ITEM_STATE_NEEDS_UPDATE;
    unsafe {
        with_steam_ugc(dll_path, Session::Requests, |ugc, lib, _| {
            let name = b"SteamAPI_ISteamUGC_SubscribeItem\0";
            let api = RequestApi::load(ugc, lib, name, SUBSCRIBE_RESULT_CALLBACK)?;
            let get_state: GetStateFn = symbol(lib, b"SteamAPI_ISteamUGC_GetItemState\0")?;
            let get_dl_info = symbol::<GetDlInfoFn>(lib, b"SteamAPI_ISteamUGC_GetItemDownloadInfo\0").ok();
            let download = symbol::<DownloadFn>(lib, b"SteamAPI_ISteamUGC_DownloadItem\0").ok();
            let run_callbacks = symbol::<unsafe extern "C" fn()>(lib, b"SteamAPI_RunCallbacks\0").ok();
            let ask_again = |id: u64| {
                if let Some(download) = download {
                    download(ugc, id, true);
                }
            };

            // Steam reads the subscription list again when a game starts.
            std::thread::sleep(std::time::Duration::from_millis(500));
            let mut out = DownloadOutcome::default();
            let mut to_send = Vec::new();
            for item in items {
                if get_state(ugc, item.id) & ITEM_STATE_SUBSCRIBED != 0 {
                    out.accepted.push(item.id);
                } else if item.accepted {
                    out.dropped.push(item.id);
                } else {
                    to_send.push(item.id);
                }
            }
            let mut total = items.len() - out.dropped.len();

            // What Steam already knows and has not got: it may have stopped on it.
            for item in items.iter().filter(|i| out.accepted.contains(&i.id)) {
                let state = get_state(ugc, item.id);
                if item.force || state & (ITEM_STATE_INSTALLED | BUSY) == 0 {
                    ask_again(item.id);
                }
            }
            let sent = send_in_batches(
                &to_send,
                |fruitless| wait_before_batch(fruitless, Some(stop)),
                |batch| {
                    let replies = api.ask(batch);
                    on_progress(SteamDownloadProgress {
                        installed: 0,
                        total,
                        bytes_done: 0,
                        bytes_total: 0,
                        active: true,
                    });
                    replies
                },
            );
            out.accepted.extend(&sent.done);
            out.refused = sent.refused;
            total -= out.refused.len();
            for item in items.iter().filter(|i| i.force && sent.done.contains(&i.id)) {
                ask_again(item.id);
            }

            // Right after the files were removed Steam may still call them installed.
            let trust_installed_after = if items.iter().any(|i| i.force) {
                std::time::Duration::from_secs(3)
            } else {
                std::time::Duration::ZERO
            };
            let started = std::time::Instant::now();
            let mut seen = (0usize, 0u64);
            let mut moved = started;
            let mut pokes = 0;
            while !out.accepted.is_empty() && !stop.load(Ordering::Relaxed) {
                if let Some(run_callbacks) = run_callbacks {
                    run_callbacks();
                }
                let mut installed = Vec::new();
                let mut active = false;
                let mut bytes_done = 0u64;
                let mut bytes_total = 0u64;
                for &id in &out.accepted {
                    let state = get_state(ugc, id);
                    if (state & ITEM_STATE_INSTALLED) != 0 && (state & BUSY) == 0 {
                        installed.push(id);
                    } else if (state & BUSY) != 0 {
                        active = true;
                        if let Some(get_dl_info) = get_dl_info {
                            let (mut done, mut tot) = (0u64, 0u64);
                            if get_dl_info(ugc, id, &mut done, &mut tot) && tot > 0 {
                                bytes_done = bytes_done.saturating_add(done);
                                bytes_total = bytes_total.saturating_add(tot);
                            }
                        }
                    }
                }
                let all = installed.len() >= out.accepted.len();
                on_progress(SteamDownloadProgress {
                    installed: installed.len(),
                    total,
                    bytes_done,
                    bytes_total,
                    active: active && !all,
                });
                let now = (installed.len(), bytes_done);
                let trusted = started.elapsed() >= trust_installed_after;
                if trusted {
                    out.installed = installed;
                }
                if all && trusted {
                    break;
                }
                if now != seen {
                    seen = now;
                    moved = std::time::Instant::now();
                    pokes = 0;
                }
                if moved.elapsed() >= if active { STALL_ACTIVE } else { STALL_IDLE } {
                    if pokes == STALL_POKES {
                        break;
                    }
                    pokes += 1;
                    moved = std::time::Instant::now();
                    let missing: Vec<u64> = out
                        .accepted
                        .iter()
                        .copied()
                        .filter(|id| !out.installed.contains(id))
                        .collect();
                    missing.into_iter().for_each(ask_again);
                }
                std::thread::sleep(std::time::Duration::from_millis(400));
            }
            Ok(out)
        })
    }
}

// ----- Workshop queries through the Steam client -----
//
// When the Steam website refuses the app, the Workshop tab asks the Steam client instead:
// the query goes out from the account the user is signed in to, the way a game's own mod
// browser asks. (In Australia since September 2026 Steam shows the community pages of R18+
// games, RimWorld among them, only to age-verified accounts, and the app asks the site
// without signing in.)

/// `EUGCQuery` values the Workshop tab sorts by.
pub const UGC_RANKED_BY_PUBLICATION_DATE: i32 = 1;
pub const UGC_RANKED_BY_TREND: i32 = 3;
pub const UGC_RANKED_BY_TEXT_SEARCH: i32 = 11;
pub const UGC_RANKED_BY_TOTAL_UNIQUE_SUBSCRIPTIONS: i32 = 12;
pub const UGC_RANKED_BY_LAST_UPDATED_DATE: i32 = 19;
/// `EUGCMatchingUGCType`: mods ready to use, collections.
pub const UGC_MATCHING_READY_TO_USE: i32 = 2;
pub const UGC_MATCHING_COLLECTIONS: i32 = 3;
/// Items in one page of a Steam client query (`kNumUGCResultsPerPage`).
pub const UGC_PER_PAGE: usize = 50;

const UGC_QUERY_HANDLE_INVALID: u64 = u64::MAX;
const API_CALL_INVALID: u64 = 0;
/// `SteamUGCQueryCompleted_t::k_iCallback` (`k_iSteamUGCCallbacks + 1`).
const UGC_QUERY_COMPLETED_CALLBACK: i32 = 3401;
const E_RESULT_OK: i32 = 1;
/// `EItemStatistic`.
const STAT_SUBSCRIPTIONS: i32 = 0;
const STAT_FAVORITES: i32 = 1;
/// `EWorkshopFileType` of a collection.
const FILE_TYPE_COLLECTION: i32 = 2;
const UGC_QUERY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// `SteamUGCDetails_t` of the SDK the game ships (1.5x). Steam packs its structs at 8 on
/// Windows, which is what `repr(C)` gives here: no field needs more. On Linux and macOS it packs
/// them at 4 (`VALVE_CALLBACK_PACK_SMALL`), which moves everything after the description.
#[cfg_attr(windows, repr(C))]
#[cfg_attr(not(windows), repr(C, packed(4)))]
struct UgcDetailsRaw {
    published_file_id: u64,
    result: i32,
    file_type: i32,
    _creator_app_id: u32,
    _consumer_app_id: u32,
    title: [u8; 129],
    description: [u8; 8000],
    _steam_id_owner: u64,
    _time_created: u32,
    time_updated: u32,
    _time_added_to_user_list: u32,
    visibility: i32,
    _banned: u8,
    _accepted_for_use: u8,
    _tags_truncated: u8,
    tags: [u8; 1025],
    _file: u64,
    _preview_file: u64,
    _file_name: [u8; 260],
    file_size: i32,
    _preview_file_size: i32,
    _url: [u8; 256],
    _votes_up: u32,
    _votes_down: u32,
    _score: f32,
    num_children: u32,
}

/// Newer SDKs add fields at the end: room for them, so the DLL never writes past the buffer.
#[repr(C)]
struct UgcDetailsBuf {
    details: UgcDetailsRaw,
    _spare: [u8; 4096],
}

/// `SteamUGCQueryCompleted_t`.
#[cfg_attr(windows, repr(C))]
#[cfg_attr(not(windows), repr(C, packed(4)))]
struct UgcQueryCompleted {
    _handle: u64,
    result: i32,
    num_results_returned: u32,
    _total_matching_results: u32,
    _cached_data: u8,
    _next_cursor: [u8; 256],
}

const _: () = assert!(std::mem::size_of::<UgcDetailsRaw>() == if cfg!(windows) { 9776 } else { 9764 });
const _: () = assert!(std::mem::size_of::<UgcQueryCompleted>() == 280);

/// What to look for: a page of the catalog or of a search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UgcPageQuery<'a> {
    /// `UGC_RANKED_BY_*`.
    pub query_type: i32,
    /// `UGC_MATCHING_*`.
    pub matching: i32,
    /// The period of `UGC_RANKED_BY_TREND` (0 = Steam's default).
    pub trend_days: u32,
    pub text: &'a str,
    /// Tags an item must all have (`AddRequiredTag` for each).
    pub required_tags: Vec<&'a str>,
}

/// A Workshop item as the Steam client describes it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UgcItem {
    pub id: u64,
    pub title: String,
    /// BBCode, as on the Workshop page.
    pub description: String,
    pub tags: Vec<String>,
    pub preview_url: Option<String>,
    pub subscriptions: u64,
    pub favorited: u64,
    pub file_size: u64,
    pub time_updated: u64,
    pub is_collection: bool,
    /// A collection's items in its order.
    pub children: Vec<u64>,
    /// Only its author sees it, or only their friends.
    #[serde(default)]
    pub private: bool,
}

type Ptr = *mut std::ffi::c_void;
type CText = *const std::ffi::c_char;
type SetBoolFn = unsafe extern "C" fn(Ptr, u64, bool) -> bool;
type CallResultFn = unsafe extern "C" fn(Ptr, u64, Ptr, i32, i32, *mut bool) -> bool;

/// The ISteamUGC and ISteamUtils calls a query needs (valid while the DLL is loaded).
struct UgcQueryApi {
    ugc: Ptr,
    utils: Ptr,
    create_all: unsafe extern "C" fn(Ptr, i32, i32, u32, u32, u32) -> u64,
    create_details: unsafe extern "C" fn(Ptr, *const u64, u32) -> u64,
    set_search_text: unsafe extern "C" fn(Ptr, u64, CText) -> bool,
    set_trend_days: unsafe extern "C" fn(Ptr, u64, u32) -> bool,
    add_required_tag: unsafe extern "C" fn(Ptr, u64, CText) -> bool,
    set_long_description: SetBoolFn,
    set_children: SetBoolFn,
    send: unsafe extern "C" fn(Ptr, u64) -> u64,
    release: unsafe extern "C" fn(Ptr, u64) -> bool,
    result: unsafe extern "C" fn(Ptr, u64, u32, *mut UgcDetailsRaw) -> bool,
    preview_url: unsafe extern "C" fn(Ptr, u64, u32, *mut std::ffi::c_char, u32) -> bool,
    statistic: unsafe extern "C" fn(Ptr, u64, u32, i32, *mut u64) -> bool,
    children: unsafe extern "C" fn(Ptr, u64, u32, *mut u64, u32) -> bool,
    is_completed: unsafe extern "C" fn(Ptr, u64, *mut bool) -> bool,
    call_result: CallResultFn,
}

fn no_answer() -> String {
    crate::i18n::text(crate::i18n::TranslationKey::WsSteamNoAnswer).to_string()
}

/// Text of a C string field (up to its first zero byte).
fn c_text(bytes: &[u8]) -> String {
    let len = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..len]).trim().to_string()
}

/// Steam's comma-separated tag list.
fn split_tags(list: &str) -> Vec<String> {
    list.split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

unsafe fn steam_utils(lib: &libloading::Library) -> Option<Ptr> {
    for version in (5..=15).rev() {
        let name = format!("SteamAPI_SteamUtils_v{version:03}\0");
        if let Ok(f) = lib.get::<unsafe extern "C" fn() -> Ptr>(name.as_bytes()) {
            let utils = f();
            if !utils.is_null() {
                return Some(utils);
            }
        }
    }
    None
}

unsafe fn symbol<T: Copy>(lib: &libloading::Library, name: &[u8]) -> Result<T, String> {
    lib.get::<T>(name).map(|s| *s).map_err(|e| e.to_string())
}

impl UgcQueryApi {
    unsafe fn load(ugc: Ptr, lib: &libloading::Library) -> Result<Self, String> {
        Ok(Self {
            ugc,
            utils: steam_utils(lib).ok_or_else(no_answer)?,
            create_all: symbol(lib, b"SteamAPI_ISteamUGC_CreateQueryAllUGCRequestPage\0")?,
            create_details: symbol(lib, b"SteamAPI_ISteamUGC_CreateQueryUGCDetailsRequest\0")?,
            set_search_text: symbol(lib, b"SteamAPI_ISteamUGC_SetSearchText\0")?,
            set_trend_days: symbol(lib, b"SteamAPI_ISteamUGC_SetRankedByTrendDays\0")?,
            add_required_tag: symbol(lib, b"SteamAPI_ISteamUGC_AddRequiredTag\0")?,
            set_long_description: symbol(lib, b"SteamAPI_ISteamUGC_SetReturnLongDescription\0")?,
            set_children: symbol(lib, b"SteamAPI_ISteamUGC_SetReturnChildren\0")?,
            send: symbol(lib, b"SteamAPI_ISteamUGC_SendQueryUGCRequest\0")?,
            release: symbol(lib, b"SteamAPI_ISteamUGC_ReleaseQueryUGCRequest\0")?,
            result: symbol(lib, b"SteamAPI_ISteamUGC_GetQueryUGCResult\0")?,
            preview_url: symbol(lib, b"SteamAPI_ISteamUGC_GetQueryUGCPreviewURL\0")?,
            statistic: symbol(lib, b"SteamAPI_ISteamUGC_GetQueryUGCStatistic\0")?,
            children: symbol(lib, b"SteamAPI_ISteamUGC_GetQueryUGCChildren\0")?,
            is_completed: symbol(lib, b"SteamAPI_ISteamUtils_IsAPICallCompleted\0")?,
            call_result: symbol(lib, b"SteamAPI_ISteamUtils_GetAPICallResult\0")?,
        })
    }

    /// Sends a prepared query, reads its items and releases it. Also returns how many
    /// results Steam gave (hidden or removed items among them).
    unsafe fn run(&self, handle: u64) -> Result<(Vec<UgcItem>, u32), String> {
        (self.set_long_description)(self.ugc, handle, true);
        (self.set_children)(self.ugc, handle, true);
        let result = self.send_and_read(handle);
        (self.release)(self.ugc, handle);
        result
    }

    unsafe fn send_and_read(&self, handle: u64) -> Result<(Vec<UgcItem>, u32), String> {
        let call = (self.send)(self.ugc, handle);
        if call == API_CALL_INVALID {
            return Err(no_answer());
        }
        let started = std::time::Instant::now();
        loop {
            let mut failed = false;
            if (self.is_completed)(self.utils, call, &mut failed) {
                if failed {
                    return Err(no_answer());
                }
                break;
            }
            if started.elapsed() > UGC_QUERY_TIMEOUT {
                return Err(no_answer());
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }

        let mut done: UgcQueryCompleted = std::mem::zeroed();
        let mut failed = false;
        let known = (self.call_result)(
            self.utils,
            call,
            (&mut done as *mut UgcQueryCompleted).cast(),
            std::mem::size_of::<UgcQueryCompleted>() as i32,
            UGC_QUERY_COMPLETED_CALLBACK,
            &mut failed,
        ) && !failed;
        if known && done.result != E_RESULT_OK {
            return Err(crate::i18n::fmt(
                crate::i18n::text(crate::i18n::TranslationKey::WsSteamQueryFailed),
                &[&done.result.to_string()],
            ));
        }
        // Without the answer's header (a DLL with another layout of it) the results are read
        // until they run out.
        let count = if known {
            done.num_results_returned.min(1000)
        } else {
            UGC_PER_PAGE as u32
        };

        let buf: *mut UgcDetailsBuf = Box::into_raw(Box::<UgcDetailsBuf>::new_zeroed().assume_init());
        let mut items = Vec::new();
        let mut returned = 0;
        for index in 0..count {
            if !(self.result)(self.ugc, handle, index, buf.cast()) {
                if known {
                    continue;
                }
                break;
            }
            returned += 1;
            let d = &(*buf).details;
            if d.result == E_RESULT_OK && d.published_file_id != 0 {
                items.push(self.item(handle, index, d));
            }
        }
        drop(Box::from_raw(buf));
        Ok((items, if known { done.num_results_returned } else { returned }))
    }

    unsafe fn item(&self, handle: u64, index: u32, d: &UgcDetailsRaw) -> UgcItem {
        let stat = |kind: i32| {
            let mut value = 0u64;
            if (self.statistic)(self.ugc, handle, index, kind, &mut value) {
                value
            } else {
                0
            }
        };
        let mut url = [0u8; 1024];
        let preview_url = (self.preview_url)(self.ugc, handle, index, url.as_mut_ptr().cast(), url.len() as u32)
            .then(|| c_text(&url))
            .filter(|u| !u.is_empty());
        let mut children = vec![0u64; d.num_children.min(10_000) as usize];
        if !children.is_empty()
            && !(self.children)(self.ugc, handle, index, children.as_mut_ptr(), children.len() as u32)
        {
            children.clear();
        }
        children.retain(|&c| c != 0);
        UgcItem {
            id: d.published_file_id,
            title: c_text(&d.title),
            description: c_text(&d.description),
            tags: split_tags(&c_text(&d.tags)),
            preview_url,
            subscriptions: stat(STAT_SUBSCRIPTIONS),
            favorited: stat(STAT_FAVORITES),
            file_size: d.file_size.max(0) as u64,
            time_updated: u64::from(d.time_updated),
            is_collection: d.file_type == FILE_TYPE_COLLECTION,
            children,
            // Friends only, private; the others are public and "by the link".
            private: matches!(d.visibility, 1 | 2),
        }
    }
}

/// Pages `pages` (from 1, `UGC_PER_PAGE` items each) of a Workshop query through the Steam
/// client, in one Steam API session; stops after a page that isn't full.
pub fn ugc_query_pages(
    dll_path: &Path,
    q: &UgcPageQuery,
    pages: std::ops::RangeInclusive<u32>,
) -> Result<Vec<UgcItem>, String> {
    let _session = session_lock(Session::Query)?;
    let job = helper::Job::QueryPages {
        query_type: q.query_type,
        matching: q.matching,
        trend_days: q.trend_days,
        text: q.text.to_string(),
        required_tags: q.required_tags.iter().map(|t| (*t).to_string()).collect(),
        first: *pages.start(),
        last: *pages.end(),
    };
    match helper::run(dll_path, job)? {
        helper::Answer::Items(items) => Ok(items),
        _ => Err(no_answer()),
    }
}

fn ugc_query_pages_here(
    dll_path: &Path,
    q: &UgcPageQuery,
    pages: std::ops::RangeInclusive<u32>,
) -> Result<Vec<UgcItem>, String> {
    let text = std::ffi::CString::new(q.text.trim()).unwrap_or_default();
    let tags: Vec<std::ffi::CString> = q
        .required_tags
        .iter()
        .filter_map(|t| std::ffi::CString::new(*t).ok())
        .collect();
    unsafe {
        with_steam_ugc(dll_path, Session::Query, |ugc, lib, _| {
            let api = UgcQueryApi::load(ugc, lib)?;
            let mut out = Vec::new();
            for page in pages {
                let handle = (api.create_all)(ugc, q.query_type, q.matching, RIMWORLD_APP_ID, RIMWORLD_APP_ID, page);
                if handle == UGC_QUERY_HANDLE_INVALID {
                    return Err(no_answer());
                }
                if !text.as_bytes().is_empty() {
                    (api.set_search_text)(ugc, handle, text.as_ptr());
                }
                if q.trend_days > 0 {
                    (api.set_trend_days)(ugc, handle, q.trend_days);
                }
                for tag in &tags {
                    (api.add_required_tag)(ugc, handle, tag.as_ptr());
                }
                let (items, returned) = api.run(handle)?;
                out.extend(items);
                if (returned as usize) < UGC_PER_PAGE {
                    break;
                }
            }
            Ok(out)
        })
    }
}

/// Given items through the Steam client (hidden or removed ones left out), 50 per query.
pub fn ugc_item_details(dll_path: &Path, ids: &[u64]) -> Result<Vec<UgcItem>, String> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let _session = session_lock(Session::Query)?;
    match helper::run(dll_path, helper::Job::Details { ids: ids.to_vec() })? {
        helper::Answer::Items(items) => Ok(items),
        _ => Err(no_answer()),
    }
}

fn ugc_item_details_here(dll_path: &Path, ids: &[u64]) -> Result<Vec<UgcItem>, String> {
    unsafe {
        with_steam_ugc(dll_path, Session::Query, |ugc, lib, _| {
            let api = UgcQueryApi::load(ugc, lib)?;
            let mut out = Vec::new();
            for chunk in ids.chunks(UGC_PER_PAGE) {
                let handle = (api.create_details)(ugc, chunk.as_ptr(), chunk.len() as u32);
                if handle == UGC_QUERY_HANDLE_INVALID {
                    return Err(no_answer());
                }
                out.extend(api.run(handle)?.0);
            }
            Ok(out)
        })
    }
}

/// `EUserUGCList`: what the user has published; `EUserUGCListSortOrder`: by title.
const USER_LIST_PUBLISHED: i32 = 0;
const USER_LIST_BY_TITLE: i32 = 2;

/// `AddUGCDependencyResult_t` / `RemoveUGCDependencyResult_t`.
const ADD_DEPENDENCY_CALLBACK: i32 = 3412;
const REMOVE_DEPENDENCY_CALLBACK: i32 = 3413;

/// The RimWorld collections the user has made, the hidden ones too, by title. Read-only.
pub fn my_collections(dll_path: &Path) -> Result<Vec<UgcItem>, String> {
    let _session = session_lock(Session::Query)?;
    match helper::run(dll_path, helper::Job::MyCollections)? {
        helper::Answer::Items(items) => Ok(items),
        _ => Err(no_answer()),
    }
}

/// The part of the user's Steam ID that queries take.
unsafe fn account_id(lib: &libloading::Library) -> Option<u32> {
    let user = (17..=40).rev().find_map(|version| {
        let name = format!("SteamAPI_SteamUser_v{version:03}\0");
        let user = lib.get::<unsafe extern "C" fn() -> Ptr>(name.as_bytes()).ok()?();
        Some(user).filter(|user| !user.is_null())
    })?;
    let id: unsafe extern "C" fn(Ptr) -> u64 = symbol(lib, b"SteamAPI_ISteamUser_GetSteamID\0").ok()?;
    Some(id(user) as u32)
}

fn my_collections_here(dll_path: &Path) -> Result<Vec<UgcItem>, String> {
    unsafe {
        with_steam_ugc(dll_path, Session::Query, |ugc, lib, _| {
            let account = account_id(lib).ok_or_else(no_answer)?;
            let api = UgcQueryApi::load(ugc, lib)?;
            let create: unsafe extern "C" fn(Ptr, u32, i32, i32, i32, u32, u32, u32) -> u64 =
                symbol(lib, b"SteamAPI_ISteamUGC_CreateQueryUserUGCRequest\0")?;
            let mut out = Vec::new();
            for page in 1..=20 {
                let handle = create(
                    ugc,
                    account,
                    USER_LIST_PUBLISHED,
                    UGC_MATCHING_COLLECTIONS,
                    USER_LIST_BY_TITLE,
                    // Collections are made on Steam's own pages, not by the game.
                    0,
                    RIMWORLD_APP_ID,
                    page,
                );
                if handle == UGC_QUERY_HANDLE_INVALID {
                    return Err(no_answer());
                }
                let (items, returned) = api.run(handle)?;
                out.extend(items);
                if (returned as usize) < UGC_PER_PAGE {
                    break;
                }
            }
            Ok(out)
        })
    }
}

/// What became of the changes to a collection.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionOutcome {
    pub added: Vec<u64>,
    pub removed: Vec<u64>,
    /// Steam doesn't take these: deleted or hidden, or the collection isn't the user's.
    pub refused: Vec<u64>,
    /// Not sent, or not answered.
    pub left: Vec<u64>,
    /// Collections inside it, which stay.
    pub nested: Vec<u64>,
}

/// Adds items to a collection of the user's in this order, then takes others out of it: a
/// collection is never empty on the way. Collections inside it stay. `stop` ends it early.
pub fn change_collection(
    dll_path: &Path,
    collection: u64,
    add: Vec<u64>,
    remove: Vec<u64>,
    stop: &AtomicBool,
    on_progress: impl FnMut(SteamDownloadProgress),
) -> Result<CollectionOutcome, String> {
    let _session = session_lock(Session::Requests)?;
    let job = helper::Job::ChangeCollection {
        collection,
        add,
        remove,
    };
    match helper::Helper::start(dll_path, job)?.result(Some(stop), on_progress)? {
        helper::Answer::CollectionChanged(outcome) => Ok(outcome),
        _ => Err(no_answer()),
    }
}

fn change_collection_here(
    dll_path: &Path,
    collection: u64,
    add: &[u64],
    remove: &[u64],
    stop: &AtomicBool,
    mut on_progress: impl FnMut(SteamDownloadProgress),
) -> Result<CollectionOutcome, String> {
    unsafe {
        with_steam_ugc(dll_path, Session::Requests, |ugc, lib, _| {
            let total = add.len() + remove.len();
            let mut installed = 0;
            // One by one: Steam keeps the order in which they come.
            let mut send = |name: &[u8], callback: i32, ids: &[u64]| -> Result<Sent, String> {
                let api = RequestApi::load_for(ugc, lib, name, callback, collection)?;
                Ok(send_by(
                    1,
                    ids,
                    |fruitless| wait_before_batch(fruitless, Some(stop)),
                    |batch| {
                        let replies = api.ask(batch);
                        installed += replies.iter().filter(|r| **r != Reply::Later).count();
                        on_progress(SteamDownloadProgress {
                            installed,
                            total,
                            active: true,
                            ..Default::default()
                        });
                        replies
                    },
                ))
            };
            let added = send(b"SteamAPI_ISteamUGC_AddDependency\0", ADD_DEPENDENCY_CALLBACK, add)?;
            let mut outcome = CollectionOutcome {
                added: added.done,
                refused: added.refused,
                left: added.left,
                ..Default::default()
            };
            // Steam stopped answering, or the user did: nothing is taken out then.
            if !remove.is_empty() && outcome.left.is_empty() {
                let nested = collections_among(ugc, lib, remove)?;
                let remove: Vec<u64> = remove.iter().copied().filter(|id| !nested.contains(id)).collect();
                outcome.nested = nested;
                let removed = send(
                    b"SteamAPI_ISteamUGC_RemoveDependency\0",
                    REMOVE_DEPENDENCY_CALLBACK,
                    &remove,
                )?;
                outcome.removed = removed.done;
                outcome.refused.extend(removed.refused);
                outcome.left.extend(removed.left);
            }
            Ok(outcome)
        })
    }
}

/// Which of these items are collections themselves.
unsafe fn collections_among(ugc: Ptr, lib: &libloading::Library, ids: &[u64]) -> Result<Vec<u64>, String> {
    let api = UgcQueryApi::load(ugc, lib)?;
    let mut found = Vec::new();
    for chunk in ids.chunks(UGC_PER_PAGE) {
        let handle = (api.create_details)(ugc, chunk.as_ptr(), chunk.len() as u32);
        if handle == UGC_QUERY_HANDLE_INVALID {
            return Err(no_answer());
        }
        let items = api.run(handle)?.0;
        found.extend(items.iter().filter(|i| i.is_collection).map(|i| i.id));
    }
    Ok(found)
}

/// Steam Workshop page of an item.
pub fn workshop_url(item_id: &str) -> String {
    format!("https://steamcommunity.com/sharedfiles/filedetails/?id={item_id}")
}

/// Starts the game executable that matches the installed engine
/// (`RimWorldWin64.exe` for 1.6/Unity, `RimWorld.exe` for 1.7/Waylith).
pub fn launch_rimworld(steam_paths: &SteamPaths, args: &[String]) -> Result<(), String> {
    let game_dir = steam_paths.game_path.as_ref().ok_or(tr!(
        "Папка игры RimWorld не найдена",
        "RimWorld game folder not found",
        "找不到 RimWorld 游戏文件夹"
    ))?;

    let exe_path = steam_paths
        .exe_path
        .clone()
        .or_else(|| game_install::game_exe_path(game_dir, steam_paths.engine));
    // Linux without the Linux build of the game (the Windows one under Proton, as on a Steam
    // Deck): only Steam can start it.
    #[cfg(not(windows))]
    if exe_path.is_none() {
        return crate::platform::launch_through_steam(RIMWORLD_APP_ID, args);
    }
    let exe_path = exe_path.ok_or_else(|| {
        tr!(
            "Не найден исполняемый файл игры ({} или {}) в {}",
            "Game executable ({} or {}) not found in {}",
            "在 {2} 中找不到游戏程序（{0} 或 {1}）",
            game_install::WAYLITH_EXE,
            game_install::UNITY_EXE,
            game_dir.display()
        )
    })?;

    let mut cmd = std::process::Command::new(&exe_path);
    cmd.current_dir(game_dir);
    cmd.args(args.iter().filter(|a| !a.trim().is_empty()));
    // Started outside Steam, the game's Steam API finds out which game it is from these
    // (the running Steam client then accepts it).
    #[cfg(not(windows))]
    cmd.env("SteamAppId", RIMWORLD_APP_ID.to_string())
        .env("SteamGameId", RIMWORLD_APP_ID.to_string());

    match cmd.spawn() {
        Ok(child) => {
            crate::platform::reap_when_done(child);
            Ok(())
        }
        Err(e) => Err(tr!(
            "Не удалось запустить процесс: {}",
            "Could not start the process: {}",
            "无法启动进程：{}",
            e
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_progress_percentage() {
        let by_bytes = SteamDownloadProgress {
            installed: 0,
            total: 2,
            bytes_done: 25 * 1024 * 1024,
            bytes_total: 100 * 1024 * 1024,
            active: true,
        };
        assert_eq!(by_bytes.percent(), 25);

        let by_items = SteamDownloadProgress {
            installed: 1,
            total: 4,
            bytes_done: 0,
            bytes_total: 0,
            active: true,
        };
        assert_eq!(by_items.percent(), 25);
    }

    #[test]
    fn no_download_without_items() {
        let stop = AtomicBool::new(false);
        let res = download_workshop_items(Path::new("dummy.dll"), Vec::new(), &stop, |_| {});
        assert_eq!(res, Ok(DownloadOutcome::default()));
    }

    /// Steam as it behaved on 30.11.2026: only part of a batch is answered, the rest never is.
    #[test]
    fn every_request_gets_to_steam_whatever_its_limit() {
        let ids: Vec<u64> = (1..=524).collect();
        let mut later_seen = 0usize;
        let sent = send_in_batches(
            &ids,
            |_| true,
            |batch| {
                (0..batch.len())
                    .map(|i| {
                        if i < 30 {
                            Reply::Done
                        } else {
                            later_seen += 1;
                            Reply::Later
                        }
                    })
                    .collect()
            },
        );
        assert!(later_seen > 0, "first half must exercise Reply::Later");
        let mut done = sent.done;
        done.sort_unstable();
        assert_eq!(done, ids);
        assert!(sent.refused.is_empty() && sent.left.is_empty());

        // A tighter limit only takes more batches.
        let sent = send_in_batches(
            &ids,
            |_| true,
            |batch| {
                (0..batch.len())
                    .map(|i| if i < 7 { Reply::Done } else { Reply::Later })
                    .collect()
            },
        );
        assert_eq!(sent.done.len(), 524);
        assert!(sent.left.is_empty());
    }

    #[test]
    fn unanswered_and_refused_requests_are_told_apart() {
        let mut batches = 0;
        let sent = send_in_batches(
            &[1, 2, 3],
            |_| true,
            |batch| {
                batches += 1;
                batch
                    .iter()
                    .map(|id| match id {
                        1 => Reply::Done,
                        2 => Reply::Refused,
                        _ => Reply::Later,
                    })
                    .collect()
            },
        );
        assert_eq!((sent.done, sent.refused, sent.left), (vec![1], vec![2], vec![3]));
        assert_eq!(batches, 1 + FRUITLESS_BATCHES);

        // Stopped before the first batch: nothing is sent, nothing is lost.
        let sent = send_in_batches(&[1, 2], |_| false, |_| unreachable!());
        assert_eq!(sent.left, [1, 2]);

        assert_eq!(reply_of(1), Reply::Done);
        assert_eq!(reply_of(9), Reply::Refused);
        assert_eq!(reply_of(25), Reply::Later);
    }

    #[test]
    fn an_answer_that_was_not_read_is_no_success() {
        // As Steam writes it: the result, then (packed at 4) the item's ID right after it.
        let written = |result: i32| {
            let mut answer = [0u64; 2];
            let mut bytes = [0xABu8; 8];
            bytes[..4].copy_from_slice(&result.to_ne_bytes());
            answer[0] = u64::from_ne_bytes(bytes);
            answer
        };
        assert_eq!(reply_from(true, &written(1)), Reply::Done);
        assert_eq!(reply_from(true, &written(9)), Reply::Refused);
        assert_eq!(reply_from(true, &written(25)), Reply::Later);
        assert_eq!(reply_from(false, &written(1)), Reply::Later);
    }

    #[test]
    fn the_details_are_laid_out_as_steam_packs_them() {
        use std::mem::offset_of;
        let offsets = [
            offset_of!(UgcDetailsRaw, title),
            offset_of!(UgcDetailsRaw, description),
            offset_of!(UgcDetailsRaw, _steam_id_owner),
            offset_of!(UgcDetailsRaw, time_updated),
            offset_of!(UgcDetailsRaw, tags),
            offset_of!(UgcDetailsRaw, _file),
            offset_of!(UgcDetailsRaw, file_size),
            offset_of!(UgcDetailsRaw, num_children),
        ];
        let expected = if cfg!(windows) {
            [24, 153, 8160, 8172, 8187, 9216, 9492, 9768]
        } else {
            [24, 153, 8156, 8168, 8183, 9208, 9484, 9760]
        };
        assert_eq!(offsets, expected);
        assert_eq!(offset_of!(UgcQueryCompleted, num_results_returned), 12);
    }

    #[test]
    fn the_interface_version_tells_how_to_count_subscriptions() {
        assert_eq!(newest_interface(|v| [16, 20].contains(&v).then_some(v)), Some((20, 20)));
        assert_eq!(newest_interface(|_| None::<u32>), None);
        let mut asked = Vec::new();
        newest_interface(|v| {
            asked.push(v);
            (v == 17).then_some(())
        });
        assert!(asked.is_sorted_by(|a, b| a > b) && asked.last() == Some(&17));

        assert!(!counts_take_locally_disabled(Some(16)) && !counts_take_locally_disabled(Some(20)));
        assert!(counts_take_locally_disabled(Some(21)) && counts_take_locally_disabled(Some(22)));
        assert!(counts_take_locally_disabled(None));
    }

    #[test]
    fn text_fields_of_steam_structures() {
        let mut title = [0u8; 16];
        title[..9].copy_from_slice(b" HugsLib ");
        assert_eq!(c_text(&title), "HugsLib");
        assert_eq!(c_text(b"no zero at the end"), "no zero at the end");
        assert_eq!(split_tags("Mod, 1.5,1.6,,"), ["Mod", "1.5", "1.6"]);
        assert!(split_tags("").is_empty());
    }

    #[test]
    fn a_query_gives_up_on_a_busy_steam_api() {
        let wait = std::time::Duration::from_millis(300);
        let download = STEAM_API_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let started = std::time::Instant::now();
        std::thread::scope(|s| {
            let query = s.spawn(|| session_lock_within(Session::Query, wait).map(|_| ()));
            assert!(query.join().unwrap().is_err());
        });
        assert!(started.elapsed() >= wait);
        drop(download);
        assert!(session_lock_within(Session::Query, wait).is_ok());
    }

    /// Live, read-only: `cargo test real_steam_api_check -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_steam_api_check() {
        let paths = detect_steam_paths();
        let dll = paths.steam_dll_path.expect("steam_api64.dll not found");
        println!("dll: {}", dll.display());
        println!("subscribed items: {:?}", steam_api_check(&dll));
    }
}
