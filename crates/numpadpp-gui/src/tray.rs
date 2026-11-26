use std::sync::OnceLock;

use ksni::blocking::TrayMethods;
use numpadpp_core::APP_ID;

#[derive(Debug, Clone)]
pub enum TrayCommand {
    ShowWindow(Option<String>),
    TogglePassthrough,
    SelectProfile(String),
    Quit,
}

#[derive(Debug, Clone)]
pub struct TrayState {
    pub daemon_connected: bool,
    pub passthrough: bool,
    pub active_profile: String,
    pub profiles: Vec<String>,
}

pub struct NumpadTray {
    state: TrayState,
    tx: async_channel::Sender<TrayCommand>,
}

impl NumpadTray {
    pub fn spawn(
        state: TrayState,
        tx: async_channel::Sender<TrayCommand>,
    ) -> Result<ksni::blocking::Handle<Self>, ksni::Error> {
        let tray = Self { state, tx };
        let in_flatpak = std::path::Path::new("/.flatpak-info").exists();
        tray.disable_dbus_name(in_flatpak).spawn()
    }

    pub fn update_state(&mut self, state: TrayState) {
        self.state = state;
    }

    fn send(&self, cmd: TrayCommand) {
        let _ = self.tx.try_send(cmd);
    }
}

impl ksni::Tray for NumpadTray {
    fn id(&self) -> String {
        APP_ID.to_string()
    }

    fn title(&self) -> String {
        "Numpad++".to_string()
    }

    fn icon_name(&self) -> String {
        APP_ID.to_string()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        static PIXMAP: OnceLock<Vec<ksni::Icon>> = OnceLock::new();
        PIXMAP.get_or_init(build_fallback_icon).clone()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        let description = if !self.state.daemon_connected {
            "Демон перехвата не запущен".to_string()
        } else if self.state.passthrough {
            format!(
                "Режим: Обычные цифры · Профиль: {}",
                self.state.active_profile
            )
        } else {
            format!("Режим: Макросы · Профиль: {}", self.state.active_profile)
        };

        ksni::ToolTip {
            icon_name: APP_ID.to_string(),
            icon_pixmap: Vec::new(),
            title: "Numpad++".to_string(),
            description,
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(TrayCommand::ShowWindow(ksni::current_xdg_activation_token()));
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::*;

        let mut items: Vec<MenuItem<Self>> = vec![
            StandardItem {
                label: "Открыть Numpad++".into(),
                icon_name: "window-restore-symbolic".into(),
                activate: Box::new(|this: &mut Self| {
                    this.send(TrayCommand::ShowWindow(ksni::current_xdg_activation_token()));
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            CheckmarkItem {
                label: "Режим обычных цифр".into(),
                checked: self.state.passthrough,
                enabled: self.state.daemon_connected,
                activate: Box::new(|this: &mut Self| {
                    this.send(TrayCommand::TogglePassthrough);
                }),
                ..Default::default()
            }
            .into(),
        ];

        if !self.state.profiles.is_empty() {
            let selected = self
                .state
                .profiles
                .iter()
                .position(|p| p == &self.state.active_profile)
                .unwrap_or(0);

            let options = self
                .state
                .profiles
                .iter()
                .map(|name| RadioItem {
                    label: name.clone(),
                    ..Default::default()
                })
                .collect();

            items.push(
                SubMenu {
                    label: format!("Профиль: {}", self.state.active_profile),
                    submenu: vec![
                        RadioGroup {
                            selected,
                            select: Box::new(|this: &mut Self, idx| {
                                if let Some(name) = this.state.profiles.get(idx).cloned() {
                                    this.send(TrayCommand::SelectProfile(name));
                                }
                            }),
                            options,
                        }
                        .into(),
                    ],
                    ..Default::default()
                }
                .into(),
            );
        }

        items.push(MenuItem::Separator);
        items.push(
            StandardItem {
                label: "Выход".into(),
                icon_name: "application-exit-symbolic".into(),
                activate: Box::new(|this: &mut Self| {
                    this.send(TrayCommand::Quit);
                }),
                ..Default::default()
            }
            .into(),
        );

        items
    }
}

/// Запасная растр-иконка 32x32 ARGB32 на случай, если тема не нашла `io.github.numpadpp`.
fn build_fallback_icon() -> Vec<ksni::Icon> {
    const SIZE: usize = 32;
    let mut data = vec![0u8; SIZE * SIZE * 4];

    for y in 0..SIZE {
        for x in 0..SIZE {
            let idx = (y * SIZE + x) * 4;
            // Скруглённый квадрат (отступ 2px, радиус 5px)
            let in_box = x >= 2 && x < SIZE - 2 && y >= 2 && y < SIZE - 2;
            if !in_box {
                continue;
            }
            let dx = if x < 7 {
                7 - x
            } else if x >= SIZE - 7 {
                x - (SIZE - 8)
            } else {
                0
            };
            let dy = if y < 7 {
                7 - y
            } else if y >= SIZE - 7 {
                y - (SIZE - 8)
            } else {
                0
            };
            if dx * dx + dy * dy > 25 {
                continue;
            }

            // Сетка 3x3 клавиш нампада внутри
            let is_key_x = (6..=10).contains(&x) || (13..=17).contains(&x) || (20..=24).contains(&x);
            let is_key_y = (6..=10).contains(&y) || (13..=17).contains(&y) || (20..=24).contains(&y);
            let is_tall_enter = (20..=24).contains(&x) && (13..=24).contains(&y);

            let (r, g, b) = if is_tall_enter && !is_key_y {
                (0x99, 0xc1, 0xf1)
            } else if is_key_x && is_key_y {
                (0xff, 0xff, 0xff)
            } else {
                // Градиент #3584e4 -> #1a5fb4
                let t = (x + y) as f32 / (2.0 * SIZE as f32);
                let r = (0x35 as f32 + (0x1a as f32 - 0x35 as f32) * t) as u8;
                let g = (0x84 as f32 + (0x5f as f32 - 0x84 as f32) * t) as u8;
                let b = (0xe4 as f32 + (0xb4 as f32 - 0xe4 as f32) * t) as u8;
                (r, g, b)
            };

            data[idx] = 0xff; // A
            data[idx + 1] = r;
            data[idx + 2] = g;
            data[idx + 3] = b;
        }
    }

    vec![ksni::Icon {
        width: SIZE as i32,
        height: SIZE as i32,
        data,
    }]
}
