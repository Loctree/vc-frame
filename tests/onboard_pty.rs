//! Integration PTY proof for `vc-frame onboard`.
//! Cargo sets `CARGO_BIN_EXE_vc-frame` for integration tests.

use std::path::Path;
use std::process::Command;

#[test]
fn onboard_pty_script_covers_tui_keystrokes() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/onboard_pty.py");
    assert!(script.exists(), "missing {}", script.display());
    let bin = env!("CARGO_BIN_EXE_vc-frame");
    let status = Command::new("python3")
        .arg(&script)
        .env("VC_FRAME_BIN", bin)
        .status()
        .expect("python3 PTY harness");
    assert!(status.success(), "onboard PTY harness failed with {status}");
}
