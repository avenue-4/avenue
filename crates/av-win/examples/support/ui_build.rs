//! The demo's window tree: a UI script of the game (`SimCity_1.dat`) run
//! through the script crate's UIScriptService with `Window` windows, with
//! the game's images and texts; a plain panel tree when the game data is
//! not installed.
//!
//! `GZWIN_DEMO_SCRIPT=group:instance` (hex) picks the script.

use av_win::WindowManager;
use av_win::win::{WinInterface, Window, finish_new};

/// A plain window that fills its area (Window paints nothing by itself).
struct Panel {
    win: Window,
}

impl WinInterface for Panel {
    av_win::impl_win_plumbing!(win);
    fn on_paint(&self) -> bool {
        if let Some(dc) = self.get_draw_context() {
            dc.set_color(self.get_fill_color_rgb());
            dc.fill(&self.get_area_to_draw_to());
        }
        true
    }
}

/// What the script built (kept alive for the demo's lifetime).
pub struct Built {
    #[cfg(feature = "script")]
    #[allow(dead_code, reason = "shared example support; each example uses a subset")]
    pub host: Option<av_win::script_host::WinScriptHost>,
}

/// The default screen.
pub const DEFAULT_SCRIPT: (u32, u32) = (0x96A0_06B0, 0xAAAA_F3D1);

/// The display's modes `(w, h, bits)` and its size.
type DisplayState = (Vec<(u32, u32, u32)>, (u32, u32));

thread_local! {
    /// The display's modes `(w, h, bits)` and size, from the OS thread.
    pub static DISPLAY: std::cell::RefCell<DisplayState> =
        const { std::cell::RefCell::new((Vec::new(), (2560, 1600))) };
}

/// `MacDisplay::GetNthNativeResolution`'s list for the display (the Graphic
/// crate's port of `MacDisplay::Initialize`'s lists).
#[allow(dead_code, reason = "shared example support; each example uses a subset")]
fn native_resolutions() -> Vec<(i32, i32)> {
    #[cfg(feature = "graphic")]
    {
        let (modes, size) = DISPLAY.with(|d| d.borrow().clone());
        let (_, native) = graphic::simgl::canvas::mac_resolution_lists(&modes, size);
        native.into_iter().map(|(w, h)| (w.cast_signed(), h.cast_signed())).collect()
    }
    #[cfg(not(feature = "graphic"))]
    {
        Vec::new()
    }
}

pub fn build(wm: &WindowManager) -> Built {
    let main = wm.get_main_window().unwrap();
    let bg = finish_new(Panel { win: Window::new() });
    // The game clears the screen to black behind its UI.
    bg.set_fill_color_rgb3(0, 0, 0);
    let (w, h) = (main.get_area().width(), main.get_area().height());
    bg.set_area(0, 0, w, h);
    let bgw: av_win::WinRef = bg.clone();
    main.child_add(&bgw);
    #[cfg(feature = "script")]
    {
        if let Some(rm) = super::res::open() {
            super::res::install(&rm);
            super::font::install_font_styles();
            let (g, i) = std::env::var("GZWIN_DEMO_SCRIPT")
                .ok()
                .and_then(|v| {
                    let (a, b) = v.split_once(':')?;
                    Some((u32::from_str_radix(a, 16).ok()?, u32::from_str_radix(b, 16).ok()?))
                })
                .unwrap_or(DEFAULT_SCRIPT);
            if let Some(text) = super::res::ui_script(&rm, g, i) {
                let mut host = av_win::script_host::WinScriptHost::new();
                host.native_resolutions = native_resolutions();
                let mut svc = script::ui::UIScriptService::new();
                svc.init();
                svc.set_legacy_parent(None);
                match svc.execute_script_string(&mut host, &text) {
                    Some(set) => eprintln!("UI script {g:08X}:{i:08X}: {} windows", set.size()),
                    None => eprintln!("UI script {g:08X}:{i:08X} failed"),
                }
                if std::env::var("GZWIN_DEMO_TREE").is_ok() {
                    dump(&main, 0);
                }
                if !host.missing_classes.is_empty() {
                    eprintln!("classes GZWin does not create: {:X?}", host.missing_classes);
                }
                return Built { host: Some(host) };
            }
        }
        eprintln!("no game data: plain panels");
    }
    let p = finish_new(Panel { win: Window::new() });
    p.set_fill_color_rgb3(200, 180, 120);
    p.set_area(100, 100, 400, 300);
    let pw: av_win::WinRef = p.clone();
    bgw.child_add(&pw);
    Built {
        #[cfg(feature = "script")]
        host: None,
    }
}

/// Prints the window tree (`GZWIN_DEMO_TREE=1`).
#[allow(dead_code, reason = "shared example support; each example uses a subset")]
fn dump(w: &av_win::WinRef, depth: usize) {
    let a = w.get_area();
    eprintln!(
        "{:indent$}id {:#x} ({}, {}, {}, {}) flags {:#x} {:?}",
        "",
        w.get_id(),
        a.left,
        a.top,
        a.right,
        a.bottom,
        w.win().flags(),
        w.get_caption(),
        indent = depth * 2
    );
    let atd = w.get_area_to_draw_to();
    let font = av_win::controls::text::query_text(&**w).map(|t| t.text_data().font().map(|f| f.get_size()));
    let opaque = av_win::controls::text::query_text(&**w).map(|t| t.is_background_opaque());
    eprintln!(
        "{:indent$}  atd ({}, {}, {}, {}) fill {:#08x} text-font {:?} opaque {:?}",
        "",
        atd.left,
        atd.top,
        atd.right,
        atd.bottom,
        w.get_fill_color_rgb(),
        font,
        opaque,
        indent = depth * 2
    );
    for c in w.win().children().iter() {
        dump(c, depth + 1);
    }
}
