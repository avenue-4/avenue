//! The display lists built during display initialisation.
//! `resolutions`: the display modes handed to the graphics driver's mode count and mode enumeration.
//! `natives`: the four sizes offered to the video options dialog as resolution buttons (with their captions), and used for the 640x480 / 1024x768 swap at graphics system init.
//! Without these lists populated, the dialog's resolution buttons would be empty. The mode list itself comes from Core Graphics (`CGDisplayCopyAllDisplayModes`).

/// One `MacResItem` (12 bytes: width, height, depth).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MacResItem {
    pub width: i32,
    pub height: i32,
    pub depth: i32,
}

/// One `CGDisplayMode` as Initialize reads it: `CGDisplayModeGetWidth` / `GetHeight` (points),
/// `GetPixelWidth` / `GetPixelHeight`, and the depth from `CGDisplayModeCopyPixelEncoding` (32 for
/// `IO32BitDirectPixels`, 16 for `IO16BitDirectPixels`, else 0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CgMode {
    pub width: i32,
    pub height: i32,
    pub pixel_width: i32,
    pub pixel_height: i32,
    pub depth: i32,
}

/// The four fixed screen sizes as (width, height).
pub const K_SCREEN_SIZES: [(i32, i32); 4] = [(800, 600), (1024, 768), (1280, 1024), (1600, 1200)];

/// The two aspect tolerances (`0.01f` and `0.2f` widened to double: 0x3f847ae140000000 and
/// 0x3fc99999a0000000 as Initialize loads them).
const ASPECT_CLOSE: f64 = 0.009999999776482582;
const ASPECT_NEAR: f64 = 0.20000000298023224;

/// What Initialize leaves in its two statics.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DisplayLists {
    /// The display modes handed to the graphics driver's mode count and enumeration.
    pub resolutions: Vec<MacResItem>,
    /// The four sizes offered to the video options dialog as resolution buttons, and used for the 640x480 / 1024x768 swap at graphics system init.
    pub natives: Vec<MacResItem>,
}

/// Orders sizes by comparing both dimensions: true when `a` is at least as wide and at least as tall as `b`.
/// This is not a strict ordering, so the sort below is what yields the expected result.
fn by_resolution(a: &MacResItem, b: &MacResItem) -> bool {
    a.width >= b.width && a.height >= b.height
}

fn aspect(r: &MacResItem) -> f64 {
    f64::from(r.width) / f64::from(r.height)
}

/// Sorts with a libc++-style algorithm: lists of 2 to 5 items use sorting networks, lists up to 30 items use insertion sort.
/// Longer lists (never seen on a display) also use insertion sort instead of introsort partitioning. With `by_resolution`, incomparable sizes may then end up in a different order.
fn libcxx_sort<T: Copy>(v: &mut [T], c: impl Fn(&T, &T) -> bool) {
    fn sort3<T: Copy>(v: &mut [T], x: usize, y: usize, z: usize, c: &impl Fn(&T, &T) -> bool) {
        if !c(&v[y], &v[x]) {
            if !c(&v[z], &v[y]) {
                return;
            }
            v.swap(y, z);
            if c(&v[y], &v[x]) {
                v.swap(x, y);
            }
            return;
        }
        if c(&v[z], &v[y]) {
            v.swap(x, z);
            return;
        }
        v.swap(x, y);
        if c(&v[z], &v[y]) {
            v.swap(y, z);
        }
    }
    fn sort4<T: Copy>(v: &mut [T], c: &impl Fn(&T, &T) -> bool) {
        sort3(v, 0, 1, 2, c);
        if c(&v[3], &v[2]) {
            v.swap(2, 3);
            if c(&v[2], &v[1]) {
                v.swap(1, 2);
                if c(&v[1], &v[0]) {
                    v.swap(0, 1);
                }
            }
        }
    }
    let n = v.len();
    match n {
        0 | 1 => {}
        2 => {
            if c(&v[1], &v[0]) {
                v.swap(0, 1);
            }
        }
        3 => sort3(v, 0, 1, 2, &c),
        4 => sort4(v, &c),
        5 => {
            sort4(v, &c);
            if c(&v[4], &v[3]) {
                v.swap(3, 4);
                if c(&v[3], &v[2]) {
                    v.swap(2, 3);
                    if c(&v[2], &v[1]) {
                        v.swap(1, 2);
                        if c(&v[1], &v[0]) {
                            v.swap(0, 1);
                        }
                    }
                }
            }
        }
        _ => {
            // __insertion_sort_3
            sort3(v, 0, 1, 2, &c);
            let mut j = 2;
            for i in 3..n {
                if c(&v[i], &v[j]) {
                    let t = v[i];
                    let mut k = j;
                    j = i;
                    loop {
                        v[j] = v[k];
                        j = k;
                        if j == 0 {
                            break;
                        }
                        k -= 1;
                        if !c(&t, &v[k]) {
                            break;
                        }
                    }
                    v[j] = t;
                }
                j = i;
            }
        }
    }
}

/// Moves out of `from`, in order, every item whose aspect is within `tol` of `target` into
/// `to` (Initialize's two `fabs(aspect - target) < tol` erase loops).
fn take_by_aspect(from: &mut Vec<MacResItem>, to: &mut Vec<MacResItem>, target: f64, tol: f64) {
    let mut i = 0;
    while i < from.len() {
        if tol > (aspect(&from[i]) - target).abs() {
            to.push(from.remove(i));
        } else {
            i += 1;
        }
    }
}

/// Builds the display lists from the display's modes and its bounds (in points).
/// `iris_pro` is true for the GL renderer strings "iris pro graphics 6200" / "iris pro 6200"; the 1680x944 mode is skipped for those.
pub fn init_display_info(modes: &[CgMode], bounds: (f64, f64), iris_pro: bool) -> DisplayLists {
    let mut res: Vec<MacResItem> = Vec::new();
    for m in modes {
        if iris_pro && m.width == 1680 && m.height == 944 {
            continue;
        }
        // Only the modes whose points are pixels (no HiDPI scaling), that fit the display's
        // bounds, at least 800x600 and 32 bits.
        if m.width != m.pixel_width || m.height != m.pixel_height {
            continue;
        }
        if f64::from(m.width) > bounds.0
            || f64::from(m.height) > bounds.1
            || m.width < 800
            || m.height < 600
            || m.depth < 32
        {
            continue;
        }
        let item = MacResItem { width: m.width, height: m.height, depth: m.depth };
        if !res.contains(&item) {
            res.push(item);
        }
    }
    libcxx_sort(&mut res, by_resolution);
    for &(w, h) in &K_SCREEN_SIZES {
        let item = MacResItem { width: w, height: h, depth: 32 };
        if !res.contains(&item) {
            res.push(item);
        }
    }
    let mut natives: Vec<MacResItem> = Vec::new();
    let mut rest: Vec<MacResItem> = res.iter().copied().filter(|r| r.depth == 32).collect();
    // The first 32-bit mode (the largest after the sort) sets the display's aspect.
    let target = aspect(&rest[0]);
    take_by_aspect(&mut rest, &mut natives, target, ASPECT_CLOSE);
    if natives.len() <= 3 {
        take_by_aspect(&mut rest, &mut natives, target, ASPECT_NEAR);
    }
    libcxx_sort(&mut natives, by_resolution);
    if natives.len() <= 3 {
        for (k, &(w, h)) in K_SCREEN_SIZES.iter().enumerate() {
            let item = MacResItem { width: w, height: h, depth: 32 };
            if !natives.contains(&item) {
                natives.push(item);
            }
            if k + 1 < K_SCREEN_SIZES.len() && natives.len() >= 4 {
                break;
            }
        }
        libcxx_sort(&mut natives, by_resolution);
    }
    if natives.len() >= 5 {
        // Keep the smallest size, and the three closest in aspect to the target (ordered by `|a - target| < |b - target|`), then sort again.
        let smallest = natives.pop().expect("five or more");
        libcxx_sort(&mut natives, |a, b| (aspect(a) - target).abs() < (aspect(b) - target).abs());
        natives.truncate(3);
        natives.push(smallest);
        libcxx_sort(&mut natives, by_resolution);
    }
    natives.reverse();
    DisplayLists { resolutions: res, natives }
}

/// What Initialize reads from Core Graphics for the main display (sDisplayID: `CGMainDisplayID`
/// when the remembered display does not validate; the port always takes the main display):
/// every mode of CGDisplayCopyAllDisplayModes(id, NULL) and `CGDisplayBounds`' size
/// ([`crate::os::main_display_modes`]; outside macOS the windowing crate's modes).
pub fn main_display_modes() -> Option<(Vec<CgMode>, (f64, f64))> {
    crate::os::main_display_modes()
}

/// [`init_display_info`] on this machine's main display, computed once.
pub fn display_lists() -> &'static DisplayLists {
    static LISTS: std::sync::OnceLock<DisplayLists> = std::sync::OnceLock::new();
    LISTS.get_or_init(|| match main_display_modes() {
        // glGetString(GL_RENDERER) before any context is current answers null in the
        // original (Initialize runs before AppStart): the Iris Pro test is false.
        Some((modes, bounds)) if !modes.is_empty() => init_display_info(&modes, bounds, false),
        // Initialize fails (-4960) without modes; the game then never starts. The port keeps
        // the kScreenSizes so the dialog still has sizes.
        _ => init_display_info(&[], (0.0, 0.0), false),
    })
}

#[cfg(test)]
mod tests;
