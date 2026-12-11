//! Sets up the window control manager's cursors, default colours and font styles, along with the font set it draws from.
//! The Graphic font system supplies the fonts. Each one is wrapped as a `Window` font for the control manager, which is what `Window`'s font service does with every Graphic font.
//! Font enumeration walks the FontStyle.ini sections in key order. The file has no two styles with the same ID or name, so the order only affects when fonts load, not which font a style ends up with.
//! The font style script vocabulary belongs to a class that is not ported. When COM provides no class object, the script crate's `Vocab` stands in for it. If the class is missing, the whole "Font Styles" section is skipped; a normal install always provides the class.
//! Cursors are loaded as images. Cursor IDs are mapped by the winit adapter to system cursors (`av_win::rz::Cursor`), so a cursor resource that is present is added under its instance ID.

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use graphic::font::{Font, FontInterface as _};
use persist::ResourceKey;

use super::Application;
use framework::cast::*;

/// The 19 default colours applied to the control manager, in order, as (id, r, g, b).
pub const DEFAULT_COLORS: [(u32, u8, u8, u8); 19] = [
    (0x08963f6c, 255, 0, 255),
    (0x68963f6f, 189, 188, 188),
    (0xc8963f7a, 255, 255, 255),
    (0x68963f7d, 0, 0, 0),
    (0x28963fc5, 128, 0, 0),
    (0xa8963f82, 0, 128, 0),
    (0x48963f84, 128, 128, 64),
    (0x68963f8a, 0, 0, 128),
    (0xa8963f8c, 128, 0, 128),
    (0x68963f8f, 0, 128, 128),
    (0x08963f91, 128, 128, 128),
    (0x28963f93, 192, 192, 192),
    (0xe8963f95, 255, 0, 0),
    (0x28963f98, 0, 255, 0),
    (0xe8963f9a, 255, 255, 0),
    (0xc8963fa2, 0, 0, 255),
    (0x08963fa5, 0, 255, 255),
    (0x28963fa8, 255, 255, 255),
    (0xbb5b2ec6, 124, 144, 255),
];

/// The "Arta" fonts: (size, the `SetSystemFont` IDs it goes to). Acquires the font
/// ("Arta", 0, size, 2, true), then sets its color to native black, 0x08000000.
pub const ARTA_SYSTEM_FONTS: [(u32, &[u32]); 2] =
    [(12, &[0x68963c4c, 0xc8963c5c, 0x68963c54, 0xa2cae9df]), (20, &[0x28963c70])];

/// Group of the cSLBuffer images `SetupWinCtrlMgr` loads (type 0 -> PNG).
pub const SYSTEM_BMP_GROUP: u32 = 0x46a006b0;
/// (instance, the `SetSystemBMP` IDs the image goes to), in order.
pub const SYSTEM_BMPS: [(u32, &[u32]); 15] = [
    (0x46a006a2, &[0xa8963eb8, 0xe8963ef1]),
    (0x144161ea, &[0x68963ebe, 0xa8963ef3]),
    (0x0000000a, &[0xc8963ef6]),
    (0x82b99d9d, &[0x68963ed6]),
    (0x62b99d31, &[0x68963ed8]),
    (0x42e55fd4, &[0x48963eee]),
    (0xe78ffc90, &[0xe8963edf]),
    (0xc2b66daa, &[0xe8963ee5]),
    (0x46a006a4, &[0xc8963ed3]),
    (0x46a006a6, &[0xe8963ec7]),
    (0x46a006a7, &[0x88963ec1]),
    (0x46a006a8, &[0xa8963ec4]),
    (0x46a006a5, &[0xa8963eea]),
    (0xe2b14588, &[0xe2b14588]),
    (0x62b19ce9, &[0xe2b14589]),
];

/// `LoadString` group of the default texts.
pub const DEFAULT_TEXT_GROUP: u32 = 0x6a231eaa;
/// (string instance, `SetDefaultText` ID), in order.
pub const DEFAULT_TEXTS: [(u32, u32); 7] = [
    (0x0a56b09e, 0x5301814c),
    (0x8a56b0af, 0x53018149),
    (0x4a56b0b4, 0x5301814a),
    (0x6a56b0bb, 0x53018147),
    (0x2a56b0be, 0x53018146),
    (0xaa56b0c3, 0x5301814b),
    (0xca56b0c8, 0x53018148),
];
/// The last default text: "…" (the bytes E2 80 A6 built inline).
pub const ELLIPSIS_TEXT_ID: u32 = 0x5377be31;

/// The cursor resources (the resource key list for this type).
pub const TYPE_CURSOR: u32 = 0xaa5c3144;
/// kCursorType (render property int 15) -> the group of the cursors to load
/// (`d_100a14fa0`, read from the binary: 0, 1, 4, 8, 0x20); larger values are
/// `value + 0x4a708efb`.
pub const CURSOR_GROUPS: [u32; 5] = [0x0, 0x1, 0x4, 0x8, 0x20];
const CURSOR_TYPE_PROPERTY: u32 = 15;

/// FontStyle.ini as a resource (`ReadBinaryRecord` into a temp file when
/// neither the Plugins nor the data folder has the file).
pub const FONT_STYLE_INI_KEY: ResourceKey = ResourceKey { type_id: 0, group_id: 0x4a87bfe8, instance_id: 0x2a87bffc };

/// COM class of the font style script vocabulary (and its IID).
pub const CLSID_FONT_STYLE_VOCABULARY: u32 = 0xba2e7954;
pub const IID_SCRIPT_VOCAB: u32 = 0x1a2bdebb;
/// The draw-font renderer `SetDefaultFontRenderer` gets (COM CLSID, IID).
pub const CLSID_DRAW_FONT_RENDERER: u32 = 0x8b3255f9;
pub const IID_FONT_RENDERER: u32 = 0xa8bc2a75;

thread_local! {
    /// _ZL27spFontStyleScriptVocabulary: set while "Font Styles" is enumerated.
    static FONT_STYLE_VOCABULARY: RefCell<Option<script::terp::VocabRef>> = const { RefCell::new(None) };
}

/// A Graphic font as the control manager takes it.
fn gzwin_font(font: Rc<Font>) -> Rc<dyn av_win::draw::FontInterface> {
    Rc::new(av_win::graphic_bind::GFont(font))
}

/// Custom cursors are on by default. The `CustomCursors` switch turns them off when its value is "off" or "disabled", compared case-insensitively.
pub fn custom_cursors_from_command_line(args: &[String]) -> bool {
    match super::pre_init::switch_value(args, "CustomCursors") {
        None => true,
        Some(v) => !matches!(v.to_ascii_lowercase().as_str(), "off" | "disabled"),
    }
}

/// The "cursors" switch: kCursorType for the value lowered ("off"/"disabled" 0, "bw" 1, "color16" 2,
/// "color"/"color256" 3), None to leave it. The value is compared lowered against "fullColor" (capital C), which
/// never matches, so `-cursors:fullColor` changes nothing, exactly like the original. Full colour comes only from
/// [`cursor_type_override`] when the community fix is on.
pub fn cursor_type_from_command_line(args: &[String]) -> Option<i32> {
    let v = super::pre_init::switch_value(args, "cursors")?.to_ascii_lowercase();
    match v.as_str() {
        "off" | "disabled" => Some(0),
        "bw" => Some(1),
        "color16" => Some(2),
        "color" | "color256" => Some(3),
        "fullColor" => Some(4),
        _ => None,
    }
}

/// The cursor type switch to apply: the command line's choice, else full colour when the `cursors_full_color`
/// community fix is on, else `None` (the render property keeps its own value).
pub fn cursor_type_override(args: &[String], full_color_fix: bool) -> Option<i32> {
    cursor_type_from_command_line(args).or(full_color_fix.then_some(FULL_COLOR_CURSOR_TYPE))
}

/// The cursor type to apply, after the mods answering the cursor site
/// (`framework::extension::decide::Site::CursorType`) saw the game's: [`cursor_type_override`] when no mod changes
/// it, else the mods' answer. The site is asked with the command line's cursor type (-1 for none) and the type the
/// game would use (the override, else `game_type`, the render property's own value).
pub fn decided_cursor_type(args: &[String], full_color_fix: bool, game_type: i32) -> Option<i32> {
    use framework::extension::decide::{Site, decide};
    let legacy = cursor_type_override(args, full_color_fix);
    let original = legacy.unwrap_or(game_type);
    let command_line = cursor_type_from_command_line(args).map_or(-1, i64::from);
    let answer = decide(Site::CursorType, [command_line, 0, 0, 0], i64::from(original));
    match i32::try_from(answer) {
        Ok(decided) if decided != original => Some(decided),
        _ => legacy,
    }
}

/// kCursorType of the full-colour cursors.
const FULL_COLOR_CURSOR_TYPE: i32 = 4;

/// Cursor filter: without custom cursors, instances 1, 3, 15..18 (`491530 >> id`), `0x43401c71`, `0x68024b0e` and the three "negative" IDs are skipped. The group must then match the cursor type.
pub fn cursor_wanted(key: &ResourceKey, custom: bool, group: u32) -> bool {
    if !custom {
        let id = key.instance_id.cast_signed();
        if id > 0 {
            if id <= 18 && (491530u32 >> id) & 1 != 0 {
                return false;
            }
        } else if matches!(key.instance_id, 0x88024b02 | 0xc8024b17 | 0xe8024b13) {
            return false;
        }
        if key.instance_id == 0x43401c71 || key.instance_id == 0x68024b0e {
            return false;
        }
    }
    key.group_id == group
}

impl Application {
    /// Sets up the window control manager, including cursors, default colours and font styles.
    pub fn setup_win_ctrl_mgr(&self) {
        let wcm = av_win::services::wcm();
        if let Some(wcm) = &wcm {
            for (id, r, g, b) in DEFAULT_COLORS {
                wcm.set_default_color_rgb(id.cast_signed(), r, g, b);
            }
        }
        if let Some(fo) = graphic::services::font_system() {
            fo.set_default_font_antialiasing(3);
            if graphic::draw::draw_system().is_some()
                && let Some(fw) = ctx().try_fw()
            {
                let obj = fw.com_ref().get_class_object_rc(CLSID_DRAW_FONT_RENDERER, IID_FONT_RENDERER);
                if let Some(obj) = obj
                    && let Some(r) = graphic::director::com_object::<graphic::draw::DrawFontRenderer>(&obj)
                {
                    let renderer: Rc<dyn graphic::font::FontRenderer> = r;
                    fo.set_default_font_renderer(Some(renderer));
                }
            }
            self.setup_font_set();
            for (size, ids) in ARTA_SYSTEM_FONTS {
                if let Some(font) = fo.font_acquire_by_name("Arta", 0, size, 2, true) {
                    font.set_font_color(crate::font_style::native_rgb(0, 0, 0), crate::font_style::DEFAULT_BACKGROUND);
                    if let Some(wcm) = &wcm {
                        let f = gzwin_font(font);
                        for &id in ids {
                            wcm.set_system_font(id.cast_signed(), Some(f.clone()));
                        }
                    }
                }
            }
            self.read_font_style_ini();
        }
        if let Some(wcm) = &wcm {
            for (instance, ids) in SYSTEM_BMPS {
                if let Some(buf) = crate::sl::sl_buffer_load(0, SYSTEM_BMP_GROUP, instance) {
                    for &id in ids {
                        wcm.set_system_bmp(id.cast_signed(), Some(buf.clone()));
                    }
                }
            }
        }

        // Reads the command line from the framework.
        let args = ctx().try_fw().map(|f| f.command_line()).unwrap_or_default();
        let custom = custom_cursors_from_command_line(&args);
        let rp = crate::sl::with(|g| g.render_properties.clone());
        let full_color = false;
        if let Some(rp) = rp.as_ref()
            && let Some(t) = decided_cursor_type(&args, full_color, rp.int_value(CURSOR_TYPE_PROPERTY))
        {
            rp.set_int_value(CURSOR_TYPE_PROPERTY, t);
        }
        let cursor_type = rp.as_ref().map_or(1, |rp| rp.int_value(CURSOR_TYPE_PROPERTY));
        let group = if (cursor_type.cast_unsigned()) < 5 {
            CURSOR_GROUPS[cursor_type.wrap::<usize>()]
        } else {
            (cursor_type.cast_unsigned()).wrapping_add(0x4a708efb)
        };
        // For each wanted key, loads the cursor image. When it loads, it is added to the cursor manager under its instance ID. The cursor loader releases its own reference when it is dropped.
        if let (Some(rm), Some(cm)) = (crate::sl::rm(), av_win::services::wm().and_then(|wm| wm.get_cursor_manager())) {
            for key in rm.get_resource_key_list(Some(TYPE_CURSOR)) {
                if cursor_wanted(&key, custom, group) {
                    let sl = av_lib::sl_cursor::SLCursor::from_key(&key);
                    if let Some(c) = sl.cursor.clone() {
                        cm.add_cursor_object(key.instance_id, Some(c as Rc<dyn framework::Object>));
                    }
                }
            }
        }

        if let Some(wcm) = &wcm {
            for (instance, id) in DEFAULT_TEXTS {
                let text = crate::sl::load_string(DEFAULT_TEXT_GROUP, instance).unwrap_or_default();
                wcm.set_default_text(id.cast_signed(), Some(&text));
            }
            wcm.set_default_text(ELLIPSIS_TEXT_ID.cast_signed(), Some("\u{2026}"));
        }
    }

    /// Reads FontStyle.ini from the first source found: `Plugins/FontStyle.ini`, then `<data>/<language>/FontStyle.ini`, then the resource written to a temporary file, which is removed at the end.
    /// "Font Aliases" are applied first. Then, if the UI script interpreter and vocabulary are available, "Font Styles" are applied.
    fn read_font_style_ini(&self) {
        let mut path = format!("{}FontStyle.ini", self.get_plugin_directory());
        if !std::path::Path::new(&path).is_file() {
            path = format!("{}FontStyle.ini", self.get_data_directory(0));
        }
        let mut temp = false;
        if !std::path::Path::new(&path).is_file() {
            // Builds a temporary path name, then reads the binary record for the resource key into it.
            let tmp = std::env::temp_dir().join(format!("avenue-FontStyle-{}.ini", std::process::id()));
            path = tmp.to_string_lossy().into_owned();
            temp = true;
            let data = crate::sl::rm().and_then(|rm| rm.get_resource_data(&FONT_STYLE_INI_KEY));
            if data.is_none_or(|d| std::fs::write(&path, d).is_err()) {
                path.clear();
            }
        }
        if !path.is_empty()
            && let Ok(ini) = framework::ini::IniFile::from_file(&path)
        {
            for (alias, actual) in ini.section_entries("Font Aliases").into_iter().flatten() {
                self.set_font_alias(alias, actual);
            }
            let ui = av_iface::prelude::ctx().try_ui_script_service();
            if let Some(ui) = ui {
                // COM()->GetClassObject(0xba2e7954, 0x1a2bdebb,
                // &spFontStyleScriptVocabulary): ScriptCOMDirector is
                // not ported, so the script crate's Vocab stands for the
                // object (module notes).
                if let Some(fw) = ctx().try_fw() {
                    let _ = fw.com_ref().get_class_object(CLSID_FONT_STYLE_VOCABULARY, IID_SCRIPT_VOCAB);
                }
                let vocab = script::terp::Vocab::new_ref();
                ui.borrow_mut().script_interpreter().push_vocabulary(vocab.clone());
                FONT_STYLE_VOCABULARY.with(|v| *v.borrow_mut() = Some(vocab));
                for (name, spec) in ini.section_entries("Font Styles").into_iter().flatten() {
                    self.set_font_style(name, spec);
                }
                FONT_STYLE_VOCABULARY.with(|v| v.borrow_mut().take());
            }
        }
        if temp && !path.is_empty() {
            let _ = std::fs::remove_file(&path);
        }
    }

    /// Adds a font substitution in the Graphic font system, passing `value` then `key`.
    pub fn set_font_alias(&self, key: &str, value: &str) {
        if let Some(fo) = graphic::services::font_system() {
            fo.add_substitution(value, key);
        }
    }

    /// Creates a font style from `spec`. Its font becomes the control manager's system font for its ID. The name is used both as its font mapping and as its vocabulary translation.
    pub fn set_font_style(&self, name: &str, spec: &str) {
        if graphic::services::font_system().is_none() {
            return;
        }
        let (Some(font), id) = crate::font_style::create_font_style_from_specification(spec) else { return };
        if let Some(wcm) = av_win::services::wcm() {
            wcm.set_system_font(id.cast_signed(), Some(gzwin_font(font)));
            wcm.set_font_mapping(id.cast_signed(), Some(name));
            FONT_STYLE_VOCABULARY.with(|v| {
                if let Some(v) = v.borrow().as_ref() {
                    v.borrow_mut().add_translation_u32(name, id);
                }
            });
        }
    }

    /// Loads fonts from the Plugins folder, then from the data directory's "Fonts/" folder.
    /// For the languages in [`ASIAN_LANGUAGES`], fonts whose family name matches one of [`asian_font_exclusions`] are removed by [`remove_excluded_fonts`].
    pub fn setup_font_set(&self) {
        let Some(fo) = graphic::services::font_system() else { return };
        fo.add_all_fonts_from_directory(&self.get_plugin_directory());
        fo.add_all_fonts_from_directory(&format!("{}Fonts/", self.dirs.data.borrow()));
        let language =
            av_iface::prelude::ctx().try_language_manager().map_or(0, |lm| lm.borrow().get_current_language());
        if language <= 20 && (ASIAN_LANGUAGES >> language) & 1 != 0 {
            let exclusions = asian_font_exclusions(&fo, language);
            remove_excluded_fonts(&fo, &exclusions);
        }
    }
}

/// Bit set of languages whose font set is trimmed: 15, 17, 18, 19 and 20.
pub const ASIAN_LANGUAGES: u32 = 0x1e8000;

/// Family names every trimmed language starts with, in order. "courier ld" and "stoclet" are kept verbatim, including their unusual spelling.
pub const COMMON_FONT_EXCLUSIONS: [&str; 4] = ["arial mt", "arta", "courier ld", "stoclet"];

/// The exclusion list [`asian_font_exclusions`] builds for `language`. It starts with [`COMMON_FONT_EXCLUSIONS`], then adds:
/// - 15: "mhei gb " (with the trailing space), "mhei b5", "hy round gothic", "cordiaupc";
/// - 17: "hg-gothic", "mhei b5", "hy round gothic", "cordiaupc";
/// - 18: "hg-gothic", "mhei gb", "hy round gothic", "cordiaupc";
/// - 19: "hg-gothic", "mhei gb", "mhei b5", "hy round gothic", then "cordiaupc" when the system fonts directory has a "micross.ttf" file and the font system's `AddFont` accepts it;
/// - 20: "hg-gothic", "mhei gb", "mhei b5", "cordiaupc", then "hy round gothic" in the same way when "Gulim.ttc" is present.
///   Other languages, including 16 (which takes the default branch), get only the common names.
///   On macOS the system fonts directory lookup always fails, so the two file-based additions never happen there.
pub fn asian_font_exclusions(fo: &graphic::font::fontsys::FontSysImpl, language: u32) -> Vec<String> {
    let mut list: Vec<String> = COMMON_FONT_EXCLUSIONS.iter().map(std::string::ToString::to_string).collect();
    let specific: &[&str] = match language {
        15 => &["mhei gb ", "mhei b5", "hy round gothic", "cordiaupc"],
        17 => &["hg-gothic", "mhei b5", "hy round gothic", "cordiaupc"],
        18 => &["hg-gothic", "mhei gb", "hy round gothic", "cordiaupc"],
        19 => &["hg-gothic", "mhei gb", "mhei b5", "hy round gothic"],
        20 => &["hg-gothic", "mhei gb", "mhei b5", "cordiaupc"],
        _ => &[],
    };
    list.extend(specific.iter().map(std::string::ToString::to_string));
    let system_font = match language {
        19 => Some(("micross.ttf", "cordiaupc")),
        20 => Some(("Gulim.ttc", "hy round gothic")),
        _ => None,
    };
    if let Some((file, name)) = system_font {
        let mut path = String::new();
        if super::get_system_fonts_directory(&mut path) {
            path.push_str(file);
            if super::file_exists(&path) && fo.add_font(&path) {
                list.push(name.to_string());
            }
        }
    }
    list
}

/// Enumerates the font families into a list of up to 64 entries. Each family name is lower-cased and checked against every exclusion in order. Each exclusion that is empty or occurs within the name causes that font to be removed by name.
/// The loop does not stop at the first match, so a family matching two exclusions is removed twice.
pub fn remove_excluded_fonts(fo: &graphic::font::fontsys::FontSysImpl, exclusions: &[String]) {
    // The snapshot is taken before any removal, as the FontInfo array is.
    let infos = fo.enumerate_font_info();
    for info in infos.iter().take(64) {
        let name = info.name.to_ascii_lowercase();
        for exclusion in exclusions {
            if exclusion.is_empty() || name.contains(exclusion.as_str()) {
                fo.remove_font_by_name(&name);
            }
        }
    }
}

#[cfg(test)]
mod setup_font_set_tests;

#[cfg(test)]
mod cursor_site_tests {
    use super::decided_cursor_type;
    use framework::extension::decide::{self, Site};

    /// A mod's answer at the cursor site: the command line's type plus 10 when it gave one, else the full-colour
    /// type.
    fn answer(site: Site, args: [i64; 4], _current: i64) -> i64 {
        assert_eq!(site, Site::CursorType);
        if args[0] >= 0 { args[0] + 10 } else { 4 }
    }

    /// A mod that keeps the game's answer.
    fn keep(_site: Site, _args: [i64; 4], current: i64) -> i64 {
        current
    }

    /// Behaviour: with no mod at the cursor site the cursor type is the command line's, else full colour with the
    /// fix on, else left alone; a mod at the site gets the command line's type and its answer wins, and a mod that
    /// keeps the game's answer changes nothing.
    /// Why: port-only (docs/MODDING.md, decision sites): a mod picks the cursor type through the site, the
    /// community fix keeps working while both paths exist.
    #[test]
    fn a_mod_at_the_cursor_site_picks_the_cursor_type() {
        let _turn = crate::mod_boot::decide_turn();
        let bw = vec!["-cursors:bw".to_owned()];
        assert_eq!(decided_cursor_type(&[], false, 3), None);
        assert_eq!(decided_cursor_type(&[], true, 3), Some(4));
        assert_eq!(decided_cursor_type(&bw, true, 3), Some(1));

        decide::install(answer, Site::CursorType.bit(), 0);
        let answered = (decided_cursor_type(&[], false, 3), decided_cursor_type(&bw, false, 3));
        decide::install(keep, Site::CursorType.bit(), 0);
        let kept = (decided_cursor_type(&[], false, 3), decided_cursor_type(&[], true, 3));
        decide::uninstall();
        assert_eq!(answered, (Some(4), Some(11)), "the mod's answer, given the command line's type");
        assert_eq!(kept, (None, Some(4)), "the game's answer kept");
    }
}
