use crate::web_client::authentication::IsReadOnly;
use crate::web_client::types::AppState;
use crate::web_client::utils::parse_cookies;
use axum::{
    Json,
    extract::{Request, State},
    http::StatusCode,
    response::{Html, IntoResponse},
};
use isahc::prelude::*;
use isahc::{HttpClient, Request as IsahcRequest};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use zellij_utils::{
    consts::VERSION,
    session_fleet::{
        default_centrala_snapshot_path, load_centrala_bridge_snapshot, summarize_sessions_default,
    },
    sessions::{get_resurrectable_sessions, get_sessions},
    web_authentication_tokens::{is_session_token_read_only, validate_session_token},
};

pub const FLEET_STATUS_SCHEMA: &str = "vc.frame.web-fleet-status.v1";
const CONTROL_PLANE_TIMEOUT: Duration = Duration::from_millis(700);

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

fn normalized_base_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "/" {
        "/".to_owned()
    } else {
        format!("/{}/", trimmed.trim_matches('/'))
    }
}

pub async fn serve_fleet_page(
    State(state): State<AppState>,
    request: Request,
) -> impl IntoResponse {
    let cookies = parse_cookies(&request);
    let valid_token = cookies
        .get("session_token")
        .filter(|tok| matches!(validate_session_token(tok), Ok(true)));
    let is_authenticated = valid_token.is_some();
    let is_read_only = valid_token
        .and_then(|tok| is_session_token_read_only(tok).ok())
        .unwrap_or(true);

    let raw_base = state
        .config
        .lock()
        .unwrap()
        .web_client
        .base_url
        .clone()
        .unwrap_or_else(|| "/".to_owned());
    let base_url = html_escape(&normalized_base_url(&raw_base));
    let status = if is_authenticated {
        StatusCode::OK
    } else {
        StatusCode::UNAUTHORIZED
    };

    let page = render_fleet_html(&base_url, is_authenticated, is_read_only);
    (status, Html(page))
}

pub async fn fleet_status_handler(request: Request) -> Json<Value> {
    let is_read_only = request
        .extensions()
        .get::<IsReadOnly>()
        .copied()
        .unwrap_or(IsReadOnly(true))
        .0;

    let payload = tokio::task::spawn_blocking(move || build_fleet_status_payload(is_read_only))
        .await
        .unwrap_or_else(|err| {
            json!({
                "schema": FLEET_STATUS_SCHEMA,
                "version": VERSION,
                "error": format!("fleet status task panicked: {err}"),
            })
        });

    Json(payload)
}

fn resolve_control_plane_origin() -> String {
    if let Ok(url) = std::env::var("VC_SERVER_URL") {
        let trimmed = url.trim();
        if !trimmed.is_empty() {
            return trimmed.trim_end_matches('/').to_owned();
        }
    }
    "http://127.0.0.1:3024".to_owned()
}

fn fetch_control_plane_state() -> Value {
    let origin = resolve_control_plane_origin();
    let endpoint = format!("{origin}/api/control/state");
    let Ok(client) = HttpClient::builder().timeout(CONTROL_PLANE_TIMEOUT).build() else {
        return json!({
            "available": false,
            "server_url": origin,
        });
    };
    let Ok(req) = IsahcRequest::get(&endpoint).body(()) else {
        return json!({
            "available": false,
            "server_url": origin,
        });
    };
    let Ok(mut resp) = client.send(req) else {
        return json!({
            "available": false,
            "server_url": origin,
        });
    };
    if !resp.status().is_success() {
        return json!({
            "available": false,
            "server_url": origin,
            "http_status": resp.status().as_u16(),
        });
    }
    let Ok(body) = resp.text() else {
        return json!({
            "available": false,
            "server_url": origin,
        });
    };
    let Ok(parsed) = serde_json::from_str::<Value>(&body) else {
        return json!({
            "available": false,
            "server_url": origin,
        });
    };

    let active_runs = parsed
        .get("active_runs")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let stalled_runs = parsed
        .get("stalled_runs")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let recent_runs_count = parsed
        .get("recent_runs")
        .and_then(|v| v.as_array())
        .map_or(0, Vec::len);

    json!({
        "available": true,
        "server_url": origin,
        "generated_at": parsed.get("generated_at").cloned().unwrap_or(Value::Null),
        "active_runs_count": active_runs.len(),
        "stalled_runs_count": stalled_runs.len(),
        "recent_runs_count": recent_runs_count,
        "settlement_counts": parsed.get("settlement_counts").cloned().unwrap_or(Value::Null),
        "active_runs": active_runs,
        "stalled_runs": stalled_runs,
    })
}

pub fn build_fleet_status_payload(is_read_only: bool) -> Value {
    let mut all_sessions: HashMap<String, (Duration, bool)> = get_resurrectable_sessions()
        .into_iter()
        .map(|(name, dur)| (name, (dur, true)))
        .collect();
    if let Ok(running) = get_sessions() {
        for (name, dur) in running {
            all_sessions.insert(name, (dur, false));
        }
    }
    let mut ordered: Vec<(String, Duration, bool)> = all_sessions
        .into_iter()
        .map(|(name, (dur, dead))| (name, dur, dead))
        .collect();
    ordered.sort_by(|a, b| a.2.cmp(&b.2).then_with(|| a.1.cmp(&b.1)));

    let (sessions, x9bus_channels) = summarize_sessions_default(&ordered, "");
    let sessions_live = sessions.iter().filter(|s| !s.is_dead).count();
    let sessions_exited = sessions.iter().filter(|s| s.is_dead).count();
    let agents_total: usize = sessions.iter().map(|s| s.agents_total).sum();
    let agents_alive: usize = sessions.iter().map(|s| s.agents_alive).sum();
    let clients_total: usize = sessions
        .iter()
        .map(|s| s.connected_clients + s.web_clients)
        .sum();

    let control_plane = fetch_control_plane_state();
    let centrala_path = default_centrala_snapshot_path();
    let centrala_snapshot = load_centrala_bridge_snapshot(None);

    let now_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    json!({
        "schema": FLEET_STATUS_SCHEMA,
        "version": VERSION,
        "generated_at_unix": now_unix,
        "read_only": is_read_only,
        "vc_frame": {
            "totals": {
                "sessions_total": sessions.len(),
                "sessions_live": sessions_live,
                "sessions_exited": sessions_exited,
                "agents_total": agents_total,
                "agents_alive": agents_alive,
                "agents_dead": agents_total.saturating_sub(agents_alive),
                "clients_total": clients_total,
            },
            "sessions": sessions,
        },
        "x9bus": {
            "channels": x9bus_channels,
        },
        "control_plane": control_plane,
        "centrala": {
            "available": centrala_snapshot.is_some(),
            "snapshot_path": centrala_path.map(|p| p.display().to_string()),
            "snapshot": centrala_snapshot,
        },
    })
}

fn render_fleet_html(base_url: &str, is_authenticated: bool, is_read_only: bool) -> String {
    let auth_attr = if is_authenticated { "true" } else { "false" };
    let ro_attr = if is_read_only { "true" } else { "false" };
    let version = html_escape(VERSION);

    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1.0" />
  <title>vc-frame · Fleet &amp; Centrala Control</title>
  <link rel="icon" href="{base_url}assets/favicon.ico" type="image/x-icon" />
  <style>
    :root {{
      --bg: #0b0e14;
      --panel: #121722;
      --panel-alt: #171e2c;
      --border: #243047;
      --text: #e6edf3;
      --muted: #8b9bb4;
      --accent: #38bdf8;
      --green: #22c55e;
      --amber: #f59e0b;
      --red: #ef4444;
      --purple: #a78bfa;
      --mono: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
      --sans: system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
    }}
    * {{ box-sizing: border-box; }}
    body {{
      margin: 0;
      background: var(--bg);
      color: var(--text);
      font-family: var(--sans);
      line-height: 1.45;
      min-height: 100vh;
    }}
    .wrap {{
      max-width: 1380px;
      margin: 0 auto;
      padding: 20px 24px 48px;
    }}
    header {{
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      justify-content: space-between;
      gap: 14px;
      padding-bottom: 16px;
      border-bottom: 1px solid var(--border);
      margin-bottom: 20px;
    }}
    .brand {{
      display: flex;
      align-items: center;
      gap: 12px;
    }}
    .brand h1 {{
      font-size: 1.15rem;
      margin: 0;
      font-weight: 700;
      letter-spacing: 0.01em;
    }}
    .badge {{
      display: inline-flex;
      align-items: center;
      gap: 6px;
      padding: 3px 9px;
      border-radius: 999px;
      font-family: var(--mono);
      font-size: 0.75rem;
      font-weight: 600;
      border: 1px solid var(--border);
      background: var(--panel-alt);
      color: var(--muted);
    }}
    .badge.green {{ color: var(--green); border-color: rgba(34,197,94,0.35); background: rgba(34,197,94,0.1); }}
    .badge.amber {{ color: var(--amber); border-color: rgba(245,158,11,0.35); background: rgba(245,158,11,0.1); }}
    .badge.red {{ color: var(--red); border-color: rgba(239,68,68,0.35); background: rgba(239,68,68,0.1); }}
    .badge.accent {{ color: var(--accent); border-color: rgba(56,189,248,0.35); background: rgba(56,189,248,0.1); }}
    .badge.purple {{ color: var(--purple); border-color: rgba(167,139,250,0.35); background: rgba(167,139,250,0.1); }}
    .controls {{
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: 10px;
    }}
    input[type="search"], input[type="password"] {{
      background: var(--panel);
      border: 1px solid var(--border);
      color: var(--text);
      border-radius: 8px;
      padding: 7px 12px;
      font-size: 0.86rem;
      font-family: var(--mono);
      outline: none;
    }}
    input[type="search"]:focus, input[type="password"]:focus {{
      border-color: var(--accent);
    }}
    button, .btn {{
      background: var(--panel-alt);
      color: var(--text);
      border: 1px solid var(--border);
      border-radius: 8px;
      padding: 7px 12px;
      font-size: 0.84rem;
      font-weight: 600;
      cursor: pointer;
      text-decoration: none;
      display: inline-flex;
      align-items: center;
      gap: 6px;
    }}
    button:hover, .btn:hover {{
      border-color: var(--accent);
      color: var(--accent);
    }}
    .btn.primary {{
      background: rgba(56,189,248,0.14);
      border-color: rgba(56,189,248,0.45);
      color: var(--accent);
    }}
    .kpis {{
      display: grid;
      grid-template-columns: repeat(auto-fit, minmax(210px, 1fr));
      gap: 14px;
      margin-bottom: 24px;
    }}
    .kpi {{
      background: var(--panel);
      border: 1px solid var(--border);
      border-radius: 12px;
      padding: 14px 16px;
    }}
    .kpi .label {{
      color: var(--muted);
      font-size: 0.78rem;
      text-transform: uppercase;
      letter-spacing: 0.05em;
    }}
    .kpi .value {{
      font-family: var(--mono);
      font-size: 1.55rem;
      font-weight: 700;
      margin-top: 4px;
    }}
    .kpi .sub {{
      color: var(--muted);
      font-size: 0.8rem;
      margin-top: 3px;
    }}
    section {{
      margin-bottom: 26px;
    }}
    section h2 {{
      font-size: 0.98rem;
      margin: 0 0 12px;
      display: flex;
      align-items: center;
      justify-content: space-between;
      color: var(--text);
    }}
    .sessions-grid {{
      display: grid;
      grid-template-columns: repeat(auto-fill, minmax(320px, 1fr));
      gap: 14px;
    }}
    .card {{
      background: var(--panel);
      border: 1px solid var(--border);
      border-radius: 12px;
      padding: 15px 16px;
      display: flex;
      flex-direction: column;
      gap: 10px;
    }}
    .card-head {{
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 8px;
    }}
    .card-title {{
      font-family: var(--mono);
      font-weight: 700;
      font-size: 0.98rem;
    }}
    .chips {{
      display: flex;
      flex-wrap: wrap;
      gap: 6px;
    }}
    .meta-row {{
      display: flex;
      align-items: center;
      justify-content: space-between;
      color: var(--muted);
      font-size: 0.8rem;
      font-family: var(--mono);
    }}
    .table-wrap {{
      background: var(--panel);
      border: 1px solid var(--border);
      border-radius: 12px;
      overflow-x: auto;
    }}
    table {{
      width: 100%;
      border-collapse: collapse;
      font-size: 0.84rem;
    }}
    th, td {{
      text-align: left;
      padding: 10px 14px;
      border-bottom: 1px solid var(--border);
    }}
    th {{
      color: var(--muted);
      font-weight: 600;
      font-size: 0.76rem;
      text-transform: uppercase;
      letter-spacing: 0.04em;
      background: var(--panel-alt);
    }}
    tr:last-child td {{ border-bottom: none; }}
    .mono {{ font-family: var(--mono); }}
    .muted {{ color: var(--muted); }}
    .login-box {{
      max-width: 440px;
      margin: 72px auto;
      background: var(--panel);
      border: 1px solid var(--border);
      border-radius: 14px;
      padding: 26px 28px;
    }}
    .login-box h2 {{ margin: 0 0 8px; font-size: 1.15rem; }}
    .login-box p {{ color: var(--muted); font-size: 0.88rem; margin: 0 0 18px; }}
    .login-row {{ display: flex; flex-direction: column; gap: 12px; }}
    .error-msg {{ color: var(--red); font-size: 0.84rem; min-height: 1.2em; }}
    .hidden {{ display: none !important; }}
    footer {{
      margin-top: 36px;
      padding-top: 16px;
      border-top: 1px solid var(--border);
      color: var(--muted);
      font-family: var(--mono);
      font-size: 0.76rem;
      text-align: center;
    }}
  </style>
</head>
<body data-base-url="{base_url}" data-authenticated="{auth_attr}" data-read-only="{ro_attr}">
  <div class="wrap">
    <header>
      <div class="brand">
        <h1>vc-frame · Fleet &amp; Centrala Control</h1>
        <span class="badge accent">v{version}</span>
        <span id="auth-mode-badge" class="badge">AUTH REQUIRED</span>
      </div>
      <div id="top-controls" class="controls hidden">
        <input id="fleet-filter" type="search" placeholder="Filter session, agent, card..." />
        <button id="toggle-poll-btn" type="button">Auto 5s: ON</button>
        <button id="refresh-btn" type="button" class="btn primary">Refresh</button>
        <a class="btn" href="{base_url}">Terminal Lobby</a>
      </div>
    </header>

    <div id="login-gate" class="login-box hidden">
      <h2>Authenticate to Fleet Control</h2>
      <p>Protected by vc-frame web session authentication. Generate a token with <span class="mono">vc-frame web --create-token</span>.</p>
      <form id="fleet-login-form" class="login-row">
        <input id="fleet-token-input" type="password" placeholder="Paste vc-frame web token..." autocomplete="current-password" required />
        <label class="muted" style="font-size:0.83rem;display:flex;align-items:center;gap:8px;">
          <input id="fleet-remember-input" type="checkbox" /> Remember session cookie (4 weeks)
        </label>
        <button type="submit" class="btn primary" style="justify-content:center;">Unlock /fleet</button>
        <div id="fleet-login-error" class="error-msg"></div>
      </form>
    </div>

    <main id="fleet-main" class="hidden">
      <div class="kpis">
        <div class="kpi">
          <div class="label">vc-frame Sessions</div>
          <div id="kpi-sessions" class="value">—</div>
          <div id="kpi-sessions-sub" class="sub">loading...</div>
        </div>
        <div class="kpi">
          <div class="label">Pane Agents</div>
          <div id="kpi-agents" class="value">—</div>
          <div id="kpi-agents-sub" class="sub">loading...</div>
        </div>
        <div class="kpi">
          <div class="label">Control-Plane Runs</div>
          <div id="kpi-cp" class="value">—</div>
          <div id="kpi-cp-sub" class="sub">loading...</div>
        </div>
        <div class="kpi">
          <div class="label">Centrala Board</div>
          <div id="kpi-centrala" class="value">—</div>
          <div id="kpi-centrala-sub" class="sub">loading...</div>
        </div>
      </div>

      <section>
        <h2>
          <span>Physical vc-frame Sessions &amp; Web Terminals</span>
          <span id="last-updated" class="muted mono" style="font-size:0.78rem;"></span>
        </h2>
        <div id="sessions-grid" class="sessions-grid"></div>
      </section>

      <section>
        <h2>
          <span>x9bus Channels (ch1–9) &amp; Control-Plane Liveness</span>
        </h2>
        <div class="table-wrap">
          <table>
            <thead>
              <tr>
                <th>Ch</th>
                <th>Agent</th>
                <th>Provider / Model</th>
                <th>Status</th>
                <th>vc-frame Session</th>
                <th>Workspace</th>
                <th>Session UUID</th>
              </tr>
            </thead>
            <tbody id="x9bus-tbody"></tbody>
          </table>
        </div>
      </section>

      <section>
        <h2>
          <span>Centrala Bridge (Local CLI + Cloud MCP Connectors)</span>
          <span id="centrala-origin-slot" class="mono" style="font-size:0.8rem;"></span>
        </h2>
        <div id="centrala-panel"></div>
      </section>
    </main>

    <footer>
      𝚅𝚒𝚋𝚎𝚌𝚛𝚊𝚏𝚝𝚎𝚍. with AI Agents by Vetcoders (c)2024-2026 LibraxisAI
    </footer>
  </div>
  <script type="module" src="{base_url}assets/fleet.js"></script>
</body>
</html>
"#
    )
}
