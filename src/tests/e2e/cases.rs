#![allow(unused)]

use insta::assert_snapshot;
use zellij_utils::{
    pane_size::Size,
    position::{Column, Line, Position},
};

use rand::Rng;
use regex::Regex;

use std::fmt::Write;
use std::path::Path;

use crate::tests::e2e::steps::{
    check_focus_on_second_tab, check_second_tab_opened, check_third_tab_is_left_wrapped,
    check_third_tab_is_right_wrapped, check_third_tab_moved_left,
    check_third_tab_moved_to_beginning, check_third_tab_opened, move_tab_left, move_tab_right,
    new_tab, switch_focus_to_left_tab, type_second_tab_content,
};

use super::remote_runner::{RemoteRunner, RemoteTerminal, Step};

pub const QUIT: [u8; 1] = [17]; // ctrl-q
pub const ESC: [u8; 1] = [27];
pub const ENTER: [u8; 1] = [13]; // '\r'
pub const SPACE: [u8; 1] = [32];
pub const LOCK_MODE: [u8; 1] = [7]; // ctrl-g

pub const MOVE_FOCUS_LEFT_IN_NORMAL_MODE: [u8; 2] = [27, 104]; // alt-h
pub const MOVE_FOCUS_RIGHT_IN_NORMAL_MODE: [u8; 2] = [27, 108]; // alt-l

pub const PANE_MODE: [u8; 1] = [16]; // ctrl-p
pub const TMUX_MODE: [u8; 1] = [2]; // ctrl-b
pub const SPAWN_TERMINAL_IN_PANE_MODE: [u8; 1] = [110]; // n
pub const MOVE_FOCUS_IN_PANE_MODE: [u8; 1] = [112]; // p
pub const SPLIT_DOWN_IN_PANE_MODE: [u8; 1] = [100]; // d
pub const SPLIT_RIGHT_IN_PANE_MODE: [u8; 1] = [114]; // r
pub const SPLIT_RIGHT_IN_TMUX_MODE: [u8; 1] = [37]; // %
pub const TOGGLE_ACTIVE_TERMINAL_FULLSCREEN_IN_PANE_MODE: [u8; 1] = [102]; // f
pub const TOGGLE_FLOATING_PANES: [u8; 1] = [119]; // w
pub const CLOSE_PANE_IN_PANE_MODE: [u8; 1] = [120]; // x
pub const MOVE_FOCUS_DOWN_IN_PANE_MODE: [u8; 1] = [106]; // j
pub const MOVE_FOCUS_UP_IN_PANE_MODE: [u8; 1] = [107]; // k
pub const MOVE_FOCUS_LEFT_IN_PANE_MODE: [u8; 1] = [104]; // h
pub const MOVE_FOCUS_RIGHT_IN_PANE_MODE: [u8; 1] = [108]; // l
pub const RENAME_PANE_MODE: [u8; 1] = [99]; // c

pub const SCROLL_MODE: [u8; 1] = [19]; // ctrl-s
pub const SCROLL_UP_IN_SCROLL_MODE: [u8; 1] = [107]; // k
pub const SCROLL_DOWN_IN_SCROLL_MODE: [u8; 1] = [106]; // j
pub const SCROLL_PAGE_UP_IN_SCROLL_MODE: [u8; 1] = [2]; // ctrl-b
pub const SCROLL_PAGE_DOWN_IN_SCROLL_MODE: [u8; 1] = [6]; // ctrl-f
pub const EDIT_SCROLLBACK: [u8; 1] = [101]; // e

pub const RESIZE_MODE: [u8; 1] = [14]; // ctrl-n
pub const RESIZE_DOWN_IN_RESIZE_MODE: [u8; 1] = [106]; // j
pub const RESIZE_UP_IN_RESIZE_MODE: [u8; 1] = [107]; // k
pub const RESIZE_LEFT_IN_RESIZE_MODE: [u8; 1] = [104]; // h
pub const RESIZE_RIGHT_IN_RESIZE_MODE: [u8; 1] = [108]; // l

pub const TAB_MODE: [u8; 1] = [20]; // ctrl-t
pub const NEW_TAB_IN_TAB_MODE: [u8; 1] = [110]; // n
pub const SWITCH_NEXT_TAB_IN_TAB_MODE: [u8; 1] = [108]; // l
pub const SWITCH_PREV_TAB_IN_TAB_MODE: [u8; 1] = [104]; // h
pub const CLOSE_TAB_IN_TAB_MODE: [u8; 1] = [120]; // x
pub const RENAME_TAB_MODE: [u8; 1] = [114]; // r

pub const MOVE_TAB_LEFT: [u8; 2] = [27, 105]; // Alt + i
pub const MOVE_TAB_RIGHT: [u8; 2] = [27, 111]; // Alt + o

pub const SESSION_MODE: [u8; 1] = [15]; // ctrl-o
pub const DETACH_IN_SESSION_MODE: [u8; 1] = [100]; // d
pub const VOC_IN_SESSION_MODE: [u8; 1] = [118]; // v

pub const BRACKETED_PASTE_START: [u8; 6] = [27, 91, 50, 48, 48, 126]; // \u{1b}[200~
pub const BRACKETED_PASTE_END: [u8; 6] = [27, 91, 50, 48, 49, 126]; // \u{1b}[201
pub const SLEEP: [u8; 0] = [];

pub const SECOND_TAB_CONTENT: [u8; 14] =
    [84, 97, 98, 32, 35, 50, 32, 99, 111, 110, 116, 101, 110, 116]; // Tab #2 content

pub fn sgr_mouse_report(position: Position, button: u8) -> Vec<u8> {
    // button: (release is with lower case m, not supported here yet)
    // 0 => left click
    // 2 => right click
    // 64 => scroll up
    // 65 => scroll down
    let Position { line, column } = position;
    format!("\u{1b}[<{};{};{}M", button, column.0, line.0)
        .as_bytes()
        .to_vec()
}

fn sgr_mouse_release_report(position: Position, button: u8) -> Vec<u8> {
    let Position { line, column } = position;
    format!("\u{1b}[<{};{};{}m", button, column.0, line.0)
        .as_bytes()
        .to_vec()
}

fn voc_chip_click_position(remote_terminal: &RemoteTerminal) -> Option<Position> {
    let top_line = remote_terminal.lines().into_iter().next()?;
    let voc_start = top_line.find("Voc")?;
    // SGR mouse coordinates are 1-based display cells, not Unicode scalar
    // indices. The Vibecrafted wordmark contains wide glyphs, so counting
    // chars points left of the chip in the real frame. Aim at its middle.
    let click_column = zellij_utils::shared::ansi_len(&top_line[..voc_start]) + 2;
    Some(Position::new(1, click_column.try_into().ok()?))
}

fn click_voc_chip(remote_terminal: &mut RemoteTerminal) -> bool {
    let Some(position) = voc_chip_click_position(remote_terminal) else {
        return false;
    };
    remote_terminal.send_key(&sgr_mouse_report(position, 0));
    remote_terminal.send_key(&sgr_mouse_release_report(position, 0));
    true
}

#[test]
#[ignore]
pub fn voc_chip_opens_and_focuses_single_host_console() {
    let fake_win_size = Size {
        cols: 140,
        rows: 32,
    };
    RemoteRunner::kill_running_sessions(fake_win_size);
    let mut runner = RemoteRunner::new_mirrored_session_with_layout(fake_win_size, "voc-host.kdl")
        .add_step(Step {
            name: "Click the Voc chip",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                remote_terminal.top_bar_appears() && click_voc_chip(&mut remote_terminal)
            },
        })
        .add_step(Step {
            name: "Voc process is alive in the host pane",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                remote_terminal.snapshot_contains("VOC_E2E_READY launch=1")
            },
        })
        .add_step(Step {
            name: "Hide the Voc floating pane",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                if !remote_terminal.snapshot_contains("VOC_E2E_READY launch=1") {
                    return false;
                }
                remote_terminal.send_key(&PANE_MODE);
                std::thread::sleep(std::time::Duration::from_millis(100));
                remote_terminal.send_key(&TOGGLE_FLOATING_PANES);
                true
            },
        })
        .add_step(Step {
            name: "Voc pane is hidden before the repeat click",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                !remote_terminal.snapshot_contains("VOC_E2E_READY launch=1")
            },
        })
        .add_step(Step {
            name: "Click Voc again to focus it",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                remote_terminal.top_bar_appears() && click_voc_chip(&mut remote_terminal)
            },
        })
        .add_step(Step {
            name: "Second click focuses instead of spawning",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                std::thread::sleep(std::time::Duration::from_millis(500));
                remote_terminal.snapshot_contains("VOC_E2E_READY launch=1")
                    && !remote_terminal.snapshot_contains("VOC_E2E_READY launch=2")
            },
        })
        .add_step(Step {
            name: "Hide Voc again before the keybind",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                if !remote_terminal.snapshot_contains("VOC_E2E_READY launch=1") {
                    return false;
                }
                remote_terminal.send_key(&PANE_MODE);
                std::thread::sleep(std::time::Duration::from_millis(100));
                remote_terminal.send_key(&TOGGLE_FLOATING_PANES);
                true
            },
        })
        .add_step(Step {
            name: "Session-v keybind focuses the same Voc pane",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                if remote_terminal.snapshot_contains("VOC_E2E_READY launch=1") {
                    return false;
                }
                remote_terminal.send_key(&SESSION_MODE);
                std::thread::sleep(std::time::Duration::from_millis(100));
                remote_terminal.send_key(&VOC_IN_SESSION_MODE);
                true
            },
        })
        .add_step(Step {
            name: "Keybind also preserves the singleton",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                std::thread::sleep(std::time::Duration::from_millis(500));
                remote_terminal.snapshot_contains("VOC_E2E_READY launch=1")
                    && !remote_terminal.snapshot_contains("VOC_E2E_READY launch=2")
            },
        });
    runner.run_all_steps();
}

#[test]
#[ignore]
pub fn voc_chip_missing_binary_keeps_a_readable_host_pane() {
    let fake_win_size = Size {
        cols: 140,
        rows: 32,
    };
    RemoteRunner::kill_running_sessions(fake_win_size);
    let mut runner = RemoteRunner::new_mirrored_session_with_layout(fake_win_size, "voc-host.kdl")
        .add_step(Step {
            name: "Make the fixture resolver report a missing voc binary",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                if !remote_terminal.top_bar_appears() {
                    return false;
                }
                remote_terminal.send_key(b"touch \"$XDG_CACHE_HOME/force-voc-missing\"\n");
                std::thread::sleep(std::time::Duration::from_millis(100));
                true
            },
        })
        .add_step(Step {
            name: "Click Voc with no resolvable binary",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                click_voc_chip(&mut remote_terminal)
            },
        })
        .add_step(Step {
            name: "Missing voc stays readable in the host pane",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                remote_terminal.snapshot_contains(
                    "Voc console unavailable: the resolved voc binary is missing.",
                )
            },
        });
    runner.run_all_steps();
}

// what we do here is adjust snapshots for various race conditions that should hopefully be
// temporary until we can fix them - when adding stuff here, please add a detailed comment
// explaining the race condition and what needs to be done to solve it
/// ` BASE ` (Powerline) or trailing ` BASE` (flat chrome) is the swap-layout
/// ribbon. On the tab bar it replaces trailing spaces after the plugins load.
/// Put the spaces back when nothing follows it. Longest marker first so a
/// Powerline ribbon is not mistaken for its inner ` BASE`.
fn blank_inline_base_ribbon(snapshot: &str) -> String {
    let markers = [" BASE ", " BASE"];
    let ends_with_newline = snapshot.ends_with('\n');
    let mut lines = snapshot
        .lines()
        .map(|line| {
            for marker in markers {
                let Some(start) = line.rfind(marker) else {
                    continue;
                };
                if !line[start + marker.len()..]
                    .chars()
                    .all(|character| character == ' ')
                {
                    continue;
                }
                let char_start = line[..start].chars().count();
                let width = marker.chars().count();
                let mut chars: Vec<char> = line.chars().collect();
                for slot in chars.iter_mut().skip(char_start).take(width) {
                    *slot = ' ';
                }
                return chars.into_iter().collect();
            }
            line.to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n");
    if ends_with_newline {
        lines.push('\n');
    }
    lines
}

/// A background workspace session is created beside the e2e session and
/// sometimes is still absent when the snapshot lands. Its friendly title is
/// `Workspace` (empty name or a generated UUID). The rail now prints the raw
/// session name from `vc-frame ls`, so the same row can read `01 ○`,
/// `01 ○ Workspace`, or `01 ○ <uuid>`. Drop that one unfocused row, renumber
/// the e2e session back to `01`, and shift only the left rail so the pane
/// text stays on the same lines.
fn drop_optional_unfocused_workspace_session(snapshot: &str) -> String {
    let ends_with_newline = snapshot.ends_with('\n');
    let mut lines: Vec<String> = snapshot.lines().map(str::to_owned).collect();
    let Some(row) = lines.iter().position(|line| {
        line.split_once('│')
            .is_some_and(|(left, _)| is_optional_workspace_rail_cell(left))
    }) else {
        return snapshot.to_owned();
    };
    let Some(next_left) = lines
        .get(row + 1)
        .and_then(|line| line.split_once('│').map(|(left, _)| left.to_owned()))
    else {
        return snapshot.to_owned();
    };
    if !next_left.trim_start().starts_with("02 ") {
        return snapshot.to_owned();
    }
    if row > 0 {
        lines[row - 1] = lines[row - 1].replacen("SESSIONS 2", "SESSIONS 1", 1);
    }
    let mut index = row;
    while index + 1 < lines.len() {
        let Some((dest_left, dest_right)) = lines[index].split_once('│') else {
            break;
        };
        let dest_width = dest_left.chars().count();
        let dest_right = dest_right.to_owned();
        let Some((src_left, _)) = lines[index + 1].split_once('│') else {
            break;
        };
        let mut src_left = src_left.to_owned();
        if index == row {
            let indent = src_left
                .chars()
                .take_while(|character| *character == ' ')
                .count();
            let trimmed: String = src_left.chars().skip(indent).collect();
            if let Some(rest) = trimmed.strip_prefix("02 ") {
                src_left = format!("{}01 {rest}", " ".repeat(indent));
            }
        }
        lines[index] = format!("{}│{dest_right}", fit_to_columns(&src_left, dest_width));
        index += 1;
    }
    if let Some((left, right)) = lines[index].split_once('│') {
        let width = left.chars().count();
        lines[index] = format!("{}│{right}", " ".repeat(width));
    }
    let mut joined = lines.join("\n");
    if ends_with_newline {
        joined.push('\n');
    }
    joined
}

fn is_optional_workspace_rail_cell(left: &str) -> bool {
    let left = left.trim();
    if left == "01 ○" || left == "01 ○ Workspace" {
        return true;
    }
    let Some(name) = left.strip_prefix("01 ○ ") else {
        return false;
    };
    // `friendly_session_title` still calls an empty name or a UUID "Workspace".
    // A clipped UUID is only hex and hyphens; real e2e session names are not.
    name == "Workspace"
        || (name.chars().filter(|c| c.is_ascii_hexdigit()).count() >= 8
            && name.chars().all(|c| c.is_ascii_hexdigit() || c == '-'))
}

fn fit_to_columns(text: &str, width: usize) -> String {
    let mut chars: Vec<char> = text.chars().collect();
    if chars.len() < width {
        chars.extend(std::iter::repeat_n(' ', width - chars.len()));
    }
    chars.into_iter().collect()
}

/// The active compact-bar chip is `◉ <label>  x`. A default tab keeps the
/// literal `Tab #1` until the command label replaces it. Restore that literal
/// and move the difference into the widest interior gap, which is the bar's
/// flex padding.
fn stabilize_compact_default_tab_label(snapshot: &str) -> String {
    let chip = Regex::new(r"◉ (.+?)  x").unwrap();
    let ends_with_newline = snapshot.ends_with('\n');
    let mut lines = snapshot
        .lines()
        .map(|line| {
            let Some(name) = chip
                .captures(line)
                .and_then(|captures| captures.get(1))
                .map(|name| name.as_str())
            else {
                return line.to_owned();
            };
            if name == "Tab #1" {
                return line.to_owned();
            }
            let canonical = "Tab #1";
            let replaced = line.replacen(&format!("◉ {name}  x"), &format!("◉ {canonical}  x"), 1);
            resize_widest_interior_gap(
                &replaced,
                canonical.chars().count() as isize - name.chars().count() as isize,
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    if ends_with_newline {
        lines.push('\n');
    }
    lines
}

/// `delta` is how many columns the line grew. Give them back to, or take them
/// from, the widest run of spaces that is not the leading indent.
fn resize_widest_interior_gap(line: &str, delta: isize) -> String {
    if delta == 0 {
        return line.to_owned();
    }
    let chars: Vec<char> = line.chars().collect();
    let mut best: Option<(usize, usize)> = None;
    let mut index = 0;
    while index < chars.len() {
        if chars[index] != ' ' {
            index += 1;
            continue;
        }
        let start = index;
        while index < chars.len() && chars[index] == ' ' {
            index += 1;
        }
        if start == 0 {
            continue;
        }
        let len = index - start;
        if best.is_none_or(|(_, best_len)| len > best_len) {
            best = Some((start, len));
        }
    }
    let Some((start, len)) = best else {
        return line.to_owned();
    };
    let mut resized = chars;
    if delta > 0 {
        let remove = (delta as usize).min(len.saturating_sub(1));
        resized.drain(start..start + remove);
    } else {
        resized.splice(start..start, std::iter::repeat_n(' ', (-delta) as usize));
    }
    resized.into_iter().collect()
}

fn account_for_races_in_snapshot(snapshot: String) -> String {
    // these replacements need to be done because plugins set themselves as "unselectable" at runtime
    // when they are loaded - since they are loaded asynchronously, sometimes the "BASE" indication
    // (which should only happen if there's more than one selectable pane) is rendered and
    // sometimes it isn't - this removes it entirely
    //
    // to fix this, we should set plugins as unselectable in the layout (before they are loaded),
    // once that happens, we should be able to remove this hack (and adjust the snapshots for the
    // trailing spaces that we had to get rid of here)
    let base_replace = Regex::new(r"Alt <\[\]>  BASE \s*\n").unwrap();
    let base_replace_tmux_mode_1 = Regex::new(r"Alt \[\|SPACE\|Alt \]  BASE \s*\n").unwrap();
    let base_replace_tmux_mode_2 = Regex::new(r"Alt \[\|Alt \]\|SPACE  BASE \s*\n").unwrap();
    // Flat chrome paints the same race without Powerline. Keep the
    // width-losing strip so committed snapshots that
    // already dropped those columns still match.
    let base_replace_flat = Regex::new(r"  Alt <\[\]>  BASE\s*\n").unwrap();
    let base_replace_tmux_mode_1_flat = Regex::new(r"  Alt \[\|SPACE\|Alt \]  BASE\s*\n").unwrap();
    let base_replace_tmux_mode_2_flat = Regex::new(r"  Alt \[\|Alt \]\|SPACE  BASE\s*\n").unwrap();
    let eol_arrow_replace = Regex::new(r"\s*\n").unwrap();
    // Right-edge fleet/host cockpit is non-deterministic across CI hosts
    // (LIVE count, CPU%, MEM, DISK free, HEALTH). Strip it so chrome diffs
    // stay about product layout, not runner load. Segments can appear in any
    // order or subset (e.g. only MEM|DISK|HEALTH when LIVE is zero/absent).
    let live_replace = Regex::new(r"LIVE[ \t]+(?:\d+|\?)(?:↗)?[ \t]*").unwrap();
    let rail_live_replace = Regex::new(r"Live (?:\d+|…)").unwrap();
    let cockpit_seg_replace =
        Regex::new(r"(?:\| )?(?:(?:CPU|MEM|DISK|HDD) [^|\n]*|HEALTH (?:ok|!!|!|\?))").unwrap();
    // Rotating startup tips and the default-mode bottom tip chip row race with
    // snapshot timing (present/absent, and tip body changes). Strip them so
    // chrome diffs stay about layout, not tip rotation.
    let tip_line_replace = Regex::new(r"(?m)^ *Tip:.*\n?").unwrap();
    let alt_tip_replace = Regex::new(r"(?m)^ *Alt \+ .*\n?").unwrap();
    // Scroll-position totals vary with fixture prompt/newline edge cases
    // (e.g. 1/3 vs 1/4) while still proving scroll mode is active.
    let scroll_indicator_replace = Regex::new(r"SCROLL:\s*\d+/\d+").unwrap();
    // Shells can repaint the prompt between the echoed `echo $?` command and
    // its output. Keep the status line while ignoring whether the input echo
    // survived that repaint.
    let echo_status_command_replace = Regex::new(r"(?m)^(│\$) echo \$\?(\s+│)$").unwrap();
    // The status bar prints the running generation as `<semver>+g<sha8>[.dirty]`.
    // The sha is this build's commit, so a committed snapshot cannot pin it.
    let generation_replace = Regex::new(r"(\d+\.\d+\.\d+)\+g[0-9a-f]{8}(?:\.dirty)?").unwrap();
    // A missing product launcher falls through to a login shell whose prompt
    // includes the machine hostname. CI containers get a fresh id each run.
    // Swallow the prompt and the cursor that sits on it, then pad after that
    // cursor so both the cursor column and the pane border stay put.
    let shell_prompt_replace = Regex::new(r"[A-Za-z0-9][A-Za-z0-9._-]{0,63}:~\$(?: █)?").unwrap();
    let snapshot = base_replace.replace_all(&snapshot, "\n").to_string();
    let snapshot = base_replace_tmux_mode_1
        .replace_all(&snapshot, "\n")
        .to_string();
    let snapshot = base_replace_tmux_mode_2
        .replace_all(&snapshot, "\n")
        .to_string();
    let snapshot = base_replace_flat.replace_all(&snapshot, "\n").to_string();
    let snapshot = base_replace_tmux_mode_1_flat
        .replace_all(&snapshot, "\n")
        .to_string();
    let snapshot = base_replace_tmux_mode_2_flat
        .replace_all(&snapshot, "\n")
        .to_string();
    // The tab bar paints the same BASE swap-layout ribbon on the right of the
    // session line once plugins finish loading. Blank that ribbon in place.
    let snapshot = blank_inline_base_ribbon(&snapshot);
    let snapshot = live_replace.replace_all(&snapshot, "").to_string();
    let snapshot = rail_live_replace
        .replace_all(&snapshot, "Live …")
        .to_string();
    let snapshot = cockpit_seg_replace.replace_all(&snapshot, "").to_string();
    // Collapse leftover " | " runs and trailing pipes after cockpit strip.
    let pipe_ws_replace = Regex::new(r"(?: \| )+").unwrap();
    let snapshot = pipe_ws_replace.replace_all(&snapshot, " ").to_string();
    let trail_pipe_replace = Regex::new(r"\s+\|\s*$").unwrap();
    let snapshot = trail_pipe_replace.replace_all(&snapshot, "").to_string();
    let snapshot = tip_line_replace.replace_all(&snapshot, "").to_string();
    let snapshot = alt_tip_replace.replace_all(&snapshot, "").to_string();
    let snapshot = scroll_indicator_replace
        .replace_all(&snapshot, "SCROLL:  N/M")
        .to_string();
    let snapshot = echo_status_command_replace
        // Preserve the terminal-grid width while erasing the optional echo.
        .replace_all(&snapshot, "$1        $2")
        .to_string();
    let snapshot = generation_replace
        .replace_all(&snapshot, "$1+gSHA")
        .to_string();
    let snapshot = shell_prompt_replace
        .replace_all(&snapshot, |captures: &regex::Captures| {
            let matched = captures
                .get(0)
                .map(|capture| capture.as_str())
                .unwrap_or("");
            let label = if matched.ends_with('█') {
                "host:~$ █"
            } else {
                "host:~$"
            };
            if matched.len() > label.len() {
                format!("{label}{}", " ".repeat(matched.len() - label.len()))
            } else {
                label.to_owned()
            }
        })
        .to_string();

    let snapshot = eol_arrow_replace.replace_all(&snapshot, "\n").to_string();
    // The e2e session list sometimes includes an unfocused Workspace row that
    // was created in the background and sometimes does not. Drop that row
    // before the chip rewrite so both paints compare equal.
    let snapshot = drop_optional_unfocused_workspace_session(&snapshot);
    // The compact bar replaces a default "Tab #N" chip with the shell command
    // label once vc-tab-title's debounce fires. The snapshot can land on
    // either paint. Put the default chip back and keep the flex gap so the
    // right-hand cluster stays in the same columns.
    let snapshot = stabilize_compact_default_tab_label(&snapshot);
    // The status row races through three paints: chip only, chip plus the
    // long shortcut labels, then the same row with the wider published
    // generation (which compresses those labels), or the compact `g<sha>`
    // chip when full mode labels shed the semver prefix. The pane contents
    // are the assertion; the row itself is not stable across runners.
    let compact_generation_chip =
        Regex::new(r"(?:^|\s)g[0-9a-f]{7,12}(?:\.dirty)?(?:\s+[?!])?$").unwrap();
    let ends_with_newline = snapshot.ends_with('\n');
    let mut snapshot = snapshot
        .lines()
        .map(|line| {
            let trimmed = line.trim();
            let has_pane_border =
                trimmed.contains('│') || trimmed.contains('┌') || trimmed.contains('└');
            let chip = trimmed.contains("GEN ?")
                || trimmed.contains("GEN !")
                || trimmed.contains("+gSHA")
                || (!has_pane_border && compact_generation_chip.is_match(trimmed));
            // The floating-panes hint contains both "PANES" and ` ?` while
            // keybinds are still unresolved (`Press ?, <?> to hide.`). That is
            // not the mode/status row.
            let floating_hint = line.contains("FLOATING PANES VISIBLE");
            let mode_row = !has_pane_border
                && !floating_hint
                && (line.contains("LOCK") || line.contains("PANE") || line.contains("TAB"))
                && (line.contains(" !") || line.contains(" ?"));
            let shortcut_mode_row = !has_pane_border
                && !floating_hint
                && ((line.contains("LOCK")
                    && (line.contains("PANE")
                        || line.contains("TAB")
                        || line.contains("SESSION")))
                    || (line.contains("PANE") && line.contains("New"))
                    || (line.contains("TAB") && line.contains("New"))
                    || (line.contains("SEARCH")
                        && (line.contains("Scroll")
                            || line.contains("Search")
                            || line.contains("Select")
                            || line.contains("SEARCHING")
                            || line.contains("ENTERING SEARCH")))
                    || (line.contains("RESIZE")
                        && (line.contains("Increase") || line.contains("Decrease")))
                    || (line.contains("MOVE") && line.contains("Move"))
                    || (line.contains("SESSION")
                        && (line.contains("Detach")
                            || line.contains("Manager")
                            || line.contains("Session")))
                    || line.contains("RENAMING PANE")
                    || line.contains("RENAMING TAB")
                    || (line.contains("TMUX")
                        && (line.contains("Down") || line.contains("Right"))));
            // Locked mode sometimes paints only the session identity, with
            // no shortcut row and no generation chip yet.
            let bare_identity = trimmed.ends_with(" !") && !has_pane_border;
            if chip || mode_row || shortcut_mode_row || bare_identity {
                "STATUS"
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    if ends_with_newline {
        snapshot.push('\n');
    }
    snapshot
}

/// Default hide-shortcut paint once status-bar keybinds have published.
/// `floating_panes_are_visible` falls back to `?, <?>` while `ModeInfo`
/// keybinds are still empty.
const RESOLVED_FLOATING_PANES_HIDE: &str = "Press Ctrl p, <w> to hide.";
const UNRESOLVED_FLOATING_PANES_HIDE: &str = "Press ?, <?> to hide.";

fn floating_panes_keybinds_resolved(snapshot: &str) -> bool {
    snapshot.contains("(FLOATING PANES VISIBLE)")
        && snapshot.contains(RESOLVED_FLOATING_PANES_HIDE)
        && !snapshot.contains(UNRESOLVED_FLOATING_PANES_HIDE)
}

/// The optional Workspace session can occupy rail slot 01, which moves the
/// mirrored e2e session to `02 ◉ mirrored_sessions`.
fn mirrored_session_rail_ready(snapshot: &str) -> bool {
    snapshot.contains("◉ mirrored_sessions")
}

fn pane_mode_appears(snapshot: &str) -> bool {
    snapshot.contains("◫ P")
}

fn resurrected_session_ready(remote_terminal: &RemoteTerminal) -> bool {
    remote_terminal.status_bar_appears()
        && remote_terminal.tab_bar_appears()
        && floating_panes_keybinds_resolved(&remote_terminal.current_snapshot())
}

fn normalize_client_mode_badge(snapshot: String, badge_pattern: &str) -> String {
    // Match only the first badge in the compact-bar header. Identical text
    // in the terminal below belongs to the pane under test.
    let (header, pane_content) = snapshot.split_at(snapshot.find('\n').unwrap_or(snapshot.len()));
    let badge = Regex::new(badge_pattern).unwrap();
    let header = badge.replace(header, "⎮  ▷ N   ◉");
    format!("{header}{pane_content}")
}

fn normalize_watcher_current_input_mode(snapshot: String) -> String {
    // After detach/reattach only LOCKED and NORMAL are interchangeable.
    normalize_client_mode_badge(snapshot, "⎮  ⚿ L   ◉")
}

fn normalize_mirrored_guide_content(snapshot: String) -> String {
    let guide_progress = Regex::new(r" \d+/\d+ ").unwrap();
    let snapshot = guide_progress
        .replace_all(&snapshot, |captures: &regex::Captures| {
            "─".repeat(captures[0].chars().count())
        })
        .to_string();
    // Mirrored clients can also paint PANE while their peer paints NORMAL.
    let snapshot = normalize_client_mode_badge(snapshot, r"⎮  . [A-Z]   ◉");
    snapshot
        .split('\n')
        .enumerate()
        .map(|(line_index, line)| {
            if !(2..22).contains(&line_index) {
                return line.to_owned();
            }
            let mut chars: Vec<char> = line.chars().collect();
            let Some(first_border) = chars.iter().position(|character| *character == '│') else {
                return line.to_owned();
            };
            let Some(last_border) = chars.iter().rposition(|character| *character == '│') else {
                return line.to_owned();
            };
            if (4..22).contains(&line_index) {
                chars[..first_border].fill(' ');
            }
            if first_border < last_border {
                chars[first_border + 1..last_border].fill(' ');
            }
            chars.into_iter().collect()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn snapshot_normalization_ignores_dynamic_server_live_counts() {
    for count in ["?", "0", "2", "99"] {
        let snapshot = format!("status ... LIVE {count:>3}↗\n");
        assert_eq!(account_for_races_in_snapshot(snapshot), "status ... \n");
    }
}

#[test]
fn snapshot_normalization_ignores_late_compact_shell_label() {
    let pending = "        𝚅𝚒𝚋𝚎𝚌𝚛𝚊𝚏𝚝𝚎𝚍.    ⎮  ▷ N   ◉ Tab #1  x  + Tab                Voc · ✍ Composer  · Panels  1  · ❯_ Quick cmd  ☾  Aa\n";
    // "Shell" is one column shorter, so the bar's flex gap grows by one.
    let landed = "        𝚅𝚒𝚋𝚎𝚌𝚛𝚊𝚏𝚝𝚎𝚍.    ⎮  ▷ N   ◉ Shell  x  + Tab                 Voc · ✍ Composer  · Panels  1  · ❯_ Quick cmd  ☾  Aa\n";
    let pending = account_for_races_in_snapshot(pending.to_owned());
    let landed = account_for_races_in_snapshot(landed.to_owned());
    assert_eq!(pending, landed);
    assert!(pending.contains("◉ Tab #1  x"));
    assert!(!landed.contains("Shell"));
    // A spinner frame is one extra column on the same label.
    let spinning = "        𝚅𝚒𝚋𝚎𝚌𝚛𝚊𝚏𝚝𝚎𝚍.    ⎮  ▷ N   ◉ ⠦ Shell  x  + Tab               Voc · ✍ Composer  · Panels  1  · ❯_ Quick cmd  ☾  Aa\n";
    assert_eq!(account_for_races_in_snapshot(spinning.to_owned()), pending);
}

#[test]
fn snapshot_normalization_ignores_late_base_swap_ribbon() {
    let pending = " 𝚅𝚒𝚋𝚎𝚌𝚛𝚊𝚏𝚝𝚎𝚍. (e2e-test)   ◉ Tab #1  ×                                                                                  \n";
    let ribbon = " BASE ";
    let pending_chars: Vec<char> = pending.trim_end_matches('\n').chars().collect();
    let width = ribbon.chars().count();
    let landed = format!(
        "{}{ribbon}\n",
        pending_chars[..pending_chars.len() - width]
            .iter()
            .collect::<String>()
    );
    let pending = account_for_races_in_snapshot(pending.to_owned());
    let landed = account_for_races_in_snapshot(landed);
    assert_eq!(pending, landed);
    assert!(!pending.contains("BASE"));
    assert_eq!(
        account_for_races_in_snapshot("Alt <[]>  BASE \n".to_owned()),
        "\n"
    );
}

#[test]
fn snapshot_normalization_ignores_flat_base_swap_ribbon() {
    // CI job 149912385719 focus_pane_with_mouse first line (legacy width vs
    // flat race). The width-losing strip must map them onto each other.
    let pending = " 𝚅𝚒𝚋𝚎𝚌𝚛𝚊𝚏𝚝𝚎𝚍. (e2e-test)   ◉ Tab #1  ×                                                                \n";
    let landed = " 𝚅𝚒𝚋𝚎𝚌𝚛𝚊𝚏𝚝𝚎𝚍. (e2e-test)   ◉ Tab #1  ×                                                                  Alt <[]>  BASE  \n";
    let pending_n = account_for_races_in_snapshot(pending.to_owned());
    let landed_n = account_for_races_in_snapshot(landed.to_owned());
    assert_eq!(pending_n, landed_n);
    assert!(!pending_n.contains("BASE"));
    assert!(!pending_n.contains("Alt <[]>"));
    // Same-width inline BASE (bracketed_paste): blank in place, keep 120 cols.
    let pending_120 = " 𝚅𝚒𝚋𝚎𝚌𝚛𝚊𝚏𝚝𝚎𝚍. (e2e-test)   ◉ Tab #1  ×                                                                                  \n";
    let landed_120 = " 𝚅𝚒𝚋𝚎𝚌𝚛𝚊𝚏𝚝𝚎𝚍. (e2e-test)   ◉ Tab #1  ×                                                                            BASE  \n";
    let pending_120_n = account_for_races_in_snapshot(pending_120.to_owned());
    let landed_120_n = account_for_races_in_snapshot(landed_120.to_owned());
    assert_eq!(pending_120_n, landed_120_n);
    assert_eq!(pending_120_n.trim_end_matches('\n').chars().count(), 120);
    assert!(!pending_120_n.contains("BASE"));
}

#[test]
fn snapshot_normalization_keeps_floating_panes_hide_hint() {
    let unresolved = " (FLOATING PANES VISIBLE): Press ?, <?> to hide.                                                                   \n";
    let resolved = " (FLOATING PANES VISIBLE): Press Ctrl p, <w> to hide.                                                              \n";
    assert_eq!(
        account_for_races_in_snapshot(unresolved.to_owned()),
        unresolved
    );
    assert_eq!(account_for_races_in_snapshot(resolved.to_owned()), resolved);
    assert_ne!(
        account_for_races_in_snapshot(unresolved.to_owned()),
        "STATUS\n"
    );
}

fn restore_header_width(snapshot: String, width: usize) -> String {
    // Flat BASE width-losing can shrink a 120-col tab-bar line to 102 cols.
    // Snapshots recorded without that ribbon still expect the original width.
    let ends_with_newline = snapshot.ends_with('\n');
    let mut lines: Vec<String> = snapshot.lines().map(str::to_owned).collect();
    if let Some(first) = lines.first_mut() {
        let count = first.chars().count();
        if count < width {
            first.push_str(&" ".repeat(width - count));
        }
    }
    let mut restored = lines.join("\n");
    if ends_with_newline {
        restored.push('\n');
    }
    restored
}

#[test]
fn snapshot_normalization_ignores_launchpad_chip_and_workspace_row() {
    let launchpad = "        𝚅𝚒𝚋𝚎𝚌𝚛𝚊𝚏𝚝𝚎𝚍.    ⎮  ▷ N   ◉ Launchpad  x +2 + Tab           Voc · ✍ Composer  · Panels  1  · ❯_ Quick cmd  ☾  Aa \n";
    let canonical = "        𝚅𝚒𝚋𝚎𝚌𝚛𝚊𝚏𝚝𝚎𝚍.    ⎮  ▷ N   ◉ Tab #1  x +2 + Tab              Voc · ✍ Composer  · Panels  1  · ❯_ Quick cmd  ☾  Aa \n";
    assert_eq!(
        account_for_races_in_snapshot(launchpad.to_owned()),
        account_for_races_in_snapshot(canonical.to_owned())
    );
    assert!(account_for_races_in_snapshot(launchpad.to_owned()).contains("◉ Tab #1  x"));
    // A cursor block has one space before `x` and is a real tab name.
    let cursor_block = "◉ Launchpad [ ] x";
    assert!(account_for_races_in_snapshot(cursor_block.to_owned()).contains(cursor_block));

    let with_workspace = "\
SESSIONS 2 · E2e Test│pane
01 ○ Workspace      │
02 ◉ E2e Test       │BODY
   ◉ Launchpad      │
+ Open              │
                    │
";
    let without_workspace = "\
SESSIONS 1 · E2e Test│pane
01 ◉ E2e Test       │
   ◉ Launchpad      │BODY
+ Open              │
                    │
                    │
";
    assert_eq!(
        account_for_races_in_snapshot(with_workspace.to_owned()),
        account_for_races_in_snapshot(without_workspace.to_owned())
    );

    // The rail prints `vc-frame ls` names. The same optional row is then blank
    // (empty identity) or a generated UUID, and the current session is `e2e-test`.
    let with_raw_name = "\
SESSIONS 2 · e2e-test│pane
01 ○                │
02 ◉ e2e-test       │BODY
   ◉ Launchpad      │
+ Open              │
                    │
";
    let with_uuid = "\
SESSIONS 2 · e2e-test│pane
01 ○ 50042b41-2eda-4│
02 ◉ e2e-test       │BODY
   ◉ Launchpad      │
+ Open              │
                    │
";
    let without_raw_name = "\
SESSIONS 1 · e2e-test│pane
01 ◉ e2e-test       │
   ◉ Launchpad      │BODY
+ Open              │
                    │
                    │
";
    assert_eq!(
        account_for_races_in_snapshot(with_raw_name.to_owned()),
        account_for_races_in_snapshot(without_raw_name.to_owned())
    );
    assert_eq!(
        account_for_races_in_snapshot(with_uuid.to_owned()),
        account_for_races_in_snapshot(without_raw_name.to_owned())
    );
    // A real second session keeps its name and its ordinal.
    let named_peer = "\
SESSIONS 2 · e2e-test│pane
01 ○ other-session  │
02 ◉ e2e-test       │BODY
";
    assert!(account_for_races_in_snapshot(named_peer.to_owned()).contains("01 ○ other-session"));
    assert!(account_for_races_in_snapshot(named_peer.to_owned()).contains("SESSIONS 2"));
}

#[test]
fn snapshot_normalization_keeps_generation_semver_and_drops_build_sha() {
    let snapshot = "footer watcher_client_functionality !  4.5.1+ga60d44e6 ?\n";
    assert_eq!(
        account_for_races_in_snapshot(snapshot.to_owned()),
        "STATUS\n"
    );
    let dirty = "4.5.1+ga60d44e6.dirty";
    assert_eq!(account_for_races_in_snapshot(dirty.to_owned()), "STATUS");
    let local_prompt = "zellij-e2e:~$ █    │";
    let ci_prompt = "abcdefghijkl:~$ █  │";
    let normalized_local = account_for_races_in_snapshot(local_prompt.to_owned());
    let normalized_ci = account_for_races_in_snapshot(ci_prompt.to_owned());
    assert_eq!(normalized_local, normalized_ci);
    assert_eq!(
        normalized_local.chars().count(),
        local_prompt.chars().count()
    );
    assert!(normalized_local.starts_with("host:~$ █"));
    assert_eq!(
        account_for_races_in_snapshot("ab:~$ █".to_owned()),
        "host:~$ █"
    );
    assert_eq!(
        account_for_races_in_snapshot(
            "                                                                       e2e-test !\n"
                .to_owned()
        ),
        "STATUS\n"
    );
    // When host vitals populate on Locked bars, center projection is shed; the
    // HEALTH strip must not swallow the trailing generation chip that marks the
    // status row for collapse.
    assert_eq!(
        account_for_races_in_snapshot(
            " ⌃g  LOCK          LIVE  ? | CPU  120% | MEM   4.2/ 16G | DISK  30G | HEALTH ok 4.6.1+g455a3063 ?\n"
                .to_owned()
        ),
        "STATUS\n"
    );
    assert_eq!(
        account_for_races_in_snapshot(
            " ⌃g  LOCK          LIVE  ? | CPU  120% | MEM   4.2/ 16G | DISK  30G | HEALTH !! GEN ?\n"
                .to_owned()
        ),
        "STATUS\n"
    );
}

#[test]
fn snapshot_normalization_collapses_compact_short_sha_status_rows() {
    for row in [
        " ⌃g  LOCK  ⌃p  PANE  ⌃t  TAB  ⌃n  RESIZE  ⌃h  MOVE  ⌃s  SEARCH  ⌃o  SESSION     ...  g8f34893c ?",
        " ⌃ +g LOCK p PANE t TAB n RESIZE h MOVE s SEARCH o SESSION                          g8f34893c ? ",
        " F1  LOCK  F2  PANE  F3  TAB  F4  RESIZE  F5  MOVE  F6  SEARCH  ⌥F7  SESSION  ⌃F8  QUIT     g8f34893c ?",
        " ⌃g  LOCK  ⌃p  PANE  ⌃t  TAB                                                                      g8f34893c !",
        " ⌃g  LOCK  ⌃p  PANE  ⌃t  TAB                                                                      g8f34893c",
        "g8f34893c.dirty ?",
    ] {
        assert_eq!(
            account_for_races_in_snapshot(row.to_owned()),
            "STATUS",
            "expected compact status bar row to collapse: {row:?}"
        );
    }

    for pane_line in ["│ echo LOCK ? │", "│ echo g8f34893c ? │"] {
        assert_eq!(
            account_for_races_in_snapshot(pane_line.to_owned()),
            pane_line,
            "pane content must not be treated as STATUS: {pane_line:?}"
        );
    }
}

#[test]
fn snapshot_normalization_collapses_pure_shortcut_mode_rows_without_generation_chip() {
    for row in [
        " ⌃ + g LOCK p PANE t TAB n RESIZE h MOVE s SEARCH o SESSION q QUIT ",
        " ⌃g  LOCK  ⌃p  PANE  ⌃t  TAB  ⌃o  SESSION ",
        " ⌃p  PANE  n  New  hjkl  Move  x  Close  f  Fullscreen  w  Floating ",
        " ⌃t  TAB  n  New  ←→  Move  x  Close ",
        " ⌃b  TMUX  \"  Down  %  Right ",
        " ⌃s  SEARCH     s  Search  ↓↑  Scroll  PgDn|PgUp  Scroll  d|u  Scroll  e  Edit  ENTER  Select",
        " ⌃s  ENTERING SEARCH TERM     ENTER  Done  ESC  Cancel",
        " ⌃s  SEARCHING     n  Down  p  Up  c  Case",
        " ⌃n  RESIZE     hjkl  Increase  HJKL  Decrease  ENTER  Select",
        " ⌃h  MOVE     hjkl  Move  ENTER  Back",
        " ⌃o  SESSION     d  Detach  w  Manager  q  Quit",
        " ⌃p  RENAMING PANE     ENTER  Done",
        " ⌃t  RENAMING TAB     ENTER  Done",
    ] {
        assert_eq!(
            account_for_races_in_snapshot(row.to_owned()),
            "STATUS",
            "expected pure shortcut mode row to collapse: {row:?}"
        );
    }

    for untouched in [
        "│ LOCK PANE TAB SESSION │",
        "│ PANE New Move Close │",
        "│ SEARCH Scroll Search Select │",
        " (FLOATING PANES VISIBLE): Press Ctrl p, <w> to hide.",
    ] {
        assert_eq!(
            account_for_races_in_snapshot(untouched.to_owned()),
            untouched,
            "non-status line must not collapse to STATUS: {untouched:?}"
        );
    }
}

#[test]
fn mirrored_snapshot_normalization_ignores_dynamic_guide_state() {
    let snapshot = [
        "top bar",
        "rail│ Guide ───── 0/9 ┐",
        "live│dynamic guide text│",
        "row │dynamic guide text│",
        "tip │dynamic guide text│",
    ]
    .join("\n");

    assert_eq!(
        normalize_mirrored_guide_content(snapshot),
        [
            "top bar",
            "rail│ Guide ──────────┐",
            "live│                  │",
            "row │                  │",
            "    │                  │",
        ]
        .join("\n")
    );
}

#[test]
fn mirrored_snapshot_normalization_ignores_client_local_mode() {
    let normal = "𝚅𝚒𝚋𝚎𝚌𝚛𝚊𝚏𝚝𝚎𝚍. ⎮  ▷ N   ◉ Start here";
    let pane = "𝚅𝚒𝚋𝚎𝚌𝚛𝚊𝚏𝚝𝚎𝚍. ⎮  ◫ P   ◉ Start here";
    assert_eq!(
        normalize_mirrored_guide_content(format!("{pane}\n{pane}")),
        format!("{normal}\n{pane}")
    );
}

#[test]
fn resurrected_floating_panes_wait_rejects_unresolved_keybind_placeholder() {
    // Exact CI job 150034652128 / PR #32 footer paints.
    let resolved = "STATUS\n (FLOATING PANES VISIBLE): Press Ctrl p, <w> to hide.\n";
    let pending = "STATUS\n (FLOATING PANES VISIBLE): Press ?, <?> to hide.\n";
    assert!(floating_panes_keybinds_resolved(resolved));
    assert!(!floating_panes_keybinds_resolved(pending));
    assert!(!floating_panes_keybinds_resolved(
        "(FLOATING PANES VISIBLE) still loading"
    ));
}

#[test]
fn watcher_final_snapshot_normalizes_only_normal_and_locked_mode() {
    // Exact CI job 150034652128 watcher-2 first lines.
    let locked = "        𝚅𝚒𝚋𝚎𝚌𝚛𝚊𝚏𝚝𝚎𝚍.    ⎮  ⚿ L   ◉ Launchpad [ ] x +2 + Tab        Voc · ✍ Composer  · Panels  1  · ❯_ Quick cmd  ☾  Aa ";
    let normal = "        𝚅𝚒𝚋𝚎𝚌𝚛𝚊𝚏𝚝𝚎𝚍.    ⎮  ▷ N   ◉ Launchpad [ ] x +2 + Tab        Voc · ✍ Composer  · Panels  1  · ❯_ Quick cmd  ☾  Aa ";
    let pane = "        𝚅𝚒𝚋𝚎𝚌𝚛𝚊𝚏𝚝𝚎𝚍.    ⎮  ◫ P   ◉ Launchpad [ ] x +2 + Tab        Voc · ✍ Composer  · Panels  1  · ❯_ Quick cmd  ☾  Aa ";
    assert_eq!(
        normalize_watcher_current_input_mode(normal.to_owned()),
        normal
    );
    assert_eq!(
        normalize_watcher_current_input_mode(locked.to_owned()),
        normal
    );
    assert_eq!(normalize_watcher_current_input_mode(pane.to_owned()), pane);
    let header_and_pane = format!("{locked}\n{locked}");
    assert_eq!(
        normalize_watcher_current_input_mode(header_and_pane),
        format!("{normal}\n{locked}")
    );
}

// All the E2E tests are marked as "ignored" so that they can be run separately from the normal
// tests

#[test]
#[ignore]
pub fn starts_with_one_terminal() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new(fake_win_size);
        let last_snapshot = runner.take_snapshot_after(Step {
            name: "Wait for app to load",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.status_bar_appears()
                    && remote_terminal.snapshot_contains("SESSION")
                    && remote_terminal.cursor_position_is(3, 2)
                {
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        if runner.test_timed_out {
            if test_attempts > 0 {
                test_attempts -= 1;
                continue;
            }
            panic!("starts_with_one_terminal exhausted all E2E retries");
        }
        break last_snapshot;
    };

    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
pub fn split_terminals_vertically() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };

    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new(fake_win_size).add_step(Step {
            name: "Split pane to the right",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.status_bar_appears() && remote_terminal.cursor_position_is(3, 2)
                {
                    remote_terminal.send_key(&PANE_MODE);
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    remote_terminal.send_key(&SPLIT_RIGHT_IN_PANE_MODE);
                    // back to normal mode after split
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        runner.run_all_steps();
        let last_snapshot = runner.take_snapshot_after(Step {
            name: "Wait for new pane to appear",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.cursor_position_is(63, 2) && remote_terminal.status_bar_appears()
                {
                    // cursor is in the newly opened second pane
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
pub fn cannot_split_terminals_vertically_when_active_terminal_is_too_small() {
    let fake_win_size = Size { cols: 8, rows: 20 };
    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new(fake_win_size).add_step(Step {
            name: "Split pane to the right",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.cursor_position_is(3, 2)
                    && remote_terminal.snapshot_contains("...")
                {
                    remote_terminal.send_key(&PANE_MODE);
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    remote_terminal.send_key(&SPLIT_RIGHT_IN_PANE_MODE);
                    // back to normal mode after split
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        runner.run_all_steps();
        let last_snapshot = runner.take_snapshot_after_with_retries(
            Step {
                name: "Make sure only one pane appears",
                instruction: |remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.cursor_position_is(3, 2)
                        && remote_terminal.snapshot_contains("└──────┘")
                        && remote_terminal.snapshot_contains("     ...")
                    {
                        // ... is the truncated tip line
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            },
            100,
        );
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
pub fn scrolling_inside_a_pane() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new(fake_win_size)
            .add_step(Step {
                name: "Split pane to the right",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.status_bar_appears()
                        && remote_terminal.cursor_position_is(3, 2)
                    {
                        remote_terminal.send_key(&PANE_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&SPLIT_RIGHT_IN_PANE_MODE);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Fill terminal with text",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.cursor_position_is(63, 2)
                        && remote_terminal.status_bar_appears()
                    {
                        // cursor is in the newly opened second pane
                        remote_terminal.load_fixture("e2e/scrolling_inside_a_pane");
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Scroll up inside pane",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.cursor_position_is(63, 21)
                        && remote_terminal.snapshot_contains("line21")
                        && remote_terminal.status_bar_appears()
                    {
                        // all lines have been written to the pane
                        remote_terminal.send_key(&SCROLL_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&SCROLL_UP_IN_SCROLL_MODE);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            });
        runner.run_all_steps();
        let last_snapshot = runner.take_snapshot_after(Step {
            name: "Wait for scroll to finish",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.cursor_position_is(63, 21)
                    && remote_terminal.snapshot_contains("line3 ")
                    // Total can be 1/3 or 1/4 depending on prompt/newline edge
                    // cases; position after one scroll-up must still be 1.
                    && (remote_terminal.snapshot_contains("SCROLL:  1/3")
                        || remote_terminal.snapshot_contains("SCROLL:  1/4"))
                    && remote_terminal.snapshot_contains("PgDn|PgUp")
                {
                    // keyboard scrolls up 1 line; scrollback total varies slightly
                    // PgDn|PgUp only appears in the scroll mode status bar, confirming we're still in scroll mode
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
pub fn toggle_pane_fullscreen() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new(fake_win_size)
            .add_step(Step {
                name: "Split pane to the right",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.status_bar_appears()
                        && remote_terminal.cursor_position_is(3, 2)
                    {
                        remote_terminal.send_key(&PANE_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&SPLIT_RIGHT_IN_PANE_MODE);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Change newly opened pane to be fullscreen",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.cursor_position_is(63, 2)
                        && remote_terminal.status_bar_appears()
                    {
                        // cursor is in the newly opened second pane
                        remote_terminal.send_key(&PANE_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&TOGGLE_ACTIVE_TERMINAL_FULLSCREEN_IN_PANE_MODE);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            });
        runner.run_all_steps();
        let last_snapshot = runner.take_snapshot_after(Step {
            name: "Wait for pane to become fullscreen",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.cursor_position_is(3, 2)
                    && remote_terminal.snapshot_contains("LOCK")
                {
                    // cursor is in full screen pane now
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
pub fn open_new_tab() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new(fake_win_size)
            .add_step(Step {
                name: "Split pane to the right",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.status_bar_appears()
                        && remote_terminal.cursor_position_is(3, 2)
                    {
                        remote_terminal.send_key(&PANE_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&SPLIT_RIGHT_IN_PANE_MODE);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Open new tab",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.cursor_position_is(63, 2)
                        && remote_terminal.status_bar_appears()
                    {
                        // cursor is in the newly opened second pane
                        remote_terminal.send_key(&TAB_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&NEW_TAB_IN_TAB_MODE);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            });
        runner.run_all_steps();
        let last_snapshot = runner.take_snapshot_after(Step {
            name: "Wait for new tab to open",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.cursor_position_is(3, 2)
                    && remote_terminal.snapshot_contains("Tab #2")
                    && remote_terminal.mode_status_bar_appears()
                {
                    // cursor is in the newly opened second tab
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
pub fn close_tab() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new(fake_win_size)
            .add_step(Step {
                name: "Split pane to the right",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.status_bar_appears()
                        && remote_terminal.cursor_position_is(3, 2)
                    {
                        remote_terminal.send_key(&PANE_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&SPLIT_RIGHT_IN_PANE_MODE);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Open new tab",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.cursor_position_is(63, 2)
                        && remote_terminal.status_bar_appears()
                    {
                        // cursor is in the newly opened second pane
                        remote_terminal.send_key(&TAB_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&NEW_TAB_IN_TAB_MODE);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Close tab",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.cursor_position_is(3, 2)
                        && remote_terminal.snapshot_contains("Tab #2")
                        && remote_terminal.status_bar_appears()
                    {
                        // cursor is in the newly opened second tab
                        remote_terminal.send_key(&TAB_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&CLOSE_TAB_IN_TAB_MODE);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            });
        runner.run_all_steps();
        let last_snapshot = runner.take_snapshot_after(Step {
            name: "Wait for tab to close",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.snapshot_contains("Tab #1")
                    && !remote_terminal.snapshot_contains("Tab #2")
                {
                    // cursor is in the first tab again
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    assert!(last_snapshot.contains("Tab #1"));
    assert!(!last_snapshot.contains("Tab #2"));
}

#[test]
#[ignore]
pub fn move_tab_to_left() {
    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size());
        let mut runner = RemoteRunner::new(fake_win_size())
            .add_step(new_tab())
            .add_step(check_second_tab_opened())
            .add_step(new_tab())
            .add_step(check_third_tab_opened()) // should have Tab#1 >> Tab#2 >> Tab#3 (focused on Tab#3)
            .add_step(move_tab_left()); // now, it should be Tab#1 >> Tab#3 >> Tab#2

        runner.run_all_steps();

        let last_snapshot = runner.take_snapshot_after(check_third_tab_moved_left());
        if !runner.test_timed_out || test_attempts == 0 {
            break last_snapshot;
        }
        test_attempts -= 1;
    };
    assert_snapshot!(account_for_races_in_snapshot(last_snapshot));
}

fn fake_win_size() -> Size {
    Size {
        cols: 120,
        rows: 24,
    }
}

#[test]
#[ignore]
pub fn move_tab_to_right() {
    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size());
        let mut runner = RemoteRunner::new(fake_win_size())
            .add_step(new_tab())
            .add_step(check_second_tab_opened())
            .add_step(type_second_tab_content()) // allows verifying the focus later
            .add_step(new_tab())
            .add_step(check_third_tab_opened())
            .add_step(switch_focus_to_left_tab())
            .add_step(check_focus_on_second_tab()) // should have Tab#1 >> Tab#2 >> Tab#3 (focused on Tab#2)
            .add_step(move_tab_right()); // now, it should be Tab#1 >> Tab#3 >> Tab#2

        runner.run_all_steps();

        let last_snapshot = runner.take_snapshot_after(check_third_tab_moved_left());
        if !runner.test_timed_out || test_attempts == 0 {
            break last_snapshot;
        }
        test_attempts -= 1;
    };
    assert_snapshot!(account_for_races_in_snapshot(last_snapshot));
}

#[test]
#[ignore]
pub fn move_tab_to_left_until_it_wraps_around() {
    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size());
        let mut runner = RemoteRunner::new(fake_win_size())
            .add_step(new_tab())
            .add_step(check_second_tab_opened())
            .add_step(new_tab())
            .add_step(check_third_tab_opened())
            .add_step(move_tab_left())
            .add_step(check_third_tab_moved_left())
            .add_step(move_tab_left())
            .add_step(check_third_tab_moved_to_beginning()) // should have Tab#3 >> Tab#1 >> Tab#2 (focused on Tab#3)
            .add_step(move_tab_left()); // now, it should be Tab#2 >> Tab#1 >> Tab#3

        runner.run_all_steps();

        let last_snapshot = runner.take_snapshot_after(check_third_tab_is_left_wrapped());
        if !runner.test_timed_out || test_attempts == 0 {
            break last_snapshot;
        }
        test_attempts -= 1;
    };
    assert_snapshot!(account_for_races_in_snapshot(last_snapshot));
}

#[test]
#[ignore]
pub fn move_tab_to_right_until_it_wraps_around() {
    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size());
        let mut runner = RemoteRunner::new(fake_win_size())
            .add_step(new_tab())
            .add_step(check_second_tab_opened())
            .add_step(new_tab())
            .add_step(check_third_tab_opened()) // should have Tab#1 >> Tab#2 >> Tab#3 (focused on Tab#3)
            .add_step(move_tab_right()); // now, it should be Tab#3 >> Tab#2 >> Tab#1

        runner.run_all_steps();

        let last_snapshot = runner.take_snapshot_after(check_third_tab_is_right_wrapped());
        if !runner.test_timed_out || test_attempts == 0 {
            break last_snapshot;
        }
        test_attempts -= 1;
    };
    assert_snapshot!(account_for_races_in_snapshot(last_snapshot));
}

#[test]
#[ignore]
pub fn close_pane() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new(fake_win_size)
            .add_step(Step {
                name: "Split pane to the right",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.status_bar_appears()
                        && remote_terminal.cursor_position_is(3, 2)
                    {
                        remote_terminal.send_key(&PANE_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&SPLIT_RIGHT_IN_PANE_MODE);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Close pane",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.cursor_position_is(63, 2)
                        && remote_terminal.status_bar_appears()
                    {
                        // cursor is in the newly opened second pane
                        remote_terminal.send_key(&PANE_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&CLOSE_PANE_IN_PANE_MODE);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            });
        runner.run_all_steps();
        let last_snapshot = runner.take_snapshot_after(Step {
            name: "Wait for pane to close",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.cursor_position_is(3, 2) && remote_terminal.status_bar_appears()
                {
                    // cursor is in the original pane
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
pub fn exit_zellij() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    let mut test_attempts = 3;
    let last_snapshot = {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new(fake_win_size).add_step(Step {
            name: "Wait for app to load",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.status_bar_appears() && remote_terminal.cursor_position_is(3, 2)
                {
                    remote_terminal.send_key(&QUIT);
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        runner.run_all_steps();
        runner.take_snapshot_after(Step {
            name: "Wait for app to exit",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if !remote_terminal.status_bar_appears()
                    && remote_terminal.snapshot_contains("Bye from 𝚅𝚒𝚋𝚎𝚌𝚛𝚊𝚏𝚝𝚎𝚍.")
                {
                    step_is_complete = true;
                }
                step_is_complete
            },
        })
    };
    assert!(last_snapshot.contains("Bye from 𝚅𝚒𝚋𝚎𝚌𝚛𝚊𝚏𝚝𝚎𝚍."));
}

#[test]
#[ignore]
pub fn closing_last_pane_exits_zellij() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new(fake_win_size).add_step(Step {
            name: "Close pane",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.status_bar_appears() && remote_terminal.cursor_position_is(3, 2)
                {
                    remote_terminal.send_key(&PANE_MODE);
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    remote_terminal.send_key(&CLOSE_PANE_IN_PANE_MODE);
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        runner.run_all_steps();
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        }
        break runner.take_snapshot_after(Step {
            name: "Wait for app to exit",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.snapshot_contains("Bye from 𝚅𝚒𝚋𝚎𝚌𝚛𝚊𝚏𝚝𝚎𝚍.")
                {
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
    };
    assert!(last_snapshot.contains("Bye from 𝚅𝚒𝚋𝚎𝚌𝚛𝚊𝚏𝚝𝚎𝚍."));
}

#[test]
#[ignore]
pub fn typing_exit_closes_pane() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new(fake_win_size)
            .add_step(Step {
                name: "Split pane to the right",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.status_bar_appears()
                        && remote_terminal.cursor_position_is(3, 2)
                    {
                        remote_terminal.send_key(&PANE_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&SPLIT_RIGHT_IN_PANE_MODE);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Type exit",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.cursor_position_is(63, 2)
                        && remote_terminal.status_bar_appears()
                    {
                        remote_terminal.send_key("e".as_bytes());
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key("x".as_bytes());
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key("i".as_bytes());
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key("t".as_bytes());
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key("\n".as_bytes());
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            });
        runner.run_all_steps();
        let last_snapshot = runner.take_snapshot_after(Step {
            name: "Wait for pane to close",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.cursor_position_is(3, 2) && remote_terminal.status_bar_appears()
                {
                    // cursor is in the original pane
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
pub fn resize_pane() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new(fake_win_size)
            .add_step(Step {
                name: "Split pane to the right",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.status_bar_appears()
                        && remote_terminal.cursor_position_is(3, 2)
                    {
                        remote_terminal.send_key(&PANE_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&SPLIT_RIGHT_IN_PANE_MODE);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Resize pane",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.cursor_position_is(63, 2)
                        && remote_terminal.status_bar_appears()
                    {
                        // cursor is in the newly opened second pane
                        remote_terminal.send_key(&RESIZE_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&RESIZE_LEFT_IN_RESIZE_MODE);
                        // back to normal mode
                        remote_terminal.send_key(&ENTER);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            });
        runner.run_all_steps();
        let last_snapshot = runner.take_snapshot_after(Step {
            name: "Wait for pane to be resized",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.cursor_position_is(57, 2)
                    && remote_terminal.status_bar_appears()
                    && remote_terminal.snapshot_contains("LOCK")
                {
                    // pane has been resized
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
pub fn lock_mode() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new(fake_win_size)
            .add_step(Step {
                name: "Enter lock mode",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.status_bar_appears()
                        && remote_terminal.cursor_position_is(3, 2)
                    {
                        remote_terminal.send_key(&LOCK_MODE);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Send keys that should not be intercepted by the app",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if !remote_terminal.snapshot_contains("PANE") {
                        remote_terminal.send_key(&TAB_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&NEW_TAB_IN_TAB_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key("abc".as_bytes());
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            });
        runner.run_all_steps();
        let last_snapshot = runner.take_snapshot_after_with_retries(
            Step {
                name: "Wait for terminal to render sent keys",
                instruction: |remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    let snapshot = remote_terminal.current_snapshot();
                    // Flat chrome paints `⌃g  LOCK` instead of the Powerline
                    // ribbon. The pane also stays `Tab #1` / `Pane #1`; the
                    // previous `shell` rename predicates never match.
                    let lock_chrome =
                        snapshot.contains("⌃g  LOCK ") || snapshot.contains("⌃g  LOCK");
                    if remote_terminal.cursor_position_is(7, 2)
                        && snapshot.contains("$ nabc")
                        && snapshot.contains("◉ Tab #1")
                        && snapshot.contains("┌ Pane #1")
                        && lock_chrome
                        && remote_terminal.status_bar_appears()
                    {
                        // text has been entered into the only terminal pane
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            },
            100,
        );
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
pub fn resize_terminal_window() {
    // this checks the resizing of the whole terminal window (reaction to SIGWINCH) and not just one pane
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new(fake_win_size)
            .add_step(Step {
                name: "Split pane to the right",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.status_bar_appears()
                        && remote_terminal.cursor_position_is(3, 2)
                    {
                        remote_terminal.send_key(&PANE_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&SPLIT_RIGHT_IN_PANE_MODE);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Change terminal window size",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.cursor_position_is(63, 2)
                        && remote_terminal.status_bar_appears()
                    {
                        // new pane has been opened and focused
                        remote_terminal.change_size(100, 24);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            });
        runner.run_all_steps();
        let last_snapshot = runner.take_snapshot_after(Step {
            name: "wait for terminal to be resized and app to be re-rendered",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.cursor_position_is(53, 2) && remote_terminal.ctrl_plus_appears()
                {
                    // size has been changed
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
pub fn detach_and_attach_session() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new_mirrored_session(fake_win_size)
            .add_step(Step {
                name: "Split pane to the right",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.status_bar_appears()
                        && remote_terminal.cursor_position_is(3, 2)
                    {
                        remote_terminal.send_key(&PANE_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&SPLIT_RIGHT_IN_PANE_MODE);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Send some text to the active pane",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.cursor_position_is(63, 2)
                        && remote_terminal.status_bar_appears()
                    {
                        // new pane has been opened and focused
                        remote_terminal.send_key("I am some text".as_bytes());
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Detach session",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.cursor_position_is(77, 2) {
                        remote_terminal.send_key(&SESSION_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&DETACH_IN_SESSION_MODE);
                        // text has been entered
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Reattach session",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if !remote_terminal.status_bar_appears()
                        && remote_terminal.snapshot_contains("Bye from 𝚅𝚒𝚋𝚎𝚌𝚛𝚊𝚏𝚝𝚎𝚍.")
                    {
                        // we don't see the toolbar and Zellij's exit message is visible,
                        // so Zellij has fully exited and the server is ready to accept connections
                        remote_terminal.attach_to_original_session();
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            });
        runner.run_all_steps();
        let last_snapshot = runner.take_snapshot_after(Step {
            name: "Wait for session to be attached",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.ctrl_plus_appears()
                    && remote_terminal.cursor_position_is(77, 2)
                    && !remote_terminal.snapshot_contains("Detach")
                {
                    // we're back inside the session
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
pub fn quit_and_resurrect_session() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    let mut test_attempts = 3;
    let layout_name = "layout_for_resurrection.kdl";
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new_mirrored_session_with_layout(fake_win_size, layout_name)
            .add_step(Step {
                name: "Wait for session to be serialized",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.snapshot_contains("Waiting to run: top") {
                        std::thread::sleep(std::time::Duration::from_millis(5000)); // wait for
                        // serialization
                        remote_terminal.send_key(&QUIT);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Resurrect session by attaching",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.snapshot_contains("Bye from 𝚅𝚒𝚋𝚎𝚌𝚛𝚊𝚏𝚝𝚎𝚍.")
                    {
                        remote_terminal.attach_to_original_session();
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            });
        runner.run_all_steps();
        let last_snapshot = runner.take_snapshot_after(Step {
            name: "Wait for session to be resurrected",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                resurrected_session_ready(&remote_terminal)
            },
        });
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
pub fn quit_and_resurrect_session_with_viewport_serialization() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    let mut test_attempts = 3;
    let layout_name = "layout_for_resurrection.kdl";
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new_mirrored_session_with_layout_and_viewport_serialization(
            fake_win_size,
            layout_name,
        )
        .add_step(Step {
            name: "Wait for session to be serialized",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.snapshot_contains("Waiting to run: top") {
                    std::thread::sleep(std::time::Duration::from_millis(5000)); // wait for
                    // serialization
                    remote_terminal.send_key(&QUIT);
                    step_is_complete = true;
                }
                step_is_complete
            },
        })
        .add_step(Step {
            name: "Resurrect session by attaching",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.snapshot_contains("Bye from 𝚅𝚒𝚋𝚎𝚌𝚛𝚊𝚏𝚝𝚎𝚍.")
                {
                    remote_terminal.attach_to_original_session();
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        runner.run_all_steps();
        let last_snapshot = runner.take_snapshot_after_with_retries(
            Step {
                name: "Wait for session to be resurrected",
                instruction: |remote_terminal: RemoteTerminal| -> bool {
                    resurrected_session_ready(&remote_terminal)
                },
            },
            100,
        );
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
pub fn status_bar_loads_custom_keybindings() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    let config_file_name = "changed_keys.kdl";
    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new_with_config(fake_win_size, config_file_name);
        runner.run_all_steps();
        // The rail's session list arrives after the pane. A 500ms wait
        // snapshots that list while the current row is still an empty
        // session and the e2e session has no tabs yet.
        let last_snapshot = runner.take_snapshot_after_with_retries(
            Step {
                name: "Wait for app to load",
                instruction: |remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.cursor_position_is(3, 2)
                        && remote_terminal.snapshot_contains("LOCK")
                        && remote_terminal.snapshot_contains("01 ◉ e2e-test")
                        && remote_terminal.snapshot_contains("◉ Launchpad")
                    {
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            },
            100,
        );
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
fn focus_pane_with_mouse() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };

    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new(fake_win_size)
            .add_step(Step {
                name: "Split pane to the right",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.status_bar_appears()
                        && remote_terminal.cursor_position_is(3, 2)
                    {
                        remote_terminal.send_key(&PANE_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&SPLIT_RIGHT_IN_PANE_MODE);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Click left pane",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.cursor_position_is(63, 2)
                        && remote_terminal.status_bar_appears()
                    {
                        remote_terminal.send_key(&sgr_mouse_report(Position::new(5, 2), 0));
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            });
        runner.run_all_steps();
        let last_snapshot = runner.take_snapshot_after(Step {
            name: "Wait for left pane to be focused",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.cursor_position_is(3, 2)
                    && remote_terminal.status_bar_appears()
                    && remote_terminal.snapshot_contains("LOCK")
                {
                    // cursor is in the newly opened second pane
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
pub fn scrolling_inside_a_pane_with_mouse() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new(fake_win_size)
            .add_step(Step {
                name: "Split pane to the right",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.status_bar_appears()
                        && remote_terminal.cursor_position_is(3, 2)
                    {
                        remote_terminal.send_key(&PANE_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&SPLIT_RIGHT_IN_PANE_MODE);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Fill terminal with text",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.cursor_position_is(63, 2)
                        && remote_terminal.status_bar_appears()
                        && remote_terminal.snapshot_contains("LOCK")
                    {
                        remote_terminal.load_fixture("e2e/scrolling_inside_a_pane");
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Scroll up inside pane",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.cursor_position_is(63, 21)
                        && remote_terminal.snapshot_contains("line21")
                    {
                        // all lines have been written to the pane
                        remote_terminal.send_key(&sgr_mouse_report(Position::new(2, 64), 64));
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            });
        runner.run_all_steps();
        let last_snapshot = runner.take_snapshot_after(Step {
            name: "Wait for scroll to finish",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.cursor_position_is(63, 21)
                    && remote_terminal.snapshot_contains("line1 ")
                    && remote_terminal.snapshot_contains("SCROLL:  3/3")
                    && remote_terminal.snapshot_contains("LOCK")
                {
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
pub fn start_without_pane_frames() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };

    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new_without_frames(fake_win_size).add_step(Step {
            name: "Split pane to the right",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.status_bar_appears() && remote_terminal.cursor_position_is(2, 1)
                {
                    remote_terminal.send_key(&PANE_MODE);
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    remote_terminal.send_key(&SPLIT_RIGHT_IN_PANE_MODE);
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        runner.run_all_steps();
        let last_snapshot = runner.take_snapshot_after(Step {
            name: "Wait for new pane to appear",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.cursor_position_is(62, 1) && remote_terminal.status_bar_appears()
                {
                    // cursor is in the newly opened second pane
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
pub fn mirrored_sessions() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    let mut test_attempts = 3;
    let session_name = "mirrored_sessions";
    let (first_runner_snapshot, second_runner_snapshot) = loop {
        // here we connect with one runner, then connect with another, perform some actions and
        // then make sure they were also reflected (mirrored) in the first runner afterwards
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut first_runner =
            RemoteRunner::new_with_session_name(fake_win_size, session_name, true)
                .dont_panic()
                .add_step(Step {
                    name: "Wait for app to load",
                    instruction: |remote_terminal: RemoteTerminal| -> bool {
                        remote_terminal.top_bar_appears()
                            && remote_terminal.mode_status_bar_appears()
                            && mirrored_session_rail_ready(&remote_terminal.current_snapshot())
                    },
                });
        first_runner.run_all_steps();

        let mut second_runner = RemoteRunner::new_existing_session(fake_win_size, session_name)
            .dont_panic()
            .retry_pause_ms(400)
            .add_step(Step {
                name: "Enter pane mode",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let snapshot = remote_terminal.current_snapshot();
                    if remote_terminal.top_bar_appears() && mirrored_session_rail_ready(&snapshot) {
                        if pane_mode_appears(&snapshot) {
                            true
                        } else if remote_terminal.mode_status_bar_appears() {
                            remote_terminal.send_key(&PANE_MODE);
                            false
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                },
            })
            .add_step(Step {
                name: "Split pane to the right",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    if remote_terminal.snapshot_contains("┐┌") {
                        true
                    } else if pane_mode_appears(&remote_terminal.current_snapshot()) {
                        remote_terminal.send_key(&SPLIT_RIGHT_IN_PANE_MODE);
                        true
                    } else {
                        false
                    }
                },
            })
            .add_step(Step {
                name: "Wait for split pane to appear",
                instruction: |remote_terminal: RemoteTerminal| -> bool {
                    remote_terminal.top_bar_appears() && remote_terminal.snapshot_contains("┐┌")
                },
            });
        second_runner.run_all_steps();

        if (first_runner.test_timed_out || second_runner.test_timed_out) && test_attempts >= 0 {
            test_attempts -= 1;
            continue;
        }
        let second_runner_snapshot = second_runner.take_snapshot_after_with_retries(
            Step {
                name: "take snapshot after",
                instruction: |remote_terminal: RemoteTerminal| -> bool {
                    remote_terminal.top_bar_appears()
                        && remote_terminal.mode_status_bar_appears()
                        && remote_terminal.snapshot_contains("┐┌")
                        && mirrored_session_rail_ready(&remote_terminal.current_snapshot())
                },
            },
            100,
        );
        let first_runner_snapshot = first_runner.take_snapshot_after_with_retries(
            Step {
                name: "take snapshot after",
                instruction: |remote_terminal: RemoteTerminal| -> bool {
                    remote_terminal.top_bar_appears()
                        && remote_terminal.mode_status_bar_appears()
                        && remote_terminal.snapshot_contains("┐┌")
                        && mirrored_session_rail_ready(&remote_terminal.current_snapshot())
                },
            },
            100,
        );

        if (first_runner.test_timed_out || second_runner.test_timed_out) && test_attempts >= 0 {
            test_attempts -= 1;
            continue;
        } else {
            break (first_runner_snapshot, second_runner_snapshot);
        }
    };
    let first_runner_snapshot =
        normalize_mirrored_guide_content(account_for_races_in_snapshot(first_runner_snapshot));
    let second_runner_snapshot =
        normalize_mirrored_guide_content(account_for_races_in_snapshot(second_runner_snapshot));
    assert_snapshot!(first_runner_snapshot);
    assert_snapshot!(second_runner_snapshot);
}

#[test]
#[ignore]
pub fn multiple_users_in_same_pane_and_tab() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    let mut test_attempts = 3;
    let session_name = "multiple_users_in_same_pane_and_tab";
    let (first_runner_snapshot, second_runner_snapshot) = loop {
        // here we connect with one runner, then connect with another, perform some actions and
        // then make sure they were also reflected (mirrored) in the first runner afterwards
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut first_runner =
            RemoteRunner::new_with_session_name(fake_win_size, session_name, false)
                .dont_panic()
                .add_step(Step {
                    name: "Wait for app to load",
                    instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                        let mut step_is_complete = false;
                        if remote_terminal.status_bar_appears()
                            && remote_terminal.cursor_position_is(3, 2)
                        {
                            step_is_complete = true;
                        }
                        step_is_complete
                    },
                });
        first_runner.run_all_steps();

        let mut second_runner = RemoteRunner::new_existing_session(fake_win_size, session_name)
            .dont_panic()
            .add_step(Step {
                name: "Wait for app to load",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.status_bar_appears()
                        && remote_terminal.cursor_position_is(3, 2)
                    {
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            });
        second_runner.run_all_steps();

        if (first_runner.test_timed_out || second_runner.test_timed_out) && test_attempts >= 0 {
            test_attempts -= 1;
            continue;
        }
        let second_runner_snapshot = second_runner.take_snapshot_after(Step {
            name: "take snapshot after",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.cursor_position_is(3, 2)
                    && remote_terminal.snapshot_contains("MY FOCUS")
                {
                    // cursor is back in the first tab
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        let first_runner_snapshot = first_runner.take_snapshot_after(Step {
            name: "take snapshot after",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.cursor_position_is(3, 2)
                    && remote_terminal.snapshot_contains("MY FOCUS")
                {
                    // cursor is back in the first tab
                    step_is_complete = true;
                }
                step_is_complete
            },
        });

        if (first_runner.test_timed_out || second_runner.test_timed_out) && test_attempts >= 0 {
            test_attempts -= 1;
            continue;
        } else {
            break (first_runner_snapshot, second_runner_snapshot);
        }
    };
    let first_runner_snapshot = account_for_races_in_snapshot(first_runner_snapshot);
    let second_runner_snapshot = account_for_races_in_snapshot(second_runner_snapshot);
    assert_snapshot!(first_runner_snapshot);
    assert_snapshot!(second_runner_snapshot);
}

#[test]
#[ignore]
pub fn multiple_users_in_different_panes_and_same_tab() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    let mut test_attempts = 3;
    let session_name = "multiple_users_in_same_pane_and_tab";
    let (first_runner_snapshot, second_runner_snapshot) = loop {
        // here we connect with one runner, then connect with another, perform some actions and
        // then make sure they were also reflected (mirrored) in the first runner afterwards
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut first_runner =
            RemoteRunner::new_with_session_name(fake_win_size, session_name, false)
                .dont_panic()
                .add_step(Step {
                    name: "Wait for app to load",
                    instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                        let mut step_is_complete = false;
                        if remote_terminal.status_bar_appears()
                            && remote_terminal.cursor_position_is(3, 2)
                        {
                            step_is_complete = true;
                        }
                        step_is_complete
                    },
                });
        first_runner.run_all_steps();

        let mut second_runner = RemoteRunner::new_existing_session(fake_win_size, session_name)
            .dont_panic()
            .add_step(Step {
                name: "Split pane to the right",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.status_bar_appears()
                        && remote_terminal.cursor_position_is(3, 2)
                    {
                        remote_terminal.send_key(&PANE_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&SPLIT_RIGHT_IN_PANE_MODE);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            });
        second_runner.run_all_steps();

        if (first_runner.test_timed_out || second_runner.test_timed_out) && test_attempts >= 0 {
            test_attempts -= 1;
            continue;
        }

        let second_runner_snapshot = second_runner.take_snapshot_after(Step {
            name: "take snapshot after",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.cursor_position_is(63, 2)
                    && remote_terminal.status_bar_appears()
                    && remote_terminal.snapshot_contains("LOCK")
                {
                    // cursor is in the newly opened second pane
                    step_is_complete = true;
                }
                step_is_complete
            },
        });

        let first_runner_snapshot = first_runner.take_snapshot_after(Step {
            name: "take snapshot after",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.cursor_position_is(3, 2)
                    && remote_terminal.snapshot_contains("││$")
                    && remote_terminal.tab_bar_appears()
                {
                    // cursor is back in the first tab
                    step_is_complete = true;
                }
                step_is_complete
            },
        });

        if (first_runner.test_timed_out || second_runner.test_timed_out) && test_attempts >= 0 {
            test_attempts -= 1;
            continue;
        } else {
            break (first_runner_snapshot, second_runner_snapshot);
        }
    };
    let first_runner_snapshot = account_for_races_in_snapshot(first_runner_snapshot);
    let second_runner_snapshot = account_for_races_in_snapshot(second_runner_snapshot);
    assert_snapshot!(first_runner_snapshot);
    assert_snapshot!(second_runner_snapshot);
}

#[test]
#[ignore]
pub fn multiple_users_in_different_tabs() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    let mut test_attempts = 3;
    let session_name = "multiple_users_in_different_tabs";
    let (first_runner_snapshot, second_runner_snapshot) = loop {
        // here we connect with one runner, then connect with another, perform some actions and
        // then make sure they were also reflected (mirrored) in the first runner afterwards
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut first_runner =
            RemoteRunner::new_with_session_name(fake_win_size, session_name, false)
                .dont_panic()
                .add_step(Step {
                    name: "Wait for app to load",
                    instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                        let mut step_is_complete = false;
                        if remote_terminal.status_bar_appears()
                            && remote_terminal.cursor_position_is(3, 2)
                        {
                            step_is_complete = true;
                        }
                        step_is_complete
                    },
                });
        first_runner.run_all_steps();

        let mut second_runner = RemoteRunner::new_existing_session(fake_win_size, session_name)
            .dont_panic()
            .add_step(Step {
                name: "Open new tab",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.cursor_position_is(3, 2)
                        && remote_terminal.status_bar_appears()
                    {
                        // cursor is in the newly opened second pane
                        remote_terminal.send_key(&TAB_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&NEW_TAB_IN_TAB_MODE);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            });
        second_runner.run_all_steps();

        if (first_runner.test_timed_out || second_runner.test_timed_out) && test_attempts >= 0 {
            test_attempts -= 1;
            continue;
        }

        let second_runner_snapshot = second_runner.take_snapshot_after(Step {
            name: "Wait for new tab to open",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.cursor_position_is(3, 2)
                    && remote_terminal.snapshot_contains("Tab #1 [ ]")
                    && remote_terminal.snapshot_contains("Tab #2")
                    && remote_terminal.status_bar_appears()
                    && !remote_terminal.snapshot_contains("AND:")
                {
                    // cursor is in the newly opened second tab
                    step_is_complete = true;
                }
                step_is_complete
            },
        });

        let first_runner_snapshot = first_runner.take_snapshot_after(Step {
            name: "Wait for new tab to open",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.cursor_position_is(3, 2)
                    && remote_terminal.snapshot_contains("Tab #2 [ ]")
                    && remote_terminal.status_bar_appears()
                {
                    // cursor is in the newly opened second tab
                    step_is_complete = true;
                }
                step_is_complete
            },
        });

        if (first_runner.test_timed_out || second_runner.test_timed_out) && test_attempts >= 0 {
            test_attempts -= 1;
            continue;
        } else {
            break (first_runner_snapshot, second_runner_snapshot);
        }
    };
    let first_runner_snapshot = account_for_races_in_snapshot(first_runner_snapshot);
    let second_runner_snapshot = account_for_races_in_snapshot(second_runner_snapshot);
    assert_snapshot!(first_runner_snapshot);
    assert_snapshot!(second_runner_snapshot);
}

#[test]
#[ignore]
pub fn bracketed_paste() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    // here we enter some text, before which we invoke "bracketed paste mode"
    // we make sure the text in bracketed paste mode is sent directly to the terminal and not
    // interpreted by us (in this case it will send ^T to the terminal), then we exit bracketed
    // paste, send some more text and make sure it's also sent to the terminal
    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new(fake_win_size).add_step(Step {
            name: "Send pasted text followed by normal text",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.status_bar_appears()
                    && remote_terminal.tab_bar_appears()
                    && remote_terminal.cursor_position_is(3, 2)
                {
                    remote_terminal.send_key(&BRACKETED_PASTE_START);
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    remote_terminal.send_key(&TAB_MODE);
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    remote_terminal.send_key(&NEW_TAB_IN_TAB_MODE);
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    remote_terminal.send_key("a".as_bytes());
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    remote_terminal.send_key("b".as_bytes());
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    remote_terminal.send_key("c".as_bytes());
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    remote_terminal.send_key(&BRACKETED_PASTE_END);
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        runner.run_all_steps();

        let last_snapshot = runner.take_snapshot_after_with_retries(
            Step {
                name: "Wait for terminal and stable mode chrome",
                instruction: |remote_terminal: RemoteTerminal| -> bool {
                    remote_terminal.snapshot_contains("abc")
                        && remote_terminal.mode_status_bar_appears()
                        && !remote_terminal.snapshot_contains("BASE")
                },
            },
            100,
        );
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    let last_snapshot = restore_header_width(
        account_for_races_in_snapshot(last_snapshot),
        fake_win_size.cols,
    );
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
pub fn toggle_floating_panes() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };

    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new(fake_win_size).add_step(Step {
            name: "Toggle floating panes",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.status_bar_appears() && remote_terminal.cursor_position_is(3, 2)
                {
                    remote_terminal.send_key(&PANE_MODE);
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    remote_terminal.send_key(&TOGGLE_FLOATING_PANES);
                    // back to normal mode after split
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        runner.run_all_steps();
        let last_snapshot = runner.take_snapshot_after(Step {
            name: "Wait for new pane to appear",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.cursor_position_is(33, 8)
                    && remote_terminal.snapshot_contains("STAGGERED")
                    && remote_terminal.snapshot_contains("LOCK")
                {
                    // cursor is in the newly opened second pane
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
pub fn tmux_mode() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };

    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new(fake_win_size).add_step(Step {
            name: "Split pane to the right",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.status_bar_appears() && remote_terminal.cursor_position_is(3, 2)
                {
                    remote_terminal.send_key(&TMUX_MODE);
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    remote_terminal.send_key(&SPLIT_RIGHT_IN_TMUX_MODE);
                    // back to normal mode after split
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        runner.run_all_steps();
        let last_snapshot = runner.take_snapshot_after(Step {
            name: "Wait for new pane to appear",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.cursor_position_is(63, 2) && remote_terminal.status_bar_appears()
                {
                    // cursor is in the newly opened second pane
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
pub fn edit_scrollback() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };

    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new(fake_win_size).add_step(Step {
            name: "Split pane to the right",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.status_bar_appears() && remote_terminal.cursor_position_is(3, 2)
                {
                    remote_terminal.send_key(&SCROLL_MODE);
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    remote_terminal.send_key(&EDIT_SCROLLBACK);
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        runner.run_all_steps();
        let last_snapshot = runner.take_snapshot_after(Step {
            name: "Wait for editor to appear",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.snapshot_contains(".dump") {
                    // the .dump is an indication we get on the bottom line of vi when editing a
                    // file
                    // the temp file name is randomly generated, so we don't assert the whole snapshot
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    assert!(last_snapshot.contains(".dump"));
}

#[test]
#[ignore]
pub fn undo_rename_tab() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };

    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new(fake_win_size).add_step(Step {
            name: "Undo tab name change",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.status_bar_appears()
                    && remote_terminal.snapshot_contains("Tab #1")
                {
                    remote_terminal.send_key(&TAB_MODE);
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    remote_terminal.send_key(&RENAME_TAB_MODE);
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    remote_terminal.send_key(&[97, 97]);
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    remote_terminal.send_key(&ESC);
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    remote_terminal.send_key(&ESC);
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        runner.run_all_steps();

        let last_snapshot = runner.take_snapshot_after(Step {
            name: "Wait for tab name to apper on screen",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.snapshot_contains("Tab #1")
                    && remote_terminal.snapshot_contains("LOCK")
                {
                    step_is_complete = true
                }
                step_is_complete
            },
        });

        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
pub fn undo_rename_pane() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };

    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new(fake_win_size).add_step(Step {
            name: "Undo pane name change",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.status_bar_appears() && remote_terminal.cursor_position_is(3, 2)
                {
                    remote_terminal.send_key(&PANE_MODE);
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    remote_terminal.send_key(&RENAME_PANE_MODE);
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    remote_terminal.send_key(&[97, 97]);
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    remote_terminal.send_key(&ESC);
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    remote_terminal.send_key(&ESC);
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        runner.run_all_steps();

        let last_snapshot = runner.take_snapshot_after(Step {
            name: "Wait for pane name to apper on screen",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.snapshot_contains("Pane #1")
                    && remote_terminal.snapshot_contains("LOCK")
                {
                    step_is_complete = true
                }
                step_is_complete
            },
        });

        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
pub fn send_command_through_the_cli() {
    // here we test the following flow:
    // - send a command through the cli to run a bash script in a temporary folder
    // - have it open a "command pane" that can be re-run with Enter
    // - press Enter in the command pane to re-run the script
    //
    // the script appends the word "foo" to a temporary file and then `cat`s that file,
    // so when we press "Enter", it will run again and we'll see two "foo"s one after the other,
    // that's how we know the whole flow is working
    let fake_win_size = Size {
        cols: 150,
        rows: 24,
    };
    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new(fake_win_size)
            .add_step(Step {
                name: "Run command through the cli",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.status_bar_appears()
                        && remote_terminal.cursor_position_is(3, 2)
                    {
                        let fixture_folder = remote_terminal.path_to_fixture_folder();
                        remote_terminal.send_command_through_the_cli(&format!(
                            "{}/append-echo-script.sh",
                            fixture_folder
                        ));
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&ENTER);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Initial run of suspended command",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.snapshot_contains("<Ctrl-c>") {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&SPACE); // run script - here we use SPACE
                        // instead of the default ENTER because
                        // sending ENTER over SSH can be a little
                        // problematic (read: I couldn't get it
                        // to pass consistently)
                        step_is_complete = true
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Wait for command to run",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.snapshot_contains("foo-1")
                        && remote_terminal.snapshot_contains("<ENTER> re-run")
                    {
                        // The banner reaches the SSH-side parser just before the
                        // server finishes transitioning the pane back to Held.
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        // A held command accepts Enter or Space. Use Space in the SSH
                        // harness because PTY newline translation makes Enter flaky.
                        remote_terminal.send_key(&SPACE);
                        step_is_complete = true
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Wait for script to run again",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.snapshot_contains("foo-2")
                        && remote_terminal.snapshot_contains("<ENTER> re-run")
                    {
                        step_is_complete = true
                    }
                    step_is_complete
                },
            });
        runner.run_all_steps();

        let last_snapshot = runner.take_snapshot_after(Step {
            name: "Wait for script to run twice",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if remote_terminal.snapshot_contains("foo-2")
                    && remote_terminal.snapshot_contains("<ENTER> re-run")
                {
                    step_is_complete = true
                }
                step_is_complete
            },
        });

        if runner.test_timed_out {
            if test_attempts > 0 {
                test_attempts -= 1;
                continue;
            }
            panic!("send_command_through_the_cli exhausted all E2E retries");
        }
        break last_snapshot;
    };
    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
pub fn send_blocking_command_through_the_cli() {
    // here we test the following flow:
    // - send a blocking command through the cli with --blocking --floating --close-on-exit
    // - the command sleeps for 2 seconds (longer than the default 1s timeout) then exits with status 42
    // - verify that the CLI blocks for the full duration (we check after 2+ seconds)
    // - verify that the floating pane appears while running and disappears after completion
    // - verify that the exit status is properly propagated
    let fake_win_size = Size {
        cols: 150,
        rows: 24,
    };
    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new(fake_win_size)
            .add_step(Step {
                name: "Run blocking command through the cli",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.status_bar_appears()
                        && remote_terminal.cursor_position_is(3, 2)
                    {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal
                            .send_blocking_command_through_the_cli("bash -c 'sleep 2 && exit 42'");
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&ENTER);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Wait for floating pane to appear",
                instruction: |remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    // The floating pane should appear with the running command
                    if remote_terminal.snapshot_contains("PIN ○") {
                        std::thread::sleep(std::time::Duration::from_millis(2000)); // wait for
                        // command to
                        // end
                        step_is_complete = true
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Wait for command to complete and verify exit status",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    // After 2+ seconds, the command should complete and the floating pane should close
                    // Wait until the floating pane is gone AND the shell prompt is back before
                    // asking for $?, otherwise we can race the blocking CLI process itself
                    // returning to the shell.
                    if !remote_terminal.snapshot_contains("PIN ○")
                        && remote_terminal.snapshot_contains("$ \u{2588}")
                        && remote_terminal.status_bar_appears()
                    {
                        remote_terminal.send_key("echo $?".as_bytes());
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&ENTER);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        step_is_complete = true
                    }
                    step_is_complete
                },
            });
        runner.run_all_steps();

        let last_snapshot = runner.take_snapshot_after(Step {
            name: "Verify CLI returned with proper exit status after command completed",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                // wait until echo $? is visible, the exit status rendered, and the cursor is back
                // at a blank prompt, which means the shell command actually executed
                if remote_terminal.snapshot_contains("echo $?")
                    && remote_terminal.snapshot_contains("│42")
                    && remote_terminal.snapshot_contains("$ \u{2588}")
                    && remote_terminal.status_bar_appears()
                {
                    step_is_complete = true
                }
                step_is_complete
            },
        });

        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
pub fn load_plugins_in_background_on_startup() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    let config_file_name = "load_background_plugins.kdl";
    let mut test_attempts = 3;
    let mut test_timed_out = false;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner =
            RemoteRunner::new_with_config(fake_win_size, config_file_name).add_step(Step {
                name: "Wait for plugin to load and request permissions",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.snapshot_contains("Allow? (y/n)") {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key("y".as_bytes());
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            });
        runner.run_all_steps();
        let last_snapshot = runner.take_snapshot_after(Step {
            name: "Wait for plugin to disappear after permissions were granted",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if !remote_terminal.snapshot_contains("Allow? (y/n)") {
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            test_timed_out = runner.test_timed_out;
            break last_snapshot;
        }
    };
    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert!(
        !test_timed_out,
        "Test timed out, possibly waiting for permission request"
    );
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
pub fn pin_floating_panes() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new(fake_win_size)
            .add_step(Step {
                name: "Toggle floating panes",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.status_bar_appears()
                        && remote_terminal.cursor_position_is(3, 2)
                    {
                        remote_terminal.send_key(&PANE_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&TOGGLE_FLOATING_PANES);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Pin floating pane",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.snapshot_contains("PIN ○") {
                        remote_terminal.send_key(&sgr_mouse_report(Position::new(8, 87), 0));
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Focus underlying pane",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.snapshot_contains("PIN ◉") {
                        remote_terminal.send_key(&PANE_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&TOGGLE_FLOATING_PANES);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Fill tiled pane with text",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.cursor_position_is(3, 2) {
                        remote_terminal.load_fixture("e2e/fill_for_pinned_pane");
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Move cursor behind pinned pane",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.snapshot_contains("line") {
                        remote_terminal
                            .send_key("                     hide_me".to_string().as_bytes());
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            });

        runner.run_all_steps();
        let last_snapshot = runner.take_snapshot_after(Step {
            name: "Wait for cursor to be behind pinned pane",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                let mut step_is_complete = false;
                if !remote_terminal.snapshot_contains("LOCK") {
                    remote_terminal.send_key(&PANE_MODE);
                }
                if remote_terminal.snapshot_contains("hide")
                    && remote_terminal.snapshot_contains("LOCK")
                {
                    // terminal has been filled with fixture text
                    step_is_complete = true;
                }
                step_is_complete
            },
        });
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert_snapshot!(last_snapshot);
}

/// Panels layer: a Global (pinned) panel conversation survives switching away
/// from its tab and back. The guest-visit leg (A → B → A through a Handled
/// projection) cannot be driven from this single-session harness; the unit test
/// `global_panel_survives_guest_switch_project_panel_hides` and the W1-5
/// walk-around on the `tests/workspace_host.rs` scratch host cover it.
#[test]
#[ignore]
pub fn global_panel_survives_visit() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new(fake_win_size)
            .add_step(Step {
                name: "Open a panel on the floating layer",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.status_bar_appears()
                        && remote_terminal.cursor_position_is(3, 2)
                    {
                        remote_terminal.send_key(&PANE_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&TOGGLE_FLOATING_PANES);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Start the panel conversation",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.snapshot_contains("PIN ○") {
                        remote_terminal.send_key("echo panel-alive".as_bytes());
                        remote_terminal.send_key(&ENTER);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Make the panel Global (pin it)",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.snapshot_contains("panel-alive") {
                        remote_terminal.send_key(&sgr_mouse_report(Position::new(8, 87), 0));
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Switch away to a new tab",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if remote_terminal.snapshot_contains("PIN ◉") {
                        remote_terminal.send_key(&TAB_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&NEW_TAB_IN_TAB_MODE);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            })
            .add_step(Step {
                name: "Come back to the panel's tab",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    let mut step_is_complete = false;
                    if !remote_terminal.snapshot_contains("panel-alive") {
                        remote_terminal.send_key(&TAB_MODE);
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        remote_terminal.send_key(&SWITCH_PREV_TAB_IN_TAB_MODE);
                        step_is_complete = true;
                    }
                    step_is_complete
                },
            });

        runner.run_all_steps();
        let last_snapshot = runner.take_snapshot_after(Step {
            name: "Wait for the Global panel conversation to be back",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                remote_terminal.snapshot_contains("panel-alive")
                    && remote_terminal.snapshot_contains("PIN ◉")
            },
        });
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    assert!(
        last_snapshot.contains("panel-alive"),
        "the Global panel conversation must survive the switch:\n{last_snapshot}"
    );
    assert!(
        last_snapshot.contains("PIN ◉"),
        "the panel must still be Global (pinned):\n{last_snapshot}"
    );
}

#[test]
#[ignore]
pub fn watcher_client_functionality() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    let mut test_attempts = 3;
    let session_name = "watcher_client_functionality";
    let (main_client_snapshot, watcher_snapshot) = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);

        // Step 1: Create main client and wait for it to load
        let mut main_client =
            RemoteRunner::new_with_session_name(fake_win_size, session_name, false)
                .retry_pause_ms(200)
                .dont_panic()
                .add_step(Step {
                    name: "Wait for app to load",
                    instruction: |remote_terminal: RemoteTerminal| -> bool {
                        remote_terminal.status_bar_appears()
                            && remote_terminal.cursor_position_is(3, 2)
                    },
                });
        main_client.run_all_steps();

        // Step 2: Start a foreground process that produces periodic output and then
        // replaces the shell with a long sleep. Using exec means pane 1 never returns
        // to an interactive shell prompt, so a SIGWINCH on re-attach cannot trigger a
        // prompt redraw — the snapshot is deterministic.
        main_client = main_client.add_step(Step {
            name: "Start foreground output loop",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                remote_terminal.send_key(
                    b"for i in 1 2 3; do sleep 1; echo WATCHER_OUTPUT_$i; done; echo WATCHER_DONE; exec sleep 1000000",
                );
                remote_terminal.send_key(&ENTER);
                true
            },
        });
        main_client.run_all_steps();

        // Step 3: Wait for first output line to appear
        main_client = main_client.add_step(Step {
            name: "Wait for first output",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                remote_terminal.snapshot_contains("WATCHER_OUTPUT_1")
            },
        });
        main_client.run_all_steps();

        // Step 4: Attach watcher client
        let mut watcher = RemoteRunner::new_watcher_session(fake_win_size, session_name)
            .retry_pause_ms(200)
            .dont_panic()
            .add_step(Step {
                name: "Wait for watcher to connect",
                instruction: |remote_terminal: RemoteTerminal| -> bool {
                    remote_terminal.status_bar_appears()
                    // && remote_terminal.cursor_position_is(3, 2)
                },
            });
        watcher.run_all_steps();

        // Step 5: Main client splits pane right
        main_client = main_client.add_step(Step {
            name: "Split pane to the right",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                if remote_terminal.status_bar_appears() {
                    remote_terminal.send_key(&PANE_MODE);
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    remote_terminal.send_key(&SPLIT_RIGHT_IN_PANE_MODE);
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    true
                } else {
                    false
                }
            },
        });
        main_client.run_all_steps();

        // Step 6: Verify watcher sees the split pane
        watcher = watcher.add_step(Step {
            name: "Watcher sees split pane",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                remote_terminal.status_bar_appears() && remote_terminal.snapshot_contains("┐┌")
                // vertical split indicator
            },
        });
        watcher.run_all_steps();

        // Step 7: Watcher tries to open a new tab (should be ignored)
        watcher = watcher.add_step(Step {
            name: "Watcher attempts to open new tab",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                remote_terminal.send_key(&TAB_MODE);
                std::thread::sleep(std::time::Duration::from_millis(100));
                remote_terminal.send_key(&NEW_TAB_IN_TAB_MODE);
                std::thread::sleep(std::time::Duration::from_millis(500));
                remote_terminal.send_key(b"some text that should not appear...");
                std::thread::sleep(std::time::Duration::from_millis(500));
                true
            },
        });
        watcher.run_all_steps();

        // Step 8: Verify main client didn't receive the tab command
        main_client = main_client.add_step(Step {
            name: "Verify no new tab was created",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                // Should still be in Tab #1, not Tab #2
                remote_terminal.snapshot_contains("Tab #1")
                    && !remote_terminal.snapshot_contains("Tab #2")
            },
        });
        main_client.run_all_steps();

        // Step 9: Watcher sends mouse click (should be ignored)
        watcher = watcher.add_step(Step {
            name: "Watcher attempts mouse click",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                let click_position = Position {
                    line: Line(10),
                    column: Column(10),
                };
                remote_terminal.send_key(&sgr_mouse_report(click_position, 0)); // left click
                std::thread::sleep(std::time::Duration::from_millis(500));
                true
            },
        });
        watcher.run_all_steps();

        // Step 10: Main client detaches
        main_client = main_client.add_step(Step {
            name: "Main client detaches",
            instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                remote_terminal.send_key(&SESSION_MODE);
                std::thread::sleep(std::time::Duration::from_millis(100));
                remote_terminal.send_key(&DETACH_IN_SESSION_MODE);
                true
            },
        });
        main_client.run_all_steps();

        // Step 11: Verify watcher receives output even with no main client
        watcher = watcher.add_step(Step {
            name: "Watcher sees WATCHER_OUTPUT_2",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                remote_terminal.snapshot_contains("WATCHER_OUTPUT_2")
            },
        });
        watcher.run_all_steps();

        watcher = watcher.add_step(Step {
            name: "Watcher sees WATCHER_OUTPUT_3",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                remote_terminal.snapshot_contains("WATCHER_OUTPUT_3")
            },
        });
        watcher.run_all_steps();

        // Step 12: Main client re-attaches
        let mut main_client_reattached =
            RemoteRunner::new_existing_session(fake_win_size, session_name)
                .dont_panic()
                .add_step(Step {
                    name: "Main client re-attaches",
                    instruction: |remote_terminal: RemoteTerminal| -> bool {
                        std::thread::sleep(std::time::Duration::from_millis(500)); // wait for watcher
                        // to fail running
                        // commands
                        remote_terminal.status_bar_appears()
                            && remote_terminal.snapshot_contains("┐┌")
                    },
                });
        main_client_reattached.run_all_steps();

        watcher.run_all_steps();

        // Take final snapshots — WATCHER_DONE means the loop finished and pane 1 is now
        // running `sleep 1000000` (via exec), so no interactive shell and no prompt redraws.
        let main_client_snapshot = main_client_reattached.take_snapshot_after(Step {
            name: "Take main client final snapshot",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                remote_terminal.status_bar_appears()
                    && remote_terminal.snapshot_contains("WATCHER_DONE")
                    && remote_terminal.snapshot_contains("┐┌")
            },
        });

        let watcher_snapshot = watcher.take_snapshot_after(Step {
            name: "Take watcher final snapshot",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                remote_terminal.status_bar_appears()
                    && remote_terminal.snapshot_contains("WATCHER_DONE")
                    && remote_terminal.snapshot_contains("┐┌")
            },
        });

        if (main_client_reattached.test_timed_out || watcher.test_timed_out) && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break (main_client_snapshot, watcher_snapshot);
        }
    };

    let main_client_snapshot = account_for_races_in_snapshot(main_client_snapshot);
    let watcher_snapshot =
        normalize_watcher_current_input_mode(account_for_races_in_snapshot(watcher_snapshot));
    assert_snapshot!(main_client_snapshot);
    assert_snapshot!(watcher_snapshot);
}

#[test]
#[ignore]
pub fn override_layout_from_default_to_compact() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);

        let mut runner = RemoteRunner::new(fake_win_size)
            .add_step(Step {
                name: "Wait for default layout to load",
                instruction: |remote_terminal: RemoteTerminal| -> bool {
                    remote_terminal.status_bar_appears()
                },
            })
            .add_step(Step {
                name: "Override to compact layout",
                instruction: |mut remote_terminal: RemoteTerminal| -> bool {
                    remote_terminal.run_zellij_action("override-layout compact");
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    remote_terminal.send_key(&ENTER);
                    true
                },
            });

        runner.run_all_steps();
        let last_snapshot = runner.take_snapshot_after(Step {
            name: "Wait for compact layout to appear",
            instruction: |remote_terminal: RemoteTerminal| -> bool {
                // wait for both the layout indicator and the session name to render
                remote_terminal.snapshot_contains("NORMAL")
                    && remote_terminal.snapshot_contains("e2e-test")
            },
        });

        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };

    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert_snapshot!(last_snapshot);
}

#[test]
#[ignore]
pub fn use_custom_layout_with_relative_path() {
    let fake_win_size = Size {
        cols: 120,
        rows: 24,
    };
    // Should resolve to $fixtures/layouts/upside-down.kdl
    let config_dir_name = "e2e-upside-down";
    let mut test_attempts = 3;
    let last_snapshot = loop {
        RemoteRunner::kill_running_sessions(fake_win_size);
        let mut runner = RemoteRunner::new_with_config_dir(fake_win_size, config_dir_name);
        runner.run_all_steps();
        // The classic status bar paints two blank rows before `Ctrl +` / `Tip:`.
        // Five retries (500ms) expire on those blanks, and the assertion then
        // compares them to the normalized `STATUS` line.
        let last_snapshot = runner.take_snapshot_after_with_retries(
            Step {
                name: "Wait for app to start",
                instruction: |remote_terminal: RemoteTerminal| -> bool {
                    let lines = remote_terminal.lines();
                    lines.len() > 2
                        && lines[0].trim().starts_with("Ctrl +")
                        && lines[1].trim().starts_with("Tip:")
                },
            },
            100,
        );
        if runner.test_timed_out && test_attempts > 0 {
            test_attempts -= 1;
            continue;
        } else {
            break last_snapshot;
        }
    };
    let last_snapshot = account_for_races_in_snapshot(last_snapshot);
    assert_snapshot!(last_snapshot);
}
