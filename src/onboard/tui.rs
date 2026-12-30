use super::copy::{self, ContinueKind};
use super::{WizardEnd, persist_finished};
use dialoguer::{Confirm, Input, Select, theme::SimpleTheme};
use std::io::{self, IsTerminal, Write};
use zellij_utils::cli::CliArgs;
use zellij_utils::input::user_prefs::{UserPrefs, resolve_prefs_path_for_write};

pub fn run(opts: &CliArgs, kind: ContinueKind) -> WizardEnd {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        eprintln!("vc-frame onboard needs an interactive terminal.");
        eprintln!("Use `vc-frame onboard --web` for the loopback form.");
        return WizardEnd::Failed(2);
    }

    let path = match resolve_prefs_path_for_write(opts) {
        Ok(path) => path,
        Err(error) => {
            eprintln!("{error}");
            return WizardEnd::Failed(1);
        },
    };
    let mut prefs = match UserPrefs::load_for_wizard_with_kdl(&path, opts) {
        Ok(prefs) => prefs,
        Err(error) => {
            eprintln!("{error}");
            return WizardEnd::Failed(1);
        },
    };

    let theme = SimpleTheme;
    if !confirm_continue(&theme, copy::what_this_is(), true) {
        return cancel();
    }
    if !confirm_continue(&theme, copy::how_it_works(), true) {
        return cancel();
    }

    println!("{}", copy::konfigurator_intro());
    prefs = match configure_prefs(&theme, prefs) {
        Some(prefs) => prefs,
        None => return cancel(),
    };

    println!("{}", copy::quick_start(&path, kind));
    let finish = match Confirm::with_theme(&theme)
        .with_prompt("Finish and save these preferences?")
        .default(true)
        .interact()
    {
        Ok(value) => value,
        Err(_) => return cancel(),
    };
    if !finish {
        return cancel();
    }

    match persist_finished(opts, prefs) {
        Ok(_) => WizardEnd::Finished,
        Err(error) => {
            eprintln!("{error}");
            WizardEnd::Failed(1)
        },
    }
}

fn configure_prefs(theme: &SimpleTheme, mut prefs: UserPrefs) -> Option<UserPrefs> {
    const CUSTOM_THEME: &str = "Enter a custom theme name…";
    let mut choices = UserPrefs::theme_items(prefs.display_theme());
    choices.push(CUSTOM_THEME.to_owned());
    let initial = choices
        .iter()
        .position(|item| item == prefs.display_theme())
        .unwrap_or(0);
    let selected = Select::with_theme(theme)
        .with_prompt("Theme (grayscale is the product default)")
        .items(&choices)
        .default(initial)
        .interact()
        .ok()?;
    prefs.theme = Some(if choices[selected] == CUSTOM_THEME {
        let custom: String = Input::with_theme(theme)
            .with_prompt("Custom theme name")
            .default(prefs.display_theme().to_owned())
            .interact_text()
            .ok()?;
        let custom = custom.trim();
        if custom.is_empty() {
            return None;
        }
        custom.to_owned()
    } else {
        choices[selected].clone()
    });

    let mut mouse_mode = confirm_flag(
        theme,
        "Mouse mode — clickable Sessions rail, tabs, buttons, and wheel scroll (hold Shift to bypass)",
        prefs.display_mouse_mode(),
    )?;
    if !mouse_mode {
        println!(
            "\nWarning: disabling mouse mode turns off clickable Sessions rail, tabs, and buttons,\n\
             and causes wheel scroll to send Up/Down arrow keys in alt-screen terminals\n\
             (such as vc-terminal / Alacritty)."
        );
        let _ = io::stdout().flush();
        let keep_enabled = confirm_flag(theme, "Keep mouse mode enabled? (recommended)", true)?;
        if keep_enabled {
            mouse_mode = true;
        }
    }
    prefs.mouse_mode = Some(mouse_mode);
    prefs.pane_frames = Some(confirm_flag(
        theme,
        "Pane frames — draw borders and titles around panes",
        prefs.display_pane_frames(),
    )?);
    prefs.copy_on_select = Some(confirm_flag(
        theme,
        "Copy on select — copy mouse selections to the clipboard",
        prefs.display_copy_on_select(),
    )?);
    prefs.simplified_ui = Some(confirm_flag(
        theme,
        "Simplified UI — flat chrome tiles compatible with all monospace fonts",
        prefs.display_simplified_ui(),
    )?);
    Some(prefs)
}

fn confirm_flag(theme: &SimpleTheme, prompt: &str, default: bool) -> Option<bool> {
    Confirm::with_theme(theme)
        .with_prompt(prompt)
        .default(default)
        .interact()
        .ok()
}

fn confirm_continue(theme: &SimpleTheme, page: &str, default: bool) -> bool {
    println!("{page}");
    println!("Enter continues. n cancels and writes nothing.");
    let _ = io::stdout().flush();
    Confirm::with_theme(theme)
        .with_prompt("Continue?")
        .default(default)
        .interact()
        .unwrap_or(false)
}

fn cancel() -> WizardEnd {
    eprintln!("Cancelled. Nothing was written.");
    WizardEnd::Cancelled
}

pub fn offer_first_run() -> Option<bool> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return None;
    }
    println!("{}", copy::first_run_offer());
    Confirm::with_theme(&SimpleTheme)
        .with_prompt("Run the first-run wizard before the workspace?")
        .default(true)
        .interact()
        .ok()
}
