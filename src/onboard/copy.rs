//! Product-language pages for the four-step onboard wizard.
//!
//! Order: What this is → How it works → User preference configurator →
//! Quick start. Body uses the existing vc-frame operator voice.

use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContinueKind {
    /// First interactive launch: Finish writes, then the workspace starts.
    IntoWorkspace,
    /// Explicit `vc-frame onboard` / `--web`: Finish writes, then this process exits.
    ExitAfterWrite,
}

pub fn what_this_is() -> &'static str {
    "\
What this is

vc-frame ⚒ is the Vetcoders terminal workspace and session multiplexer
(the vibecrafted runtime). It is a standalone CLI, and it is also the
session interior of Vibecrafted.app.

Sessions live in a persistent left rail. Runs and tabs stay in the top bar.
Ordinary chrome is grayscale; color is reserved for state that needs attention.
You are configuring this machine's operator preferences — not a dashboard
account, not a fleet, not a plugin overlay inside an already-open session.
"
}

pub fn how_it_works() -> &'static str {
    "\
How it works

A session is a named workspace of panes and tabs. The server holds it;
clients attach. Layouts describe the first screen. The session rail,
compact bar, and status bar are the operator chrome.

Preferences from this wizard live in config.toml next to config.kdl.
They apply on the next workspace start in this config directory.
KDL layouts, keybinds, and unrelated TOML keys stay as they are.
Explicit CLI flags still win over the file.

Re-run any time:  vc-frame onboard
Browser form:     vc-frame onboard --web
"
}

pub fn konfigurator_intro() -> &'static str {
    "\
User preference configurator

These five settings change the session you are about to use:
theme, mouse mode, pane frames, copy on select, and simplified UI.
Grayscale is the product default. Named color themes are opt-in.
A theme already stored in this file is kept; it is not rewritten
to grayscale unless you choose grayscale here.
"
}

pub fn quick_start(path: &Path, kind: ContinueKind) -> String {
    let after = match kind {
        ContinueKind::IntoWorkspace => {
            "Finish writes that file, marks onboarding complete, and starts \
the workspace with these preferences. That is the next thing this process does."
        },
        ContinueKind::ExitAfterWrite => {
            "Finish writes that file and marks onboarding complete. This process \
then exits. The next `vc-frame` start in this config directory opens the \
workspace with these preferences."
        },
    };
    format!(
        "\
Quick start

What Finish does
  Writes operator preferences to:
    {path}
  {after}

What Cancel does
  Writes nothing. Existing files stay untouched.
  The next interactive `vc-frame` start will offer this wizard again.

After the workspace is open
  Left rail: sessions. Top bar: runs and tabs. Status bar: LIVE and host vitals.
  `vc-frame --help` lists commands. `vc-frame doctor` diagnoses this install.
  `vc-frame onboard` re-opens this configurator.

Enter finishes. n cancels.
",
        path = path.display(),
        after = after,
    )
}

pub fn first_run_offer() -> &'static str {
    "\
vc-frame ⚒ first run

This config directory has no completed operator onboarding.
The wizard is four steps: What this is → How it works → User preferences → Quick start.
Finish saves preferences and starts the workspace.
Cancel writes nothing; the workspace still starts, and the next interactive
launch will offer this wizard again.
"
}
