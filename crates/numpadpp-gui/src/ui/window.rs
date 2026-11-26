use adw::prelude::*;
use gtk4 as gtk;
use gtk4::{gio, glib};
use libadwaita as adw;
use numpadpp_core::config::{Action, Config, default_config_path};
use numpadpp_core::desktop::{DesktopApp, list_installed_apps};
use numpadpp_core::ipc::{DaemonEvent, DaemonMode, DaemonStatus, IpcRequest};
use numpadpp_core::keycode::human_key_label;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::rc::Rc;
use tracing::warn;

use crate::ipc_client::{IpcClient, UiIpcMessage};
use crate::tray::{NumpadTray, TrayCommand, TrayState};
use crate::ui::action_editor::ActionEditorWidget;
use crate::ui::device_dialog::{DialogEventHook, present_device_dialog};
use crate::ui::numpad_grid::NumpadGridWidget;
use crate::ui::profile_dialog::present_profile_dialog;

#[derive(Clone, Copy, PartialEq, Eq)]
enum BannerActionKind {
    None,
    StartDaemon,
    IdentifyDevice,
    OpenDevices,
    DisablePassthrough,
    ResetSafety,
    CancelCapture,
}

pub struct MainWindow {
    pub window: adw::ApplicationWindow,
    config_path: PathBuf,
    config: Rc<RefCell<Config>>,
    ipc: IpcClient,
    apps_by_id: Rc<HashMap<String, DesktopApp>>,
    toast_overlay: adw::ToastOverlay,
    // Sidebar controls
    status_dot: gtk::Box,
    status_pill_label: gtk::Label,
    profile_dropdown: gtk::DropDown,
    mode_macro_btn: gtk::ToggleButton,
    mode_numpad_btn: gtk::ToggleButton,
    // Right pane header & banner
    content_title: adw::WindowTitle,
    test_btn: gtk::Button,
    clear_btn: gtk::Button,
    banner: adw::Banner,
    banner_action: Cell<BannerActionKind>,
    // Core widgets
    grid: Rc<NumpadGridWidget>,
    editor: Rc<ActionEditorWidget>,
    // State
    selected_key: RefCell<String>,
    extra_keys: RefCell<Vec<String>>,
    daemon_connected: Cell<bool>,
    daemon_status: RefCell<Option<DaemonStatus>>,
    suppress_header: Cell<bool>,
    device_dialog_hook: DialogEventHook,
    tray_handle: RefCell<Option<ksni::blocking::Handle<NumpadTray>>>,
    tray_tx: async_channel::Sender<TrayCommand>,
    allow_quit: Cell<bool>,
}

impl MainWindow {
    pub fn build(app: &adw::Application) -> Rc<Self> {
        let config_path = default_config_path();
        let config = Rc::new(RefCell::new(
            Config::load_or_default(&config_path).unwrap_or_default(),
        ));

        // Загружаем реестр приложений один раз, чтобы показывать реальные иконки и на сетке, и в редакторе
        let apps_vec = Rc::new(list_installed_apps());
        let apps_by_id: Rc<HashMap<String, DesktopApp>> = Rc::new(
            apps_vec
                .iter()
                .map(|a| (a.desktop_id.clone(), a.clone()))
                .collect(),
        );

        let (ipc, ui_rx) = IpcClient::spawn(None);

        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Numpad++")
            .default_width(1060)
            .default_height(700)
            .width_request(820)
            .height_request(560)
            .build();

        let toast_overlay = adw::ToastOverlay::new();

        // ===== Двухпанельный AdwNavigationSplitView (GNOME HIG) =====
        let split_view = adw::NavigationSplitView::builder()
            .min_sidebar_width(400.0)
            .max_sidebar_width(450.0)
            .sidebar_width_fraction(0.41)
            .build();

        // ----- ЛЕВАЯ ПАНЕЛЬ (Sidebar): статус устройства, профили, режим, сетка нампада -----
        let sidebar_toolbar = adw::ToolbarView::new();
        let sidebar_header = adw::HeaderBar::new();

        // Кликабельная пилюля статуса устройства в левой части шапки
        let status_dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        status_dot.add_css_class("status-dot");
        status_dot.add_css_class("offline");
        status_dot.set_valign(gtk::Align::Center);

        let status_pill_label = gtk::Label::builder()
            .label("Нет связи")
            .css_classes(["caption-heading"])
            .build();

        let status_pill_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        status_pill_box.append(&status_dot);
        status_pill_box.append(&status_pill_label);

        let device_pill_btn = gtk::Button::builder()
            .child(&status_pill_box)
            .css_classes(["status-pill-btn"])
            .tooltip_text("Настройка USB-порта нампада и защиты Zero-Lockout")
            .build();
        sidebar_header.pack_start(&device_pill_btn);

        sidebar_header.set_title_widget(Some(&adw::WindowTitle::new("Numpad++", "")));

        let menu = gio::Menu::new();
        menu.append(Some("Устройство и защита…"), Some("win.open-devices"));
        menu.append(Some("Профили и слои…"), Some("win.open-profiles"));
        menu.append(Some("Перезапустить службу"), Some("win.restart-daemon"));
        menu.append(Some("О программе"), Some("win.about"));
        menu.append(Some("Выход"), Some("win.quit"));

        let menu_btn = gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .menu_model(&menu)
            .primary(true)
            .tooltip_text("Меню")
            .build();
        sidebar_header.pack_end(&menu_btn);
        sidebar_toolbar.add_top_bar(&sidebar_header);

        let sidebar_body = gtk::Box::new(gtk::Orientation::Vertical, 12);
        sidebar_body.set_margin_top(6);

        // Панель управления профилем и режимом (Макросы / Обычные цифры)
        let controls_box = gtk::Box::new(gtk::Orientation::Vertical, 10);
        controls_box.set_margin_start(16);
        controls_box.set_margin_end(16);

        // Строка профиля
        let profile_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let profile_dropdown =
            gtk::DropDown::new(None::<gtk::StringList>, None::<gtk::Expression>);
        profile_dropdown.set_hexpand(true);
        profile_dropdown.set_tooltip_text(Some("Активный слой раскладки"));
        let profiles_btn = gtk::Button::builder()
            .icon_name("view-paged-symbolic")
            .tooltip_text("Управление профилями и слоями")
            .build();
        profile_row.append(&profile_dropdown);
        profile_row.append(&profiles_btn);
        controls_box.append(&profile_row);

        // Понятный сегментный переключатель «Макросы / Обычный нампад»
        let mode_switcher = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        mode_switcher.add_css_class("mode-switcher");
        mode_switcher.set_homogeneous(true);

        let mode_macro_btn = gtk::ToggleButton::builder()
            .label("Макросы")
            .active(true)
            .build();
        let mode_numpad_btn = gtk::ToggleButton::builder()
            .label("Обычные цифры")
            .group(&mode_macro_btn)
            .build();
        mode_switcher.append(&mode_macro_btn);
        mode_switcher.append(&mode_numpad_btn);
        controls_box.append(&mode_switcher);

        sidebar_body.append(&controls_box);

        let grid = NumpadGridWidget::new();
        sidebar_body.append(&grid.root);

        let sidebar_scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&sidebar_body)
            .build();
        sidebar_toolbar.set_content(Some(&sidebar_scroll));

        let sidebar_page = adw::NavigationPage::builder()
            .title("Numpad++")
            .child(&sidebar_toolbar)
            .build();

        // ----- ПРАВАЯ ПАНЕЛЬ (Content): инспектор выбранной клавиши -----
        let content_toolbar = adw::ToolbarView::new();
        let content_header = adw::HeaderBar::new();

        let content_title = adw::WindowTitle::new("Клавиша 7", "KEY_KP7");
        content_header.set_title_widget(Some(&content_title));

        let test_content = adw::ButtonContent::builder()
            .icon_name("media-playback-start-symbolic")
            .label("Тест")
            .build();
        let test_btn = gtk::Button::builder()
            .child(&test_content)
            .tooltip_text("Выполнить назначенное действие прямо сейчас")
            .build();
        let clear_btn = gtk::Button::builder()
            .icon_name("user-trash-symbolic")
            .css_classes(["flat"])
            .tooltip_text("Очистить назначение клавиши")
            .build();
        content_header.pack_end(&clear_btn);
        content_header.pack_end(&test_btn);
        content_toolbar.add_top_bar(&content_header);

        let banner = adw::Banner::builder().revealed(false).build();
        content_toolbar.add_top_bar(&banner);

        let editor = ActionEditorWidget::new(apps_vec, Rc::clone(&apps_by_id));
        content_toolbar.set_content(Some(&editor.root));

        let content_page = adw::NavigationPage::builder()
            .title("Настройка клавиши")
            .child(&content_toolbar)
            .build();

        split_view.set_sidebar(Some(&sidebar_page));
        split_view.set_content(Some(&content_page));

        toast_overlay.set_child(Some(&split_view));
        window.set_content(Some(&toast_overlay));

        let (tray_tx, tray_rx) = async_channel::unbounded::<TrayCommand>();

        let mw = Rc::new(Self {
            window: window.clone(),
            config_path,
            config,
            ipc,
            apps_by_id,
            toast_overlay,
            status_dot,
            status_pill_label,
            profile_dropdown: profile_dropdown.clone(),
            mode_macro_btn: mode_macro_btn.clone(),
            mode_numpad_btn: mode_numpad_btn.clone(),
            content_title,
            test_btn: test_btn.clone(),
            clear_btn: clear_btn.clone(),
            banner: banner.clone(),
            banner_action: Cell::new(BannerActionKind::None),
            grid,
            editor,
            selected_key: RefCell::new("KEY_KP7".to_string()),
            extra_keys: RefCell::new(Vec::new()),
            daemon_connected: Cell::new(false),
            daemon_status: RefCell::new(None),
            suppress_header: Cell::new(false),
            device_dialog_hook: Rc::new(RefCell::new(None)),
            tray_handle: RefCell::new(None),
            tray_tx,
            allow_quit: Cell::new(false),
        });

        mw.setup_actions();
        mw.connect_signals();
        mw.refresh_all_ui();
        mw.update_status_ui();

        {
            let mw_loop = Rc::clone(&mw);
            glib::spawn_future_local(async move {
                while let Ok(msg) = ui_rx.recv().await {
                    mw_loop.handle_ipc_message(msg);
                }
            });
        }
        {
            let mw_tray = Rc::clone(&mw);
            glib::spawn_future_local(async move {
                while let Ok(cmd) = tray_rx.recv().await {
                    mw_tray.handle_tray_command(cmd);
                }
            });
        }

        {
            let w = Rc::clone(&mw);
            profiles_btn.connect_clicked(move |_| w.open_profiles_dialog());
        }
        {
            let w = Rc::clone(&mw);
            device_pill_btn.connect_clicked(move |_| w.open_devices_dialog(false));
        }

        mw
    }

    fn setup_actions(self: &Rc<Self>) {
        let act_devices = gio::SimpleAction::new("open-devices", None);
        {
            let w = Rc::clone(self);
            act_devices.connect_activate(move |_, _| w.open_devices_dialog(false));
        }
        self.window.add_action(&act_devices);

        let act_profiles = gio::SimpleAction::new("open-profiles", None);
        {
            let w = Rc::clone(self);
            act_profiles.connect_activate(move |_, _| w.open_profiles_dialog());
        }
        self.window.add_action(&act_profiles);

        let act_restart = gio::SimpleAction::new("restart-daemon", None);
        {
            let w = Rc::clone(self);
            act_restart.connect_activate(move |_, _| {
                w.start_or_restart_daemon(true);
            });
        }
        self.window.add_action(&act_restart);

        let act_about = gio::SimpleAction::new("about", None);
        {
            let w = Rc::clone(self);
            act_about.connect_activate(move |_, _| {
                let about = adw::AboutDialog::builder()
                    .application_name("Numpad++")
                    .application_icon("io.github.numpadpp")
                    .version(env!("CARGO_PKG_VERSION"))
                    .comments(
                        "Перехватчик команд и макросов для беспроводного нампада с однозначной USB-идентификацией и защитой Zero-Lockout.",
                    )
                    .license_type(gtk::License::MitX11)
                    .build();
                about.present(Some(&w.window));
            });
        }
        self.window.add_action(&act_about);

        let act_quit = gio::SimpleAction::new("quit", None);
        {
            let w = Rc::clone(self);
            act_quit.connect_activate(move |_, _| w.quit_app());
        }
        self.window.add_action(&act_quit);
    }

    fn connect_signals(self: &Rc<Self>) {
        // Сворачивание в трей при закрытии окна
        {
            let w = Rc::clone(self);
            self.window.connect_close_request(move |_| {
                if w.allow_quit.get() {
                    w.shutdown_tray();
                    return glib::Propagation::Proceed;
                }
                if w.ensure_tray_spawned() {
                    w.window.set_visible(false);
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
        }
        {
            let w = Rc::clone(self);
            self.window.connect_show(move |_| {
                w.shutdown_tray();
            });
        }
        // Выбор клавиши на сетке
        {
            let w = Rc::clone(self);
            self.grid.connect_key_selected(move |key_name| {
                *w.selected_key.borrow_mut() = key_name.clone();
                let binding = w.config.borrow().binding_for_key(&key_name).cloned();
                w.editor.load_binding(&key_name, binding.as_ref());
                w.update_content_header(&key_name, binding.as_ref());
            });
        }

        // Захват доп. клавиши нажатием
        {
            let w = Rc::clone(self);
            self.grid.connect_capture_requested(move || {
                if !w.daemon_connected.get() {
                    w.show_toast("Сначала запустите фоновый демон");
                    return;
                }
                let w_req = Rc::clone(&w);
                glib::spawn_future_local(async move {
                    match w_req
                        .ipc
                        .request(IpcRequest::StartKeyCapture { timeout_secs: 10 })
                        .await
                    {
                        numpadpp_core::ipc::IpcResponse::Ok => {
                            w_req.grid.set_capture_active(true);
                            w_req.show_toast("Нажмите дополнительную клавишу на нампаде…");
                        }
                        numpadpp_core::ipc::IpcResponse::Error { message } => {
                            w_req.show_toast(&message);
                        }
                        _ => {}
                    }
                });
            });
        }

        // Сохранение изменений из редактора
        {
            let w = Rc::clone(self);
            self.editor.connect_binding_changed(move |key_name, maybe_binding| {
                {
                    let mut cfg = w.config.borrow_mut();
                    let prof = cfg.active_profile_mut();
                    if let Some(ref binding) = maybe_binding {
                        prof.bindings.insert(key_name.clone(), binding.clone());
                    } else {
                        prof.bindings.remove(&key_name);
                    }
                }
                w.update_content_header(&key_name, maybe_binding.as_ref());
                w.persist_and_reload_daemon();
                w.refresh_grid_only();
            });
        }

        // Кнопки Тест / Очистить в заголовке правой панели
        {
            let w = Rc::clone(self);
            self.test_btn.connect_clicked(move |_| {
                if !w.daemon_connected.get() {
                    w.show_toast("Фоновый демон не запущен");
                    return;
                }
                let action = w.editor.current_action();
                if matches!(action, Action::Disabled) {
                    return;
                }
                w.ipc
                    .send_fire_and_forget(IpcRequest::TestAction { action });
                w.show_toast("Действие выполнено");
            });
        }
        {
            let w = Rc::clone(self);
            self.clear_btn.connect_clicked(move |_| {
                w.editor.clear_current();
            });
        }

        // Выбор профиля
        {
            let w = Rc::clone(self);
            self.profile_dropdown.connect_selected_notify(move |dd| {
                if w.suppress_header.get() {
                    return;
                }
                let idx = dd.selected() as usize;
                let maybe_name = w
                    .config
                    .borrow()
                    .profiles
                    .get(idx)
                    .map(|p| p.name.clone());
                if let Some(name) = maybe_name {
                    w.config.borrow_mut().active_profile = name.clone();
                    w.persist_only();
                    if w.daemon_connected.get() {
                        w.ipc
                            .send_fire_and_forget(IpcRequest::SetActiveProfile { name });
                    }
                    w.refresh_grid_and_editor();
                }
            });
        }

        // Сегментный переключатель «Макросы / Обычные цифры»
        {
            let w = Rc::clone(self);
            self.mode_numpad_btn.connect_toggled(move |btn| {
                if w.suppress_header.get() {
                    return;
                }
                let enabled = btn.is_active();
                if w.daemon_connected.get() {
                    w.ipc
                        .send_fire_and_forget(IpcRequest::SetPassthrough { enabled });
                } else {
                    w.show_toast("Фоновый демон не запущен");
                    w.suppress_header.set(true);
                    w.mode_macro_btn.set_active(true);
                    w.suppress_header.set(false);
                }
            });
        }

        // Кнопка действия на баннере
        {
            let w = Rc::clone(self);
            self.banner.connect_button_clicked(move |_| {
                match w.banner_action.get() {
                    BannerActionKind::None => {}
                    BannerActionKind::StartDaemon => w.start_or_restart_daemon(false),
                    BannerActionKind::IdentifyDevice => w.open_devices_dialog(true),
                    BannerActionKind::OpenDevices => w.open_devices_dialog(false),
                    BannerActionKind::DisablePassthrough => {
                        w.ipc
                            .send_fire_and_forget(IpcRequest::SetPassthrough { enabled: false });
                    }
                    BannerActionKind::ResetSafety => {
                        w.ipc.send_fire_and_forget(IpcRequest::ResetSafetyGuard);
                    }
                    BannerActionKind::CancelCapture => {
                        w.grid.set_capture_active(false);
                        w.ipc.send_fire_and_forget(IpcRequest::CancelKeyCapture);
                    }
                }
            });
        }
    }

    fn update_content_header(&self, key_name: &str, binding: Option<&numpadpp_core::config::KeyBinding>) {
        let profile = self.config.borrow().active_profile.clone();
        self.content_title
            .set_title(&format!("Клавиша {}", human_key_label(key_name)));
        self.content_title
            .set_subtitle(&format!("{key_name} · {profile}"));

        let has_action = binding.is_some_and(|b| !matches!(b.action, Action::Disabled));
        self.test_btn.set_sensitive(has_action);
        self.clear_btn.set_sensitive(has_action);
    }

    fn set_status_dot_class(&self, class_name: &str) {
        for c in ["online", "passthrough", "warning", "error", "offline"] {
            self.status_dot.remove_css_class(c);
        }
        self.status_dot.add_css_class(class_name);
    }

    fn handle_ipc_message(self: &Rc<Self>, msg: UiIpcMessage) {
        match msg {
            UiIpcMessage::Connected(status) => {
                self.daemon_connected.set(true);
                self.sync_active_profile_from_daemon(&status.active_profile);
                *self.daemon_status.borrow_mut() = Some(status);
                self.update_status_ui();
            }
            UiIpcMessage::Disconnected => {
                self.daemon_connected.set(false);
                *self.daemon_status.borrow_mut() = None;
                self.grid.set_capture_active(false);
                self.update_status_ui();
            }
            UiIpcMessage::Event(ev) => {
                // Клонируем Rc-хук и СРАЗУ отпускаем RefCell до вызова (0 риска BorrowMutError!)
                let hook_fn = self.device_dialog_hook.borrow().clone();
                if let Some(hook) = hook_fn {
                    hook(&ev);
                }

                match ev {
                    DaemonEvent::StatusChanged { status } => {
                        self.sync_active_profile_from_daemon(&status.active_profile);
                        if !matches!(status.mode, DaemonMode::CapturingKey) {
                            self.grid.set_capture_active(false);
                        }
                        *self.daemon_status.borrow_mut() = Some(status);
                        self.update_status_ui();
                    }
                    DaemonEvent::KeyActivity {
                        key_name, pressed, ..
                    } => {
                        self.grid.flash_key(&key_name, pressed);
                    }
                    DaemonEvent::KeyCaptured { key_name, .. } => {
                        self.grid.set_capture_active(false);
                        {
                            let mut extra = self.extra_keys.borrow_mut();
                            if !extra.contains(&key_name) {
                                extra.push(key_name.clone());
                            }
                        }
                        *self.selected_key.borrow_mut() = key_name.clone();
                        self.refresh_grid_and_editor();
                        self.grid.set_selected(&key_name);
                        self.show_toast(&format!(
                            "Добавлена клавиша {}",
                            human_key_label(&key_name)
                        ));
                    }
                    DaemonEvent::KeyCaptureTimedOut => {
                        self.grid.set_capture_active(false);
                        self.show_toast("Время ожидания нажатия клавиши истекло");
                    }
                    DaemonEvent::SafetyTripped { reason } => {
                        self.show_toast(&reason.human_description());
                    }
                    DaemonEvent::DeviceIdentified { .. } | DaemonEvent::IdentifyTimedOut => {}
                }
            }
        }
    }

    fn sync_active_profile_from_daemon(&self, daemon_profile: &str) {
        let changed = {
            let mut cfg = self.config.borrow_mut();
            if cfg.active_profile != daemon_profile
                && cfg.profiles.iter().any(|p| p.name == daemon_profile)
            {
                cfg.active_profile = daemon_profile.to_string();
                true
            } else {
                false
            }
        };
        if changed {
            self.refresh_all_ui();
        }
    }

    fn update_status_ui(&self) {
        if !self.daemon_connected.get() {
            self.set_status_dot_class("offline");
            self.status_pill_label.set_text("Демон выкл");
            self.banner.set_title("Фоновый демон перехвата не запущен");
            self.banner.set_button_label(Some("Запустить"));
            self.banner_action.set(BannerActionKind::StartDaemon);
            self.banner.set_revealed(true);
            self.suppress_header.set(true);
            self.mode_macro_btn.set_active(true);
            self.suppress_header.set(false);
            self.sync_tray_state();
            return;
        }

        let Some(status) = self.daemon_status.borrow().clone() else {
            return;
        };

        self.suppress_header.set(true);
        if status.passthrough {
            self.mode_numpad_btn.set_active(true);
        } else {
            self.mode_macro_btn.set_active(true);
        }
        self.suppress_header.set(false);

        match &status.mode {
            DaemonMode::Active => {
                let port = status.connected_usb_port.as_deref().unwrap_or("Нампад");
                self.set_status_dot_class("online");
                self.status_pill_label.set_text(port);
                self.banner.set_revealed(false);
                self.banner_action.set(BannerActionKind::None);
            }
            DaemonMode::Passthrough => {
                let port = status.connected_usb_port.as_deref().unwrap_or("Нампад");
                self.set_status_dot_class("passthrough");
                self.status_pill_label.set_text(&format!("{port} · Цифры"));
                self.banner
                    .set_title("Режим обычного нампада — макросы временно отключены");
                self.banner.set_button_label(Some("Включить макросы"));
                self.banner_action.set(BannerActionKind::DisablePassthrough);
                self.banner.set_revealed(true);
            }
            DaemonMode::Unbound => {
                self.set_status_dot_class("warning");
                self.status_pill_label.set_text("Не привязан");
                self.banner
                    .set_title("Нампад ещё не привязан — нажмите кнопку, чтобы определить его порт");
                self.banner.set_button_label(Some("Определить нажатием"));
                self.banner_action.set(BannerActionKind::IdentifyDevice);
                self.banner.set_revealed(true);
            }
            DaemonMode::WaitingForDevice => {
                let port = status
                    .bound_device
                    .as_ref()
                    .and_then(|d| d.phys_prefix.as_deref())
                    .unwrap_or("порт");
                self.set_status_dot_class("warning");
                self.status_pill_label.set_text("Ожидание…");
                self.banner
                    .set_title(&format!("Ожидание подключения нампада ({port})"));
                self.banner.set_button_label(Some("Выбрать порт"));
                self.banner_action.set(BannerActionKind::OpenDevices);
                self.banner.set_revealed(true);
            }
            DaemonMode::Identifying => {
                self.set_status_dot_class("passthrough");
                self.status_pill_label.set_text("Поиск…");
                self.banner
                    .set_title("Нажмите любую клавишу на физическом нампаде");
                self.banner.set_button_label(None);
                self.banner_action.set(BannerActionKind::None);
                self.banner.set_revealed(true);
            }
            DaemonMode::CapturingKey => {
                self.set_status_dot_class("passthrough");
                self.status_pill_label.set_text("Захват…");
                self.banner
                    .set_title("Нажмите дополнительную клавишу на физическом нампаде");
                self.banner.set_button_label(Some("Отмена"));
                self.banner_action.set(BannerActionKind::CancelCapture);
                self.banner.set_revealed(true);
            }
            DaemonMode::SafetyTripped { reason } => {
                self.set_status_dot_class("error");
                self.status_pill_label.set_text("Пауза защиты");
                self.banner.set_title(&reason.human_description());
                self.banner.set_button_label(Some("Возобновить"));
                self.banner_action.set(BannerActionKind::ResetSafety);
                self.banner.set_revealed(true);
            }
        }
        self.sync_tray_state();
    }

    fn refresh_all_ui(&self) {
        let (profile_names, active_idx) = {
            let cfg = self.config.borrow();
            let names: Vec<String> = cfg.profiles.iter().map(|p| p.name.clone()).collect();
            let idx = cfg.active_profile_index();
            (names, idx)
        };

        let refs: Vec<&str> = profile_names.iter().map(String::as_str).collect();
        let model = gtk::StringList::new(&refs);

        self.suppress_header.set(true);
        self.profile_dropdown.set_model(Some(&model));
        self.profile_dropdown.set_selected(active_idx as u32);
        self.suppress_header.set(false);

        self.editor.update_profiles_list(&profile_names);
        self.refresh_grid_and_editor();
        self.sync_tray_state();
    }

    fn refresh_grid_only(&self) {
        let prof = self.config.borrow().active_profile_ref().clone();
        let extra = self.extra_keys.borrow().clone();
        self.grid
            .refresh_from_profile(&prof, &extra, &self.apps_by_id);
    }

    fn refresh_grid_and_editor(&self) {
        let prof = self.config.borrow().active_profile_ref().clone();
        let extra = self.extra_keys.borrow().clone();
        self.grid
            .refresh_from_profile(&prof, &extra, &self.apps_by_id);

        let sel = self.selected_key.borrow().clone();
        let binding = prof.bindings.get(&sel).cloned();
        self.editor.load_binding(&sel, binding.as_ref());
        self.update_content_header(&sel, binding.as_ref());
    }

    fn persist_only(&self) {
        if let Err(err) = self.config.borrow().save_atomic(&self.config_path) {
            warn!("Ошибка сохранения конфига: {:#}", err);
            self.show_toast(&format!("Ошибка сохранения: {err}"));
        }
    }

    fn persist_and_reload_daemon(&self) {
        self.persist_only();
        if self.daemon_connected.get() {
            self.ipc.send_fire_and_forget(IpcRequest::ReloadConfig);
        }
    }

    fn open_devices_dialog(self: &Rc<Self>, auto_start_identify: bool) {
        let w = Rc::clone(self);
        present_device_dialog(
            &self.window,
            Rc::clone(&self.config),
            self.ipc.clone(),
            Rc::clone(&self.device_dialog_hook),
            auto_start_identify,
            move |msg, reload| {
                if reload {
                    w.persist_and_reload_daemon();
                } else {
                    w.persist_only();
                }
                w.show_toast(msg);
            },
        );
    }

    fn open_profiles_dialog(self: &Rc<Self>) {
        let w = Rc::clone(self);
        present_profile_dialog(&self.window, Rc::clone(&self.config), move || {
            w.persist_and_reload_daemon();
            w.refresh_all_ui();
        });
    }

    fn start_or_restart_daemon(&self, restart: bool) {
        let action = if restart { "restart" } else { "start" };
        let in_flatpak = std::path::Path::new("/.flatpak-info").exists();
        let systemctl_ok = if in_flatpak {
            Command::new("flatpak-spawn")
                .args(["--host", "systemctl", "--user", action, "numpadpp-daemon.service"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        } else {
            Command::new("systemctl")
                .args(["--user", action, "numpadpp-daemon.service"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        };

        if systemctl_ok {
            self.show_toast("Служба numpadpp-daemon запущена");
            return;
        }

        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            let daemon_bin = dir.join("numpadpp-daemon");
            if daemon_bin.is_file()
                && Command::new(&daemon_bin)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .is_ok()
            {
                self.show_toast("Фоновый демон запущен");
                return;
            }
        }

        self.show_toast("Не удалось запустить службу — проверьте numpadpp-daemon.service");
    }

    fn show_toast(&self, msg: &str) {
        let toast = adw::Toast::builder().title(msg).timeout(3).build();
        self.toast_overlay.add_toast(toast);
    }

    fn current_tray_state(&self) -> TrayState {
        let cfg = self.config.borrow();
        let passthrough = self
            .daemon_status
            .borrow()
            .as_ref()
            .is_some_and(|s| s.passthrough);
        TrayState {
            daemon_connected: self.daemon_connected.get(),
            passthrough,
            active_profile: cfg.active_profile.clone(),
            profiles: cfg.profiles.iter().map(|p| p.name.clone()).collect(),
        }
    }

    fn ensure_tray_spawned(&self) -> bool {
        if self.tray_handle.borrow().is_some() {
            self.sync_tray_state();
            return true;
        }
        match NumpadTray::spawn(self.current_tray_state(), self.tray_tx.clone()) {
            Ok(handle) => {
                *self.tray_handle.borrow_mut() = Some(handle);
                true
            }
            Err(err) => {
                warn!("Не удалось создать иконку в системном трее: {err:?}");
                false
            }
        }
    }

    fn shutdown_tray(&self) {
        if let Some(handle) = self.tray_handle.borrow_mut().take() {
            handle.shutdown();
        }
    }

    fn sync_tray_state(&self) {
        if let Some(handle) = self.tray_handle.borrow().as_ref() {
            let state = self.current_tray_state();
            handle.update(move |tray| {
                tray.update_state(state);
            });
        }
    }

    fn handle_tray_command(self: &Rc<Self>, cmd: TrayCommand) {
        match cmd {
            TrayCommand::ShowWindow(token) => {
                if let Some(token) = token {
                    self.window.set_startup_id(&token);
                }
                self.window.set_visible(true);
                self.window.present();
                self.shutdown_tray();
            }
            TrayCommand::TogglePassthrough => {
                if self.daemon_connected.get() {
                    let current = self
                        .daemon_status
                        .borrow()
                        .as_ref()
                        .is_some_and(|s| s.passthrough);
                    self.ipc.send_fire_and_forget(IpcRequest::SetPassthrough {
                        enabled: !current,
                    });
                }
            }
            TrayCommand::SelectProfile(name) => {
                let exists = self
                    .config
                    .borrow()
                    .profiles
                    .iter()
                    .any(|p| p.name == name);
                if exists {
                    self.config.borrow_mut().active_profile = name.clone();
                    self.persist_only();
                    if self.daemon_connected.get() {
                        self.ipc
                            .send_fire_and_forget(IpcRequest::SetActiveProfile { name });
                    }
                    self.refresh_all_ui();
                }
            }
            TrayCommand::Quit => {
                self.quit_app();
            }
        }
    }

    fn quit_app(&self) {
        self.allow_quit.set(true);
        self.shutdown_tray();
        if let Some(app) = self.window.application() {
            app.quit();
        } else {
            self.window.close();
        }
    }
}
