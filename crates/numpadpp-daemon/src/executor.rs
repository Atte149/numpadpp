use anyhow::{Context, Result, anyhow};
use evdev::uinput::VirtualDevice;
use evdev::{AttributeSet, EventType, InputEvent, KeyCode};
use numpadpp_core::VIRTUAL_DEVICE_NAME;
use numpadpp_core::config::{Action, MacroStep};
use numpadpp_core::desktop::resolve_desktop_file;
use numpadpp_core::keycode::{parse_key_code, virtual_keyboard_key_codes};
use std::collections::HashSet;
use std::os::unix::process::CommandExt;
use std::process::Stdio;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::sync::Mutex;
use tracing::{debug, info, warn};

/// Отслеживает клавиши, оставленные нажатыми на виртуальной клавиатуре при raw/passthrough-пробросе.
#[derive(Debug, Default)]
pub struct RawKeyTracker {
    pressed: HashSet<KeyCode>,
}

impl RawKeyTracker {
    /// Обновляет состояние и возвращает `true`, если событие должно быть отправлено в uinput.
    pub fn apply_event(&mut self, code: KeyCode, value: i32) -> bool {
        match value {
            1 => self.pressed.insert(code),
            0 => self.pressed.remove(&code),
            2 => self.pressed.contains(&code),
            _ => false,
        }
    }

    pub fn is_pressed(&self, code: KeyCode) -> bool {
        self.pressed.contains(&code)
    }

    pub fn drain_all(&mut self) -> Vec<KeyCode> {
        self.pressed.drain().collect()
    }
}

pub struct VirtualKeyboard {
    device: Mutex<VirtualDevice>,
    pressed_raw_keys: StdMutex<RawKeyTracker>,
}

impl VirtualKeyboard {
    pub fn create() -> Result<Arc<Self>> {
        let mut keys = AttributeSet::<KeyCode>::new();
        for key in virtual_keyboard_key_codes() {
            keys.insert(key);
        }
        let device = VirtualDevice::builder()
            .context("Не удалось открыть /dev/uinput — проверьте права доступа и правило udev")?
            .name(VIRTUAL_DEVICE_NAME)
            .with_keys(&keys)
            .context("Не удалось зарегистрировать таблицу клавиш uinput")?
            .build()
            .context("Не удалось создать виртуальное устройство uinput")?;

        info!("Создано виртуальное устройство ввода: {}", VIRTUAL_DEVICE_NAME);
        Ok(Arc::new(Self {
            device: Mutex::new(device),
            pressed_raw_keys: StdMutex::new(RawKeyTracker::default()),
        }))
    }

    pub fn is_raw_key_pressed(&self, code: KeyCode) -> bool {
        self.pressed_raw_keys
            .lock()
            .map(|t| t.is_pressed(code))
            .unwrap_or(false)
    }

    pub async fn emit_raw_key(&self, code: KeyCode, value: i32) -> Result<()> {
        let mut dev = self.device.lock().await;
        let should_emit = self
            .pressed_raw_keys
            .lock()
            .map(|mut t| t.apply_event(code, value))
            .unwrap_or(true);
        if should_emit {
            dev.emit(&[InputEvent::new(EventType::KEY.0, code.code(), value)])?;
        }
        Ok(())
    }

    /// Гарантированно отпускает все клавиши, оставшиеся зажатыми при raw/passthrough-пробросе.
    pub async fn release_all_raw_keys(&self) {
        let mut dev = self.device.lock().await;
        let to_release = self
            .pressed_raw_keys
            .lock()
            .map(|mut t| t.drain_all())
            .unwrap_or_default();
        for code in to_release {
            debug!("Принудительное отпускание залипшей клавиши {:?}", code);
            let _ = dev.emit(&[InputEvent::new(EventType::KEY.0, code.code(), 0)]);
        }
    }
}

pub fn build_combo_key_events(keys: &[KeyCode]) -> (Vec<InputEvent>, Vec<InputEvent>) {
    let down: Vec<InputEvent> = keys
        .iter()
        .map(|k| InputEvent::new(EventType::KEY.0, k.code(), 1))
        .collect();
    let up: Vec<InputEvent> = keys
        .iter()
        .rev()
        .map(|k| InputEvent::new(EventType::KEY.0, k.code(), 0))
        .collect();
    (down, up)
}

pub fn resolve_key_list(names: &[String]) -> Result<Vec<KeyCode>> {
    let mut out = Vec::with_capacity(names.len());
    for name in names {
        let kc = parse_key_code(name)
            .ok_or_else(|| anyhow!("Неизвестный код клавиши: '{name}'"))?;
        out.push(kc);
    }
    Ok(out)
}

pub async fn execute_key_combo(vk: &VirtualKeyboard, keys: &[String], hold_ms: u64) -> Result<()> {
    let parsed = resolve_key_list(keys)?;
    if parsed.is_empty() {
        return Ok(());
    }
    let (down, up) = build_combo_key_events(&parsed);
    let mut dev = vk.device.lock().await;
    for ev in &down {
        dev.emit(&[*ev])?;
        tokio::time::sleep(Duration::from_millis(4)).await;
    }
    tokio::time::sleep(Duration::from_millis(hold_ms.clamp(5, 5000))).await;
    for ev in &up {
        dev.emit(&[*ev])?;
        tokio::time::sleep(Duration::from_millis(4)).await;
    }
    Ok(())
}

pub async fn execute_macro_sequence(vk: &VirtualKeyboard, steps: &[MacroStep]) -> Result<()> {
    let mut held_keys: Vec<KeyCode> = Vec::new();
    let mut dev = vk.device.lock().await;

    let run_result: Result<()> = async {
        for step in steps {
            match step {
                MacroStep::Combo { keys, hold_ms } => {
                    let parsed = resolve_key_list(keys)?;
                    if parsed.is_empty() {
                        continue;
                    }
                    let (down, up) = build_combo_key_events(&parsed);
                    for ev in &down {
                        dev.emit(&[*ev])?;
                        tokio::time::sleep(Duration::from_millis(4)).await;
                    }
                    tokio::time::sleep(Duration::from_millis((*hold_ms).clamp(5, 5000))).await;
                    for ev in &up {
                        dev.emit(&[*ev])?;
                        tokio::time::sleep(Duration::from_millis(4)).await;
                    }
                }
                MacroStep::KeyDown { key } => {
                    let kc = parse_key_code(key)
                        .ok_or_else(|| anyhow!("Неизвестный код клавиши: '{key}'"))?;
                    dev.emit(&[InputEvent::new(EventType::KEY.0, kc.code(), 1)])?;
                    if !held_keys.contains(&kc) {
                        held_keys.push(kc);
                    }
                }
                MacroStep::KeyUp { key } => {
                    let kc = parse_key_code(key)
                        .ok_or_else(|| anyhow!("Неизвестный код клавиши: '{key}'"))?;
                    dev.emit(&[InputEvent::new(EventType::KEY.0, kc.code(), 0)])?;
                    held_keys.retain(|k| *k != kc);
                }
                MacroStep::Delay { ms } => {
                    tokio::time::sleep(Duration::from_millis((*ms).min(30_000))).await;
                }
            }
        }
        Ok(())
    }
    .await;

    // Гарантированно отпускаем все зажатые клавиши, чтобы модификаторы никогда не залипли
    for kc in held_keys.into_iter().rev() {
        let _ = dev.emit(&[InputEvent::new(EventType::KEY.0, kc.code(), 0)]);
    }

    run_result
}

fn spawn_detached(mut cmd: std::process::Command) -> Result<()> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: setsid() async-signal-safe, отсоединяет дочерний процесс от демона
    unsafe {
        cmd.pre_exec(|| {
            if libc_setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn()?;
    // Фоновый поток забирает статус завершения, чтобы не плодить зомби-процессы
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

unsafe extern "C" {
    #[link_name = "setsid"]
    fn libc_setsid() -> i32;
}

pub fn launch_desktop_app(desktop_id: &str) -> Result<()> {
    if let Some(desktop_path) = resolve_desktop_file(desktop_id) {
        let mut cmd = std::process::Command::new("gio");
        cmd.arg("launch").arg(&desktop_path);
        debug!("Запуск приложения через gio launch {}", desktop_path.display());
        if spawn_detached(cmd).is_ok() {
            return Ok(());
        }
    }

    let clean_id = desktop_id.trim_end_matches(".desktop");
    let mut cmd = std::process::Command::new("gtk-launch");
    cmd.arg(clean_id);
    debug!("Запуск приложения через gtk-launch {}", clean_id);
    spawn_detached(cmd).with_context(|| format!("Не удалось запустить приложение '{desktop_id}'"))
}

pub fn run_shell_command(command: &str, workdir: Option<&str>) -> Result<()> {
    if command.trim().is_empty() {
        return Ok(());
    }
    let mut cmd = std::process::Command::new("/bin/sh");
    cmd.arg("-c").arg(command);
    if let Some(dir) = workdir
        && !dir.trim().is_empty()
    {
        cmd.current_dir(dir);
    }
    debug!("Запуск shell-команды: {}", command);
    spawn_detached(cmd).with_context(|| format!("Не удалось выполнить команду '{command}'"))
}

pub fn execute_action_async(action: Action, vk: Arc<VirtualKeyboard>) {
    tokio::spawn(async move {
        let res = match &action {
            Action::KeyCombo { keys, hold_ms } => execute_key_combo(&vk, keys, *hold_ms).await,
            Action::MacroSequence { steps } => execute_macro_sequence(&vk, steps).await,
            Action::LaunchApp { desktop_id, .. } => {
                let id = desktop_id.clone();
                tokio::task::spawn_blocking(move || launch_desktop_app(&id))
                    .await
                    .unwrap_or_else(|e| Err(anyhow!("join error: {e}")))
            }
            Action::ShellCommand { command, workdir } => {
                let c = command.clone();
                let w = workdir.clone();
                tokio::task::spawn_blocking(move || run_shell_command(&c, w.as_deref()))
                    .await
                    .unwrap_or_else(|e| Err(anyhow!("join error: {e}")))
            }
            Action::Disabled
            | Action::Passthrough
            | Action::SwitchProfile { .. }
            | Action::TogglePassthrough => Ok(()),
        };
        if let Err(err) = res {
            warn!("Ошибка выполнения действия {:?}: {:#}", action, err);
        }
    });
}

pub fn send_desktop_notification(summary: &str, body: &str, urgency: &str) {
    let mut cmd = std::process::Command::new("notify-send");
    cmd.arg("--app-name=Numpad++")
        .arg("--icon=io.github.numpadpp")
        .arg(format!("--urgency={urgency}"))
        .arg(summary)
        .arg(body);
    let _ = spawn_detached(cmd);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combo_presses_in_order_and_releases_in_reverse() {
        let keys = vec![KeyCode::KEY_LEFTCTRL, KeyCode::KEY_LEFTSHIFT, KeyCode::KEY_T];
        let (down, up) = build_combo_key_events(&keys);
        assert_eq!(down.len(), 3);
        assert_eq!(up.len(), 3);
        assert_eq!(down[0].code(), KeyCode::KEY_LEFTCTRL.code());
        assert_eq!(down[0].value(), 1);
        assert_eq!(down[2].code(), KeyCode::KEY_T.code());
        assert_eq!(down[2].value(), 1);
        assert_eq!(up[0].code(), KeyCode::KEY_T.code());
        assert_eq!(up[0].value(), 0);
        assert_eq!(up[2].code(), KeyCode::KEY_LEFTCTRL.code());
        assert_eq!(up[2].value(), 0);
    }

    #[test]
    fn resolve_key_list_rejects_invalid() {
        assert!(resolve_key_list(&["KEY_LEFTCTRL".into(), "KEY_C".into()]).is_ok());
        assert!(resolve_key_list(&["KEY_LEFTCTRL".into(), "UNKNOWN_XYZ".into()]).is_err());
    }

    #[test]
    fn raw_key_tracker_balances_press_repeat_release_and_drain() {
        let mut tracker = RawKeyTracker::default();
        // Орфанные repeat/release не должны уходить в uinput
        assert!(!tracker.apply_event(KeyCode::KEY_KP5, 2));
        assert!(!tracker.apply_event(KeyCode::KEY_KP5, 0));

        // Первое нажатие и повтор проходят, дубликат press подавляется
        assert!(tracker.apply_event(KeyCode::KEY_KP5, 1));
        assert!(!tracker.apply_event(KeyCode::KEY_KP5, 1));
        assert!(tracker.apply_event(KeyCode::KEY_KP5, 2));
        assert!(tracker.is_pressed(KeyCode::KEY_KP5));

        // Отпускание очищает состояние
        assert!(tracker.apply_event(KeyCode::KEY_KP5, 0));
        assert!(!tracker.is_pressed(KeyCode::KEY_KP5));
        assert!(!tracker.apply_event(KeyCode::KEY_KP5, 0));

        // drain_all отдаёт оставшиеся зажатые клавиши при сбросе режима
        assert!(tracker.apply_event(KeyCode::KEY_KP5, 1));
        assert!(tracker.apply_event(KeyCode::KEY_KP7, 1));
        let drained = tracker.drain_all();
        assert_eq!(drained.len(), 2);
        assert!(!tracker.is_pressed(KeyCode::KEY_KP5));
        assert!(!tracker.is_pressed(KeyCode::KEY_KP7));
    }
}
