use evdev::{Device, KeyCode, RelativeAxisCode};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use tracing::debug;

use crate::VIRTUAL_DEVICE_NAME;
use crate::config::DeviceBindingConfig;
use crate::keycode::NUMPAD_CORE_CODES;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputNodeRole {
    Keyboard,
    Mouse,
    ConsumerControl,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputEventNode {
    pub path: PathBuf,
    pub phys: String,
    pub name: String,
    pub role: InputNodeRole,
    pub numpad_key_count: usize,
    pub total_key_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhysicalDeviceGroup {
    /// Физический USB-префикс, например `usb-0000:00:14.0-1`.
    pub phys_prefix: String,
    /// Короткая метка порта, например `USB 1-1` или `USB 1-14`.
    pub usb_port: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub name: String,
    pub kbd_nodes: Vec<PathBuf>,
    pub mouse_nodes: Vec<PathBuf>,
    pub consumer_nodes: Vec<PathBuf>,
    /// Счётчик USB URB из sysfs (`urbnum`) — помогает отличить простаивающий нампад от активной клавомыши.
    pub urbnum: Option<u64>,
    pub numpad_key_count: usize,
    pub total_key_count: usize,
    /// Признак того, что устройство имеет клона с тем же VID:PID.
    pub has_duplicate_chip: bool,
    /// Эвристическая подсказка для UI (никогда не используется для слепого захвата).
    pub likely_numpad: bool,
    /// Причина эвристической подсказки для отображения пользователю.
    pub hint_text: String,
}

impl PhysicalDeviceGroup {
    pub fn vid_pid_string(&self) -> String {
        format!("{:04x}:{:04x}", self.vendor_id, self.product_id)
    }

    pub fn matches_binding(&self, binding: &DeviceBindingConfig) -> bool {
        let Some(ref target_phys) = binding.phys_prefix else {
            return false;
        };
        if self.phys_prefix != *target_phys {
            return false;
        }
        if let Some(vid) = binding.vendor_id
            && self.vendor_id != vid
        {
            return false;
        }
        if let Some(pid) = binding.product_id
            && self.product_id != pid
        {
            return false;
        }
        true
    }
}

/// Убирает хвостовой суффикс интерфейса `/input0`, `/input1`, ... из `EVIOCGPHYS`.
pub fn extract_phys_prefix(phys: &str) -> String {
    let trimmed = phys.trim();
    if let Some(idx) = trimmed.rfind("/input") {
        let suffix = &trimmed[idx + "/input".len()..];
        if !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()) {
            return trimmed[..idx].to_string();
        }
    }
    trimmed.to_string()
}

#[derive(Debug, Default, Clone)]
pub struct SysfsUsbMeta {
    pub urbnum: Option<u64>,
    pub busnum: Option<u32>,
    pub devpath: Option<String>,
}

impl SysfsUsbMeta {
    pub fn port_label(&self, phys_prefix: &str) -> String {
        if let (Some(bus), Some(dp)) = (self.busnum, &self.devpath) {
            return format!("USB {bus}-{dp}");
        }
        if let Some(after) = phys_prefix.strip_prefix("usb-") {
            return format!("USB {after}");
        }
        phys_prefix.to_string()
    }
}

pub fn read_sysfs_usb_metadata(event_path: &Path) -> SysfsUsbMeta {
    let Some(file_name) = event_path.file_name().and_then(|s| s.to_str()) else {
        return SysfsUsbMeta::default();
    };
    let sysfs_dev = PathBuf::from("/sys/class/input")
        .join(file_name)
        .join("device");
    let Ok(mut cur) = fs::canonicalize(sysfs_dev) else {
        return SysfsUsbMeta::default();
    };

    for _ in 0..8 {
        let urb_path = cur.join("urbnum");
        if urb_path.is_file() {
            let urbnum = fs::read_to_string(&urb_path)
                .ok()
                .and_then(|s| s.trim().parse::<u64>().ok());
            let busnum = fs::read_to_string(cur.join("busnum"))
                .ok()
                .and_then(|s| s.trim().parse::<u32>().ok());
            let devpath = fs::read_to_string(cur.join("devpath"))
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            return SysfsUsbMeta {
                urbnum,
                busnum,
                devpath,
            };
        }
        if !cur.pop() {
            break;
        }
    }

    SysfsUsbMeta::default()
}

pub fn classify_node(device: &Device) -> (InputNodeRole, usize, usize) {
    let has_rel_xy = device.supported_relative_axes().is_some_and(|axes| {
        axes.contains(RelativeAxisCode::REL_X) && axes.contains(RelativeAxisCode::REL_Y)
    });

    let (numpad_count, total_keys, has_alpha, has_consumer) = match device.supported_keys() {
        Some(keys) => {
            let np = NUMPAD_CORE_CODES
                .iter()
                .filter(|&&c| keys.contains(KeyCode::new(c)))
                .count();
            let total = keys.iter().count();
            let alpha = keys.contains(KeyCode::KEY_A) && keys.contains(KeyCode::KEY_Z);
            let consumer = keys.contains(KeyCode::KEY_CALC)
                || keys.contains(KeyCode::KEY_VOLUMEUP)
                || keys.contains(KeyCode::KEY_PLAYPAUSE);
            (np, total, alpha, consumer)
        }
        None => (0, 0, false, false),
    };

    if has_rel_xy {
        (InputNodeRole::Mouse, numpad_count, total_keys)
    } else if numpad_count >= 8 {
        (InputNodeRole::Keyboard, numpad_count, total_keys)
    } else if has_consumer && !has_alpha {
        (InputNodeRole::ConsumerControl, numpad_count, total_keys)
    } else {
        (InputNodeRole::Other, numpad_count, total_keys)
    }
}

/// Сканирует `/dev/input/event*` напрямую и группирует узлы по физическому USB-порту.
/// Не зависит от `/dev/input/by-id` и `/dev/input/by-path`, где одинаковые чипы дают коллизии симлинков.
pub fn discover_devices() -> Vec<PhysicalDeviceGroup> {
    let Ok(entries) = fs::read_dir("/dev/input") else {
        return Vec::new();
    };

    let mut event_paths: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.starts_with("event"))
        })
        .collect();

    event_paths.sort_by_key(|p| {
        p.file_name()
            .and_then(|s| s.to_str())
            .and_then(|n| n.strip_prefix("event"))
            .and_then(|num| num.parse::<u32>().ok())
            .unwrap_or(u32::MAX)
    });

    let mut groups: BTreeMap<(String, u16, u16), PhysicalDeviceGroup> = BTreeMap::new();

    for path in event_paths {
        let device = match Device::open(&path) {
            Ok(d) => d,
            Err(err) => {
                debug!("Пропуск {}: {}", path.display(), err);
                continue;
            }
        };

        let name = device.name().unwrap_or("Unknown").to_string();
        let id = device.input_id();

        // Никогда не включаем собственное виртуальное устройство uinput!
        if name == VIRTUAL_DEVICE_NAME || id.bus_type() == evdev::BusType::BUS_VIRTUAL {
            continue;
        }

        let phys_raw = device.physical_path().unwrap_or("").trim().to_string();
        if phys_raw.is_empty() {
            continue;
        }

        let (role, numpad_count, total_keys) = classify_node(&device);
        if role == InputNodeRole::Other {
            continue;
        }

        let phys_prefix = extract_phys_prefix(&phys_raw);
        let key = (phys_prefix.clone(), id.vendor(), id.product());
        let meta = read_sysfs_usb_metadata(&path);

        let entry = groups.entry(key).or_insert_with(|| PhysicalDeviceGroup {
            usb_port: meta.port_label(&phys_prefix),
            phys_prefix: phys_prefix.clone(),
            vendor_id: id.vendor(),
            product_id: id.product(),
            name: name.clone(),
            kbd_nodes: Vec::new(),
            mouse_nodes: Vec::new(),
            consumer_nodes: Vec::new(),
            urbnum: meta.urbnum,
            numpad_key_count: 0,
            total_key_count: 0,
            has_duplicate_chip: false,
            likely_numpad: false,
            hint_text: String::new(),
        });

        if entry.urbnum.is_none() {
            entry.urbnum = meta.urbnum;
        }

        match role {
            InputNodeRole::Keyboard => {
                entry.name = name;
                entry.kbd_nodes.push(path);
                entry.numpad_key_count = entry.numpad_key_count.max(numpad_count);
                entry.total_key_count = entry.total_key_count.max(total_keys);
            }
            InputNodeRole::Mouse => {
                entry.mouse_nodes.push(path);
            }
            InputNodeRole::ConsumerControl => {
                entry.consumer_nodes.push(path);
            }
            InputNodeRole::Other => {}
        }
    }

    let mut result: Vec<PhysicalDeviceGroup> = groups
        .into_values()
        .filter(|g| !g.kbd_nodes.is_empty())
        .collect();

    apply_heuristics(&mut result);
    result
}

pub fn apply_heuristics(groups: &mut [PhysicalDeviceGroup]) {
    let mut chip_counts: BTreeMap<(u16, u16), usize> = BTreeMap::new();
    for g in groups.iter() {
        *chip_counts.entry((g.vendor_id, g.product_id)).or_insert(0) += 1;
    }

    for g in groups.iter_mut() {
        g.has_duplicate_chip = chip_counts
            .get(&(g.vendor_id, g.product_id))
            .copied()
            .unwrap_or(0)
            > 1;
    }

    // Для групп с одинаковым VID:PID сравниваем urbnum (активность USB-ресивера)
    let mut max_urb_by_chip: BTreeMap<(u16, u16), u64> = BTreeMap::new();
    let mut min_urb_by_chip: BTreeMap<(u16, u16), u64> = BTreeMap::new();
    for g in groups.iter() {
        if let Some(u) = g.urbnum {
            let chip = (g.vendor_id, g.product_id);
            max_urb_by_chip
                .entry(chip)
                .and_modify(|v| *v = (*v).max(u))
                .or_insert(u);
            min_urb_by_chip
                .entry(chip)
                .and_modify(|v| *v = (*v).min(u))
                .or_insert(u);
        }
    }

    for g in groups.iter_mut() {
        let chip = (g.vendor_id, g.product_id);
        if g.has_duplicate_chip {
            let max_u = max_urb_by_chip.get(&chip).copied().unwrap_or(0);
            let min_u = min_urb_by_chip.get(&chip).copied().unwrap_or(0);
            if let Some(u) = g.urbnum {
                if max_u > min_u.saturating_mul(5).saturating_add(500) {
                    if u == min_u {
                        g.likely_numpad = true;
                        g.hint_text = format!(
                            "Одинаковый чип · низкая активность (URB: {u}) — вероятно нампад"
                        );
                    } else {
                        g.likely_numpad = false;
                        g.hint_text = format!(
                            "Одинаковый чип · высокая активность (URB: {u}) — вероятно клавомышь"
                        );
                    }
                } else {
                    g.hint_text = format!(
                        "Одинаковый чип (URB: {u}) — определите нажатием клавиши"
                    );
                }
            } else {
                g.hint_text = "Одинаковый чип — определите нажатием клавиши".to_string();
            }
        } else if g.total_key_count > 0 && g.total_key_count <= 45 {
            g.likely_numpad = true;
            g.hint_text = format!(
                "Выделенный нампад ({} клавиш)",
                g.total_key_count
            );
        } else if !g.mouse_nodes.is_empty() {
            g.hint_text = "Клавиатура + мышь (комбо-ресивер)".to_string();
        } else {
            g.hint_text = "Клавиатура".to_string();
        }
    }

    // Сортируем: сначала likely_numpad, затем по usb_port
    groups.sort_by(|a, b| {
        b.likely_numpad
            .cmp(&a.likely_numpad)
            .then_with(|| a.usb_port.cmp(&b.usb_port))
            .then_with(|| a.phys_prefix.cmp(&b.phys_prefix))
    });
}

pub fn find_bound_device(binding: &DeviceBindingConfig) -> Option<PhysicalDeviceGroup> {
    if !binding.is_bound() {
        return None;
    }
    discover_devices()
        .into_iter()
        .find(|g| g.matches_binding(binding))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phys_prefix_strips_input_suffix() {
        assert_eq!(
            extract_phys_prefix("usb-0000:00:14.0-1/input0"),
            "usb-0000:00:14.0-1"
        );
        assert_eq!(
            extract_phys_prefix("usb-0000:00:14.0-14/input1"),
            "usb-0000:00:14.0-14"
        );
        assert_eq!(
            extract_phys_prefix("usb-0000:00:14.0-1.2.3/input12"),
            "usb-0000:00:14.0-1.2.3"
        );
        assert_eq!(extract_phys_prefix("isa0060/serio0"), "isa0060/serio0");
    }

    #[test]
    fn heuristics_distinguish_duplicate_mosart_dongles_by_urbnum() {
        let mut groups = vec![
            PhysicalDeviceGroup {
                phys_prefix: "usb-0000:00:14.0-14".into(),
                usb_port: "USB 1-14".into(),
                vendor_id: 0x062a,
                product_id: 0x4101,
                name: "MOSART Semi. 2.4G Keyboard Mouse".into(),
                kbd_nodes: vec![PathBuf::from("/dev/input/event9")],
                mouse_nodes: vec![PathBuf::from("/dev/input/event10")],
                consumer_nodes: vec![PathBuf::from("/dev/input/event11")],
                urbnum: Some(516_000),
                numpad_key_count: 18,
                total_key_count: 120,
                has_duplicate_chip: false,
                likely_numpad: false,
                hint_text: String::new(),
            },
            PhysicalDeviceGroup {
                phys_prefix: "usb-0000:00:14.0-1".into(),
                usb_port: "USB 1-1".into(),
                vendor_id: 0x062a,
                product_id: 0x4101,
                name: "MOSART Semi. 2.4G Keyboard Mouse".into(),
                kbd_nodes: vec![PathBuf::from("/dev/input/event3")],
                mouse_nodes: vec![PathBuf::from("/dev/input/event4")],
                consumer_nodes: vec![PathBuf::from("/dev/input/event5")],
                urbnum: Some(30),
                numpad_key_count: 18,
                total_key_count: 120,
                has_duplicate_chip: false,
                likely_numpad: false,
                hint_text: String::new(),
            },
        ];

        apply_heuristics(&mut groups);
        assert_eq!(groups[0].phys_prefix, "usb-0000:00:14.0-1");
        assert!(groups[0].likely_numpad);
        assert!(groups[0].has_duplicate_chip);
        assert_eq!(groups[1].phys_prefix, "usb-0000:00:14.0-14");
        assert!(!groups[1].likely_numpad);
    }

    #[test]
    fn binding_matches_strictly_by_phys_and_vid_pid() {
        let group = PhysicalDeviceGroup {
            phys_prefix: "usb-0000:00:14.0-1".into(),
            usb_port: "USB 1-1".into(),
            vendor_id: 0x062a,
            product_id: 0x4101,
            name: "MOSART".into(),
            kbd_nodes: vec![PathBuf::from("/dev/input/event3")],
            mouse_nodes: vec![],
            consumer_nodes: vec![],
            urbnum: Some(30),
            numpad_key_count: 18,
            total_key_count: 120,
            has_duplicate_chip: true,
            likely_numpad: true,
            hint_text: String::new(),
        };
        let good = DeviceBindingConfig {
            phys_prefix: Some("usb-0000:00:14.0-1".into()),
            vendor_id: Some(0x062a),
            product_id: Some(0x4101),
            name_hint: None,
            grab_consumer_control: false,
        };
        let wrong_port = DeviceBindingConfig {
            phys_prefix: Some("usb-0000:00:14.0-14".into()),
            ..good.clone()
        };
        let wrong_pid = DeviceBindingConfig {
            product_id: Some(0x9999),
            ..good.clone()
        };
        assert!(group.matches_binding(&good));
        assert!(!group.matches_binding(&wrong_port));
        assert!(!group.matches_binding(&wrong_pid));
    }
}
