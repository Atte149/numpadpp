use evdev::KeyCode;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyLayoutSlot {
    pub key_name: &'static str,
    pub code: u16,
    pub cap_label: &'static str,
    pub col: i32,
    pub row: i32,
    pub col_span: i32,
    pub row_span: i32,
}

/// Стандартная 18-клавишная раскладка беспроводного нампада (4x5).
pub const STANDARD_18_KEY_LAYOUT: &[KeyLayoutSlot] = &[
    // Ряд 0
    KeyLayoutSlot { key_name: "KEY_NUMLOCK",    code: 69, cap_label: "Num", col: 0, row: 0, col_span: 1, row_span: 1 },
    KeyLayoutSlot { key_name: "KEY_KPSLASH",    code: 98, cap_label: "/",   col: 1, row: 0, col_span: 1, row_span: 1 },
    KeyLayoutSlot { key_name: "KEY_KPASTERISK", code: 55, cap_label: "*",   col: 2, row: 0, col_span: 1, row_span: 1 },
    KeyLayoutSlot { key_name: "KEY_BACKSPACE",  code: 14, cap_label: "⌫",   col: 3, row: 0, col_span: 1, row_span: 1 },
    // Ряд 1
    KeyLayoutSlot { key_name: "KEY_KP7",        code: 71, cap_label: "7",   col: 0, row: 1, col_span: 1, row_span: 1 },
    KeyLayoutSlot { key_name: "KEY_KP8",        code: 72, cap_label: "8",   col: 1, row: 1, col_span: 1, row_span: 1 },
    KeyLayoutSlot { key_name: "KEY_KP9",        code: 73, cap_label: "9",   col: 2, row: 1, col_span: 1, row_span: 1 },
    KeyLayoutSlot { key_name: "KEY_KPMINUS",    code: 74, cap_label: "−",   col: 3, row: 1, col_span: 1, row_span: 1 },
    // Ряд 2
    KeyLayoutSlot { key_name: "KEY_KP4",        code: 75, cap_label: "4",   col: 0, row: 2, col_span: 1, row_span: 1 },
    KeyLayoutSlot { key_name: "KEY_KP5",        code: 76, cap_label: "5",   col: 1, row: 2, col_span: 1, row_span: 1 },
    KeyLayoutSlot { key_name: "KEY_KP6",        code: 77, cap_label: "6",   col: 2, row: 2, col_span: 1, row_span: 1 },
    KeyLayoutSlot { key_name: "KEY_KPPLUS",     code: 78, cap_label: "+",   col: 3, row: 2, col_span: 1, row_span: 1 },
    // Ряд 3
    KeyLayoutSlot { key_name: "KEY_KP1",        code: 79, cap_label: "1",   col: 0, row: 3, col_span: 1, row_span: 1 },
    KeyLayoutSlot { key_name: "KEY_KP2",        code: 80, cap_label: "2",   col: 1, row: 3, col_span: 1, row_span: 1 },
    KeyLayoutSlot { key_name: "KEY_KP3",        code: 81, cap_label: "3",   col: 2, row: 3, col_span: 1, row_span: 1 },
    KeyLayoutSlot { key_name: "KEY_KPENTER",    code: 96, cap_label: "↵",   col: 3, row: 3, col_span: 1, row_span: 2 },
    // Ряд 4
    KeyLayoutSlot { key_name: "KEY_KP0",        code: 82, cap_label: "0",   col: 0, row: 4, col_span: 2, row_span: 1 },
    KeyLayoutSlot { key_name: "KEY_KPDOT",      code: 83, cap_label: ".",   col: 2, row: 4, col_span: 1, row_span: 1 },
];

pub const NUMPAD_CORE_CODES: &[u16] = &[
    69, 98, 55, 14, 71, 72, 73, 74, 75, 76, 77, 78, 79, 80, 81, 96, 82, 83,
];

/// Коды клавиш, которые может отправить любой нампад (включая расширенные модели и режим NumLock OFF).
pub const ALLOWED_NUMPAD_CODES: &[u16] = &[
    1,   // KEY_ESC
    13,  // KEY_EQUAL
    14,  // KEY_BACKSPACE
    15,  // KEY_TAB
    28,  // KEY_ENTER
    55,  // KEY_KPASTERISK
    69,  // KEY_NUMLOCK
    71,  // KEY_KP7
    72,  // KEY_KP8
    73,  // KEY_KP9
    74,  // KEY_KPMINUS
    75,  // KEY_KP4
    76,  // KEY_KP5
    77,  // KEY_KP6
    78,  // KEY_KPPLUS
    79,  // KEY_KP1
    80,  // KEY_KP2
    81,  // KEY_KP3
    82,  // KEY_KP0
    83,  // KEY_KPDOT
    96,  // KEY_KPENTER
    98,  // KEY_KPSLASH
    102, // KEY_HOME (NumLock OFF 7)
    103, // KEY_UP (NumLock OFF 8)
    104, // KEY_PAGEUP (NumLock OFF 9)
    105, // KEY_LEFT (NumLock OFF 4)
    106, // KEY_RIGHT (NumLock OFF 6)
    107, // KEY_END (NumLock OFF 1)
    108, // KEY_DOWN (NumLock OFF 2)
    109, // KEY_PAGEDOWN (NumLock OFF 3)
    110, // KEY_INSERT (NumLock OFF 0)
    111, // KEY_DELETE (NumLock OFF .)
    117, // KEY_KPEQUAL
    118, // KEY_KPPLUSMINUS
    121, // KEY_KPCOMMA
    140, // KEY_CALC
    179, // KEY_KPLEFTPAREN
    180, // KEY_KPRIGHTPAREN
];

/// Клавиши, характерные для полноразмерной клавиатуры (используются Zero-Lockout Guard).
pub fn is_non_numpad_guard_key(code: u16) -> bool {
    if ALLOWED_NUMPAD_CODES.contains(&code) {
        return false;
    }
    matches!(
        code,
        // Ряд цифр 1..0 и минус
        2..=12
        // Буквы Q..P, [ ]
        | 16..=27
        // Left Ctrl
        | 29
        // Буквы A..L, ; ' `
        | 30..=41
        // Left Shift, \, буквы Z..M, , . /
        | 42..=53
        // Right Shift, Left Alt, Space, CapsLock
        | 54 | 56..=58
        // F1..F10
        | 59..=68
        // F11, F12
        | 87..=88
        // Right Ctrl, Right Alt, Super
        | 97 | 100 | 125 | 126
    )
}

pub fn is_in_standard_18_layout(key_name: &str) -> bool {
    STANDARD_18_KEY_LAYOUT
        .iter()
        .any(|slot| slot.key_name == key_name)
}

pub fn is_kp_key(code: KeyCode) -> bool {
    matches!(
        code.code(),
        55 | 71..=83 | 96 | 98 | 117 | 118 | 121 | 179 | 180
    )
}

/// Каноничное имя Linux keycode, например `"KEY_KP7"`.
pub fn key_name(code: KeyCode) -> String {
    format!("{code:?}")
}

/// Разбирает каноничное имя (`"KEY_LEFTCTRL"`) или короткий алиас (`"Ctrl"`, `"A"`, `"KP7"`).
pub fn parse_key_code(input: &str) -> Option<KeyCode> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(kc) = KeyCode::from_str(trimmed) {
        return Some(kc);
    }
    let upper = trimmed.to_ascii_uppercase();
    if let Ok(kc) = KeyCode::from_str(&upper) {
        return Some(kc);
    }
    let aliased = match upper.as_str() {
        "CTRL" | "CONTROL" | "LCTRL" => "KEY_LEFTCTRL",
        "RCTRL" => "KEY_RIGHTCTRL",
        "SHIFT" | "LSHIFT" => "KEY_LEFTSHIFT",
        "RSHIFT" => "KEY_RIGHTSHIFT",
        "ALT" | "LALT" => "KEY_LEFTALT",
        "RALT" | "ALTGR" => "KEY_RIGHTALT",
        "SUPER" | "META" | "WIN" | "LSUPER" | "LMETA" => "KEY_LEFTMETA",
        "RSUPER" | "RMETA" => "KEY_RIGHTMETA",
        "RETURN" => "KEY_ENTER",
        "DEL" => "KEY_DELETE",
        "INS" => "KEY_INSERT",
        "PGUP" => "KEY_PAGEUP",
        "PGDN" => "KEY_PAGEDOWN",
        "PRTSC" | "PRINTSCREEN" => "KEY_SYSRQ",
        _ => {
            let prefixed = if upper.starts_with("KEY_") || upper.starts_with("BTN_") {
                upper
            } else {
                format!("KEY_{upper}")
            };
            return KeyCode::from_str(&prefixed).ok();
        }
    };
    KeyCode::from_str(aliased).ok()
}

/// Человекочитаемое обозначение клавиши для UI.
pub fn human_key_label(name: &str) -> String {
    match name {
        "KEY_LEFTCTRL" => "Ctrl".into(),
        "KEY_RIGHTCTRL" => "RCtrl".into(),
        "KEY_LEFTSHIFT" => "Shift".into(),
        "KEY_RIGHTSHIFT" => "RShift".into(),
        "KEY_LEFTALT" => "Alt".into(),
        "KEY_RIGHTALT" => "AltGr".into(),
        "KEY_LEFTMETA" => "Super".into(),
        "KEY_RIGHTMETA" => "RSuper".into(),
        "KEY_NUMLOCK" => "NumLock".into(),
        "KEY_KPSLASH" => "Num /".into(),
        "KEY_KPASTERISK" => "Num *".into(),
        "KEY_KPMINUS" => "Num -".into(),
        "KEY_KPPLUS" => "Num +".into(),
        "KEY_KPENTER" => "Num Enter".into(),
        "KEY_KPDOT" => "Num .".into(),
        "KEY_BACKSPACE" => "Backspace".into(),
        "KEY_ENTER" => "Enter".into(),
        "KEY_SPACE" => "Space".into(),
        "KEY_ESC" => "Esc".into(),
        "KEY_TAB" => "Tab".into(),
        "KEY_DELETE" => "Delete".into(),
        "KEY_INSERT" => "Insert".into(),
        "KEY_PAGEUP" => "PgUp".into(),
        "KEY_PAGEDOWN" => "PgDn".into(),
        "KEY_VOLUMEUP" => "Громкость +".into(),
        "KEY_VOLUMEDOWN" => "Громкость −".into(),
        "KEY_MUTE" => "Без звука".into(),
        "KEY_MICMUTE" => "Микрофон".into(),
        "KEY_PLAYPAUSE" => "Пауза/Пуск".into(),
        "KEY_NEXTSONG" => "След. трек".into(),
        "KEY_PREVIOUSSONG" => "Пред. трек".into(),
        "KEY_STOPCD" => "Стоп".into(),
        "KEY_BRIGHTNESSUP" => "Яркость +".into(),
        "KEY_BRIGHTNESSDOWN" => "Яркость −".into(),
        "KEY_SYSRQ" => "PrintScreen".into(),
        "KEY_CALC" => "Калькулятор".into(),
        other => {
            if let Some(rest) = other.strip_prefix("KEY_KP") {
                format!("Num {rest}")
            } else if let Some(rest) = other.strip_prefix("KEY_") {
                rest.to_string()
            } else {
                other.to_string()
            }
        }
    }
}

pub fn format_combo(keys: &[String]) -> String {
    keys.iter()
        .map(|k| human_key_label(k))
        .collect::<Vec<_>>()
        .join(" + ")
}

#[derive(Debug, Clone, Copy)]
pub struct KeyCatalogEntry {
    pub name: &'static str,
    pub display: &'static str,
    pub category: &'static str,
}

/// Каталог клавиш для выпадающих списков в редакторе комбинаций и макросов.
pub const KEY_CATALOG: &[KeyCatalogEntry] = &[
    // Буквы
    KeyCatalogEntry { name: "KEY_A", display: "A", category: "Буквы" },
    KeyCatalogEntry { name: "KEY_B", display: "B", category: "Буквы" },
    KeyCatalogEntry { name: "KEY_C", display: "C", category: "Буквы" },
    KeyCatalogEntry { name: "KEY_D", display: "D", category: "Буквы" },
    KeyCatalogEntry { name: "KEY_E", display: "E", category: "Буквы" },
    KeyCatalogEntry { name: "KEY_F", display: "F", category: "Буквы" },
    KeyCatalogEntry { name: "KEY_G", display: "G", category: "Буквы" },
    KeyCatalogEntry { name: "KEY_H", display: "H", category: "Буквы" },
    KeyCatalogEntry { name: "KEY_I", display: "I", category: "Буквы" },
    KeyCatalogEntry { name: "KEY_J", display: "J", category: "Буквы" },
    KeyCatalogEntry { name: "KEY_K", display: "K", category: "Буквы" },
    KeyCatalogEntry { name: "KEY_L", display: "L", category: "Буквы" },
    KeyCatalogEntry { name: "KEY_M", display: "M", category: "Буквы" },
    KeyCatalogEntry { name: "KEY_N", display: "N", category: "Буквы" },
    KeyCatalogEntry { name: "KEY_O", display: "O", category: "Буквы" },
    KeyCatalogEntry { name: "KEY_P", display: "P", category: "Буквы" },
    KeyCatalogEntry { name: "KEY_Q", display: "Q", category: "Буквы" },
    KeyCatalogEntry { name: "KEY_R", display: "R", category: "Буквы" },
    KeyCatalogEntry { name: "KEY_S", display: "S", category: "Буквы" },
    KeyCatalogEntry { name: "KEY_T", display: "T", category: "Буквы" },
    KeyCatalogEntry { name: "KEY_U", display: "U", category: "Буквы" },
    KeyCatalogEntry { name: "KEY_V", display: "V", category: "Буквы" },
    KeyCatalogEntry { name: "KEY_W", display: "W", category: "Буквы" },
    KeyCatalogEntry { name: "KEY_X", display: "X", category: "Буквы" },
    KeyCatalogEntry { name: "KEY_Y", display: "Y", category: "Буквы" },
    KeyCatalogEntry { name: "KEY_Z", display: "Z", category: "Буквы" },
    // Цифры и символы
    KeyCatalogEntry { name: "KEY_0", display: "0", category: "Цифры" },
    KeyCatalogEntry { name: "KEY_1", display: "1", category: "Цифры" },
    KeyCatalogEntry { name: "KEY_2", display: "2", category: "Цифры" },
    KeyCatalogEntry { name: "KEY_3", display: "3", category: "Цифры" },
    KeyCatalogEntry { name: "KEY_4", display: "4", category: "Цифры" },
    KeyCatalogEntry { name: "KEY_5", display: "5", category: "Цифры" },
    KeyCatalogEntry { name: "KEY_6", display: "6", category: "Цифры" },
    KeyCatalogEntry { name: "KEY_7", display: "7", category: "Цифры" },
    KeyCatalogEntry { name: "KEY_8", display: "8", category: "Цифры" },
    KeyCatalogEntry { name: "KEY_9", display: "9", category: "Цифры" },
    KeyCatalogEntry { name: "KEY_MINUS", display: "-", category: "Символы" },
    KeyCatalogEntry { name: "KEY_EQUAL", display: "=", category: "Символы" },
    KeyCatalogEntry { name: "KEY_LEFTBRACE", display: "[", category: "Символы" },
    KeyCatalogEntry { name: "KEY_RIGHTBRACE", display: "]", category: "Символы" },
    KeyCatalogEntry { name: "KEY_SEMICOLON", display: ";", category: "Символы" },
    KeyCatalogEntry { name: "KEY_APOSTROPHE", display: "'", category: "Символы" },
    KeyCatalogEntry { name: "KEY_GRAVE", display: "`", category: "Символы" },
    KeyCatalogEntry { name: "KEY_BACKSLASH", display: "\\", category: "Символы" },
    KeyCatalogEntry { name: "KEY_COMMA", display: ",", category: "Символы" },
    KeyCatalogEntry { name: "KEY_DOT", display: ".", category: "Символы" },
    KeyCatalogEntry { name: "KEY_SLASH", display: "/", category: "Символы" },
    // Управление и навигация
    KeyCatalogEntry { name: "KEY_ENTER", display: "Enter", category: "Управление" },
    KeyCatalogEntry { name: "KEY_SPACE", display: "Space", category: "Управление" },
    KeyCatalogEntry { name: "KEY_TAB", display: "Tab", category: "Управление" },
    KeyCatalogEntry { name: "KEY_BACKSPACE", display: "Backspace", category: "Управление" },
    KeyCatalogEntry { name: "KEY_ESC", display: "Esc", category: "Управление" },
    KeyCatalogEntry { name: "KEY_DELETE", display: "Delete", category: "Управление" },
    KeyCatalogEntry { name: "KEY_INSERT", display: "Insert", category: "Управление" },
    KeyCatalogEntry { name: "KEY_UP", display: "↑ Up", category: "Навигация" },
    KeyCatalogEntry { name: "KEY_DOWN", display: "↓ Down", category: "Навигация" },
    KeyCatalogEntry { name: "KEY_LEFT", display: "← Left", category: "Навигация" },
    KeyCatalogEntry { name: "KEY_RIGHT", display: "→ Right", category: "Навигация" },
    KeyCatalogEntry { name: "KEY_HOME", display: "Home", category: "Навигация" },
    KeyCatalogEntry { name: "KEY_END", display: "End", category: "Навигация" },
    KeyCatalogEntry { name: "KEY_PAGEUP", display: "Page Up", category: "Навигация" },
    KeyCatalogEntry { name: "KEY_PAGEDOWN", display: "Page Down", category: "Навигация" },
    KeyCatalogEntry { name: "KEY_SYSRQ", display: "PrintScreen", category: "Управление" },
    // Функциональные
    KeyCatalogEntry { name: "KEY_F1", display: "F1", category: "Функциональные" },
    KeyCatalogEntry { name: "KEY_F2", display: "F2", category: "Функциональные" },
    KeyCatalogEntry { name: "KEY_F3", display: "F3", category: "Функциональные" },
    KeyCatalogEntry { name: "KEY_F4", display: "F4", category: "Функциональные" },
    KeyCatalogEntry { name: "KEY_F5", display: "F5", category: "Функциональные" },
    KeyCatalogEntry { name: "KEY_F6", display: "F6", category: "Функциональные" },
    KeyCatalogEntry { name: "KEY_F7", display: "F7", category: "Функциональные" },
    KeyCatalogEntry { name: "KEY_F8", display: "F8", category: "Функциональные" },
    KeyCatalogEntry { name: "KEY_F9", display: "F9", category: "Функциональные" },
    KeyCatalogEntry { name: "KEY_F10", display: "F10", category: "Функциональные" },
    KeyCatalogEntry { name: "KEY_F11", display: "F11", category: "Функциональные" },
    KeyCatalogEntry { name: "KEY_F12", display: "F12", category: "Функциональные" },
    KeyCatalogEntry { name: "KEY_F13", display: "F13", category: "Функциональные" },
    KeyCatalogEntry { name: "KEY_F14", display: "F14", category: "Функциональные" },
    KeyCatalogEntry { name: "KEY_F15", display: "F15", category: "Функциональные" },
    KeyCatalogEntry { name: "KEY_F16", display: "F16", category: "Функциональные" },
    // Медиа и система
    KeyCatalogEntry { name: "KEY_VOLUMEUP", display: "Громкость +", category: "Медиа" },
    KeyCatalogEntry { name: "KEY_VOLUMEDOWN", display: "Громкость −", category: "Медиа" },
    KeyCatalogEntry { name: "KEY_MUTE", display: "Без звука", category: "Медиа" },
    KeyCatalogEntry { name: "KEY_MICMUTE", display: "Микрофон вкл/выкл", category: "Медиа" },
    KeyCatalogEntry { name: "KEY_PLAYPAUSE", display: "Пауза / Пуск", category: "Медиа" },
    KeyCatalogEntry { name: "KEY_NEXTSONG", display: "Следующий трек", category: "Медиа" },
    KeyCatalogEntry { name: "KEY_PREVIOUSSONG", display: "Предыдущий трек", category: "Медиа" },
    KeyCatalogEntry { name: "KEY_STOPCD", display: "Стоп", category: "Медиа" },
    KeyCatalogEntry { name: "KEY_BRIGHTNESSUP", display: "Яркость +", category: "Медиа" },
    KeyCatalogEntry { name: "KEY_BRIGHTNESSDOWN", display: "Яркость −", category: "Медиа" },
    // Модификаторы (для одиночного нажатия, напр. Super)
    KeyCatalogEntry { name: "KEY_LEFTMETA", display: "Super (Win)", category: "Модификаторы" },
    KeyCatalogEntry { name: "KEY_LEFTCTRL", display: "Left Ctrl", category: "Модификаторы" },
    KeyCatalogEntry { name: "KEY_LEFTSHIFT", display: "Left Shift", category: "Модификаторы" },
    KeyCatalogEntry { name: "KEY_LEFTALT", display: "Left Alt", category: "Модификаторы" },
    KeyCatalogEntry { name: "KEY_RIGHTALT", display: "Right Alt (AltGr)", category: "Модификаторы" },
    // Нампад
    KeyCatalogEntry { name: "KEY_KP0", display: "Num 0", category: "Нампад" },
    KeyCatalogEntry { name: "KEY_KP1", display: "Num 1", category: "Нампад" },
    KeyCatalogEntry { name: "KEY_KP2", display: "Num 2", category: "Нампад" },
    KeyCatalogEntry { name: "KEY_KP3", display: "Num 3", category: "Нампад" },
    KeyCatalogEntry { name: "KEY_KP4", display: "Num 4", category: "Нампад" },
    KeyCatalogEntry { name: "KEY_KP5", display: "Num 5", category: "Нампад" },
    KeyCatalogEntry { name: "KEY_KP6", display: "Num 6", category: "Нампад" },
    KeyCatalogEntry { name: "KEY_KP7", display: "Num 7", category: "Нампад" },
    KeyCatalogEntry { name: "KEY_KP8", display: "Num 8", category: "Нампад" },
    KeyCatalogEntry { name: "KEY_KP9", display: "Num 9", category: "Нампад" },
    KeyCatalogEntry { name: "KEY_KPENTER", display: "Num Enter", category: "Нампад" },
];

/// Все клавиатурные/медиа-коды для регистрации на виртуальном uinput-устройстве (строго без BTN_MOUSE).
pub fn virtual_keyboard_key_codes() -> Vec<KeyCode> {
    let mut keys = Vec::new();
    // Стандартные клавиши KEY_ESC(1)..KEY_MICMUTE(248)
    for code in 1u16..=248 {
        keys.push(KeyCode::new(code));
    }
    // Дополнительные мультимедийные / макро-коды из безопасного диапазона (выше BTN_MOUSE/GAMEPAD)
    for code in [
        352u16, 353, 354, 355, 356, 357, 358, 359, 360, 361, 362, 363, 364, 365, 366, 367, 368,
        369, 370, 371, 372, 373, 374, 375, 376, 377, 378, 379, 380, 381, 382, 383, 384, 385, 386,
        387, 388, 389, 390, 391, 392, 393, 394, 395, 396, 397, 398, 399, 400, 401, 402, 403, 404,
        405, 406, 407, 408, 409, 410, 411, 412, 413, 414, 415, 434, 435,
    ] {
        keys.push(KeyCode::new(code));
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_has_18_unique_keys() {
        assert_eq!(STANDARD_18_KEY_LAYOUT.len(), 18);
        let mut codes = std::collections::HashSet::new();
        for slot in STANDARD_18_KEY_LAYOUT {
            let parsed = parse_key_code(slot.key_name).expect("valid key name");
            assert_eq!(parsed.code(), slot.code);
            assert!(codes.insert(slot.code));
        }
    }

    #[test]
    fn parse_aliases_and_canonical_names() {
        assert_eq!(parse_key_code("KEY_LEFTCTRL"), Some(KeyCode::KEY_LEFTCTRL));
        assert_eq!(parse_key_code("Ctrl"), Some(KeyCode::KEY_LEFTCTRL));
        assert_eq!(parse_key_code("super"), Some(KeyCode::KEY_LEFTMETA));
        assert_eq!(parse_key_code("KP7"), Some(KeyCode::KEY_KP7));
        assert_eq!(parse_key_code("t"), Some(KeyCode::KEY_T));
        assert_eq!(parse_key_code("NOT_A_REAL_KEY"), None);
    }

    #[test]
    fn guard_key_classification() {
        assert!(!is_non_numpad_guard_key(KeyCode::KEY_KP7.code()));
        assert!(!is_non_numpad_guard_key(KeyCode::KEY_BACKSPACE.code()));
        assert!(!is_non_numpad_guard_key(KeyCode::KEY_NUMLOCK.code()));
        assert!(!is_non_numpad_guard_key(KeyCode::KEY_CALC.code()));
        assert!(is_non_numpad_guard_key(KeyCode::KEY_A.code()));
        assert!(is_non_numpad_guard_key(KeyCode::KEY_SPACE.code()));
        assert!(is_non_numpad_guard_key(KeyCode::KEY_F5.code()));
        assert!(is_non_numpad_guard_key(KeyCode::KEY_LEFTMETA.code()));
    }

    #[test]
    fn format_combo_human_readable() {
        let combo = vec![
            "KEY_LEFTCTRL".to_string(),
            "KEY_LEFTSHIFT".to_string(),
            "KEY_T".to_string(),
        ];
        assert_eq!(format_combo(&combo), "Ctrl + Shift + T");
    }
}
