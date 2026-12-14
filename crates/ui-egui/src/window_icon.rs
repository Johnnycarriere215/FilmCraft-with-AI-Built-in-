//! The window's own icon.
//!
//! On X11 the window carries its icons in `_NET_WM_ICON`, and the shell reads that property for the
//! window list, the window switcher and a frame the app does not draw. FilmCraft's window had the
//! property empty: the one-icon request carried a 256 pixel icon, 262 152 bytes, more than the
//! 262 140 one X request may carry, so the write failed. Linux now writes the property itself with
//! one entry per size, each rendered from the master PNG, so the shell picks a sharp small icon
//! instead of shrinking one large one. Elsewhere the platform scales the window's icon itself, so
//! the app hands it the artwork at full size.
//!
//! Wayland has no such property: there the icon comes from the app id and the desktop entry
//! (`dev_icon` on Linux), so the write skips a window that is not X11.

/// The sizes the Linux window offers the desktop, smallest first. The total write is 33 870
/// cardinals, 135 480 bytes, well inside one X request.
#[cfg(target_os = "linux")]
const SIZES: [u32; 7] = [16, 24, 32, 48, 64, 96, 128];

/// Gives the window its icon. Call it once: the icon is set for the rest of the run.
pub fn apply(ctx: &egui::Context, frame: &eframe::Frame, png: &[u8]) {
    #[cfg(target_os = "linux")]
    {
        let _ = ctx;
        if let Err(error) = write_x11_icons(frame, png) {
            log::warn!("the window icons could not be written: {error}");
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = frame;
        match decode(png) {
            Some(icon) => ctx.send_viewport_cmd(egui::ViewportCommand::Icon(Some(std::sync::Arc::new(icon)))),
            None => log::warn!("the window icon could not be decoded"),
        }
    }
}

/// The icon `png` describes at its own size, as the viewport command takes it: a Retina screen draws
/// the application icon from this.
#[cfg(not(target_os = "linux"))]
fn decode(png: &[u8]) -> Option<egui::IconData> {
    let image = image::load_from_memory(png).ok()?.to_rgba8();
    Some(egui::IconData { width: image.width(), height: image.height(), rgba: image.into_raw() })
}

/// The `_NET_WM_ICON` value for `png`: each size in [`SIZES`], then its premultiplied ARGB pixels,
/// as the freedesktop specification lays them out.
#[cfg(target_os = "linux")]
fn x11_icons(png: &[u8]) -> Option<Vec<u32>> {
    let image = image::load_from_memory(png).ok()?.to_rgba8();
    let mut data = Vec::new();
    for side in SIZES {
        let icon = resize(&image, side);
        data.push(icon.width());
        data.push(icon.height());
        data.extend(icon.pixels().map(|pixel| {
            let (r, g, b, a) = (pixel[0] as u32, pixel[1] as u32, pixel[2] as u32, pixel[3] as u32);
            (a << 24) | ((r * a / 255) << 16) | ((g * a / 255) << 8) | (b * a / 255)
        }));
    }
    Some(data)
}

/// Writes `_NET_WM_ICON` on the window `frame` holds. A Wayland window has no such property, and is
/// left alone: its desktop entry carries the icon there.
#[cfg(target_os = "linux")]
fn write_x11_icons(frame: &eframe::Frame, png: &[u8]) -> Result<(), String> {
    use raw_window_handle::HasWindowHandle as _;
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, PropMode};
    use x11rb::wrapper::ConnectionExt as _;

    let Ok(handle) = frame.window_handle() else { return Ok(()) };
    let window = match handle.as_raw() {
        raw_window_handle::RawWindowHandle::Xlib(handle) => handle.window as u32,
        raw_window_handle::RawWindowHandle::Xcb(handle) => handle.window.get(),
        _ => return Ok(()),
    };
    let Some(data) = x11_icons(png) else { return Err("the icon PNG does not read".into()) };
    let (connection, _) = x11rb::connect(None).map_err(|error| error.to_string())?;
    let icon = connection.intern_atom(false, b"_NET_WM_ICON").map_err(|error| error.to_string())?.reply().map_err(|error| error.to_string())?.atom;
    connection
        .change_property32(PropMode::REPLACE, window, icon, AtomEnum::CARDINAL, &data)
        .map_err(|error| error.to_string())?
        .check()
        .map_err(|error| error.to_string())?;
    connection.flush().map_err(|error| error.to_string())
}

/// `image` fitted inside a `side` square, its edges kept and its pixels averaged down with a Lanczos
/// filter, so a small icon is crisp and not a jagged shrink.
#[cfg(target_os = "linux")]
fn resize(image: &image::RgbaImage, side: u32) -> image::RgbaImage {
    let scale = side as f32 / image.width().max(image.height()) as f32;
    let width = ((image.width() as f32 * scale).round() as u32).clamp(1, side);
    let height = ((image.height() as f32 * scale).round() as u32).clamp(1, side);
    if (width, height) == (image.width(), image.height()) {
        return image.clone();
    }
    image::imageops::resize(image, width, height, image::imageops::FilterType::Lanczos3)
}

#[cfg(test)]
mod tests {
    const MASTER: &[u8] = include_bytes!("../../../assets/app-icon/filmcraft-1024.png");

    /// Every size the desktop asks for is there, smallest first, each one the size it says it is,
    /// and the whole write fits one X request.
    #[cfg(target_os = "linux")]
    #[test]
    fn every_window_icon_size_is_written() {
        let data = super::x11_icons(MASTER).expect("the master logo reads");
        let mut at = 0;
        let mut sizes = Vec::new();
        while at + 1 < data.len() {
            let (width, height) = (data[at], data[at + 1]);
            assert_eq!(width, height, "an icon is square");
            sizes.push(width);
            at += 2 + (width * height) as usize;
        }
        assert_eq!(sizes, super::SIZES, "one entry per size, smallest first");
        assert_eq!(at, data.len(), "every entry is whole");
        assert!(data.len() * 4 <= 262_140, "the whole write fits one X request");
    }

    /// The application icon the platform scales decodes at the artwork's own size, so a Retina
    /// screen and a large Dock draw the logo sharp.
    #[cfg(not(target_os = "linux"))]
    #[test]
    fn the_window_icon_decodes() {
        let Some(icon) = super::decode(MASTER) else { panic!("the master logo decodes") };
        assert_eq!((icon.width, icon.height), (1024, 1024), "the artwork's own size");
        assert_eq!(icon.rgba.len() as u32, icon.width * icon.height * 4);
        assert!(icon.rgba.chunks_exact(4).any(|pixel| pixel[3] > 0), "the icon has visible pixels");
    }
}
