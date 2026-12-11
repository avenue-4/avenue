//! The font registry service.
//! Keeps a map from file path to `FontFixedInfo` (family name, style, type, source type and the font objects made from the file), a set of lower-cased family names, a map from font ID to name (`FontSetName`), substitutions (name -> alternatives), the defaults given to new fonts, and the size ranges drawn without anti-aliasing.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::rc::Rc;

use framework::Object;

use super::ft::Face;
use super::gzfont::Font;
use super::{DEFAULT_COLOR, FontInterface, FontRenderer, ids};
use framework::cast::*;

/// The `FontInfo` filled in by `EnumerateFontInfo`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontInfo {
    /// Family name (char[128], at most 127 bytes kept).
    pub name: String,
    pub style: u32,
    pub font_type: u32,
}

/// `FontFixedInfo`: the fixed per-file font information.
struct FontFixedInfo {
    /// The fonts made from the file: (font, style asked for).
    fonts: Vec<(Rc<Font>, u32)>,
    name: String,
    style: u32,
    font_type: u32,
    source_type: u32,
}

/// kDefaultFontFileFilter0..3.
const FILTERS: [&str; 4] = ["*.tt?", "*.pfb", "*.mxf", "*.otf"];

fn glob(name: &[u8], pat: &[u8]) -> bool {
    match pat.split_first() {
        None => name.is_empty(),
        Some((b'*', rest)) => (0..=name.len()).any(|i| glob(&name[i..], rest)),
        Some((b'?', rest)) => !name.is_empty() && glob(&name[1..], rest),
        Some((c, rest)) => name.first() == Some(c) && glob(&name[1..], rest),
    }
}

/// FontSysImpl.
pub struct FontSysImpl {
    ref_count: Cell<u32>,
    initialized: Cell<bool>,
    service_id: Cell<u32>,
    unantialiased_min: Cell<u32>,
    unantialiased_max: Cell<u32>,
    code_page: Cell<i32>,
    default_antialiasing: Cell<u32>,
    renderer: RefCell<Option<Rc<dyn FontRenderer>>>,
    families: RefCell<BTreeSet<String>>,
    names: RefCell<BTreeMap<i32, String>>,
    fonts: RefCell<BTreeMap<String, FontFixedInfo>>,
    substitutions: RefCell<BTreeMap<String, Vec<String>>>,
    filters: Vec<String>,
    /// Per-family unantialiased size ranges (`MinMax`).
    family_ranges: RefCell<BTreeMap<String, (u32, u32)>>,
}

impl FontSysImpl {
    pub fn new() -> Rc<FontSysImpl> {
        Rc::new(FontSysImpl {
            ref_count: Cell::new(0),
            initialized: Cell::new(false),
            service_id: Cell::new(ids::SERVICE_GZFONTSYS),
            unantialiased_min: Cell::new(0),
            unantialiased_max: Cell::new(0),
            code_page: Cell::new(super::text::CP_UTF8),
            default_antialiasing: Cell::new(0),
            renderer: RefCell::new(None),
            families: RefCell::new(BTreeSet::new()),
            names: RefCell::new(BTreeMap::new()),
            fonts: RefCell::new(BTreeMap::new()),
            substitutions: RefCell::new(BTreeMap::new()),
            filters: FILTERS.iter().map(std::string::ToString::to_string).collect(),
            family_ranges: RefCell::new(BTreeMap::new()),
        })
    }

    pub fn get_service_id(&self) -> u32 {
        self.service_id.get()
    }
    pub fn set_service_id(&self, id: u32) {
        self.service_id.set(id);
    }
    pub fn get_service_priority(&self) -> i32 {
        ids::PRIORITY_GZFONTSYS
    }
    pub fn is_service_running(&self) -> bool {
        true
    }

    /// Init: the font IDs 5, 9, 6 and 10.
    pub fn init(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        self.font_set_name(5, "Times New Roman");
        self.font_set_name(9, "Arial");
        self.font_set_name(6, "Courier New");
        self.font_set_name(10, "Lucida Console");
        self.initialized.set(true);
        true
    }

    pub fn font_set_name(&self, id: i32, name: &str) -> bool {
        self.names.borrow_mut().insert(id, name.to_string());
        true
    }

    pub fn font_name(&self, id: i32) -> Option<String> {
        self.names.borrow().get(&id).cloned()
    }

    /// Shutdown: shuts every managed font down and forgets everything.
    pub fn shutdown(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        for info in self.fonts.borrow().values() {
            for (f, _) in &info.fonts {
                f.shutdown();
            }
        }
        self.fonts.borrow_mut().clear();
        self.names.borrow_mut().clear();
        self.families.borrow_mut().clear();
        self.substitutions.borrow_mut().clear();
        *self.renderer.borrow_mut() = None;
        self.initialized.set(false);
        true
    }

    pub fn set_default_code_page(&self, cp: i32) -> bool {
        self.code_page.set(cp);
        true
    }
    pub fn set_default_font_renderer(&self, r: Option<Rc<dyn FontRenderer>>) {
        if let Some(r) = &r {
            framework::refcount::add_ref(&**r); // Takes a reference on the new default font renderer.
        }
        if let Some(old) = self.renderer.borrow_mut().take() {
            framework::refcount::release(&*old); // Releases the previous default font renderer.
        }
        *self.renderer.borrow_mut() = r;
    }
    pub fn set_default_font_antialiasing(&self, mode: u32) {
        self.default_antialiasing.set(mode);
    }
    /// `SetDefaultUnantialiasedSizeRange`: without a family, the global
    /// range; with one, a range for that family (or its removal when
    /// min >= max).
    pub fn set_default_unantialiased_size_range(&self, min: u32, max: u32, family: Option<&str>) {
        match family {
            None => {
                self.unantialiased_min.set(min);
                self.unantialiased_max.set(max);
            }
            Some(f) => {
                if (min.cast_signed()) < max.cast_signed() {
                    self.family_ranges.borrow_mut().entry(f.to_string()).or_insert((min, max));
                } else {
                    self.family_ranges.borrow_mut().remove(f);
                }
            }
        }
    }

    /// `GetFontSourceTypeFromFileName`: 1 TrueType, 2 Type 1, 4 collection
    /// or OpenType, 0 unknown (the game's .mxf files: their header hides
    /// the format).
    pub fn font_source_type(path: &str) -> u32 {
        let lower = path.to_lowercase();
        let ext = lower.rfind('.').map_or("", |i| &lower[i..]);
        match ext {
            ".ttf" => return 1,
            ".ttc" | ".otf" => return 4,
            ".pfb" => return 2,
            _ => {}
        }
        let Ok(data) = std::fs::read(path) else { return 0 };
        let head = &data[..data.len().min(32)];
        if head.windows(4).any(|w| w == b"%!PS") {
            return 2;
        }
        if head.starts_with(&[0, 1, 0, 0]) {
            return 1;
        }
        if head.starts_with(b"ttcf") { 4 } else { 0 }
    }

    /// AddFont(path): registers the file once, with its family name,
    /// style and type.
    pub fn add_font(&self, path: &str) -> bool {
        if self.fonts.borrow().contains_key(path) || !Path::new(path).exists() {
            return false;
        }
        let Ok(face) = Face::new_face(path) else { return false };
        let style = Font::style_flags_of(&face);
        let name = face.family_name.clone().unwrap_or_default();
        let font_type = ((face.face_flags >> 2) & 1) + 1;
        let source_type = Self::font_source_type(path);
        self.fonts.borrow_mut().insert(
            path.to_string(),
            FontFixedInfo { fonts: Vec::new(), name: name.clone(), style, font_type, source_type },
        );
        self.families.borrow_mut().insert(name.to_lowercase());
        true
    }

    /// `AddAllFontsFromDirectory`: every file matching the filters; the
    /// count also adds one per name containing ".PFB".
    pub fn add_all_fonts_from_directory(&self, dir: &str) -> u32 {
        if dir.is_empty() {
            return 0;
        }
        let mut d = dir.to_string();
        if !d.ends_with('/') {
            d.push('/');
        }
        let mut count = 0;
        let Ok(entries) = std::fs::read_dir(&d) else { return 0 };
        let mut files: Vec<String> = entries
            .filter_map(std::result::Result::ok)
            .filter(|e| e.path().is_file())
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        files.sort();
        for filter in &self.filters {
            for f in files.iter().filter(|f| glob(f.as_bytes(), filter.as_bytes())) {
                if f.contains(".PFB") {
                    count += 1;
                }
                count += u32::from(self.add_font(&format!("{d}{f}")));
            }
        }
        count
    }

    /// AddFont(FontInterface*): makes an existing font managed (false for
    /// none). For a file that is registered, the font joins its list
    /// (`AddRef`, with the font's own style) unless a font of the same size
    /// is already there (false); for an unknown file path, an entry with
    /// the font's name, style and type (source type 0) is made and the
    /// family registered.
    pub fn add_font_object(&self, font: Option<&Rc<Font>>) -> bool {
        let Some(font) = font else { return false };
        let path = font.get_file_path();
        let mut fonts = self.fonts.borrow_mut();
        if let Some(info) = fonts.get_mut(&path) {
            if info.fonts.iter().any(|(f, _)| f.get_size() == font.get_size()) {
                return false;
            }
            framework::refcount::add_ref(&**font); // Takes a reference on the font being added.
            info.fonts.push((font.clone(), font.get_style()));
            return true;
        }
        let name = font.get_name();
        let info = FontFixedInfo {
            fonts: Vec::new(),
            name: name.clone(),
            style: font.get_style(),
            font_type: font.get_type(),
            source_type: 0,
        };
        framework::refcount::add_ref(&**font); // Takes a reference on the font being added.
        let style = font.get_style();
        fonts.entry(path).or_insert(info).fonts.push((font.clone(), style));
        self.families.borrow_mut().insert(name.to_lowercase());
        true
    }

    /// `RemoveFontByFile`: `xorl %eax, %eax; ret` (does nothing, false).
    pub fn remove_font_by_file(&self, _path: &str) -> bool {
        false
    }

    /// Forgets the family (lower-cased) and every registered file whose family name equals `name` ignoring case (same length, then both lower-cased), releasing the fonts made from it. Returns false.
    pub fn remove_font_by_name(&self, name: &str) -> bool {
        self.families.borrow_mut().remove(&name.to_lowercase());
        let lname = name.to_lowercase();
        let doomed: Vec<String> = self
            .fonts
            .borrow()
            .iter()
            .filter(|(_, i)| i.name.len() == name.len() && i.name.to_lowercase() == lname)
            .map(|(p, _)| p.clone())
            .collect();
        for path in doomed {
            let info = self.fonts.borrow_mut().remove(&path);
            if let Some(info) = info {
                for (f, _) in &info.fonts {
                    framework::refcount::release(&**f);
                }
            }
        }
        false
    }

    /// EnumerateManagedFonts(fonts, max): the fonts in the lists of every
    /// registered file (path order, then list order), without `AddRef`. With
    /// `max` 0 nothing is written and the result is the number there is;
    /// otherwise the first `max` are appended to `out` and their number
    /// returned.
    pub fn enumerate_managed_fonts(&self, out: &mut Vec<Rc<Font>>, max: u32) -> u32 {
        let mut count = 0u32;
        for info in self.fonts.borrow().values() {
            for (f, _) in &info.fonts {
                if max == 0 {
                    count += 1;
                } else if count < max {
                    out.push(f.clone());
                    count += 1;
                }
            }
        }
        count
    }

    /// AddSubstitution(name, substitute): appends to the list kept under
    /// `name` (case kept, duplicates kept). True.
    pub fn add_substitution(&self, name: &str, substitute: &str) -> bool {
        self.substitutions.borrow_mut().entry(name.to_string()).or_default().push(substitute.to_string());
        true
    }

    /// EnumerateFontSubstitutions(name, strings, max): the substitutes
    /// listed under `name` (exact key) copied into the given strings
    /// (`None` slots, null pointers in the original, are skipped); `max` is
    /// `out.len()`. Returns min(substitutes, max). The original walks all
    /// `max` slots and reads past the list for the ones after it; those
    /// slots are left as they are here.
    pub fn enumerate_font_substitutions(&self, name: &str, out: &mut [Option<String>]) -> u32 {
        let subs = self.substitutions.borrow();
        let Some(list) = subs.get(name) else { return 0 };
        let n = (list.len().trunc::<u32>()).min(out.len().trunc::<u32>());
        for (slot, s) in out.iter_mut().zip(list.iter()) {
            if let Some(o) = slot {
                *o = s.clone();
            }
        }
        n
    }

    /// IsSubstitutionAvailable(name, out): the first substitute listed
    /// under `name` (exact key) for which IsFontAvailable(substitute, 0, 0)
    /// holds.
    pub fn is_substitution_available(&self, name: &str) -> Option<String> {
        let list = self.substitutions.borrow().get(name)?.clone();
        list.into_iter().find(|s| self.is_font_available(s, 0, 0))
    }

    /// `EnumerateFontInfo`: the registered files in path order (the original
    /// answers the count without writing when `max` is 0, and keeps 127
    /// bytes of the name).
    pub fn enumerate_font_info(&self) -> Vec<FontInfo> {
        self.fonts
            .borrow()
            .values()
            .map(|i| FontInfo { name: i.name.chars().take(127).collect(), style: i.style, font_type: i.font_type })
            .collect()
    }

    /// The source type `AddFont` stored for a file.
    pub fn source_type_of(&self, path: &str) -> Option<u32> {
        self.fonts.borrow().get(path).map(|i| i.source_type)
    }

    /// IsFontAvailable(name, size, style): a registered family whose file
    /// was registered with this style (& 3).
    pub fn is_font_available(&self, name: &str, _size: u32, style: u32) -> bool {
        let lname = name.to_lowercase();
        if !self.families.borrow().contains(&lname) {
            return false;
        }
        self.fonts.borrow().values().any(|i| i.style == (style & 3) && i.name.to_lowercase() == lname)
    }

    /// FontAcquire(names, type, size, style, share): picks the registered
    /// file with the lowest score (0 for the first name, 2 for a later
    /// name, 32 for none; with no names, 4 when the type differs; plus 8 or
    /// 16 when the style differs) and returns a font of it.
    pub fn font_acquire_by_name(
        &self,
        names: &str,
        font_type: u32,
        size: u32,
        style: u32,
        share: bool,
    ) -> Option<Rc<Font>> {
        let mut list: Vec<String> = names
            .to_lowercase()
            .split(',')
            .map(|s| s.trim_matches(|c| c == ' ' || c == '\t').to_string())
            .filter(|s| !s.is_empty())
            .take(32)
            .collect();
        // Substitutions, last name first: walking every AddSubstitution
        // entry in key order, a name that is not a registered family and
        // equals (ignoring case) one of the entry's substitutes becomes the
        // entry's name; the walk goes on with the new name.
        for n in list.iter_mut().rev() {
            for (key, subs) in self.substitutions.borrow().iter() {
                if subs.iter().any(|s| s.eq_ignore_ascii_case(n)) && !self.families.borrow().contains(&n.to_lowercase())
                {
                    *n = key.to_lowercase();
                }
            }
        }
        let wanted_style = style & 0xffff_ffc3;
        let mut best: Option<(u32, String)> = None;
        for (path, info) in self.fonts.borrow().iter() {
            let mut score = if list.is_empty() {
                if info.font_type == font_type { 0 } else { 4 }
            } else {
                let lname = info.name.to_lowercase();
                match list.iter().position(|n| *n == lname) {
                    Some(0) => 0,
                    Some(_) => 2,
                    None => 32,
                }
            };
            if info.style != wanted_style {
                score += if info.style & !wanted_style == 0 { 8 } else { 16 };
            }
            if best.as_ref().is_none_or(|(b, _)| score < *b) {
                best = Some((score, path.clone()));
            }
        }
        let (_, path) = best?;
        if share {
            let fonts = self.fonts.borrow();
            if let Some(f) = fonts[&path].fonts.iter().find(|(f, s)| f.get_size() == size && *s == style) {
                framework::refcount::add_ref(&*f.0); // Takes a reference on the font being acquired.
                return Some(f.0.clone());
            }
        }
        self.font_acquire_by_path(&path, size, style, share)
    }

    /// FontAcquire(path, size, style, share): a shared font of this file,
    /// size and style if one exists, else a new Font set up with the
    /// defaults (code page, renderer, antialiasing unless the size is in
    /// an unantialiased range).
    pub fn font_acquire_by_path(&self, path: &str, size: u32, style: u32, share: bool) -> Option<Rc<Font>> {
        if size == 0 || !Path::new(path).exists() {
            return None;
        }
        if share {
            for (p, info) in self.fonts.borrow().iter() {
                if p == path
                    && let Some((f, _)) = info.fonts.iter().find(|(f, s)| f.get_size() == size && *s == style)
                {
                    framework::refcount::add_ref(&**f); // Takes a reference on the font being acquired.
                    return Some(f.clone());
                }
            }
        }
        let font = Font::new();
        framework::refcount::add_ref(&*font); // Takes a reference on the font being acquired.
        font.set_file_path(path);
        font.set_size(size);
        font.set_style(style, true);
        font.set_code_page(self.code_page.get());
        font.set_renderer(self.renderer.borrow().clone());
        let mut aa = self.default_antialiasing.get();
        if self.unantialiased_min.get() <= size && self.unantialiased_max.get() >= size {
            aa = 1;
        } else if let Some(&(min, max)) = self.family_ranges.borrow().get(&font.get_name()) {
            // The name is read before Init, so it is still empty here.
            if min <= size && max >= size {
                aa = 1;
            }
        }
        font.set_antialiasing(aa);
        if !font.init() {
            framework::refcount::release(&*font); // Releases the reference taken while acquiring the font.
            return None;
        }
        if share {
            let mut fonts = self.fonts.borrow_mut();
            let info = fonts.entry(path.to_string()).or_insert_with(|| FontFixedInfo {
                fonts: Vec::new(),
                name: font.get_name(),
                style: font.get_style(),
                font_type: font.get_type(),
                source_type: 0,
            });
            info.fonts.push((font.clone(), style));
            self.families.borrow_mut().insert(font.get_name().to_lowercase());
        }
        framework::refcount::add_ref(&*font); // Takes a reference on the font.
        if !share {
            framework::refcount::release(&*font); // Releases the font reference.
        }
        Some(font)
    }

    /// FontAcquire(id, size, style, color, share): calls the name variant
    /// with an empty name and the ID as the type (the `FontSetName` table is
    /// not consulted), then SetFontColor(color, 0x8000000).
    pub fn font_acquire_by_id(&self, id: i32, size: u32, style: u32, color: u32, share: bool) -> Option<Rc<Font>> {
        let f = self.font_acquire_by_name("", id.cast_unsigned(), size, style, share)?;
        f.set_font_color(color, DEFAULT_COLOR);
        Some(f)
    }

    /// `FontRelease`: releases the managed font; on its last list reference
    /// the font leaves the list. Returns what Release returned.
    pub fn font_release(&self, font: &Rc<Font>) -> u32 {
        let mut result = 0;
        for info in self.fonts.borrow_mut().values_mut() {
            if let Some(i) = info.fonts.iter().position(|(f, _)| Rc::ptr_eq(f, font)) {
                result = framework::refcount::release(&**font); // Releases the font and keeps the resulting count.
                if result == 1 {
                    result = framework::refcount::release(&**font); // Releases the font and keeps the resulting count.
                    info.fonts.remove(i);
                }
                break;
            }
        }
        result
    }
}

/// FontSysInterface (IID 6764896), the class as its own face: the port has no
/// FontSysInterface trait yet (28 slots, `tools/sc4skel.py --rust-iface
/// FontSysInterface=FontSysImpl`); its only implementation, this struct, is the
/// face, so callers get the methods they call.
impl framework::object::InterfaceId for FontSysImpl {
    const IID: u32 = ids::IID_IGZFONTSYS;
}

impl Object for FontSysImpl {
    // Exposes the unknown, system-service and font-system interfaces; the font-system interface is the struct itself (see the `Interface` impl above).
    framework::interfaces! { FontSysImpl {
        dyn Object,
        dyn framework::system_service::SystemServiceInterface,
        struct FontSysImpl,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => {
                self.ref_count.set(self.ref_count.get() + 1);
                self.ref_count.get()
            }
            framework::refcount::Op::Release => {
                if self.ref_count.get() >= 2 {
                    self.ref_count.set(self.ref_count.get() - 1);
                    return self.ref_count.get();
                }
                self.shutdown();
                self.ref_count.set(0);
                0
            }
            framework::refcount::Op::Get => self.ref_count.get(),
        }
    }
}

/// The SystemServiceInterface side the framework drives. FontSysImpl has no tick
/// priority of its own (the binary has no `GetServiceTickPriority` for it),
/// so its service priority stands in.
impl framework::system_service::SystemServiceInterface for FontSysImpl {
    fn service_id(&self) -> u32 {
        self.get_service_id()
    }
    fn set_service_id(&mut self, id: u32) {
        FontSysImpl::set_service_id(self, id);
    }
    fn service_priority(&self) -> i32 {
        self.get_service_priority()
    }
    fn service_tick_priority(&self) -> i32 {
        self.get_service_priority()
    }
    fn is_service_running(&self) -> bool {
        FontSysImpl::is_service_running(self)
    }
    /// `SetServiceRunning`: does nothing.
    fn set_service_running(&mut self, _running: bool) {}
    fn init(&mut self) -> bool {
        FontSysImpl::init(self)
    }
    fn shutdown(&mut self) -> bool {
        FontSysImpl::shutdown(self)
    }
    /// `OnIdle` returns 0.
    fn on_idle(&mut self, _elapsed: u32) -> bool {
        false
    }
    fn on_tick(&mut self, _elapsed: u32) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_match_like_the_game() {
        assert!(glob(b"Arial MT.mxf", b"*.mxf"));
        assert!(glob(b"x.ttf", b"*.tt?"));
        assert!(!glob(b"x.tt", b"*.tt?"));
        assert!(!glob(b"x.MXF", b"*.mxf"));
    }
}
