use std::io::prelude::*;
use std::process::{Child, Command, Stdio};
use std::thread::JoinHandle;

use anyhow::{Context, Result};

fn is_utf8_locale(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower.contains("utf-8") || lower.contains("utf8")
}

fn apply_utf8_locale_env_with<F>(command: &mut Command, mut lookup: F)
where
    F: FnMut(&str) -> Option<String>,
{
    if let Some(lc_all) = lookup("LC_ALL")
        && !is_utf8_locale(&lc_all)
    {
        command.env_remove("LC_ALL");
    }

    let has_utf8_lc_ctype = lookup("LC_CTYPE").is_some_and(|v| is_utf8_locale(&v));
    if !has_utf8_lc_ctype {
        #[cfg(target_os = "macos")]
        command.env("LC_CTYPE", "UTF-8");
        #[cfg(all(unix, not(target_os = "macos")))]
        command.env("LC_CTYPE", "C.UTF-8");
    }

    let has_utf8_lang = lookup("LANG").is_some_and(|v| is_utf8_locale(&v));
    if !has_utf8_lang {
        command.env("LANG", "en_US.UTF-8");
    }
}

/// Ensure clipboard child processes (notably macOS `pbcopy` spawned from a
/// GUI-launched server daemon carrying `__CF_USER_TEXT_ENCODING=0x1F5:0:0`
/// without `LANG`/`LC_CTYPE`) decode stdin as UTF-8 instead of MacRoman.
fn apply_utf8_locale_env(command: &mut Command) {
    apply_utf8_locale_env_with(command, |key| std::env::var(key).ok());
}

pub struct CopyCommand {
    command: String,
    args: Vec<String>,
}

impl CopyCommand {
    pub fn new(command: String) -> Self {
        let mut command_with_args = command.split(' ').map(String::from);

        Self {
            command: command_with_args.next().expect("missing command"),
            args: command_with_args.collect(),
        }
    }
    pub fn set(&self, value: String) -> Result<()> {
        let mut command = Command::new(self.command.clone());
        command.args(self.args.clone()).stdin(Stdio::piped());
        apply_utf8_locale_env(&mut command);
        let mut process = command
            .spawn()
            .with_context(|| format!("couldn't spawn {}", self.command))?;
        // Close stdin after the write so the child sees EOF (powershell
        // `ReadToEnd`, `cat > file`, …) and can finish promptly.
        {
            let mut stdin = process.stdin.take().context("could not get stdin")?;
            stdin
                .write_all(value.as_bytes())
                .with_context(|| format!("couldn't write to {} stdin", self.command))?;
        }

        reap(process);

        Ok(())
    }
}

/// Wait for the copy command's process in the background so it never lingers as
/// a zombie once it exits, without killing X11/Wayland clipboard helpers
/// (`xsel`, `xclip`, `wl-copy`) that stay alive while they own the selection.
fn reap(mut process: Child) -> JoinHandle<()> {
    std::thread::spawn(move || {
        if let Err(e) = process.wait() {
            log::error!("Clipboard failure: {}", e);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_locale_detection_handles_common_values() {
        assert!(is_utf8_locale("UTF-8"));
        assert!(is_utf8_locale("C.UTF-8"));
        assert!(is_utf8_locale("en_US.UTF-8"));
        assert!(is_utf8_locale("pl_PL.utf8"));
        assert!(!is_utf8_locale(""));
        assert!(!is_utf8_locale("C"));
        assert!(!is_utf8_locale("POSIX"));
    }

    #[cfg(unix)]
    #[test]
    fn apply_utf8_locale_env_injects_utf8_for_gui_daemon_without_locale() {
        let mut cmd = Command::new("/usr/bin/env");
        apply_utf8_locale_env_with(&mut cmd, |key| match key {
            "LC_ALL" => Some("C".to_string()),
            _ => None,
        });
        let envs: std::collections::HashMap<_, _> = cmd
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|val| val.to_string_lossy().into_owned()),
                )
            })
            .collect();
        assert_eq!(envs.get("LC_ALL"), Some(&None));
        assert!(
            envs.get("LC_CTYPE")
                .and_then(|v| v.as_deref())
                .is_some_and(is_utf8_locale),
            "expected UTF-8 LC_CTYPE override, got {:?}",
            envs.get("LC_CTYPE")
        );
        assert!(
            envs.get("LANG")
                .and_then(|v| v.as_deref())
                .is_some_and(is_utf8_locale),
            "expected UTF-8 LANG override, got {:?}",
            envs.get("LANG")
        );
    }

    #[cfg(unix)]
    #[test]
    fn apply_utf8_locale_env_preserves_existing_utf8_locale() {
        let mut cmd = Command::new("/usr/bin/env");
        apply_utf8_locale_env_with(&mut cmd, |key| match key {
            "LANG" => Some("pl_PL.UTF-8".to_string()),
            "LC_CTYPE" => Some("pl_PL.UTF-8".to_string()),
            _ => None,
        });
        assert_eq!(cmd.get_envs().count(), 0);
    }
}
