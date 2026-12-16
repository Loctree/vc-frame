use crate::consts::session_info_cache_file_name;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

const KNOWN_PROVIDERS: &[&str] = &[
    "agy",
    "claude",
    "claude-code",
    "codex",
    "grok",
    "junie",
    "cursor",
    "kimi",
    "copilot",
    "omp",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionAgentEntry {
    pub pane_id: Option<u32>,
    pub tab_position: Option<usize>,
    pub tab_name: Option<String>,
    pub title: Option<String>,
    pub provider: Option<String>,
    pub provider_session_id: Option<String>,
    pub workspace: Option<String>,
    pub alive: bool,
    pub pane_exited: bool,
    pub x9bus_channel: Option<String>,
    pub x9bus_name: Option<String>,
    pub x9bus_follower_alive: bool,
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionFleetSummary {
    pub name: String,
    pub is_dead: bool,
    pub is_current: bool,
    pub age_secs: u64,
    pub age_compact: String,
    pub connected_clients: usize,
    pub web_clients: usize,
    pub terminal_panes: usize,
    pub agents_total: usize,
    pub agents_alive: usize,
    pub agents_dead: usize,
    pub agents: Vec<SessionAgentEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct X9BusChannelBinding {
    pub channel: String,
    pub display_name: String,
    pub audience: Option<String>,
    pub provider: Option<String>,
    pub provider_session_id: Option<String>,
    pub follower_pid: Option<i32>,
    pub follower_alive: bool,
    pub frame_session: Option<String>,
    pub frame_pane_id: Option<u32>,
    pub workspace: Option<String>,
    pub model: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct ParsedSessionMetadata {
    connected_clients: usize,
    web_client_count: usize,
    tabs: BTreeMap<usize, String>,
    panes: Vec<ParsedPaneMetadata>,
}

#[derive(Debug, Clone, Default)]
struct ParsedPaneMetadata {
    id: Option<u32>,
    is_plugin: bool,
    title: Option<String>,
    exited: bool,
    terminal_command: Option<String>,
    tab_position: Option<usize>,
}

pub fn format_compact_duration(duration: Duration) -> String {
    let total = duration.as_secs();
    let days = total / 86_400;
    let hours = (total % 86_400) / 3_600;
    let mins = (total % 3_600) / 60;
    let secs = total % 60;

    if days > 0 {
        if hours > 0 {
            format!("{days}d {hours}h")
        } else {
            format!("{days}d")
        }
    } else if hours > 0 {
        if mins > 0 {
            format!("{hours}h {mins}m")
        } else {
            format!("{hours}h")
        }
    } else if mins > 0 {
        if secs > 0 && mins < 10 {
            format!("{mins}m {secs}s")
        } else {
            format!("{mins}m")
        }
    } else {
        format!("{secs}s")
    }
}

pub fn normalize_provider(raw: &str) -> Option<&'static str> {
    let trimmed = raw.trim().to_ascii_lowercase();
    match trimmed.as_str() {
        "agy" | "antigravity" | "gemini" => Some("agy"),
        "claude" | "claude-code" => Some("claude"),
        "codex" => Some("codex"),
        "grok" => Some("grok"),
        "junie" => Some("junie"),
        "cursor" => Some("cursor"),
        "kimi" => Some("kimi"),
        "copilot" => Some("copilot"),
        "omp" => Some("omp"),
        _ => {
            if KNOWN_PROVIDERS.contains(&trimmed.as_str()) {
                Some("agy")
            } else {
                None
            }
        },
    }
}

fn pid_is_alive(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    #[cfg(unix)]
    {
        // SAFETY: `kill(pid, 0)` performs existence/permission check without sending a signal.
        let rc = unsafe { libc::kill(pid, 0) };
        if rc == 0 {
            return true;
        }
        std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

fn looks_like_uuid(token: &str) -> bool {
    let bytes = token.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (idx, b) in bytes.iter().enumerate() {
        if matches!(idx, 8 | 13 | 18 | 23) {
            if *b != b'-' {
                return false;
            }
        } else if !b.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn find_uuid_in_str(text: &str) -> Option<String> {
    if text.len() < 36 {
        return None;
    }
    for start in 0..=(text.len() - 36) {
        if let Some(slice) = text.get(start..start + 36)
            && looks_like_uuid(slice)
        {
            return Some(slice.to_owned());
        }
    }
    None
}

pub fn parse_agent_command(
    terminal_command: Option<&str>,
    title: Option<&str>,
) -> Option<(String, Option<String>, Option<String>)> {
    let cmd = terminal_command.unwrap_or("").trim();
    let pane_title = title.unwrap_or("").trim();

    if cmd.contains("vc-agent-workshop.py") && cmd.contains("launcher") {
        return None;
    }
    if pane_title.eq_ignore_ascii_case("launchpad") {
        return None;
    }

    let mut provider: Option<String> = None;
    let mut provider_session_id: Option<String> = None;
    let mut workspace: Option<String> = None;

    if !cmd.is_empty() {
        let tokens: Vec<&str> = cmd
            .split_whitespace()
            .map(|t| t.trim_matches(|c| c == '"' || c == '\''))
            .collect();
        // A provider name in a filename, prompt or option is not a launch.
        let mut args = tokens.as_slice();
        while let Some((word, rest)) = args.split_first() {
            let base = Path::new(word).file_name()?.to_str()?;
            if matches!(base, "env" | "exec" | "command" | "nohup" | "--" | "-i")
                || word.contains('=')
            {
                args = rest;
                continue;
            }
            provider = match base {
                "x9run" | "vibecrafted" => match rest {
                    ["init" | "resume" | "fork" | "run" | "implement", name, ..] => {
                        normalize_provider(name)
                    },
                    [name, ..] => normalize_provider(name),
                    [] => None,
                },
                _ => normalize_provider(base),
            }
            .map(str::to_owned);
            break;
        }
        for (idx, tok) in tokens.iter().enumerate() {
            if matches!(*tok, "--session" | "--resume" | "-s")
                && let Some(val) = tokens.get(idx + 1)
                && !val.starts_with('-')
            {
                provider_session_id = Some((*val).to_owned());
            } else if let Some(val) = tok.strip_prefix("--session=") {
                provider_session_id = Some(val.to_owned());
            } else if matches!(*tok, "--root" | "--repo" | "--cwd")
                && let Some(val) = tokens.get(idx + 1)
            {
                workspace = Some((*val).to_owned());
            } else if let Some(val) = tok
                .strip_prefix("--root=")
                .or_else(|| tok.strip_prefix("--repo="))
            {
                workspace = Some(val.to_owned());
            }
        }
    }

    if provider.is_none() && !pane_title.is_empty() {
        for segment in pane_title.split('·') {
            if let Some(norm) = normalize_provider(segment) {
                provider = Some(norm.to_owned());
                break;
            }
        }
    }

    let provider = provider?;
    if provider_session_id.is_none() && !cmd.is_empty() {
        provider_session_id = find_uuid_in_str(cmd);
    }

    Some((provider, provider_session_id, workspace))
}

fn parse_kdl_string_or_raw(raw_val: &str) -> String {
    let trimmed = raw_val.trim();
    if trimmed.starts_with('"')
        && trimmed.ends_with('"')
        && let Ok(parsed) = serde_json::from_str::<String>(trimmed)
    {
        return parsed;
    }
    trimmed.trim_matches('"').to_owned()
}

fn parse_session_metadata_kdl(contents: &str) -> ParsedSessionMetadata {
    let mut meta = ParsedSessionMetadata::default();
    let mut in_tabs = false;
    let mut in_tab = false;
    let mut cur_tab_pos: Option<usize> = None;
    let mut cur_tab_name: Option<String> = None;

    let mut in_panes = false;
    let mut in_pane = false;
    let mut cur_pane = ParsedPaneMetadata::default();

    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if line == "tabs {" {
            in_tabs = true;
            continue;
        }
        if line == "panes {" {
            in_panes = true;
            continue;
        }
        if in_tabs {
            if line == "tab {" {
                in_tab = true;
                cur_tab_pos = None;
                cur_tab_name = None;
                continue;
            }
            if line == "}" && in_tab {
                in_tab = false;
                if let Some(pos) = cur_tab_pos.take() {
                    meta.tabs.insert(
                        pos,
                        cur_tab_name
                            .take()
                            .unwrap_or_else(|| format!("Tab #{}", pos + 1)),
                    );
                }
                continue;
            }
            if line == "}" {
                in_tabs = false;
                continue;
            }
            if in_tab && let Some((key, val)) = line.split_once(char::is_whitespace) {
                match key {
                    "position" => cur_tab_pos = val.trim().parse::<usize>().ok(),
                    "name" => cur_tab_name = Some(parse_kdl_string_or_raw(val)),
                    _ => {},
                }
            }
            continue;
        }
        if in_panes {
            if line == "pane {" {
                in_pane = true;
                cur_pane = ParsedPaneMetadata::default();
                continue;
            }
            if line == "}" && in_pane {
                in_pane = false;
                meta.panes.push(std::mem::take(&mut cur_pane));
                continue;
            }
            if line == "}" {
                in_panes = false;
                continue;
            }
            if in_pane && let Some((key, val)) = line.split_once(char::is_whitespace) {
                let v = val.trim();
                match key {
                    "id" => cur_pane.id = v.parse::<u32>().ok(),
                    "is_plugin" => cur_pane.is_plugin = v == "true",
                    "exited" => cur_pane.exited = v == "true",
                    "title" => cur_pane.title = Some(parse_kdl_string_or_raw(v)),
                    "terminal_command" => {
                        cur_pane.terminal_command = Some(parse_kdl_string_or_raw(v))
                    },
                    "tab_position" => cur_pane.tab_position = v.parse::<usize>().ok(),
                    _ => {},
                }
            }
            continue;
        }

        if let Some((key, val)) = line.split_once(char::is_whitespace) {
            match key {
                "connected_clients" => {
                    meta.connected_clients = val.trim().parse::<usize>().unwrap_or(0)
                },
                "web_client_count" => {
                    meta.web_client_count = val.trim().parse::<usize>().unwrap_or(0)
                },
                _ => {},
            }
        }
    }
    meta
}

pub fn default_x9bus_bridge_dir() -> Option<PathBuf> {
    if let Ok(override_dir) = std::env::var("VC_X9BUS_BRIDGE_DIR") {
        let trimmed = override_dir.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    std::env::var("HOME")
        .ok()
        .filter(|h| !h.trim().is_empty())
        .map(|h| PathBuf::from(h).join(".x9bus/agent-bridge"))
}

pub fn load_x9bus_bindings(bridge_dir: &Path) -> BTreeMap<String, X9BusChannelBinding> {
    let mut by_channel: BTreeMap<String, X9BusChannelBinding> = BTreeMap::new();
    let bindings_path = bridge_dir.join("vc.agent-audience-binding.v1.json");
    if let Ok(raw) = fs::read_to_string(&bindings_path)
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
        && let Some(bindings) = val.get("bindings").and_then(|b| b.as_object())
    {
        for (ch, entry) in bindings {
            let display_name = entry
                .get("display_name")
                .or_else(|| entry.get("audience"))
                .and_then(|v| v.as_str())
                .unwrap_or(ch)
                .to_owned();
            let raw_prov = entry.get("provider").and_then(|v| v.as_str());
            let provider = raw_prov.map(|p| normalize_provider(p).unwrap_or(p).to_owned());
            by_channel.insert(
                ch.clone(),
                X9BusChannelBinding {
                    channel: ch.clone(),
                    display_name,
                    audience: entry
                        .get("audience")
                        .and_then(|v| v.as_str())
                        .map(str::to_owned),
                    provider,
                    provider_session_id: entry
                        .get("provider_session_id")
                        .and_then(|v| v.as_str())
                        .map(str::to_owned),
                    follower_pid: None,
                    follower_alive: false,
                    frame_session: None,
                    frame_pane_id: None,
                    workspace: None,
                    model: None,
                },
            );
        }
    }

    let leases_dir = bridge_dir.join("leases");
    if let Ok(entries) = fs::read_dir(&leases_dir) {
        let mut lease_paths: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
            .collect();
        lease_paths.sort();

        for path in lease_paths {
            let Ok(raw) = fs::read_to_string(&path) else {
                continue;
            };
            let Ok(lease) = serde_json::from_str::<serde_json::Value>(&raw) else {
                continue;
            };
            if lease.get("active").and_then(|v| v.as_bool()) != Some(true) {
                continue;
            }
            let Some(bus) = lease.get("bus").and_then(|v| v.as_str()) else {
                continue;
            };
            let Some(channel) = extract_channel_from_bus_path(bus) else {
                continue;
            };
            let pid = lease
                .get("pid")
                .and_then(|v| v.as_i64())
                .and_then(|p| i32::try_from(p).ok());
            let alive = pid.is_some_and(pid_is_alive);
            let lease_sid = lease
                .get("provider_session_id")
                .and_then(|v| v.as_str())
                .map(str::to_owned);
            let frame = lease.get("frame");
            let frame_session = frame
                .and_then(|f| f.get("session"))
                .and_then(|v| v.as_str())
                .map(str::to_owned);
            let frame_pane_id = frame
                .and_then(|f| f.get("pane_id"))
                .and_then(|v| v.as_u64())
                .and_then(|id| u32::try_from(id).ok());
            let workspace = lease
                .get("repository_root")
                .or_else(|| lease.get("workspace"))
                .and_then(|v| v.as_str())
                .map(str::to_owned);
            let model = lease
                .get("model")
                .and_then(|v| v.as_str())
                .map(str::to_owned);

            let entry = by_channel
                .entry(channel.clone())
                .or_insert_with(|| X9BusChannelBinding {
                    channel: channel.clone(),
                    display_name: lease
                        .get("display_name")
                        .or_else(|| lease.get("name"))
                        .and_then(|v| v.as_str())
                        .unwrap_or(&channel)
                        .to_owned(),
                    audience: lease
                        .get("name")
                        .and_then(|v| v.as_str())
                        .map(str::to_owned),
                    provider: lease
                        .get("provider")
                        .and_then(|v| v.as_str())
                        .map(|p| normalize_provider(p).unwrap_or(p).to_owned()),
                    provider_session_id: lease_sid.clone(),
                    follower_pid: None,
                    follower_alive: false,
                    frame_session: None,
                    frame_pane_id: None,
                    workspace: None,
                    model: None,
                });

            let sid_matches = entry.provider_session_id.is_none()
                || entry.provider_session_id == lease_sid
                || alive;
            if sid_matches && (alive || !entry.follower_alive) {
                if lease_sid.is_some() {
                    entry.provider_session_id = lease_sid;
                }
                entry.follower_pid = pid;
                entry.follower_alive = alive;
                entry.frame_session = frame_session;
                entry.frame_pane_id = frame_pane_id;
                if workspace.is_some() {
                    entry.workspace = workspace;
                }
                if model.is_some() {
                    entry.model = model;
                }
            }
        }
    }

    by_channel
}

fn extract_channel_from_bus_path(bus: &str) -> Option<String> {
    let fname = Path::new(bus).file_name()?.to_str()?;
    let rest = fname.strip_prefix("channel-")?.strip_suffix(".jsonl")?;
    if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
        Some(rest.to_owned())
    } else {
        None
    }
}

pub fn summarize_sessions_with_paths(
    sessions: &[(String, Duration, bool)],
    curr_session: &str,
    session_info_resolver: impl Fn(&str) -> PathBuf,
    x9bus_bridge_dir: Option<&Path>,
) -> (Vec<SessionFleetSummary>, Vec<X9BusChannelBinding>) {
    let x9_bindings = x9bus_bridge_dir
        .map(load_x9bus_bindings)
        .unwrap_or_default();
    let mut x9_by_sid: HashMap<String, X9BusChannelBinding> = HashMap::new();
    for b in x9_bindings.values() {
        if let Some(sid) = &b.provider_session_id {
            x9_by_sid.insert(sid.clone(), b.clone());
        }
    }

    let mut summaries = Vec::with_capacity(sessions.len());
    let mut matched_channels: HashSet<String> = HashSet::new();

    for (session_name, duration, is_dead) in sessions {
        let is_current = curr_session == session_name;
        let age_secs = duration.as_secs();
        let age_compact = format_compact_duration(*duration);

        let meta = if !*is_dead {
            let meta_path = session_info_resolver(session_name);
            fs::read_to_string(meta_path)
                .ok()
                .map(|raw| parse_session_metadata_kdl(&raw))
                .unwrap_or_default()
        } else {
            ParsedSessionMetadata::default()
        };

        let mut terminal_panes = 0usize;
        let mut agents = Vec::new();

        for pane in &meta.panes {
            if pane.is_plugin {
                continue;
            }
            terminal_panes += 1;
            let parsed_cmd =
                parse_agent_command(pane.terminal_command.as_deref(), pane.title.as_deref());
            let mut matched_x9: Option<&X9BusChannelBinding> = None;
            if let Some((_, Some(ref sid), _)) = parsed_cmd {
                matched_x9 = x9_by_sid.get(sid);
            }
            if matched_x9.is_none() {
                matched_x9 = x9_bindings.values().find(|b| {
                    b.frame_session.as_deref() == Some(session_name.as_str())
                        && b.frame_pane_id.is_some()
                        && b.frame_pane_id == pane.id
                });
            }

            if parsed_cmd.is_none() && matched_x9.is_none() {
                continue;
            }

            if let Some(x9) = matched_x9 {
                matched_channels.insert(x9.channel.clone());
            }

            let provider = parsed_cmd
                .as_ref()
                .map(|(p, _, _)| p.clone())
                .or_else(|| matched_x9.and_then(|x| x.provider.clone()));
            let provider_session_id = parsed_cmd
                .as_ref()
                .and_then(|(_, s, _)| s.clone())
                .or_else(|| matched_x9.and_then(|x| x.provider_session_id.clone()));
            let workspace = parsed_cmd
                .as_ref()
                .and_then(|(_, _, w)| w.clone())
                .or_else(|| matched_x9.and_then(|x| x.workspace.clone()));
            let tab_name = pane
                .tab_position
                .and_then(|pos| meta.tabs.get(&pos).cloned());
            let pane_exited = pane.exited || *is_dead;
            let alive = !pane_exited;

            agents.push(SessionAgentEntry {
                pane_id: pane.id,
                tab_position: pane.tab_position,
                tab_name,
                title: pane.title.clone(),
                provider,
                provider_session_id,
                workspace,
                alive,
                pane_exited,
                x9bus_channel: matched_x9.map(|x| x.channel.clone()),
                x9bus_name: matched_x9.map(|x| x.display_name.clone()),
                x9bus_follower_alive: matched_x9.is_some_and(|x| x.follower_alive),
                model: matched_x9.and_then(|x| x.model.clone()),
            });
        }

        if *is_dead {
            for x9 in x9_bindings.values() {
                if x9.frame_session.as_deref() == Some(session_name.as_str())
                    && !matched_channels.contains(&x9.channel)
                {
                    matched_channels.insert(x9.channel.clone());
                    agents.push(SessionAgentEntry {
                        pane_id: x9.frame_pane_id,
                        tab_position: None,
                        tab_name: None,
                        title: Some(x9.display_name.clone()),
                        provider: x9.provider.clone(),
                        provider_session_id: x9.provider_session_id.clone(),
                        workspace: x9.workspace.clone(),
                        alive: false,
                        pane_exited: true,
                        x9bus_channel: Some(x9.channel.clone()),
                        x9bus_name: Some(x9.display_name.clone()),
                        x9bus_follower_alive: x9.follower_alive,
                        model: x9.model.clone(),
                    });
                }
            }
        }

        let agents_total = agents.len();
        let agents_alive = agents.iter().filter(|a| a.alive).count();
        summaries.push(SessionFleetSummary {
            name: session_name.clone(),
            is_dead: *is_dead,
            is_current,
            age_secs,
            age_compact,
            connected_clients: meta.connected_clients,
            web_clients: meta.web_client_count,
            terminal_panes,
            agents_total,
            agents_alive,
            agents_dead: agents_total.saturating_sub(agents_alive),
            agents,
        });
    }

    let roster: Vec<X9BusChannelBinding> = x9_bindings.into_values().collect();
    (summaries, roster)
}

pub fn summarize_sessions_default(
    sessions: &[(String, Duration, bool)],
    curr_session: &str,
) -> (Vec<SessionFleetSummary>, Vec<X9BusChannelBinding>) {
    let bridge = default_x9bus_bridge_dir();
    summarize_sessions_with_paths(
        sessions,
        curr_session,
        session_info_cache_file_name,
        bridge.as_deref(),
    )
}

pub fn format_agent_aware_session_line(summary: &SessionFleetSummary) -> String {
    let formatted_name = format!("\u{1b}[32;1m{}\u{1b}[m", summary.name);

    let mut channel_tags: Vec<String> = Vec::new();
    for agent in &summary.agents {
        if let (Some(ch), Some(name)) = (&agent.x9bus_channel, &agent.x9bus_name) {
            if agent.alive {
                channel_tags.push(format!("ch{ch} {name}"));
            } else {
                channel_tags.push(format!("ch{ch} {name}!"));
            }
        }
    }
    let channels_badge = if channel_tags.is_empty() {
        String::new()
    } else {
        format!(" \u{1b}[36m[{}]\u{1b}[m", channel_tags.join(", "))
    };

    if summary.is_dead {
        let mut line = format!(
            "{} (\u{1b}[31;1mEXITED\u{1b}[m - attach to resurrect){} \u{1b}[90m[{}]\u{1b}[m",
            formatted_name, channels_badge, summary.age_compact
        );
        if summary.is_current {
            line.push_str(" (current)");
        }
        return line;
    }

    let total_clients = summary.connected_clients + summary.web_clients;
    let clients_segment = if total_clients == 1 {
        " · 1 client".to_owned()
    } else if total_clients > 1 {
        format!(" · {total_clients} clients")
    } else {
        String::new()
    };

    let detail = if summary.agents_total > 0 {
        let noun = if summary.agents_total == 1 {
            "agent"
        } else {
            "agents"
        };
        let alive_colored = if summary.agents_alive == summary.agents_total {
            format!("\u{1b}[32;1m{} alive\u{1b}[m", summary.agents_alive)
        } else if summary.agents_alive > 0 {
            format!("\u{1b}[33;1m{} alive\u{1b}[m", summary.agents_alive)
        } else {
            "\u{1b}[31;1m0 alive\u{1b}[m".to_string()
        };
        format!(
            "— \u{1b}[1m{} {}\u{1b}[m ({}){}",
            summary.agents_total, noun, alive_colored, clients_segment
        )
    } else if summary.terminal_panes > 0 {
        let pane_noun = if summary.terminal_panes == 1 {
            "pane"
        } else {
            "panes"
        };
        format!(
            "— {} {}{}",
            summary.terminal_panes, pane_noun, clients_segment
        )
    } else {
        format!("— live{}", clients_segment)
    };

    let current_suffix = if summary.is_current {
        " \u{1b}[33;1m(current)\u{1b}[m"
    } else {
        ""
    };

    format!(
        "{} {}{} \u{1b}[90m[{}]\u{1b}[m{}",
        formatted_name, detail, channels_badge, summary.age_compact, current_suffix
    )
}

pub fn default_centrala_snapshot_path() -> Option<PathBuf> {
    if let Ok(override_path) = std::env::var("VC_CENTRALA_SNAPSHOT_PATH") {
        let trimmed = override_path.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    std::env::var("HOME")
        .ok()
        .filter(|h| !h.trim().is_empty())
        .map(|h| PathBuf::from(h).join(".vibecrafted/control_plane/centrala-fleet-snapshot.json"))
}

pub fn load_centrala_bridge_snapshot(path_override: Option<&Path>) -> Option<serde_json::Value> {
    let default_path = default_centrala_snapshot_path();
    let target = path_override.or(default_path.as_deref())?;
    let meta = fs::symlink_metadata(target).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let raw = fs::read_to_string(target).ok()?;
    serde_json::from_str::<serde_json::Value>(&raw).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_KDL: &str = r#"
name "x9bus"
tabs {
    tab {
        position 0
        name "Launchpad"
    }
    tab {
        position 1
        name "2 · Lena · agy · x9bus"
    }
    tab {
        position 2
        name "1 · Klaudiusz · claude · x9bus"
    }
}
panes {
    pane {
        id 0
        is_plugin false
        title "Launchpad"
        exited false
        terminal_command "bash -lc exec vc-agent-workshop.py launcher"
        tab_position 0
    }
    pane {
        id 1
        is_plugin false
        title "2 · Lena · agy · x9bus"
        exited false
        terminal_command "/usr/bin/env x9run resume agy --root /Volumes/vc-workspace/vetcoders/x9bus --session a8c17a7a-ea44-4165-ac14-4dabb1e2cbaa"
        tab_position 1
    }
    pane {
        id 2
        is_plugin false
        title "1 · Klaudiusz · claude · x9bus"
        exited true
        terminal_command "/usr/bin/env vibecrafted resume claude --repo /Volumes/vc-workspace/vetcoders/x9bus --session 11111111-2222-3333-4444-555555555555"
        tab_position 2
    }
    pane {
        id 5
        is_plugin true
        title "compact-bar"
        exited false
        plugin_url "compact-bar"
        tab_position 1
    }
}
connected_clients 1
web_client_count 0
"#;

    #[test]
    fn provider_must_occupy_a_launch_position() {
        for cmd in [
            "tail -f codex",
            "cat /tmp/claude",
            "echo x9run resume agy",
            "env MODE=test git show codex",
            "vibecrafted status codex",
        ] {
            assert_eq!(parse_agent_command(Some(cmd), None), None, "{cmd}");
        }
        for cmd in [
            "/bin/codex resume",
            "/usr/bin/env PATH=/bin exec /opt/x9run init codex",
            "vibecrafted resume codex --repo /tmp/agy",
        ] {
            assert_eq!(
                parse_agent_command(Some(cmd), None).unwrap().0,
                "codex",
                "{cmd}"
            );
        }
        assert_eq!(
            parse_agent_command(None, Some("5 · Test · agy · repo"))
                .unwrap()
                .0,
            "agy"
        );
    }

    #[test]
    fn summarizes_live_and_exited_agent_counts_and_formats_operator_line() {
        let tmp = tempfile::tempdir().unwrap();
        let meta_dir = tmp.path().join("meta");
        fs::create_dir_all(&meta_dir).unwrap();
        fs::write(meta_dir.join("x9bus.kdl"), SAMPLE_KDL).unwrap();

        let bridge_dir = tmp.path().join("bridge");
        fs::create_dir_all(bridge_dir.join("leases")).unwrap();
        fs::write(
            bridge_dir.join("vc.agent-audience-binding.v1.json"),
            r#"{"bindings":{"2":{"audience":"lena","display_name":"Lena","provider":"agy","provider_session_id":"a8c17a7a-ea44-4165-ac14-4dabb1e2cbaa"}}}"#,
        )
        .unwrap();

        let sessions = vec![
            (
                "x9bus".to_owned(),
                Duration::from_secs(5 * 86_400 + 8 * 3_600 + 58 * 60),
                false,
            ),
            ("old-repo".to_owned(), Duration::from_secs(7200), true),
        ];
        let (summaries, _roster) = summarize_sessions_with_paths(
            &sessions,
            "x9bus",
            |name| meta_dir.join(format!("{name}.kdl")),
            Some(&bridge_dir),
        );

        assert_eq!(summaries.len(), 2);
        assert_eq!(summaries[0].agents_total, 2);
        assert_eq!(summaries[0].agents_alive, 1);
        assert_eq!(summaries[0].agents_dead, 1);
        assert_eq!(summaries[0].connected_clients, 1);

        let line = format_agent_aware_session_line(&summaries[0]);
        let stripped =
            String::from_utf8(strip_ansi_escapes::strip(line.as_bytes()).unwrap()).unwrap();
        assert_eq!(
            stripped,
            "x9bus — 2 agents (1 alive) · 1 client [ch2 Lena] [5d 8h] (current)"
        );

        let dead_line = format_agent_aware_session_line(&summaries[1]);
        let dead_stripped =
            String::from_utf8(strip_ansi_escapes::strip(dead_line.as_bytes()).unwrap()).unwrap();
        assert_eq!(
            dead_stripped,
            "old-repo (EXITED - attach to resurrect) [2h]"
        );
    }

    #[test]
    fn centrala_snapshot_loader_rejects_symlinks_and_reads_valid_json() {
        let tmp = tempfile::tempdir().unwrap();
        let snap = tmp.path().join("centrala-fleet-snapshot.json");
        fs::write(
            &snap,
            r#"{"schema":"vibecrafted.centrala-bridge.snapshot.v1","counts":{"cards_open":3}}"#,
        )
        .unwrap();
        let loaded = load_centrala_bridge_snapshot(Some(&snap)).unwrap();
        assert_eq!(loaded["schema"], "vibecrafted.centrala-bridge.snapshot.v1");

        #[cfg(unix)]
        {
            let link = tmp.path().join("symlink.json");
            std::os::unix::fs::symlink(&snap, &link).unwrap();
            assert!(load_centrala_bridge_snapshot(Some(&link)).is_none());
        }
    }
}
