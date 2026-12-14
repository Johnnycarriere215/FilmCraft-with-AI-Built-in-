//! Headless UI test of the music browser (`music-browser`, off by default): File ▸ Import ▸
//! Music Browser… opens its dialog, and the app keeps drawing with the dialog open. The search
//! itself needs the network, so the pure parts are tested in `panels::music_browser`'s own tests.
#![cfg(feature = "music-browser")]

use crate::support::{Drive, Launch, driver};
use serde_json::json;

driver! {
    /// The plain driver: the harness and the control channel.
    Driver
}

/// The File menu lists the music browser under Import, and invoking the row opens the dialog the
/// app keeps drawing over until it is closed.
#[test]
fn the_file_menu_opens_the_music_browser() {
    let mut d = Driver::demo();
    let rows = d.ok("ui.menu.list", json!({}));
    let row = rows.as_array().into_iter().flatten().find(|row| row["id"] == json!("file.musicBrowser")).cloned().expect("the menu lists the music browser");
    assert_eq!(row["path"], json!(["File", "Import"]), "{row}");
    assert_eq!(row["enabled"], json!(true), "a project is open: {row}");
    assert_eq!(row["label"], json!("Music Browser…"), "{row}");

    assert!(!d.has("musicBrowser.search"), "the dialog starts closed");
    let opened = d.menu("file.musicBrowser");
    assert_eq!(opened["musicBrowser"], json!(true), "{opened}");
    d.frames(3);
    assert!(d.has("musicBrowser.search"), "the row opens the dialog");
    assert!(d.has("panel.Program"), "the app keeps drawing its panels with the dialog open");

    d.click("musicBrowser.close");
    d.frames(3);
    assert!(!d.has("musicBrowser.search"), "the dialog closes again");
}
