mod executor;
mod grabber;
mod identify;
mod ipc_server;
mod safety;

use anyhow::Result;
use evdev::{Device, EventStream, EventSummary, KeyCode};
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use numpadpp_core::config::{
    Action, Config, DeviceBindingConfig, default_config_path, default_socket_path,
};
use numpadpp_core::device::{PhysicalDeviceGroup, discover_devices, find_bound_device};
use numpadpp_core::ipc::{
    DaemonEvent, DaemonMode, DaemonStatus, IpcRequest, IpcResponse, SafetyTripReason,
};
use numpadpp_core::keycode::key_name;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tracing::{debug, error, info, warn};

use crate::executor::{VirtualKeyboard, execute_action_async, send_desktop_notification};
use crate::grabber::{AutoNumLockFilter, FilterDecision, set_numlock_led};
use crate::identify::run_press_to_identify;
use crate::ipc_server::{DaemonCommand, IpcServer};
use crate::safety::{should_trip_non_numpad_guard, spawn_sibling_mouse_sentinel};

enum GrabEvent {
    Kbd(std::io::Result<evdev::InputEvent>),
    Consumer(std::io::Result<evdev::InputEvent>),
}

struct ActiveGrab {
    group: PhysicalDeviceGroup,
    kbd_stream: EventStream,
    consumer_stream: Option<EventStream>,
    mouse_stop_tx: watch::Sender<bool>,
    mouse_task: tokio::task::JoinHandle<()>,
}

impl ActiveGrab {
    async fn next_event(&mut self) -> GrabEvent {
        let kbd = &mut self.kbd_stream;
        let cons = &mut self.consumer_stream;
        tokio::select! {
            ev = kbd.next_event() => GrabEvent::Kbd(ev),
            ev = async {
                match cons {
                    Some(stream) => stream.next_event().await,
                    None => std::future::pending().await,
                }
            } => GrabEvent::Consumer(ev),
        }
    }

    fn shutdown(mut self) {
        let _ = self.mouse_stop_tx.send(true);
        self.mouse_task.abort();
        let _ = self.kbd_stream.device_mut().ungrab();
        if let Some(ref mut cons) = self.consumer_stream {
            let _ = cons.device_mut().ungrab();
        }
    }
}

struct DaemonApp {
    config_path: PathBuf,
    config: Config,
    vk: Arc<VirtualKeyboard>,
    event_tx: broadcast::Sender<DaemonEvent>,
    passthrough: bool,
    safety_tripped: Option<SafetyTripReason>,
    active_grab: Option<ActiveGrab>,
    identify_cancel: Option<oneshot::Sender<()>>,
    key_capture_deadline: Option<Instant>,
    pending_grab_retry: Option<Instant>,
    numlock_filter: AutoNumLockFilter,
}

impl DaemonApp {
    fn new(
        config_path: PathBuf,
        config: Config,
        vk: Arc<VirtualKeyboard>,
        event_tx: broadcast::Sender<DaemonEvent>,
    ) -> Self {
        let filter_ms = config.safety.auto_numlock_filter_ms;
        Self {
            config_path,
            config,
            vk,
            event_tx,
            passthrough: false,
            safety_tripped: None,
            active_grab: None,
            identify_cancel: None,
            key_capture_deadline: None,
            pending_grab_retry: None,
            numlock_filter: AutoNumLockFilter::new(filter_ms),
        }
    }

    fn current_status(&self) -> DaemonStatus {
        let mode = if self.identify_cancel.is_some() {
            DaemonMode::Identifying
        } else if let Some(ref reason) = self.safety_tripped {
            DaemonMode::SafetyTripped {
                reason: reason.clone(),
            }
        } else if !self.config.device.is_bound() {
            DaemonMode::Unbound
        } else if self.active_grab.is_none() {
            DaemonMode::WaitingForDevice
        } else if self.key_capture_deadline.is_some() {
            DaemonMode::CapturingKey
        } else if self.passthrough {
            DaemonMode::Passthrough
        } else {
            DaemonMode::Active
        };

        let (connected_usb_port, connected_kbd_node) = match &self.active_grab {
            Some(g) => (
                Some(g.group.usb_port.clone()),
                g.group
                    .kbd_nodes
                    .first()
                    .map(|p| p.display().to_string()),
            ),
            None => (None, None),
        };

        DaemonStatus {
            mode,
            active_profile: self.config.active_profile.clone(),
            profiles: self.config.profiles.iter().map(|p| p.name.clone()).collect(),
            bound_device: if self.config.device.is_bound() {
                Some(self.config.device.clone())
            } else {
                None
            },
            connected_usb_port,
            connected_kbd_node,
            passthrough: self.passthrough,
            grab_active: self.active_grab.is_some(),
        }
    }

    fn broadcast_status(&self) {
        let _ = self.event_tx.send(DaemonEvent::StatusChanged {
            status: self.current_status(),
        });
    }

    async fn release_grab(&mut self) {
        self.pending_grab_retry = None;
        if let Some(grab) = self.active_grab.take() {
            info!(
                "Снятие захвата с устройства {} ({})",
                grab.group.usb_port, grab.group.phys_prefix
            );
            grab.shutdown();
        }
        self.vk.release_all_raw_keys().await;
    }

    fn sync_led(&mut self) {
        let should_on = self.config.led_should_be_on(self.passthrough);
        if let Some(ref mut grab) = self.active_grab {
            set_numlock_led(grab.kbd_stream.device_mut(), should_on);
        }
    }

    fn try_acquire_bound_device(&mut self, safety_tx: &mpsc::Sender<SafetyTripReason>) {
        if self.active_grab.is_some()
            || self.identify_cancel.is_some()
            || self.safety_tripped.is_some()
            || !self.config.device.is_bound()
        {
            return;
        }

        let Some(group) = find_bound_device(&self.config.device) else {
            return;
        };
        let Some(kbd_path) = group.kbd_nodes.first() else {
            return;
        };

        let mut kbd_dev = match Device::open(kbd_path) {
            Ok(d) => d,
            Err(err) => {
                warn!("Не удалось открыть {}: {}", kbd_path.display(), err);
                return;
            }
        };

        // Не захватываем устройство, пока на нём физически удерживается клавиша —
        // иначе libinput/композитор не получит KEY_UP и клавиша залипнет на автоповторе.
        if let Ok(keys) = kbd_dev.get_key_state()
            && keys.iter().next().is_some()
        {
            debug!(
                "Отложен захват {}: на устройстве ещё удерживаются клавиши",
                kbd_path.display()
            );
            self.pending_grab_retry = Some(Instant::now() + Duration::from_millis(50));
            return;
        }
        self.pending_grab_retry = None;

        if let Err(err) = kbd_dev.grab() {
            warn!("Не удалось захватить {}: {}", kbd_path.display(), err);
            return;
        }

        let should_on = self.config.led_should_be_on(self.passthrough);
        set_numlock_led(&mut kbd_dev, should_on);

        let kbd_stream = match kbd_dev.into_event_stream() {
            Ok(s) => s,
            Err(err) => {
                warn!("Не удалось создать EventStream для {}: {}", kbd_path.display(), err);
                return;
            }
        };

        let mut consumer_stream = None;
        if self.config.device.grab_consumer_control
            && let Some(cons_path) = group.consumer_nodes.first()
        {
            match Device::open(cons_path) {
                Ok(mut cons_dev) => {
                    if cons_dev.grab().is_ok() {
                        match cons_dev.into_event_stream() {
                            Ok(s) => {
                                info!("Захвачен Consumer Control: {}", cons_path.display());
                                consumer_stream = Some(s);
                            }
                            Err(err) => warn!("Consumer EventStream error: {}", err),
                        }
                    }
                }
                Err(err) => warn!("Consumer open error: {}", err),
            }
        }

        let (mouse_stop_tx, mouse_stop_rx) = watch::channel(false);
        let mouse_nodes = if self.config.safety.mouse_swap_guard {
            group.mouse_nodes.clone()
        } else {
            Vec::new()
        };
        let mouse_task = spawn_sibling_mouse_sentinel(
            mouse_nodes,
            group.phys_prefix.clone(),
            safety_tx.clone(),
            mouse_stop_rx,
        );

        info!(
            "Захвачен нампад: {} ({}, {})",
            group.usb_port,
            group.phys_prefix,
            kbd_path.display()
        );

        self.active_grab = Some(ActiveGrab {
            group,
            kbd_stream,
            consumer_stream,
            mouse_stop_tx,
            mouse_task,
        });
        self.broadcast_status();
    }

    async fn trip_safety(&mut self, reason: SafetyTripReason) {
        warn!("Сработала защита Zero-Lockout: {:?}", reason);
        self.release_grab().await;
        self.safety_tripped = Some(reason.clone());
        send_desktop_notification(
            "Numpad++: перехват приостановлен",
            &reason.human_description(),
            "critical",
        );
        let _ = self.event_tx.send(DaemonEvent::SafetyTripped { reason });
        self.broadcast_status();
    }

    async fn handle_raw_key_event(&mut self, code: KeyCode, value: i32) {
        let now = Instant::now();
        let name = key_name(code);

        // Режим захвата произвольной клавиши для GUI («+ Добавить клавишу нажатием»)
        if self.key_capture_deadline.is_some() {
            if value == 0 && self.vk.is_raw_key_pressed(code) {
                let _ = self.vk.emit_raw_key(code, 0).await;
            }
            if value == 1 {
                self.key_capture_deadline = None;
                let _ = self.event_tx.send(DaemonEvent::KeyCaptured {
                    key_name: name,
                    key_code: code.code(),
                });
                self.broadcast_status();
            }
            return;
        }

        // Zero-Lockout Guard по не-нампадным клавишам
        if value == 1 {
            let is_bound = self.config.binding_for_key(&name).is_some();
            if should_trip_non_numpad_guard(
                code.code(),
                is_bound,
                self.config.safety.non_numpad_key_guard,
            ) {
                let phys_prefix = self
                    .active_grab
                    .as_ref()
                    .map(|g| g.group.phys_prefix.clone())
                    .unwrap_or_default();
                // Пробрасываем событие, чтобы пользователь не потерял нажатие
                let _ = self.vk.emit_raw_key(code, 1).await;
                let _ = self.vk.emit_raw_key(code, 0).await;
                self.trip_safety(SafetyTripReason::NonNumpadKeyDetected {
                    phys_prefix,
                    key_name: name,
                })
                .await;
                return;
            }
        }

        // Фильтр прошивочного auto-NumLock (только в режиме макросов)
        if !self.passthrough {
            match self.numlock_filter.on_key(code, value, now) {
                FilterDecision::DeferNumLock | FilterDecision::Suppress => return,
                FilterDecision::PassThrough => {}
            }
        }

        self.dispatch_key_event(code, value).await;
    }

    async fn dispatch_key_event(&mut self, code: KeyCode, value: i32) {
        let name = key_name(code);
        let binding = self.config.binding_for_key(&name).cloned();

        // В режиме Pass-through перехватываем ТОЛЬКО кнопку выхода из Pass-through
        if self.passthrough {
            if let Some(ref b) = binding
                && matches!(b.action, Action::TogglePassthrough)
            {
                if value == 1 {
                    self.set_passthrough(false).await;
                }
                let _ = self.event_tx.send(DaemonEvent::KeyActivity {
                    key_name: name,
                    key_code: code.code(),
                    pressed: value != 0,
                    action_summary: Some("Режим макросов".into()),
                });
                return;
            }
            let _ = self.vk.emit_raw_key(code, value).await;
            let _ = self.event_tx.send(DaemonEvent::KeyActivity {
                key_name: name,
                key_code: code.code(),
                pressed: value != 0,
                action_summary: Some("Pass-through".into()),
            });
            return;
        }

        // Если клавиша была зажата в Pass-through и отпущена уже в режиме макросов,
        // обязательно пробрасываем KEY_UP в виртуальную клавиатуру.
        if !matches!(binding.as_ref().map(|b| &b.action), Some(Action::Passthrough))
            && value == 0
            && self.vk.is_raw_key_pressed(code)
        {
            let _ = self.vk.emit_raw_key(code, 0).await;
        }

        let Some(binding) = binding else {
            let _ = self.event_tx.send(DaemonEvent::KeyActivity {
                key_name: name,
                key_code: code.code(),
                pressed: value != 0,
                action_summary: None,
            });
            return;
        };

        // Одиночное действие Passthrough — пробрасываем нажатие/повтор/отпускание
        if matches!(binding.action, Action::Passthrough) {
            let _ = self.vk.emit_raw_key(code, value).await;
            let _ = self.event_tx.send(DaemonEvent::KeyActivity {
                key_name: name,
                key_code: code.code(),
                pressed: value != 0,
                action_summary: Some(binding.display_summary()),
            });
            return;
        }

        let _ = self.event_tx.send(DaemonEvent::KeyActivity {
            key_name: name.clone(),
            key_code: code.code(),
            pressed: value != 0,
            action_summary: Some(binding.display_summary()),
        });

        let should_fire = value == 1 || (value == 2 && binding.allow_repeat);
        if !should_fire {
            return;
        }

        match binding.action {
            Action::Disabled | Action::Passthrough => {}
            Action::TogglePassthrough => {
                self.set_passthrough(!self.passthrough).await;
            }
            Action::SwitchProfile { ref target } => {
                if let Some(next_name) = self.config.switch_profile(target) {
                    info!("Переключён профиль: {}", next_name);
                    self.vk.release_all_raw_keys().await;
                    let _ = self.config.save_atomic(&self.config_path);
                    self.sync_led();
                    if self.config.notify_on_profile_switch {
                        send_desktop_notification(
                            "Numpad++",
                            &format!("Активный профиль: {next_name}"),
                            "low",
                        );
                    }
                    self.broadcast_status();
                }
            }
            other => {
                info!("Клавиша {} -> {:?}", name, other);
                execute_action_async(other, Arc::clone(&self.vk));
            }
        }
    }

    async fn set_passthrough(&mut self, enabled: bool) {
        if !enabled {
            self.vk.release_all_raw_keys().await;
        }
        self.passthrough = enabled;
        self.sync_led();
        info!(
            "Режим Pass-through: {}",
            if enabled { "ВКЛ" } else { "ВЫКЛ" }
        );
        if self.config.notify_on_profile_switch {
            let msg = if enabled {
                "Включён режим обычного нампада (Pass-through)"
            } else {
                "Возврат в режим макросов"
            };
            send_desktop_notification("Numpad++", msg, "low");
        }
        self.broadcast_status();
    }

    async fn reload_config_from_disk(
        &mut self,
        safety_tx: &mpsc::Sender<SafetyTripReason>,
    ) -> Result<()> {
        let new_cfg = Config::load_or_default(&self.config_path)?;
        let device_changed = new_cfg.device != self.config.device
            || new_cfg.safety.mouse_swap_guard != self.config.safety.mouse_swap_guard;
        self.numlock_filter
            .set_window_ms(new_cfg.safety.auto_numlock_filter_ms);
        self.config = new_cfg;
        if device_changed {
            self.release_grab().await;
            self.safety_tripped = None;
            self.try_acquire_bound_device(safety_tx);
        } else {
            self.vk.release_all_raw_keys().await;
            self.sync_led();
        }
        self.broadcast_status();
        info!("Конфигурация перезагружена");
        Ok(())
    }

    async fn bind_device(
        &mut self,
        binding: DeviceBindingConfig,
        safety_tx: &mpsc::Sender<SafetyTripReason>,
    ) -> Result<()> {
        self.release_grab().await;
        self.safety_tripped = None;
        self.config.device = binding;
        self.config.save_atomic(&self.config_path)?;
        self.try_acquire_bound_device(safety_tx);
        self.broadcast_status();
        Ok(())
    }
}

fn spawn_hotplug_watcher(tx: mpsc::Sender<()>) -> Option<RecommendedWatcher> {
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
        if res.is_ok() {
            let _ = tx.try_send(());
        }
    })
    .ok()?;
    if watcher
        .watch(Path::new("/dev/input"), RecursiveMode::NonRecursive)
        .is_err()
    {
        return None;
    }
    Some(watcher)
}

fn print_devices_cli() {
    let groups = discover_devices();
    if groups.is_empty() {
        println!("Клавиатурные устройства /dev/input/event* не найдены (проверьте права доступа).");
        return;
    }
    println!("Обнаруженные физические USB/input устройства ({}):\n", groups.len());
    for g in groups {
        let badge = if g.likely_numpad {
            "[РЕКОМЕНДУЕТСЯ: НАМПАД]"
        } else if g.has_duplicate_chip {
            "[КЛОН ЧИПА]"
        } else {
            ""
        };
        println!("• {} ({})  VID:PID {} {}", g.name, g.usb_port, g.vid_pid_string(), badge);
        println!("  phys_prefix : {}", g.phys_prefix);
        println!(
            "  kbd         : {}",
            g.kbd_nodes
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        );
        if !g.mouse_nodes.is_empty() {
            println!(
                "  mouse guard : {}",
                g.mouse_nodes
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        if !g.consumer_nodes.is_empty() {
            println!(
                "  consumer    : {}",
                g.consumer_nodes
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        println!(
            "  urbnum      : {} | keys: {}/{} (numpad/total)",
            g.urbnum
                .map(|u| u.to_string())
                .unwrap_or_else(|| "n/a".into()),
            g.numpad_key_count,
            g.total_key_count
        );
        println!("  подсказка   : {}\n", g.hint_text);
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "numpadpp_daemon=info,numpadpp_core=info".into()),
        )
        .init();

    let mut args = std::env::args().skip(1);
    let mut config_path = default_config_path();
    let mut socket_path = default_socket_path();
    let mut cli_list = false;
    let mut cli_identify = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--list-devices" => cli_list = true,
            "--identify" => cli_identify = true,
            "--config" => {
                if let Some(p) = args.next() {
                    config_path = PathBuf::from(p);
                }
            }
            "--socket" => {
                if let Some(p) = args.next() {
                    socket_path = PathBuf::from(p);
                }
            }
            "--help" | "-h" => {
                println!(
                    "numpadpp-daemon — фоновый перехватчик нампада\n\n\
                     Флаги:\n\
                       --list-devices    Показать обнаруженные USB-устройства ввода и выйти\n\
                       --identify        Определить нампад по нажатию клавиши и выйти\n\
                       --config <PATH>   Путь к config.toml\n\
                       --socket <PATH>   Путь к Unix-сокету IPC"
                );
                return Ok(());
            }
            other => {
                warn!("Неизвестный аргумент: {other}");
            }
        }
    }

    if cli_list {
        print_devices_cli();
        return Ok(());
    }

    if cli_identify {
        println!("Нажмите любую клавишу на нампаде (таймаут 15 секунд)...");
        let (_tx, rx) = oneshot::channel();
        match run_press_to_identify(15, rx).await {
            Some(res) => {
                println!(
                    "Определено: {} | phys_prefix={} | VID:PID {:04x}:{:04x} | клавиша={} | активность мыши={}",
                    res.usb_port,
                    res.phys_prefix,
                    res.vendor_id,
                    res.product_id,
                    res.pressed_key,
                    res.sibling_mouse_activity_seen
                );
            }
            None => {
                println!("Устройство не определено (таймаут).");
            }
        }
        return Ok(());
    }

    let config = Config::load_or_default(&config_path)?;
    if !config_path.exists() {
        let _ = config.save_atomic(&config_path);
    }
    let vk = VirtualKeyboard::create()?;
    // Небольшая пауза, чтобы udev/libinput/Mutter зарегистрировал виртуальную клавиатуру
    tokio::time::sleep(Duration::from_millis(120)).await;

    let server = IpcServer::bind(socket_path)?;
    let (cmd_tx, mut cmd_rx) = mpsc::channel::<DaemonCommand>(64);
    let (event_tx, _) = broadcast::channel::<DaemonEvent>(128);
    let (safety_tx, mut safety_rx) = mpsc::channel::<SafetyTripReason>(8);
    let (hotplug_tx, mut hotplug_rx) = mpsc::channel::<()>(8);
    let (identify_done_tx, mut identify_done_rx) =
        mpsc::channel::<Option<numpadpp_core::ipc::IdentifyResult>>(4);

    let _watcher = spawn_hotplug_watcher(hotplug_tx);
    let server_event_tx = event_tx.clone();
    tokio::spawn(async move {
        server.run(cmd_tx, server_event_tx).await;
    });

    let mut app = DaemonApp::new(config_path, config, vk, event_tx);
    app.try_acquire_bound_device(&safety_tx);

    let mut sigterm = signal(SignalKind::terminate())?;
    let mut sigint = signal(SignalKind::interrupt())?;
    let mut sighup = signal(SignalKind::hangup())?;
    let mut rescan_tick = tokio::time::interval(Duration::from_secs(3));
    rescan_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    info!("numpadpp-daemon запущен");

    loop {
        let next_timer: Option<Instant> = [
            app.numlock_filter.pending_deadline(),
            app.key_capture_deadline,
            app.pending_grab_retry,
        ]
        .into_iter()
        .flatten()
        .min();

        tokio::select! {
            _ = sigterm.recv() => {
                info!("Получен SIGTERM — завершение работы");
                break;
            }
            _ = sigint.recv() => {
                info!("Получен SIGINT — завершение работы");
                break;
            }
            _ = sighup.recv() => {
                if let Err(err) = app.reload_config_from_disk(&safety_tx).await {
                    error!("Ошибка перезагрузки конфига по SIGHUP: {:#}", err);
                }
            }
            _ = async {
                match next_timer {
                    Some(deadline) => tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)).await,
                    None => std::future::pending().await,
                }
            } => {
                let now = Instant::now();
                if let Some(was_released) = app.numlock_filter.poll_expired(now) {
                    app.dispatch_key_event(KeyCode::KEY_NUMLOCK, 1).await;
                    if was_released {
                        app.dispatch_key_event(KeyCode::KEY_NUMLOCK, 0).await;
                    }
                }
                if let Some(cap_deadline) = app.key_capture_deadline
                    && now >= cap_deadline
                {
                    app.key_capture_deadline = None;
                    let _ = app.event_tx.send(DaemonEvent::KeyCaptureTimedOut);
                    app.broadcast_status();
                }
                if let Some(retry_at) = app.pending_grab_retry
                    && now >= retry_at
                {
                    app.pending_grab_retry = None;
                    app.try_acquire_bound_device(&safety_tx);
                }
            }
            Some(reason) = safety_rx.recv() => {
                app.trip_safety(reason).await;
            }
            Some(id_res) = identify_done_rx.recv() => {
                app.identify_cancel = None;
                match id_res {
                    Some(result) => {
                        let _ = app.event_tx.send(DaemonEvent::DeviceIdentified { result });
                    }
                    None => {
                        let _ = app.event_tx.send(DaemonEvent::IdentifyTimedOut);
                    }
                }
                // Если ранее уже было привязанное устройство — восстановим захват
                app.try_acquire_bound_device(&safety_tx);
                app.broadcast_status();
            }
            Some(_) = hotplug_rx.recv() => {
                tokio::time::sleep(Duration::from_millis(250)).await;
                while hotplug_rx.try_recv().is_ok() {}
                app.try_acquire_bound_device(&safety_tx);
            }
            _ = rescan_tick.tick() => {
                app.try_acquire_bound_device(&safety_tx);
            }
            grab_ev = async {
                match &mut app.active_grab {
                    Some(g) => g.next_event().await,
                    None => std::future::pending().await,
                }
            } => {
                match grab_ev {
                    GrabEvent::Kbd(Ok(input_ev)) => {
                        if let EventSummary::Key(_, code, value) = input_ev.destructure() {
                            app.handle_raw_key_event(code, value).await;
                        }
                    }
                    GrabEvent::Kbd(Err(err)) => {
                        warn!("Потеряно соединение с клавиатурой нампада: {}", err);
                        app.release_grab().await;
                        app.broadcast_status();
                    }
                    GrabEvent::Consumer(Ok(input_ev)) => {
                        if let EventSummary::Key(_, code, value) = input_ev.destructure() {
                            app.handle_raw_key_event(code, value).await;
                        }
                    }
                    GrabEvent::Consumer(Err(err)) => {
                        warn!("Consumer Control отключён: {}", err);
                        if let Some(ref mut g) = app.active_grab {
                            g.consumer_stream = None;
                        }
                    }
                }
            }
            Some(cmd) = cmd_rx.recv() => {
                let response = match cmd.request {
                    IpcRequest::GetStatus => IpcResponse::Status {
                        status: app.current_status(),
                    },
                    IpcRequest::SubscribeEvents => IpcResponse::Subscribed {
                        status: app.current_status(),
                    },
                    IpcRequest::ListDevices => IpcResponse::Devices {
                        devices: discover_devices(),
                    },
                    IpcRequest::StartIdentify { timeout_secs } => {
                        if let Some(cancel) = app.identify_cancel.take() {
                            let _ = cancel.send(());
                        }
                        app.release_grab().await;
                        let (cancel_tx, cancel_rx) = oneshot::channel();
                        app.identify_cancel = Some(cancel_tx);
                        let done_tx = identify_done_tx.clone();
                        tokio::spawn(async move {
                            let res = run_press_to_identify(timeout_secs, cancel_rx).await;
                            let _ = done_tx.send(res).await;
                        });
                        app.broadcast_status();
                        IpcResponse::Ok
                    }
                    IpcRequest::CancelIdentify => {
                        if let Some(cancel) = app.identify_cancel.take() {
                            let _ = cancel.send(());
                        }
                        app.try_acquire_bound_device(&safety_tx);
                        app.broadcast_status();
                        IpcResponse::Ok
                    }
                    IpcRequest::BindDevice { binding } => {
                        if let Some(cancel) = app.identify_cancel.take() {
                            let _ = cancel.send(());
                        }
                        match app.bind_device(binding, &safety_tx).await {
                            Ok(()) => IpcResponse::Status {
                                status: app.current_status(),
                            },
                            Err(err) => IpcResponse::Error {
                                message: format!("{err:#}"),
                            },
                        }
                    }
                    IpcRequest::UnbindDevice => {
                        app.release_grab().await;
                        app.safety_tripped = None;
                        app.config.device = DeviceBindingConfig::default();
                        let _ = app.config.save_atomic(&app.config_path);
                        app.broadcast_status();
                        IpcResponse::Status {
                            status: app.current_status(),
                        }
                    }
                    IpcRequest::StartKeyCapture { timeout_secs } => {
                        if app.active_grab.is_none() {
                            IpcResponse::Error {
                                message: "Нампад не подключён — сначала привяжите устройство".into(),
                            }
                        } else {
                            app.vk.release_all_raw_keys().await;
                            app.key_capture_deadline = Some(
                                Instant::now() + Duration::from_secs(timeout_secs.clamp(3, 30)),
                            );
                            app.broadcast_status();
                            IpcResponse::Ok
                        }
                    }
                    IpcRequest::CancelKeyCapture => {
                        app.key_capture_deadline = None;
                        app.broadcast_status();
                        IpcResponse::Ok
                    }
                    IpcRequest::ReloadConfig => match app.reload_config_from_disk(&safety_tx).await {
                        Ok(()) => IpcResponse::Status {
                            status: app.current_status(),
                        },
                        Err(err) => IpcResponse::Error {
                            message: format!("{err:#}"),
                        },
                    },
                    IpcRequest::SetActiveProfile { name } => {
                        if app
                            .config
                            .switch_profile(&numpadpp_core::config::ProfileTarget::Named {
                                name: name.clone(),
                            })
                            .is_some()
                        {
                            app.vk.release_all_raw_keys().await;
                            let _ = app.config.save_atomic(&app.config_path);
                            app.sync_led();
                            app.broadcast_status();
                            IpcResponse::Status {
                                status: app.current_status(),
                            }
                        } else {
                            IpcResponse::Error {
                                message: format!("Профиль '{name}' не найден"),
                            }
                        }
                    }
                    IpcRequest::SetPassthrough { enabled } => {
                        app.set_passthrough(enabled).await;
                        IpcResponse::Status {
                            status: app.current_status(),
                        }
                    }
                    IpcRequest::ResetSafetyGuard => {
                        app.safety_tripped = None;
                        app.try_acquire_bound_device(&safety_tx);
                        app.broadcast_status();
                        IpcResponse::Status {
                            status: app.current_status(),
                        }
                    }
                    IpcRequest::TestAction { action } => {
                        match action {
                            Action::SwitchProfile { ref target } => {
                                if app.config.switch_profile(target).is_some() {
                                    app.vk.release_all_raw_keys().await;
                                    let _ = app.config.save_atomic(&app.config_path);
                                    app.sync_led();
                                    app.broadcast_status();
                                }
                            }
                            Action::TogglePassthrough => {
                                app.set_passthrough(!app.passthrough).await;
                            }
                            other => execute_action_async(other, Arc::clone(&app.vk)),
                        }
                        IpcResponse::Ok
                    }
                };
                let _ = cmd.reply.send(response);
            }
        }
    }

    app.release_grab().await;
    info!("numpadpp-daemon корректно остановлен");
    Ok(())
}
