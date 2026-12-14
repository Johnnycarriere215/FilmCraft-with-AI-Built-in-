//! The window's own icon.
//!
//! On X11 the window carries its icon in `_NET_WM_ICON`, and the shell reads that property for the
//! window list, the window switcher and a frame the app does not draw. FilmCraft's window had the
//! property empty: the icon reaches the window in one X request, and a 256 pixel icon is 262 152
//! bytes, more than the 262 140 a request may carry, so the write failed and the property stayed
//! empty. [`decode`] shrinks the PNG to the largest square that fits, and the app sends it once with
//! [`egui::ViewportCommand::Icon`], which is the same request a later icon change makes.
//!
//! Wayland has no such property: there the icon comes from the app id and the desktop entry
//! (`dev_icon` on Linux), so this is harmless there.

/// The largest icon side whose `_NET_WM_ICON` write fits one X request: two cardinals for the size
/// and four bytes per pixel stay under the X protocol's 262 140 byte request limit.
const MAX_SIDE: u32 = 128;

/// The icon `png` describes, as the viewport command takes it, no larger than [`MAX_SIDE`] a side.
/// `None` when the PNG does not read.
pub fn decode(png: &[u8]) -> Option<egui::IconData> {
    let image = image::load_from_memory(png).ok()?.to_rgba8();
    let image = if image.width() > MAX_SIDE || image.height() > MAX_SIDE {
        let scale = MAX_SIDE as f32 / image.width().max(image.height()) as f32;
        let width = ((image.width() as f32 * scale).round() as u32).max(1);
        let height = ((image.height() as f32 * scale).round() as u32).max(1);
        image::imageops::resize(&image, width, height, image::imageops::FilterType::Lanczos3)
    } else {
        image
    };
    Some(egui::IconData { width: image.width(), height: image.height(), rgba: image.into_raw() })
}

#[cfg(test)]
mod tests {
    /// The window's icon decodes at a size one X request carries, so a broken PNG is caught here and
    /// not by a window with no icon.
    #[test]
    fn the_window_icon_decodes() {
        let png = include_bytes!("../../../assets/app-icon/hicolor/256x256/apps/ai.storyteller.filmcraft.png");
        let Some(icon) = super::decode(png) else { panic!("the 256 pixel logo decodes") };
        assert_eq!((icon.width, icon.height), (super::MAX_SIDE, super::MAX_SIDE), "the icon fits one X request");
        assert_eq!(icon.rgba.len() as u32, icon.width * icon.height * 4);
        assert!((2 + icon.width * icon.height) * 4 <= 262_140, "the _NET_WM_ICON write fits one request");
        assert!(icon.rgba.chunks_exact(4).any(|pixel| pixel[3] > 0), "the icon has visible pixels");
    }
}
