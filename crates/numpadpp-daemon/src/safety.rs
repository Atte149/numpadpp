use evdev::{Device, EventSummary, InputEvent, KeyCode, RelativeAxisCode};
use numpadpp_core::ipc::SafetyTripReason;
use numpadpp_core::keycode::is_non_numpad_guard_key;
use std::path::PathBuf;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use tracing::{debug, warn};

/// Проверяет, свидетельствует ли событие о реальной активности мыши.
pub fn is_mouse_activity_event(ev: &InputEvent) -> bool {
    match ev.destructure() {
        EventSummary::RelativeAxis(_, axis, value) => {
            value != 0
                && matches!(
                    axis,
                    RelativeAxisCode::REL_X
                        | RelativeAxisCode::REL_Y
                        | RelativeAxisCode::REL_WHEEL
                        | RelativeAxisCode::REL_HWHEEL
                        | RelativeAxisCode::REL_WHEEL_HI_RES
                        | RelativeAxisCode::REL_HWHEEL_HI_RES
                )
        }
        EventSummary::Key(_, key, value) => {
            value == 1
                && matches!(
                    key,
                    KeyCode::BTN_LEFT
                        | KeyCode::BTN_RIGHT
                        | KeyCode::BTN_MIDDLE
                        | KeyCode::BTN_SIDE
                        | KeyCode::BTN_EXTRA
                )
        }
        _ => false,
    }
}

/// Проверяет, должна ли клавиша вызвать срабатывание Non-Numpad Key Guard.
pub fn should_trip_non_numpad_guard(
    code: u16,
    is_explicitly_bound: bool,
    guard_enabled: bool,
) -> bool {
    guard_enabled && !is_explicitly_bound && is_non_numpad_guard_key(code)
}

/// Пассивно (БЕЗ EVIOCGRAB!) отслеживает парные мышиные интерфейсы того же `phys_prefix`.
/// При первом движении/клике немедленно шлёт `SafetyTripReason::SiblingMouseActivity`.
pub fn spawn_sibling_mouse_sentinel(
    mouse_nodes: Vec<PathBuf>,
    phys_prefix: String,
    trip_tx: mpsc::Sender<SafetyTripReason>,
    mut stop_rx: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        if mouse_nodes.is_empty() {
            return;
        }
        let mut tasks = JoinSet::new();

        for path in mouse_nodes {
            let phys = phys_prefix.clone();
            let tx = trip_tx.clone();
            let mut stop = stop_rx.clone();

            tasks.spawn(async move {
                let device = match Device::open(&path) {
                    Ok(d) => d,
                    Err(err) => {
                        debug!("Mouse sentinel: не удалось открыть {}: {}", path.display(), err);
                        return;
                    }
                };
                let mut stream = match device.into_event_stream() {
                    Ok(s) => s,
                    Err(err) => {
                        debug!("Mouse sentinel: stream error {}: {}", path.display(), err);
                        return;
                    }
                };
                debug!("Mouse sentinel запущен на {} ({})", path.display(), phys);

                loop {
                    tokio::select! {
                        biased;
                        _ = stop.changed() => {
                            if *stop.borrow() {
                                break;
                            }
                        }
                        ev = stream.next_event() => {
                            match ev {
                                Ok(input_ev) => {
                                    if is_mouse_activity_event(&input_ev) {
                                        warn!(
                                            "ZERO-LOCKOUT: обнаружена активность мыши на {} (порт {})!",
                                            path.display(),
                                            phys
                                        );
                                        let _ = tx.send(SafetyTripReason::SiblingMouseActivity {
                                            phys_prefix: phys.clone(),
                                        }).await;
                                        break;
                                    }
                                }
                                Err(err) => {
                                    debug!("Mouse sentinel завершён на {}: {}", path.display(), err);
                                    break;
                                }
                            }
                        }
                    }
                }
            });
        }

        tokio::select! {
            _ = stop_rx.changed() => {
                tasks.abort_all();
            }
            _ = async {
                while tasks.join_next().await.is_some() {}
            } => {}
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use evdev::EventType;

    #[test]
    fn mouse_activity_detects_rel_and_buttons() {
        let rel_x = InputEvent::new(EventType::RELATIVE.0, RelativeAxisCode::REL_X.0, 5);
        let rel_zero = InputEvent::new(EventType::RELATIVE.0, RelativeAxisCode::REL_X.0, 0);
        let btn_left = InputEvent::new(EventType::KEY.0, KeyCode::BTN_LEFT.code(), 1);
        let key_kp5 = InputEvent::new(EventType::KEY.0, KeyCode::KEY_KP5.code(), 1);

        assert!(is_mouse_activity_event(&rel_x));
        assert!(!is_mouse_activity_event(&rel_zero));
        assert!(is_mouse_activity_event(&btn_left));
        assert!(!is_mouse_activity_event(&key_kp5));
    }

    #[test]
    fn non_numpad_guard_respects_bound_keys_and_toggle() {
        assert!(should_trip_non_numpad_guard(KeyCode::KEY_A.code(), false, true));
        assert!(!should_trip_non_numpad_guard(KeyCode::KEY_A.code(), true, true));
        assert!(!should_trip_non_numpad_guard(KeyCode::KEY_A.code(), false, false));
        assert!(!should_trip_non_numpad_guard(KeyCode::KEY_KP7.code(), false, true));
        assert!(!should_trip_non_numpad_guard(KeyCode::KEY_BACKSPACE.code(), false, true));
    }
}
