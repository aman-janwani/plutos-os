//! Test-rig probe: one 400×100 gtk4-layer-shell surface on the top layer,
//! anchored top-left, holding a WebKit view whose page is blue and echoes
//! its text field into `document.title`. The field sits clear of the
//! top-left corner, where the rig samples the page colour. Prints `loaded`
//! once the page has loaded and `title=<text>` on every title change.
//! Never packaged.

use std::io::Write;

use gtk4::prelude::*;
use gtk4::{gio, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use webkit6::prelude::*;

const PAGE: &str = r#"<!doctype html>
<html><body style="margin:0;background:#8FB0FF">
<input id="t" autofocus style="position:absolute;left:200px;top:50px"
 oninput="document.title = this.value">
</body></html>"#;

fn say(line: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

fn build(app: &gtk4::Application) {
    let window = gtk4::ApplicationWindow::new(app);
    window.init_layer_shell();
    window.set_layer(Layer::Top);
    window.set_anchor(Edge::Top, true);
    window.set_anchor(Edge::Left, true);
    window.set_keyboard_mode(KeyboardMode::Exclusive);
    window.set_default_size(400, 100);

    let session = webkit6::NetworkSession::new_ephemeral();
    let view = webkit6::WebView::builder()
        .network_session(&session)
        .build();
    if let Some(context) = view.context() {
        context.set_cache_model(webkit6::CacheModel::DocumentViewer);
    }
    view.connect_load_changed(|_, event| {
        if event == webkit6::LoadEvent::Finished {
            say("loaded");
        }
    });
    view.connect_title_notify(|view| {
        let title = view.title().unwrap_or_default();
        if !title.is_empty() {
            say(&format!("title={title}"));
        }
    });
    view.load_html(PAGE, None);

    window.set_child(Some(&view));
    window.present();
    view.grab_focus();
}

fn main() -> glib::ExitCode {
    let app = gtk4::Application::builder()
        .application_id("org.pikkoos.RigProbe")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.connect_activate(build);
    app.run_with_args::<&str>(&[])
}
