use adw::prelude::*;
use gtk4 as gtk;
use gtk4::glib;
use libadwaita as adw;
use numpadpp_core::config::{Config, DeviceBindingConfig};
use numpadpp_core::device::{PhysicalDeviceGroup, discover_devices};
use numpadpp_core::ipc::{DaemonEvent, IdentifyResult, IpcRequest, IpcResponse};
use numpadpp_core::keycode::human_key_label;
use std::cell::RefCell;
use std::rc::Rc;

use crate::ipc_client::IpcClient;

/// Хук событий использует `Rc<dyn Fn>`, чтобы его можно было клонировать и отпускать `RefCell`
/// ДО вызова (исключает панику `RefCell already borrowed` при `dialog.close()`).
pub type DialogEventHook = Rc<RefCell<Option<Rc<dyn Fn(&DaemonEvent)>>>>;

fn format_urb(urb: Option<u64>) -> String {
    match urb {
        None => "—".into(),
        Some(n) if n >= 1_000_000 => format!("{:.1}M", n as f64 / 1_000_000.0),
        Some(n) if n >= 1_000 => format!("{:.1}k", n as f64 / 1_000.0),
        Some(n) => n.to_string(),
    }
}

pub fn present_device_dialog<F>(
    parent: &impl IsA<gtk::Widget>,
    config: Rc<RefCell<Config>>,
    ipc: IpcClient,
    event_hook: DialogEventHook,
    auto_start_identify: bool,
    on_config_saved: F,
) where
    F: Fn(&str, bool) + 'static,
{
    let dialog = adw::Dialog::builder()
        .title("Устройство и защита")
        .content_width(540)
        .content_height(620)
        .build();

    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    let refresh_btn = gtk::Button::builder()
        .icon_name("view-refresh-symbolic")
        .tooltip_text("Обновить список USB-устройств")
        .build();
    header.pack_end(&refresh_btn);
    toolbar.add_top_bar(&header);

    let page = adw::PreferencesPage::new();

    // 1. Hero-карточка быстрого определения нажатием
    let hero_group = adw::PreferencesGroup::new();
    let hero_box = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    hero_box.add_css_class("identify-hero");

    let hero_icon = gtk::Image::builder()
        .icon_name("input-keyboard-symbolic")
        .pixel_size(36)
        .valign(gtk::Align::Center)
        .build();
    let hero_text = gtk::Box::new(gtk::Orientation::Vertical, 4);
    hero_text.set_hexpand(true);
    let hero_title = gtk::Label::builder()
        .label("Определить нампад нажатием")
        .halign(gtk::Align::Start)
        .css_classes(["title-4"])
        .build();
    let hero_subtitle = gtk::Label::builder()
        .label("Точно различает одинаковые USB-чипы по физическому порту без блокировки клавиатуры")
        .halign(gtk::Align::Start)
        .wrap(true)
        .xalign(0.0)
        .css_classes(["dim-label", "caption"])
        .build();
    hero_text.append(&hero_title);
    hero_text.append(&hero_subtitle);

    let id_spinner = adw::Spinner::new();
    id_spinner.set_visible(false);
    id_spinner.set_valign(gtk::Align::Center);

    let id_btn = gtk::Button::builder()
        .label("Определить")
        .css_classes(["suggested-action", "pill"])
        .valign(gtk::Align::Center)
        .build();
    let id_cancel_btn = gtk::Button::builder()
        .label("Отмена")
        .css_classes(["pill"])
        .valign(gtk::Align::Center)
        .visible(false)
        .build();

    hero_box.append(&hero_icon);
    hero_box.append(&hero_text);
    hero_box.append(&id_spinner);
    hero_box.append(&id_cancel_btn);
    hero_box.append(&id_btn);
    hero_group.add(&hero_box);
    page.add(&hero_group);

    // 2. Список обнаруженных USB-устройств
    let dev_group = adw::PreferencesGroup::builder()
        .title("Подключённые USB-приёмники")
        .description("Привязка сохраняется к физическому USB-порту")
        .build();
    let dev_list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    dev_group.add(&dev_list);

    let unbind_btn = gtk::Button::builder()
        .label("Отвязать устройство")
        .css_classes(["flat", "destructive-action"])
        .halign(gtk::Align::End)
        .margin_top(6)
        .visible(config.borrow().device.is_bound())
        .build();
    dev_group.add(&unbind_btn);
    page.add(&dev_group);

    // 3. Безопасность Zero-Lockout
    let safety_group = adw::PreferencesGroup::builder()
        .title("Защита Zero-Lockout")
        .description("Если перепутать USB-порты донглов, перехват автоматически снимется")
        .build();

    let (mouse_guard_init, alpha_guard_init, consumer_init, filter_ms_init) = {
        let c = config.borrow();
        (
            c.safety.mouse_swap_guard,
            c.safety.non_numpad_key_guard,
            c.device.grab_consumer_control,
            c.safety.auto_numlock_filter_ms,
        )
    };

    let mouse_guard_row = adw::SwitchRow::builder()
        .title("Контроль мыши на порту")
        .subtitle("Снимать захват при движении или клике мыши на том же ресивере")
        .active(mouse_guard_init)
        .build();
    let alpha_guard_row = adw::SwitchRow::builder()
        .title("Контроль буквенных клавиш")
        .subtitle("Снимать захват при нажатии A–Z, Space или F1–F12")
        .active(alpha_guard_init)
        .build();
    safety_group.add(&mouse_guard_row);
    safety_group.add(&alpha_guard_row);

    let adv_expander = adw::ExpanderRow::builder()
        .title("Тонкие настройки прошивки")
        .subtitle("Фильтр авто-NumLock и интерфейс Consumer Control")
        .build();
    let consumer_row = adw::SwitchRow::builder()
        .title("Захватывать Consumer Control")
        .subtitle("Нужно только если на нампаде есть кнопка калькулятора или медиа")
        .active(consumer_init)
        .build();
    let filter_adj = gtk::Adjustment::new(filter_ms_init as f64, 0.0, 100.0, 5.0, 10.0, 0.0);
    let filter_row = adw::SpinRow::builder()
        .title("Фильтр авто-NumLock (мс)")
        .subtitle("Подавляет служебные переключения NumLock у 2.4G MOSART")
        .adjustment(&filter_adj)
        .build();
    adv_expander.add_row(&consumer_row);
    adv_expander.add_row(&filter_row);
    safety_group.add(&adv_expander);
    page.add(&safety_group);

    let scrolled = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&page)
        .build();
    toolbar.set_content(Some(&scrolled));
    dialog.set_child(Some(&toolbar));

    let on_saved = Rc::new(on_config_saved);

    // Отрисовка списка устройств
    let populate_devices: Rc<dyn Fn(Vec<PhysicalDeviceGroup>)> = {
        let dev_list = dev_list.clone();
        let config = Rc::clone(&config);
        let ipc = ipc.clone();
        let unbind_btn = unbind_btn.clone();
        let on_saved = Rc::clone(&on_saved);
        let dialog = dialog.clone();
        Rc::new(move |devices: Vec<PhysicalDeviceGroup>| {
            while let Some(child) = dev_list.first_child() {
                dev_list.remove(&child);
            }
            let current_binding = config.borrow().device.clone();
            unbind_btn.set_visible(current_binding.is_bound());

            if devices.is_empty() {
                let empty = adw::ActionRow::builder()
                    .title("Устройства не найдены")
                    .subtitle("Проверьте подключение ресивера и права доступа к /dev/input")
                    .sensitive(false)
                    .build();
                dev_list.append(&empty);
                return;
            }

            for dev in devices {
                let is_bound = dev.matches_binding(&current_binding);
                let title = format!("{} · {}", dev.usb_port, dev.name);
                let role_hint = if dev.likely_numpad {
                    "Вероятно нампад"
                } else if dev.has_duplicate_chip {
                    "Вероятно клавомышь"
                } else {
                    "Клавиатура"
                };
                let subtitle = format!(
                    "{} · Чип {} · Активность: {}",
                    role_hint,
                    dev.vid_pid_string(),
                    format_urb(dev.urbnum)
                );

                let row = adw::ActionRow::builder()
                    .title(glib::markup_escape_text(&title))
                    .subtitle(glib::markup_escape_text(&subtitle))
                    .build();

                let suffix = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                suffix.set_valign(gtk::Align::Center);

                if dev.likely_numpad && !is_bound {
                    let badge = gtk::Label::builder()
                        .label("Нампад")
                        .css_classes(["pill-badge", "recommended"])
                        .build();
                    suffix.append(&badge);
                } else if dev.has_duplicate_chip && !dev.likely_numpad {
                    let badge = gtk::Label::builder()
                        .label("Клавомышь")
                        .css_classes(["pill-badge", "warning"])
                        .build();
                    suffix.append(&badge);
                }

                if is_bound {
                    let bound_badge = gtk::Label::builder()
                        .label("Привязан ✓")
                        .css_classes(["pill-badge", "bound-pill"])
                        .build();
                    suffix.append(&bound_badge);
                } else {
                    let pick_btn = gtk::Button::builder()
                        .label("Выбрать")
                        .css_classes(["pill"])
                        .build();
                    let dev_clone = dev.clone();
                    let cfg = Rc::clone(&config);
                    let ipc_c = ipc.clone();
                    let cb = Rc::clone(&on_saved);
                    let dlg = dialog.clone();
                    pick_btn.connect_clicked(move |_| {
                        let grab_cons = cfg.borrow().device.grab_consumer_control;
                        let binding = DeviceBindingConfig {
                            phys_prefix: Some(dev_clone.phys_prefix.clone()),
                            vendor_id: Some(dev_clone.vendor_id),
                            product_id: Some(dev_clone.product_id),
                            name_hint: Some(dev_clone.name.clone()),
                            grab_consumer_control: grab_cons,
                        };
                        cfg.borrow_mut().device = binding.clone();
                        cb(&format!("Привязан порт {}", dev_clone.usb_port), false);
                        let ipc_req = ipc_c.clone();
                        glib::spawn_future_local(async move {
                            let _ = ipc_req.request(IpcRequest::BindDevice { binding }).await;
                        });
                        dlg.close();
                    });
                    suffix.append(&pick_btn);
                }

                row.add_suffix(&suffix);
                dev_list.append(&row);
            }
        })
    };

    let fetch_devices: Rc<dyn Fn()> = {
        let ipc = ipc.clone();
        let populate = Rc::clone(&populate_devices);
        Rc::new(move || {
            let ipc = ipc.clone();
            let populate = Rc::clone(&populate);
            glib::spawn_future_local(async move {
                match ipc.request(IpcRequest::ListDevices).await {
                    IpcResponse::Devices { devices } => populate(devices),
                    _ => populate(discover_devices()),
                }
            });
        })
    };

    fetch_devices();
    {
        let fetch = Rc::clone(&fetch_devices);
        refresh_btn.connect_clicked(move |_| fetch());
    }

    let set_identifying_ui: Rc<dyn Fn(bool)> = {
        let id_spinner = id_spinner.clone();
        let id_btn = id_btn.clone();
        let id_cancel_btn = id_cancel_btn.clone();
        let hero_title = hero_title.clone();
        let hero_subtitle = hero_subtitle.clone();
        Rc::new(move |active: bool| {
            id_spinner.set_visible(active);
            id_btn.set_visible(!active);
            id_cancel_btn.set_visible(active);
            if active {
                hero_title.set_text("Нажмите любую клавишу на нампаде…");
                hero_subtitle.set_text("Ожидание нажатия (15 сек) — основная клавиатура не блокируется");
            } else {
                hero_title.set_text("Определить нампад нажатием");
                hero_subtitle.set_text(
                    "Точно различает одинаковые USB-чипы по физическому порту без блокировки клавиатуры",
                );
            }
        })
    };

    let start_identify: Rc<dyn Fn()> = {
        let ipc = ipc.clone();
        let set_ui = Rc::clone(&set_identifying_ui);
        Rc::new(move || {
            set_ui(true);
            let ipc = ipc.clone();
            glib::spawn_future_local(async move {
                let _ = ipc
                    .request(IpcRequest::StartIdentify { timeout_secs: 15 })
                    .await;
            });
        })
    };

    {
        let start = Rc::clone(&start_identify);
        id_btn.connect_clicked(move |_| start());
    }
    {
        let ipc = ipc.clone();
        let set_ui = Rc::clone(&set_identifying_ui);
        id_cancel_btn.connect_clicked(move |_| {
            set_ui(false);
            ipc.send_fire_and_forget(IpcRequest::CancelIdentify);
        });
    }
    {
        let cfg = Rc::clone(&config);
        let ipc = ipc.clone();
        let cb = Rc::clone(&on_saved);
        let fetch = Rc::clone(&fetch_devices);
        unbind_btn.connect_clicked(move |_| {
            cfg.borrow_mut().device = DeviceBindingConfig::default();
            cb("Устройство отвязано", false);
            let ipc = ipc.clone();
            let fetch = Rc::clone(&fetch);
            glib::spawn_future_local(async move {
                let _ = ipc.request(IpcRequest::UnbindDevice).await;
                fetch();
            });
        });
    }

    // Сохранение настроек безопасности
    {
        let cfg = Rc::clone(&config);
        let cb = Rc::clone(&on_saved);
        mouse_guard_row.connect_active_notify(move |r| {
            cfg.borrow_mut().safety.mouse_swap_guard = r.is_active();
            cb("Защита обновлена", true);
        });
    }
    {
        let cfg = Rc::clone(&config);
        let cb = Rc::clone(&on_saved);
        alpha_guard_row.connect_active_notify(move |r| {
            cfg.borrow_mut().safety.non_numpad_key_guard = r.is_active();
            cb("Защита обновлена", true);
        });
    }
    {
        let cfg = Rc::clone(&config);
        let cb = Rc::clone(&on_saved);
        consumer_row.connect_active_notify(move |r| {
            cfg.borrow_mut().device.grab_consumer_control = r.is_active();
            cb("Настройки захвата обновлены", true);
        });
    }
    {
        let cfg = Rc::clone(&config);
        let cb = Rc::clone(&on_saved);
        filter_row.connect_value_notify(move |r| {
            cfg.borrow_mut().safety.auto_numlock_filter_ms = r.value().round() as u64;
            cb("Фильтр авто-NumLock обновлён", true);
        });
    }

    let apply_identify_result: Rc<dyn Fn(IdentifyResult)> = {
        let cfg = Rc::clone(&config);
        let ipc = ipc.clone();
        let cb = Rc::clone(&on_saved);
        let dlg = dialog.clone();
        Rc::new(move |res: IdentifyResult| {
            let bind_now = {
                let cfg = Rc::clone(&cfg);
                let ipc = ipc.clone();
                let cb = Rc::clone(&cb);
                let dlg = dlg.clone();
                let res_c = res.clone();
                move || {
                    let grab_cons = cfg.borrow().device.grab_consumer_control;
                    let binding = DeviceBindingConfig {
                        phys_prefix: Some(res_c.phys_prefix.clone()),
                        vendor_id: Some(res_c.vendor_id),
                        product_id: Some(res_c.product_id),
                        name_hint: Some(res_c.name.clone()),
                        grab_consumer_control: grab_cons,
                    };
                    cfg.borrow_mut().device = binding.clone();
                    cb(
                        &format!(
                            "Привязан {} ({})",
                            res_c.usb_port,
                            human_key_label(&res_c.pressed_key)
                        ),
                        false,
                    );
                    let ipc_req = ipc.clone();
                    glib::spawn_future_local(async move {
                        let _ = ipc_req.request(IpcRequest::BindDevice { binding }).await;
                    });
                    // Безопасное закрытие на следующем тике цикла GLib
                    let dlg_close = dlg.clone();
                    glib::idle_add_local_once(move || {
                        dlg_close.close();
                    });
                }
            };

            if res.sibling_mouse_activity_seen {
                let alert = adw::AlertDialog::builder()
                    .heading("Обнаружена активность мыши")
                    .body(format!(
                        "Клавиша {} нажата на {}, но на этом же ресивере только что фиксировалась активность мыши. Вероятно, это клавомышь или кросс-канал 2.4G. Привязать и отключить защиту от подмены мыши для этого устройства?",
                        human_key_label(&res.pressed_key),
                        res.usb_port
                    ))
                    .build();
                alert.add_response("cancel", "Отмена");
                alert.add_response("bind", "Привязать");
                alert.set_response_appearance("bind", adw::ResponseAppearance::Destructive);
                alert.set_default_response(Some("cancel"));
                let cfg_guard = Rc::clone(&cfg);
                let cb_guard = Rc::clone(&cb);
                let mouse_row = mouse_guard_row.clone();
                alert.connect_response(None, move |_, resp| {
                    if resp == "bind" {
                        cfg_guard.borrow_mut().safety.mouse_swap_guard = false;
                        mouse_row.set_active(false);
                        cb_guard("Защита от подмены мыши отключена для выбранного приёмника", true);
                        bind_now();
                    }
                });
                alert.present(Some(&dlg));
            } else {
                bind_now();
            }
        })
    };

    {
        let set_ui = Rc::clone(&set_identifying_ui);
        let apply = Rc::clone(&apply_identify_result);
        let hero_subtitle = hero_subtitle.clone();
        *event_hook.borrow_mut() = Some(Rc::new(move |ev: &DaemonEvent| match ev {
            DaemonEvent::DeviceIdentified { result } => {
                set_ui(false);
                apply(result.clone());
            }
            DaemonEvent::IdentifyTimedOut => {
                set_ui(false);
                hero_subtitle.set_text("Время ожидания истекло — нажмите «Определить» ещё раз");
            }
            _ => {}
        }));
    }

    {
        let hook = Rc::clone(&event_hook);
        let ipc_c = ipc.clone();
        dialog.connect_closed(move |_| {
            // Используем try_borrow_mut + отложенную очистку, чтобы гарантировать 0 паник
            if let Ok(mut slot) = hook.try_borrow_mut() {
                *slot = None;
            } else {
                let hook_later = Rc::clone(&hook);
                glib::idle_add_local_once(move || {
                    *hook_later.borrow_mut() = None;
                });
            }
            ipc_c.send_fire_and_forget(IpcRequest::CancelIdentify);
        });
    }

    dialog.present(Some(parent));
    if auto_start_identify {
        start_identify();
    }
}
