//! The manager started as its own Steam helper: the request, the answer and the exit, without
//! Steam (the library it is told to load doesn't exist).

use rimworld_mod_manager::steam::helper::{no_answer, Helper, Job, HELPER_ARG};
use std::path::Path;
use std::time::{Duration, Instant};

const EXE: &str = env!("CARGO_BIN_EXE_rimworld-mod-manager");

#[test]
fn the_helper_answers_with_the_error_and_exits() {
    for job in [
        Job::Check,
        Job::Unsubscribe { ids: vec![1, 2] },
        Job::Details { ids: vec![3] },
    ] {
        let mut helper = Helper::start_exe(Path::new(EXE), Path::new("no_such_steam_api.dll"), job).unwrap();
        let error = helper.result(None, |_| {}).unwrap_err();
        // Not what the manager says by itself about a helper that died or fell silent: the
        // helper tried to load the library and told why it could not.
        let silent = rimworld_mod_manager::i18n::text(rimworld_mod_manager::i18n::TranslationKey::WsSteamNoAnswer);
        assert!(
            !error.is_empty() && error != no_answer() && error != silent,
            "expected the helper's own error about the library, got: {error:?}"
        );
        // Only the exit is timed: Windows may check a newly built program for seconds before
        // it first starts.
        let asked = Instant::now();
        drop(helper);
        assert!(
            asked.elapsed() < Duration::from_secs(8),
            "the helper was killed, not done"
        );
    }
}

#[test]
fn a_helper_without_a_request_exits() {
    let status = std::process::Command::new(EXE)
        .arg(HELPER_ARG)
        .stdin(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn a_program_that_is_no_helper_is_an_error() {
    assert!(Helper::start_exe(Path::new("no_such_program"), Path::new("x.dll"), Job::Check).is_err());
}
