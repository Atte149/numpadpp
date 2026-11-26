use adw::prelude::*;
use gtk4 as gtk;
use gtk4::glib;
use libadwaita as adw;
use numpadpp_core::config::MacroStep;
use numpadpp_core::keycode::KEY_CATALOG;
use std::cell::RefCell;
use std::rc::Rc;

pub struct MacroEditorWidget {
    pub root: gtk::Box,
    steps: Rc<RefCell<Vec<MacroStep>>>,
    list_box: gtk::ListBox,
    on_change: RefCell<Option<Rc<dyn Fn(Vec<MacroStep>)>>>,
}

impl MacroEditorWidget {
    pub fn new() -> Rc<Self> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 10);

        let list_box = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        root.append(&list_box);

        let add_bar = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .column_spacing(6)
            .row_spacing(6)
            .max_children_per_line(4)
            .build();

        let btn_combo = gtk::Button::builder()
            .label("+ Комбинация")
            .css_classes(["quick-preset-chip"])
            .build();
        let btn_delay = gtk::Button::builder()
            .label("+ Пауза")
            .css_classes(["quick-preset-chip"])
            .build();
        let btn_down = gtk::Button::builder()
            .label("+ Зажать")
            .css_classes(["quick-preset-chip"])
            .build();
        let btn_up = gtk::Button::builder()
            .label("+ Отпустить")
            .css_classes(["quick-preset-chip"])
            .build();

        add_bar.append(&btn_combo);
        add_bar.append(&btn_delay);
        add_bar.append(&btn_down);
        add_bar.append(&btn_up);
        root.append(&add_bar);

        let editor = Rc::new(Self {
            root,
            steps: Rc::new(RefCell::new(Vec::new())),
            list_box,
            on_change: RefCell::new(None),
        });

        {
            let ed = Rc::clone(&editor);
            btn_combo.connect_clicked(move |btn| {
                present_add_combo_step(btn, {
                    let ed = Rc::clone(&ed);
                    move |step| ed.push_step(step)
                });
            });
        }
        {
            let ed = Rc::clone(&editor);
            btn_delay.connect_clicked(move |btn| {
                present_add_delay_step(btn, {
                    let ed = Rc::clone(&ed);
                    move |step| ed.push_step(step)
                });
            });
        }
        {
            let ed = Rc::clone(&editor);
            btn_down.connect_clicked(move |btn| {
                present_add_single_key_step(btn, true, {
                    let ed = Rc::clone(&ed);
                    move |step| ed.push_step(step)
                });
            });
        }
        {
            let ed = Rc::clone(&editor);
            btn_up.connect_clicked(move |btn| {
                present_add_single_key_step(btn, false, {
                    let ed = Rc::clone(&ed);
                    move |step| ed.push_step(step)
                });
            });
        }

        editor.rebuild_list();
        editor
    }

    pub fn connect_changed<F: Fn(Vec<MacroStep>) + 'static>(&self, cb: F) {
        *self.on_change.borrow_mut() = Some(Rc::new(cb));
    }

    pub fn set_steps(self: &Rc<Self>, steps: Vec<MacroStep>) {
        *self.steps.borrow_mut() = steps;
        self.rebuild_list();
    }

    pub fn steps_snapshot(&self) -> Vec<MacroStep> {
        self.steps.borrow().clone()
    }

    fn push_step(self: &Rc<Self>, step: MacroStep) {
        self.steps.borrow_mut().push(step);
        self.rebuild_list();
        self.emit_changed();
    }

    fn emit_changed(&self) {
        let snapshot = self.steps.borrow().clone();
        let cb = self.on_change.borrow().clone();
        if let Some(cb) = cb {
            cb(snapshot);
        }
    }

    fn rebuild_list(self: &Rc<Self>) {
        while let Some(child) = self.list_box.first_child() {
            self.list_box.remove(&child);
        }

        let steps_snapshot = self.steps.borrow().clone();
        if steps_snapshot.is_empty() {
            let empty = adw::ActionRow::builder()
                .title("Пока нет шагов")
                .subtitle("Добавьте комбинацию клавиш или паузу кнопками ниже")
                .sensitive(false)
                .build();
            self.list_box.append(&empty);
            return;
        }

        let len = steps_snapshot.len();
        for (idx, step) in steps_snapshot.iter().enumerate() {
            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(&format!(
                    "{}. {}",
                    idx + 1,
                    step.summary()
                )))
                .build();

            let controls = gtk::Box::new(gtk::Orientation::Horizontal, 2);
            controls.set_valign(gtk::Align::Center);

            let up_btn = gtk::Button::builder()
                .icon_name("go-up-symbolic")
                .css_classes(["flat"])
                .sensitive(idx > 0)
                .tooltip_text("Выше")
                .build();
            let down_btn = gtk::Button::builder()
                .icon_name("go-down-symbolic")
                .css_classes(["flat"])
                .sensitive(idx + 1 < len)
                .tooltip_text("Ниже")
                .build();
            let del_btn = gtk::Button::builder()
                .icon_name("user-trash-symbolic")
                .css_classes(["flat"])
                .tooltip_text("Удалить шаг")
                .build();

            {
                let ed = Rc::clone(self);
                up_btn.connect_clicked(move |_| {
                    {
                        let mut v = ed.steps.borrow_mut();
                        if idx > 0 && idx < v.len() {
                            v.swap(idx, idx - 1);
                        }
                    }
                    ed.rebuild_list();
                    ed.emit_changed();
                });
            }
            {
                let ed = Rc::clone(self);
                down_btn.connect_clicked(move |_| {
                    {
                        let mut v = ed.steps.borrow_mut();
                        if idx + 1 < v.len() {
                            v.swap(idx, idx + 1);
                        }
                    }
                    ed.rebuild_list();
                    ed.emit_changed();
                });
            }
            {
                let ed = Rc::clone(self);
                del_btn.connect_clicked(move |_| {
                    {
                        let mut v = ed.steps.borrow_mut();
                        if idx < v.len() {
                            v.remove(idx);
                        }
                    }
                    ed.rebuild_list();
                    ed.emit_changed();
                });
            }

            controls.append(&up_btn);
            controls.append(&down_btn);
            controls.append(&del_btn);
            row.add_suffix(&controls);
            self.list_box.append(&row);
        }
    }
}

fn present_add_delay_step<F: Fn(MacroStep) + 'static>(parent: &impl IsA<gtk::Widget>, on_add: F) {
    let dialog = adw::Dialog::builder()
        .title("Добавить паузу")
        .content_width(360)
        .build();

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());

    let page = adw::PreferencesPage::new();
    let group = adw::PreferencesGroup::new();

    let adj = gtk::Adjustment::new(100.0, 5.0, 10000.0, 25.0, 100.0, 0.0);
    let spin = adw::SpinRow::builder()
        .title("Длительность (мс)")
        .adjustment(&adj)
        .build();
    group.add(&spin);
    page.add(&group);

    let add_btn = gtk::Button::builder()
        .label("Добавить")
        .css_classes(["suggested-action", "pill"])
        .halign(gtk::Align::Center)
        .margin_top(6)
        .margin_bottom(16)
        .build();

    let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
    content.append(&page);
    content.append(&add_btn);
    toolbar.set_content(Some(&content));
    dialog.set_child(Some(&toolbar));

    let dlg = dialog.clone();
    add_btn.connect_clicked(move |_| {
        on_add(MacroStep::Delay {
            ms: spin.value().round() as u64,
        });
        dlg.close();
    });

    dialog.present(Some(parent));
}

fn present_add_single_key_step<F: Fn(MacroStep) + 'static>(
    parent: &impl IsA<gtk::Widget>,
    is_down: bool,
    on_add: F,
) {
    let dialog = adw::Dialog::builder()
        .title(if is_down {
            "Зажать клавишу"
        } else {
            "Отпустить клавишу"
        })
        .content_width(380)
        .build();

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());

    let page = adw::PreferencesPage::new();
    let group = adw::PreferencesGroup::new();

    let labels: Vec<String> = KEY_CATALOG
        .iter()
        .map(|k| format!("{} — {}", k.display, k.category))
        .collect();
    let str_refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let model = gtk::StringList::new(&str_refs);

    let combo = adw::ComboRow::builder()
        .title("Клавиша")
        .model(&model)
        .enable_search(true)
        .build();
    group.add(&combo);
    page.add(&group);

    let add_btn = gtk::Button::builder()
        .label("Добавить")
        .css_classes(["suggested-action", "pill"])
        .halign(gtk::Align::Center)
        .margin_top(6)
        .margin_bottom(16)
        .build();

    let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
    content.append(&page);
    content.append(&add_btn);
    toolbar.set_content(Some(&content));
    dialog.set_child(Some(&toolbar));

    let dlg = dialog.clone();
    add_btn.connect_clicked(move |_| {
        let idx = combo.selected() as usize;
        if let Some(entry) = KEY_CATALOG.get(idx) {
            let step = if is_down {
                MacroStep::KeyDown {
                    key: entry.name.to_string(),
                }
            } else {
                MacroStep::KeyUp {
                    key: entry.name.to_string(),
                }
            };
            on_add(step);
        }
        dlg.close();
    });

    dialog.present(Some(parent));
}

fn present_add_combo_step<F: Fn(MacroStep) + 'static>(parent: &impl IsA<gtk::Widget>, on_add: F) {
    let dialog = adw::Dialog::builder()
        .title("Добавить комбинацию")
        .content_width(420)
        .build();

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());

    let page = adw::PreferencesPage::new();
    let group = adw::PreferencesGroup::new();

    let mods_row = adw::ActionRow::builder().title("Модификаторы").build();
    let mods_box = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    mods_box.set_valign(gtk::Align::Center);
    let t_ctrl = gtk::ToggleButton::with_label("Ctrl");
    let t_shift = gtk::ToggleButton::with_label("Shift");
    let t_alt = gtk::ToggleButton::with_label("Alt");
    let t_super = gtk::ToggleButton::with_label("Super");
    mods_box.append(&t_ctrl);
    mods_box.append(&t_shift);
    mods_box.append(&t_alt);
    mods_box.append(&t_super);
    mods_row.add_suffix(&mods_box);
    group.add(&mods_row);

    let labels: Vec<String> = KEY_CATALOG
        .iter()
        .map(|k| format!("{} ({})", k.display, k.category))
        .collect();
    let str_refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let model = gtk::StringList::new(&str_refs);

    let key_row = adw::ComboRow::builder()
        .title("Клавиша")
        .model(&model)
        .enable_search(true)
        .build();
    group.add(&key_row);

    let adj = gtk::Adjustment::new(20.0, 5.0, 2000.0, 5.0, 20.0, 0.0);
    let hold_row = adw::SpinRow::builder()
        .title("Удержание (мс)")
        .adjustment(&adj)
        .build();
    group.add(&hold_row);
    page.add(&group);

    let add_btn = gtk::Button::builder()
        .label("Добавить")
        .css_classes(["suggested-action", "pill"])
        .halign(gtk::Align::Center)
        .margin_top(6)
        .margin_bottom(16)
        .build();

    let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
    content.append(&page);
    content.append(&add_btn);
    toolbar.set_content(Some(&content));
    dialog.set_child(Some(&toolbar));

    let dlg = dialog.clone();
    add_btn.connect_clicked(move |_| {
        let mut keys = Vec::new();
        if t_ctrl.is_active() {
            keys.push("KEY_LEFTCTRL".to_string());
        }
        if t_shift.is_active() {
            keys.push("KEY_LEFTSHIFT".to_string());
        }
        if t_alt.is_active() {
            keys.push("KEY_LEFTALT".to_string());
        }
        if t_super.is_active() {
            keys.push("KEY_LEFTMETA".to_string());
        }
        let idx = key_row.selected() as usize;
        if let Some(entry) = KEY_CATALOG.get(idx)
            && !keys.iter().any(|k| k == entry.name)
        {
            keys.push(entry.name.to_string());
        }
        if !keys.is_empty() {
            on_add(MacroStep::Combo {
                keys,
                hold_ms: hold_row.value().round() as u64,
            });
        }
        dlg.close();
    });

    dialog.present(Some(parent));
}
