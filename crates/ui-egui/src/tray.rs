//! The tray icon and the background run.
//!
//! FilmCraft keeps running when its window closes: the window goes away, the app and its agent
//! terminals stay, and the tray icon is the one way back in or out. Stop in its menu is the only
//! full quit, so a close never ends a render, an export or a running agent.
//!
//! Linux only, and only where the window can be hidden. A Linux window opens on X11 when
//! `DISPLAY` is set (craft-libs' `prefer_x11`, unless `CRAFT_WAYLAND` asks for Wayland), and
//! winit's Wayland `set_visible` does nothing: a native Wayland window cannot be put away, so
//! there a close quits as before (the agent terminals keep running in their own host processes
//! either way). The icon is a StatusNotifierItem (KDE/freedesktop), which every modern panel
//! shows; it carries the app's own icon, so it looks like FilmCraft and not a generic dot.
//!
//! The app polls the menu's commands each logic pass ([`poll`]), which runs while the window is
//! hidden too; the menu wakes it with a repaint, so a hidden FilmCraft never waits on a timer to
//! answer.

use std::sync::{Mutex, OnceLock};

/// What the tray menu asks of the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// Bring the window back.
    Show,
    /// Stop FilmCraft: the one full quit, its agent terminals with it.
    Stop,
}

/// Whether this session can keep the window out of sight, which is what the background run needs.
/// Linux on X11 or XWayland: a Wayland window cannot be hidden (winit's `set_visible` is a no-op
/// there), so a close has to quit as it did before.
pub fn supported() -> bool {
    cfg!(target_os = "linux") && std::env::var_os("DISPLAY").is_some_and(|display| !display.is_empty()) && std::env::var_os("CRAFT_WAYLAND").is_none()
}

/// Start the tray icon and keep the window's context for its commands. `Ok`-like `true` once the
/// icon is up; `false` when this session cannot show one, and then the app quits on a close as
/// before. Never fatal: a tray that cannot start only costs the background run.
pub fn start(ctx: &egui::Context) -> bool {
    let _ = context().set(ctx.clone());
    if !supported() {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        static STARTED: OnceLock<bool> = OnceLock::new();
        *STARTED.get_or_init(|| match spawn() {
            Ok(handle) => {
                // The service runs on its own thread; the handle keeps it reachable.
                let _ = handle_slot().set(handle);
                true
            }
            Err(error) => {
                log::warn!("tray icon not shown, so a window close quits: {error}");
                false
            }
        })
    }
    #[cfg(not(target_os = "linux"))]
    false
}

/// Put the window away: the app stays up behind the tray icon.
pub fn hide(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
    // A hidden window gets no events: keep the clock, the auto-save and the tray's replies moving.
    ctx.request_repaint_after(std::time::Duration::from_millis(500));
}

/// Bring the window back in front, as the tray's Show and a left click on the icon do.
fn restore(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
}

/// The window's context, once the app has one: a menu pick wakes it.
fn context() -> &'static OnceLock<egui::Context> {
    static CONTEXT: OnceLock<egui::Context> = OnceLock::new();
    &CONTEXT
}

/// The commands the menu posted, oldest first.
fn queue() -> &'static Mutex<Vec<Command>> {
    static QUEUE: OnceLock<Mutex<Vec<Command>>> = OnceLock::new();
    QUEUE.get_or_init(|| Mutex::new(Vec::new()))
}

/// The next command the menu posted, or `None`.
pub fn next_command() -> Option<Command> {
    queue().lock().ok().and_then(|mut queue| queue.pop())
}

/// Post a command from the tray's thread: it runs in the app's next logic pass.
#[cfg(target_os = "linux")]
fn post(command: Command) {
    if let Ok(mut queue) = queue().lock() {
        queue.push(command);
    }
    if let Some(ctx) = context().get() {
        ctx.request_repaint();
    }
}

/// Act on what the tray asked, last in the app's logic pass: the one full quit is Stop here.
pub(crate) fn poll(ctx: &egui::Context, app: &mut crate::FilmcraftApp) {
    while let Some(command) = next_command() {
        match command {
            Command::Show => {
                restore(ctx);
                app.hidden_to_tray = false;
            }
            Command::Stop => {
                // The close is a real one now, and the window must be on screen while the save
                // prompt asks about unsaved changes.
                app.tray_stop = true;
                restore(ctx);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}

#[cfg(target_os = "linux")]
type Handle = ksni::blocking::Handle<Item>;

#[cfg(target_os = "linux")]
fn handle_slot() -> &'static OnceLock<Handle> {
    static HANDLE: OnceLock<Handle> = OnceLock::new();
    &HANDLE
}

/// Show the tray icon: Show, Stop, and the app's logo.
#[cfg(target_os = "linux")]
fn spawn() -> Result<Handle, ksni::Error> {
    use ksni::blocking::TrayMethods as _;
    // The desktop may start the app before its panel's StatusNotifierWatcher is listening; the
    // item then waits for it instead of failing the start.
    Item.assume_sni_available(true).spawn()
}

/// The tray item: FilmCraft's logo, its title, and the two commands of the background run.
#[cfg(target_os = "linux")]
struct Item;

#[cfg(target_os = "linux")]
impl ksni::Tray for Item {
    fn id(&self) -> String {
        crate::os_window::APP_ID.to_string()
    }

    fn title(&self) -> String {
        crate::os_window::name().to_string()
    }

    fn icon_name(&self) -> String {
        crate::os_window::APP_ID.to_string()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        icons().to_vec()
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::ApplicationStatus
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            icon_name: crate::os_window::APP_ID.to_string(),
            icon_pixmap: icons().to_vec(),
            title: crate::os_window::name().to_string(),
            description: crate::i18n::t("FilmCraft keeps running here when its window closes").to_string(),
        }
    }

    /// A left click on the icon is Show.
    fn activate(&mut self, _x: i32, _y: i32) {
        post(Command::Show);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::StandardItem;
        vec![
            StandardItem { label: crate::i18n::t("Show FilmCraft").to_string(), activate: Box::new(|_| post(Command::Show)), ..Default::default() }.into(),
            ksni::MenuItem::Separator,
            StandardItem { label: crate::i18n::t("Stop FilmCraft").to_string(), activate: Box::new(|_| post(Command::Stop)), ..Default::default() }.into(),
        ]
    }
}

/// The app's logo for the panel: the same PNG sizes the window icon has, in the ARGB32 the
/// StatusNotifierItem wants. A missing file only costs the icon, never the tray.
#[cfg(target_os = "linux")]
fn icons() -> &'static [ksni::Icon] {
    static ICONS: OnceLock<Vec<ksni::Icon>> = OnceLock::new();
    ICONS.get_or_init(|| {
        const SIZES: [(&[u8], u16); 2] = [
            (include_bytes!("../../../assets/app-icon/hicolor/32x32/apps/ai.storyteller.filmcraft.png"), 32),
            (include_bytes!("../../../assets/app-icon/hicolor/64x64/apps/ai.storyteller.filmcraft.png"), 64),
        ];
        SIZES.into_iter().filter_map(|(png, size)| argb32(png, size)).collect()
    })
}

/// One PNG as the ARGB32 (network byte order) image the item carries.
#[cfg(target_os = "linux")]
fn argb32(png: &[u8], size: u16) -> Option<ksni::Icon> {
    let image = image::load_from_memory(png).ok()?.to_rgba8();
    let [width, height] = [image.width(), image.height()];
    if width != u32::from(size) || height != u32::from(size) {
        return None;
    }
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for pixel in image.pixels() {
        let [red, green, blue, alpha] = pixel.0;
        data.extend_from_slice(&[alpha, red, green, blue]);
    }
    Some(ksni::Icon { width: size.into(), height: size.into(), data })
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// Both icon sizes the tray carries decode, at the very size the panel gets.
    #[test]
    fn the_tray_icons_decode() {
        let icons = icons();
        assert_eq!(icons.len(), 2, "the 32 and 64 pixel logos");
        for icon in icons {
            assert!(icon.width >= 32 && icon.width == icon.height);
            assert_eq!(icon.data.len(), (icon.width * icon.height * 4) as usize);
        }
    }

    /// The menu posts, and the app takes each command once.
    #[test]
    fn the_menu_commands_queue_in_order() {
        post(Command::Show);
        post(Command::Stop);
        assert_eq!(next_command(), Some(Command::Stop));
        assert_eq!(next_command(), Some(Command::Show));
        assert_eq!(next_command(), None);
    }
}
