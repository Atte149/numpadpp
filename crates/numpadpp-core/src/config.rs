use anyhow::{Context, Result};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::keycode::format_combo;

pub const CONFIG_VERSION: u32 = 1;

fn default_version() -> u32 {
    CONFIG_VERSION
}

fn default_true() -> bool {
    true
}

fn default_hold_ms() -> u64 {
    20
}

fn default_auto_numlock_filter_ms() -> u64 {
    25
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Config {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub device: DeviceBindingConfig,
    #[serde(default)]
    pub safety: SafetyConfig,
    #[serde(default = "default_active_profile")]
    pub active_profile: String,
    #[serde(default = "default_true")]
    pub notify_on_profile_switch: bool,
    #[serde(default = "default_profiles")]
    pub profiles: Vec<Profile>,
}

fn default_active_profile() -> String {
    "Основной".to_string()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeviceBindingConfig {
    /// Префикс физического USB-пути, например `usb-0000:00:14.0-1` (без `/input0`).
    pub phys_prefix: Option<String>,
    pub vendor_id: Option<u16>,
    pub product_id: Option<u16>,
    pub name_hint: Option<String>,
    /// Опциональный захват Consumer Control (KEY_CALC, медиа-кнопки на нампаде).
    #[serde(default)]
    pub grab_consumer_control: bool,
}

impl DeviceBindingConfig {
    pub fn is_bound(&self) -> bool {
        self.phys_prefix
            .as_ref()
            .is_some_and(|p| !p.trim().is_empty())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SafetyConfig {
    /// Снимать захват при любой активности мыши на парном интерфейсе того же `phys_prefix`.
    #[serde(default = "default_true")]
    pub mouse_swap_guard: bool,
    /// Снимать захват и пробрасывать событие при нажатии не-нампадных клавиш (A-Z, Space и т.д.).
    #[serde(default = "default_true")]
    pub non_numpad_key_guard: bool,
    /// Окно (в мс) подавления служебного auto-NumLock от прошивки 2.4G-нампада (0 = выкл).
    #[serde(default = "default_auto_numlock_filter_ms")]
    pub auto_numlock_filter_ms: u64,
}

impl Default for SafetyConfig {
    fn default() -> Self {
        Self {
            mouse_swap_guard: true,
            non_numpad_key_guard: true,
            auto_numlock_filter_ms: default_auto_numlock_filter_ms(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LedMode {
    #[default]
    AutoByIndex,
    On,
    Off,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    #[serde(default)]
    pub led_mode: LedMode,
    #[serde(default)]
    pub bindings: BTreeMap<String, KeyBinding>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KeyBinding {
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub allow_repeat: bool,
    pub action: Action,
}

impl KeyBinding {
    pub fn display_summary(&self) -> String {
        if let Some(label) = &self.label {
            let trimmed = label.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
        self.action.short_summary()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "target", rename_all = "snake_case")]
pub enum ProfileTarget {
    Next,
    Prev,
    Named { name: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MacroStep {
    Combo {
        keys: Vec<String>,
        #[serde(default = "default_hold_ms")]
        hold_ms: u64,
    },
    KeyDown {
        key: String,
    },
    KeyUp {
        key: String,
    },
    Delay {
        ms: u64,
    },
}

impl MacroStep {
    pub fn summary(&self) -> String {
        match self {
            MacroStep::Combo { keys, hold_ms } => {
                format!("Комбинация: {} ({hold_ms} мс)", format_combo(keys))
            }
            MacroStep::KeyDown { key } => {
                format!("Зажать: {}", crate::keycode::human_key_label(key))
            }
            MacroStep::KeyUp { key } => {
                format!("Отпустить: {}", crate::keycode::human_key_label(key))
            }
            MacroStep::Delay { ms } => format!("Пауза: {ms} мс"),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    #[default]
    Disabled,
    Passthrough,
    KeyCombo {
        keys: Vec<String>,
        #[serde(default = "default_hold_ms")]
        hold_ms: u64,
    },
    MacroSequence {
        steps: Vec<MacroStep>,
    },
    LaunchApp {
        desktop_id: String,
        #[serde(default)]
        display_name: Option<String>,
    },
    ShellCommand {
        command: String,
        #[serde(default)]
        workdir: Option<String>,
    },
    SwitchProfile {
        target: ProfileTarget,
    },
    TogglePassthrough,
}

impl Action {
    pub fn short_summary(&self) -> String {
        match self {
            Action::Disabled => "—".to_string(),
            Action::Passthrough => "Обычная".to_string(),
            Action::KeyCombo { keys, .. } => {
                if keys.is_empty() {
                    "Пусто".to_string()
                } else {
                    format_combo(keys)
                }
            }
            Action::MacroSequence { steps } => format!("Макрос ({})", steps.len()),
            Action::LaunchApp {
                desktop_id,
                display_name,
            } => display_name
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| desktop_id.trim_end_matches(".desktop").to_string()),
            Action::ShellCommand { command, .. } => {
                let first = command.split_whitespace().next().unwrap_or("Команда");
                first.to_string()
            }
            Action::SwitchProfile { target } => match target {
                ProfileTarget::Next => "Слой ↻".to_string(),
                ProfileTarget::Prev => "Слой ↺".to_string(),
                ProfileTarget::Named { name } => format!("Слой: {name}"),
            },
            Action::TogglePassthrough => "Цифры ⇄".to_string(),
        }
    }

    pub fn icon_name(&self) -> &'static str {
        match self {
            Action::Disabled => "action-unavailable-symbolic",
            Action::Passthrough => "input-keyboard-symbolic",
            Action::KeyCombo { .. } => "preferences-desktop-keyboard-shortcuts-symbolic",
            Action::MacroSequence { .. } => "media-playlist-consecutive-symbolic",
            Action::LaunchApp { .. } => "application-x-executable-symbolic",
            Action::ShellCommand { .. } => "utilities-terminal-symbolic",
            Action::SwitchProfile { .. } => "view-paged-symbolic",
            Action::TogglePassthrough => "object-flip-horizontal-symbolic",
        }
    }
}

fn default_profiles() -> Vec<Profile> {
    let mut main_bindings = BTreeMap::new();
    main_bindings.insert(
        "KEY_NUMLOCK".to_string(),
        KeyBinding {
            label: Some("Слой".to_string()),
            allow_repeat: false,
            action: Action::SwitchProfile {
                target: ProfileTarget::Next,
            },
        },
    );
    main_bindings.insert(
        "KEY_BACKSPACE".to_string(),
        KeyBinding {
            label: Some("Цифры ⇄".to_string()),
            allow_repeat: false,
            action: Action::TogglePassthrough,
        },
    );

    let mut media_bindings = BTreeMap::new();
    media_bindings.insert(
        "KEY_NUMLOCK".to_string(),
        KeyBinding {
            label: Some("Слой".to_string()),
            allow_repeat: false,
            action: Action::SwitchProfile {
                target: ProfileTarget::Next,
            },
        },
    );
    media_bindings.insert(
        "KEY_BACKSPACE".to_string(),
        KeyBinding {
            label: Some("Цифры ⇄".to_string()),
            allow_repeat: false,
            action: Action::TogglePassthrough,
        },
    );
    media_bindings.insert(
        "KEY_KPPLUS".to_string(),
        KeyBinding {
            label: Some("Громк. +".to_string()),
            allow_repeat: true,
            action: Action::KeyCombo {
                keys: vec!["KEY_VOLUMEUP".to_string()],
                hold_ms: 20,
            },
        },
    );
    media_bindings.insert(
        "KEY_KPMINUS".to_string(),
        KeyBinding {
            label: Some("Громк. −".to_string()),
            allow_repeat: true,
            action: Action::KeyCombo {
                keys: vec!["KEY_VOLUMEDOWN".to_string()],
                hold_ms: 20,
            },
        },
    );
    media_bindings.insert(
        "KEY_KP0".to_string(),
        KeyBinding {
            label: Some("Mute".to_string()),
            allow_repeat: false,
            action: Action::KeyCombo {
                keys: vec!["KEY_MUTE".to_string()],
                hold_ms: 20,
            },
        },
    );
    media_bindings.insert(
        "KEY_KP5".to_string(),
        KeyBinding {
            label: Some("Пауза".to_string()),
            allow_repeat: false,
            action: Action::KeyCombo {
                keys: vec!["KEY_PLAYPAUSE".to_string()],
                hold_ms: 20,
            },
        },
    );
    media_bindings.insert(
        "KEY_KP4".to_string(),
        KeyBinding {
            label: Some("Пред.".to_string()),
            allow_repeat: false,
            action: Action::KeyCombo {
                keys: vec!["KEY_PREVIOUSSONG".to_string()],
                hold_ms: 20,
            },
        },
    );
    media_bindings.insert(
        "KEY_KP6".to_string(),
        KeyBinding {
            label: Some("След.".to_string()),
            allow_repeat: false,
            action: Action::KeyCombo {
                keys: vec!["KEY_NEXTSONG".to_string()],
                hold_ms: 20,
            },
        },
    );

    vec![
        Profile {
            name: "Основной".to_string(),
            led_mode: LedMode::AutoByIndex,
            bindings: main_bindings,
        },
        Profile {
            name: "Медиа".to_string(),
            led_mode: LedMode::AutoByIndex,
            bindings: media_bindings,
        },
    ]
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            device: DeviceBindingConfig::default(),
            safety: SafetyConfig::default(),
            active_profile: default_active_profile(),
            notify_on_profile_switch: true,
            profiles: default_profiles(),
        }
    }
}

impl Config {
    pub fn ensure_valid(&mut self) {
        if self.profiles.is_empty() {
            self.profiles = default_profiles();
        }
        if !self.profiles.iter().any(|p| p.name == self.active_profile) {
            self.active_profile = self.profiles[0].name.clone();
        }
    }

    pub fn load_or_default(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)
            .with_context(|| format!("Не удалось прочитать конфиг {}", path.display()))?;
        let mut cfg: Config = toml::from_str(&raw)
            .with_context(|| format!("Ошибка синтаксиса TOML в {}", path.display()))?;
        cfg.ensure_valid();
        Ok(cfg)
    }

    pub fn save_atomic(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).with_context(|| {
                format!("Не удалось создать каталог конфига {}", parent.display())
            })?;
        }
        let serialized = toml::to_string_pretty(self).context("Ошибка сериализации конфига")?;
        let tmp_path = path.with_extension(format!("toml.tmp.{}", std::process::id()));
        {
            let mut file = fs::File::create(&tmp_path)
                .with_context(|| format!("Не удалось создать {}", tmp_path.display()))?;
            file.write_all(serialized.as_bytes())?;
            file.sync_all()?;
        }
        fs::rename(&tmp_path, path)
            .with_context(|| format!("Не удалось сохранить {}", path.display()))?;
        Ok(())
    }

    pub fn active_profile_index(&self) -> usize {
        self.profiles
            .iter()
            .position(|p| p.name == self.active_profile)
            .unwrap_or(0)
    }

    pub fn active_profile_ref(&self) -> &Profile {
        &self.profiles[self.active_profile_index()]
    }

    pub fn active_profile_mut(&mut self) -> &mut Profile {
        let idx = self.active_profile_index();
        &mut self.profiles[idx]
    }

    pub fn binding_for_key(&self, key_name: &str) -> Option<&KeyBinding> {
        self.active_profile_ref().bindings.get(key_name)
    }

    pub fn switch_profile(&mut self, target: &ProfileTarget) -> Option<String> {
        if self.profiles.is_empty() {
            return None;
        }
        let cur = self.active_profile_index();
        let next_idx = match target {
            ProfileTarget::Next => (cur + 1) % self.profiles.len(),
            ProfileTarget::Prev => (cur + self.profiles.len() - 1) % self.profiles.len(),
            ProfileTarget::Named { name } => self.profiles.iter().position(|p| p.name == *name)?,
        };
        let next_name = self.profiles[next_idx].name.clone();
        self.active_profile = next_name.clone();
        Some(next_name)
    }

    pub fn led_should_be_on(&self, passthrough: bool) -> bool {
        if passthrough {
            return true;
        }
        let idx = self.active_profile_index();
        match self.profiles[idx].led_mode {
            LedMode::On => true,
            LedMode::Off => false,
            LedMode::AutoByIndex => idx % 2 == 1,
        }
    }
}

pub fn default_config_path() -> PathBuf {
    if std::path::Path::new("/.flatpak-info").exists()
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home)
            .join(".config")
            .join("numpadpp")
            .join("config.toml");
    }
    if let Some(proj) = ProjectDirs::from("io.github", "numpadpp", "numpadpp") {
        return proj.config_dir().join("config.toml");
    }
    let home = std::env::var_os("HOME").unwrap_or_else(|| "/tmp".into());
    PathBuf::from(home)
        .join(".config")
        .join("numpadpp")
        .join("config.toml")
}

pub fn default_socket_path() -> PathBuf {
    if let Some(runtime_dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        return PathBuf::from(runtime_dir)
            .join("numpadpp")
            .join("daemon.sock");
    }
    PathBuf::from(format!("/tmp/numpadpp-{}.sock", unsafe { libc_uid() }))
}

unsafe fn libc_uid() -> u32 {
    std::env::var("UID")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn roundtrip_toml_atomic_save_and_load() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let mut cfg = Config::default();
        cfg.device.phys_prefix = Some("usb-0000:00:14.0-1".to_string());
        cfg.device.vendor_id = Some(0x062a);
        cfg.device.product_id = Some(0x4101);
        cfg.active_profile_mut().bindings.insert(
            "KEY_KP7".to_string(),
            KeyBinding {
                label: Some("Терминал".to_string()),
                allow_repeat: false,
                action: Action::MacroSequence {
                    steps: vec![
                        MacroStep::Combo {
                            keys: vec!["KEY_LEFTCTRL".into(), "KEY_LEFTALT".into(), "KEY_T".into()],
                            hold_ms: 25,
                        },
                        MacroStep::Delay { ms: 100 },
                    ],
                },
            },
        );

        cfg.save_atomic(&path).unwrap();
        let loaded = Config::load_or_default(&path).unwrap();
        assert_eq!(cfg, loaded);
    }

    #[test]
    fn switch_profile_cycles_and_named() {
        let mut cfg = Config::default();
        assert_eq!(cfg.active_profile, "Основной");
        assert_eq!(
            cfg.switch_profile(&ProfileTarget::Next).as_deref(),
            Some("Медиа")
        );
        assert_eq!(
            cfg.switch_profile(&ProfileTarget::Next).as_deref(),
            Some("Основной")
        );
        assert_eq!(
            cfg.switch_profile(&ProfileTarget::Prev).as_deref(),
            Some("Медиа")
        );
        assert_eq!(
            cfg.switch_profile(&ProfileTarget::Named {
                name: "Основной".into()
            })
            .as_deref(),
            Some("Основной")
        );
        assert_eq!(
            cfg.switch_profile(&ProfileTarget::Named {
                name: "Несуществующий".into()
            }),
            None
        );
    }
}
