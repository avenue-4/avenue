//! The browser draws these images itself when the control manager supplies none: default icons (18 x 17), the parent and new-directory button strips (84 x 22, four 21-pixel frames), and the drive-list arrow (64 x 15, four 16-pixel frames).
//! Colours come from the browser's fill-colour helper. Drawing uses buffer fill and line calls inside lock/unlock pairs.

use std::rc::Rc;

use framework::math::Rect;

use super::{WinFileBrowser, WinFileBrowserInterface};
use crate::controls::graph::rzdraw;
use crate::draw::BufferInterface;
use crate::services;
use crate::win::WinInterface;

/// Lock flags of the drawing (Lock / Unlock immediates).
pub mod lock {
    pub const FILL: u32 = 0x8001;
    pub const LINE: u32 = 0x8004;
    pub const BLT: u32 = 0x8010;
    pub const ELLIPSE: u32 = 0x8100;
    pub const CIRCLE: u32 = 0x8200;
}

/// Colour type passed to buffer init; its low word is 3.
pub const BUFFER_COLOR_TYPE: u32 = 3;
/// `LoadDefaultIcon`: the icons are 18 x 17, side by side in
/// SystemBMP(0xA8963EEA).
pub const ICON_W: i32 = 18;
pub const ICON_H: i32 = 17;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
pub const SYS_BMP_ICONS: i32 = 0xA896_3EEAu32 as i32;

/// Asks the graphic system for a buffer. The class-object lookup is skipped here, because the `Window`
/// classes it knows about cannot make this buffer type, so the graphic system creates it directly.
pub fn create_buffer() -> Option<Rc<dyn BufferInterface>> {
    services::gs().and_then(|gs| gs.create_buffer())
}

/// A line: (x1, y1, x2, y2, colour).
type L = (i32, i32, i32, i32, u32);

fn lines(buf: &dyn BufferInterface, list: &[L]) {
    for &(x1, y1, x2, y2, c) in list {
        buf.draw_line(x1, y1, x2, y2, c, 1);
    }
}

fn fill(buf: &dyn BufferInterface, c: u32, l: i32, t: i32, r: i32, b: i32) {
    // Fill takes the color and the left, top, right and bottom edges. Here they are passed to fill
    // as a rectangle.
    buf.fill(c, &Rect::new(l, t, r, b), None);
}

impl WinFileBrowser {
    /// Creates a new 18 x 17 buffer for the icon type. If the system bitmap is available, the icon is blitted from x = type * 18 under a lock, with magenta treated as transparent. Otherwise the icon is drawn by `create_default_icon`.
    /// The buffer is then stored as the icon for this type.
    pub fn load_default_icon(&self, kind: u32) -> bool {
        let Some(buf) = create_buffer() else { return false };
        if !buf.init(ICON_W as u32, ICON_H as u32, BUFFER_COLOR_TYPE) {
            return false;
        }
        let dst = Rect::new(0, 0, ICON_W, ICON_H);
        let sys = services::wcm().and_then(|m| m.system_bmp(SYS_BMP_ICONS));
        match sys {
            Some(src_img) => {
                let x = (kind.cast_signed()).wrapping_mul(2).wrapping_mul(9);
                let src = Rect::new(x, 0, x.wrapping_add(ICON_W), ICON_H);
                if buf.lock(lock::BLT) {
                    buf.blt(&*src_img, &src, &dst, None);
                    buf.unlock(lock::BLT);
                }
                buf.set_transparency(self.make_fill_color(255, 0, 255));
            }
            None => {
                self.create_default_icon(kind, Some(buf.clone()), Some(&dst));
            }
        }
        WinFileBrowserInterface::set_icon_buffer(self, kind, Some(buf));
        true
    }

    /// Fills the background with magenta (transparent), then draws the icon for the type: 0 and 1 are folders, 2 is a file, 3 and 4 are drives, 5 is a CD, and 6 is a network drive.
    /// Returns true, including when no buffer is supplied.
    pub fn create_default_icon(&self, kind: u32, buf: Option<Rc<dyn BufferInterface>>, rect: Option<&Rect>) -> bool {
        let Some(b) = buf else { return true };
        let c = |r, g, bl| self.make_fill_color(r, g, bl);
        let magenta = c(255, 0, 255);
        let k = c(0, 0, 0);
        let yellow = c(255, 248, 144);
        let g191 = c(191, 184, 191);
        let g127 = c(127, 120, 127);
        let g112 = c(112, 112, 112);
        let g175 = c(175, 176, 175);
        let white = c(255, 255, 255);
        if b.lock(lock::FILL) {
            b.fill_all(magenta, rect);
            b.unlock(lock::FILL);
        }
        b.set_transparency(magenta);
        let base5: [L; 16] = [
            (2, 15, 14, 15, k),
            (15, 14, 15, 14, k),
            (16, 13, 16, 10, k),
            (2, 9, 15, 9, g112),
            (15, 10, 15, 13, g112),
            (2, 14, 14, 14, g112),
            (1, 10, 1, 14, g112),
            (3, 12, 12, 12, g112),
            (3, 10, 13, 10, white),
            (2, 10, 2, 13, white),
            (5, 13, 12, 13, white),
            (14, 10, 14, 13, c(144, 144, 144)),
            (3, 11, 12, 11, c(175, 175, 175)),
            (13, 11, 13, 13, c(175, 175, 175)),
            (3, 13, 3, 13, c(0, 248, 0)),
            (4, 13, 4, 13, c(0, 120, 0)),
        ];
        match kind {
            0 | 1 => {
                if b.lock(lock::FILL) {
                    fill(&*b, yellow, 1, 4, 16, 15);
                    b.unlock(lock::FILL);
                }
                if !b.lock(lock::LINE) {
                    return true;
                }
                let mut l: Vec<L> = vec![
                    (1, 4, 15, 4, k),
                    (1, 5, 1, 14, k),
                    (2, 14, 15, 14, k),
                    (15, 5, 15, 13, k),
                    (3, 3, 8, 3, yellow),
                    (3, 2, 8, 2, k),
                    (2, 3, 2, 4, k),
                    (9, 3, 9, 4, k),
                ];
                if kind == 0 {
                    l.extend_from_slice(&[(6, 6, 6, 12, k), (7, 12, 12, 12, k), (5, 7, 7, 7, k), (4, 8, 8, 8, k)]);
                }
                lines(&*b, &l);
            }
            2 => {
                if b.lock(lock::FILL) {
                    fill(&*b, white, 4, 2, 14, 15);
                    b.unlock(lock::FILL);
                }
                if !b.lock(lock::LINE) {
                    return true;
                }
                lines(
                    &*b,
                    &[
                        (3, 16, 15, 16, k),
                        (15, 15, 15, 4, k),
                        (12, 4, 14, 4, k),
                        (4, 15, 14, 15, g191),
                        (14, 14, 14, 5, g191),
                        (12, 2, 12, 3, g191),
                        (3, 2, 3, 15, g127),
                        (3, 1, 11, 1, g127),
                        (12, 1, 14, 3, g127),
                    ],
                );
            }
            3 | 4 => {
                let o = if kind == 3 { 2 } else { 0 };
                if b.lock(lock::FILL) {
                    if kind == 3 {
                        fill(&*b, g175, 3, 5, 15, 11);
                    } else {
                        fill(&*b, g175, 3, 3, 15, 9);
                    }
                    b.unlock(lock::FILL);
                }
                if !b.lock(lock::LINE) {
                    return true;
                }
                let mut l: Vec<L> = vec![
                    (2, 10 + o, 14, 10 + o, k),
                    (15, 9 + o, 15, 9 + o, k),
                    (16, 9 + o - i32::from(kind == 3), 16, 3 + o, k),
                    (3, 2 + o, 15, 2 + o, g112),
                    (15, 3 + o, 15, 8 + o, g112),
                    (2, 9 + o, 14, 9 + o, g112),
                    (1, 4 + o, 1, 9 + o, g112),
                    (2, 3 + o, 2, 3 + o, g112),
                    (3, 7 + o, 12, 7 + o, g112),
                    (2, 4 + o, 13, 4 + o, white),
                    (3, 8 + o, 12, 8 + o, white),
                    (14, 4 + o, 14, 8 + o, c(144, 144, 144)),
                    (2, 5 + o, 2, 8 + o, c(208, 208, 208)),
                    (11, 5 + o, 11, 5 + o, c(0, 200, 0)),
                    (12, 5 + o, 12, 5 + o, c(0, 120, 0)),
                ];
                if kind == 4 {
                    l.extend_from_slice(&[
                        (8, 10, 9, 10, k),
                        (9, 11, 9, 11, k),
                        (1, 13, 6, 13, k),
                        (11, 13, 16, 13, k),
                        (7, 14, 9, 14, k),
                        (10, 12, 10, 14, k),
                        (8, 11, 8, 11, g191),
                        (1, 12, 6, 12, g191),
                        (11, 12, 16, 12, g191),
                        (7, 12, 8, 12, c(0, 120, 0)),
                        (9, 12, 9, 13, c(0, 120, 0)),
                        (7, 13, 7, 13, c(255, 255, 0)),
                    ]);
                }
                lines(&*b, &l);
            }
            5 => {
                if b.lock(lock::LINE) {
                    lines(&*b, &base5);
                    b.unlock(lock::LINE);
                }
                if b.lock(lock::CIRCLE) {
                    rzdraw::draw_draw_circle(&b, 4, 1, 16, 13, k, 1);
                    b.unlock(lock::CIRCLE);
                }
                if b.lock(lock::ELLIPSE) {
                    rzdraw::fill_ellipse(&b, 5, 2, 15, 12, c(191, 191, 191));
                    b.unlock(lock::ELLIPSE);
                }
                if !b.lock(lock::LINE) {
                    return true;
                }
                lines(
                    &*b,
                    &[
                        (10, 7, 10, 7, magenta),
                        (9, 7, 9, 7, k),
                        (10, 6, 10, 6, k),
                        (11, 7, 11, 7, k),
                        (10, 8, 10, 8, k),
                    ],
                );
            }
            6 => {
                if !b.lock(lock::LINE) {
                    return true;
                }
                lines(&*b, &base5);
                lines(
                    &*b,
                    &[
                        (9, 2, 9, 8, g112),
                        (10, 1, 15, 1, g112),
                        (16, 2, 16, 8, k),
                        (10, 9, 15, 9, k),
                        (10, 6, 15, 6, g175),
                        (10, 7, 10, 8, g175),
                        (15, 7, 15, 8, g175),
                        (11, 7, 14, 7, g127),
                        (11, 7, 14, 7, g127),
                        (11, 8, 11, 8, g127),
                        (14, 8, 14, 8, g127),
                        (12, 8, 12, 8, k),
                        (15, 4, 15, 4, k),
                    ],
                );
            }
            _ => return true,
        }
        b.unlock(lock::LINE);
        true
    }

    /// Builds an 84 x 22 strip filled with magenta (transparent) and draws a frame around the last 21-pixel cell. Then draws the icon for the type (2 is the parent directory folder, 3 is the new folder): greyed in the first cell, and in yellow and black every 21 pixels from the second cell onward.
    /// Returns None if the buffer cannot be created or initialised.
    pub fn create_default_button_buffer(&self, kind: u32) -> Option<Rc<dyn BufferInterface>> {
        let b = create_buffer()?;
        if !b.init(84, 22, BUFFER_COLOR_TYPE) {
            return None;
        }
        let c = |r, g, bl| self.make_fill_color(r, g, bl);
        let g125 = c(125, 125, 125);
        let g170 = c(170, 170, 170);
        let magenta = c(255, 0, 255);
        let white = c(255, 255, 255);
        let g100 = c(100, 100, 100);
        if b.lock(lock::FILL) {
            b.fill_all(magenta, Some(&Rect::new(0, 0, 84, 22)));
            b.unlock(lock::FILL);
        }
        b.set_transparency(magenta);
        if b.lock(lock::LINE) {
            lines(&*b, &[(63, 0, 63, 20, white), (64, 0, 82, 0, white), (63, 21, 83, 21, g100), (83, 0, 83, 20, g100)]);
            b.unlock(lock::LINE);
        }
        match kind {
            2 => {
                if b.lock(lock::FILL) {
                    fill(&*b, g170, 4, 7, 17, 16);
                    b.unlock(lock::FILL);
                }
                if b.lock(lock::LINE) {
                    lines(
                        &*b,
                        &[
                            (3, 6, 16, 6, g125),
                            (3, 6, 3, 16, g125),
                            (3, 16, 17, 16, g125),
                            (17, 7, 17, 16, g125),
                            (8, 8, 8, 13, g125),
                            (9, 13, 13, 13, g125),
                            (7, 9, 9, 9, g125),
                            (6, 10, 10, 10, g125),
                            (5, 5, 9, 5, g170),
                            (4, 5, 4, 6, g125),
                            (10, 5, 10, 6, g125),
                            (5, 4, 9, 4, g125),
                        ],
                    );
                    b.unlock(lock::LINE);
                }
                let k = c(0, 0, 0);
                let yel = c(255, 248, 144);
                let mut x = 38;
                while x != 122 {
                    if b.lock(lock::FILL) {
                        fill(&*b, yel, x - 13, 7, x, 16);
                        b.unlock(lock::FILL);
                    }
                    if b.lock(lock::LINE) {
                        lines(
                            &*b,
                            &[
                                (x - 14, 6, x - 1, 6, k),
                                (x - 14, 6, x - 14, 16, k),
                                (x - 14, 16, x, 16, k),
                                (x, 7, x, 16, k),
                                (x - 9, 8, x - 9, 13, k),
                                (x - 8, 13, x - 4, 13, k),
                                (x - 10, 9, x - 8, 9, k),
                                (x - 11, 10, x - 7, 10, k),
                                (x - 12, 5, x - 8, 5, yel),
                                (x - 13, 5, x - 13, 6, k),
                                (x - 7, 5, x - 7, 6, k),
                                (x - 12, 4, x - 8, 4, k),
                            ],
                        );
                        b.unlock(lock::LINE);
                    }
                    x += 21;
                }
            }
            3 => {
                if b.lock(lock::FILL) {
                    fill(&*b, g170, 4, 9, 14, 16);
                    b.unlock(lock::FILL);
                }
                if b.lock(lock::LINE) {
                    lines(
                        &*b,
                        &[
                            (3, 8, 13, 8, g125),
                            (3, 9, 3, 16, g125),
                            (4, 16, 14, 16, g125),
                            (14, 9, 14, 15, g125),
                            (5, 7, 8, 7, g170),
                            (4, 7, 4, 8, g125),
                            (5, 6, 8, 6, g125),
                            (9, 7, 9, 8, g125),
                            (13, 7, 11, 5, g125),
                            (14, 6, 14, 6, g125),
                            (14, 4, 14, 4, g125),
                            (14, 2, 14, 2, g125),
                            (15, 7, 17, 5, g125),
                            (16, 8, 16, 8, g125),
                            (18, 8, 18, 8, g125),
                            (15, 9, 17, 11, g125),
                        ],
                    );
                    b.unlock(lock::LINE);
                }
                let k = c(0, 0, 0);
                let yel = c(255, 248, 144);
                let mut x = 39;
                while x != 123 {
                    if b.lock(lock::FILL) {
                        fill(&*b, yel, x - 14, 9, x - 4, 16);
                        b.unlock(lock::FILL);
                    }
                    if b.lock(lock::LINE) {
                        lines(
                            &*b,
                            &[
                                (x - 15, 8, x - 5, 8, k),
                                (x - 15, 9, x - 15, 16, k),
                                (x - 14, 16, x - 4, 16, k),
                                (x - 4, 9, x - 4, 15, k),
                                (x - 13, 7, x - 10, 7, yel),
                                (x - 14, 7, x - 14, 8, k),
                                (x - 13, 6, x - 10, 6, k),
                                (x - 9, 7, x - 9, 8, k),
                                (x - 5, 7, x - 7, 5, k),
                                (x - 4, 6, x - 4, 6, k),
                                (x - 4, 4, x - 4, 4, k),
                                (x - 4, 2, x - 4, 2, k),
                                (x - 3, 7, x - 1, 5, k),
                                (x - 2, 8, x - 2, 8, k),
                                (x, 8, x, 8, k),
                                (x - 3, 9, x - 1, 11, k),
                            ],
                        );
                        b.unlock(lock::LINE);
                    }
                    x += 21;
                }
            }
            _ => {}
        }
        Some(b)
    }

    /// Builds a 64 x 15 strip filled with magenta (transparent) and draws a black down arrow in each 16-pixel frame.
    pub fn create_combo_down_arrow_buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        let b = create_buffer()?;
        if !b.init(64, 15, BUFFER_COLOR_TYPE) {
            return None;
        }
        let k = self.make_fill_color(0, 0, 0);
        let magenta = self.make_fill_color(255, 0, 255);
        if b.lock(lock::FILL) {
            b.fill_all(magenta, Some(&Rect::new(0, 0, 64, 15)));
            b.unlock(lock::FILL);
        }
        b.set_transparency(magenta);
        let mut x = 11;
        while x != 75 {
            if b.lock(lock::LINE) {
                lines(
                    &*b,
                    &[(x - 7, 5, x, 5, k), (x - 6, 6, x - 1, 6, k), (x - 5, 7, x - 2, 7, k), (x - 4, 8, x - 3, 8, k)],
                );
                b.unlock(lock::LINE);
            }
            x += 16;
        }
        Some(b)
    }
}
