//! Steam API work in a short-lived process of its own.
//!
//! Steam counts the process that started the Steam API as the running game, until that
//! process exits: `SteamAPI_Shutdown` doesn't change it. While the game "runs", Steam neither
//! removes the files of unsubscribed mods nor updates anything. So the manager never loads
//! the Steam API itself: it starts its own executable again with `HELPER_ARG`, which does one
//! job without a window and exits.
//!
//! The request is one line of JSON on the helper's stdin. The answers are lines on its stdout
//! that start with `MARK` (the Steam API library prints lines of its own there). Closing the
//! helper's stdin tells it to finish: to stop waiting for a download, or to let go of Steam
//! after an unsubscribe. A manager that was closed or killed does the same.

use super::{DownloadItem, DownloadOutcome, SteamDownloadProgress, UgcItem, UgcPageQuery};
use crate::i18n::{current_language, tr, I18n, Language};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The manager's only command line argument: be the helper.
pub const HELPER_ARG: &str = "--steam-helper";

const MARK: &str = "RWMM-STEAM:";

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
}

impl Job {
    /// Waits for queries inside the job, each of which may take its full time.
    fn silence_limit(&self) -> Duration {
        let queries = match self {
            Job::QueryPages { first, last, .. } => last.saturating_sub(*first) + 1,
            Job::Details { ids } => ids.len().div_ceil(super::UGC_PER_PAGE) as u32,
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
    job: Job,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Answer {
    Progress(SteamDownloadProgress),
    Count(u32),
    Subscribed(DownloadOutcome),
    Unsubscribed { done: Vec<u64>, left: Vec<u64> },
    Items(Vec<UgcItem>),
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

fn no_answer() -> String {
    tr!(
        "Процесс для работы со Steam не ответил",
        "The process that works with Steam did not answer",
        "与 Steam 通信的进程没有响应"
    )
    .to_string()
}

/// The answer in a line of the helper's output, if it has one.
fn parse_answer(line: &str) -> Option<Answer> {
    let at = line.find(MARK)?;
    serde_json::from_str(line[at + MARK.len()..].trim()).ok()
}

impl Helper {
    pub fn start(dll: &Path, job: Job) -> Result<Self, String> {
        Self::start_exe(&helper_exe()?, dll, job)
    }

    /// `start` with the manager's executable given (tests).
    pub fn start_exe(exe: &Path, dll: &Path, job: Job) -> Result<Self, String> {
        let silence_limit = job.silence_limit();
        let request = Request {
            dll: dll.to_path_buf(),
            language: match current_language() {
                Language::Russian => 0,
                Language::English => 1,
                Language::Chinese => 2,
            },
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
        if let Some(out) = child.stdout.take() {
            std::thread::spawn(move || {
                let mut out = BufReader::new(out);
                let mut buf = Vec::new();
                while out.read_until(b'\n', &mut buf).is_ok_and(|n| n > 0) {
                    if let Some(answer) = parse_answer(&String::from_utf8_lossy(&buf)) {
                        if tx.send(answer).is_err() {
                            // Nobody listens any more; the pipe is still read, so the helper
                            // can write what it has and exit.
                            let _ = std::io::copy(&mut out, &mut std::io::sink());
                            return;
                        }
                    }
                    buf.clear();
                }
            });
        }
        let mut helper = Self {
            child,
            stdin,
            answers,
            silence_limit,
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
                _ => return,
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Runs a job that has one answer and nothing to wait for after it.
pub(super) fn run(dll: &Path, job: Job) -> Result<Answer, String> {
    Helper::start(dll, job)?.result(None, |_| {})
}

// ----- The helper's side -----

fn say(answer: &Answer) {
    if let Ok(json) = serde_json::to_string(answer) {
        // On a line of its own, whatever the Steam API library left unfinished before it.
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(format!("\n{MARK}{json}\n").as_bytes());
        let _ = out.flush();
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
    };
    match result {
        Ok(Some(answer)) => say(&answer),
        Ok(None) => {}
        Err(e) => say(&Answer::Failed(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_found_among_the_librarys_own_output() {
        let count = format!("{MARK}{}\r\n", serde_json::to_string(&Answer::Count(7)).unwrap());
        assert_eq!(parse_answer(&count), Some(Answer::Count(7)));
        assert_eq!(
            parse_answer(&format!("[S_API] loading...{count}")),
            Some(Answer::Count(7))
        );
        assert_eq!(parse_answer("[S_API] SteamAPI_Init(): Loaded ok."), None);
        assert_eq!(parse_answer(&format!("{MARK}not json")), None);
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
