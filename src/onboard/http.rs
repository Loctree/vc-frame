use super::copy::{self, ContinueKind};
use super::{WizardEnd, persist_finished};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::time::Duration;
use zellij_utils::cli::CliArgs;
use zellij_utils::input::user_prefs::{UserPrefs, resolve_prefs_path_for_write};

const MAX_BODY_BYTES: usize = 64 * 1024;

pub fn run(opts: &CliArgs) -> WizardEnd {
    let path = match resolve_prefs_path_for_write(opts) {
        Ok(path) => path,
        Err(error) => {
            eprintln!("{error}");
            return WizardEnd::Failed(1);
        },
    };
    let prefs = match UserPrefs::load_for_wizard(&path) {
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
    let mut prefs = seed.clone();
    loop {
        let (mut stream, peer) = match listener.accept() {
            Ok(pair) => pair,
            Err(error) => {
                eprintln!("onboard form accept failed: {error}");
                return WizardEnd::Failed(1);
            },
        };
        if !peer.ip().is_loopback() {
            let _ = write_http(
                &mut stream,
                403,
                "text/plain; charset=utf-8",
                "loopback only",
            );
            continue;
        }
        match handle_client(stream, opts, &mut prefs) {
            HandleResult::Continue => {},
            HandleResult::Done(end) => return end,
        }
    }
}

enum HandleResult {
    Continue,
    Done(WizardEnd),
}

fn handle_client(mut stream: TcpStream, opts: &CliArgs, prefs: &mut UserPrefs) -> HandleResult {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));
    let request = match read_request(&mut stream) {
        Ok(request) => request,
        Err(error) => {
            let _ = write_http(
                &mut stream,
                400,
                "text/plain; charset=utf-8",
                &error.to_string(),
            );
            return HandleResult::Continue;
        },
    };
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/") | ("GET", "/index.html") => {
            let path = resolve_prefs_path_for_write(opts)
                .map(|path| path.display().to_string())
                .unwrap_or_else(|_| "config.toml".to_owned());
            let html = form_html(prefs, &path);
            let _ = write_http(&mut stream, 200, "text/html; charset=utf-8", &html);
            HandleResult::Continue
        },
        ("POST", "/") | ("POST", "/finish") | ("POST", "/cancel") => {
            let form = parse_form(&request.body);
            if request.path == "/cancel" || form.get("action").map(String::as_str) == Some("cancel")
            {
                let html = cancel_html();
                let _ = write_http(&mut stream, 200, "text/html; charset=utf-8", &html);
                let _ = stream.flush();
                eprintln!("Cancelled. Nothing was written.");
                return HandleResult::Done(WizardEnd::Cancelled);
            }
            apply_form(prefs, &form);
            match persist_finished(opts, prefs.clone()) {
                Ok(path) => {
                    let html = finish_html(&path.display().to_string());
                    let _ = write_http(&mut stream, 200, "text/html; charset=utf-8", &html);
                    let _ = stream.flush();
                    HandleResult::Done(WizardEnd::Finished)
                },
                Err(error) => {
                    eprintln!("{error}");
                    let html = error_html(&error.to_string());
                    let _ = write_http(&mut stream, 500, "text/html; charset=utf-8", &html);
                    let _ = stream.flush();
                    HandleResult::Done(WizardEnd::Failed(1))
                },
            }
        },
        _ => {
            let _ = write_http(&mut stream, 404, "text/plain; charset=utf-8", "not found");
            HandleResult::Continue
        },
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
        if buf.len() > MAX_BODY_BYTES + 8192 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "onboard form request is too large",
            ));
        }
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
                    content_length = value.trim().parse().unwrap_or(0);
                }
            }
            if content_length > MAX_BODY_BYTES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "onboard form body is too large",
                ));
            }
            let mut body = rest.to_vec();
            while body.len() < content_length {
                let n = stream.read(&mut tmp)?;
                if n == 0 {
                    break;
                }
                body.extend_from_slice(&tmp[..n]);
            }
            body.truncate(content_length);
            let body = String::from_utf8_lossy(&body).into_owned();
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

fn parse_form(body: &str) -> std::collections::BTreeMap<String, String> {
    let mut map = std::collections::BTreeMap::new();
    for pair in body.split('&') {
        if pair.is_empty() {
            continue;
        }
        let mut parts = pair.splitn(2, '=');
        let key = percent_decode(parts.next().unwrap_or(""));
        let value = percent_decode(parts.next().unwrap_or(""));
        map.insert(key, value);
    }
    map
}

fn percent_decode(input: &str) -> String {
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
                let hex = &input[i + 1..i + 3];
                if let Ok(value) = u8::from_str_radix(hex, 16) {
                    out.push(value);
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            },
            other => {
                out.push(other);
                i += 1;
            },
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn apply_form(prefs: &mut UserPrefs, form: &std::collections::BTreeMap<String, String>) {
    if let Some(theme) = form.get("theme") {
        let theme = theme.trim();
        if !theme.is_empty() {
            prefs.theme = Some(theme.to_owned());
        }
    }
    prefs.mouse_mode = Some(form_bool(form, "mouse_mode", prefs.display_mouse_mode()));
    prefs.pane_frames = Some(form_bool(form, "pane_frames", prefs.display_pane_frames()));
    prefs.copy_on_select = Some(form_bool(
        form,
        "copy_on_select",
        prefs.display_copy_on_select(),
    ));
    prefs.simplified_ui = Some(form_bool(
        form,
        "simplified_ui",
        prefs.display_simplified_ui(),
    ));
}

fn form_bool(form: &std::collections::BTreeMap<String, String>, key: &str, default: bool) -> bool {
    match form.get(key).map(String::as_str) {
        Some("true") | Some("on") | Some("1") => true,
        Some("false") | Some("off") | Some("0") => false,
        _ => default,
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
  body {{ margin: 0; background: #d9d3cd; color: #1f1c19; font: 16px/1.45 ui-sans-serif, system-ui, sans-serif; }}
  main {{ max-width: 42rem; margin: 2rem auto; padding: 0 1.25rem 3rem; }}
  h1, h2 {{ font-weight: 600; letter-spacing: -0.02em; }}
  h1 {{ font-size: 1.4rem; }}
  h2 {{ font-size: 1.05rem; margin-top: 1.75rem; }}
  pre, .panel {{ white-space: pre-wrap; background: #efeae4; padding: 1rem 1.1rem; border-radius: 6px; }}
  label {{ display: block; margin: 0.55rem 0; }}
  button {{ font: inherit; padding: 0.45rem 0.9rem; margin-right: 0.6rem; border: 1px solid #1f1c19; background: #1f1c19; color: #efeae4; border-radius: 4px; }}
  button.secondary {{ background: transparent; color: #1f1c19; }}
  .hint {{ color: #5c564f; font-size: 0.92rem; }}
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
<select name="theme">
{theme_options}
</select>
</label>
<label><input type="hidden" name="mouse_mode" value="false"><input type="checkbox" name="mouse_mode" value="true"{mouse}> Mouse mode</label>
<label><input type="hidden" name="pane_frames" value="false"><input type="checkbox" name="pane_frames" value="true"{frames}> Pane frames</label>
<label><input type="hidden" name="copy_on_select" value="false"><input type="checkbox" name="copy_on_select" value="true"{copy}> Copy on select</label>
<label><input type="hidden" name="simplified_ui" value="false"><input type="checkbox" name="simplified_ui" value="true"{simple}> Simplified UI</label>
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
        mouse = checked(prefs.display_mouse_mode()),
        frames = checked(prefs.display_pane_frames()),
        copy = checked(prefs.display_copy_on_select()),
        simple = checked(prefs.display_simplified_ui()),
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
         <body style=\"font:16px/1.45 ui-sans-serif,system-ui;background:#d9d3cd;color:#1f1c19;padding:2rem;\">\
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
         <body style=\"font:16px/1.45 ui-sans-serif,system-ui;background:#d9d3cd;color:#1f1c19;padding:2rem;\">\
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
     <body style=\"font:16px/1.45 ui-sans-serif,system-ui;background:#d9d3cd;color:#1f1c19;padding:2rem;\">\
     <h1>Cancelled</h1>\
     <p>Nothing was written. This process will now exit.</p>\
     </body></html>"
        .to_owned()
}

fn selected(current: &str, value: &str) -> &'static str {
    if current == value { " selected" } else { "" }
}

fn checked(value: bool) -> &'static str {
    if value { " checked" } else { "" }
}

fn escape_html(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
