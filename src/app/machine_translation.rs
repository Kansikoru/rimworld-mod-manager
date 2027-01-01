//! Translating mods on this computer: its models, the mods ticked for it, and the work itself.

use super::*;
use crate::translator::{models, pack, Missing, Step, Work};

/// The languages mods are written in, the usual first.
const SOURCES: [&str; 5] = ["en", "zh", "ja", "ko", "ru"];

#[derive(Default)]
pub struct MachineTranslation {
    pub query: String,
    /// The words not to translate, by commas; `None`: not read yet.
    words: Option<String>,
    /// Only mods without the chosen language, or all of them.
    pub listed: ListedMods,
    /// Package IDs in lower case.
    pub ticked: HashSet<String>,
    /// The row clicked last: Shift+click ticks everything from it on.
    pub last_clicked: Option<String>,
    /// Rows being ticked by holding the button and sweeping over them.
    pub sweep: Option<ModSweep>,
    /// What is in the mod with the translations; `None`: to be read again.
    pub(super) made: Option<Arc<Vec<Made>>>,
    /// Texts without a translation; counted in the background.
    missing: Arc<Missing>,
    /// The language and the mods they were counted for.
    counted_for: Option<(String, Vec<String>)>,
    counting: Option<Receiver<Missing>>,
    download: Option<Download>,
    job: Option<Job>,
    pub problems: Vec<String>,
    /// The mod is new: it is turned on as soon as the scan finds it.
    turn_on: bool,
}

/// The translation of one mod: of so many texts so many are translated.
pub struct Made {
    pub id: String,
    pub language: String,
    pub done: usize,
    pub all: usize,
    /// What was left as it is.
    pub names: Vec<String>,
}

struct Download {
    rx: Receiver<Result<(), String>>,
    progress: Arc<models::Progress>,
    stop: Arc<AtomicBool>,
    from: &'static str,
}

/// The translation that is going on.
pub struct Job {
    rx: Receiver<Step>,
    stop: Arc<AtomicBool>,
    /// The number of the mod it is at, and of all.
    pub mods: (usize, usize),
    /// The texts of that mod: done, all.
    pub texts: (usize, usize),
    pub name: String,
    translated: usize,
}

impl App {
    /// The code of the chosen language for the models: "ru", "pt".
    pub fn machine_code(&self) -> String {
        let code = self.translations.target_lang.code().to_lowercase();
        code.split('-').next().unwrap_or_default().to_string()
    }

    /// The languages a mod may be translated from, and whether everything for it is downloaded.
    pub fn machine_sources(&self) -> Vec<(&'static str, bool)> {
        let (folder, to) = (models::folder(), self.machine_code());
        let there = |from: &str| {
            models::pairs(from, &to)
                .iter()
                .all(|pair| models::installed(&folder, pair))
        };
        let sources = SOURCES.into_iter().filter(|from| *from != to);
        sources.map(|from| (from, there(from))).collect()
    }

    /// How much the language's own model takes on the disk; the one from English, which the others
    /// go through too, is counted only with English.
    pub fn model_size(&self, from: &str) -> Option<u64> {
        models::size(&models::folder(), models::pairs(from, &self.machine_code()).first()?)
    }

    pub fn remove_model(&mut self, from: &str) {
        if self.machine.download.is_some() || self.machine.job.is_some() {
            return;
        }
        let pairs = models::pairs(from, &self.machine_code());
        let Some(pair) = pairs.first() else { return };
        self.status_message = match models::remove(&models::folder(), pair) {
            Ok(()) => tr!("Язык удалён", "The language is deleted", "语言已删除").to_string(),
            Err(e) => e,
        };
    }

    pub fn download_model(&mut self, from: &'static str) {
        if self.machine.download.is_some() {
            return;
        }
        let (progress, stop) = (Arc::new(models::Progress::default()), Arc::new(AtomicBool::new(false)));
        let (folder, pairs) = (models::folder(), models::pairs(from, &self.machine_code()));
        let (told, stopped) = (progress.clone(), stop.clone());
        let rx = self.spawn_task(move || {
            let mut missing = pairs.iter().filter(|pair| !models::installed(&folder, pair));
            missing.try_for_each(|pair| models::download(&folder, pair, &told, &stopped))
        });
        self.machine.download = Some(Download {
            rx,
            progress,
            stop,
            from,
        });
    }

    /// From which language a model is being downloaded, and the bytes: come, all.
    pub fn model_download(&self) -> Option<(&'static str, u64, u64)> {
        let d = self.machine.download.as_ref()?;
        let bytes = |n: &std::sync::atomic::AtomicU64| n.load(Ordering::Relaxed);
        Some((d.from, bytes(&d.progress.done), bytes(&d.progress.total)))
    }

    pub fn stop_model_download(&self) {
        if let Some(d) = &self.machine.download {
            d.stop.store(true, Ordering::Relaxed);
        }
    }

    fn machine_root(&self) -> Option<PathBuf> {
        Some(pack::root(&self.game_mods_dir()?))
    }

    /// The translations made here, into any language.
    pub fn machine_made(&mut self) -> Arc<Vec<Made>> {
        if self.machine.made.is_none() {
            self.machine.counted_for = None;
            let all = self.machine_root().map(|root| pack::all(&root)).unwrap_or_default();
            let made = |m: pack::ModTranslation| Made {
                done: m.done(),
                all: m.lines.len(),
                id: m.id.to_lowercase(),
                language: m.language,
                names: m.names,
            };
            self.machine.made = Some(Arc::new(all.into_iter().map(made).collect()));
        }
        self.machine.made.clone().unwrap_or_default()
    }

    /// How many texts of the active mods have no translation: new ones in the mods translated here,
    /// and ones the translations by others leave out. Starts the counting when something has changed; until it is done, the last answer.
    pub fn machine_missing(&mut self) -> Arc<Missing> {
        if let Some(found) = take_finished(&mut self.machine.counting) {
            self.machine.missing = Arc::new(found.unwrap_or_default());
        }
        let made = self.machine_made();
        let now = (self.machine_code(), self.active_mods.clone());
        let busy = self.machine.counting.is_some() || self.machine.job.is_some() || self.rescan_rx.is_some();
        if !busy && self.machine.counted_for.as_ref() != Some(&now) {
            self.machine.counted_for = Some(now);
            let language = self.translations.target_lang.game_folder();
            let made: HashSet<&str> = made
                .iter()
                .filter(|m| m.language == language)
                .map(|m| m.id.as_str())
                .collect();
            let ids: HashSet<String> = self
                .mods_to_translate(false)
                .into_iter()
                .map(|(m, has)| (m.package_id.to_lowercase(), has))
                .filter(|(id, has)| {
                    matches!(has, Some(Translated::BuiltIn | Translated::Installed))
                        || made.contains(crate::mod_content::plain_id(id).as_str())
                })
                .map(|(id, _)| id)
                .collect();
            self.machine.missing = Arc::default();
            let root = self.machine_root();
            if let Some(root) = root.filter(|_| !ids.is_empty()) {
                let work = self.machine_work(root, &ids);
                self.machine.counting = Some(self.spawn_task(move || crate::translator::missing(&work)));
            }
        }
        self.machine.missing.clone()
    }

    pub fn machine_words(&mut self) -> &mut String {
        let read = || std::fs::read_to_string(models::words_file()).unwrap_or_default();
        self.machine.words.get_or_insert_with(read)
    }

    pub fn save_machine_words(&mut self) {
        let words = self.machine_words().clone();
        if let Err(e) = crate::fs_util::write_atomic(&models::words_file(), words) {
            self.status_message = format!("{}: {e}", models::words_file().display());
        }
    }

    pub fn is_machine_translating(&self) -> bool {
        self.machine.job.is_some()
    }

    pub fn machine_job(&self) -> Option<&Job> {
        self.machine.job.as_ref()
    }

    pub fn stop_machine_translation(&self) {
        if let Some(job) = &self.machine.job {
            job.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Translates the ticked mods; what was translated before and hasn't changed is left as it is.
    pub fn start_machine_translation(&mut self) {
        if self.machine.job.is_some() {
            return;
        }
        let Some(root) = self.machine_root() else {
            self.status_message = tr!(
                "Не найдена папка Mods: укажите папку игры в Настройках",
                "The Mods folder isn't found: set the game folder in Settings",
                "未找到 Mods 文件夹：请在设置中指定游戏文件夹"
            )
            .to_string();
            return;
        };
        let ticked = self.machine.ticked.clone();
        let work = self.machine_work(root, &ticked);
        if work.mods.is_empty() {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let (tx, rx) = channel();
        self.machine.problems.clear();
        self.machine.job = Some(Job {
            rx,
            stop,
            mods: (0, work.mods.len()),
            texts: (0, 0),
            name: String::new(),
            translated: 0,
        });
        let ctx = self.repaint_ctx.clone();
        std::thread::spawn(move || {
            let _repaint = repaint_on_drop(ctx);
            let tx = std::sync::Mutex::new(tx);
            crate::translator::run(&work, &stopped, &|step| {
                if let Ok(tx) = tx.lock() {
                    let _ = tx.send(step);
                }
            });
        });
    }

    /// The mods with these IDs (in lower case) and everything their texts are read with.
    fn machine_work(&mut self, root: PathBuf, ids: &HashSet<String>) -> Work {
        let words = self
            .machine_words()
            .split([',', '\n'])
            .map(|word| word.trim().to_string());
        let words = words.filter(|word| word.len() > 1).collect();
        let mut seen = HashSet::new();
        let mods: Vec<ModInfo> = self
            .all_mods
            .iter()
            .filter(|m| ids.contains(&m.package_id.to_lowercase()))
            // Conditions in LoadFolders.xml name a mod without the game's `_steam`.
            .map(|m| {
                let plain = crate::mod_content::plain_id(&m.package_id);
                let same = plain.eq_ignore_ascii_case(&m.package_id);
                ModInfo {
                    package_id: if same { m.package_id.clone() } else { plain },
                    ..m.clone()
                }
            })
            .filter(|m| seen.insert(m.package_id.to_lowercase()))
            .collect();
        let on = crate::mod_content::plain_ids(&self.active_mods);
        let around = self
            .all_mods
            .iter()
            .filter(|m| crate::translator::is_game(m) || on.contains(&crate::mod_content::plain_id(&m.package_id)));
        Work {
            around: around.cloned().collect(),
            active: self.active_mods.clone(),
            version: self.steam_paths.game_version.clone(),
            language: self.translations.target_lang.game_folder().to_string(),
            code: self.machine_code(),
            models: models::folder(),
            root,
            words,
            // Half of the processor: the window and the game go on, and more gives little.
            threads: (crate::optimizer::total_system_threads() / 2).max(1),
            mods,
        }
    }

    /// The translations of these mods go to the Recycle Bin; several, after a question.
    pub fn remove_machine_translations(&mut self, ids: Vec<String>) {
        if ids.len() > 1 {
            self.pending_question = Some(PendingQuestion::RemoveTranslations(ids));
        } else {
            self.remove_translations_asked(&ids);
        }
    }

    pub(super) fn remove_translations_asked(&mut self, ids: &[String]) {
        let Some(root) = self.machine_root() else { return };
        let language = self.translations.target_lang.game_folder();
        let trash = crate::cleaner::move_mod_dir_to_trash;
        let problems: Vec<String> = ids
            .iter()
            .filter_map(|id| pack::remove(&root, id, language, &trash).err())
            .collect();
        self.status_message = if problems.is_empty() {
            tr!(
                "Переводов перемещено в Корзину: {}",
                "Translations moved to the Recycle Bin: {}",
                "已移至回收站的翻译：{}",
                ids.len()
            )
        } else {
            problems.join(" | ")
        };
        self.machine.ticked.retain(|id| !ids.contains(id));
        self.machine.made = None;
    }

    /// The folder with the language files of a translation, to put them right by hand.
    pub fn machine_folder(&self, id: &str) -> Option<PathBuf> {
        let language = self.translations.target_lang.game_folder();
        Some(pack::language_dir(&self.machine_root()?, id, language))
    }

    pub(super) fn poll_machine_translation(&mut self, ctx: &egui::Context) {
        if let Some(d) = &self.machine.download {
            match d.rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(200));
                }
                answer => {
                    self.status_message = match answer.unwrap_or_else(|_| Err(task_lost())) {
                        Ok(()) => tr!("Переводчик скачан", "The translator is downloaded", "翻译器已下载").to_string(),
                        Err(e) => tr!(
                            "Переводчик не скачан: {}",
                            "The translator isn't downloaded: {}",
                            "翻译器未下载：{}",
                            e
                        ),
                    };
                    self.machine.download = None;
                }
            }
        }
        self.poll_machine_job(ctx);
        if self.machine.turn_on && self.rescan_rx.is_none() {
            self.machine.turn_on = false;
            if let Some(id) = self.find_mod(pack::PACKAGE_ID).map(|m| m.package_id.clone()) {
                self.put_before_its_mods(id);
                self.validate_deps();
            }
        }
    }

    /// Above the mods it translates: see `pack::write_about`.
    fn put_before_its_mods(&mut self, id: String) {
        let made: HashSet<String> = self
            .machine_made()
            .iter()
            .map(|m| crate::mod_content::plain_id(&m.id))
            .collect();
        self.active_mods.retain(|on| !on.eq_ignore_ascii_case(&id));
        let its = |on: &String| made.contains(&crate::mod_content::plain_id(on));
        let at = self.active_mods.iter().position(its).unwrap_or(self.active_mods.len());
        self.active_mods.insert(at, id);
    }

    fn poll_machine_job(&mut self, ctx: &egui::Context) {
        let Some(job) = &mut self.machine.job else { return };
        let over = loop {
            match job.rx.try_recv() {
                Ok(Step::Mod(name, texts)) => {
                    job.name = name;
                    job.mods.0 += 1;
                    job.texts = (0, texts);
                }
                Ok(Step::Texts(n)) => job.texts.0 += n,
                Ok(Step::Done(_, done, _)) => {
                    job.translated += done;
                    self.machine.made = None;
                }
                Ok(Step::Problem(why)) => self.machine.problems.push(why),
                Err(std::sync::mpsc::TryRecvError::Empty) => break false,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => break true,
            }
        };
        if !over {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        let (translated, stopped) = (job.translated, job.stop.load(Ordering::Relaxed));
        self.machine.job = None;
        if !stopped {
            self.machine.ticked.clear();
        }
        self.status_message = if translated == 0 && stopped {
            tr!("Перевод остановлен", "The translation is stopped", "翻译已停止").to_string()
        } else if translated == 0 && !self.machine.problems.is_empty() {
            tr!("Ничего не переведено", "Nothing is translated", "没有翻译任何内容").to_string()
        } else if translated == 0 {
            tr!(
                "Переводить нечего: у этих модов нет текстов без перевода",
                "Nothing to translate: these mods have no texts without a translation",
                "无需翻译：这些模组没有未翻译的文本"
            )
            .to_string()
        } else {
            self.machine.turn_on = true;
            tr!(
                "Переведено текстов: {}. Мод с переводом включён, сохраните список модов",
                "Texts translated: {}. The mod with the translation is on, save the mod list",
                "已翻译文本：{}。翻译模组已启用，请保存模组列表",
                translated
            )
        };
        self.rescan_mods_keep_status();
    }
}
