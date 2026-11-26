use adw::prelude::*;
use gtk4 as gtk;
use gtk4::glib;
use libadwaita as adw;
use numpadpp_core::config::{Config, LedMode, Profile};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

pub fn present_profile_dialog<F>(
    parent: &impl IsA<gtk::Widget>,
    config: Rc<RefCell<Config>>,
    on_changed: F,
) where
    F: Fn() + 'static,
{
    let dialog = adw::Dialog::builder()
        .title("Профили и слои")
        .content_width(480)
        .content_height(520)
        .build();

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());

    let page = adw::PreferencesPage::new();

    let list_group = adw::PreferencesGroup::builder()
        .title("Слои раскладок")
        .description("Переключайте профили прямо с нампада — например, клавишей NumLock")
        .build();
    let list_box = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    list_group.add(&list_box);

    let add_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    add_box.set_margin_top(10);
    let new_name_entry = gtk::Entry::builder()
        .placeholder_text("Название нового профиля…")
        .hexpand(true)
        .build();
    let add_btn = gtk::Button::builder()
        .label("Создать")
        .css_classes(["suggested-action"])
        .build();
    add_box.append(&new_name_entry);
    add_box.append(&add_btn);
    list_group.add(&add_box);
    page.add(&list_group);

    let opt_group = adw::PreferencesGroup::builder()
        .title("Уведомления")
        .build();
    let notify_row = adw::SwitchRow::builder()
        .title("Показывать уведомления GNOME")
        .subtitle("Сообщать при смене профиля или переключении Pass-through")
        .active(config.borrow().notify_on_profile_switch)
        .build();
    opt_group.add(&notify_row);
    page.add(&opt_group);

    let scrolled = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&page)
        .build();
    toolbar.set_content(Some(&scrolled));
    dialog.set_child(Some(&toolbar));

    let on_changed = Rc::new(on_changed);

    {
        let cfg = Rc::clone(&config);
        let cb = Rc::clone(&on_changed);
        notify_row.connect_active_notify(move |row| {
            cfg.borrow_mut().notify_on_profile_switch = row.is_active();
            cb();
        });
    }

    let rebuild: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let rebuild_ref = Rc::clone(&rebuild);
    let list_box_c = list_box.clone();
    let cfg_c = Rc::clone(&config);
    let cb_c = Rc::clone(&on_changed);

    *rebuild.borrow_mut() = Some(Rc::new(move || {
        while let Some(child) = list_box_c.first_child() {
            list_box_c.remove(&child);
        }
        let snapshot = cfg_c.borrow().clone();
        let can_delete = snapshot.profiles.len() > 1;

        for (idx, prof) in snapshot.profiles.iter().enumerate() {
            let is_active = prof.name == snapshot.active_profile;
            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(&prof.name))
                .subtitle(format!(
                    "Назначено клавиш: {}{}",
                    prof.bindings.len(),
                    if is_active { " · активен" } else { "" }
                ))
                .build();

            let led_dropdown =
                gtk::DropDown::from_strings(&["LED: авто", "LED: вкл", "LED: выкл"]);
            led_dropdown.set_valign(gtk::Align::Center);
            led_dropdown.set_selected(match prof.led_mode {
                LedMode::AutoByIndex => 0,
                LedMode::On => 1,
                LedMode::Off => 2,
            });
            {
                let cfg = Rc::clone(&cfg_c);
                let cb = Rc::clone(&cb_c);
                led_dropdown.connect_selected_notify(move |dd| {
                    let mode = match dd.selected() {
                        1 => LedMode::On,
                        2 => LedMode::Off,
                        _ => LedMode::AutoByIndex,
                    };
                    if let Some(p) = cfg.borrow_mut().profiles.get_mut(idx) {
                        p.led_mode = mode;
                    }
                    cb();
                });
            }
            row.add_suffix(&led_dropdown);

            let dup_btn = gtk::Button::builder()
                .icon_name("edit-copy-symbolic")
                .css_classes(["flat"])
                .valign(gtk::Align::Center)
                .tooltip_text("Дублировать профиль")
                .build();
            {
                let cfg = Rc::clone(&cfg_c);
                let cb = Rc::clone(&cb_c);
                let rb = Rc::clone(&rebuild_ref);
                dup_btn.connect_clicked(move |_| {
                    {
                        let mut c = cfg.borrow_mut();
                        if let Some(orig) = c.profiles.get(idx).cloned() {
                            let mut copy_name = format!("{} (копия)", orig.name);
                            let mut n = 2;
                            while c.profiles.iter().any(|p| p.name == copy_name) {
                                copy_name = format!("{} ({n})", orig.name);
                                n += 1;
                            }
                            c.profiles.push(Profile {
                                name: copy_name,
                                led_mode: orig.led_mode,
                                bindings: orig.bindings,
                            });
                        }
                    }
                    cb();
                    let f = rb.borrow().clone();
                    if let Some(f) = f {
                        f();
                    }
                });
            }
            row.add_suffix(&dup_btn);

            let del_btn = gtk::Button::builder()
                .icon_name("user-trash-symbolic")
                .css_classes(["flat"])
                .valign(gtk::Align::Center)
                .sensitive(can_delete)
                .tooltip_text("Удалить профиль")
                .build();
            {
                let cfg = Rc::clone(&cfg_c);
                let cb = Rc::clone(&cb_c);
                let rb = Rc::clone(&rebuild_ref);
                del_btn.connect_clicked(move |_| {
                    {
                        let mut c = cfg.borrow_mut();
                        if c.profiles.len() > 1 && idx < c.profiles.len() {
                            c.profiles.remove(idx);
                            c.ensure_valid();
                        }
                    }
                    cb();
                    let f = rb.borrow().clone();
                    if let Some(f) = f {
                        f();
                    }
                });
            }
            row.add_suffix(&del_btn);

            list_box_c.append(&row);
        }
    }));

    let init_rb = rebuild.borrow().clone();
    if let Some(f) = init_rb {
        f();
    }

    {
        let cfg = Rc::clone(&config);
        let cb = Rc::clone(&on_changed);
        let rb = Rc::clone(&rebuild);
        let entry = new_name_entry.clone();
        let do_add = Rc::new(move || {
            let name = entry.text().trim().to_string();
            if name.is_empty() {
                return;
            }
            {
                let mut c = cfg.borrow_mut();
                if c.profiles.iter().any(|p| p.name == name) {
                    return;
                }
                c.profiles.push(Profile {
                    name: name.clone(),
                    led_mode: LedMode::AutoByIndex,
                    bindings: BTreeMap::new(),
                });
                c.active_profile = name;
            }
            entry.set_text("");
            cb();
            let f = rb.borrow().clone();
            if let Some(f) = f {
                f();
            }
        });
        let a1 = Rc::clone(&do_add);
        add_btn.connect_clicked(move |_| a1());
        let a2 = Rc::clone(&do_add);
        new_name_entry.connect_activate(move |_| a2());
    }

    dialog.present(Some(parent));
}
