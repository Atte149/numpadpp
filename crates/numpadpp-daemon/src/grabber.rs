use evdev::{Device, EventType, InputEvent, KeyCode, LedCode};
use numpadpp_core::keycode::is_kp_key;
use std::time::{Duration, Instant};
use tracing::debug;

/// Фильтр служебного auto-NumLock от прошивки беспроводных 2.4G MOSART-нампадов.
///
/// Некоторые нампады, когда индикатор NumLock выключен, при нажатии цифровой клавиши
/// шлют последовательность: `KEY_NUMLOCK (down/up) -> KEY_KP7 (down/up) -> KEY_NUMLOCK (down/up)`
/// за 5–15 мс. Этот конечный автомат подавляет синтетический префикс/суффикс, но сохраняет
/// настоящие одиночные нажатия клавиши `NumLock`.
#[derive(Debug)]
pub struct AutoNumLockFilter {
    window: Duration,
    pending_numlock_since: Option<Instant>,
    pending_numlock_released: bool,
    suppress_trailing_until: Option<Instant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterDecision {
    /// Немедленно обработать текущее событие.
    PassThrough,
    /// Отложить `KEY_NUMLOCK` до истечения окна.
    DeferNumLock,
    /// Подавить синтетический `KEY_NUMLOCK`.
    Suppress,
}

impl AutoNumLockFilter {
    pub fn new(window_ms: u64) -> Self {
        Self {
            window: Duration::from_millis(window_ms),
            pending_numlock_since: None,
            pending_numlock_released: false,
            suppress_trailing_until: None,
        }
    }

    pub fn set_window_ms(&mut self, window_ms: u64) {
        self.window = Duration::from_millis(window_ms);
        if self.window.is_zero() {
            self.pending_numlock_since = None;
            self.pending_numlock_released = false;
            self.suppress_trailing_until = None;
        }
    }

    pub fn pending_deadline(&self) -> Option<Instant> {
        self.pending_numlock_since.map(|t| t + self.window)
    }

    /// Проверяет, истекло ли окно ожидания отложенного `KEY_NUMLOCK` (значит, нажатие настоящее).
    /// Возвращает `Some(was_released)`, если нужно отправить отложенный `KEY_NUMLOCK`.
    pub fn poll_expired(&mut self, now: Instant) -> Option<bool> {
        if let Some(since) = self.pending_numlock_since
            && now.duration_since(since) >= self.window
        {
            self.pending_numlock_since = None;
            let was_released = self.pending_numlock_released;
            self.pending_numlock_released = false;
            return Some(was_released);
        }
        None
    }

    /// Обрабатывает поступающее событие клавиши (press/repeat/release).
    pub fn on_key(&mut self, code: KeyCode, value: i32, now: Instant) -> FilterDecision {
        if self.window.is_zero() {
            return FilterDecision::PassThrough;
        }

        if code == KeyCode::KEY_NUMLOCK {
            if let Some(until) = self.suppress_trailing_until {
                if now <= until {
                    if value == 0 {
                        self.suppress_trailing_until = None;
                    }
                    return FilterDecision::Suppress;
                }
                self.suppress_trailing_until = None;
            }

            if value == 1 {
                self.pending_numlock_since = Some(now);
                self.pending_numlock_released = false;
                return FilterDecision::DeferNumLock;
            }
            if self.pending_numlock_since.is_some() {
                if value == 0 {
                    self.pending_numlock_released = true;
                }
                // Игнорируем отпускание пока ждём, не придёт ли следом KP*
                return FilterDecision::Suppress;
            }
            return FilterDecision::PassThrough;
        }

        if is_kp_key(code) {
            if let Some(since) = self.pending_numlock_since
                && now.duration_since(since) < self.window
            {
                debug!("AutoNumLockFilter: подавлен служебный префикс KEY_NUMLOCK перед {:?}", code);
                self.pending_numlock_since = None;
                self.pending_numlock_released = false;
                // После отпускания KP-клавиши прошивка обычно шлёт второй KEY_NUMLOCK
                self.suppress_trailing_until = Some(now + self.window.saturating_mul(4));
            } else if value == 0 && self.suppress_trailing_until.is_some() {
                self.suppress_trailing_until = Some(now + self.window);
            }
        }

        FilterDecision::PassThrough
    }
}

/// Устанавливает состояние светодиода `LED_NUML` на физическом нампаде.
pub fn set_numlock_led(device: &mut Device, on: bool) {
    let val = i32::from(on);
    let ev = InputEvent::new(EventType::LED.0, LedCode::LED_NUML.0, val);
    if let Err(err) = device.send_events(&[ev]) {
        debug!("Не удалось обновить LED_NUML: {}", err);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suppresses_synthetic_auto_numlock_around_kp_key() {
        let mut f = AutoNumLockFilter::new(25);
        let t0 = Instant::now();

        assert_eq!(
            f.on_key(KeyCode::KEY_NUMLOCK, 1, t0),
            FilterDecision::DeferNumLock
        );
        assert_eq!(
            f.on_key(KeyCode::KEY_NUMLOCK, 0, t0 + Duration::from_millis(2)),
            FilterDecision::Suppress
        );
        assert_eq!(
            f.on_key(KeyCode::KEY_KP7, 1, t0 + Duration::from_millis(6)),
            FilterDecision::PassThrough
        );
        assert_eq!(
            f.on_key(KeyCode::KEY_KP7, 0, t0 + Duration::from_millis(12)),
            FilterDecision::PassThrough
        );
        // Следующий суффикс KEY_NUMLOCK подавляется
        assert_eq!(
            f.on_key(KeyCode::KEY_NUMLOCK, 1, t0 + Duration::from_millis(16)),
            FilterDecision::Suppress
        );
        assert_eq!(
            f.on_key(KeyCode::KEY_NUMLOCK, 0, t0 + Duration::from_millis(18)),
            FilterDecision::Suppress
        );
        // Никаких протухших отложенных NumLock не осталось
        assert_eq!(f.poll_expired(t0 + Duration::from_millis(100)), None);
    }

    #[test]
    fn real_numlock_press_emits_after_window() {
        let mut f = AutoNumLockFilter::new(25);
        let t0 = Instant::now();

        assert_eq!(
            f.on_key(KeyCode::KEY_NUMLOCK, 1, t0),
            FilterDecision::DeferNumLock
        );
        assert_eq!(f.poll_expired(t0 + Duration::from_millis(10)), None);
        assert_eq!(f.poll_expired(t0 + Duration::from_millis(26)), Some(false));
        assert_eq!(f.poll_expired(t0 + Duration::from_millis(30)), None);
    }

    #[test]
    fn real_numlock_press_and_quick_release_reports_released() {
        let mut f = AutoNumLockFilter::new(25);
        let t0 = Instant::now();

        assert_eq!(
            f.on_key(KeyCode::KEY_NUMLOCK, 1, t0),
            FilterDecision::DeferNumLock
        );
        assert_eq!(
            f.on_key(KeyCode::KEY_NUMLOCK, 0, t0 + Duration::from_millis(10)),
            FilterDecision::Suppress
        );
        assert_eq!(f.poll_expired(t0 + Duration::from_millis(26)), Some(true));
        assert_eq!(f.poll_expired(t0 + Duration::from_millis(30)), None);
    }

    #[test]
    fn zero_window_disables_filter() {
        let mut f = AutoNumLockFilter::new(0);
        let t0 = Instant::now();
        assert_eq!(
            f.on_key(KeyCode::KEY_NUMLOCK, 1, t0),
            FilterDecision::PassThrough
        );
    }
}
