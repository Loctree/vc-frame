use super::copy::{self, ContinueKind};
use super::{WizardEnd, persist_finished};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;
use zellij_utils::cli::CliArgs;
use zellij_utils::input::user_prefs::{UserPrefs, resolve_prefs_path_for_write};

pub fn run(opts: &CliArgs) -> WizardEnd {
    let path = match resolve_prefs_path_for_write(opts) {
        Ok(path) => path,
        Err(error) => {
            eprintln!("{error}");
            return WizardEnd::Failed(1);
        },
    };
    let prefs = match UserPrefs::load_for_wizard_with_kdl(&path, opts) {
        Ok(prefs) => prefs,
        Err(error) => {
            eprintln!("{error}");
            return WizardEnd::Failed(1);
        },
    };
    let (listener, url) = match bind_loopback() {
        Ok(bound) => bound,
        Err(error) => {
            eprintln!("Could not bind loopback onboarding form: {error}");
            return WizardEnd::Failed(1);
        },
    };
    let port = url
        .trim_start_matches("http://127.0.0.1:")
        .trim_end_matches('/');
    println!("vc-frame onboard --web");
    println!("Loopback only, ephemeral port {port}.");
    println!("Open this form (this process waits until Finish or Cancel):");
    println!("  {url}");
    println!();
    println!("{}", copy::quick_start(&path, ContinueKind::ExitAfterWrite));

    serve_until_done(&listener, opts, &prefs)
}

pub fn bind_loopback() -> io::Result<(TcpListener, String)> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = listener.local_addr()?.port();
    Ok((listener, format!("http://127.0.0.1:{port}/")))
}

pub fn serve_until_done(listener: &TcpListener, opts: &CliArgs, seed: &UserPrefs) -> WizardEnd {
    if let Err(error) = listener.set_nonblocking(true) {
        eprintln!("could not configure onboard listener: {error}");
        return WizardEnd::Failed(1);
    }
    let (sender, receiver) = mpsc::channel();
    let terminal_claimed = Arc::new(AtomicBool::new(false));
    loop {
        if let Ok(HandleResult::Done(end)) = receiver.try_recv() {
            return end;
        }
        match listener.accept() {
            Ok((mut stream, peer)) if !peer.ip().is_loopback() => {
                let _ = write_nonterminal_response(
                    &mut stream,
                    403,
                    "text/plain; charset=utf-8",
                    "loopback only",
                    "could not reject non-loopback onboard request",
                );
            },
            Ok((stream, _peer)) => {
                if let Err(error) = stream.set_nonblocking(false) {
                    eprintln!(
                        "could not restore blocking mode on accepted onboard client: {error}"
                    );
                    return WizardEnd::Failed(1);
                }
                let sender = sender.clone();
                let opts = opts.clone();
                let mut prefs = seed.clone();
                let terminal_claimed = terminal_claimed.clone();
                std::thread::spawn(move || {
                    let _ =
                        sender.send(handle_client(stream, &opts, &mut prefs, &terminal_claimed));
                });
            },
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                match receiver.recv_timeout(Duration::from_millis(25)) {
                    Ok(HandleResult::Done(end)) => return end,
                    Ok(HandleResult::Continue) | Err(mpsc::RecvTimeoutError::Timeout) => {},
                    Err(mpsc::RecvTimeoutError::Disconnected) => {},
                }
            },
            Err(error) => {
                eprintln!("onboard form accept failed: {error}");
                return WizardEnd::Failed(1);
            },
        }
    }
}

enum HandleResult {
    Continue,
    Done(WizardEnd),
}

fn handle_client(
    mut stream: TcpStream,
    opts: &CliArgs,
    prefs: &mut UserPrefs,
    terminal_claimed: &AtomicBool,
) -> HandleResult {
    let request = match read_request(&mut stream) {
        Ok(request) => request,
        Err(error) => {
            return write_nonterminal_response(
                &mut stream,
                400,
                "text/plain; charset=utf-8",
                &error.to_string(),
                "could not report invalid onboard request",
            );
        },
    };
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/") | ("GET", "/index.html") => {
            let path = resolve_prefs_path_for_write(opts)
                .map(|path| path.display().to_string())
                .unwrap_or_else(|_| "config.toml".to_owned());
            let html = form_html(prefs, &path);
            write_nonterminal_response(
                &mut stream,
                200,
                "text/html; charset=utf-8",
                &html,
                "could not write onboard form",
            )
        },
        ("POST", "/") | ("POST", "/finish") | ("POST", "/cancel") => {
            let form = match parse_form(&request.body) {
                Ok(form) => form,
                Err(error) => {
                    return write_nonterminal_response(
                        &mut stream,
                        400,
                        "text/plain; charset=utf-8",
                        &error.to_string(),
                        "could not report invalid onboard form",
                    );
                },
            };
            if request.path == "/cancel" || form.get("action").map(String::as_str) == Some("cancel")
            {
                if !claim_terminal(terminal_claimed) {
                    return already_completed(&mut stream);
                }
                let html = cancel_html();
                if let Err(error) = write_http(&mut stream, 200, "text/html; charset=utf-8", &html)
                {
                    eprintln!("could not confirm onboard cancellation: {error}");
                    return HandleResult::Done(WizardEnd::Failed(1));
                }
                eprintln!("Cancelled. Nothing was written.");
                return HandleResult::Done(WizardEnd::Cancelled);
            }
            if let Err(error) = apply_form(prefs, &form) {
                return write_nonterminal_response(
                    &mut stream,
                    400,
                    "text/plain; charset=utf-8",
                    &error.to_string(),
                    "could not report invalid onboard preferences",
                );
            }
            if !claim_terminal(terminal_claimed) {
                return already_completed(&mut stream);
            }
            match persist_finished(opts, prefs.clone()) {
                Ok(path) => {
                    let html = finish_html(&path.display().to_string());
                    match write_http(&mut stream, 200, "text/html; charset=utf-8", &html) {
                        Ok(()) => HandleResult::Done(WizardEnd::Finished),
                        Err(error) => {
                            eprintln!("could not confirm saved onboard preferences: {error}");
                            HandleResult::Done(WizardEnd::Failed(1))
                        },
                    }
                },
                Err(error) => {
                    eprintln!("{error}");
                    let html = error_html(&error.to_string());
                    if let Err(response_error) =
                        write_http(&mut stream, 500, "text/html; charset=utf-8", &html)
                    {
                        eprintln!("could not report preference write failure: {response_error}");
                    }
                    HandleResult::Done(WizardEnd::Failed(1))
                },
            }
        },
        _ => write_nonterminal_response(
            &mut stream,
            404,
            "text/plain; charset=utf-8",
            "not found",
            "could not report unknown onboard route",
        ),
    }
}

struct HttpRequest {
    method: String,
    path: String,
    body: String,
}

fn read_request(stream: &mut TcpStream) -> io::Result<HttpRequest> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
    loop {
        let n = stream.read(&mut tmp)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(header_end) = find_header_end(&buf) {
            let (header, rest) = buf.split_at(header_end);
            let header = std::str::from_utf8(header).map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "onboard form headers are not utf-8",
                )
            })?;
            let mut lines = header.split("\r\n");
            let request_line = lines.next().unwrap_or("");
            let mut parts = request_line.split_whitespace();
            let method = parts.next().unwrap_or("GET").to_owned();
            let path = parts
                .next()
                .unwrap_or("/")
                .split('?')
                .next()
                .unwrap_or("/")
                .to_owned();
            let mut content_length = 0usize;
            for line in lines {
                let lower = line.to_ascii_lowercase();
                if let Some(value) = lower.strip_prefix("content-length:") {
                    content_length = value.trim().parse().map_err(|_| {
                        io::Error::new(io::ErrorKind::InvalidData, "invalid content-length")
                    })?;
                }
            }
            let mut body = rest.to_vec();
            while body.len() < content_length {
                let n = stream.read(&mut tmp)?;
                if n == 0 {
                    break;
                }
                body.extend_from_slice(&tmp[..n]);
            }
            if body.len() != content_length {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "incomplete onboard form body",
                ));
            }
            let body = String::from_utf8(body).map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidData, "onboard form body is not utf-8")
            })?;
            return Ok(HttpRequest { method, path, body });
        }
        if n < tmp.len() && buf.windows(4).any(|w| w == b"\r\n\r\n") {
            continue;
        }
    }
    Err(io::Error::new(
        io::ErrorKind::UnexpectedEof,
        "incomplete onboard form request",
    ))
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map(|index| index + 4)
}

fn claim_terminal(terminal_claimed: &AtomicBool) -> bool {
    terminal_claimed
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
}

fn already_completed(stream: &mut TcpStream) -> HandleResult {
    write_nonterminal_response(
        stream,
        409,
        "text/plain; charset=utf-8",
        "onboard form already completed",
        "could not report completed onboard form",
    )
}

fn write_nonterminal_response(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &str,
    context: &str,
) -> HandleResult {
    if let Err(error) = write_http(stream, status, content_type, body)
        && !is_client_disconnect(&error)
    {
        eprintln!("{context}: {error}");
    }
    HandleResult::Continue
}

fn is_client_disconnect(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::BrokenPipe
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::UnexpectedEof
            | io::ErrorKind::NotConnected
    )
}

fn write_http(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &str,
) -> io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        500 => "Internal Server Error",
        _ => "OK",
    };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {len}\r\n\
         Connection: close\r\n\
         Cache-Control: no-store\r\n\
         \r\n",
        len = body.len(),
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body.as_bytes())?;
    stream.flush()
}

fn parse_form(body: &str) -> io::Result<std::collections::BTreeMap<String, String>> {
    let mut map = std::collections::BTreeMap::new();
    for pair in body.split('&') {
        if pair.is_empty() {
            continue;
        }
        let mut parts = pair.splitn(2, '=');
        let key = percent_decode(parts.next().unwrap_or(""))?;
        let value = percent_decode(parts.next().unwrap_or(""))?;
        if map.insert(key.clone(), value).is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("duplicate form field: {key}"),
            ));
        }
    }
    Ok(map)
}

fn percent_decode(input: &str) -> io::Result<String> {
    let mut out = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            },
            b'%' if i + 2 < bytes.len() => {
                let high = hex_value(bytes[i + 1]).ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "invalid percent escape")
                })?;
                let low = hex_value(bytes[i + 2]).ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "invalid percent escape")
                })?;
                let value = (high << 4) | low;
                out.push(value);
                i += 3;
            },
            b'%' => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "incomplete percent escape",
                ));
            },
            other => {
                out.push(other);
                i += 1;
            },
        }
    }
    String::from_utf8(out)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "form field is not utf-8"))
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn apply_form(
    prefs: &mut UserPrefs,
    form: &std::collections::BTreeMap<String, String>,
) -> io::Result<()> {
    for key in form.keys() {
        if !matches!(
            key.as_str(),
            "action" | "theme" | "mouse_mode" | "pane_frames" | "copy_on_select" | "simplified_ui"
        ) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("unknown form field: {key}"),
            ));
        }
    }
    if let Some(action) = form.get("action")
        && action != "finish"
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("unsupported form action: {action}"),
        ));
    }
    let mouse_mode = form_bool(form, "mouse_mode", prefs.display_mouse_mode())?;
    let pane_frames = form_bool(form, "pane_frames", prefs.display_pane_frames())?;
    let copy_on_select = form_bool(form, "copy_on_select", prefs.display_copy_on_select())?;
    let simplified_ui = form_bool(form, "simplified_ui", prefs.display_simplified_ui())?;
    if let Some(theme) = form.get("theme") {
        let theme = theme.trim();
        if theme.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "theme must not be empty",
            ));
        }
        prefs.theme = Some(theme.to_owned());
    }
    prefs.mouse_mode = Some(mouse_mode);
    prefs.pane_frames = Some(pane_frames);
    prefs.copy_on_select = Some(copy_on_select);
    prefs.simplified_ui = Some(simplified_ui);
    Ok(())
}

fn form_bool(
    form: &std::collections::BTreeMap<String, String>,
    key: &str,
    default: bool,
) -> io::Result<bool> {
    match form.get(key).map(String::as_str) {
        Some("true") | Some("on") | Some("1") => Ok(true),
        Some("false") | Some("off") | Some("0") => Ok(false),
        Some(value) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid boolean for {key}: {value}"),
        )),
        None => Ok(default),
    }
}

fn form_html(prefs: &UserPrefs, path: &str) -> String {
    let theme_options = theme_options_html(prefs.display_theme());
    format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>vc-frame onboard</title>
<style>
  :root {{ color-scheme: light; }}
  body {{ margin: 0; background: #ffffff; color: #050505; font: 16px/1.45 ui-sans-serif, system-ui, sans-serif; }}
  main {{ max-width: 44rem; margin: 2rem auto; padding: 0 1.25rem 3rem; }}
  h1, h2 {{ font-weight: 600; letter-spacing: -0.02em; }}
  h1 {{ font-size: 1.4rem; }}
  h2 {{ font-size: 1.05rem; margin-top: 1.75rem; }}
  pre, .panel {{ white-space: pre-wrap; background: #f6f6f6; border: 1px solid #d4d4d4; padding: 1rem 1.1rem; border-radius: 0; }}
  label {{ display: block; margin: 0.85rem 0 0.2rem; font-weight: 500; }}
  .field-help {{ margin: 0 0 0.65rem; color: #525252; font-size: 0.9rem; }}
  .field-warn {{ margin: 0 0 0.65rem; color: #b91c1c; border-left: 3px solid #ff0000; padding-left: 0.65rem; font-size: 0.9rem; }}
  button {{ font: inherit; padding: 0.45rem 0.9rem; margin-right: 0.6rem; border: 1px solid #050505; background: #050505; color: #ffffff; border-radius: 0; cursor: pointer; }}
  button.secondary {{ background: transparent; color: #050505; }}
  .hint {{ color: #525252; font-size: 0.92rem; }}
</style>
</head>
<body>
<main>
<h1>vc-frame ⚒ onboard</h1>
<p class="hint">Loopback form for this process. Finish writes <code>{path}</code> and then this process exits. Cancel writes nothing.</p>
<section>
<h2>1. What this is</h2>
<pre>{what}</pre>
</section>
<section>
<h2>2. How it works</h2>
<pre>{how}</pre>
</section>
<section>
<h2>3. User preference configurator</h2>
<pre>{konf}</pre>
<form method="post" action="/">
<label>Theme
<input name="theme" list="native-themes" value="{theme}" required>
<datalist id="native-themes">
{theme_options}
</datalist>
</label>
<p class="field-help">Grayscale is the built-in default; named themes are opt-in color.</p>
<label>Mouse mode (recommended: On) <select name="mouse_mode">{mouse}</select></label>
<p class="field-warn">Required for clickable Sessions rail, tabs, Quick cmd / Voc buttons, and pane wheel scrolling (hold Shift to bypass). Turning this Off disables clickable chrome and turns wheel scroll into Up/Down arrow keys in alt-screen terminals.</p>
<label>Pane frames <select name="pane_frames">{frames}</select></label>
<p class="field-help">Draw borders and titles around panes.</p>
<label>Copy on select <select name="copy_on_select">{copy}</select></label>
<p class="field-help">Automatically copy mouse selections to the system clipboard.</p>
<label>Simplified UI <select name="simplified_ui">{simple}</select></label>
<p class="field-help">Flat chrome tiles without Powerline arrow glyphs (works with every monospace font).</p>
<section>
<h2>4. Quick start</h2>
<pre>{quick}</pre>
</section>
<p>
<button type="submit" name="action" value="finish">Finish</button>
<button class="secondary" type="submit" name="action" value="cancel">Cancel</button>
</p>
</form>
</section>
</main>
</body>
</html>
"##,
        what = escape_html(copy::what_this_is()),
        how = escape_html(copy::how_it_works()),
        konf = escape_html(copy::konfigurator_intro()),
        quick = escape_html(&copy::quick_start(
            std::path::Path::new(path),
            ContinueKind::ExitAfterWrite
        )),
        mouse = bool_options(prefs.display_mouse_mode()),
        frames = bool_options(prefs.display_pane_frames()),
        copy = bool_options(prefs.display_copy_on_select()),
        simple = bool_options(prefs.display_simplified_ui()),
        theme = escape_html(prefs.display_theme()),
    )
}

fn theme_options_html(current: &str) -> String {
    UserPrefs::theme_items(current)
        .into_iter()
        .map(|theme| {
            let label = match theme.as_str() {
                "grayscale" => "grayscale (product default)".to_owned(),
                "tokyo-night" => "tokyo-night (opt-in color)".to_owned(),
                other => format!("{other} (stored)"),
            };
            format!(
                "<option value=\"{value}\"{selected}>{label}</option>",
                value = escape_html(&theme),
                selected = selected(current, &theme),
                label = escape_html(&label),
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn finish_html(path: &str) -> String {
    format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>vc-frame onboard</title></head>\
         <body style=\"font:16px/1.45 ui-sans-serif,system-ui;background:#ffffff;color:#050505;padding:2rem;\">\
         <h1>Preferences saved</h1>\
         <p>Wrote <code>{path}</code>. This process will now exit.</p>\
         <p>The next <code>vc-frame</code> start in this config directory opens the workspace with these preferences. CLI flags still win.</p>\
         </body></html>",
        path = escape_html(path),
    )
}

fn error_html(error: &str) -> String {
    format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>vc-frame onboard</title></head>\
         <body style=\"font:16px/1.45 ui-sans-serif,system-ui;background:#ffffff;color:#050505;padding:2rem;\">\
         <h1>Could not write preferences</h1>\
         <p>The existing file was left unchanged.</p>\
         <pre>{error}</pre>\
         <p>This process will now exit.</p>\
         </body></html>",
        error = escape_html(error),
    )
}

fn cancel_html() -> String {
    "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>vc-frame onboard</title></head>\
     <body style=\"font:16px/1.45 ui-sans-serif,system-ui;background:#ffffff;color:#050505;padding:2rem;\">\
     <h1>Cancelled</h1>\
     <p>Nothing was written. This process will now exit.</p>\
     </body></html>"
        .to_owned()
}

fn selected(current: &str, value: &str) -> &'static str {
    if current == value { " selected" } else { "" }
}

fn bool_options(value: bool) -> &'static str {
    if value {
        "<option value=\"true\" selected>Enabled</option><option value=\"false\">Disabled</option>"
    } else {
        "<option value=\"true\">Enabled</option><option value=\"false\" selected>Disabled</option>"
    }
}

fn escape_html(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
