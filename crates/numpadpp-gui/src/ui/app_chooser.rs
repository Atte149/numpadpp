use adw::prelude::*;
use gtk4 as gtk;
use gtk4::glib;
use libadwaita as adw;
use numpadpp_core::desktop::{DesktopApp, list_installed_apps};
use std::rc::Rc;

pub fn present_app_chooser<F>(parent: &impl IsA<gtk::Widget>, apps_cache: Rc<Vec<DesktopApp>>, on_pick: F)
where
    F: Fn(DesktopApp) + 'static,
{
    let apps = if apps_cache.is_empty() {
        Rc::new(list_installed_apps())
    } else {
        apps_cache
    };

    let dialog = adw::Dialog::builder()
        .title("Выбор приложения")
        .content_width(500)
        .content_height(560)
        .build();

    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    toolbar.add_top_bar(&header);

    let search = gtk::SearchEntry::builder()
        .placeholder_text("Поиск приложения…")
        .margin_start(12)
        .margin_end(12)
        .margin_top(8)
        .margin_bottom(8)
        .hexpand(true)
        .build();

    let list_box = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .margin_start(12)
        .margin_end(12)
        .margin_top(6)
        .margin_bottom(12)
        .build();

    let scrolled = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&list_box)
        .build();

    let content = gtk::Box::new(gtk::Orientation::Vertical, 4);
    content.append(&search);
    content.append(&scrolled);
    toolbar.set_content(Some(&content));
    dialog.set_child(Some(&toolbar));

    let on_pick = Rc::new(on_pick);

    let populate = {
        let list_box = list_box.clone();
        let apps = Rc::clone(&apps);
        let dialog = dialog.clone();
        let on_pick = Rc::clone(&on_pick);
        move |query: &str| {
            while let Some(child) = list_box.first_child() {
                list_box.remove(&child);
            }
            let q = query.trim().to_lowercase();
            let mut count = 0usize;
            for app in apps.iter() {
                if !q.is_empty()
                    && !app.name.to_lowercase().contains(&q)
                    && !app.comment.to_lowercase().contains(&q)
                    && !app.desktop_id.to_lowercase().contains(&q)
                {
                    continue;
                }
                count += 1;
                let row = adw::ActionRow::builder()
                    .title(glib::markup_escape_text(&app.name))
                    .subtitle(glib::markup_escape_text(if app.comment.is_empty() {
                        &app.desktop_id
                    } else {
                        &app.comment
                    }))
                    .activatable(true)
                    .build();

                let icon_name = app
                    .icon
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("application-x-executable-symbolic");
                let icon = if icon_name.starts_with('/') {
                    gtk::Image::from_file(icon_name)
                } else {
                    gtk::Image::from_icon_name(icon_name)
                };
                icon.set_pixel_size(32);
                row.add_prefix(&icon);

                let badge = gtk::Label::builder()
                    .label(app.source.label())
                    .css_classes(["pill-badge"])
                    .valign(gtk::Align::Center)
                    .build();
                row.add_suffix(&badge);

                let app_clone = app.clone();
                let dlg = dialog.clone();
                let cb = Rc::clone(&on_pick);
                row.connect_activated(move |_| {
                    cb(app_clone.clone());
                    dlg.close();
                });

                list_box.append(&row);
            }

            if count == 0 {
                let empty = adw::ActionRow::builder()
                    .title("Приложения не найдены")
                    .subtitle("Попробуйте изменить поисковый запрос")
                    .sensitive(false)
                    .build();
                list_box.append(&empty);
            }
        }
    };

    populate("");
    search.connect_search_changed(move |entry| {
        populate(&entry.text());
    });

    dialog.present(Some(parent));
    search.grab_focus();
}
