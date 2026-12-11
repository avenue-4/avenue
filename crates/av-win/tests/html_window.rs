//! A real page from SimCityLocale.dat is set as the HTML window's document, then laid out and painted through the Graphic crate with the game's fonts, without a window. The screen buffer receives the text.
//! Run with `cargo test -p av-win --features graphic --test html_window`.
#![cfg(feature = "graphic")]

use std::rc::Rc;

use av_win::html::WinHTML;
use av_win::win::WinRef;
use framework::cast::*;

const W: u32 = 320;
const H: u32 = 240;

/// The game data directory: `AVENUE_GAMEDATA` first, then the usual Steam/GOG/EA installs on macOS, Windows and
/// Linux. With `AVENUE_NO_SKIP=1` a missing game panics instead of skipping.
fn game_data() -> Option<std::path::PathBuf> {
    let mut c: Vec<std::path::PathBuf> = std::env::var_os("AVENUE_GAMEDATA").map(Into::into).into_iter().collect();
    if let Some(h) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(std::path::PathBuf::from)
    {
        c.push(h.join("Library/Application Support/Steam/steamapps/common/SimCity 4 Deluxe/Sim City 4 Deluxe Edition.app/Contents/GameData"));
        c.push(h.join(".steam/steam/steamapps/common/SimCity 4 Deluxe"));
        c.push(h.join(".local/share/Steam/steamapps/common/SimCity 4 Deluxe"));
    }
    for base in [
        r"C:\Program Files (x86)\Steam\steamapps\common\SimCity 4 Deluxe",
        r"C:\Program Files\Steam\steamapps\common\SimCity 4 Deluxe",
        r"C:\GOG Games\SimCity 4 Deluxe Edition",
        r"C:\Program Files (x86)\GOG Galaxy\Games\SimCity 4 Deluxe Edition",
        r"C:\Program Files (x86)\Origin Games\SimCity 4 Deluxe Edition",
        r"C:\Program Files\EA Games\SimCity 4 Deluxe Edition",
        r"C:\Program Files (x86)\EA Games\SimCity 4 Deluxe Edition",
    ] {
        c.push(base.into());
        c.push(std::path::Path::new(base).join("GameData"));
    }
    let found = c.into_iter().find(|p| p.join("SimCity_1.dat").is_file());
    if found.is_none() && std::env::var("AVENUE_NO_SKIP").is_ok_and(|v| !v.is_empty() && v != "0") {
        panic!("AVENUE_NO_SKIP is set but no SimCity 4 GameData was found: set AVENUE_GAMEDATA");
    }
    found
}

/// The first credits page (LTEXT 0x2026960B, group 0x8a4924f3) and the first advisor
/// message with a link (group 0x6a231ea4), UTF-16 to UTF-8.
fn pages() -> Option<Vec<Vec<u8>>> {
    let dat = game_data()?.join("English/SimCityLocale.dat");
    let mut f = std::io::BufReader::new(std::fs::File::open(dat).ok()?);
    let db = persist::dbpf::DBPF::read(&mut f).ok()?;
    let mut out = Vec::new();
    for g in [0x8a4924f3u32, 0x6a231ea4] {
        let mut ents: Vec<_> =
            db.entries.iter().filter(|e| e.tgi.type_id == 0x2026960B && e.tgi.group_id == g).cloned().collect();
        ents.sort_by_key(|e| e.tgi.instance_id);
        for e in ents {
            let d = db.read_entry(&mut f, &e).ok()?;
            let n = (u32::from_le_bytes(d[0..4].try_into().unwrap()) & 0xffffff) as usize;
            let w: Vec<u16> = d[4..4 + 2 * n].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let s = String::from_utf16_lossy(&w);
            if s.contains('<') && (g != 0x6a231ea4 || s.to_ascii_lowercase().contains("<a ")) {
                out.push(s.into_bytes());
                break;
            }
        }
    }
    Some(out)
}

#[test]
fn real_page_draws_text() {
    let Some(pages) = pages() else {
        eprintln!("skip: SimCityLocale.dat not found");
        return;
    };
    if av_win::graphic_bind::game_fonts_dir().is_none() {
        eprintln!("skip: game fonts not found");
        return;
    }
    assert_eq!(pages.len(), 2);
    for page in pages {
        let (wm, gs) = av_win::graphic_bind::setup(W, H).expect("graphic setup");
        let _fs = av_win::graphic_bind::GFontSys::install().expect("font system");
        let main = wm.get_main_window().unwrap();
        let h = WinHTML::new();
        let w: WinRef = h.clone();
        w.init();
        w.set_area(0, 0, W.cast_signed(), H.cast_signed());
        main.child_add(&w);
        w.show_window();
        assert!(h.set_document(&page, ""), "SetDocument");
        assert_eq!(h.get_load_status(), 2);
        wm.invalidate_all_windows();
        wm.plot();
        // laid out by the paint: the body has a size and the text segments have fonts
        let (dw, dh) = h.get_document_size();
        assert!(dw > 0 && dh > 0, "document size {dw}x{dh}");
        let doc = h.doc().unwrap();
        let mut fonts = 0;
        doc.borrow().body.as_ref().unwrap().walk(&mut |e| {
            if let av_win::html_doc::elements::ElementData::Text(t) = &e.data {
                fonts += u32::from(t.font.is_some());
            }
        });
        assert!(fonts > 0, "no text segment got a game font");
        // the paint filled the area with the fill colour (flag 0x80) and drew text over it
        let px: Vec<(u8, u8, u8)> = gs.screen_rgba().chunks(4).map(|p| (p[0], p[1], p[2])).collect();
        let mut counts = std::collections::HashMap::new();
        for p in &px {
            *counts.entry(*p).or_insert(0u32) += 1;
        }
        let (bg, nbg) = counts.iter().max_by_key(|(_, n)| **n).map(|(c, n)| (*c, *n)).unwrap();
        let ink = px.len().trunc::<u32>() - nbg;
        eprintln!("ink {ink} fonts {fonts} size {dw}x{dh}");
        assert!(ink > 200, "only {ink} non-background pixels (background {bg:?})");
        drop(Rc::clone(&doc));
    }
}
