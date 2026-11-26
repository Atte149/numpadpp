use evdev::{Device, EventSummary, KeyCode};
use numpadpp_core::device::{PhysicalDeviceGroup, discover_devices};
use numpadpp_core::ipc::IdentifyResult;
use numpadpp_core::keycode::key_name;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;
use tracing::{debug, info};

use crate::safety::is_mouse_activity_event;

/// Интерактивный режим «Нажмите любую клавишу на нампаде».
/// Открывает все клавиатуры БЕЗ `EVIOCGRAB` и возвращает физический порт первого нажатия.
pub async fn run_press_to_identify(
    timeout_secs: u64,
    mut cancel_rx: oneshot::Receiver<()>,
) -> Option<IdentifyResult> {
    let groups = discover_devices();
    if groups.is_empty() {
        return None;
    }

    let mouse_seen: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));
    let (hit_tx, mut hit_rx) = mpsc::channel::<(PhysicalDeviceGroup, KeyCode)>(4);
    let mut tasks = JoinSet::new();

    for group in groups {
        // Пассивно отмечаем активность мыши во время идентификации
        for mouse_path in group.mouse_nodes.clone() {
            let phys = group.phys_prefix.clone();
            let seen = Arc::clone(&mouse_seen);
            tasks.spawn(async move {
                let Ok(dev) = Device::open(&mouse_path) else {
                    return;
                };
                let Ok(mut stream) = dev.into_event_stream() else {
                    return;
                };
                while let Ok(ev) = stream.next_event().await {
                    if is_mouse_activity_event(&ev) {
                        if let Ok(mut guard) = seen.lock() {
                            guard.insert(phys.clone());
                        }
                    }
                }
            });
        }

        // Слушаем все клавиатурные (и consumer) узлы БЕЗ захвата
        let mut key_nodes = group.kbd_nodes.clone();
        key_nodes.extend(group.consumer_nodes.clone());
        for kbd_path in key_nodes {
            let group_clone = group.clone();
            let tx = hit_tx.clone();
            tasks.spawn(async move {
                let Ok(dev) = Device::open(&kbd_path) else {
                    debug!("Identify: не удалось открыть {}", kbd_path.display());
                    return;
                };
                let Ok(mut stream) = dev.into_event_stream() else {
                    return;
                };
                while let Ok(ev) = stream.next_event().await {
                    if let EventSummary::Key(_, code, 1) = ev.destructure() {
                        // Ждём отпускания клавиши до возврата результата, чтобы libinput/композитор
                        // успел получить KEY_UP до повторного EVIOCGRAB со стороны демона.
                        let _ = tokio::time::timeout(Duration::from_millis(800), async {
                            while let Ok(rel_ev) = stream.next_event().await {
                                if let EventSummary::Key(_, rel_code, 0) = rel_ev.destructure()
                                    && rel_code == code
                                {
                                    break;
                                }
                            }
                        })
                        .await;
                        let _ = tx.send((group_clone.clone(), code)).await;
                        break;
                    }
                }
            });
        }
    }

    drop(hit_tx);

    let timeout = tokio::time::sleep(Duration::from_secs(timeout_secs.clamp(3, 60)));
    tokio::pin!(timeout);

    let result = tokio::select! {
        _ = &mut cancel_rx => {
            info!("Интерактивная идентификация отменена");
            None
        }
        _ = &mut timeout => {
            info!("Таймаут интерактивной идентификации ({}с)", timeout_secs);
            None
        }
        hit = hit_rx.recv() => {
            hit.map(|(group, code)| {
                let sibling_mouse = mouse_seen
                    .lock()
                    .map(|s| s.contains(&group.phys_prefix))
                    .unwrap_or(false);
                let res = IdentifyResult {
                    phys_prefix: group.phys_prefix,
                    usb_port: group.usb_port,
                    vendor_id: group.vendor_id,
                    product_id: group.product_id,
                    name: group.name,
                    pressed_key: key_name(code),
                    sibling_mouse_activity_seen: sibling_mouse,
                };
                info!(
                    "Идентифицировано устройство: {} ({}, клавиша {})",
                    res.usb_port, res.phys_prefix, res.pressed_key
                );
                res
            })
        }
    };

    tasks.abort_all();
    result
}
