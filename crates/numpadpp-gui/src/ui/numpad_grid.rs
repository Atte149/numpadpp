use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use numpadpp_core::config::{Action, Profile};
use numpadpp_core::desktop::DesktopApp;
use numpadpp_core::keycode::{STANDARD_18_KEY_LAYOUT, human_key_label, is_in_standard_18_layout};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use std::time::Duration;

#[derive(Clone)]
struct KeyTile {
    button: gtk::ToggleButton,
    cap: gtk::Label,
    icon: gtk::Image,
    summary: gtk::Label,
}

pub struct NumpadGridWidget {
    pub root: gtk::Box,
    tiles: RefCell<HashMap<String, KeyTile>>,
    extra_flow: gtk::FlowBox,
    capture_btn: gtk::Button,
    selected_key: RefCell<String>,
    suppress_toggle: Cell<bool>,
    on_select: RefCell<Option<Rc<dyn Fn(String)>>>,
    on_capture_click: RefCell<Option<Rc<dyn Fn()>>>,
}

impl NumpadGridWidget {
    pub fn new() -> Rc<Self> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 14);
        root.set_margin_top(12);
        root.set_margin_bottom(16);
        root.set_margin_start(16);
        root.set_margin_end(16);
        root.set_valign(gtk::Align::Start);

        let chassis = gtk::Box::new(gtk::Orientation::Vertical, 0);
        chassis.add_css_class("numpad-chassis");
        chassis.set_halign(gtk::Align::Center);

        let grid = gtk::Grid::builder()
            .row_spacing(8)
            .column_spacing(8)
            .column_homogeneous(true)
            .row_homogeneous(true)
            .build();
        chassis.append(&grid);
        root.append(&chassis);

        // Компактная секция доп. клавиш
        let extra_header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        extra_header.set_margin_top(4);
        let extra_title = gtk::Label::builder()
            .label("Доп. клавиши")
            .halign(gtk::Align::Start)
            .hexpand(true)
            .css_classes(["caption-heading", "dim-label"])
            .build();
        let capture_btn = gtk::Button::builder()
            .label("+ Добавить нажатием")
            .css_classes(["flat", "quick-preset-chip"])
            .tooltip_text("Нажмите нестандартную клавишу (Calc, Tab, = и др.) на физическом нампаде")
            .build();
        extra_header.append(&extra_title);
        extra_header.append(&capture_btn);
        root.append(&extra_header);

        let extra_flow = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .row_spacing(6)
            .column_spacing(6)
            .max_children_per_line(3)
            .homogeneous(false)
            .build();
        root.append(&extra_flow);

        let widget = Rc::new(Self {
            root,
            tiles: RefCell::new(HashMap::new()),
            extra_flow,
            capture_btn: capture_btn.clone(),
            selected_key: RefCell::new("KEY_KP7".to_string()),
            suppress_toggle: Cell::new(false),
            on_select: RefCell::new(None),
            on_capture_click: RefCell::new(None),
        });

        for slot in STANDARD_18_KEY_LAYOUT {
            let tile = widget.create_tile(slot.key_name, slot.cap_label, false);
            grid.attach(&tile.button, slot.col, slot.row, slot.col_span, slot.row_span);
            widget.tiles.borrow_mut().insert(slot.key_name.to_string(), tile);
        }

        {
            let w = Rc::clone(&widget);
            capture_btn.connect_clicked(move |_| {
                let cb = w.on_capture_click.borrow().clone();
                if let Some(cb) = cb {
                    cb();
                }
            });
        }

        widget.set_selected("KEY_KP7");
        widget
    }

    fn create_tile(self: &Rc<Self>, key_name: &str, cap_label: &str, is_extra: bool) -> KeyTile {
        let btn = gtk::ToggleButton::new();
        btn.add_css_class("numpad-key");
        if is_extra {
            btn.add_css_class("extra-key");
        }
        btn.set_tooltip_text(Some(&format!("{} ({})", human_key_label(key_name), key_name)));

        let vbox = gtk::Box::new(gtk::Orientation::Vertical, 4);
        vbox.set_valign(gtk::Align::Fill);
        vbox.set_hexpand(true);

        let top_row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let cap = gtk::Label::builder()
            .label(cap_label)
            .halign(gtk::Align::Start)
            .valign(gtk::Align::Start)
            .hexpand(true)
            .css_classes(["key-cap"])
            .build();
        let icon = gtk::Image::builder()
            .pixel_size(18)
            .halign(gtk::Align::End)
            .valign(gtk::Align::Start)
            .visible(false)
            .build();
        top_row.append(&cap);
        top_row.append(&icon);

        let summary = gtk::Label::builder()
            .label("")
            .halign(gtk::Align::Start)
            .valign(gtk::Align::End)
            .vexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(9)
            .css_classes(["key-summary"])
            .visible(false)
            .build();

        vbox.append(&top_row);
        vbox.append(&summary);
        btn.set_child(Some(&vbox));

        let key_str = key_name.to_string();
        let w = Rc::clone(self);
        btn.connect_toggled(move |b| {
            if w.suppress_toggle.get() {
                return;
            }
            if !b.is_active() {
                if *w.selected_key.borrow() == key_str {
                    w.suppress_toggle.set(true);
                    b.set_active(true);
                    w.suppress_toggle.set(false);
                }
                return;
            }
            w.set_selected(&key_str);
            let cb = w.on_select.borrow().clone();
            if let Some(cb) = cb {
                cb(key_str.clone());
            }
        });

        KeyTile {
            button: btn,
            cap,
            icon,
            summary,
        }
    }

    pub fn connect_key_selected<F: Fn(String) + 'static>(&self, cb: F) {
        *self.on_select.borrow_mut() = Some(Rc::new(cb));
    }

    pub fn connect_capture_requested<F: Fn() + 'static>(&self, cb: F) {
        *self.on_capture_click.borrow_mut() = Some(Rc::new(cb));
    }

    pub fn set_capture_active(&self, active: bool) {
        if active {
            self.capture_btn.set_label("Нажмите на нампаде…");
            self.capture_btn.remove_css_class("flat");
            self.capture_btn.add_css_class("suggested-action");
        } else {
            self.capture_btn.set_label("+ Добавить нажатием");
            self.capture_btn.remove_css_class("suggested-action");
            self.capture_btn.add_css_class("flat");
        }
    }

    pub fn set_selected(&self, key_name: &str) {
        *self.selected_key.borrow_mut() = key_name.to_string();
        self.suppress_toggle.set(true);
        let tiles_snapshot: Vec<(String, gtk::ToggleButton)> = self
            .tiles
            .borrow()
            .iter()
            .map(|(k, t)| (k.clone(), t.button.clone()))
            .collect();
        for (name, btn) in tiles_snapshot {
            btn.set_active(name == key_name);
        }
        self.suppress_toggle.set(false);
    }

    pub fn refresh_from_profile(
        self: &Rc<Self>,
        profile: &Profile,
        extra_discovered: &[String],
        apps_by_id: &HashMap<String, DesktopApp>,
    ) {
        let mut extra_set = BTreeSet::new();
        for key in profile.bindings.keys() {
            if !is_in_standard_18_layout(key) {
                extra_set.insert(key.clone());
            }
        }
        for key in extra_discovered {
            if !is_in_standard_18_layout(key) {
                extra_set.insert(key.clone());
            }
        }

        while let Some(child) = self.extra_flow.first_child() {
            self.extra_flow.remove(&child);
        }
        self.tiles
            .borrow_mut()
            .retain(|k, _| is_in_standard_18_layout(k));

        self.extra_flow.set_visible(!extra_set.is_empty());
        for key in extra_set {
            let cap = human_key_label(&key);
            let tile = self.create_tile(&key, &cap, true);
            self.extra_flow.append(&tile.button);
            self.tiles.borrow_mut().insert(key, tile);
        }

        let current_sel = self.selected_key.borrow().clone();
        let tiles_snapshot: Vec<(String, KeyTile)> = self
            .tiles
            .borrow()
            .iter()
            .map(|(k, t)| (k.clone(), t.clone()))
            .collect();

        self.suppress_toggle.set(true);
        for (name, tile) in tiles_snapshot {
            tile.button.set_active(name == current_sel);
            if let Some(binding) = profile.bindings.get(&name)
                && !matches!(binding.action, Action::Disabled)
            {
                tile.button.add_css_class("bound");
                tile.cap.remove_css_class("key-cap-muted");
                tile.cap.add_css_class("key-cap");

                // Показываем реальную иконку приложения, если это LaunchApp!
                let mut set_app_icon = false;
                if let Action::LaunchApp { desktop_id, .. } = &binding.action
                    && let Some(app) = apps_by_id.get(desktop_id)
                    && let Some(ic) = app.icon.as_deref().filter(|s| !s.is_empty())
                {
                    if ic.starts_with('/') {
                        tile.icon.set_from_file(Some(ic));
                    } else {
                        tile.icon.set_icon_name(Some(ic));
                    }
                    set_app_icon = true;
                }
                if !set_app_icon {
                    tile.icon.set_icon_name(Some(binding.action.icon_name()));
                }
                tile.icon.set_visible(true);
                tile.summary.set_text(&binding.display_summary());
                tile.summary.set_visible(true);
            } else {
                tile.button.remove_css_class("bound");
                tile.cap.remove_css_class("key-cap");
                tile.cap.add_css_class("key-cap-muted");
                tile.icon.set_visible(false);
                tile.summary.set_text("");
                tile.summary.set_visible(false);
            }
        }
        self.suppress_toggle.set(false);
    }

    pub fn flash_key(&self, key_name: &str, pressed: bool) {
        let Some(tile) = self.tiles.borrow().get(key_name).cloned() else {
            return;
        };
        if pressed {
            tile.button.add_css_class("key-live-active");
            let btn = tile.button.clone();
            glib::timeout_add_local_once(Duration::from_millis(420), move || {
                btn.remove_css_class("key-live-active");
            });
        } else {
            tile.button.remove_css_class("key-live-active");
        }
    }
}
