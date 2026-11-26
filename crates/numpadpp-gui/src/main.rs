mod ipc_client;
mod tray;
mod ui;

use adw::prelude::*;
use gtk4 as gtk;
use gtk4::gdk;
use libadwaita as adw;
use numpadpp_core::APP_ID;

use crate::ui::window::MainWindow;

fn load_css() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(include_str!("style.css"));
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

fn main() -> gtk::glib::ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "numpadpp_gui=info,numpadpp_core=info".into()),
        )
        .init();

    let app = adw::Application::builder().application_id(APP_ID).build();

    app.connect_startup(|app| {
        load_css();
        app.set_accels_for_action("win.quit", &["<primary>q"]);
    });

    app.connect_activate(|app| {
        if let Some(win) = app
            .active_window()
            .or_else(|| app.windows().into_iter().next())
        {
            win.set_visible(true);
            win.present();
            return;
        }
        let main_window = MainWindow::build(app);
        main_window.window.present();
    });

    app.run()
}
