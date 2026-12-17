//! Operator preferences in `config.toml`.
//!
//! `config.kdl` remains the native session config. This file is the onboarding
//! writer: TUI and loopback HTTP share it, comments and unrelated keys stay,
//! and present keys are applied onto [`Options`] after KDL load and before CLI
//! flags. Keys that are absent from the TOML do not overlay KDL.

use crate::cli::CliArgs;
use crate::home;
use crate::input::config::{Config, ConfigError};
use crate::input::options::Options;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use thiserror::Error;
use toml_edit::{DocumentMut, Item, value};

pub const USER_PREFS_FILE_NAME: &str = "config.toml";
pub const USER_PREFS_VERSION: u32 = 1;
pub const THEME_GRAYSCALE: &str = "grayscale";
pub const THEME_TOKYO_NIGHT: &str = "tokyo-night";
pub const NATIVE_THEMES: &[&str] = &[
    THEME_GRAYSCALE,
    "ansi",
    "ao",
    "atelier-sulphurpool",
    "ayu-dark",
    "ayu-light",
    "ayu-mirage",
    "blade-runner",
    "catppuccin-frappe",
    "catppuccin-latte",
    "catppuccin-macchiato",
    "catppuccin-mocha",
    "dayfox",
    "dracula",
    "flexoki-dark",
    "gruber-darker",
    "gruvbox-dark",
    "gruvbox-light",
    "iceberg-dark",
    "iceberg-light",
    "kanagawa",
    "lucario",
    "menace",
    "molokai-dark",
    "monochrome",
    "night-owl",
    "nightfox",
    "nord",
    "one-half-dark",
    "onedark",
    "pastel",
    "pencil-light",
    "retro-wave",
    "solarized-dark",
    "solarized-light",
    "terafox",
    THEME_TOKYO_NIGHT,
    "tokyo-night-dark",
    "tokyo-night-light",
    "tokyo-night-storm",
    "vesper",
];

#[derive(Debug, Error)]
pub enum UserPrefsError {
    #[error("could not read operator preferences {path}: {source}")]
    Read {
        path: String,
        #[source]
        source: io::Error,
    },
    #[error("invalid operator preferences {path}: {reason}")]
    Parse { path: String, reason: String },
    #[error("could not write operator preferences {path}: {source}")]
    Write {
        path: String,
        #[source]
        source: io::Error,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserPrefs {
    pub completed: bool,
    pub completed_at: Option<String>,
    pub version: u32,
    /// Absent means the TOML does not set a theme and KDL keeps its own.
    pub theme: Option<String>,
    pub mouse_mode: Option<bool>,
    pub pane_frames: Option<bool>,
    pub copy_on_select: Option<bool>,
    pub simplified_ui: Option<bool>,
}

impl Default for UserPrefs {
    fn default() -> Self {
        Self {
            completed: false,
            completed_at: None,
            version: USER_PREFS_VERSION,
            theme: Some(THEME_GRAYSCALE.to_owned()),
            mouse_mode: Some(true),
            pane_frames: Some(true),
            copy_on_select: Some(true),
            simplified_ui: Some(false),
        }
    }
}

impl UserPrefs {
    pub fn finished_now(mut self) -> Self {
        self.completed = true;
        self.completed_at = Some(completion_stamp());
        self.version = USER_PREFS_VERSION;
        self
    }

    pub fn theme_choices() -> &'static [&'static str] {
        NATIVE_THEMES
    }

    /// Product choices plus a stored custom theme, so re-entry does not coerce it.
    pub fn theme_items(current: &str) -> Vec<String> {
        let mut items: Vec<String> = Self::theme_choices()
            .iter()
            .map(|item| (*item).to_owned())
            .collect();
        let current = current.trim();
        if !current.is_empty() && !items.iter().any(|item| item == current) {
            items.push(current.to_owned());
        }
        items
    }

    pub fn display_theme(&self) -> &str {
        self.theme.as_deref().unwrap_or(THEME_GRAYSCALE)
    }

    pub fn display_mouse_mode(&self) -> bool {
        self.mouse_mode.unwrap_or(true)
    }

    pub fn display_pane_frames(&self) -> bool {
        self.pane_frames.unwrap_or(true)
    }

    pub fn display_copy_on_select(&self) -> bool {
        self.copy_on_select.unwrap_or(true)
    }

    pub fn display_simplified_ui(&self) -> bool {
        self.simplified_ui.unwrap_or(false)
    }

    /// Overlay only keys present in the TOML. Grayscale clears `theme` so the
    /// built-in chrome stays in force even when `config.kdl` named a color theme.
    pub fn apply_to_options(&self, mut options: Options) -> Options {
        if let Some(theme) = &self.theme {
            options.theme = match theme.as_str() {
                THEME_GRAYSCALE => None,
                other => Some(other.to_owned()),
            };
        }
        if let Some(mouse_mode) = self.mouse_mode {
            options.mouse_mode = Some(mouse_mode);
        }
        if let Some(pane_frames) = self.pane_frames {
            options.pane_frames = Some(pane_frames);
        }
        if let Some(copy_on_select) = self.copy_on_select {
            options.copy_on_select = Some(copy_on_select);
        }
        if let Some(simplified_ui) = self.simplified_ui {
            options.simplified_ui = Some(simplified_ui);
        }
        options
    }

    /// Load preferences for the wizard. A missing file is empty defaults.
    /// An unreadable or invalid file is an error: the file is not rewritten.
    pub fn load_for_wizard(path: &Path) -> Result<Self, UserPrefsError> {
        Ok(load(path)?.with_wizard_defaults())
    }

    /// Initialize the wizard from raw KDL, then retain explicit TOML keys.
    /// Reading raw KDL avoids applying this TOML again through `Config`.
    pub fn load_for_wizard_with_kdl(path: &Path, opts: &CliArgs) -> Result<Self, UserPrefsError> {
        let prefs = load(path)?;
        let Some(kdl_path) = Config::config_file_path(opts).filter(|path| path.exists()) else {
            return Ok(prefs.with_wizard_defaults());
        };
        let config = Config::from_path(&kdl_path, None).map_err(|error| UserPrefsError::Parse {
            path: kdl_path.display().to_string(),
            reason: error.to_string(),
        })?;
        Ok(prefs.with_wizard_config_defaults(&config.options))
    }

    fn with_wizard_defaults(self) -> Self {
        Self {
            theme: Some(self.display_theme().to_owned()),
            mouse_mode: Some(self.display_mouse_mode()),
            pane_frames: Some(self.display_pane_frames()),
            copy_on_select: Some(self.display_copy_on_select()),
            simplified_ui: Some(self.display_simplified_ui()),
            ..self
        }
    }

    /// Fill only absent onboarding values from parsed KDL options.
    pub fn with_wizard_config_defaults(mut self, options: &Options) -> Self {
        if self.theme.is_none() {
            self.theme = options.theme.clone();
        }
        if self.mouse_mode.is_none() {
            self.mouse_mode = options.mouse_mode;
        }
        if self.pane_frames.is_none() {
            self.pane_frames = options.pane_frames;
        }
        if self.copy_on_select.is_none() {
            self.copy_on_select = options.copy_on_select;
        }
        if self.simplified_ui.is_none() {
            self.simplified_ui = options.simplified_ui;
        }
        self.with_wizard_defaults()
    }
}

pub fn resolve_prefs_path(opts: &CliArgs) -> Option<PathBuf> {
    if let Some(dir) = &opts.config_dir {
        return Some(dir.join(USER_PREFS_FILE_NAME));
    }
    if let Some(file) = &opts.config {
        return file
            .parent()
            .map(|parent| parent.join(USER_PREFS_FILE_NAME));
    }
    home::find_default_config_dir().map(|dir| dir.join(USER_PREFS_FILE_NAME))
}

/// Path used when the wizard writes. Creates the home config dir only when
/// neither `--config-dir` nor `--config` was given and no default dir exists.
pub fn resolve_prefs_path_for_write(opts: &CliArgs) -> Result<PathBuf, UserPrefsError> {
    if let Some(path) = resolve_prefs_path(opts) {
        return Ok(path);
    }
    home::try_create_home_config_dir();
    home::home_config_dir()
        .map(|dir| dir.join(USER_PREFS_FILE_NAME))
        .ok_or_else(|| UserPrefsError::Write {
            path: USER_PREFS_FILE_NAME.to_owned(),
            source: io::Error::new(
                io::ErrorKind::NotFound,
                "no config directory is available for operator preferences",
            ),
        })
}

pub fn is_completed(path: Option<&Path>) -> bool {
    let Some(path) = path else {
        return false;
    };
    match load(path) {
        Ok(prefs) => prefs.completed,
        Err(_) => false,
    }
}

pub fn load(path: &Path) -> Result<UserPrefs, UserPrefsError> {
    if !path.exists() {
        return Ok(UserPrefs {
            completed: false,
            completed_at: None,
            version: USER_PREFS_VERSION,
            theme: None,
            mouse_mode: None,
            pane_frames: None,
            copy_on_select: None,
            simplified_ui: None,
        });
    }
    let raw = fs::read_to_string(path).map_err(|source| UserPrefsError::Read {
        path: path.display().to_string(),
        source,
    })?;
    load_from_str(path, &raw)
}

fn load_from_str(path: &Path, raw: &str) -> Result<UserPrefs, UserPrefsError> {
    if raw.trim().is_empty() {
        return Ok(UserPrefs {
            completed: false,
            completed_at: None,
            version: USER_PREFS_VERSION,
            theme: None,
            mouse_mode: None,
            pane_frames: None,
            copy_on_select: None,
            simplified_ui: None,
        });
    }
    let parsed: toml::Value = raw.parse().map_err(|error| UserPrefsError::Parse {
        path: path.display().to_string(),
        reason: format!("{error}"),
    })?;
    let onboarding = parsed.get("onboarding");
    let preferences = parsed.get("preferences");
    Ok(UserPrefs {
        completed: table_bool(onboarding, "completed").unwrap_or(false),
        completed_at: table_string(onboarding, "completed_at").filter(|s| !s.is_empty()),
        version: table_u32(onboarding, "version").unwrap_or(USER_PREFS_VERSION),
        theme: table_string(preferences, "theme").filter(|theme| !theme.is_empty()),
        mouse_mode: table_bool(preferences, "mouse_mode"),
        pane_frames: table_bool(preferences, "pane_frames"),
        copy_on_select: table_bool(preferences, "copy_on_select"),
        simplified_ui: table_bool(preferences, "simplified_ui"),
    })
}

fn table_bool(table: Option<&toml::Value>, key: &str) -> Option<bool> {
    table
        .and_then(|value| value.get(key))
        .and_then(toml::Value::as_bool)
}

fn table_string(table: Option<&toml::Value>, key: &str) -> Option<String> {
    table
        .and_then(|value| value.get(key))
        .and_then(|value| value.as_str().map(str::to_owned))
}

fn table_u32(table: Option<&toml::Value>, key: &str) -> Option<u32> {
    table
        .and_then(|value| value.get(key))
        .and_then(toml::Value::as_integer)
        .and_then(|value| u32::try_from(value).ok())
}

/// Merge `prefs` into existing TOML text using a document editor.
/// Unrelated keys, comments, and multiline strings stay.
pub fn merge_toml_text(existing: &str, prefs: &UserPrefs) -> Result<String, UserPrefsError> {
    if existing.trim().is_empty() {
        return Ok(render_template(prefs));
    }
    let mut doc: DocumentMut = existing.parse().map_err(|error| UserPrefsError::Parse {
        path: USER_PREFS_FILE_NAME.to_owned(),
        reason: format!("{error}"),
    })?;
    set_table_value(&mut doc, "onboarding", "completed", value(prefs.completed))?;
    set_table_value(
        &mut doc,
        "onboarding",
        "completed_at",
        value(prefs.completed_at.clone().unwrap_or_default()),
    )?;
    set_table_value(
        &mut doc,
        "onboarding",
        "version",
        value(i64::from(prefs.version)),
    )?;
    if let Some(theme) = &prefs.theme {
        set_table_value(&mut doc, "preferences", "theme", value(theme.as_str()))?;
    }
    if let Some(mouse_mode) = prefs.mouse_mode {
        set_table_value(&mut doc, "preferences", "mouse_mode", value(mouse_mode))?;
    }
    if let Some(pane_frames) = prefs.pane_frames {
        set_table_value(&mut doc, "preferences", "pane_frames", value(pane_frames))?;
    }
    if let Some(copy_on_select) = prefs.copy_on_select {
        set_table_value(
            &mut doc,
            "preferences",
            "copy_on_select",
            value(copy_on_select),
        )?;
    }
    if let Some(simplified_ui) = prefs.simplified_ui {
        set_table_value(
            &mut doc,
            "preferences",
            "simplified_ui",
            value(simplified_ui),
        )?;
    }
    Ok(doc.to_string())
}

fn set_table_value(
    doc: &mut DocumentMut,
    table: &str,
    key: &str,
    item: Item,
) -> Result<(), UserPrefsError> {
    if !doc.contains_key(table) {
        doc[table] = toml_edit::table();
    }
    let slot = doc.get_mut(table).ok_or_else(|| UserPrefsError::Parse {
        path: USER_PREFS_FILE_NAME.to_owned(),
        reason: format!("missing table {table}"),
    })?;
    let parsed_table = slot.as_table_mut().ok_or_else(|| UserPrefsError::Parse {
        path: USER_PREFS_FILE_NAME.to_owned(),
        reason: format!("{table} is not a table"),
    })?;
    parsed_table[key] = item;
    Ok(())
}

pub fn write_prefs(path: &Path, prefs: &UserPrefs) -> Result<(), UserPrefsError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|source| UserPrefsError::Write {
            path: path.display().to_string(),
            source,
        })?;
    }
    let existing = if path.exists() {
        fs::read_to_string(path).map_err(|source| UserPrefsError::Read {
            path: path.display().to_string(),
            source,
        })?
    } else {
        String::new()
    };
    let next = merge_toml_text(&existing, prefs).map_err(|error| match error {
        UserPrefsError::Parse { reason, .. } => UserPrefsError::Parse {
            path: path.display().to_string(),
            reason,
        },
        other => other,
    })?;
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let mut tmp = tempfile::Builder::new()
        .prefix(".vc-frame-prefs-")
        .suffix(".tmp")
        .tempfile_in(parent)
        .map_err(|source| UserPrefsError::Write {
            path: path.display().to_string(),
            source,
        })?;
    tmp.write_all(next.as_bytes())
        .map_err(|source| UserPrefsError::Write {
            path: path.display().to_string(),
            source,
        })?;
    tmp.flush().map_err(|source| UserPrefsError::Write {
        path: path.display().to_string(),
        source,
    })?;
    tmp.persist(path).map_err(|error| UserPrefsError::Write {
        path: path.display().to_string(),
        source: error.error,
    })?;
    Ok(())
}

pub fn apply_to_config(config: Config, opts: &CliArgs) -> Result<Config, ConfigError> {
    let Some(path) = resolve_prefs_path(opts) else {
        return Ok(config);
    };
    if !path.exists() {
        return Ok(config);
    }
    let prefs = load(&path).map_err(|error| ConfigError::Std(Box::new(error)))?;
    let mut config = config;
    config.options = prefs.apply_to_options(config.options);
    Ok(config)
}

fn completion_stamp() -> String {
    let now = std::time::SystemTime::now();
    humantime::format_rfc3339_seconds(now).to_string()
}

fn render_template(prefs: &UserPrefs) -> String {
    let completed_at = prefs.completed_at.clone().unwrap_or_default();
    let theme = prefs.display_theme();
    format!(
        "# vc-frame operator preferences\n\
         # Written by `vc-frame onboard` (terminal wizard or `vc-frame onboard --web`).\n\
         # Unrelated keys and comments in this file are preserved on rewrite.\n\
         # Session effect: present keys apply on the next workspace start.\n\
         # `config.kdl` layouts and keybinds are not rewritten here.\n\
         # Explicit CLI flags still win.\n\
         \n\
         [onboarding]\n\
         completed = {completed}\n\
         completed_at = \"{completed_at}\"\n\
         version = {version}\n\
         \n\
         [preferences]\n\
         # grayscale = built-in chrome (product default). Named themes are opt-in color.\n\
         theme = \"{theme}\"\n\
         mouse_mode = {mouse_mode}\n\
         pane_frames = {pane_frames}\n\
         copy_on_select = {copy_on_select}\n\
         simplified_ui = {simplified_ui}\n",
        completed = if prefs.completed { "true" } else { "false" },
        version = prefs.version,
        theme = escape_toml_str(theme),
        mouse_mode = bool_text(prefs.display_mouse_mode()),
        pane_frames = bool_text(prefs.display_pane_frames()),
        copy_on_select = bool_text(prefs.display_copy_on_select()),
        simplified_ui = bool_text(prefs.display_simplified_ui()),
        completed_at = escape_toml_str(&completed_at),
    )
}

fn bool_text(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

fn escape_toml_str(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::CliArgs;

    fn sample_finished() -> UserPrefs {
        UserPrefs {
            completed: true,
            completed_at: Some("2026-12-15T12:00:00Z".to_owned()),
            version: 1,
            theme: Some(THEME_TOKYO_NIGHT.to_owned()),
            mouse_mode: Some(false),
            pane_frames: Some(false),
            copy_on_select: Some(true),
            simplified_ui: Some(true),
        }
    }

    #[test]
    fn empty_merge_writes_template_with_values() {
        let prefs = sample_finished();
        let text = merge_toml_text("", &prefs).unwrap();
        assert!(text.contains("# vc-frame operator preferences"));
        assert!(text.contains("theme = \"tokyo-night\""));
        assert!(text.contains("mouse_mode = false"));
        assert!(text.contains("completed = true"));
        let loaded = load_from_str(Path::new("config.toml"), &text).unwrap();
        assert_eq!(loaded.theme.as_deref(), Some(THEME_TOKYO_NIGHT));
        assert_eq!(loaded.mouse_mode, Some(false));
        assert!(loaded.completed);
    }

    #[test]
    fn merge_preserves_comments_and_unrelated_keys() {
        let existing = r#"# keep this header
keep_me = "yes"

[other]
# other comment
name = "operator"

[preferences]
theme = "grayscale"
mouse_mode = true
"#;
        let prefs = sample_finished();
        let text = merge_toml_text(existing, &prefs).unwrap();
        assert!(text.contains("# keep this header"));
        assert!(text.contains("keep_me = \"yes\""));
        assert!(text.contains("# other comment"));
        assert!(text.contains("name = \"operator\""));
        assert!(text.contains("theme = \"tokyo-night\""));
        assert!(text.contains("mouse_mode = false"));
        assert!(text.contains("[onboarding]"));
        assert!(text.contains("completed = true"));
    }

    #[test]
    fn merge_does_not_treat_table_names_inside_multiline_strings() {
        let existing = r#"keep_me = """
[preferences]
theme = "not-this"
"""

[other]
name = "operator"
"#;
        let prefs = sample_finished();
        let text = merge_toml_text(existing, &prefs).unwrap();
        assert!(text.contains("theme = \"not-this\""));
        assert!(text.contains("theme = \"tokyo-night\""));
        assert!(text.contains("name = \"operator\""));
        let loaded = load_from_str(Path::new("config.toml"), &text).unwrap();
        assert_eq!(loaded.theme.as_deref(), Some(THEME_TOKYO_NIGHT));
    }

    #[test]
    fn custom_theme_is_not_normalized_to_grayscale() {
        let existing = r#"[preferences]
theme = "dracula"
"#;
        let loaded = load_from_str(Path::new("config.toml"), existing).unwrap();
        assert_eq!(loaded.theme.as_deref(), Some("dracula"));
        let options = loaded.apply_to_options(Options {
            theme: Some("default".to_owned()),
            ..Options::default()
        });
        assert_eq!(options.theme.as_deref(), Some("dracula"));
        let rewritten = merge_toml_text(existing, &loaded).unwrap();
        assert!(rewritten.contains("theme = \"dracula\""));
        assert!(!rewritten.contains("theme = \"grayscale\""));
    }

    #[test]
    fn unrelated_toml_does_not_mask_kdl_options() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join(USER_PREFS_FILE_NAME),
            "# leftover\nkeep_me = \"yes\"\n\n[other]\nname = \"operator\"\n",
        )
        .unwrap();
        let opts = CliArgs {
            config_dir: Some(dir.path().to_path_buf()),
            ..CliArgs::default()
        };
        let config = Config {
            options: Options {
                theme: Some("dracula".to_owned()),
                mouse_mode: Some(false),
                pane_frames: Some(false),
                ..Options::default()
            },
            ..Config::from_default_assets().unwrap()
        };
        let config = apply_to_config(config, &opts).unwrap();
        assert_eq!(config.options.theme.as_deref(), Some("dracula"));
        assert_eq!(config.options.mouse_mode, Some(false));
        assert_eq!(config.options.pane_frames, Some(false));
    }

    #[test]
    fn write_does_not_clobber_sibling_config_toml_tmp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(USER_PREFS_FILE_NAME);
        let sibling = path.with_extension("toml.tmp");
        fs::write(&sibling, "SENTINEL-DO-NOT-TOUCH").unwrap();
        write_prefs(&path, &sample_finished()).unwrap();
        assert_eq!(
            fs::read_to_string(&sibling).unwrap(),
            "SENTINEL-DO-NOT-TOUCH"
        );
        assert!(path.exists());
        assert_eq!(
            load(&path).unwrap().theme.as_deref(),
            Some(THEME_TOKYO_NIGHT)
        );
    }

    #[test]
    fn invalid_toml_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(USER_PREFS_FILE_NAME);
        let original = "keep_me = true\n\nbroken =\n";
        fs::write(&path, original).unwrap();
        let err = write_prefs(&path, &sample_finished()).unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains(&path.display().to_string()),
            "write error must name the path:\n{msg}"
        );
        assert!(
            msg.contains("line") || msg.contains("column"),
            "write error must name line/column:\n{msg}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
    }

    #[test]
    fn load_for_wizard_reports_path_and_leaves_invalid_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(USER_PREFS_FILE_NAME);
        let original = "keep_me = true\n\nbroken =\n";
        fs::write(&path, original).unwrap();
        let err = UserPrefs::load_for_wizard(&path).unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains(&path.display().to_string()),
            "load error must name the path:\n{msg}"
        );
        assert!(
            msg.contains("line") || msg.contains("column"),
            "load error must name line/column:\n{msg}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
    }

    #[test]
    fn write_then_load_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(USER_PREFS_FILE_NAME);
        let prefs = sample_finished();
        write_prefs(&path, &prefs).unwrap();
        let loaded = load(&path).unwrap();
        assert_eq!(loaded.theme, prefs.theme);
        assert_eq!(loaded.mouse_mode, prefs.mouse_mode);
        assert_eq!(loaded.pane_frames, prefs.pane_frames);
        assert_eq!(loaded.copy_on_select, prefs.copy_on_select);
        assert_eq!(loaded.simplified_ui, prefs.simplified_ui);
        assert!(loaded.completed);
    }

    #[test]
    fn grayscale_clears_kdl_theme() {
        let options = Options {
            theme: Some("dracula".to_owned()),
            mouse_mode: Some(true),
            ..Options::default()
        };
        let prefs = UserPrefs::default();
        let applied = prefs.apply_to_options(options);
        assert_eq!(applied.theme, None);
        assert_eq!(applied.mouse_mode, Some(true));
    }

    #[test]
    fn apply_to_config_reads_isolated_toml() {
        let dir = tempfile::tempdir().unwrap();
        let prefs = sample_finished();
        write_prefs(&dir.path().join(USER_PREFS_FILE_NAME), &prefs).unwrap();
        let opts = CliArgs {
            config_dir: Some(dir.path().to_path_buf()),
            ..CliArgs::default()
        };
        let config = Config::from_default_assets().unwrap();
        let config = apply_to_config(config, &opts).unwrap();
        assert_eq!(config.options.theme.as_deref(), Some(THEME_TOKYO_NIGHT));
        assert_eq!(config.options.mouse_mode, Some(false));
        assert_eq!(config.options.simplified_ui, Some(true));
    }

    #[test]
    fn cli_options_still_win_after_prefs() {
        let prefs = sample_finished();
        let with_prefs = prefs.apply_to_options(Options::default());
        let cli = Options {
            theme: Some("dracula".to_owned()),
            mouse_mode: Some(true),
            ..Options::default()
        };
        let merged = with_prefs.merge(cli);
        assert_eq!(merged.theme.as_deref(), Some("dracula"));
        assert_eq!(merged.mouse_mode, Some(true));
        assert_eq!(merged.pane_frames, Some(false));
    }

    #[test]
    fn missing_file_is_not_completed() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!is_completed(Some(&dir.path().join(USER_PREFS_FILE_NAME))));
        assert!(!is_completed(None));
    }
}
