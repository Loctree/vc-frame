use super::PaneId;
use std::{path::Path, sync::LazyLock};
use zellij_utils::{
    data::{BareKey, InputMode, KeyWithModifier, PANELS_COMPOSER_COMMAND},
    envs,
    input::{actions::Action, command::RunCommand, config::Config},
};

const RUNNER: &str = r#"
if command -v bash >/dev/null 2>&1; then
    exec bash -c "$4" vc-frame-composer "$1" "$2" "$3"
fi
exec sh -c "$5" vc-frame-composer "$1" "$2" "$3"
"#;
const BASH_COMPOSER: &str = concat!(
    include_str!("../../../assets/operator-scripts/composer-submit.sh"),
    "\n",
    include_str!("../../../assets/operator-scripts/vc-composer.sh"),
);
const POSIX_COMPOSER: &str = concat!(
    include_str!("../../../assets/operator-scripts/composer-submit.sh"),
    "\n",
    include_str!("../../../assets/operator-scripts/composer-fallback.sh"),
);

// Match the shipped entry points by their complete invocations. A pane title
// (which the user can change) carries no dispatch or identity authority.
static KEYBIND_COMMAND: LazyLock<Option<RunCommand>> = LazyLock::new(|| {
    let config = Config::from_default_assets().ok()?;
    let key = KeyWithModifier::new(BareKey::Char('e')).with_super_modifier();
    config
        .keybinds
        .get_actions_for_key_in_mode(&InputMode::Normal, &key)?
        .iter()
        .find_map(|action| match action {
            Action::NewFloatingPane {
                command: Some(command),
                ..
            }
            | Action::Run { command, .. } => Some(command.clone().into()),
            _ => None,
        })
});

pub(super) fn prepare(command: &mut RunCommand, source: Option<PaneId>) -> bool {
    let [option, body] = command.args.as_slice() else {
        return false;
    };
    if command.command != Path::new("sh") || option != "-c" {
        return false;
    }
    if body != PANELS_COMPOSER_COMMAND
        && !KEYBIND_COMMAND.as_ref().is_some_and(|keybind| {
            keybind.command == command.command && keybind.args == command.args
        })
    {
        return false;
    }

    // Read the previous pane before the OS assigns the Composer its own
    // VC_FRAME_PANE_ID. The editor must never guess its sender from focus.
    let pane = match source {
        Some(PaneId::Terminal(id)) => id.to_string(),
        _ => String::new(),
    };
    command.args = vec![
        "-c".into(),
        RUNNER.into(),
        "vc-frame-composer".into(),
        pane,
        envs::get_session_name().unwrap_or_default(),
        envs::get_socket_dir().unwrap_or_default(),
        BASH_COMPOSER.into(),
        POSIX_COMPOSER.into(),
    ];
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_composer_entries_pin_the_source_and_keep_pane_policy() {
        let chip = RunCommand {
            command: "sh".into(),
            args: vec!["-c".into(), PANELS_COMPOSER_COMMAND.into()],
            ..RunCommand::default()
        };
        let keybind = KEYBIND_COMMAND
            .clone()
            .expect("Cmd+E must open the Composer");
        for mut command in [chip, keybind] {
            let hold = command.hold_on_close;
            assert!(prepare(&mut command, Some(PaneId::Terminal(42))));
            assert_eq!(command.args[3], "42");
            assert_eq!(command.hold_on_close, hold);
        }
    }

    #[test]
    fn unrelated_shell_command_keeps_its_arguments() {
        let mut command = RunCommand {
            command: "sh".into(),
            args: vec!["-c".into(), "echo Composer".into()],
            ..RunCommand::default()
        };
        let original = command.clone();
        assert!(!prepare(&mut command, Some(PaneId::Terminal(42))));
        assert_eq!(command, original);
    }
}
