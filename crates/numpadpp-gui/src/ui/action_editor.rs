use adw::prelude::*;
use gtk4 as gtk;
use gtk4::{gdk, glib};
use libadwaita as adw;
use numpadpp_core::config::{Action, KeyBinding, MacroStep, ProfileTarget};
use numpadpp_core::desktop::DesktopApp;
use numpadpp_core::keycode::{KEY_CATALOG, human_key_label};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use crate::ui::app_chooser::present_app_chooser;
use crate::ui::macro_editor::MacroEditorWidget;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ActionKind {
    Disabled,
    LaunchApp,
    KeyCombo,
    MacroSequence,
    ShellCommand,
    NumpadControl,
}

const NUMPAD_CONTROL_MODES: &[&str] = &[
    "Переключить профиль / слой",
    "Режим обычного нампада (вкл/выкл)",
    "Обычная клавиша (проброс цифры)",
];

const MEDIA_PRESETS: &[(&str, &str)] = &[
    ("Пауза", "KEY_PLAYPAUSE"),
    ("Громк. +", "KEY_VOLUMEUP"),
    ("Громк. −", "KEY_VOLUMEDOWN"),
    ("Без звука", "KEY_MUTE"),
    ("Микрофон", "KEY_MICMUTE"),
    ("Пред.", "KEY_PREVIOUSSONG"),
    ("След.", "KEY_NEXTSONG"),
];

pub struct ActionEditorWidget {
    pub root: gtk::Box,
    // 6 карточек типов действий
    kind_buttons: Vec<(ActionKind, gtk::ToggleButton)>,
    current_kind: Cell<ActionKind>,
    params_stack: gtk::Stack,
    common_group: adw::PreferencesGroup,
    label_row: adw::EntryRow,
    repeat_row: adw::SwitchRow,
    // KeyCombo
    combo_chips_box: gtk::Box,
    t_ctrl: gtk::ToggleButton,
    t_shift: gtk::ToggleButton,
    t_alt: gtk::ToggleButton,
    t_super: gtk::ToggleButton,
    combo_key_row: adw::ComboRow,
    combo_hold_row: adw::SpinRow,
    // MacroSequence
    macro_editor: Rc<MacroEditorWidget>,
    // LaunchApp
    app_row: adw::ActionRow,
    app_icon: gtk::Image,
    current_desktop_id: RefCell<String>,
    current_app_name: RefCell<Option<String>>,
    apps_list: Rc<Vec<DesktopApp>>,
    apps_by_id: Rc<HashMap<String, DesktopApp>>,
    // ShellCommand
    shell_cmd_row: adw::EntryRow,
    shell_workdir_row: adw::EntryRow,
    // NumpadControl (SwitchProfile / TogglePassthrough / Passthrough)
    numpad_mode_row: adw::ComboRow,
    profile_target_row: adw::ComboRow,
    profile_names: RefCell<Vec<String>>,
    // State
    current_key: RefCell<String>,
    suppress: Cell<bool>,
    on_save: RefCell<Option<Rc<dyn Fn(String, Option<KeyBinding>)>>>,
}

impl ActionEditorWidget {
    pub fn new(
        apps_list: Rc<Vec<DesktopApp>>,
        apps_by_id: Rc<HashMap<String, DesktopApp>>,
    ) -> Rc<Self> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_hexpand(true);
        root.set_vexpand(true);

        let clamp = adw::Clamp::builder()
            .maximum_size(620)
            .margin_top(16)
            .margin_bottom(24)
            .margin_start(18)
            .margin_end(18)
            .build();

        let body = gtk::Box::new(gtk::Orientation::Vertical, 18);

        // Визуальная сетка 3×2 выбора типа действия
        let kind_section = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let kind_heading = gtk::Label::builder()
            .label("Действие при нажатии")
            .halign(gtk::Align::Start)
            .css_classes(["heading"])
            .build();
        kind_section.append(&kind_heading);

        let kind_grid = gtk::Grid::builder()
            .row_spacing(8)
            .column_spacing(8)
            .column_homogeneous(true)
            .build();

        let kind_specs = [
            (
                ActionKind::Disabled,
                "action-unavailable-symbolic",
                "Не назначено",
                0,
                0,
            ),
            (
                ActionKind::LaunchApp,
                "application-x-executable-symbolic",
                "Приложение",
                1,
                0,
            ),
            (
                ActionKind::KeyCombo,
                "preferences-desktop-keyboard-shortcuts-symbolic",
                "Хоткей",
                2,
                0,
            ),
            (
                ActionKind::MacroSequence,
                "media-playlist-consecutive-symbolic",
                "Макрос",
                0,
                1,
            ),
            (
                ActionKind::ShellCommand,
                "utilities-terminal-symbolic",
                "Команда",
                1,
                1,
            ),
            (
                ActionKind::NumpadControl,
                "view-paged-symbolic",
                "Слой / Цифры",
                2,
                1,
            ),
        ];

        let mut kind_buttons = Vec::new();
        for (kind, icon_name, label_text, col, row) in kind_specs {
            let tile_box = gtk::Box::new(gtk::Orientation::Vertical, 5);
            tile_box.set_valign(gtk::Align::Center);
            tile_box.set_halign(gtk::Align::Center);

            let ic = gtk::Image::builder()
                .icon_name(icon_name)
                .pixel_size(20)
                .build();
            let lbl = gtk::Label::builder()
                .label(label_text)
                .css_classes(["action-kind-label"])
                .build();
            tile_box.append(&ic);
            tile_box.append(&lbl);

            let btn = gtk::ToggleButton::new();
            btn.add_css_class("action-kind-tile");
            btn.set_child(Some(&tile_box));
            kind_grid.attach(&btn, col, row, 1, 1);
            kind_buttons.push((kind, btn));
        }
        kind_section.append(&kind_grid);
        body.append(&kind_section);

        // Стек параметров выбранного действия
        let params_stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(120)
            .vhomogeneous(false)
            .build();

        // 0: Disabled — мягкая подсказка
        let disabled_card = adw::StatusPage::builder()
            .icon_name("input-keyboard-symbolic")
            .title("Клавиша свободна")
            .description("Выберите выше, что должна делать эта кнопка: запустить приложение, отправить сочетание клавиш, выполнить макрос или команду.")
            .vexpand(false)
            .build();
        disabled_card.add_css_class("compact");
        params_stack.add_named(&disabled_card, Some("disabled"));

        // 1: LaunchApp
        let app_group = adw::PreferencesGroup::builder()
            .title("Приложение")
            .description("Поддерживаются системные, пользовательские и Flatpak-приложения")
            .build();
        let app_row = adw::ActionRow::builder()
            .title("Приложение не выбрано")
            .subtitle("Нажмите, чтобы открыть каталог")
            .activatable(true)
            .build();
        let app_icon = gtk::Image::builder()
            .icon_name("application-x-executable-symbolic")
            .pixel_size(34)
            .build();
        app_row.add_prefix(&app_icon);
        let pick_app_btn = gtk::Button::builder()
            .label("Выбрать…")
            .css_classes(["suggested-action"])
            .valign(gtk::Align::Center)
            .build();
        app_row.add_suffix(&pick_app_btn);
        app_group.add(&app_row);
        params_stack.add_named(&app_group, Some("launch_app"));

        // 2: KeyCombo
        let combo_container = gtk::Box::new(gtk::Orientation::Vertical, 14);

        let combo_hero_group = adw::PreferencesGroup::builder()
            .title("Сочетание клавиш")
            .build();
        let preview_row = adw::ActionRow::builder()
            .title("Комбинация")
            .subtitle("Отправляется через виртуальную клавиатуру uinput")
            .build();
        let combo_chips_box = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        combo_chips_box.set_valign(gtk::Align::Center);
        let capture_shortcut_btn = gtk::Button::builder()
            .label("Записать…")
            .css_classes(["suggested-action"])
            .valign(gtk::Align::Center)
            .tooltip_text("Нажмите желаемое сочетание прямо на клавиатуре")
            .build();
        let preview_right = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        preview_right.set_valign(gtk::Align::Center);
        preview_right.append(&combo_chips_box);
        preview_right.append(&capture_shortcut_btn);
        preview_row.add_suffix(&preview_right);
        combo_hero_group.add(&preview_row);

        // Быстрые медиа-пресеты
        let presets_row = adw::ActionRow::builder()
            .title("Быстрые медиа-клавиши")
            .build();
        let presets_flow = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .column_spacing(4)
            .row_spacing(4)
            .max_children_per_line(4)
            .valign(gtk::Align::Center)
            .build();
        let mut preset_buttons: Vec<(gtk::Button, &'static str)> = Vec::new();
        for &(label, key_name) in MEDIA_PRESETS {
            let b = gtk::Button::builder()
                .label(label)
                .css_classes(["quick-preset-chip"])
                .build();
            presets_flow.append(&b);
            preset_buttons.push((b, key_name));
        }
        presets_row.add_suffix(&presets_flow);
        combo_hero_group.add(&presets_row);

        // Ручной выбор модификаторов и клавиши
        let manual_expander = adw::ExpanderRow::builder()
            .title("Настроить вручную")
            .subtitle("Модификаторы, полный список клавиш и задержка удержания")
            .build();

        let mods_row = adw::ActionRow::builder().title("Модификаторы").build();
        let mods_box = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        mods_box.set_valign(gtk::Align::Center);
        let t_ctrl = gtk::ToggleButton::with_label("Ctrl");
        let t_shift = gtk::ToggleButton::with_label("Shift");
        let t_alt = gtk::ToggleButton::with_label("Alt");
        let t_super = gtk::ToggleButton::with_label("Super");
        mods_box.append(&t_ctrl);
        mods_box.append(&t_shift);
        mods_box.append(&t_alt);
        mods_box.append(&t_super);
        mods_row.add_suffix(&mods_box);
        manual_expander.add_row(&mods_row);

        let mut catalog_labels = vec!["— Без основной клавиши —".to_string()];
        catalog_labels.extend(
            KEY_CATALOG
                .iter()
                .map(|k| format!("{} — {}", k.display, k.category)),
        );
        let catalog_refs: Vec<&str> = catalog_labels.iter().map(String::as_str).collect();
        let key_model = gtk::StringList::new(&catalog_refs);
        let combo_key_row = adw::ComboRow::builder()
            .title("Клавиша")
            .model(&key_model)
            .enable_search(true)
            .build();
        manual_expander.add_row(&combo_key_row);

        let hold_adj = gtk::Adjustment::new(20.0, 5.0, 2000.0, 5.0, 20.0, 0.0);
        let combo_hold_row = adw::SpinRow::builder()
            .title("Удержание (мс)")
            .subtitle("20 мс оптимально для GNOME Wayland")
            .adjustment(&hold_adj)
            .build();
        manual_expander.add_row(&combo_hold_row);

        combo_hero_group.add(&manual_expander);
        combo_container.append(&combo_hero_group);
        params_stack.add_named(&combo_container, Some("key_combo"));

        // 3: MacroSequence
        let macro_group = adw::PreferencesGroup::builder()
            .title("Последовательность шагов")
            .description("Выполняется по порядку через виртуальную клавиатуру")
            .build();
        let macro_editor = MacroEditorWidget::new();
        macro_group.add(&macro_editor.root);
        params_stack.add_named(&macro_group, Some("macro"));

        // 4: ShellCommand
        let shell_group = adw::PreferencesGroup::builder()
            .title("Команда терминала")
            .description("Запускается асинхронно через /bin/sh -c в текущей сессии")
            .build();
        let shell_cmd_row = adw::EntryRow::builder().title("Команда").build();
        let shell_workdir_row = adw::EntryRow::builder()
            .title("Рабочая папка (необязательно)")
            .build();
        shell_group.add(&shell_cmd_row);
        shell_group.add(&shell_workdir_row);
        params_stack.add_named(&shell_group, Some("shell"));

        // 5: NumpadControl
        let ctrl_group = adw::PreferencesGroup::builder()
            .title("Управление нампадом и слоями")
            .build();
        let mode_model = gtk::StringList::new(NUMPAD_CONTROL_MODES);
        let numpad_mode_row = adw::ComboRow::builder()
            .title("Режим работы кнопки")
            .model(&mode_model)
            .build();
        let profile_target_row = adw::ComboRow::builder()
            .title("Целевой профиль")
            .build();
        ctrl_group.add(&numpad_mode_row);
        ctrl_group.add(&profile_target_row);
        params_stack.add_named(&ctrl_group, Some("numpad_control"));

        body.append(&params_stack);

        // Общие настройки оформления и поведения (скрыты, когда клавиша не назначена)
        let common_group = adw::PreferencesGroup::builder()
            .title("Отображение и поведение")
            .build();
        let label_row = adw::EntryRow::builder()
            .title("Подпись на плитке (необязательно)")
            .build();
        let repeat_row = adw::SwitchRow::builder()
            .title("Повторять при удержании")
            .subtitle("Удобно для громкости, прокрутки или стрелок")
            .build();
        common_group.add(&label_row);
        common_group.add(&repeat_row);
        body.append(&common_group);

        clamp.set_child(Some(&body));

        let scrolled = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&clamp)
            .build();
        root.append(&scrolled);

        let editor = Rc::new(Self {
            root,
            kind_buttons: kind_buttons.clone(),
            current_kind: Cell::new(ActionKind::Disabled),
            params_stack,
            common_group,
            label_row: label_row.clone(),
            repeat_row: repeat_row.clone(),
            combo_chips_box,
            t_ctrl: t_ctrl.clone(),
            t_shift: t_shift.clone(),
            t_alt: t_alt.clone(),
            t_super: t_super.clone(),
            combo_key_row: combo_key_row.clone(),
            combo_hold_row: combo_hold_row.clone(),
            macro_editor: Rc::clone(&macro_editor),
            app_row: app_row.clone(),
            app_icon,
            current_desktop_id: RefCell::new(String::new()),
            current_app_name: RefCell::new(None),
            apps_list,
            apps_by_id,
            shell_cmd_row: shell_cmd_row.clone(),
            shell_workdir_row: shell_workdir_row.clone(),
            numpad_mode_row: numpad_mode_row.clone(),
            profile_target_row: profile_target_row.clone(),
            profile_names: RefCell::new(Vec::new()),
            current_key: RefCell::new("KEY_KP7".to_string()),
            suppress: Cell::new(false),
            on_save: RefCell::new(None),
        });

        // Подключаем 6 карточек типов действий
        for (kind, btn) in &kind_buttons {
            let ed = Rc::clone(&editor);
            let target_kind = *kind;
            btn.connect_toggled(move |b| {
                if ed.suppress.get() {
                    return;
                }
                if !b.is_active() {
                    if ed.current_kind.get() == target_kind {
                        ed.suppress.set(true);
                        b.set_active(true);
                        ed.suppress.set(false);
                    }
                    return;
                }
                ed.select_kind(target_kind);
                ed.commit_current();
            });
        }

        // Быстрые медиа-пресеты
        for (btn, key_name) in preset_buttons {
            let ed = Rc::clone(&editor);
            btn.connect_clicked(move |_| {
                ed.suppress.set(true);
                ed.apply_combo_keys(&[key_name.to_string()]);
                if matches!(key_name, "KEY_VOLUMEUP" | "KEY_VOLUMEDOWN") {
                    ed.repeat_row.set_active(true);
                }
                ed.suppress.set(false);
                ed.commit_current();
            });
        }

        // Общие поля
        {
            let ed = Rc::clone(&editor);
            label_row.connect_changed(move |_| {
                if !ed.suppress.get() {
                    ed.commit_current();
                }
            });
        }
        {
            let ed = Rc::clone(&editor);
            repeat_row.connect_active_notify(move |_| {
                if !ed.suppress.get() {
                    ed.commit_current();
                }
            });
        }
        for toggle in [&t_ctrl, &t_shift, &t_alt, &t_super] {
            let ed = Rc::clone(&editor);
            toggle.connect_toggled(move |_| {
                if !ed.suppress.get() {
                    ed.refresh_combo_chips();
                    ed.commit_current();
                }
            });
        }
        {
            let ed = Rc::clone(&editor);
            combo_key_row.connect_selected_notify(move |_| {
                if !ed.suppress.get() {
                    ed.refresh_combo_chips();
                    ed.commit_current();
                }
            });
        }
        {
            let ed = Rc::clone(&editor);
            combo_hold_row.connect_value_notify(move |_| {
                if !ed.suppress.get() {
                    ed.commit_current();
                }
            });
        }
        {
            let ed = Rc::clone(&editor);
            macro_editor.connect_changed(move |_| {
                if !ed.suppress.get() {
                    ed.commit_current();
                }
            });
        }
        {
            let ed = Rc::clone(&editor);
            shell_cmd_row.connect_changed(move |_| {
                if !ed.suppress.get() {
                    ed.commit_current();
                }
            });
        }
        {
            let ed = Rc::clone(&editor);
            shell_workdir_row.connect_changed(move |_| {
                if !ed.suppress.get() {
                    ed.commit_current();
                }
            });
        }
        {
            let ed = Rc::clone(&editor);
            numpad_mode_row.connect_selected_notify(move |_| {
                if !ed.suppress.get() {
                    ed.update_numpad_control_visibility();
                    ed.commit_current();
                }
            });
        }
        {
            let ed = Rc::clone(&editor);
            profile_target_row.connect_selected_notify(move |_| {
                if !ed.suppress.get() {
                    ed.commit_current();
                }
            });
        }

        // Открытие каталога приложений (по кнопке или клику на строку)
        let open_app_picker = {
            let ed = Rc::clone(&editor);
            Rc::new(move |anchor: &gtk::Widget| {
                let ed_pick = Rc::clone(&ed);
                present_app_chooser(anchor, Rc::clone(&ed.apps_list), move |app| {
                    ed_pick.set_selected_app(app.desktop_id, Some(app.name));
                    ed_pick.commit_current();
                });
            })
        };
        {
            let open = Rc::clone(&open_app_picker);
            pick_app_btn.connect_clicked(move |btn| open(btn.upcast_ref()));
        }
        {
            let open = Rc::clone(&open_app_picker);
            app_row.connect_activated(move |row| open(row.upcast_ref()));
        }

        // Запись хоткея с клавиатуры
        {
            let ed = Rc::clone(&editor);
            capture_shortcut_btn.connect_clicked(move |btn| {
                let ed_cap = Rc::clone(&ed);
                present_shortcut_capture_dialog(btn, move |keys| {
                    ed_cap.suppress.set(true);
                    ed_cap.apply_combo_keys(&keys);
                    ed_cap.suppress.set(false);
                    ed_cap.commit_current();
                });
            });
        }

        editor
    }

    pub fn connect_binding_changed<F: Fn(String, Option<KeyBinding>) + 'static>(&self, cb: F) {
        *self.on_save.borrow_mut() = Some(Rc::new(cb));
    }

    pub fn clear_current(&self) {
        let key = self.current_key.borrow().clone();
        self.load_binding(&key, None);
        let cb = self.on_save.borrow().clone();
        if let Some(cb) = cb {
            cb(key, None);
        }
    }

    pub fn current_action(&self) -> Action {
        self.build_binding_from_ui().action
    }

    pub fn update_profiles_list(&self, names: &[String]) {
        *self.profile_names.borrow_mut() = names.to_vec();
        let mut items = vec![
            "Следующий профиль (по кругу)".to_string(),
            "Предыдущий профиль".to_string(),
        ];
        items.extend(names.iter().cloned());
        let refs: Vec<&str> = items.iter().map(String::as_str).collect();
        let model = gtk::StringList::new(&refs);
        let prev = self.suppress.get();
        self.suppress.set(true);
        self.profile_target_row.set_model(Some(&model));
        self.suppress.set(prev);
    }

    pub fn load_binding(&self, key_name: &str, binding: Option<&KeyBinding>) {
        self.suppress.set(true);
        *self.current_key.borrow_mut() = key_name.to_string();

        let effective = binding.cloned().unwrap_or(KeyBinding {
            label: None,
            allow_repeat: false,
            action: Action::Disabled,
        });

        self.label_row
            .set_text(effective.label.as_deref().unwrap_or(""));
        self.repeat_row.set_active(effective.allow_repeat);

        // Сбрасываем поля
        self.t_ctrl.set_active(false);
        self.t_shift.set_active(false);
        self.t_alt.set_active(false);
        self.t_super.set_active(false);
        self.combo_key_row.set_selected(0);
        self.combo_hold_row.set_value(20.0);
        self.shell_cmd_row.set_text("");
        self.shell_workdir_row.set_text("");
        self.macro_editor.set_steps(Vec::new());
        self.set_selected_app(String::new(), None);
        self.numpad_mode_row.set_selected(0);
        self.profile_target_row.set_selected(0);

        let kind = match &effective.action {
            Action::Disabled => ActionKind::Disabled,
            Action::LaunchApp {
                desktop_id,
                display_name,
            } => {
                self.set_selected_app(desktop_id.clone(), display_name.clone());
                ActionKind::LaunchApp
            }
            Action::KeyCombo { keys, hold_ms } => {
                self.apply_combo_keys(keys);
                self.combo_hold_row.set_value(*hold_ms as f64);
                ActionKind::KeyCombo
            }
            Action::MacroSequence { steps } => {
                self.macro_editor.set_steps(steps.clone());
                ActionKind::MacroSequence
            }
            Action::ShellCommand { command, workdir } => {
                self.shell_cmd_row.set_text(command);
                self.shell_workdir_row
                    .set_text(workdir.as_deref().unwrap_or(""));
                ActionKind::ShellCommand
            }
            Action::SwitchProfile { target } => {
                self.numpad_mode_row.set_selected(0);
                let sel = match target {
                    ProfileTarget::Next => 0,
                    ProfileTarget::Prev => 1,
                    ProfileTarget::Named { name } => self
                        .profile_names
                        .borrow()
                        .iter()
                        .position(|p| p == name)
                        .map(|i| (i + 2) as u32)
                        .unwrap_or(0),
                };
                self.profile_target_row.set_selected(sel);
                ActionKind::NumpadControl
            }
            Action::TogglePassthrough => {
                self.numpad_mode_row.set_selected(1);
                ActionKind::NumpadControl
            }
            Action::Passthrough => {
                self.numpad_mode_row.set_selected(2);
                ActionKind::NumpadControl
            }
        };

        self.select_kind(kind);
        self.refresh_combo_chips();
        self.suppress.set(false);
    }

    fn select_kind(&self, kind: ActionKind) {
        self.current_kind.set(kind);
        let prev = self.suppress.get();
        self.suppress.set(true);
        for (k, btn) in &self.kind_buttons {
            btn.set_active(*k == kind);
        }
        self.suppress.set(prev);

        let page = match kind {
            ActionKind::Disabled => "disabled",
            ActionKind::LaunchApp => "launch_app",
            ActionKind::KeyCombo => "key_combo",
            ActionKind::MacroSequence => "macro",
            ActionKind::ShellCommand => "shell",
            ActionKind::NumpadControl => "numpad_control",
        };
        self.params_stack.set_visible_child_name(page);
        self.common_group
            .set_visible(kind != ActionKind::Disabled);
        self.repeat_row.set_visible(matches!(
            kind,
            ActionKind::KeyCombo | ActionKind::MacroSequence | ActionKind::ShellCommand
        ));
        self.update_numpad_control_visibility();
    }

    fn update_numpad_control_visibility(&self) {
        self.profile_target_row
            .set_visible(self.numpad_mode_row.selected() == 0);
    }

    fn apply_combo_keys(&self, keys: &[String]) {
        self.t_ctrl.set_active(
            keys.iter()
                .any(|k| k == "KEY_LEFTCTRL" || k == "KEY_RIGHTCTRL"),
        );
        self.t_shift.set_active(
            keys.iter()
                .any(|k| k == "KEY_LEFTSHIFT" || k == "KEY_RIGHTSHIFT"),
        );
        self.t_alt.set_active(
            keys.iter()
                .any(|k| k == "KEY_LEFTALT" || k == "KEY_RIGHTALT"),
        );
        self.t_super.set_active(
            keys.iter()
                .any(|k| k == "KEY_LEFTMETA" || k == "KEY_RIGHTMETA"),
        );

        let main_key = keys
            .iter()
            .find(|k| {
                !matches!(
                    k.as_str(),
                    "KEY_LEFTCTRL"
                        | "KEY_RIGHTCTRL"
                        | "KEY_LEFTSHIFT"
                        | "KEY_RIGHTSHIFT"
                        | "KEY_LEFTALT"
                        | "KEY_RIGHTALT"
                        | "KEY_LEFTMETA"
                        | "KEY_RIGHTMETA"
                )
            })
            .or_else(|| if keys.len() == 1 { keys.first() } else { None });

        if let Some(mk) = main_key
            && let Some(pos) = KEY_CATALOG.iter().position(|e| e.name == mk)
        {
            self.combo_key_row.set_selected((pos + 1) as u32);
        } else {
            self.combo_key_row.set_selected(0);
        }
        self.refresh_combo_chips();
    }

    fn collect_combo_keys(&self) -> Vec<String> {
        let mut keys = Vec::new();
        if self.t_ctrl.is_active() {
            keys.push("KEY_LEFTCTRL".to_string());
        }
        if self.t_shift.is_active() {
            keys.push("KEY_LEFTSHIFT".to_string());
        }
        if self.t_alt.is_active() {
            keys.push("KEY_LEFTALT".to_string());
        }
        if self.t_super.is_active() {
            keys.push("KEY_LEFTMETA".to_string());
        }
        let sel = self.combo_key_row.selected() as usize;
        if sel > 0
            && let Some(entry) = KEY_CATALOG.get(sel - 1)
            && !keys.iter().any(|k| k == entry.name)
        {
            keys.push(entry.name.to_string());
        }
        keys
    }

    fn refresh_combo_chips(&self) {
        while let Some(child) = self.combo_chips_box.first_child() {
            self.combo_chips_box.remove(&child);
        }
        let keys = self.collect_combo_keys();
        if keys.is_empty() {
            let empty = gtk::Label::builder()
                .label("Не задано")
                .css_classes(["dim-label"])
                .build();
            self.combo_chips_box.append(&empty);
            return;
        }
        for (i, k) in keys.iter().enumerate() {
            if i > 0 {
                let plus = gtk::Label::builder()
                    .label("+")
                    .css_classes(["kbd-plus"])
                    .build();
                self.combo_chips_box.append(&plus);
            }
            let chip = gtk::Label::builder()
                .label(human_key_label(k))
                .css_classes(["kbd-chip"])
                .build();
            self.combo_chips_box.append(&chip);
        }
    }

    fn set_selected_app(&self, desktop_id: String, display_name: Option<String>) {
        *self.current_desktop_id.borrow_mut() = desktop_id.clone();
        *self.current_app_name.borrow_mut() = display_name.clone();

        if desktop_id.is_empty() {
            self.app_row.set_title("Приложение не выбрано");
            self.app_row.set_subtitle("Нажмите, чтобы открыть каталог");
            self.app_icon
                .set_icon_name(Some("application-x-executable-symbolic"));
        } else {
            let app_entry = self.apps_by_id.get(&desktop_id);
            let title = display_name
                .or_else(|| app_entry.map(|a| a.name.clone()))
                .unwrap_or_else(|| desktop_id.trim_end_matches(".desktop").to_string());
            let sub = app_entry
                .map(|a| format!("{} · {}", a.source.label(), a.desktop_id))
                .unwrap_or_else(|| desktop_id.clone());

            self.app_row.set_title(&glib::markup_escape_text(&title));
            self.app_row.set_subtitle(&glib::markup_escape_text(&sub));

            let icon_name = app_entry
                .and_then(|a| a.icon.as_deref())
                .filter(|s| !s.is_empty())
                .unwrap_or("application-x-executable-symbolic");
            if icon_name.starts_with('/') {
                self.app_icon.set_from_file(Some(icon_name));
            } else {
                self.app_icon.set_icon_name(Some(icon_name));
            }
        }
    }

    fn build_binding_from_ui(&self) -> KeyBinding {
        let label_text = self.label_row.text().trim().to_string();
        let label = if label_text.is_empty() {
            None
        } else {
            Some(label_text)
        };
        let allow_repeat = self.repeat_row.is_active();

        let action = match self.current_kind.get() {
            ActionKind::Disabled => Action::Disabled,
            ActionKind::LaunchApp => Action::LaunchApp {
                desktop_id: self.current_desktop_id.borrow().clone(),
                display_name: self.current_app_name.borrow().clone(),
            },
            ActionKind::KeyCombo => Action::KeyCombo {
                keys: self.collect_combo_keys(),
                hold_ms: self.combo_hold_row.value().round() as u64,
            },
            ActionKind::MacroSequence => Action::MacroSequence {
                steps: self.current_macro_steps(),
            },
            ActionKind::ShellCommand => {
                let wd = self.shell_workdir_row.text().trim().to_string();
                Action::ShellCommand {
                    command: self.shell_cmd_row.text().to_string(),
                    workdir: if wd.is_empty() { None } else { Some(wd) },
                }
            }
            ActionKind::NumpadControl => match self.numpad_mode_row.selected() {
                1 => Action::TogglePassthrough,
                2 => Action::Passthrough,
                _ => {
                    let sel = self.profile_target_row.selected() as usize;
                    let target = match sel {
                        0 => ProfileTarget::Next,
                        1 => ProfileTarget::Prev,
                        n => self
                            .profile_names
                            .borrow()
                            .get(n.saturating_sub(2))
                            .cloned()
                            .map(|name| ProfileTarget::Named { name })
                            .unwrap_or(ProfileTarget::Next),
                    };
                    Action::SwitchProfile { target }
                }
            },
        };

        KeyBinding {
            label,
            allow_repeat,
            action,
        }
    }

    fn current_macro_steps(&self) -> Vec<MacroStep> {
        self.macro_editor.steps_snapshot()
    }

    fn commit_current(&self) {
        let key = self.current_key.borrow().clone();
        let binding = self.build_binding_from_ui();
        let out = if matches!(binding.action, Action::Disabled) {
            None
        } else {
            Some(binding)
        };
        let cb = self.on_save.borrow().clone();
        if let Some(cb) = cb {
            cb(key, out);
        }
    }
}

fn present_shortcut_capture_dialog<F: Fn(Vec<String>) + 'static>(
    parent: &impl IsA<gtk::Widget>,
    on_capture: F,
) {
    let dialog = adw::Dialog::builder()
        .title("Запись сочетания")
        .content_width(380)
        .content_height(230)
        .build();

    let status = adw::StatusPage::builder()
        .icon_name("preferences-desktop-keyboard-shortcuts-symbolic")
        .title("Нажмите комбинацию")
        .description("Например: Ctrl+Shift+T, Alt+F4 или Super+Tab.\nEsc — отмена.")
        .build();

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&status));
    dialog.set_child(Some(&toolbar));

    let controller = gtk::EventControllerKey::new();
    let dlg = dialog.clone();
    controller.connect_key_pressed(move |_, keyval, _keycode, state| {
        if keyval == gdk::Key::Escape && state.is_empty() {
            dlg.close();
            return glib::Propagation::Stop;
        }
        if matches!(
            keyval,
            gdk::Key::Control_L
                | gdk::Key::Control_R
                | gdk::Key::Shift_L
                | gdk::Key::Shift_R
                | gdk::Key::Alt_L
                | gdk::Key::Alt_R
                | gdk::Key::Super_L
                | gdk::Key::Super_R
                | gdk::Key::Meta_L
                | gdk::Key::Meta_R
                | gdk::Key::ISO_Level3_Shift
        ) {
            return glib::Propagation::Stop;
        }

        let Some(main_name) = gdk_key_to_linux_name(keyval) else {
            return glib::Propagation::Stop;
        };

        let mut keys = Vec::new();
        if state.contains(gdk::ModifierType::CONTROL_MASK) {
            keys.push("KEY_LEFTCTRL".to_string());
        }
        if state.contains(gdk::ModifierType::SHIFT_MASK) {
            keys.push("KEY_LEFTSHIFT".to_string());
        }
        if state.contains(gdk::ModifierType::ALT_MASK) {
            keys.push("KEY_LEFTALT".to_string());
        }
        if state.contains(gdk::ModifierType::SUPER_MASK)
            || state.contains(gdk::ModifierType::META_MASK)
        {
            keys.push("KEY_LEFTMETA".to_string());
        }
        keys.push(main_name.to_string());
        on_capture(keys);
        dlg.close();
        glib::Propagation::Stop
    });

    dialog.add_controller(controller);
    dialog.present(Some(parent));
}

fn gdk_key_to_linux_name(key: gdk::Key) -> Option<&'static str> {
    match key {
        gdk::Key::a | gdk::Key::A | gdk::Key::Cyrillic_ef | gdk::Key::Cyrillic_EF => Some("KEY_A"),
        gdk::Key::b | gdk::Key::B | gdk::Key::Cyrillic_i | gdk::Key::Cyrillic_I => Some("KEY_B"),
        gdk::Key::c | gdk::Key::C | gdk::Key::Cyrillic_es | gdk::Key::Cyrillic_ES => Some("KEY_C"),
        gdk::Key::d | gdk::Key::D | gdk::Key::Cyrillic_ve | gdk::Key::Cyrillic_VE => Some("KEY_D"),
        gdk::Key::e | gdk::Key::E | gdk::Key::Cyrillic_u | gdk::Key::Cyrillic_U => Some("KEY_E"),
        gdk::Key::f | gdk::Key::F | gdk::Key::Cyrillic_a | gdk::Key::Cyrillic_A => Some("KEY_F"),
        gdk::Key::g | gdk::Key::G | gdk::Key::Cyrillic_pe | gdk::Key::Cyrillic_PE => Some("KEY_G"),
        gdk::Key::h | gdk::Key::H | gdk::Key::Cyrillic_er | gdk::Key::Cyrillic_ER => Some("KEY_H"),
        gdk::Key::i | gdk::Key::I | gdk::Key::Cyrillic_sha | gdk::Key::Cyrillic_SHA => Some("KEY_I"),
        gdk::Key::j | gdk::Key::J | gdk::Key::Cyrillic_o | gdk::Key::Cyrillic_O => Some("KEY_J"),
        gdk::Key::k | gdk::Key::K | gdk::Key::Cyrillic_el | gdk::Key::Cyrillic_EL => Some("KEY_K"),
        gdk::Key::l | gdk::Key::L | gdk::Key::Cyrillic_de | gdk::Key::Cyrillic_DE => Some("KEY_L"),
        gdk::Key::m | gdk::Key::M | gdk::Key::Cyrillic_softsign | gdk::Key::Cyrillic_SOFTSIGN => Some("KEY_M"),
        gdk::Key::n | gdk::Key::N | gdk::Key::Cyrillic_te | gdk::Key::Cyrillic_TE => Some("KEY_N"),
        gdk::Key::o | gdk::Key::O | gdk::Key::Cyrillic_shcha | gdk::Key::Cyrillic_SHCHA => Some("KEY_O"),
        gdk::Key::p | gdk::Key::P | gdk::Key::Cyrillic_ze | gdk::Key::Cyrillic_ZE => Some("KEY_P"),
        gdk::Key::q | gdk::Key::Q | gdk::Key::Cyrillic_shorti | gdk::Key::Cyrillic_SHORTI => Some("KEY_Q"),
        gdk::Key::r | gdk::Key::R | gdk::Key::Cyrillic_ka | gdk::Key::Cyrillic_KA => Some("KEY_R"),
        gdk::Key::s | gdk::Key::S | gdk::Key::Cyrillic_yeru | gdk::Key::Cyrillic_YERU => Some("KEY_S"),
        gdk::Key::t | gdk::Key::T | gdk::Key::Cyrillic_ie | gdk::Key::Cyrillic_IE => Some("KEY_T"),
        gdk::Key::u | gdk::Key::U | gdk::Key::Cyrillic_ghe | gdk::Key::Cyrillic_GHE => Some("KEY_U"),
        gdk::Key::v | gdk::Key::V | gdk::Key::Cyrillic_em | gdk::Key::Cyrillic_EM => Some("KEY_V"),
        gdk::Key::w | gdk::Key::W | gdk::Key::Cyrillic_tse | gdk::Key::Cyrillic_TSE => Some("KEY_W"),
        gdk::Key::x | gdk::Key::X | gdk::Key::Cyrillic_che | gdk::Key::Cyrillic_CHE => Some("KEY_X"),
        gdk::Key::y | gdk::Key::Y | gdk::Key::Cyrillic_en | gdk::Key::Cyrillic_EN => Some("KEY_Y"),
        gdk::Key::z | gdk::Key::Z | gdk::Key::Cyrillic_ya | gdk::Key::Cyrillic_YA => Some("KEY_Z"),
        gdk::Key::_0 | gdk::Key::parenright => Some("KEY_0"),
        gdk::Key::_1 | gdk::Key::exclam => Some("KEY_1"),
        gdk::Key::_2 | gdk::Key::at => Some("KEY_2"),
        gdk::Key::_3 | gdk::Key::numbersign => Some("KEY_3"),
        gdk::Key::_4 | gdk::Key::dollar => Some("KEY_4"),
        gdk::Key::_5 | gdk::Key::percent => Some("KEY_5"),
        gdk::Key::_6 | gdk::Key::asciicircum => Some("KEY_6"),
        gdk::Key::_7 | gdk::Key::ampersand => Some("KEY_7"),
        gdk::Key::_8 | gdk::Key::asterisk => Some("KEY_8"),
        gdk::Key::_9 | gdk::Key::parenleft => Some("KEY_9"),
        gdk::Key::Return => Some("KEY_ENTER"),
        gdk::Key::space => Some("KEY_SPACE"),
        gdk::Key::Tab | gdk::Key::ISO_Left_Tab => Some("KEY_TAB"),
        gdk::Key::BackSpace => Some("KEY_BACKSPACE"),
        gdk::Key::Delete => Some("KEY_DELETE"),
        gdk::Key::Insert => Some("KEY_INSERT"),
        gdk::Key::Home => Some("KEY_HOME"),
        gdk::Key::End => Some("KEY_END"),
        gdk::Key::Page_Up => Some("KEY_PAGEUP"),
        gdk::Key::Page_Down => Some("KEY_PAGEDOWN"),
        gdk::Key::Up => Some("KEY_UP"),
        gdk::Key::Down => Some("KEY_DOWN"),
        gdk::Key::Left => Some("KEY_LEFT"),
        gdk::Key::Right => Some("KEY_RIGHT"),
        gdk::Key::F1 => Some("KEY_F1"),
        gdk::Key::F2 => Some("KEY_F2"),
        gdk::Key::F3 => Some("KEY_F3"),
        gdk::Key::F4 => Some("KEY_F4"),
        gdk::Key::F5 => Some("KEY_F5"),
        gdk::Key::F6 => Some("KEY_F6"),
        gdk::Key::F7 => Some("KEY_F7"),
        gdk::Key::F8 => Some("KEY_F8"),
        gdk::Key::F9 => Some("KEY_F9"),
        gdk::Key::F10 => Some("KEY_F10"),
        gdk::Key::F11 => Some("KEY_F11"),
        gdk::Key::F12 => Some("KEY_F12"),
        gdk::Key::minus | gdk::Key::underscore => Some("KEY_MINUS"),
        gdk::Key::equal | gdk::Key::plus => Some("KEY_EQUAL"),
        gdk::Key::bracketleft | gdk::Key::braceleft => Some("KEY_LEFTBRACE"),
        gdk::Key::bracketright | gdk::Key::braceright => Some("KEY_RIGHTBRACE"),
        gdk::Key::semicolon | gdk::Key::colon => Some("KEY_SEMICOLON"),
        gdk::Key::apostrophe | gdk::Key::quotedbl => Some("KEY_APOSTROPHE"),
        gdk::Key::grave | gdk::Key::asciitilde => Some("KEY_GRAVE"),
        gdk::Key::backslash | gdk::Key::bar => Some("KEY_BACKSLASH"),
        gdk::Key::comma | gdk::Key::less => Some("KEY_COMMA"),
        gdk::Key::period | gdk::Key::greater => Some("KEY_DOT"),
        gdk::Key::slash | gdk::Key::question => Some("KEY_SLASH"),
        gdk::Key::Print => Some("KEY_SYSRQ"),
        _ => None,
    }
}
