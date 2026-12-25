//! Steam API work in a short-lived process of its own.
//!
//! Steam counts the process that started the Steam API as the running game, until that
//! process exits: `SteamAPI_Shutdown` doesn't change it. While the game "runs", Steam neither
//! removes the files of unsubscribed mods nor updates anything. So the manager never loads
//! the Steam API itself: it starts its own executable again with `HELPER_ARG`, which does one
//! job without a window and exits.
//!
//! The request is one line of JSON on the helper's stdin. The answers are lines of JSON in a
//! file the manager makes for this helper and reads while it grows: the Steam API library
//! prints to stdout whenever it likes, also in the middle of somebody else's line. The end of
//! stdout only tells that the helper is gone. Closing the
//! helper's stdin tells it to finish: to stop waiting for a download, or to let go of Steam
//! after an unsubscribe. A manager that was closed or killed does the same.

use super::{CollectionOutcome, DownloadItem, DownloadOutcome, SteamDownloadProgress, UgcItem, UgcPageQuery};
use crate::i18n::{current_language, tr, I18n, Language};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The manager's only command line argument: be the helper.
pub const HELPER_ARG: &str = "--steam-helper";

/// How often the manager looks for new answers.
const LOOK_EVERY: Duration = Duration::from_millis(20);

/// How long the helper may stay silent before it is given up on (plus the time of its queries).
const SILENCE_LIMIT: Duration = Duration::from_secs(60);

/// How long the helper may take to exit once its stdin is closed.
const EXIT_LIMIT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Job {
    /// Counts the subscriptions; changes nothing.
    Check,
    /// Unsubscribes, then keeps the Steam API until stdin is closed.
    Unsubscribe {
        ids: Vec<u64>,
    },
    /// Subscribes and follows the download until it is done, or stdin is closed.
    Subscribe {
        items: Vec<DownloadItem>,
    },
    QueryPages {
        query_type: i32,
        matching: i32,
        trend_days: u32,
        text: String,
        required_tags: Vec<String>,
        first: u32,
        last: u32,
    },
    Details {
        ids: Vec<u64>,
    },
    /// Reads the user's own collections; changes nothing.
    MyCollections,
    /// Adds items to a collection of the user's and takes others out of it.
    ChangeCollection {
        collection: u64,
        add: Vec<u64>,
        remove: Vec<u64>,
    },
}

impl Job {
    /// Waits for queries inside the job, each of which may take its full time.
    fn silence_limit(&self) -> Duration {
        let queries = match self {
            Job::QueryPages { first, last, .. } => last.saturating_sub(*first) + 1,
            Job::Details { ids } | Job::ChangeCollection { remove: ids, .. } => {
                ids.len().div_ceil(super::UGC_PER_PAGE) as u32
            }
            Job::MyCollections => 2,
            _ => 0,
        };
        SILENCE_LIMIT + super::UGC_QUERY_TIMEOUT * queries
    }
}

#[derive(Serialize, Deserialize)]
struct Request {
    dll: PathBuf,
    /// 0 Russian, 1 English, 2 Chinese: the language of the error messages.
    language: u8,
    /// The file the answers go to.
    answers: PathBuf,
    job: Job,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Answer {
    Progress(SteamDownloadProgress),
    Count(u32),
    Subscribed(DownloadOutcome),
    Unsubscribed { done: Vec<u64>, left: Vec<u64> },
    Items(Vec<UgcItem>),
    CollectionChanged(CollectionOutcome),
    Failed(String),
}

// ----- The manager's side -----

/// A running helper. Dropping it lets the helper finish and waits until it is gone, so
/// Steam sees the game as closed by then.
pub struct Helper {
    child: Child,
    stdin: Option<ChildStdin>,
    answers: Receiver<Answer>,
    silence_limit: Duration,
    /// Set once nothing more is to come.
    ended: Arc<AtomicBool>,
    /// Dropped (and so removed) after the process is gone.
    _file: AnswerFile,
}

/// The file with the answers; removed when dropped.
struct AnswerFile(PathBuf);

impl AnswerFile {
    /// A new file in the temporary folder, for this user only, and the file open for reading.
    fn create() -> std::io::Result<(Self, File)> {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        let path = std::env::temp_dir().join(format!(
            "rwmm-steam-{}-{}-{}.jsonl",
            std::process::id(),
            now.unwrap_or_default().as_nanos(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut options = std::fs::OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let file = options.open(&path)?;
        Ok((Self(path), file))
    }
}

impl Drop for AnswerFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The whole lines at the start of `buf` as answers; what isn't finished yet stays in it.
fn take_answers(buf: &mut Vec<u8>) -> Vec<Answer> {
    let Some(end) = buf.iter().rposition(|b| *b == b'\n') else {
        return Vec::new();
    };
    let lines: Vec<u8> = buf.drain(..=end).collect();
    lines
        .split(|b| *b == b'\n')
        .filter_map(|line| serde_json::from_slice(line).ok())
        .collect()
}

/// Passes the answers on as they come, until `ended` (and what was written by then) or nobody
/// listens any more.
fn follow_answers(mut file: impl Read, ended: &AtomicBool, tx: &Sender<Answer>) {
    let mut buf = Vec::new();
    loop {
        // Before reading: what was written before the end is still read.
        let last = ended.load(Ordering::Acquire);
        if file.read_to_end(&mut buf).is_err() {
            return;
        }
        for answer in take_answers(&mut buf) {
            if tx.send(answer).is_err() {
                return;
            }
        }
        if last {
            return;
        }
        std::thread::sleep(LOOK_EVERY);
    }
}

/// The executable that runs as the helper: this one (in unit tests, the program next to them).
fn helper_exe() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if cfg!(test) {
        let dir = exe.parent().and_then(Path::parent).unwrap_or(Path::new("."));
        return Ok(dir.join(format!("rimworld-mod-manager{}", std::env::consts::EXE_SUFFIX)));
    }
    Ok(exe)
}

/// The error when the process ended or fell silent without an answer.
pub fn no_answer() -> String {
    tr!(
        "Процесс для работы со Steam не ответил",
        "The process that works with Steam did not answer",
        "与 Steam 通信的进程没有响应"
    )
    .to_string()
}

impl Helper {
    pub fn start(dll: &Path, job: Job) -> Result<Self, String> {
        Self::start_exe(&helper_exe()?, dll, job)
    }

    /// `start` with the manager's executable given (tests).
    pub fn start_exe(exe: &Path, dll: &Path, job: Job) -> Result<Self, String> {
        let silence_limit = job.silence_limit();
        let (file, reader) = AnswerFile::create().map_err(|e| e.to_string())?;
        let request = Request {
            dll: dll.to_path_buf(),
            language: match current_language() {
                Language::Russian => 0,
                Language::English => 1,
                Language::Chinese => 2,
            },
            answers: file.0.clone(),
            job,
        };
        let mut line = serde_json::to_string(&request).map_err(|e| e.to_string())?;
        line.push('\n');

        let mut child = Command::new(exe)
            .arg(HELPER_ARG)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        let stdin = child.stdin.take();
        let (tx, answers) = channel();
        let ended = Arc::new(AtomicBool::new(false));
        let (stdout, gone) = (child.stdout.take(), ended.clone());
        std::thread::spawn(move || {
            // Read, or the library could block on a full pipe.
            if let Some(mut out) = stdout {
                let _ = std::io::copy(&mut out, &mut std::io::sink());
            }
            gone.store(true, Ordering::Release);
        });
        let until = ended.clone();
        std::thread::spawn(move || follow_answers(reader, &until, &tx));
        let mut helper = Self {
            child,
            stdin,
            answers,
            silence_limit,
            ended,
            _file: file,
        };
        let sent = match helper.stdin.as_mut() {
            Some(stdin) => stdin.write_all(line.as_bytes()).and_then(|()| stdin.flush()),
            None => Ok(()),
        };
        sent.map_err(|_| no_answer())?;
        Ok(helper)
    }

    /// The job's result; progress on the way goes to `on_progress`. A `stop` set meanwhile
    /// makes the helper finish early.
    pub fn result(
        &mut self,
        stop: Option<&AtomicBool>,
        mut on_progress: impl FnMut(SteamDownloadProgress),
    ) -> Result<Answer, String> {
        let mut heard = Instant::now();
        loop {
            if stop.is_some_and(|f| f.load(Ordering::Relaxed)) {
                self.stdin = None;
            }
            match self.answers.recv_timeout(Duration::from_millis(200)) {
                Ok(Answer::Progress(p)) => {
                    heard = Instant::now();
                    on_progress(p);
                }
                Ok(Answer::Failed(e)) => return Err(e),
                Ok(answer) => return Ok(answer),
                Err(RecvTimeoutError::Timeout) if heard.elapsed() < self.silence_limit => {}
                Err(RecvTimeoutError::Timeout) => {
                    let _ = self.child.kill();
                    return Err(no_answer());
                }
                Err(RecvTimeoutError::Disconnected) => return Err(no_answer()),
            }
        }
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        self.stdin = None;
        let asked = Instant::now();
        while asked.elapsed() < EXIT_LIMIT {
            match self.child.try_wait() {
                Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                _ => {
                    self.ended.store(true, Ordering::Release);
                    return;
                }
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.ended.store(true, Ordering::Release);
    }
}

/// Runs a job that has one answer and nothing to wait for after it.
pub(super) fn run(dll: &Path, job: Job) -> Result<Answer, String> {
    Helper::start(dll, job)?.result(None, |_| {})
}

// ----- The helper's side -----

/// One line, written at once (JSON has no line breaks of its own).
fn say(mut out: impl Write, answer: &Answer) {
    if let Ok(mut line) = serde_json::to_vec(answer) {
        line.push(b'\n');
        let _ = out.write_all(&line);
    }
}

/// The helper process: one request, its answers, exit.
pub fn helper_main() {
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line).is_err() {
        return;
    }
    let Ok(request) = serde_json::from_str::<Request>(&line) else {
        return;
    };
    // Only a file the manager has made.
    let Ok(out) = std::fs::OpenOptions::new().append(true).open(&request.answers) else {
        return;
    };
    let say = |answer: &Answer| say(&out, answer);
    I18n::new(match request.language {
        1 => Language::English,
        2 => Language::Chinese,
        _ => Language::Russian,
    });

    // Set once the manager closes its end (or is gone).
    let closed = Arc::new(AtomicBool::new(false));
    let seen = closed.clone();
    std::thread::spawn(move || {
        let _ = std::io::stdin().lock().read_to_end(&mut Vec::new());
        seen.store(true, Ordering::Relaxed);
    });

    let dll = &request.dll;
    let result = match &request.job {
        Job::Check => super::steam_api_check_here(dll).map(|n| Some(Answer::Count(n))),
        // Says its answer itself: the Steam API is kept after it.
        Job::Unsubscribe { ids } => super::unsubscribe_here(
            dll,
            ids,
            // A sign of life after each batch.
            || say(&Answer::Progress(SteamDownloadProgress::default())),
            |done, left| {
                say(&Answer::Unsubscribed { done, left });
                while !closed.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(50));
                }
            },
        )
        .map(|()| None),
        Job::Subscribe { items } => super::subscribe_here(dll, items, &closed, |p| say(&Answer::Progress(p)))
            .map(|outcome| Some(Answer::Subscribed(outcome))),
        Job::QueryPages {
            query_type,
            matching,
            trend_days,
            text,
            required_tags,
            first,
            last,
        } => {
            let query = UgcPageQuery {
                query_type: *query_type,
                matching: *matching,
                trend_days: *trend_days,
                text,
                required_tags: required_tags.iter().map(String::as_str).collect(),
            };
            super::ugc_query_pages_here(dll, &query, *first..=*last).map(|items| Some(Answer::Items(items)))
        }
        Job::Details { ids } => super::ugc_item_details_here(dll, ids).map(|items| Some(Answer::Items(items))),
        Job::MyCollections => super::my_collections_here(dll).map(|items| Some(Answer::Items(items))),
        Job::ChangeCollection {
            collection,
            add,
            remove,
        } => super::change_collection_here(dll, *collection, add, remove, &closed, |p| say(&Answer::Progress(p)))
            .map(|outcome| Some(Answer::CollectionChanged(outcome))),
    };
    match result {
        Ok(Some(answer)) => say(&answer),
        Ok(None) => {}
        Err(e) => say(&Answer::Failed(e)),
    }
    // The manager has it open and can still read it; this is for a manager that was killed.
    let _ = std::fs::remove_file(&request.answers);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Set for the test started again as a helper: the file its answers go to.
    const CHILD: &str = "RWMM_TEST_HELPER_ANSWERS";

    /// Not a test of its own: the process `garbage_on_stdout_breaks_no_answer` starts. It answers
    /// like the helper does while something else writes to stdout without end.
    #[test]
    fn answers_while_stdout_is_flooded() {
        let Some(path) = std::env::var_os(CHILD) else {
            return;
        };
        let out = std::fs::OpenOptions::new().append(true).open(path).unwrap();
        let noise = || {
            let mut stdout = std::io::stdout();
            let _ = stdout.write_all(b"[S_API] \xff{\"Count\":1}\n{\"Failed\":");
            let _ = stdout.flush();
        };
        std::thread::scope(|s| {
            s.spawn(|| (0..20_000).for_each(|_| noise()));
            for i in 0..200 {
                noise();
                say(&out, &Answer::Failed(format!("{i}\n{}", "\"{x}\" ".repeat(500))));
            }
        });
        say(&out, &Answer::Count(7));
    }

    #[test]
    fn garbage_on_stdout_breaks_no_answer() {
        let (file, reader) = AnswerFile::create().unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "--nocapture",
                "steam::helper::tests::answers_while_stdout_is_flooded",
            ])
            .env(CHILD, &file.0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let ended = AtomicBool::new(false);
        let (tx, rx) = channel();
        let noise = std::thread::scope(|s| {
            s.spawn(|| follow_answers(reader, &ended, &tx));
            let noise = std::io::copy(&mut stdout, &mut std::io::sink()).unwrap();
            ended.store(true, Ordering::Release);
            noise
        });
        assert!(child.wait().unwrap().success());
        assert!(noise > 100_000, "it was flooded: {noise}");
        let answers: Vec<Answer> = rx.try_iter().collect();
        assert_eq!(answers.len(), 201);
        for (i, answer) in answers[..200].iter().enumerate() {
            let start = format!("{i}\n\"{{x}}\"");
            assert!(
                matches!(answer, Answer::Failed(e) if e.starts_with(&start)),
                "{answer:?}"
            );
        }
        assert_eq!(answers[200], Answer::Count(7));
        let path = file.0.clone();
        assert!(path.is_file());
        drop(file);
        assert!(!path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn the_answers_are_for_this_user_only() {
        use std::os::unix::fs::PermissionsExt;
        let (file, _reader) = AnswerFile::create().unwrap();
        let mode = std::fs::metadata(&file.0).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn an_answer_that_is_half_there_is_waited_for() {
        let mut whole = Vec::new();
        say(&mut whole, &Answer::Count(1));
        say(&mut whole, &Answer::Failed("two\nlines".into()));
        let expected = [Answer::Count(1), Answer::Failed("two\nlines".into())];
        // Whatever the place it is cut at.
        for cut in 0..=whole.len() {
            let mut buf = whole[..cut].to_vec();
            let mut answers = take_answers(&mut buf);
            buf.extend_from_slice(&whole[cut..]);
            answers.extend(take_answers(&mut buf));
            assert_eq!(answers, expected, "{cut}");
            assert!(buf.is_empty());
        }
        // A broken line takes no other with it.
        let mut buf = b"{\"Count\":\nnot json\n".to_vec();
        buf.extend_from_slice(&whole);
        assert_eq!(take_answers(&mut buf), expected);
    }

    #[test]
    fn a_job_gets_the_time_its_queries_take() {
        let pages = Job::QueryPages {
            query_type: 1,
            matching: 2,
            trend_days: 0,
            text: String::new(),
            required_tags: Vec::new(),
            first: 1,
            last: 2,
        };
        let two_queries = SILENCE_LIMIT + super::super::UGC_QUERY_TIMEOUT * 2;
        assert_eq!(pages.silence_limit(), two_queries);
        assert_eq!(Job::Details { ids: vec![1; 51] }.silence_limit(), two_queries);
        assert_eq!(Job::Check.silence_limit(), SILENCE_LIMIT);
    }
}
