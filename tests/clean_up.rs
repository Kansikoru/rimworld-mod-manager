//! The program started to delete what an update has left (`self_update::remove_old`).

use std::process::Command;

#[test]
fn only_an_old_file_is_deleted() {
    let dir = std::env::temp_dir().join(format!("rwmm_clean_up_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, stays) in [("app.exe.old", false), ("app.exe", true)] {
        let file = dir.join(name);
        std::fs::write(&file, "a program").unwrap();
        let status = Command::new(env!("CARGO_BIN_EXE_rimworld-mod-manager"))
            .arg("--clean-up")
            .arg(&file)
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(file.exists(), stays, "{name}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
