//! The background run: a window close puts the app in the background (the tray icon brings the window back, and its
//! Stop is the one full quit), so the agent terminals keep running. A close the user confirmed, or a script's quit,
//! still ends it.

use std::sync::mpsc::channel;

use crate::support::{Drive, builder, demo_session, driver, start};
use egui::ViewportCommand;
use filmcraft_ui_egui::{FilmcraftApp, framework::install_headless};
use serde_json::json;

driver!(Driver);

impl Driver {
    /// The demo project in an app that runs in the background after its window closes. The tray icon itself needs a
    /// desktop; the close path is what these check.
    fn background() -> Self {
        let session = demo_session();
        let (tx, rx) = channel();
        let harness = builder().build_eframe(move |cc| {
            install_headless(&cc.egui_ctx);
            let mut app = FilmcraftApp::new(session, &cc.egui_ctx).with_control(rx);
            app.background_close = true;
            app
        });
        start(Driver { harness, tx })
    }

    /// The window system asks the window to close, as its Close button and Cmd+Q do.
    fn request_close(&mut self) {
        self.harness.input_mut().viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
        self.frames(1);
    }

    /// The app sent `cmd` to the main window in the last frame.
    fn sent(&self, cmd: &ViewportCommand) -> bool {
        self.harness.output().viewport_output.get(&egui::ViewportId::ROOT).is_some_and(|v| v.commands.contains(cmd))
    }

    /// Whether the save prompt is open.
    fn prompt(&mut self) -> bool {
        self.ok("ui.inspect", json!({}))["dialogs"].as_array().is_some_and(|dialogs| dialogs.iter().any(|dialog| dialog["key"] == "quit"))
    }
}

/// A close is not a quit: the window goes away, the app and its agent terminals stay, and nothing asks about unsaved
/// changes, because nothing is lost while the app is still running.
#[test]
fn a_closed_window_hides_instead_of_quitting() {
    let mut d = Driver::background();
    d.frames(2);
    d.exec("markers.markIn", json!({"seconds": 1.0}));
    assert!(d.app().session.is_dirty());
    d.request_close();
    assert!(d.sent(&ViewportCommand::CancelClose), "the app stays up");
    assert!(d.sent(&ViewportCommand::Visible(false)), "the window goes away");
    assert!(!d.sent(&ViewportCommand::Close), "the window is not closed");
    assert!(d.app().hidden_to_tray);
    assert!(!d.prompt(), "a hide loses nothing, so it asks nothing");
}

/// The tray's Stop, and the control channel's `app.quit`, ask for a real close: it ends the app, not the window.
#[test]
fn a_quit_that_was_asked_for_still_ends_the_app() {
    let mut d = Driver::background();
    d.frames(2);
    d.ok("app.quit", json!({}));
    assert!(d.app().quit_confirmed);
    d.request_close();
    assert!(!d.sent(&ViewportCommand::CancelClose), "the quit's close is not held");
    assert!(!d.sent(&ViewportCommand::Visible(false)), "no hide on the way out");
}
