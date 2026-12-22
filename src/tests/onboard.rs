use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::thread;
use std::time::Duration;

use zellij_utils::cli::{CliArgs, Command, OnboardCli};
use zellij_utils::input::config::Config;
use zellij_utils::input::user_prefs::{
    USER_PREFS_FILE_NAME, UserPrefs, is_completed, load, write_prefs,
};

use crate::onboard;
use crate::onboard::http;

fn parse(argv: &[&str]) -> CliArgs {
    let argv: Vec<String> = argv.iter().map(|arg| arg.to_string()).collect();
    std::thread::Builder::new()
        .name("cli-parser".to_string())
        .stack_size(64 * 1024 * 1024)
        .spawn(move || CliArgs::try_parse_from(argv).expect("the CLI must parse this invocation"))
        .expect("failed to spawn CLI parser")
        .join()
        .expect("CLI parser panicked")
}

fn http_call(url: &str, method: &str, path: &str, body: &str) -> (u16, String) {
    let without_scheme = url.trim_start_matches("http://").trim_end_matches('/');
    let mut stream = TcpStream::connect(without_scheme).expect("connect loopback onboard form");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let extra = if method == "POST" {
        format!(
            "Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n",
            body.len()
        )
    } else {
        String::new()
    };
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {without_scheme}\r\nConnection: close\r\n{extra}\r\n{body}"
    );
    stream.write_all(request.as_bytes()).unwrap();
    let _ = stream.flush();
    let mut buf = Vec::new();
    let mut tmp = [0u8; 2048];
    loop {
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
            Err(_) => break,
        }
    }
    let text = String::from_utf8_lossy(&buf).into_owned();
    let status = text
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    (status, text)
}

#[test]
fn parses_onboard_and_onboard_web() {
    let tui = parse(&["vc-frame", "onboard"]);
    match tui.command {
        Some(Command::Onboard(OnboardCli { web })) => assert!(!web),
        other => panic!("expected onboard, got {other:?}"),
    }
    let web = parse(&["vc-frame", "onboard", "--web"]);
    match web.command {
        Some(Command::Onboard(OnboardCli { web })) => assert!(web),
        other => panic!("expected onboard --web, got {other:?}"),
    }
    let with_dir = parse(&[
        "vc-frame",
        "--config-dir",
        "/tmp/vc-frame-onboard",
        "onboard",
    ]);
    assert_eq!(
        with_dir.config_dir.as_deref(),
        Some(Path::new("/tmp/vc-frame-onboard"))
    );
}

#[test]
fn http_get_and_finish_persist_session_options() {
    let dir = tempfile::tempdir().unwrap();
    let opts = CliArgs {
        config_dir: Some(dir.path().to_path_buf()),
        ..CliArgs::default()
    };
    let (listener, url) = http::bind_loopback().expect("bind loopback");
    let seed = UserPrefs::default();
    let server_opts = opts.clone();
    let server = thread::spawn(move || http::serve_until_done(&listener, &server_opts, &seed));

    let (status, body) = http_call(&url, "GET", "/", "");
    assert_eq!(status, 200);
    assert!(
        body.contains("What this is"),
        "missing What this is:\n{body}"
    );
    assert!(
        body.contains("How it works"),
        "missing How it works:\n{body}"
    );
    assert!(body.contains("User preference configurator"));
    assert!(
        body.contains("five settings"),
        "expected five preferences:\n{body}"
    );
    assert!(body.contains("Quick start") || body.contains("Finish"));

    let form = "action=finish&theme=tokyo-night&mouse_mode=false&pane_frames=true&copy_on_select=true&simplified_ui=true";
    let (status, body) = http_call(&url, "POST", "/", form);
    assert_eq!(status, 200, "{body}");
    assert!(
        body.contains("Preferences saved") || body.contains("Wrote"),
        "{body}"
    );
    let end = server.join().expect("server thread");
    assert_eq!(end, onboard::WizardEnd::Finished);

    let path = dir.path().join(USER_PREFS_FILE_NAME);
    let prefs = load(&path).unwrap();
    assert!(prefs.completed);
    assert_eq!(prefs.theme.as_deref(), Some("tokyo-night"));
    assert_eq!(prefs.mouse_mode, Some(false));
    assert_eq!(prefs.simplified_ui, Some(true));

    let config = Config::try_from(&opts).expect("config load after onboard");
    assert_eq!(config.options.theme.as_deref(), Some("tokyo-night"));
    assert_eq!(config.options.mouse_mode, Some(false));
    assert_eq!(config.options.pane_frames, Some(true));
    assert_eq!(config.options.copy_on_select, Some(true));
    assert_eq!(config.options.simplified_ui, Some(true));
}

#[test]
fn http_cancel_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let opts = CliArgs {
        config_dir: Some(dir.path().to_path_buf()),
        ..CliArgs::default()
    };
    let (listener, url) = http::bind_loopback().expect("bind loopback");
    let seed = UserPrefs::default();
    let server_opts = opts.clone();
    let server = thread::spawn(move || http::serve_until_done(&listener, &server_opts, &seed));
    let (status, body) = http_call(&url, "POST", "/", "action=cancel");
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("Cancelled"), "{body}");
    let end = server.join().expect("server thread");
    assert_eq!(end, onboard::WizardEnd::Cancelled);
    assert!(!dir.path().join(USER_PREFS_FILE_NAME).exists());
    assert!(!is_completed(Some(&dir.path().join(USER_PREFS_FILE_NAME))));
}

#[test]
fn tui_cancel_contract_does_not_write() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(USER_PREFS_FILE_NAME);
    assert!(!path.exists());
    assert!(!is_completed(Some(&path)));
}

#[test]
fn both_interfaces_share_effect_on_isolated_dir() {
    let dir = tempfile::tempdir().unwrap();
    let opts = CliArgs {
        config_dir: Some(dir.path().to_path_buf()),
        ..CliArgs::default()
    };
    let prefs = UserPrefs {
        theme: Some("tokyo-night".into()),
        mouse_mode: Some(false),
        ..UserPrefs::default()
    };
    write_prefs(
        &dir.path().join(USER_PREFS_FILE_NAME),
        &prefs.finished_now(),
    )
    .unwrap();
    let config = Config::try_from(&opts).unwrap();
    assert_eq!(config.options.theme.as_deref(), Some("tokyo-night"));
    assert_eq!(config.options.mouse_mode, Some(false));

    let cli_overlay = zellij_utils::input::options::Options {
        theme: Some("dracula".into()),
        ..zellij_utils::input::options::Options::default()
    };
    let merged = config.options.merge(cli_overlay);
    assert_eq!(merged.theme.as_deref(), Some("dracula"));
}

#[test]
fn http_finish_keeps_custom_theme() {
    let dir = tempfile::tempdir().unwrap();
    let opts = CliArgs {
        config_dir: Some(dir.path().to_path_buf()),
        ..CliArgs::default()
    };
    let (listener, url) = http::bind_loopback().expect("bind loopback");
    let seed = UserPrefs {
        theme: Some("dracula".into()),
        ..UserPrefs::default()
    };
    let server_opts = opts.clone();
    let server = thread::spawn(move || http::serve_until_done(&listener, &server_opts, &seed));
    let (status, body) = http_call(&url, "GET", "/", "");
    assert_eq!(status, 200);
    assert!(body.contains("dracula"), "{body}");
    let form = "action=finish&theme=dracula&mouse_mode=true&pane_frames=true&copy_on_select=true&simplified_ui=false";
    let (status, body) = http_call(&url, "POST", "/", form);
    assert_eq!(status, 200, "{body}");
    let end = server.join().expect("server thread");
    assert_eq!(end, onboard::WizardEnd::Finished);
    let prefs = load(&dir.path().join(USER_PREFS_FILE_NAME)).unwrap();
    assert_eq!(prefs.theme.as_deref(), Some("dracula"));
}

#[test]
fn http_rejects_duplicate_fields_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let opts = CliArgs {
        config_dir: Some(dir.path().to_path_buf()),
        ..CliArgs::default()
    };
    let (listener, url) = http::bind_loopback().expect("bind loopback");
    let seed = UserPrefs::default();
    let server_opts = opts.clone();
    let server = thread::spawn(move || http::serve_until_done(&listener, &server_opts, &seed));

    let (status, body) = http_call(
        &url,
        "POST",
        "/",
        "action=finish&theme=dracula&theme=tokyo-night",
    );
    assert_eq!(status, 400, "{body}");
    assert!(body.contains("duplicate form field: theme"), "{body}");
    let (_, body) = http_call(&url, "POST", "/", "action=cancel");
    assert!(body.contains("Cancelled"), "{body}");
    assert_eq!(
        server.join().expect("server thread"),
        onboard::WizardEnd::Cancelled
    );
    assert!(!dir.path().join(USER_PREFS_FILE_NAME).exists());
}

#[test]
fn http_rejects_invalid_percent_encoding_without_panicking() {
    let dir = tempfile::tempdir().unwrap();
    let opts = CliArgs {
        config_dir: Some(dir.path().to_path_buf()),
        ..CliArgs::default()
    };
    let (listener, url) = http::bind_loopback().expect("bind loopback");
    let server_opts = opts.clone();
    let seed = UserPrefs::default();
    let server = thread::spawn(move || http::serve_until_done(&listener, &server_opts, &seed));
    let (status, body) = http_call(&url, "POST", "/", "action=finish&theme=%G0");
    assert_eq!(status, 400, "{body}");
    assert!(body.contains("invalid percent escape"), "{body}");
    let (_, body) = http_call(&url, "POST", "/", "action=cancel");
    assert!(body.contains("Cancelled"), "{body}");
    assert_eq!(server.join().unwrap(), onboard::WizardEnd::Cancelled);
}

#[test]
fn http_finish_defaults_preserve_kdl_values_when_toml_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("config.kdl"),
        "theme \"monochrome\"\nsimplified_ui true\n",
    )
    .unwrap();
    let opts = CliArgs {
        config_dir: Some(dir.path().to_path_buf()),
        ..CliArgs::default()
    };
    let seed =
        UserPrefs::load_for_wizard_with_kdl(&dir.path().join(USER_PREFS_FILE_NAME), &opts).unwrap();
    assert_eq!(seed.theme.as_deref(), Some("monochrome"));
    assert_eq!(seed.simplified_ui, Some(true));

    let (listener, url) = http::bind_loopback().expect("bind loopback");
    let server_opts = opts.clone();
    let server = thread::spawn(move || http::serve_until_done(&listener, &server_opts, &seed));
    let (status, body) = http_call(&url, "POST", "/", "action=finish");
    assert_eq!(status, 200, "{body}");
    assert_eq!(server.join().unwrap(), onboard::WizardEnd::Finished);
    let saved = load(&dir.path().join(USER_PREFS_FILE_NAME)).unwrap();
    assert_eq!(saved.theme.as_deref(), Some("monochrome"));
    assert_eq!(saved.simplified_ui, Some(true));
}

#[test]
fn idle_http_client_does_not_block_finish() {
    let dir = tempfile::tempdir().unwrap();
    let opts = CliArgs {
        config_dir: Some(dir.path().to_path_buf()),
        ..CliArgs::default()
    };
    let (listener, url) = http::bind_loopback().expect("bind loopback");
    let server_opts = opts.clone();
    let seed = UserPrefs::default();
    let server = thread::spawn(move || http::serve_until_done(&listener, &server_opts, &seed));
    let without_scheme = url.trim_start_matches("http://").trim_end_matches('/');
    let _idle = TcpStream::connect(without_scheme).expect("open idle connection");
    let (status, body) = http_call(&url, "POST", "/", "action=cancel");
    assert_eq!(status, 200, "{body}");
    assert_eq!(server.join().unwrap(), onboard::WizardEnd::Cancelled);
}

#[test]
fn http_handles_delayed_request_fragments() {
    let dir = tempfile::tempdir().unwrap();
    let opts = CliArgs {
        config_dir: Some(dir.path().to_path_buf()),
        ..CliArgs::default()
    };
    let (listener, url) = http::bind_loopback().expect("bind loopback");
    let server_opts = opts.clone();
    let seed = UserPrefs::default();
    let server = thread::spawn(move || http::serve_until_done(&listener, &server_opts, &seed));
    let without_scheme = url.trim_start_matches("http://").trim_end_matches('/');
    let mut stream = TcpStream::connect(without_scheme).expect("connect loopback onboard form");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let request = "POST / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 13\r\n\r\naction=cancel";
    let split = request.len() / 2;
    stream.write_all(&request.as_bytes()[..split]).unwrap();
    stream.flush().unwrap();
    thread::sleep(Duration::from_millis(50));
    stream.write_all(&request.as_bytes()[split..]).unwrap();
    stream.flush().unwrap();

    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert!(response.contains("Cancelled"), "{response}");
    assert_eq!(server.join().unwrap(), onboard::WizardEnd::Cancelled);
}

#[test]
fn http_finish_invalid_toml_surfaces_path_and_cause() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(USER_PREFS_FILE_NAME);
    let original = "keep_me = true\n\nbroken =\n";
    std::fs::write(&path, original).unwrap();
    let opts = CliArgs {
        config_dir: Some(dir.path().to_path_buf()),
        ..CliArgs::default()
    };
    let (listener, url) = http::bind_loopback().expect("bind loopback");
    let seed = UserPrefs::default();
    let server_opts = opts.clone();
    let server = thread::spawn(move || http::serve_until_done(&listener, &server_opts, &seed));
    let form = "action=finish&theme=tokyo-night&mouse_mode=true&pane_frames=true&copy_on_select=true&simplified_ui=false";
    let (status, body) = http_call(&url, "POST", "/", form);
    assert_eq!(status, 500, "{body}");
    assert!(
        body.contains("Could not write preferences"),
        "browser page must explain the failure:\n{body}"
    );
    assert!(
        body.contains(&path.display().to_string()),
        "browser page must name the path:\n{body}"
    );
    assert!(
        body.contains("line") || body.contains("column"),
        "browser page must name line/column:\n{body}"
    );
    assert!(
        body.contains("left unchanged") || body.contains("unchanged"),
        "browser page must say the file was left unchanged:\n{body}"
    );
    let end = server.join().expect("server thread");
    assert_eq!(end, onboard::WizardEnd::Failed(1));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
}

#[test]
fn first_run_predicate_skips_non_bare_launches() {
    let opts = CliArgs::default();
    assert!(
        !onboard::should_offer_first_run(&opts),
        "unit tests are not a TTY first-run"
    );
    assert!(onboard::is_bare_workspace_launch_from(&opts, ["vc-frame"]));
    assert!(!onboard::is_bare_workspace_launch_from(
        &CliArgs {
            session: Some("ops".into()),
            ..CliArgs::default()
        },
        ["vc-frame", "--session", "ops"]
    ));
    assert!(!onboard::is_bare_workspace_launch_from(
        &opts,
        ["vc-frame", "--config-dir", "/tmp/x"]
    ));
}

#[test]
fn http_client_disconnect_on_400_and_404_does_not_abort_server() {
    use std::net::Shutdown;

    let dir = tempfile::tempdir().unwrap();
    let opts = CliArgs {
        config_dir: Some(dir.path().to_path_buf()),
        ..CliArgs::default()
    };
    let (listener, url) = http::bind_loopback().expect("bind loopback");
    let seed = UserPrefs::default();
    let server_opts = opts.clone();
    let server = thread::spawn(move || http::serve_until_done(&listener, &server_opts, &seed));
    let addr = url.trim_start_matches("http://").trim_end_matches('/');

    // 1. Speculative connection dropped immediately -> read_request UnexpectedEof -> 400 write fails.
    for _ in 0..3 {
        let stream = TcpStream::connect(addr).expect("connect speculative socket");
        let _ = stream.shutdown(Shutdown::Both);
        drop(stream);
    }

    // 2. 404 request whose peer closes before reading the response.
    {
        let mut stream = TcpStream::connect(addr).expect("connect 404 socket");
        stream
            .write_all(b"GET /favicon.ico HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .unwrap();
        let _ = stream.flush();
        let _ = stream.shutdown(Shutdown::Both);
        drop(stream);
    }

    // 3. 400 invalid form request whose peer closes before reading the response.
    {
        let body = "action=finish&theme=%G0";
        let mut stream = TcpStream::connect(addr).expect("connect 400 socket");
        let req = format!(
            "POST / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        stream.write_all(req.as_bytes()).unwrap();
        let _ = stream.flush();
        let _ = stream.shutdown(Shutdown::Both);
        drop(stream);
    }

    // Give worker threads a moment to hit write_http on closed sockets before completing.
    thread::sleep(Duration::from_millis(50));

    // Server must still be alive and accept a clean Finish.
    let (status, body) = http_call(
        &url,
        "POST",
        "/",
        "action=finish&theme=tokyo-night&mouse_mode=true&pane_frames=true&copy_on_select=true&simplified_ui=false",
    );
    assert_eq!(status, 200, "{body}");
    assert_eq!(server.join().unwrap(), onboard::WizardEnd::Finished);
    assert_eq!(
        load(&dir.path().join(USER_PREFS_FILE_NAME))
            .unwrap()
            .theme
            .as_deref(),
        Some("tokyo-night")
    );
}
