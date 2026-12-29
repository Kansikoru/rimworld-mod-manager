//! SteamCMD: its settings, the install / download job and the console window.

use super::*;

/// State of SteamCMD downloads and its window.
pub struct SteamCmdState {
    /// SteamCMD: download mods with it instead of the Steam client (Settings).
    pub enabled: bool,
    /// The user set the checkbox; until then it follows "SteamCMD is installed".
    pub enabled_set: bool,
    pub custom_dir: Option<PathBuf>,
    /// The last SteamCMD job (install or download) for its window; `rx` while it runs.
    pub job: Option<crate::steamcmd::Job>,
    pub(super) rx: Option<Receiver<crate::steamcmd::Msg>>,
    pub(super) kill: crate::steamcmd::KillSwitch,
    pub window: bool,
    /// The running job installs SteamCMD: once it's in place, downloads go through it.
    pub(super) fresh_install: bool,
    /// Names of the frozen mods the running job was asked for, too.
    pub(super) left_frozen: Vec<String>,
    /// The SteamCMD window shows the console (own commands) instead of the last download.
    pub console: bool,
    pub console_input: String,
}

impl App {
    /// The SteamCMD folder: picked in Settings, else next to the settings.
    pub fn steamcmd_dir(&self) -> PathBuf {
        self.steamcmd
            .custom_dir
            .clone()
            .unwrap_or_else(crate::steamcmd::default_dir)
    }

    /// Mods are downloaded with SteamCMD: turned on in Settings, or there is no Steam client.
    pub fn steamcmd_active(&self) -> bool {
        self.steamcmd.enabled || self.steam_paths.steam_path.is_none()
    }

    pub fn steamcmd_busy(&self) -> bool {
        self.steamcmd.rx.is_some()
    }

    /// Installs or updates SteamCMD (nothing to download).
    pub fn install_steamcmd(&mut self) {
        self.start_steamcmd_job(Vec::new());
    }

    /// Downloads Workshop items with SteamCMD in the background (installing it first if
    /// needed) and opens its window; the mods get links in the game's Mods folder. Frozen mods
    /// are left out: SteamCMD would put the new version in the place of theirs.
    pub fn start_steamcmd_job(&mut self, mut ids: Vec<String>) {
        if self.steamcmd_busy() {
            self.steamcmd.window = true;
            return;
        }
        ids.sort();
        ids.dedup();
        let asked = ids.clone();
        let frozen = self.take_out_frozen(&mut ids);
        for left in asked.iter().filter(|id| !ids.contains(id)) {
            self.workshop.requested.remove(left);
            self.translations.batch_subscribed.remove(left);
        }
        if !frozen.is_empty() && ids.is_empty() {
            self.status_message = frozen_left_text(&frozen);
            return;
        }
        let t = self.i18n;
        let mods_dir = self.game_mods_dir();
        if !ids.is_empty() && mods_dir.is_none() {
            self.status_message = t.get(TranslationKey::SteamCmdNoMods).to_string();
            return;
        }
        self.steamcmd.fresh_install = !crate::steamcmd::is_installed(&self.steamcmd_dir());
        self.steamcmd.console = false;
        self.status_message = if ids.is_empty() {
            t.get(TranslationKey::SteamCmdInstalling).to_string()
        } else {
            fmt(t.get(TranslationKey::SteamCmdDownloading), &[&ids.len().to_string()])
        };
        if !frozen.is_empty() {
            self.status_message = format!("{} | {}", self.status_message, frozen_left_text(&frozen));
        }
        self.steamcmd.left_frozen = frozen;
        self.run_steamcmd(crate::steamcmd::Job::new(&ids), move |dir, kill, tx, repaint| {
            crate::steamcmd::run_job(dir, &ids, mods_dir.as_deref(), kill, tx, repaint)
        });
    }

    /// Takes the frozen mods out of the Workshop items to download; returns their names.
    fn take_out_frozen(&self, ids: &mut Vec<String>) -> Vec<String> {
        let mut names = Vec::new();
        for m in self.all_mods.iter().filter(|m| m.frozen) {
            let id = changelog_id_of(m);
            let before = ids.len();
            ids.retain(|wanted| Some(wanted) != id.as_ref());
            if ids.len() < before {
                names.push(m.name.clone());
            }
        }
        names
    }

    /// Runs `work` on a thread of its own; `job` in the window shows what it sends.
    pub(super) fn run_steamcmd(
        &mut self,
        job: crate::steamcmd::Job,
        work: impl FnOnce(&Path, &crate::steamcmd::KillSwitch, &Sender<crate::steamcmd::Msg>, &dyn Fn()) + Send + 'static,
    ) {
        self.steamcmd.job = Some(job);
        self.steamcmd.window = true;
        let dir = self.steamcmd_dir();
        let (tx, rx) = channel();
        self.steamcmd.rx = Some(rx);
        // Each job has its own: a late stop of the last one doesn't reach the next.
        self.steamcmd.kill = Default::default();
        let kill = self.steamcmd.kill.clone();
        let ctx = self.repaint_ctx.clone();
        std::thread::spawn(move || {
            let _repaint = repaint_on_drop(ctx.clone());
            let tx = tx;
            let repaint = || {
                if let Some(ctx) = &ctx {
                    ctx.request_repaint();
                }
            };
            work(&dir, &kill, &tx, &repaint);
        });
    }

    pub fn stop_steamcmd(&mut self) {
        crate::steamcmd::stop(&self.steamcmd.kill);
    }

    /// Opens the SteamCMD window on its console.
    pub fn open_steamcmd_console(&mut self) {
        self.steamcmd.console = true;
        self.steamcmd.window = true;
    }

    /// Runs the console's commands (after an anonymous login) in the background.
    pub fn run_steamcmd_console(&mut self) {
        if self.steamcmd_busy() || self.steamcmd.console_input.trim().is_empty() {
            return;
        }
        let (args, dropped_login) = crate::steamcmd::console_args(&self.steamcmd.console_input);
        let mut job = crate::steamcmd::Job::new(&[]);
        if dropped_login {
            job.apply(crate::steamcmd::Msg::Line(
                self.i18n.get(TranslationKey::SteamCmdConsoleLogin).to_string(),
            ));
        }
        self.steamcmd.console = true;
        self.run_steamcmd(job, move |dir, kill, tx, repaint| {
            crate::steamcmd::run_console(dir, &args, kill, tx, repaint)
        });
    }

    pub(super) fn poll_steamcmd(&mut self) {
        let Some(rx) = &self.steamcmd.rx else { return };
        let Some(job) = self.steamcmd.job.as_mut() else {
            self.steamcmd.rx = None;
            return;
        };
        let (messages, lost) = drain(rx);
        for msg in messages {
            job.apply(msg);
        }
        if lost && !job.phase.is_finished() {
            job.phase = crate::steamcmd::Phase::Failed(task_lost());
        }
        if !job.phase.is_finished() {
            return;
        }
        let t = self.i18n;
        let (done, failed) = (job.finished_items(), job.failed_items());
        let status = match &job.phase {
            crate::steamcmd::Phase::Failed(e) => fmt(t.get(TranslationKey::SteamCmdFailed), &[e]),
            crate::steamcmd::Phase::Stopped => t.get(TranslationKey::SteamCmdStopped).to_string(),
            _ if job.items.is_empty() => t.get(TranslationKey::SteamCmdReady).to_string(),
            _ => job.done_text.clone().unwrap_or_else(|| {
                fmt(
                    t.get(TranslationKey::SteamCmdDone),
                    &[&done.to_string(), &failed.to_string()],
                )
            }),
        };
        // The game goes on loading the user's own copy of a mod: that one is as old as before.
        let done_ids: std::collections::HashSet<String> = job
            .items
            .iter()
            .filter(|i| i.state == crate::steamcmd::ItemState::Linked)
            .map(|i| i.id.clone())
            .collect();
        self.steamcmd.rx = None;
        // What failed may be asked for again.
        self.workshop.requested.clear();
        self.status_message = status;
        let frozen = std::mem::take(&mut self.steamcmd.left_frozen);
        if !frozen.is_empty() {
            self.status_message = format!("{} | {}", self.status_message, frozen_left_text(&frozen));
        }
        // Just installed: from now on every "Download" goes through SteamCMD (Settings can
        // turn it off again).
        if std::mem::take(&mut self.steamcmd.fresh_install)
            && !self.steamcmd.enabled
            && crate::steamcmd::is_installed(&self.steamcmd_dir())
        {
            self.steamcmd.enabled = true;
            self.status_message = format!("{} | {}", self.status_message, t.get(TranslationKey::SteamCmdNowOn));
        }
        if done > 0 {
            if let Some(report) = self.mod_updates.as_mut() {
                report.mods.retain(|_, u| !done_ids.contains(&u.workshop_id));
                if report.outdated_count() == 0 {
                    self.filter_updates = false;
                }
            }
            self.rescan_mods_keep_status();
        }
    }

    /// SC1: outdated mods SteamCMD can update — the ones in the game's Mods folder. Mods the
    /// Steam client keeps in its Workshop folder are left to Steam (a SteamCMD copy would
    /// give the mod twice).
    pub fn steamcmd_updatable_ids(&self) -> Vec<String> {
        let Some(report) = &self.mod_updates else {
            return Vec::new();
        };
        let mut ids: Vec<String> = report
            .mods
            .iter()
            .filter(|(pkg, u)| u.outdated && self.can_update_with_steamcmd(pkg))
            .map(|(_, u)| u.workshop_id.clone())
            .collect();
        ids.sort();
        ids.dedup();
        ids
    }

    /// The mod is on disk outside the Steam client's Workshop folder.
    pub fn can_update_with_steamcmd(&self, package_id: &str) -> bool {
        self.find_mod(package_id)
            .is_some_and(|m| m.origin != crate::models::ModOrigin::Workshop && !m.frozen)
    }
}

fn frozen_left_text(names: &[String]) -> String {
    tr!(
        "Заморожены и не скачаны: {}. Чтобы обновить, сначала разморозьте",
        "Frozen, so not downloaded: {}. Unfreeze first to update",
        "已冻结，未下载：{}。要更新请先解冻",
        names.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::steamcmd::{ItemState, Job, Msg, Phase};

    #[test]
    fn a_job_that_broke_down_has_failed() {
        let mut app = App::build(None);
        app.steamcmd.job = Some(Job::new(&["1".to_string()]));
        app.steamcmd.rx = Some(channel().1);
        app.poll_steamcmd();
        assert!(!app.steamcmd_busy());
        assert!(matches!(app.steamcmd.job.unwrap().phase, Phase::Failed(_)));
    }

    #[test]
    fn a_frozen_mod_is_never_downloaded_over() {
        let root = std::env::temp_dir().join(format!("rwmm_frozen_job_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut app = App::build(None);
        app.rescan_rx = None;
        app.steam_paths = Default::default();
        // One marked in the folder SteamCMD keeps it in, one a copy with a name of its own.
        for (folder, id) in [("111", "111"), ("Mod (frozen)", "222"), ("333", "333")] {
            let dir = root.join(folder);
            std::fs::create_dir_all(&dir).unwrap();
            let frozen = id != "333";
            if frozen {
                crate::freeze::mark_frozen(&dir, Some(id.into()), 1, false).unwrap();
            }
            app.all_mods.push(ModInfo {
                package_id: format!("mod.{id}"),
                name: format!("Mod {id}"),
                dir_path: dir,
                frozen,
                ..Default::default()
            });
        }
        app.rebuild_mod_index();
        let ids = |list: &[&str]| list.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        let mut wanted = ids(&["111", "222", "333", "444"]);
        assert_eq!(app.take_out_frozen(&mut wanted), ["Mod 111", "Mod 222"]);
        assert_eq!(wanted, ids(&["333", "444"]));

        app.start_steamcmd_job(ids(&["222", "111"]));
        assert!(!app.steamcmd_busy() && app.steamcmd.job.is_none(), "nothing starts");
        assert!(app.status_message.contains("Mod 111, Mod 222"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_own_copy_is_still_outdated_after_the_download() {
        let mut app = App::build(None);
        app.rescan_rx = None;
        let update = |id: &str| crate::mod_updates::ModUpdate {
            workshop_id: id.into(),
            outdated: true,
            estimated: false,
            newer_supports_game: false,
            remote_time: 0,
        };
        app.mod_updates = Some(crate::mod_updates::UpdateReport {
            mods: [
                ("own.copy".to_string(), update("1")),
                ("linked".to_string(), update("2")),
            ]
            .into(),
            ..Default::default()
        });
        app.steamcmd.job = Some(Job::new(&["1".to_string(), "2".to_string()]));
        let (tx, rx) = channel();
        app.steamcmd.rx = Some(rx);
        for msg in [
            Msg::Item("1".into(), ItemState::OwnCopy),
            Msg::Item("2".into(), ItemState::Linked),
            Msg::Phase(Phase::Done),
        ] {
            tx.send(msg).unwrap();
        }
        app.poll_steamcmd();
        let left: Vec<String> = app.mod_updates.unwrap().mods.into_keys().collect();
        assert_eq!(left, ["own.copy"]);
        assert!(app.steamcmd.rx.is_none());
    }
}
