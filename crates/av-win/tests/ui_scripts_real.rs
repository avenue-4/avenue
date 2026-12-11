//! The 281 LEGACY UI scripts of the retail `SimCity_1.dat`, run through the
//! script crate's UIScriptService with two hosts: the script crate's
//! recording `WinTree` and real `Window` windows (`WinScriptHost`). Both must
//! build the same tree (classes, IDs, areas, captions, fill colours,
//! parent/child structure). Run with
//! `cargo test -p av-win --features script --test ui_scripts_real -- --ignored`.
#![cfg(feature = "script")]

use std::io::BufReader;

use av_win::script_host::WinScriptHost;
use av_win::testing;
use av_win::win::WinRef;
use persist::{DBPF, ResourceKey};
use script::ui::{UIScriptService, WinHost, WinTree};

fn ui_scripts() -> Vec<(ResourceKey, String)> {
    let path = framework::install_dir::game_data_dir().unwrap_or_default().join("SimCity_1.dat");
    let mut r = BufReader::new(std::fs::File::open(&path).unwrap());
    let d = DBPF::read(&mut r).unwrap();
    let mut out = Vec::new();
    for e in d.entries.iter().filter(|e| e.tgi.type_id == 0) {
        let b = d.read_entry(&mut r, e).unwrap();
        let body_len = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        if body_len + 1 < b.len() {
            continue;
        }
        let text = String::from_utf8_lossy(&b[..body_len]).into_owned();
        if text.to_ascii_lowercase().contains("<legacy") {
            out.push((e.tgi, text));
        }
    }
    out
}

/// The clsid `WinTree` recorded (after the creation fallbacks).
fn real_clsid(w: &WinRef) -> u32 {
    w.get_param(script::ids::WINPROP_CLSID).and_then(|v| v.borrow().get_u32()).unwrap_or(0)
}

#[test]
#[ignore = "needs the Steam install of SimCity 4 Deluxe"]
fn every_ui_script_builds_the_same_tree_with_gzwin_windows() {
    let scripts = ui_scripts();
    assert_eq!(scripts.len(), 281);
    let mut built = 0usize;
    let mut controls = 0usize;
    let mut missing = std::collections::BTreeMap::<u32, usize>::new();
    let mut failures = Vec::new();
    for (key, text) in &scripts {
        // Reference: the recording host.
        let mut tree = WinTree::with_legacy_classes();
        let mut svc = UIScriptService::new();
        svc.init();
        svc.set_legacy_parent(None);
        let set_ref = svc.execute_script_string(&mut tree, text).expect("reference parse");
        // Real windows on a fresh window manager, with a default system font.
        // (The game always has one, and options group initialisation needs it.)
        let (wm, _gs) = testing::setup(800, 600);
        let font: std::rc::Rc<dyn av_win::draw::FontInterface> = testing::MonoFont::new(6, 12);
        av_win::services::wcm().unwrap().set_system_font(av_win::ctrl_mgr::sys::FONT_DEFAULT, Some(font));
        let mut host = WinScriptHost::new();
        let mut svc2 = UIScriptService::new();
        svc2.init();
        svc2.set_legacy_parent(None);
        let Some(set) = svc2.execute_script_string(&mut host, text) else {
            failures.push(format!("{key:X?}: script failed with GZWin host (missing {:?})", host.missing_classes));
            continue;
        };
        if set.size() != set_ref.size() {
            failures.push(format!(
                "{key:X?}: {} controls, reference {} (missing {:?})",
                set.size(),
                set_ref.size(),
                host.missing_classes
            ));
            continue;
        }
        let mut ok = true;
        for (i, (a, b)) in set.windows().zip(set_ref.windows()).enumerate() {
            let (Some(a), Some(b)) = (a, b) else {
                failures.push(format!("{key:X?}: control {i} without window"));
                ok = false;
                break;
            };
            let w = host.window(a).unwrap().clone();
            let d = tree.win(b);
            let mut check = |what: &str, good: bool| {
                if !good {
                    failures.push(format!("{key:X?}: control {i} id {:#x}: {what}", d.id));
                    ok = false;
                }
            };
            check(
                "clsid",
                real_clsid(&w)
                    == d.props.get(&script::ids::WINPROP_CLSID).map_or(0, |p| match p {
                        script::ui::WinProp::Variant(v) => v.get_u32().unwrap_or(0),
                        _ => 0,
                    }),
            );
            check("id", w.get_id() == d.id);
            // Texts with `autofit` resize themselves to their text
            // (FitWindowToText in InterpretPropertiesWinText); the
            // recording host does not model that.
            let autofit = w
                .get_param(av_win::controls::text::PARAM_SCRIPT_AUTOFIT)
                .and_then(|v| v.borrow().get_bool())
                .unwrap_or(false);
            // WinFolders sets its own height from its tab image and row
            // count (RecalcTabs: rows * (image height - 4) + 4); the test
            // loads no images.
            let self_sized = real_clsid(&w) == av_win::ids::CLSID_GZWIN_FOLDERS;
            if let Some([l, t, r, bt]) = d.area
                && d.size.is_none()
                && d.position.is_none()
                && !autofit
                && !self_sized
            {
                check(
                    &format!("area {:?} vs {:?} (clsid {:#x})", w.get_area(), d.area, real_clsid(&w)),
                    w.get_area() == framework::math::Rect::new(l, t, r, bt),
                );
            }
            // A spinner rewrites its caption from its value (formatted by the
            // language utility, LM(), which the game provides: "$5,000"
            // for money spinners; without one the plain number).
            let spinner = real_clsid(&w) == av_win::ids::CLSID_GZWIN_SPINNER;
            if let (Some(c), false) = (d.caption.as_ref(), spinner) {
                check(
                    &format!("caption {:?} vs {:?} (clsid {:#x})", w.get_caption(), c, real_clsid(&w)),
                    &w.get_caption() == c,
                );
            }
            if let Some((r, g, bb)) = d.fill_color {
                check("fill colour", w.get_fill_color_rgb3() == (r, g, bb));
            }
            // Parent: the recorded parent's window, or the main window.
            let parent_ok = match d.parent {
                Some(p) => {
                    let pi = set_ref.windows().position(|x| x == Some(p));
                    let pw = pi.and_then(|pi| set.windows().nth(pi).flatten()).and_then(|x| host.window(x).cloned());
                    match (pw, w.get_parent_win()) {
                        (Some(a), Some(b)) => std::rc::Rc::ptr_eq(&a, &b),
                        _ => false,
                    }
                }
                None => w.get_parent_win().is_some_and(|p| std::rc::Rc::ptr_eq(&p, &wm.get_main_window().unwrap())),
            };
            let got = w.get_parent_win().map(|p| (p.get_id(), real_clsid(&p)));
            check(&format!("parent: got {got:X?} (clsid {:#x})", real_clsid(&w)), parent_ok);
            if !ok {
                break;
            }
        }
        controls += set.size();
        for c in &host.missing_classes {
            *missing.entry(*c).or_default() += 1;
        }
        if ok {
            built += 1;
        }
        set.release(&mut host);
        let _ = host.get_id(0);
    }
    eprintln!("built {built}/281 trees, {controls} controls");
    // Classes the scripts ask for that Window cannot create yet (the script
    // layer falls back as the original does when GetClassObject fails).
    eprintln!("classes not created (clsid: scripts): {missing:X?}");
    for f in failures.iter().take(40) {
        eprintln!("{f}");
    }
    assert!(failures.is_empty(), "{} failures", failures.len());
}

/// Lists every script with its root size and the classes it creates (for
/// picking demo screens); prints only.
#[test]
#[ignore = "needs the Steam install of SimCity 4 Deluxe"]
fn list_ui_scripts() {
    for (key, text) in ui_scripts() {
        let mut tree = WinTree::with_legacy_classes();
        let mut svc = UIScriptService::new();
        svc.init();
        svc.set_legacy_parent(None);
        let Some(set) = svc.execute_script_string(&mut tree, &text) else { continue };
        let mut classes = std::collections::BTreeMap::<u32, usize>::new();
        for w in set.windows().flatten() {
            *classes.entry(tree.win(w).clsid).or_default() += 1;
        }
        let root = set.windows().next().flatten().and_then(|w| tree.win(w).area);
        eprintln!("{:08X} {:08X} root {:?} n={} {:X?}", key.group_id, key.instance_id, root, set.size(), classes);
    }
}

/// Prints the distinct `font=` values of the UI scripts (for the demo's
/// font mappings); prints only.
#[test]
#[ignore = "needs the Steam install of SimCity 4 Deluxe"]
fn list_ui_script_fonts() {
    let mut fonts = std::collections::BTreeMap::<String, usize>::new();
    for (_key, text) in ui_scripts() {
        let lower = text.to_ascii_lowercase();
        let mut rest = text.as_str();
        let mut lrest = lower.as_str();
        while let Some(p) = lrest.find("font=") {
            lrest = &lrest[p + 5..];
            let v: String = rest[p + 5..].chars().take_while(|c| !c.is_whitespace() && *c != '>').collect();
            *fonts.entry(v).or_default() += 1;
            rest = &rest[p + 5..];
        }
    }
    eprintln!("{fonts:?}");
}
