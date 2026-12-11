//! The My Sim model bank: the instances of group 0x6a297266 read through the resource manager, plus those imported from `MySims.dat` in the My Sims directory.
//! Holds a refcount, a `loaded` flag, the template list, and the path of The Sims directory.
//! Names read from the file and the install path are decoded with `from_utf8_lossy`, so they differ only for invalid UTF-8 bytes.
//! Id, sex and sign default to 0 when `EnumKeysCallback` has no value for them, rather than being left uninitialised.
//! If the `LaunchServices` array is empty, `FindTheSimsInstallation` returns false instead of reading past the array. The array is also freed when the path conversion fails.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ::av_lib::sl_string::SLString;
use ::av_res::exemplar_cache::{PersistResourceManagerSlots, TYPE_EXEMPLAR, sp_rm_slots};
use av_iface::*;
use framework::directory::DirectoryListing;
use framework::file::{AccessMode, CreateDisposition, DiskFile};
use framework::ini::IniFile;
use framework::math::Rect;
use framework::path::Path;
use graphic::buffer::BufferInterface;

// Module-level globals are Rust constants, so nothing is constructed or registered at startup.
// The test `static_init_matches_original` checks the values.

/// Percentage zero.
pub const K_PERCENTAGE_ZERO: Percentage = Percentage(0.0);
/// Percentage one hundred (1.0).
pub const K_PERCENTAGE_ONE_HUNDRED: Percentage = Percentage(1.0);
/// Registry key for the Sims data (52 bytes). Nothing here reads the Windows registry, so it is unused.
pub const K_SIMS_REG_KEY: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Maxis\\The Sims\\SIMS_DATA";
/// Alternate registry key for the Sims install path (54 bytes).
pub const K_SIMS_REG_KEY_ALT: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Maxis\\The Sims\\InstallPath";
/// File name of the import file, `MySims.dat`.
pub const K_IMPORT_FILE_NAME: &str = "MySims.dat";
/// Magic number at the start of `MySims.dat`, checked by `LoadImports`.
pub const IMPORT_FILE_MAGIC: u32 = 0x4a32e4aa;
/// Resource group that holds the My Sim exemplars.
pub const GROUP_MY_SIM_EXEMPLARS: u32 = 0x6a297266;
/// `ExemplarType` property (0x10) and the value of the My Sim exemplars (0x26 = 38).
pub const PROP_EXEMPLAR_TYPE: u32 = 0x10;
pub const EXEMPLAR_TYPE_MY_SIM: u32 = 0x26;
/// Property ID of the My Sim id within the exemplar.
pub const PROP_MY_SIM_ID: u32 = 0xea296f8d;
pub const PROP_MY_SIM_NAME: u32 = 0xea296f8f;
pub const PROP_MY_SIM_SIGN: u32 = 0xea296f90;
pub const PROP_MY_SIM_IS_MALE: u32 = 0xea296f91;
/// Property ID of the localized name, read as a string.
pub const PROP_MY_SIM_NAME_KEY: u32 = 0xca416b3f;
/// Bundle identifier used to locate The Sims installation.
pub const THE_SIMS_BUNDLE_ID: &str = "com.westlake.TheSims";

pub type MySimTemplate = MySimPoolMySimTemplate;

/// Copy of a `MySimTemplate`: the id, the two strings with their refcount at 0, and the two bytes.
pub fn clone_template(t: &MySimTemplate) -> MySimTemplate {
    MySimTemplate {
        id: t.id,
        bitmap_file: EngineString::from_str(t.bitmap_file.as_str()),
        name: EngineString::from_str(t.name.as_str()),
        is_male: t.is_male,
        sign: t.sign,
    }
}

fn empty_template() -> MySimTemplate {
    MySimTemplate { id: 0, bitmap_file: EngineString::new(), name: EngineString::new(), is_male: false, sign: 0 }
}

// ---------------------------------------------------------------------------------------------
// Reading a property value (av_lib only has the setters). Inline here, as in
// av_audio::audio_ambience_filters. All have the same body: look up the property; without the
// property they return false and do not touch the output; otherwise read the value from the property
// object and tail call to the variant's getter (its return value).
// ---------------------------------------------------------------------------------------------

use av_iface::get_property_value as get_property_bool;

use av_iface::get_property_value as get_property_u8;

use av_iface::get_property_value as get_property_u32;
use framework::cast::*;

/// Reads a string property value from the holder into the output string.
fn get_property_string(h: &dyn PropertyHolderInterface, id: u32, out: &mut EngineString) {
    if let Some(p) = h.get_property(id) {
        p.get_property_value().get_val_string(out);
    }
}

/// Reads exactly `buf.len()` bytes and returns true only if all were read. A zero-length read on an open file counts as success.
fn read_full(file: &mut DiskFile, buf: &mut [u8]) -> bool {
    let mut got = 0;
    while got < buf.len() {
        match file.read(&mut buf[got..]) {
            Ok(0) | Err(_) => return false,
            Ok(n) => got += n,
        }
    }
    true
}

/// Fills the string from raw bytes read from the file.
fn from_bytes(s: &mut EngineString, bytes: &[u8]) {
    *s = EngineString::from_str(&String::from_utf8_lossy(bytes));
}

/// Members in the original's order (tools/sc4skel.py layout).
pub struct MySimPool {
    /// Whether the models have already been loaded.
    loaded: Cell<bool>,
    /// The list of My Sim templates.
    templates: RefCell<Vec<MySimTemplate>>,
    /// A string holding the Sims directory.
    sims_directory: RefCell<EngineString>,
}

impl MySimPool {
    /// Starts with `loaded` false and an empty template list and directory string.
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            loaded: Cell::new(false),
            templates: RefCell::new(Vec::new()),
            sims_directory: RefCell::new(EngineString::new()),
        })
    }

    /// Whether the models have already been loaded.
    pub fn loaded(&self) -> bool {
        self.loaded.get()
    }

    /// The models, in the order they were added.
    pub fn templates(&self) -> std::cell::Ref<'_, Vec<MySimTemplate>> {
        self.templates.borrow()
    }

    /// The Sims directory.
    pub fn sims_directory(&self) -> String {
        self.sims_directory.borrow().as_str().to_string()
    }

    /// Callback for each key in the Sims resource group. Only group 0x6a297266 and exemplar type 0x26 are accepted.
    /// Reads the id, the name (localized name, falling back to property 0xea296f8f), the sex, and the sign from the exemplar. The bitmap stays empty.
    /// The callback returns nothing.
    pub fn enum_keys_callback(key: &PersistResourceKey, pool: &MySimPool) {
        if key.group_id != GROUP_MY_SIM_EXEMPLARS {
            return;
        }
        let rm = ctx().rm();
        let Some(exemplar) = av_api::sl::rm_get::<dyn ResExemplarInterface>(&*rm, key) else {
            return;
        };
        // The original passes the holder without a null test.
        let holder = exemplar.as_isc_property_holder().expect("cISCResExemplar::AsISCPropertyHolder");
        let mut exemplar_type = 0u32;
        let found = get_property_u32(&*holder, PROP_EXEMPLAR_TYPE, &mut exemplar_type);
        if exemplar_type == EXEMPLAR_TYPE_MY_SIM && found {
            let mut t = empty_template();
            get_property_u32(&*holder, PROP_MY_SIM_ID, &mut t.id);
            if !::av_lib::sl_string::load_exemplar_string(
                &mut t.name,
                key.group_id,
                key.instance_id,
                PROP_MY_SIM_NAME_KEY,
                None,
            ) {
                get_property_string(&*holder, PROP_MY_SIM_NAME, &mut t.name);
            }
            get_property_bool(&*holder, PROP_MY_SIM_IS_MALE, &mut t.is_male);
            get_property_u8(&*holder, PROP_MY_SIM_SIGN, &mut t.sign);
            pool.templates.borrow_mut().push(t);
        }
        // The exemplar's release is the Rc's drop.
    }

    /// Loads imported My Sims from `MySims.dat` in the My Sims directory. The file starts with a magic u32, then holds records of {u8 n, n name bytes, u8 sex (non-zero sex is kept as is), u8 sign, u8 m, m bitmap name bytes (+ ".bmp")}.
    /// Reading stops at the first failed read, and the incomplete record is dropped. The id is always 0.
    /// Strings and working buffers persist between records. The file is closed only if it was opened.
    pub fn load_imports(&self) {
        let mut dir = EngineString::new();
        ctx().sc4().get_my_sim_directory(&mut dir);
        let path = format!("{}{}", dir.as_str(), K_IMPORT_FILE_NAME);
        let mut file = DiskFile::with_path(&path);
        if file.open(AccessMode::Read, CreateDisposition::OpenExisting, 1).is_err() {
            return;
        }
        let mut magic = [0u8; 4];
        let ok = read_full(&mut file, &mut magic);
        if u32::from_le_bytes(magic) == IMPORT_FILE_MAGIC && ok {
            // l536.f60..fb9: the working tMySimTemplate (id 0), and fde/fdf/fe0 the bytes read.
            let mut cur = empty_template();
            let mut len = [0u8; 1];
            let mut byte = [0u8; 1];
            let mut buf = [0u8; 255];
            loop {
                if !read_full(&mut file, &mut len) {
                    break;
                }
                let n = len[0] as usize;
                if !read_full(&mut file, &mut buf[..n]) {
                    break;
                }
                from_bytes(&mut cur.name, &buf[..n]);
                if !read_full(&mut file, &mut byte) {
                    break;
                }
                cur.is_male = byte[0] != 0;
                if !read_full(&mut file, &mut byte) {
                    break;
                }
                cur.sign = byte[0];
                if !read_full(&mut file, &mut len) {
                    break;
                }
                let n = len[0] as usize;
                if !read_full(&mut file, &mut buf[..n]) {
                    break;
                }
                from_bytes(&mut cur.bitmap_file, &buf[..n]);
                cur.bitmap_file.append(".bmp");
                self.templates.borrow_mut().push(clone_template(&cur));
            }
        }
        file.close();
    }
}

impl Object for MySimPool {
    // Supports only the base interface, returning this object with a new reference.
    framework::interfaces! { MySimPool { dyn Object } }
    // Reference counting is handled by `Rc`. Releasing the last reference runs no extra action.
}

/// The string and vector are dropped with the fields, so nothing extra is needed here.
impl Drop for MySimPool {
    fn drop(&mut self) {}
}

/// Gets the resource keys for a type from the resource manager, in enumeration order. Returns `None` if the call failed.
fn available_resource_keys_for_type(
    rm: &dyn PersistResourceManagerSlots,
    type_id: u32,
) -> Option<Vec<PersistResourceKey>> {
    rm.get_available_resource_list_for_type(type_id)
}

impl MySimPoolInterface for MySimPool {
    /// On the first call, loads the instances from the resource manager for type 0x6534284a, then loads the imports, and marks the pool as loaded.
    /// Then copies the templates into `out`. The copy is skipped if `out` is the pool's own vector.
    fn get_my_sim_templates(&self, out: &mut Vec<MySimTemplate>) {
        if !self.loaded.get() {
            if let Some(rm) = sp_rm_slots()
                && let Some(keys) = available_resource_keys_for_type(&*rm, TYPE_EXEMPLAR)
            {
                for key in &keys {
                    Self::enum_keys_callback(key, self);
                }
            }
            self.load_imports();
            self.loaded.set(true);
        }
        out.clear();
        out.extend(self.templates.borrow().iter().map(clone_template));
    }

    /// Writes the family members to `MySims.dat`. The image factory comes from [`gimex_factory`].
    fn import(&self, count: &mut u32) -> bool {
        self.import_with(count, the_sims_app_path, gimex_factory)
    }

    /// Looks up the installed The Sims bundle (`com.westlake.TheSims`) through Launch Services. Returns false if there is none.
    /// The path of the first URL goes into the directory string, using a 2048-byte buffer. Returns true if that directory exists.
    /// Otherwise the string stays empty and the result is false.
    fn find_the_sims_installation(&self) -> bool {
        self.find_the_sims_installation_from(the_sims_app_path())
    }
}

/// Obtains the image factory class from the COM framework and queries its face (`GimexFactoryInterface`). Returns `None` if the lookup fails.
fn gimex_factory() -> Option<Rc<dyn GimexFactoryInterface>> {
    ctx().create::<dyn GimexFactoryInterface>(av_iface::gz::CLSID_GZ_GIMEX_FACTORY)
}

/// cSLString(0xea231e96, 0x6a7630c6, true) de Import: o sexo masculino no .ini do The Sims.
pub const MALE_STRING_KEY: (u32, u32) = (0xea231e96, 0x6a7630c6);
/// Group of the sign names (cSLString(0x6a231eaa, kZodiacStringIDs[i], true)).
pub const ZODIAC_STRING_GROUP: u32 = 0x6a231eaa;
/// Twelve zodiac string IDs, one per sign.
pub const K_ZODIAC_STRING_IDS: [u32; 12] = [
    0xea822e90, 0xca822e93, 0xca822e97, 0xaa822e9b, 0xca822ea4, 0xaa822ea8, 0xca822eac, 0xca822eaf, 0xca822eb3,
    0x6a822eb6, 0x6a822eb9, 0xea822ebd,
];

/// Reads an INI entry and returns its value if the key exists.
fn ini_read_entry(ini: Option<&IniFile>, section: &str, key: &str) -> Option<EngineString> {
    ini.and_then(|i| i.read_entry(section, key)).map(EngineString::from_str)
}

/// Reads an INI key as a number. Returns `None` if the key is missing.
fn ini_read_number(ini: Option<&IniFile>, section: &str, key: &str) -> Option<i32> {
    match ini {
        Some(i) if i.read_entry(section, key).is_some() => Some(i.read_number(section, key, 0)),
        _ => None,
    }
}

/// Writes the bytes. Import only checks the result for the file magic number.
fn write_bytes(file: &mut DiskFile, bytes: &[u8]) -> bool {
    file.write(bytes).is_ok_and(|n| n == bytes.len())
}

impl MySimPool {
    /// Writes `MySims.dat` in the My Sims directory: the magic u32, then for each imported member {u8 n, first and last name joined by a space (n bytes), u8 male, u8 sign, u8 m, '<name>_<guid hex>' (m bytes)}.
    /// The face is written as `<name>_<guid hex>.bmp`.
    /// Scans `<The Sims>/UserData`, `UserData2` to `UserData99`, and the `Export/*.pub` files. Each `.pub` is decoded into an .ini, which is deleted at the end.
    /// `count` receives the number of members. If any were imported, the loaded models are emptied so the next `GetMySimTemplates` reloads them.
    /// `app_path` is the install path from Launch Services (see [`Self::find_the_sims_installation_from`]). `factory` supplies the image factory.
    pub fn import_with(
        &self,
        count: &mut u32,
        app_path: impl FnOnce() -> Option<Vec<u8>>,
        factory: impl FnOnce() -> Option<Rc<dyn GimexFactoryInterface>>,
    ) -> bool {
        // l1688.f140: the localized "Male", built before anything else.
        let male = SLString::from_ids(MALE_STRING_KEY.0, MALE_STRING_KEY.1, true);
        *count = 0;
        // Find the Sims installation on this object.
        if !self.find_the_sims_installation_from(app_path()) {
            return false;
        }
        let mut my_sim_dir = EngineString::new();
        ctx().sc4().get_my_sim_directory(&mut my_sim_dir);
        if !DirectoryListing::does_directory_exist(my_sim_dir.as_str()) {
            DirectoryListing::create_directory(my_sim_dir.as_str());
        }
        // l1688.f78: the path of the face written, extension ".bmp".
        let mut face_out = Path::from_path(my_sim_dir.as_str());
        face_out.set_extension(".bmp", false);
        let Some(gimex) = factory() else { return false };
        let path = format!("{}{}", my_sim_dir.as_str(), K_IMPORT_FILE_NAME);
        // new DiskFile (208 B), AddRef, Open(write, 1 = O_CREAT|O_TRUNC, 1).
        let mut file = DiskFile::with_path(&path);
        if file.open(AccessMode::Write, CreateDisposition::CreateAlways, 1).is_err() {
            // The original does not release the DiskFile nor the factory on this path.
            return false;
        }
        if !write_bytes(&mut file, &IMPORT_FILE_MAGIC.to_le_bytes()) {
            return false;
        }
        let sims_dir = self.sims_directory.borrow().as_str().to_string();
        for index in 1u32..=99 {
            let user_dir = if index == 1 {
                format!("{}{}UserData", sims_dir, "/")
            } else {
                format!("{}{}UserData{}", sims_dir, "/", index)
            };
            if !DirectoryListing::does_directory_exist(&user_dir) {
                continue;
            }
            let export_dir = format!("{user_dir}/Export/");
            let mut dir = DirectoryListing::new("", false, false, false);
            dir.change_directory(&export_dir, true);
            dir.set_filter("*.pub", true);
            let dir_path = dir.path().to_string_lossy().to_string();
            let names: Vec<String> = dir
                .entries()
                .iter()
                .filter(|e| e.kind == framework::directory::EntryKind::File)
                .map(|e| e.name.clone())
                .collect();
            for name in names {
                self.import_family(&dir_path, &name, &user_dir, &male, &mut face_out, &*gimex, &mut file, count);
            }
        }
        // Close the file and release it, and release the factory.
        file.close();
        drop(gimex);
        if *count == 0 {
            return false;
        }
        if self.loaded.get() {
            self.templates.borrow_mut().clear();
            self.loaded.set(false);
        }
        true
    }

    /// Handles one `.pub` file: decodes it to an .ini, reads the family, and writes the members.
    #[allow(clippy::too_many_arguments)]
    fn import_family(
        &self,
        dir_path: &str,
        name: &str,
        user_dir: &str,
        male: &SLString,
        face_out: &mut Path,
        gimex: &dyn GimexFactoryInterface,
        file: &mut DiskFile,
        count: &mut u32,
    ) {
        let pub_path = format!("{dir_path}{name}");
        // Strips the last four characters (`.pub`) and appends `.ini`.
        let stem_len = pub_path.len().wrapping_sub(4).min(pub_path.len());
        let ini_path = format!("{}.ini", &pub_path[..stem_len]);
        if !decode_pub_file(&pub_path, &ini_path) {
            return;
        }
        // new IniFile(ini_path) (120 B).
        let ini = IniFile::from_file(&ini_path).ok();
        let Some(mut web_pages) = ini_read_entry(ini.as_ref(), "FamilyDescription", "WebPages") else {
            // Close and delete the file; the .ini stays on disk.
            return;
        };
        convert_string_encoding(&mut web_pages);
        if web_pages.ends_with("/") {
            let n = web_pages.as_str().len();
            web_pages.resize(n - 1);
        }
        let gfx_dir = format!("{}/Web Pages/{}/FamilyGFX/", user_dir, web_pages.as_str());
        // Path(".../FamilyGFX/"): all directory, empty name (Splitpath).
        let mut face_in = Path::from_path(&gfx_dir);
        face_in.set_extension(".jpg", false);
        let members = ini_read_number(ini.as_ref(), "FamilyInfo", "sims_family_nummembers").unwrap_or(0);
        let mut family_name = ini_read_entry(ini.as_ref(), "FamilyInfo", "sims_family_name").unwrap_or_default();
        convert_string_encoding(&mut family_name);
        if members != 0 {
            let mut i: u32 = 1;
            loop {
                self.import_member(i, ini.as_ref(), &family_name, male, &mut face_in, face_out, gimex, file, count);
                i += 1;
                // Compared as unsigned, so a negative count becomes a very large number.
                if i > members.cast_unsigned() {
                    break;
                }
            }
        }
        drop(ini);
        let _ = std::fs::remove_file(&ini_path);
    }

    /// One family member during import.
    #[allow(clippy::too_many_arguments)]
    fn import_member(
        &self,
        i: u32,
        ini: Option<&IniFile>,
        family_name: &EngineString,
        male: &SLString,
        face_in: &mut Path,
        face_out: &mut Path,
        gimex: &dyn GimexFactoryInterface,
        file: &mut DiskFile,
        count: &mut u32,
    ) {
        const SECTION: &str = "FamilyInfo";
        let Some(mut name) = ini_read_entry(ini, SECTION, &format!("sims_familymember{i}_name")) else {
            return;
        };
        convert_string_encoding(&mut name);
        let Some(mut gender) = ini_read_entry(ini, SECTION, &format!("sims_familymember{i}_gender")) else {
            return;
        };
        convert_string_encoding(&mut gender);
        let Some(mut zodiac) = ini_read_entry(ini, SECTION, &format!("sims_familymember{i}_zodiac")) else {
            return;
        };
        convert_string_encoding(&mut zodiac);
        zodiac.make_lower();
        let Some(guid) = ini_read_number(ini, SECTION, &format!("sims_familymember{i}_guid")) else {
            return;
        };
        face_in.set_filename(&format!("family{i}_face"), false);
        let image_name = format!("{}_{:x}", name.as_str(), guid.cast_unsigned());
        face_out.set_filename(&image_name, false);
        if !make_face_bitmap(gimex, &face_in.full_path(), &face_out.full_path()) {
            return;
        }
        let full = format!("{} {}", name.as_str(), family_name.as_str());
        let n = full.len().trunc::<u8>();
        write_bytes(file, &[n]);
        write_bytes(file, &full.as_bytes()[..n as usize]);
        let is_male = gender.is_equal(&male.string, false);
        write_bytes(file, &[u8::from(is_male)]);
        let mut sign = 0u8;
        for (k, id) in K_ZODIAC_STRING_IDS.iter().enumerate() {
            let sl = SLString::from_ids(ZODIAC_STRING_GROUP, *id, true);
            let mut s = EngineString::from_str(sl.string.as_str());
            s.make_lower();
            if zodiac.as_str().as_bytes() == s.as_str().as_bytes() {
                sign = k.trunc::<u8>();
                break;
            }
        }
        // Without a sign: the original formats "Unknown zodiac symbol \\"%s\\" encountered during
        // import!\\n\\n" and discards; writes 0.
        write_bytes(file, &[sign]);
        let m = image_name.len().trunc::<u8>();
        write_bytes(file, &[m]);
        write_bytes(file, &image_name.as_bytes()[..m as usize]);
        *count += 1;
    }
}

/// Decodes a `.pub` file into an .ini. Reads `length - 4` bytes.
/// Each decoded byte is the XOR of the previous encrypted byte and the current one, with 0xbf as the initial previous byte.
/// The result is written to the .ini file, truncating it. Returns true if the write succeeded.
fn decode_pub_file(pub_path: &str, ini_path: &str) -> bool {
    let mut src = DiskFile::with_path(pub_path);
    if src.open(AccessMode::Read, CreateDisposition::OpenExisting, 1).is_err() {
        return false;
    }
    let len = src.length().unwrap_or(0).trunc::<u32>();
    let n = len.wrapping_sub(4);
    // With fewer than 4 bytes the original asks new[] for ~4 GB and the Read fails: the port does not allocate.
    if len < 4 {
        src.close();
        return false;
    }
    let mut buf = vec![0u8; n as usize];
    let ok = read_full(&mut src, &mut buf);
    src.close();
    if !ok {
        return false;
    }
    let mut prev = 0xbfu8;
    for b in &mut buf {
        let c = *b;
        *b = prev ^ c;
        prev = c;
    }
    let mut dst = DiskFile::with_path(ini_path);
    if dst.open(AccessMode::Write, CreateDisposition::CreateAlways, 1).is_err() {
        return false;
    }
    let r = write_bytes(&mut dst, &buf);
    dst.close();
    r
}

/// Converts from the system code page to UTF-8. Here the .ini is read as UTF-8 (lossy), so this is a no-op. Only non-ASCII names differ.
fn convert_string_encoding(_s: &mut EngineString) {}

/// Loads the source face image (colour 9) and creates a buffer from the graphics system.
/// If the image is not a single colour (some pixel differs from pixel (0,0) by more than 10 in red, green or blue), crops (5,2)-(41,43) into a 36x41 buffer.
/// Paints 12 corner pixels magenta (255,0,255), then writes to `dst` at quality 100.
fn make_face_bitmap(gimex: &dyn GimexFactoryInterface, src: &str, dst: &str) -> bool {
    let src_rect = Rect { left: 5, top: 2, right: 41, bottom: 43 };
    let dst_rect = Rect { left: 0, top: 0, right: 36, bottom: 41 };
    // Load the file with the flag 9; the return value is ignored, what counts is the
    // non-null buffer.
    let mut image: Option<Rc<dyn BufferInterface>> = None;
    gimex.load_from_file_2(&EngineString::from_str(src), &mut image, 9);
    let gs = ctx().gs();
    // Buffer creation in the graphics system always succeeds, so a failure here would be a bug.
    let out: Rc<dyn BufferInterface> = gs.create_buffer().expect("cGZGraphicSystem::CreateBuffer");
    let Some(image) = image else { return false };
    if !out.init(
        (dst_rect.right - dst_rect.left).cast_unsigned(),
        (dst_rect.bottom - dst_rect.top).cast_unsigned(),
        image.get_color_type(),
    ) {
        return false;
    }
    // The original does not test the return of ConvertNativeValueToRGB (uninitialised stack).
    let rgb = |v: u32| image.convert_native_value_to_rgb(v).unwrap_or((0, 0, 0));
    let (r0, g0, b0) = rgb(image.get_pixel(0, 0));
    let mut uniform = true;
    let mut x = 0;
    'outer: while x < image.width() {
        let mut y = 0;
        while y < image.height() {
            let (r, g, b) = rgb(image.get_pixel(x, y));
            let near = |a: u8, b: u8| (i32::from(a) - i32::from(b)).abs() <= 10;
            if !(near(r, r0) && near(g, g0) && near(b, b0)) {
                uniform = false;
                break 'outer;
            }
            y += 1;
        }
        x += 1;
    }
    if uniform {
        return false;
    }
    out.blt(&*image, &src_rect, &dst_rect, None);
    let key = out.convert_rgb_value_to_native(255, 0, 255);
    for (px, py) in
        [(0, 0), (1, 0), (0, 1), (34, 0), (35, 0), (35, 1), (0, 39), (0, 40), (1, 40), (35, 39), (35, 40), (34, 40)]
    {
        out.set_pixel(px, py, key);
    }
    // Saves the image at quality 100 and checks only the low byte of the result: the save counts as successful when that byte is nonzero.
    gimex.save_to_file(&EngineString::from_str(dst), &*out, &dst_rect, 100).trunc::<u8>() != 0
}

impl MySimPool {
    /// Continues the Sims installation lookup after the Launch Services query. `app_path` is the path of the first returned URL, or `None` if Launch Services found no app or the conversion failed.
    pub fn find_the_sims_installation_from(&self, app_path: Option<Vec<u8>>) -> bool {
        let Some(path) = app_path else { return false };
        *self.sims_directory.borrow_mut() = EngineString::from_str(&String::from_utf8_lossy(&path));
        if DirectoryListing::does_directory_exist(self.sims_directory.borrow().as_str()) {
            return true;
        }
        *self.sims_directory.borrow_mut() = EngineString::new();
        false
    }
}

/// The path (file system bytes) of the first app with The Sims' bundle ID: `LaunchServices`
/// through `framework::os` (None on the OSes without it, see its divergence).
fn the_sims_app_path() -> Option<Vec<u8>> {
    framework::os::application_path_for_bundle_id(THE_SIMS_BUNDLE_ID)
}
