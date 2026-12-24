//! Settings exposed by the small native first-use panel. The on-disk
//! format and keymap remain the window manager's existing ones.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::{
    chord_label, compile_keys, default_config_text, default_navbar_text, key_to_vk, parse_pair,
    read_existing, vk_to_key, Action, Config, MainKey, StatusBar, WorkspaceAnchor, MAX_WORKSPACES,
    MOD_SHIFT,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirstRunSettings {
    pub per_monitor: bool,
    pub anchor: WorkspaceAnchor,
    pub workspaces: usize,
    pub keys: Vec<u32>,
    pub modifier: MainKey,
    pub bar: StatusBar,
    pub start_tiled: bool,
    pub cursor_follows_focus: bool,
    pub launcher_enabled: bool,
}

impl FirstRunSettings {
    fn from_config(cfg: &Config) -> Self {
        Self {
            per_monitor: cfg.per_monitor,
            anchor: cfg.workspace_anchor,
            workspaces: cfg.workspaces,
            keys: cfg.workspace_keys.clone(),
            modifier: cfg.main_key,
            bar: cfg.bar_choice(),
            start_tiled: cfg.start_tiled,
            cursor_follows_focus: cfg.cursor_follows_focus,
            launcher_enabled: cfg.launcher_enabled,
        }
    }

    /// A draft only. The caller still needs an explicit save.
    pub fn two_independent_displays() -> Self {
        Self {
            per_monitor: false,
            anchor: WorkspaceAnchor::Right,
            workspaces: 8,
            keys: b"16273849".iter().map(|&digit| u32::from(digit)).collect(),
            modifier: MainKey::WinAlt,
            bar: StatusBar::Legacy,
            start_tiled: false,
            cursor_follows_focus: false,
            launcher_enabled: true,
        }
    }

    pub fn workspace_keys_text(&self) -> String {
        self.keys
            .iter()
            .map(|&vk| vk_to_key(vk))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Strict GUI parsing: unlike the tolerant config reader, refuse any token
/// that would silently disappear, and do not treat an empty value as default.
pub fn parse_workspace_keys(text: &str) -> Result<Vec<u32>, String> {
    let keys: Vec<u32> = text
        .split([',', ' ', '\t'])
        .filter(|part| !part.is_empty())
        .map(|part| key_to_vk(part).ok_or_else(|| format!("Неизвестная клавиша: «{part}».")))
        .collect::<Result<_, _>>()?;
    if keys.is_empty() {
        return Err("Укажите хотя бы одну клавишу пространства.".into());
    }
    Ok(keys)
}

/// The effective settings plus the exact disk snapshot read when the panel
/// opened. Do not overwrite changes made in a different editor while open.
pub struct SettingsSnapshot {
    wm_path: PathBuf,
    navbar_path: PathBuf,
    wm: Option<String>,
    navbar: Option<String>,
    settings: FirstRunSettings,
}

impl SettingsSnapshot {
    pub fn read(wm_path: PathBuf, navbar_path: PathBuf) -> Result<Self, String> {
        let wm = read_existing(&wm_path).map_err(|error| error.to_string())?;
        let navbar = read_existing(&navbar_path).map_err(|error| error.to_string())?;
        let settings = FirstRunSettings::from_config(&parse_pair(
            wm.as_deref().unwrap_or(default_config_text()),
            navbar.as_deref().unwrap_or(default_navbar_text()),
        ));
        Ok(Self {
            wm_path,
            navbar_path,
            wm,
            navbar,
            settings,
        })
    }

    pub fn settings(&self) -> &FirstRunSettings {
        &self.settings
    }

    pub fn path(&self) -> &Path {
        &self.wm_path
    }

    /// Save only changed controls, leaving advanced settings and the navbar
    /// file alone. Return false when nothing changed (no file write).
    pub fn save(&self, desired: &FirstRunSettings) -> Result<bool, String> {
        if desired == &self.settings {
            return Ok(false);
        }
        self.finish_guide(desired)
    }

    /// Explicit completion also materializes an unchanged default profile.
    pub fn finish_guide(&self, desired: &FirstRunSettings) -> Result<bool, String> {
        if desired == &self.settings && self.wm.is_some() {
            return Ok(false);
        }
        if !(1..=MAX_WORKSPACES).contains(&desired.workspaces) {
            return Err(format!(
                "Число пространств должно быть от 1 до {MAX_WORKSPACES}."
            ));
        }
        let wm = self.wm.as_deref().unwrap_or(default_config_text());
        let navbar = self.navbar.as_deref().unwrap_or(default_navbar_text());
        let changed = self.updated_config(wm, desired);
        let parsed = parse_pair(&changed, navbar);
        if FirstRunSettings::from_config(&parsed) != *desired {
            return Err(
                "Эти значения не удалось применить. Проверьте переопределения в navbar.conf."
                    .into(),
            );
        }
        if self.settings.modifier != desired.modifier
            || self.settings.keys != desired.keys
            || self.settings.workspaces != desired.workspaces
        {
            check_workspace_bindings(&parsed)?;
        }

        // Closing a temporary file before rename matters on Windows. The
        // temporary file lives next to the destination, so rename does not
        // copy/truncate the live config even on a failed replace.
        let (temp, mut file) = make_temporary(&self.wm_path)
            .map_err(|error| format!("Не удалось подготовить файл настроек: {error}"))?;
        file.write_all(changed.as_bytes())
            .and_then(|()| file.sync_all())
            .map_err(|error| format!("Не удалось записать настройки: {error}"))?;
        drop(file);
        if read_existing(&self.wm_path).map_err(|error| error.to_string())? != self.wm
            || read_existing(&self.navbar_path).map_err(|error| error.to_string())? != self.navbar
        {
            return Err(
                "Файлы настроек изменились. Закройте и снова откройте окно, чтобы перечитать их."
                    .into(),
            );
        }

        fs::rename(&temp.0, &self.wm_path)
            .map_err(|error| format!("Не удалось заменить файл настроек: {error}"))?;
        Ok(true)
    }

    fn updated_config(&self, text: &str, next: &FirstRunSettings) -> String {
        let prior = &self.settings;
        let mut updates = Vec::<(&str, String)>::new();
        if next.per_monitor != prior.per_monitor {
            updates.push((
                "workspace_mode",
                if next.per_monitor {
                    "per_monitor"
                } else {
                    "shared"
                }
                .into(),
            ));
        }
        if next.anchor != prior.anchor {
            let label = match next.anchor {
                WorkspaceAnchor::Primary => "primary",
                WorkspaceAnchor::Left => "left",
                WorkspaceAnchor::Right => "right",
            };
            updates.push(("workspace_anchor", label.into()));
        }
        if next.workspaces != prior.workspaces {
            updates.push(("workspaces", next.workspaces.to_string()));
        }
        if next.keys != prior.keys {
            updates.push(("workspace_keys", next.workspace_keys_text()));
        }
        if next.modifier != prior.modifier {
            // Old configurations may spell this "mod"; update the last
            // active spelling instead of leaving an alias below the new key.
            let key = text
                .trim_start_matches('\u{feff}')
                .lines()
                .filter_map(|line| line.split_once('=').map(|(key, _)| key.trim()))
                .rfind(|key| matches!(*key, "main_key" | "mod"))
                .unwrap_or("main_key");
            updates.push((key, next.modifier.name().into()));
        }
        if next.bar != prior.bar {
            updates.push(("status_bar", next.bar.name().into()));
        }
        for (key, old, new) in [
            ("start_tiled", prior.start_tiled, next.start_tiled),
            (
                "cursor_follows_focus",
                prior.cursor_follows_focus,
                next.cursor_follows_focus,
            ),
            (
                "launcher_enabled",
                prior.launcher_enabled,
                next.launcher_enabled,
            ),
        ] {
            if old != new {
                updates.push((key, new.to_string()));
            }
        }
        crate::apply_updates(text, &updates)
    }
}

fn check_workspace_bindings(cfg: &Config) -> Result<(), String> {
    let map = compile_keys(cfg);
    for (index, &vk) in cfg.workspace_keys.iter().take(cfg.workspaces).enumerate() {
        for (action, extra) in [
            (Action::SwitchWorkspace, 0),
            (Action::MoveToWorkspace, MOD_SHIFT),
        ] {
            let mods = cfg.main_key.bits() | extra;
            if !map.binds.iter().any(|bind| {
                bind.mods == mods
                    && bind.vk == vk
                    && bind.action == action
                    && bind.arg as usize == index
            }) {
                return Err(format!(
                    "Сочетание {} для пространства {} занято или недоступно. Выберите другую клавишу.",
                    chord_label(mods, vk),
                    index + 1
                ));
            }
        }
    }
    Ok(())
}

static TEMP_ID: AtomicU64 = AtomicU64::new(0);

struct TempPath(PathBuf);

impl Drop for TempPath {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn make_temporary(path: &Path) -> io::Result<(TempPath, File)> {
    for _ in 0..16 {
        let id = TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let candidate =
            path.with_file_name(format!(".okna-settings-{}-{id}.tmp", std::process::id()));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((TempPath(candidate), file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "temporary name already in use",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestProfile(PathBuf);
    impl TestProfile {
        fn new() -> Self {
            let time = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let id = TEMP_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("okna-settings-{}-{time}-{id}", std::process::id()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn open(&self) -> Result<SettingsSnapshot, String> {
            SettingsSnapshot::read(self.0.join("okna.conf"), self.0.join("navbar.conf"))
        }
        fn wm(&self) -> PathBuf {
            self.0.join("okna.conf")
        }
    }
    impl Drop for TestProfile {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn only_explicit_completion_creates_an_unchanged_profile() {
        let profile = TestProfile::new();
        let panel = profile.open().unwrap();
        assert!(panel.finish_guide(panel.settings()).unwrap());
        assert!(profile.wm().is_file());
        let reopened = profile.open().unwrap();
        assert_eq!(reopened.settings(), panel.settings());
        assert!(!reopened.finish_guide(panel.settings()).unwrap());
    }

    #[test]
    fn first_run_preset_roundtrips_in_a_clean_portable_profile() {
        let profile = TestProfile::new();
        let panel = profile.open().unwrap();
        assert!(!panel.save(panel.settings()).unwrap());
        assert!(
            !profile.wm().exists(),
            "viewing settings should not create the config"
        );
        let preset = FirstRunSettings::two_independent_displays();
        assert!(panel.save(&preset).unwrap());
        let model = profile.open().unwrap();
        assert_eq!(model.settings(), &preset);
        assert_eq!(model.settings().workspace_keys_text(), "1 6 2 7 3 8 4 9");
        assert!(!profile.0.join("navbar.conf").exists());
        assert_eq!(fs::read_dir(&profile.0).unwrap().count(), 1);
    }

    #[test]
    fn saving_keeps_unrelated_text_and_replaces_the_effective_modifier_alias() {
        let profile = TestProfile::new();
        fs::write(
            profile.wm(),
            "# a note\nouter_gap = 19\nmain_key = lalt\nmod = win\n",
        )
        .unwrap();
        let nav = profile.0.join("navbar.conf");
        fs::write(&nav, "# my navbar\nheight = 42\n").unwrap();
        let panel = profile.open().unwrap();
        assert_eq!(panel.settings().modifier, MainKey::Win);
        let mut draft = panel.settings().clone();
        draft.modifier = MainKey::LAlt;
        assert!(panel.save(&draft).unwrap());
        assert_eq!(profile.open().unwrap().settings(), &draft);
        assert_eq!(
            fs::read_to_string(profile.wm()).unwrap(),
            "# a note\nouter_gap = 19\nmain_key = lalt\nmod = lalt\n"
        );
        assert_eq!(
            fs::read_to_string(nav).unwrap(),
            "# my navbar\nheight = 42\n"
        );
    }

    #[test]
    fn invalid_token_duplicate_and_shadowed_hotkey_do_not_write() {
        assert!(parse_workspace_keys("1 ?? 2").is_err());
        assert!(parse_workspace_keys(" \t ").is_err());
        assert_eq!(parse_workspace_keys("1, f3 2").unwrap(), [0x31, 0x72, 0x32]);
        let profile = TestProfile::new();
        let panel = profile.open().unwrap();
        let mut draft = FirstRunSettings::two_independent_displays();
        draft.keys[1] = draft.keys[0];
        assert!(panel.save(&draft).is_err());
        draft.keys[1] = key_to_vk("Space").unwrap();
        assert!(panel.save(&draft).is_err());
        draft.workspaces = MAX_WORKSPACES + 1;
        assert!(panel.save(&draft).is_err());
        assert!(!profile.wm().exists());
        assert_eq!(fs::read_dir(&profile.0).unwrap().count(), 0);
    }

    #[test]
    fn rejects_config_changed_while_open_without_overwriting_it() {
        let profile = TestProfile::new();
        fs::write(profile.wm(), "# previous\n").unwrap();
        let panel = profile.open().unwrap();
        fs::write(profile.wm(), "# changed elsewhere\n").unwrap();
        assert!(panel
            .save(&FirstRunSettings::two_independent_displays())
            .is_err());
        assert_eq!(
            fs::read_to_string(profile.wm()).unwrap(),
            "# changed elsewhere\n"
        );
        assert_eq!(fs::read_dir(&profile.0).unwrap().count(), 1);
    }

    #[test]
    fn unreadable_existing_config_and_navbar_override_are_not_replaced() {
        let profile = TestProfile::new();
        fs::write(profile.wm(), [0xff]).unwrap();
        assert!(profile.open().is_err());
        assert_eq!(fs::read(profile.wm()).unwrap(), [0xff]);
        fs::write(profile.wm(), "# my profile\n").unwrap();
        fs::write(profile.0.join("navbar.conf"), "workspaces = 10\n").unwrap();
        let panel = profile.open().unwrap();
        assert!(panel
            .save(&FirstRunSettings::two_independent_displays())
            .is_err());
        assert_eq!(fs::read_to_string(profile.wm()).unwrap(), "# my profile\n");
    }
}
