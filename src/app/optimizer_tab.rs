//! Optimizer tab: texture conversion, rollback, orientation fix and the VRAM check before a launch.

use super::*;

/// The mods to pick from when only some are to be compressed.
#[derive(Default)]
pub struct TexturePicker {
    /// Mods with textures to compress or to roll back; `None` before the first count.
    pub mods: Option<Vec<crate::optimizer::ModTextures>>,
    /// Lowercase package IDs of the ticked ones.
    pub picked: std::collections::HashSet<String>,
    /// The mods compressed already are shown, to roll them back.
    pub show_ready: bool,
    pub query: String,
    /// The mods or their textures have changed since the count.
    pub(super) stale: bool,
    /// The size limit of the count: another one changes which textures are compressed.
    counted_for: crate::optimizer::MaxTextureSize,
    rx: Option<Receiver<Vec<crate::optimizer::ModTextures>>>,
}

impl TexturePicker {
    pub fn counting(&self) -> bool {
        self.rx.is_some()
    }

    /// Textures of `m` in the list shown now.
    pub fn count(&self, m: &crate::optimizer::ModTextures) -> usize {
        if self.show_ready {
            m.ready
        } else {
            m.to_convert
        }
    }

    /// The ticked mods and their textures.
    pub fn picked_count(&self) -> (usize, usize) {
        let mods = self.mods.iter().flatten().filter(|m| self.picked.contains(&m.id));
        mods.fold((0, 0), |(n, textures), m| (n + 1, textures + self.count(m)))
    }
}

/// State of the Optimizer tab and the VRAM check.
pub struct OptimizerState {
    pub scope: OptimizeScope,
    pub picker: TexturePicker,
    pub max_size: crate::optimizer::MaxTextureSize,
    pub force: bool,
    pub delete_source: bool,
    pub threads: usize,
    pub max_system_threads: usize,
    pub is_running: bool,
    pub done: usize,
    pub total: usize,
    pub errors: usize,
    pub current_file: String,
    pub stop_flag: Arc<AtomicBool>,
    pub rx: Option<Receiver<OptimizationMsg>>,
    pub ignore_list: std::collections::HashSet<String>,
    /// Optimizer DDS on disk stored the wrong way up for the installed game (counted on every
    /// rescan): made for 1.6 and now played on 1.7, or the other way round.
    pub wrong_orientation: usize,
    /// Background "Flip textures" run.
    pub orient_rx: Option<Receiver<crate::optimizer::OrientationMsg>>,
    /// Background "Scan" result.
    pub scan_rx: Option<Receiver<TextureSummary>>,
    /// Background "Rollback" result.
    pub rollback_rx: Option<Receiver<RollbackResult>>,
    /// Background VRAM check report vs GPU capacity (V2).
    pub vram_report: Option<crate::optimizer::VramReport>,
    pub(super) vram_rx: Option<Receiver<Result<crate::optimizer::VramCheckResult, ()>>>,
    pub(super) vram_cache: HashMap<PathBuf, (u64, u64)>,
    /// Active mods changed while a VRAM scan was already running: scan again when it finishes.
    pub(super) vram_recheck: bool,
    /// "Play" is waiting for the running VRAM scan to finish before deciding whether to warn.
    pub(super) launch_after_vram_check: bool,
}

/// The end of a status line: DDS removed because their pictures stay PNG now.
fn outdated_text(n: usize) -> String {
    if n == 0 {
        return String::new();
    }
    tr!(
        " | удалено устаревших DDS: {}",
        " | outdated DDS removed: {}",
        " | 已删除过时的 DDS：{}",
        n
    )
}

impl App {
    pub fn toggle_optimizer_ignore(&mut self, package_id: &str) {
        let lower = package_id.to_lowercase();
        if self.optimizer.ignore_list.contains(&lower) {
            self.optimizer.ignore_list.remove(&lower);
        } else {
            self.optimizer.ignore_list.insert(lower);
        }
        self.optimizer.picker.stale = true;

        {
            let ignore_path = crate::game_install::manager_data_dir().join("optimizer_ignore.txt");

            let content = self
                .optimizer
                .ignore_list
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .join("\n");
            let _ = crate::fs_util::write_atomic(&ignore_path, content);
        }
    }

    /// Mod folders for the chosen scope (all, active or the ticked ones), without Core/DLC,
    /// the blacklist and the user's ignore list. Used by both "Start" and "Scan" (R7).
    pub(crate) fn optimizer_target_dirs(&self) -> Vec<PathBuf> {
        let active: std::collections::HashSet<String> = self.active_mods.iter().map(|s| s.to_lowercase()).collect();
        let mods: Vec<ModInfo> = self
            .optimizable_mods()
            .into_iter()
            .filter(|m| {
                let id = m.package_id.to_lowercase();
                match self.optimizer.scope {
                    OptimizeScope::AllInstalled => true,
                    OptimizeScope::ActiveOnly => active.contains(&id),
                    OptimizeScope::SelectedOnly => self.optimizer.picker.picked.contains(&id),
                }
            })
            .collect();
        dirs_from_mods(&mods)
    }

    pub fn start_texture_optimization(&mut self) {
        if self.optimizer_busy() {
            return;
        }
        let dirs = self.optimizer_target_dirs();

        if dirs.is_empty() {
            self.status_message = tr!(
                "Нет выбранных модов для оптимизации текстур",
                "No mods selected for texture optimization",
                "没有选择要优化纹理的模组"
            )
            .to_string();
            return;
        }

        let (tx, rx) = channel();
        self.optimizer.rx = Some(rx);
        self.optimizer.is_running = true;
        self.optimizer.stop_flag.store(false, Ordering::Relaxed);
        self.optimizer.done = 0;
        self.optimizer.total = 0;
        self.optimizer.errors = 0;

        run_optimization(
            dirs,
            self.optimizer.force,
            self.optimizer.delete_source,
            ConvertOptions {
                flip_vertical: crate::optimizer::GAME_READS_FLIPPED,
                max_size: self.optimizer.max_size.pixels(),
            },
            self.optimizer.threads,
            tx,
            self.optimizer.stop_flag.clone(),
        );

        self.status_message = tr!(
            "Запущена конвертация текстур (BC7 / BC1 с мипмапами)...",
            "Converting textures (BC7 / BC1 with mipmaps)...",
            "正在转换纹理（BC7 / BC1，含 mipmap）..."
        )
        .to_string();
    }

    /// RimWorld 1.7: moves TextureCache and ShaderCache to the Recycle Bin (game rebuilds them).
    /// In the background: the cache can be gigabytes, moving it to the Recycle Bin takes a while (R4).
    pub fn clear_game_caches(&mut self) {
        if self.cache_rx.is_some() {
            return;
        }
        self.status_message = tr!(
            "Очистка кэша игры...",
            "Clearing the game cache...",
            "正在清除游戏缓存..."
        )
        .to_string();
        self.cache_rx = Some(self.spawn_task(|| {
            let size_mb = crate::game_install::game_cache_size() as f64 / (1024.0 * 1024.0);
            match crate::game_install::clear_game_caches() {
                Ok(cleared) if cleared.is_empty() => tr!(
                    "Кэш игры уже пуст",
                    "The game cache is already empty",
                    "游戏缓存已经是空的"
                )
                .to_string(),
                Ok(cleared) => tr!(
                    "Кэш игры перемещён в Корзину ({}, {:.0} МБ). Игра пересоберёт его при следующем запуске.",
                    "Game cache moved to the Recycle Bin ({}, {:.0} MB). The game rebuilds it on the next start.",
                    "游戏缓存已移至回收站（{}，{:.0} MB）。游戏下次启动时会重新生成。",
                    cleared.join(", "),
                    size_mb
                ),
                Err(e) => tr!(
                    "Не удалось очистить кэш: {}",
                    "Could not clear the cache: {}",
                    "无法清除缓存：{}",
                    e
                ),
            }
        }));
    }

    /// "Flip textures": compares every optimizer DDS that may be the wrong way up for the
    /// game with its source and re-encodes the ones that are. Background, cancellable.
    pub fn fix_texture_orientation(&mut self) {
        if self.optimizer_busy() {
            return;
        }
        let (tx, rx) = channel();
        self.optimizer.orient_rx = Some(rx);
        self.optimizer.is_running = true;
        self.optimizer.stop_flag.store(false, Ordering::Relaxed);
        self.optimizer.done = 0;
        self.optimizer.total = 0;
        self.optimizer.errors = 0;
        self.optimizer.current_file.clear();
        crate::optimizer::fix_orientation_async(
            crate::optimizer::GAME_READS_FLIPPED,
            self.optimizer.threads,
            tx,
            self.optimizer.stop_flag.clone(),
        );
        self.status_message = self.i18n.get(TranslationKey::OptFlipRunning).to_string();
    }

    pub(super) fn poll_orientation_fix(&mut self) {
        let Some(rx) = &self.optimizer.orient_rx else { return };
        let mut finished = None;
        let (messages, lost) = drain(rx);
        for msg in messages {
            match msg {
                crate::optimizer::OrientationMsg::Progress {
                    done,
                    total,
                    current_file,
                } => {
                    self.optimizer.done = done;
                    self.optimizer.total = total;
                    self.optimizer.current_file = current_file;
                }
                crate::optimizer::OrientationMsg::Done(summary) => finished = Some(summary),
            }
        }
        if let Some(s) = finished {
            self.optimizer.orient_rx = None;
            self.optimizer.is_running = false;
            self.optimizer.errors = s.errors;
            let key = if s.cancelled {
                TranslationKey::OptFlipStopped
            } else {
                TranslationKey::OptFlipDone
            };
            self.status_message = fmt(
                self.i18n.get(key),
                &[&s.fixed.to_string(), &s.already_ok.to_string(), &s.errors.to_string()],
            );
            self.status_message.push_str(&outdated_text(s.outdated));
            self.rescan_mods_keep_status();
        } else if lost {
            self.optimizer.orient_rx = None;
            self.optimizer.is_running = false;
            self.status_message = task_lost();
            self.rescan_mods_keep_status();
        }
    }

    /// Messages of a conversion run.
    pub(crate) fn poll_optimizer_run(&mut self) {
        let Some(rx) = &self.optimizer.rx else { return };
        let (messages, lost) = drain(rx);
        let mut ended = false;
        for msg in messages {
            match msg {
                OptimizationMsg::Progress {
                    done,
                    total,
                    current_file,
                    ..
                } => {
                    self.optimizer.done = done;
                    self.optimizer.total = total;
                    self.optimizer.current_file = current_file;
                }
                OptimizationMsg::FileError(_) => self.optimizer.errors += 1,
                OptimizationMsg::Done(s) => {
                    let mut msg = tr!(
                        "Готово: BC7 {}, BC1 {} | оставлено PNG (размер): {} | уже актуально: {} | ошибок: {}",
                        "Done: BC7 {}, BC1 {} | kept as PNG (size): {} | up to date: {} | errors: {}",
                        "完成：BC7 {}，BC1 {} | 保留为 PNG（尺寸原因）：{} | 已是最新：{} | 错误：{}",
                        s.bc7,
                        s.bc1,
                        s.skipped,
                        s.up_to_date,
                        s.errors
                    );
                    if s.sources_backed_up > 0 {
                        msg.push_str(&tr!(
                            " | исходников в бэкапе: {}",
                            " | sources backed up: {}",
                            " | 已备份源文件：{}",
                            s.sources_backed_up
                        ));
                    }
                    if s.foreign_dds > 0 {
                        msg.push_str(&tr!(
                            " | чужих DDS не тронуто: {}",
                            " | author DDS left alone: {}",
                            " | 未处理作者自带 DDS：{}",
                            s.foreign_dds
                        ));
                    }
                    msg.push_str(&outdated_text(s.outdated));
                    self.status_message = msg;
                    ended = true;
                    self.trigger_vram_check();
                }
                OptimizationMsg::Cancelled => {
                    self.status_message =
                        tr!("Оптимизация остановлена", "Optimization stopped", "优化已停止").to_string();
                    ended = true;
                }
            }
        }
        if lost && !ended {
            self.status_message = task_lost();
            ended = true;
        }
        if ended {
            self.optimizer.rx = None;
            self.optimizer.is_running = false;
            self.optimizer.picker.stale = true;
        }
    }

    pub fn cancel_texture_optimization(&mut self) {
        self.optimizer.stop_flag.store(true, Ordering::Relaxed);
        self.status_message = tr!("Отмена оптимизации...", "Cancelling optimization...", "正在取消优化...").to_string();
    }

    /// Mods the optimizer may touch for "All mods": no Core/DLC, no blacklist, no user ignore list.
    pub(super) fn optimizable_mods(&self) -> Vec<ModInfo> {
        self.all_mods
            .iter()
            .filter(|m| {
                !self.is_official_mod(m)
                    && !self.optimizer.ignore_list.contains(&m.package_id.to_lowercase())
                    && !is_optimizer_blacklisted(&m.package_id)
            })
            .cloned()
            .collect()
    }

    /// "Scan": counts in a background thread (no UI freeze on big mod folders).
    pub fn scan_texture_counts(&mut self) {
        let dirs = self.optimizer_target_dirs();
        let (tx, rx) = channel();
        texture_summary_async(
            dirs,
            self.optimizer.force,
            crate::optimizer::GAME_READS_FLIPPED,
            self.optimizer.max_size.pixels(),
            tx,
        );
        self.optimizer.scan_rx = Some(rx);
        self.status_message = tr!("Подсчёт текстур...", "Counting textures...", "正在统计纹理...").to_string();
    }

    /// Rolls back every mod except Core/DLC — including ignored/blacklisted ones,
    /// because older versions of the optimizer did not respect those lists. Runs in background.
    pub fn rollback_textures(&mut self) {
        let mods: Vec<ModInfo> = self
            .all_mods
            .iter()
            .filter(|m| !self.is_official_mod(m))
            .cloned()
            .collect();
        let (tx, rx) = channel();
        rollback_dds_async(dirs_from_mods(&mods), false, tx);
        self.optimizer.rollback_rx = Some(rx);
        self.status_message = tr!("Откат текстур...", "Rolling back textures...", "正在回滚纹理...").to_string();
    }

    /// O1: rolls back only the mods ticked on the tab; other mods' DDS stay.
    pub fn rollback_picked_textures(&mut self) {
        let (tx, rx) = channel();
        rollback_dds_async(self.optimizer_target_dirs(), true, tx);
        self.optimizer.rollback_rx = Some(rx);
        self.status_message = tr!("Откат текстур...", "Rolling back textures...", "正在回滚纹理...").to_string();
    }

    /// Counts the textures of every mod in the background when the list to pick from is on
    /// screen and there is no count yet, or it is out of date.
    pub fn refresh_texture_picker(&mut self) {
        let max_size = self.optimizer.max_size;
        let picker = &self.optimizer.picker;
        let fresh = picker.mods.is_some() && !picker.stale && picker.counted_for == max_size;
        if fresh || picker.counting() || self.optimizer_busy() || self.is_rescanning() {
            return;
        }
        let mods: Vec<(String, PathBuf)> = self
            .optimizable_mods()
            .into_iter()
            .map(|m| (m.package_id.to_lowercase(), m.dir_path))
            .collect();
        let rx = self.spawn_task(move || crate::optimizer::textures_by_mod(&mods, max_size.pixels()));
        let picker = &mut self.optimizer.picker;
        picker.rx = Some(rx);
        picker.stale = false;
        picker.counted_for = max_size;
    }

    pub(crate) fn poll_texture_picker(&mut self) {
        let picker = &mut self.optimizer.picker;
        match take_finished(&mut picker.rx) {
            Some(Ok(mods)) => {
                // Done in the meantime, or gone: nothing to tick any more.
                let show_ready = picker.show_ready;
                let left = |m: &&crate::optimizer::ModTextures| if show_ready { m.ready } else { m.to_convert } > 0;
                let ids: std::collections::HashSet<_> = mods.iter().filter(left).map(|m| m.id.as_str()).collect();
                picker.picked.retain(|id| ids.contains(id.as_str()));
                picker.mods = Some(mods);
            }
            Some(Err(TaskLost)) => {
                picker.mods.get_or_insert_default();
                self.status_message = task_lost();
            }
            None => {}
        }
    }

    /// Whether a background optimizer task (scan, rollback, conversion) is running.
    pub fn optimizer_busy(&self) -> bool {
        self.optimizer.is_running
            || self.optimizer.scan_rx.is_some()
            || self.optimizer.rollback_rx.is_some()
            || self.legacy_rx.is_some()
            || matches!(self.pending_question, Some(PendingQuestion::LegacyDds(_)))
    }

    pub(super) fn poll_optimizer_tasks(&mut self) {
        self.poll_orientation_fix();
        self.poll_texture_picker();
        match take_finished(&mut self.optimizer.scan_rx) {
            Some(Ok(s)) => {
                self.status_message = tr!(
                    "Будет сконвертировано: {} | уже готово: {} | чужих DDS (не трогаются): {}",
                    "To convert: {} | already done: {} | author DDS (left alone): {}",
                    "待转换：{} | 已完成：{} | 作者自带 DDS（不处理）：{}",
                    s.to_convert,
                    s.up_to_date,
                    s.foreign_dds
                );
                if s.same_name > 0 {
                    self.status_message.push_str(&fmt(
                        self.i18n.get(TranslationKey::OptSameNameSkipped),
                        &[&s.same_name.to_string()],
                    ));
                }
                // O2: video memory estimate. Not on 1.7: the game compresses textures to BC7
                // itself there, so DDS only speed up loading.
                if s.pixels > 0 {
                    let mb = |b: u64| (b as f64 / 1_048_576.0).round().to_string();
                    if self.steam_paths.engine != crate::game_install::GameEngine::Waylith {
                        let (plain, dds) = s.vram_estimate();
                        self.status_message.push_str(&fmt(
                            self.i18n.get(TranslationKey::OptVramEstimate),
                            &[&mb(plain), &mb(dds)],
                        ));
                    }
                    let saved = s.vram_saved_by_limit();
                    if saved > 0 {
                        self.status_message
                            .push_str(&fmt(self.i18n.get(TranslationKey::OptVramSavedByLimit), &[&mb(saved)]));
                    }
                }
            }
            Some(Err(TaskLost)) => self.status_message = task_lost(),
            None => {}
        }
        match take_finished(&mut self.optimizer.rollback_rx) {
            Some(Ok(res)) => {
                self.status_message = tr!(
                    "Откат: удалено .dds: {} | восстановлено исходников из бэкапа: {} | ошибок: {}",
                    "Rollback: .dds removed: {} | sources restored from backup: {} | errors: {}",
                    "回滚：已删除 .dds：{} | 已从备份恢复源文件：{} | 错误：{}",
                    res.removed,
                    res.restored,
                    res.errors
                );
                // Count again what is left on disk (normally nothing).
                self.rescan_mods_keep_status();
                self.trigger_vram_check();
                if !res.unlogged.is_empty() {
                    self.pending_question = Some(PendingQuestion::LegacyDds(res.unlogged));
                }
            }
            Some(Err(TaskLost)) => {
                self.status_message = task_lost();
                self.rescan_mods_keep_status();
            }
            None => {}
        }
        self.poll_vram_check();
    }

    /// Deletes the DDS files the user agreed to remove after a rollback (background).
    pub(super) fn delete_unlogged_dds(&mut self, paths: Vec<PathBuf>) {
        self.status_message = tr!("Удаление DDS...", "Deleting DDS...", "正在删除 DDS...").to_string();
        self.legacy_rx = Some(self.spawn_task(move || {
            let (removed, errors) = crate::optimizer::delete_files(&paths);
            tr!(
                "Удалено DDS не из журнала: {} | ошибок: {}",
                "Unlogged DDS deleted: {} | errors: {}",
                "已删除未记录的 DDS：{} | 错误：{}",
                removed,
                errors
            )
        }));
    }

    pub fn check_vram_and_launch(&mut self) {
        if self.optimizer.vram_report.is_none() && self.optimizer.vram_rx.is_none() {
            self.trigger_vram_check();
        }
        while let Some(rx) = &self.optimizer.vram_rx {
            match rx.recv_timeout(std::time::Duration::from_millis(150)) {
                Ok(Ok((report, updated_cache))) => {
                    for (dir, mtime, bytes) in updated_cache {
                        self.optimizer.vram_cache.insert(dir, (mtime, bytes));
                    }
                    self.optimizer.vram_rx = None;
                    if self.optimizer.vram_recheck {
                        self.optimizer.vram_recheck = false;
                        self.trigger_vram_check();
                        continue;
                    }
                    self.optimizer.vram_report = Some(report);
                    break;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    self.optimizer.launch_after_vram_check = true;
                    self.status_message = self.i18n.get(TranslationKey::VramCheckingBeforeLaunch).to_string();
                    return;
                }
                Ok(Err(())) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    self.optimizer.launch_after_vram_check = true;
                    self.fail_vram_check();
                    return;
                }
            }
        }
        self.finish_vram_check_and_launch();
    }

    /// The VRAM check broke down: it is only a warning, so a waiting "Play" goes ahead.
    pub(super) fn fail_vram_check(&mut self) {
        self.optimizer.vram_rx = None;
        self.optimizer.vram_recheck = false;
        self.optimizer.vram_report = None;
        if std::mem::take(&mut self.optimizer.launch_after_vram_check) {
            self.launch_game_now();
        }
    }

    pub(super) fn finish_vram_check_and_launch(&mut self) {
        self.optimizer.launch_after_vram_check = false;
        // What the game really took last time with these mods beats the estimate (1.6).
        let report = self.optimizer.vram_report.as_ref().map(|estimate| {
            self.analyzer
                .companion_report
                .as_ref()
                .and_then(|r| r.measured_vram(estimate, &self.active_mods))
                .unwrap_or_else(|| estimate.clone())
        });
        if let Some(report) = report.filter(crate::optimizer::VramReport::is_critical) {
            self.pending_question = Some(PendingQuestion::VramWarning {
                estimated_bytes: report.estimated_used_bytes,
                total_vram_bytes: report.total_vram_bytes,
                heavy_mods: report.heavy_mods,
                measured: report.measured,
            });
            return;
        }
        self.launch_game_now();
    }

    /// Triggers a background evaluation of active mod texture VRAM vs GPU capacity (V2).
    pub fn trigger_vram_check(&mut self) {
        self.optimizer.vram_report = None;
        if self.optimizer.vram_rx.is_some() {
            self.optimizer.vram_recheck = true;
            return;
        }
        let active_mods: Vec<(String, PathBuf)> = self
            .active_mods
            .iter()
            .filter_map(|id| self.find_mod(id))
            .filter(|m| !self.is_official_mod(m))
            .map(|m| (m.name.clone(), m.dir_path.clone()))
            .collect();

        // For `IfModActive` in loadFolders.xml: the game asks without `_steam`.
        let active_ids: std::collections::HashSet<String> = self
            .active_mods
            .iter()
            .map(|id| {
                let id = id.trim().to_lowercase();
                id.strip_suffix("_steam").map_or(id.clone(), str::to_string)
            })
            .collect();
        let engine = self.steam_paths.engine;
        let version = self.steam_paths.game_version.clone();
        let cache = self.optimizer.vram_cache.clone();
        // The game's Prefs.xml lives next to the ModsConfig.xml it reads.
        let config_dir = self
            .mods_config_path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf);
        self.optimizer.vram_rx = Some(self.spawn_task(move || {
            let game_compresses = crate::optimizer::game_compresses_textures(config_dir.as_deref());
            let (tx, rx) = channel();
            crate::optimizer::check_vram_async(active_mods, active_ids, engine, version, game_compresses, cache, tx);
            rx.recv().map_err(|_| ())
        }));
    }

    pub(super) fn poll_vram_check(&mut self) {
        let Some(rx) = &self.optimizer.vram_rx else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok((report, updated_cache))) => {
                for (dir, mtime, bytes) in updated_cache {
                    self.optimizer.vram_cache.insert(dir, (mtime, bytes));
                }
                self.optimizer.vram_rx = None;
                if self.optimizer.vram_recheck {
                    self.optimizer.vram_recheck = false;
                    self.trigger_vram_check();
                    return;
                }
                self.optimizer.vram_report = Some(report);
                if std::mem::take(&mut self.optimizer.launch_after_vram_check) {
                    self.finish_vram_check_and_launch();
                }
            }
            Ok(Err(())) => self.fail_vram_check(),
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.fail_vram_check(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_that_ended_is_not_running() {
        let mut app = App::build(None);
        let ends = [
            Some(OptimizationMsg::Done(Default::default())),
            Some(OptimizationMsg::Cancelled),
            None,
        ];
        for end in ends {
            let (tx, rx) = channel();
            app.optimizer.rx = Some(rx);
            app.optimizer.is_running = true;
            app.poll_optimizer_run();
            assert!(app.optimizer.rx.is_some() && app.optimizer_busy(), "still running");
            // The sender outlives the last message, or goes without one.
            let tx = end.and_then(|msg| tx.send(msg).ok().map(|()| tx));
            app.poll_optimizer_run();
            assert!(app.optimizer.rx.is_none() && !app.optimizer_busy());
            drop(tx);
        }
    }

    #[test]
    fn broken_optimizer_jobs_are_over() {
        let mut app = App::build(None);
        app.optimizer.is_running = true;
        app.optimizer.orient_rx = Some(channel().1);
        app.optimizer.scan_rx = Some(channel().1);
        app.optimizer.rollback_rx = Some(channel().1);
        app.poll_optimizer_tasks();
        assert!(app.optimizer.orient_rx.is_none() && !app.optimizer_busy());
    }
}
