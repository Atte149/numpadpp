use serde::{Deserialize, Serialize};

use crate::config::{Action, DeviceBindingConfig};
use crate::device::PhysicalDeviceGroup;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum SafetyTripReason {
    SiblingMouseActivity { phys_prefix: String },
    NonNumpadKeyDetected { phys_prefix: String, key_name: String },
}

impl SafetyTripReason {
    pub fn human_description(&self) -> String {
        match self {
            SafetyTripReason::SiblingMouseActivity { phys_prefix } => format!(
                "На порту {phys_prefix} обнаружена активность мыши — вероятно, донглы поменяли портами. Захват снят для безопасности."
            ),
            SafetyTripReason::NonNumpadKeyDetected {
                phys_prefix,
                key_name,
            } => format!(
                "На порту {phys_prefix} нажата не-нампадная клавиша ({key_name}) — вероятно, захвачена основная клавиатура. Захват снят."
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum DaemonMode {
    Unbound,
    WaitingForDevice,
    Active,
    Passthrough,
    Identifying,
    CapturingKey,
    SafetyTripped { reason: SafetyTripReason },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonStatus {
    pub mode: DaemonMode,
    pub active_profile: String,
    pub profiles: Vec<String>,
    pub bound_device: Option<DeviceBindingConfig>,
    pub connected_usb_port: Option<String>,
    pub connected_kbd_node: Option<String>,
    pub passthrough: bool,
    pub grab_active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentifyResult {
    pub phys_prefix: String,
    pub usb_port: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub name: String,
    pub pressed_key: String,
    pub sibling_mouse_activity_seen: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum IpcRequest {
    GetStatus,
    ListDevices,
    StartIdentify { timeout_secs: u64 },
    CancelIdentify,
    BindDevice { binding: DeviceBindingConfig },
    UnbindDevice,
    StartKeyCapture { timeout_secs: u64 },
    CancelKeyCapture,
    ReloadConfig,
    SetActiveProfile { name: String },
    SetPassthrough { enabled: bool },
    ResetSafetyGuard,
    TestAction { action: Action },
    SubscribeEvents,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcResponse {
    Ok,
    Status { status: DaemonStatus },
    Devices { devices: Vec<PhysicalDeviceGroup> },
    Subscribed { status: DaemonStatus },
    Error { message: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum DaemonEvent {
    StatusChanged {
        status: DaemonStatus,
    },
    DeviceIdentified {
        result: IdentifyResult,
    },
    IdentifyTimedOut,
    KeyActivity {
        key_name: String,
        key_code: u16,
        pressed: bool,
        action_summary: Option<String>,
    },
    KeyCaptured {
        key_name: String,
        key_code: u16,
    },
    KeyCaptureTimedOut,
    SafetyTripped {
        reason: SafetyTripReason,
    },
}

/// Универсальная строка JSON-Lines, передаваемая от демона клиенту.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "frame", rename_all = "snake_case")]
pub enum ServerFrame {
    Response {
        id: u64,
        payload: IpcResponse,
    },
    Event {
        payload: DaemonEvent,
    },
}

/// Запрос клиента с корреляционным идентификатором.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientFrame {
    pub id: u64,
    pub request: IpcRequest,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipc_frames_json_roundtrip() {
        let req = ClientFrame {
            id: 42,
            request: IpcRequest::StartIdentify { timeout_secs: 15 },
        };
        let json = serde_json::to_string(&req).unwrap();
        let parsed: ClientFrame = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.id, 42);

        let ev = ServerFrame::Event {
            payload: DaemonEvent::SafetyTripped {
                reason: SafetyTripReason::SiblingMouseActivity {
                    phys_prefix: "usb-0000:00:14.0-1".into(),
                },
            },
        };
        let ev_json = serde_json::to_string(&ev).unwrap();
        let ev_parsed: ServerFrame = serde_json::from_str(&ev_json).unwrap();
        match ev_parsed {
            ServerFrame::Event {
                payload:
                    DaemonEvent::SafetyTripped {
                        reason: SafetyTripReason::SiblingMouseActivity { phys_prefix },
                    },
            } => assert_eq!(phys_prefix, "usb-0000:00:14.0-1"),
            other => panic!("unexpected frame: {other:?}"),
        }
    }
}
