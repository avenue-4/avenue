//! This exists only in Avenue: the application's icon (the AV4 mark), embedded in the executable.
//!
//! The front end shows it wherever the OS shows a running program: the Dock and the app switcher on macOS
//! (`NSApplication`'s icon image, since a bare executable has no bundle icon), the window's title bar, taskbar and
//! Alt+Tab entry on Windows and on Linux window managers (winit's window icon). The Windows executable also carries
//! the `.ico` form as a resource (`build.rs`), for Explorer.

/// The icon as a 512x512 PNG.
pub const PNG: &[u8] = include_bytes!("../../assets/av4-512.png");

/// An icon decoded to 8-bit RGBA, row by row from the top.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconRgba {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// The embedded icon ([`PNG`]) as RGBA pixels; `None` if it does not decode.
pub fn rgba() -> Option<IconRgba> {
    decode(PNG)
}

/// A PNG decoded to 8-bit RGBA, whatever its colour type and depth (palette, grey, 16-bit and alpha-less images are
/// expanded); `None` when it is not a PNG.
pub fn decode(bytes: &[u8]) -> Option<IconRgba> {
    let mut decoder = png::Decoder::new(bytes);
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 0xFF]).collect(),
        png::ColorType::GrayscaleAlpha => buf.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 0xFF]).collect(),
        // Expanded to RGB by `normalize_to_color8`.
        png::ColorType::Indexed => return None,
    };
    Some(IconRgba { rgba, width: info.width, height: info.height })
}

#[cfg(test)]
mod tests {
    /// Behaviour: the embedded icon decodes to 512x512 RGBA pixels, four bytes each, with some opaque and some
    /// transparent pixels (a mark on a clear background, not a blank or a solid square).
    /// Why: the window icon and the Dock icon are made from these pixels at startup; a broken or wrongly sized
    /// asset would leave the generic executable icon in the Dock.
    #[test]
    fn embedded_icon_decodes_to_512_square_rgba() {
        let icon = super::rgba().expect("the embedded icon decodes");
        assert_eq!((icon.width, icon.height), (512, 512));
        assert_eq!(icon.rgba.len(), 512 * 512 * 4);
        let alpha = || icon.rgba.chunks_exact(4).map(|p| p[3]);
        assert!(alpha().any(|a| a == 0xFF), "some opaque pixels");
        assert!(alpha().any(|a| a < 0xFF), "some clear pixels");
    }

    /// Behaviour: bytes that are not a PNG give no icon instead of a panic.
    /// Why: the front end then keeps the OS's default icon.
    #[test]
    fn garbage_is_not_an_icon() {
        assert_eq!(super::decode(b"not a png"), None);
    }
}
