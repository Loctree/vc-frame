//! Standalone CLI first-run onboarding.
//!
//! `vc-frame onboard` is a terminal wizard. `vc-frame onboard --web` is a
//! loopback HTTP form. Both write the same `config.toml` and the values are
//! applied on the next session load. Cancel writes nothing.

mod copy;
pub(crate) mod http;
mod tui;

use crate::commands;
use copy::ContinueKind;
use std::io::{self, IsTerminal};
use zellij_utils::cli::{CliArgs, OnboardCli};
use zellij_utils::envs;
use zellij_utils::input::user_prefs::{
    UserPrefs, is_completed, resolve_prefs_path, resolve_prefs_path_for_write, write_prefs,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WizardEnd {
    Finished,
    Cancelled,
    Failed(i32),
}

pub enum AfterFirstRun {
    Continue(Box<CliArgs>),
    Exit(i32),
}

pub fn run_command(opts: &CliArgs, onboard: &OnboardCli) -> i32 {
    let end = if onboard.web {
        http::run(opts)
    } else {
        tui::run(opts, ContinueKind::ExitAfterWrite)
    };
    match end {
        WizardEnd::Finished => 0,
        WizardEnd::Cancelled => 0,
        WizardEnd::Failed(code) => code,
    }
}

pub fn maybe_first_run(opts: CliArgs) -> AfterFirstRun {
    if !should_offer_first_run(&opts) {
        return AfterFirstRun::Continue(Box::new(opts));
    }
    match tui::offer_first_run() {
        Some(true) => {},
        Some(false) => {
            eprintln!("Skipping onboarding for this launch. Nothing was written.");
            return AfterFirstRun::Continue(Box::new(opts));
        },
        None => return AfterFirstRun::Continue(Box::new(opts)),
    }
    match tui::run(&opts, ContinueKind::IntoWorkspace) {
        WizardEnd::Finished => {
            println!("Preferences saved. Starting the workspace.");
            AfterFirstRun::Continue(Box::new(opts))
        },
        WizardEnd::Cancelled => AfterFirstRun::Continue(Box::new(opts)),
        WizardEnd::Failed(code) => AfterFirstRun::Exit(code),
    }
}

pub fn should_offer_first_run(opts: &CliArgs) -> bool {
    should_offer_first_run_from(opts, std::env::args())
}

pub fn should_offer_first_run_from<I, S>(opts: &CliArgs, args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    if !is_bare_workspace_launch_from(opts, args) {
        return false;
    }
    if envs::get_session_name().is_ok() || envs::get_zellij().is_ok() {
        return false;
    }
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return false;
    }
    !is_completed(resolve_prefs_path(opts).as_deref())
}

pub fn is_bare_workspace_launch_from<I, S>(opts: &CliArgs, args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    opts.command.is_none()
        && opts.server.is_none()
        && !opts.guest_workspace
        && opts.session.is_none()
        && opts.layout.is_none()
        && opts.layout_string.is_none()
        && opts.new_session_with_layout.is_none()
        && !opts.build_info
        && !argv_has_explicit_config(args)
}

pub fn argv_has_explicit_config<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut args = args.into_iter();
    let _program = args.next();
    for arg in args {
        let arg = arg.as_ref();
        if arg == "--" {
            break;
        }
        if arg == "--config"
            || arg == "-c"
            || arg == "--config-dir"
            || arg.starts_with("--config=")
            || arg.starts_with("--config-dir=")
        {
            return true;
        }
    }
    false
}

pub(crate) fn persist_finished(opts: &CliArgs, prefs: UserPrefs) -> WizardEnd {
    let path = match resolve_prefs_path_for_write(opts) {
        Ok(path) => path,
        Err(error) => {
            eprintln!("{error}");
            return WizardEnd::Failed(1);
        },
    };
    let prefs = prefs.finished_now();
    match write_prefs(&path, &prefs) {
        Ok(()) => {
            println!("Wrote operator preferences to {}", path.display());
            WizardEnd::Finished
        },
        Err(error) => {
            eprintln!("{error}");
            WizardEnd::Failed(1)
        },
    }
}

/// Used by the first-run else-branch so a later attach/layout path is unchanged.
pub fn start_client_after_onboard(opts: CliArgs) {
    match maybe_first_run(opts) {
        AfterFirstRun::Continue(opts) => commands::start_client(*opts),
        AfterFirstRun::Exit(code) => std::process::exit(code),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zellij_utils::cli::Command;

    #[test]
    fn should_not_offer_when_a_command_is_present() {
        let opts = CliArgs {
            command: Some(Command::Onboard(OnboardCli { web: false })),
            ..CliArgs::default()
        };
        assert!(!is_bare_workspace_launch_from(
            &opts,
            ["vc-frame", "onboard"]
        ));
    }

    #[test]
    fn should_not_offer_for_hidden_server() {
        let opts = CliArgs {
            server: Some("/tmp/vc-frame-test.sock".into()),
            ..CliArgs::default()
        };
        assert!(!is_bare_workspace_launch_from(&opts, ["vc-frame"]));
    }

    #[test]
    fn should_not_offer_for_session_layout_or_explicit_config() {
        let bare = CliArgs::default();
        assert!(is_bare_workspace_launch_from(&bare, ["vc-frame"]));
        assert!(!is_bare_workspace_launch_from(
            &CliArgs {
                session: Some("work".into()),
                ..CliArgs::default()
            },
            ["vc-frame", "--session", "work"]
        ));
        assert!(!is_bare_workspace_launch_from(
            &CliArgs {
                layout: Some("vibecrafted".into()),
                ..CliArgs::default()
            },
            ["vc-frame", "--layout", "vibecrafted"]
        ));
        assert!(!is_bare_workspace_launch_from(
            &bare,
            ["vc-frame", "--config-dir", "/tmp/vc-frame-onboard"]
        ));
        assert!(!is_bare_workspace_launch_from(
            &bare,
            ["vc-frame", "--config", "/tmp/config.kdl"]
        ));
        assert!(!is_bare_workspace_launch_from(
            &bare,
            ["vc-frame", "-c", "/tmp/config.kdl"]
        ));
    }
}
