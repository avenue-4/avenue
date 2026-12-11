//! The preferences block and its I/O (card "app-prefs"): the struct the app creates in its
//! constructor, reading and saving preferences (a DBPF "`SimCity` 4.cfg" holding it as one record),
//! reading the command line, handling preferences changes, getting and applying video preferences,
//! and the startup resolution checks.
//!
//! The block is kept as the original's bytes (it is saved and loaded as a raw 5940-byte record,
//! version 21), with typed accessors by offset. Offsets the other modules read are in [`off`]; each
//! notes where the original reads it.

use av_iface::msg::{self, MessageServer2Ext as _};
use av_iface::prelude::ctx;
use std::io::{BufReader, Cursor};

use super::Application;

mod cmdline;
#[cfg(test)]
use cmdline::is_full_path;
pub(crate) use cmdline::{CmdLine, on_off};
use cmdline::{ato_uint32_hex_a, contains, cpu_priority, scan_uxuxu, user_dir_path};
use framework::cast::*;

/// Size in bytes of the preferences block. The saved record is 5940 bytes.
pub const SIZE: usize = 0x1734;

/// Offsets into the block that code outside this module uses.
pub mod off {
    /// Audio preferences sub-block, at offset 0x4.
    pub const AUDIO: usize = 0x4;
    /// Audio enabled flag (`preferences[105]`); the audio director is added when this is on.
    pub const AUDIO_ENABLED: usize = 0x69;
    /// Shows the realtime debug display when set; checked at app init.
    pub const SHOW_DEBUG_DISPLAY: usize = 0x498;
    /// App preferences sub-block, at offset 0x4a4.
    pub const APP: usize = 0x4a4;
    /// Pause on focus loss flag (`preferences[1188]`). Enabling full-game pause on app focus loss sets it, and applying preferences reads it.
    pub const PAUSE_ON_FOCUS_LOSS: usize = 0x4a4;
    /// `spPreferences[1262]`: `cWinApp::Init` opens the time display mini window.
    pub const TIME_DISPLAY_WINDOW: usize = 0x4ee;
    /// `preferences[1263]`: IME on (`AddSystemServices` creates the IME server/proxy).
    pub const IME_ENABLED: usize = 0x4ef;
    /// The video preferences block at `VIDEO`, which Init passes to Get/ApplyVideoPreferences; its
    /// first byte is the "pick video settings automatically" flag (ctor 1).
    pub const VIDEO: usize = 0xf0c;
    pub const VIDEO_AUTO: usize = 0xf0c;
    /// Region screen clouds flag (`spPreferences[3857]`), read when the region screen initialises.
    pub const REGION_CLOUDS: usize = 0xf11;
    /// Set when the hardware driver failed (Init, "software driver" path).
    pub const VIDEO_HW_FAILED: usize = 0xf13;
    /// Width, height and depth, written by Init after `GetAutoVideoPreferences` (ctor 1024, 768,
    /// 0).
    pub const VIDEO_WIDTH: usize = 0xf1c;
    pub const VIDEO_HEIGHT: usize = 0xf20;
    pub const VIDEO_DEPTH: usize = 0xf24;
    /// Full screen (`ReadCommandLine` "-f" sets, "-w" clears;
    /// `DoPreferencesChanged` passes `== 0` to `PreInitSetWindowedMode`).
    pub const VIDEO_FULL_SCREEN: usize = 0xf17;
    /// Language ID (`DoPreferencesChanged`).
    pub const LANGUAGE_ID: usize = 0x4a8;
    /// 64-byte language name ("-l:" in `ReadCommandLine`).
    pub const LANGUAGE_NAME: usize = 0x4ac;
    /// f32 simulation speed setting ("-sim:", ctor 50.0).
    pub const SIM_SPEED: usize = 0x470;
    /// Tutorial preferences sub-block, at offset 0xf34, 2048 bytes long.
    pub const TUTORIAL: usize = 0xf34;
}

/// The preferences block (bytes as the original lays them out).
pub struct Preferences {
    pub raw: Box<[u8; SIZE]>,
}

impl Preferences {
    /// The default values written into a freshly allocated block, in the order they are set. Bytes no default reaches (padding such as 0x2..0x3, 0x6b, 0x475..0x477) stay zero.
    pub fn new() -> Self {
        let mut p = Self { raw: Box::new([0u8; SIZE]) };
        p.write_defaults();
        p
    }

    /// The ctor's sequence of stores (also the `tmp` `ReadPreferences` fills
    /// before `GetVoid`).
    fn write_defaults(&mut self) {
        self.set_u16(0x0, 0);
        audio_preferences_ctor(&mut self.raw[off::AUDIO..off::AUDIO + 0x67]);
        self.set_u32(0x46c, 0);
        self.raw[0x26c..0x46c].fill(0); // memset8(+0x26c, 0, 512)
        self.raw[0x6c..0x26c].fill(0); // memset8(+0x6c, 0, 512)
        self.set_f32(0x470, 50.0); // 0x42480000
        self.set_u8(0x474, 0);
        self.raw[0x478..=0x498].fill(0);
        self.set_u8(0x49c, 1);
        self.set_u32(0x4a0, 0);
        app_preferences_ctor(&mut self.raw[off::APP..off::APP + 0x9ac]);
        self.raw[0xe50..0xe58].fill(0);
        self.raw[0xe58..0xe58 + 100].fill(0);
        self.raw[0xefc..0xf04].copy_from_slice(&0x8000_0000_8000_0000u64.to_le_bytes());
        self.set_u16(0xf04, 0x101);
        self.raw[0xebc..0xefc].fill(0);
        self.set_u32(0xf08, 0x0101_0101);
        self.set_u8(0xf0c, 1);
        self.raw[0xf0d..0xf15].copy_from_slice(&0x0101_0101_0303_0303u64.to_le_bytes());
        self.set_u8(0xf15, 1);
        self.set_u16(0xf16, 0x103);
        self.set_u8(0xf18, 1);
        self.set_u32(0xf1c, 1024);
        self.set_u32(0xf20, 768);
        self.set_u32(0xf24, 0);
        self.set_u8(0xf28, 3);
        self.raw[0xf2c..0xf34].fill(0);
        // Tutorial preferences start zeroed: 1024 bytes from the start, 256 bytes after that and 768 bytes after that, which together cover the whole 2048-byte
        // block.
        self.raw[off::TUTORIAL..off::TUTORIAL + 0x800].fill(0);
    }

    /// The C string at `off` (strcpy'd names such as the language in `LANGUAGE_NAME`).
    pub fn c_str_at(&self, off: usize) -> &[u8] {
        let s = &self.raw[off..];
        &s[..s.iter().position(|&b| b == 0).unwrap_or(s.len())]
    }
    pub fn u8_at(&self, off: usize) -> u8 {
        self.raw[off]
    }
    pub fn set_u8(&mut self, off: usize, v: u8) {
        self.raw[off] = v;
    }
    pub fn u16_at(&self, off: usize) -> u16 {
        u16::from_le_bytes([self.raw[off], self.raw[off + 1]])
    }
    pub fn set_u16(&mut self, off: usize, v: u16) {
        self.raw[off..off + 2].copy_from_slice(&v.to_le_bytes());
    }
    pub fn u32_at(&self, off: usize) -> u32 {
        u32::from_le_bytes(self.raw[off..off + 4].try_into().unwrap())
    }
    pub fn set_u32(&mut self, off: usize, v: u32) {
        self.raw[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
    pub fn f32_at(&self, off: usize) -> f32 {
        f32::from_bits(self.u32_at(off))
    }
    pub fn set_f32(&mut self, off: usize, v: f32) {
        self.set_u32(off, v.to_bits());
    }
    pub fn flag(&self, off: usize) -> bool {
        self.raw[off] != 0
    }
}

impl Default for Preferences {
    fn default() -> Self {
        Self::new()
    }
}

/// Sets the audio defaults, with `a` the audio sub-block (block + 4): byte f0 = 1;
/// u32 fields f4..f20 = {1024, 800, 1, 0, 1, 1, 1, 1}; f24..f63 = 0; byte f64 = 0;
/// u16 f65 = 0x101; 30 bytes of 1 from f40; 30 bytes of 1 from f70.
fn audio_preferences_ctor(a: &mut [u8]) {
    a[0] = 1;
    for (i, v) in [1024u32, 800, 1, 0, 1, 1, 1, 1].into_iter().enumerate() {
        a[4 + 4 * i..8 + 4 * i].copy_from_slice(&v.to_le_bytes());
    }
    a[0x24..0x64].fill(0);
    a[0x64] = 0;
    a[0x65] = 1;
    a[0x66] = 1;
    a[0x28..0x28 + 30].fill(1);
    a[0x46..0x46 + 30].fill(1);
}

/// Sets the app defaults, with `a` the app sub-block (block + 0x4a4): byte f0 = 0; u32 f4 = 1; f8..f47 = 0; u32 f48 = 0x01000101; the 2400 bytes from f4c zeroed; 64 bytes from f8 zeroed; then the 2400 bytes from f4c zeroed again.
fn app_preferences_ctor(a: &mut [u8]) {
    a[0] = 0;
    a[4..8].copy_from_slice(&1u32.to_le_bytes());
    a[8..0x48].fill(0);
    a[0x48..0x4c].copy_from_slice(&0x0100_0101u32.to_le_bytes());
    a[0x4c..0x4c + 2400].fill(0);
}

/// Key (type, group, instance) of the preferences record in the packed file, used both when reading and when saving.
pub const RECORD_TGI: persist::dbpf::TGI =
    persist::dbpf::TGI { type_id: 0xa9dd6e06, group_id: 0x49dd6e08, instance_id: 1 };
/// The record version both pass (AutoSaveRecord(..., 21); Read checks f18 == 21).
pub const RECORD_VERSION: u16 = 21;

/// The cfg record: a 16-bit version followed by the 5940 bytes of the block. Little-endian, matching the byte order the packed file's serial records use.
pub fn encode_record(p: &Preferences) -> Vec<u8> {
    let mut v = Vec::with_capacity(2 + SIZE);
    v.extend_from_slice(&RECORD_VERSION.to_le_bytes());
    v.extend_from_slice(&p.raw[..]);
    v
}

/// The block in a cfg record, when the version is 21 and the 5940 bytes are
/// all there (`GetVoid` fails on a short record and the block is kept).
pub fn decode_record(record: &[u8]) -> Option<Box<[u8; SIZE]>> {
    if record.len() < 2 || u16::from_le_bytes([record[0], record[1]]) != RECORD_VERSION {
        return None;
    }
    let body: &[u8; SIZE] = record.get(2..2 + SIZE)?.try_into().ok()?;
    Some(Box::new(*body))
}

/// The command line the framework provides; empty when there is no framework.
fn framework_command_line() -> Vec<String> {
    ctx().try_fw().map(|f| f.command_line()).unwrap_or_default()
}

impl Application {
    /// Reads the preferences record {0xa9dd6e06, 0x49dd6e08, 1} from the '`SimCity` 4.cfg' packed file. If its version is 21 and it holds 5940 bytes, it replaces the block with them and clears the first-run-after-install flag. The return value is whether the block was replaced.
    /// The file is read with `persist::DBPF`; an unreadable file counts as a failed open.
    pub fn read_preferences(&self) -> bool {
        let path = self.get_app_preferences_file_path();
        let Ok(bytes) = std::fs::read(&path) else { return false };
        let mut r = BufReader::new(Cursor::new(bytes));
        let Ok(db) = persist::DBPF::read(&mut r) else { return false };
        let Some(entry) = db.get_entry(&RECORD_TGI).cloned() else { return false };
        let Ok(data) = db.read_entry(&mut r, &entry) else { return false };
        let Some(raw) = decode_record(&data) else { return false };
        self.preferences.borrow_mut().raw = raw;
        self.update(|s| s.run_first_time_after_install = false);
        true
    }

    /// Saves the preferences: sets byte 0x4a8 to 1, zeroes 64 bytes from 0x4ac, and sets byte 0x4ef to 1. Then the file is removed and rewritten with the single record (version 21 plus 5940 bytes). The return value is whether the file was written.
    /// The file is written with `persist::DBPFWriter`, with `RefPack` compression on. Header dates and record offsets may differ from files written by the game itself; the decoded record is the same.
    pub fn save_preferences(&self) -> bool {
        {
            let mut p = self.preferences.borrow_mut();
            p.set_u32(off::LANGUAGE_ID, 1);
            p.raw[off::LANGUAGE_NAME..off::LANGUAGE_NAME + 64].fill(0);
            p.set_u8(off::IME_ENABLED, 1);
        }
        let path = self.get_app_preferences_file_path();
        let _ = std::fs::remove_file(&path);
        let record = encode_record(&self.preferences.borrow());
        let write = || -> std::io::Result<()> {
            let mut f = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(true).open(&path)?;
            let mut w = persist::DBPFWriter::new();
            w.enable_compression_all(true);
            w.write_record(&mut f, RECORD_TGI, &record)?;
            w.flush(&mut f)
        };
        write().is_ok()
    }

    /// Reads the startup switches from the framework's command line.
    pub fn read_command_line(&self) {
        self.read_command_line_args(&framework_command_line());
    }

    /// `ReadCommandLine` on `args` (argv[0] first). One value string is shared
    /// by every query (l88 in the original), so a switch that answers
    /// without assigning it (a bare `-r`) sees the previous value.
    pub(crate) fn read_command_line_args(&self, args: &[String]) {
        let cl = CmdLine { args };
        let prefs = self.preferences.clone();
        let mut v: Vec<u8> = Vec::new();

        // The "IME" switch turns the input method setting on or off.
        if cl.is_switch_present("IME", &mut v, true) {
            v.make_ascii_lowercase();
            if let Some(on) = on_off(&v) {
                prefs.borrow_mut().set_u8(off::IME_ENABLED, u8::from(on));
            }
        }
        // 'r' (114, slot 8): "%ux%ux%u" into width, height, depth.
        if cl.is_char_switch_present(b'r', &mut v, true) {
            let (mut w, mut h, mut d) = {
                let p = prefs.borrow();
                (p.u32_at(off::VIDEO_WIDTH), p.u32_at(off::VIDEO_HEIGHT), p.u32_at(off::VIDEO_DEPTH))
            };
            scan_uxuxu(&v, [&mut w, &mut h, &mut d]);
            if w == 0 || h == 0 {
                let p = prefs.borrow();
                w = p.u32_at(off::VIDEO_WIDTH);
                h = p.u32_at(off::VIDEO_HEIGHT);
            }
            self.fix_startup_resolution(&mut w, &mut h, &cl);
            let mut p = prefs.borrow_mut();
            if d == 0 {
                d = p.u32_at(off::VIDEO_DEPTH);
            }
            p.set_u32(off::VIDEO_WIDTH, w);
            p.set_u32(off::VIDEO_HEIGHT, h);
            p.set_u32(off::VIDEO_DEPTH, d);
        }
        // "f" / "w" (GetIndexOfSwitch, slot 12): full screen on / off.
        if cl.get_index_of_switch("f", 0) >= 0 {
            prefs.borrow_mut().set_u8(off::VIDEO_FULL_SCREEN, 1);
        }
        if cl.get_index_of_switch("w", 0) >= 0 {
            prefs.borrow_mut().set_u8(off::VIDEO_FULL_SCREEN, 0);
        }
        // "g": a value starting with 'p'/'P' sets `PAUSE_ON_FOCUS_LOSS` (pause on focus loss).
        if cl.is_switch_present("g", &mut v, true) && v.first().is_some_and(|&c| c | 0x20 == b'p') {
            prefs.borrow_mut().set_u8(off::PAUSE_ON_FOCUS_LOSS, 1);
        }
        // "d": the driver class ID in `command_line_value_7b8` (0 when the switch is absent).
        self.update(|s| s.command_line_value_7b8 = 0);
        if cl.is_switch_present("d", &mut v, true) {
            v.make_ascii_lowercase();
            let id: u32 = if contains(&v, b"opengl") {
                0xc4554841
            } else if contains(&v, b"soft") {
                0x7aca35c6
            } else if contains(&v, b"dx") || contains(&v, b"directx") {
                0xbadb6906
            } else {
                ato_uint32_hex_a(&v)
            };
            self.update(|s| s.command_line_value_7b8 = id.cast_signed());
        }
        // "l": the language name, without a leading ':' and '"' and a trailing
        // '"', cut to 63 bytes, strcpy'd to `LANGUAGE_NAME`.
        if cl.is_switch_present("l", &mut v, true) {
            if v.first() == Some(&b':') {
                v.remove(0);
                if v.first() == Some(&b'"') {
                    v.remove(0);
                }
                if v.last() == Some(&b'"') {
                    v.pop();
                }
            }
            v.truncate(63);
            let mut p = prefs.borrow_mut();
            let n = v.iter().position(|&b| b == 0).unwrap_or(v.len());
            p.raw[off::LANGUAGE_NAME..off::LANGUAGE_NAME + n].copy_from_slice(&v[..n]);
            p.raw[off::LANGUAGE_NAME + n] = 0;
        }
        // "audio", else "sound": the audio director.
        if cl.is_switch_present("audio", &mut v, true) || cl.is_switch_present("sound", &mut v, true) {
            v.make_ascii_lowercase();
            if let Some(on) = on_off(&v) {
                let mut p = prefs.borrow_mut();
                p.set_u8(off::AUDIO, u8::from(on));
                p.set_u8(off::AUDIO_ENABLED, u8::from(on));
            }
        }
        // "radio", else "music": a u32 setting.
        if cl.is_switch_present("radio", &mut v, true) || cl.is_switch_present("music", &mut v, true) {
            v.make_ascii_lowercase();
            if let Some(on) = on_off(&v) {
                prefs.borrow_mut().set_u32(0x10, u32::from(on));
            }
        }
        // "sim": parsed with `rz_atof_english`, stored as a float in `SIM_SPEED`.
        if cl.is_switch_present("sim", &mut v, true) {
            let f = framework::xglobal::parse_float_english(&v).to_f32_lossy();
            prefs.borrow_mut().set_f32(off::SIM_SPEED, f);
        }
        // "XDD": the realtime debug display setting.
        if cl.is_switch_present("XDD", &mut v, true) {
            v.make_ascii_lowercase();
            if let Some(on) = on_off(&v) {
                prefs.borrow_mut().set_u8(off::SHOW_DEBUG_DISPLAY, u8::from(on));
            }
        }
        // "UserDir": "off"/"disabled" -> the data directory; a full path (IsFullPath) -> that path,
        // original case.
        if cl.is_switch_present("UserDir", &mut v, true) {
            let low = v.to_ascii_lowercase();
            if low == b"off" || low == b"disabled" {
                let data = self.dirs.data.borrow().clone();
                *self.dirs.user_data.borrow_mut() = data;
            } else if let Some(dir) = user_dir_path(&v) {
                *self.dirs.user_data.borrow_mut() = dir;
            } else {
                framework::av_warn!(
                    "engine",
                    "-UserDir:{} ignored: it must be a full path with no component starting with '.'",
                    String::from_utf8_lossy(&v)
                );
            }
        }
        // "CPUPriority": "low" or "high", applied to the process in live play only.
        if cl.is_switch_present("CPUPriority", &mut v, true)
            && let Some(high) = cpu_priority(&v)
            && !framework::clock::deterministic()
            && !framework::os::set_process_priority(high)
        {
            framework::av_warn!("engine", "-CPUPriority:{} refused by the system", String::from_utf8_lossy(&v));
        }
        // The `CPUCount` switch is parsed but has no effect: the CPU usage setter does nothing on this platform.
        let _ = cl.is_switch_present("CPUCount", &mut v, true);
        // The `AutoZoomChange` switch sets boolean render property 37 to the switch's value. Does nothing when there are no render properties.
        if cl.is_switch_present("AutoZoomChange", &mut v, true) {
            v.make_ascii_lowercase();
            if let Some(on) = on_off(&v)
                && let Some(rp) = self.render_properties.borrow().as_ref()
                && let Some(b) = rp.bools.borrow_mut().get_mut(37)
            {
                *b = on;
            }
        }
    }

    /// Applies the preferences; `startup` selects the startup-only steps (language and video).
    pub fn do_preferences_changed(&self, startup: bool) {
        let pause = self.preferences.borrow().u8_at(off::PAUSE_ON_FOCUS_LOSS) != 0;
        self.enable_full_game_pause_on_app_focus_loss(pause);
        if startup {
            self.preferences.borrow_mut().set_u8(0x4eb, 0);
            self.apply_startup_language();
            self.apply_startup_video();
        }
        // The city lookup gives the simulator speed from the tick table, indexed by
        // clamp(`SIM_SPEED` * 8 / 101).
        // The city object is not ported; the boot calls this before any city exists.
        if let Some(ccm) = self.get_cheat_code_manager() {
            // Each `-x:CODE` switch is handed to default cheat-code processing. The first argument with `x` at index 1 is then removed from a copy of the command line.
            let mut args = framework_command_line();
            let mut v = Vec::new();
            while (CmdLine { args: &args }).is_switch_present("x", &mut v, true) {
                let _ = av_iface::sl::CheatCodeManagerInterface::do_default_cheat_code_processing(
                    &*ccm,
                    &String::from_utf8_lossy(&v),
                    &mut 0,
                );
                match args.iter().position(|a| a.as_bytes().windows(1).position(|w| w == b"x") == Some(1)) {
                    Some(i) => {
                        args.remove(i);
                    }
                    None => break,
                }
            }
        }
    }

    /// Startup language step: the language chosen by [`choose_startup_language`] is set as the current language and stored in the preferences (at 0x4a8).
    fn apply_startup_language(&self) {
        let Some(lm) = av_iface::prelude::ctx().try_language_manager() else {
            return;
        };
        let name = String::from_utf8_lossy(self.preferences.borrow().c_str_at(off::LANGUAGE_NAME)).into_owned();
        let id = choose_startup_language(&name, &*lm.borrow(), super::get_installed_language_and_country_ids);
        if let Some(id) = id {
            lm.borrow_mut().set_current_language(id);
            self.preferences.borrow_mut().set_u32(off::LANGUAGE_ID, id);
        }
    }

    /// Startup video step: reads the screen metrics; forces full screen when the desktop depth is neither 16 nor 32, or when the screen is smaller than the preference; then sets the desired resolution and the windowed flag, and the graphics driver class taken from offsets 0x7b8 and 0xf13 of the block.
    fn apply_startup_video(&self) {
        use graphic::simgl::graphic_system::{self as gsys, DisplayMetrics, GraphicSystemImpl};
        let Some(gs) = graphic::services::get::<std::rc::Rc<GraphicSystemImpl>>(graphic::ids::SERVICE_GZGRAPHICSYSTEM)
        else {
            return;
        };
        let m = gs.get_screen_metrics();
        let mut p = self.preferences.borrow_mut();
        if m.depth != 16 && m.depth != 32 {
            p.set_u8(off::VIDEO_FULL_SCREEN, 1);
        }
        if p.u8_at(off::VIDEO_FULL_SCREEN) == 0
            && (m.width < p.u32_at(off::VIDEO_WIDTH) || m.height < p.u32_at(off::VIDEO_HEIGHT))
        {
            p.set_u8(off::VIDEO_FULL_SCREEN, 1);
        }
        let depth = p.u32_at(off::VIDEO_DEPTH);
        let mut want = DisplayMetrics::new(p.u32_at(off::VIDEO_WIDTH), p.u32_at(off::VIDEO_HEIGHT), depth);
        if depth == 0 {
            if m.depth != 0 {
                want.depth = m.depth;
            }
        } else if depth != m.depth && p.u8_at(off::VIDEO_FULL_SCREEN) == 0 {
            want.depth = m.depth;
        }
        gsys::pre_init_set_desired_game_resolution(want);
        gsys::pre_init_set_windowed_mode(p.u8_at(off::VIDEO_FULL_SCREEN) == 0);
        const SOFT: u32 = 0x7aca35c6;
        const DX: u32 = 0xbadb6906;
        let mut id = self.st.get().command_line_value_7b8.cast_unsigned();
        if id == SOFT {
            p.set_u8(off::VIDEO_HW_FAILED, 0);
        } else if id == 0 {
            let f13 = p.u8_at(off::VIDEO_HW_FAILED);
            id = if f13 == 1 { DX } else { 0 };
            if f13 == 0 {
                id = SOFT;
            }
        } else {
            p.set_u8(off::VIDEO_HW_FAILED, if id == DX { 1 } else { 255 });
        }
        if id != 0 {
            gs.set_default_driver_class_id(id);
        }
    }

    /// The video preferences record inside the app block, at `preferences[0xf0c]`; startup passes it to the get and apply video preference functions.
    pub fn video_preferences(&self) -> av_iface::VideoPreferences {
        let face: std::rc::Rc<av_iface::app::Preferences> =
            std::rc::Rc::new(crate::sl::PrefsBytes(self.preferences.clone()));
        av_iface::VideoPreferences::in_preferences(face)
    }

    /// Fills the video record with the automatic settings from the config rule manager: bytes 1..10, 12 and 28 come from option groups 0..10 and 15 (in [`av_iface::VideoPreferences::GROUPS`] order); byte 11 is set to 1; the resolution comes from native display resolution 11, and the depth from group 12 (0 gives 16, 1 gives 32, otherwise unchanged).
    /// The config rule manager is used without a presence check. The platform display's native resolutions are not reachable from this crate, so group 11 is still queried in the same order but the record keeps its width and height.
    /// No borrow of the block is held across the config rule manager calls; the block is borrowed only for each byte access.
    pub fn get_auto_video_preferences(&self, vp: &av_iface::VideoPreferences) -> bool {
        use av_iface::{VideoPreferences as V, tVideoOptionGroup};
        let crm = self.config_rule_manager.borrow().clone().expect("cSC4App+0x768 (the original does not test it)");
        for (group, at) in V::GROUPS {
            if group == 15 {
                vp.set_u8(V::FB, 1);
            }
            vp.set_u8(at, crm.get_option_group_auto_setting(tVideoOptionGroup(group)).trunc::<u8>());
        }
        let _resolution_index = crm.get_option_group_auto_setting(tVideoOptionGroup(11));
        match crm.get_option_group_auto_setting(tVideoOptionGroup(12)) {
            0 => vp.set_i32(V::DEPTH, 16),
            1 => vp.set_i32(V::DEPTH, 32),
            _ => {}
        }
        true
    }

    /// Writes the video record back to the config rule manager: bytes 1..10, 12 and 28 go to option groups in [`av_iface::VideoPreferences::GROUPS`] order. Then a standard message of type 0xc9f775bb is posted to message server 2.
    /// Each byte is read before its call, so no borrow of the block is held while the config rule manager runs.
    pub fn apply_video_preferences(&self, vp: &av_iface::VideoPreferences) {
        use av_iface::{VideoPreferences as V, tVideoOptionGroup, tVideoSetting};
        let crm = self.config_rule_manager.borrow().clone().expect("cSC4App+0x768 (the original does not test it)");
        for (group, at) in V::GROUPS {
            let setting = u32::from(vp.u8_at(at));
            crm.apply_option_group_setting(tVideoOptionGroup(group), tVideoSetting(setting));
        }
        if let Some(ms2) = av_iface::prelude::ctx().try_ms2_service() {
            ms2.post(&msg::EffectsParsed::default(), false);
        }
    }

    /// Corrects the startup resolution values in the block when needed.
    pub fn fix_startup_resolution_values_if_needed(&self) {
        let (mut w, mut h) = {
            let p = self.preferences.borrow();
            (p.u32_at(off::VIDEO_WIDTH), p.u32_at(off::VIDEO_HEIGHT))
        };
        let args = framework_command_line();
        self.fix_startup_resolution(&mut w, &mut h, &CmdLine { args: &args });
        let mut p = self.preferences.borrow_mut();
        p.set_u32(off::VIDEO_WIDTH, w);
        p.set_u32(off::VIDEO_HEIGHT, h);
    }

    /// FixStartupResolutionValuesIfNeeded(unsigned&, unsigned&): when not OK,
    /// the mode for the pixel count (thresholds 480000, 786432, 995328,
    /// 1310720, 1920000, 2592000, 3145728; above them 1024x768). The product
    /// wraps at 32 bits as the original's `imul`.
    pub(crate) fn fix_startup_resolution(&self, w: &mut u32, h: &mut u32, cl: &CmdLine) {
        if is_startup_resolution_ok_with(*w, *h, cl) {
            return;
        }
        let px = w.wrapping_mul(*h);
        let (nw, nh) = match px {
            _ if px < 480000 => (800, 600),
            _ if px < 786432 => (1024, 768),
            _ if px < 995328 => (1152, 864),
            _ if px < 1310720 => (1280, 1024),
            _ if px < 1920000 => (1600, 1200),
            _ if px < 2592000 => (1800, 1440),
            _ if px < 3145728 => (2048, 1536),
            _ => (1024, 768),
        };
        *w = nw;
        *h = nh;
    }

    /// Checks whether the given width and height are acceptable as the startup resolution, given the framework's command line.
    pub fn is_startup_resolution_ok(&self, width: u32, height: u32) -> bool {
        let args = framework_command_line();
        is_startup_resolution_ok_with(width, height, &CmdLine { args: &args })
    }
}

/// `IsStartupResolutionOK`: "-CustomResolution:on|enabled" accepts anything;
/// otherwise h >= 600, w >= 800 and one of 800x600 (any w >= 800 with h ==
/// 600), or w >= {1024, 1152, 1280, 1680, 1600, 1800, 2048} with h exactly
/// {768, 864, 1024, 1050, 1200, 1440, 1536}.
pub(crate) fn is_startup_resolution_ok_with(w: u32, h: u32, cl: &CmdLine) -> bool {
    let mut v = Vec::new();
    if cl.is_switch_present("CustomResolution", &mut v, true) {
        v.make_ascii_lowercase();
        if v == b"on" || v == b"enabled" {
            return true;
        }
    }
    if h < 600 || w < 800 {
        return false;
    }
    if h == 600 {
        return true;
    }
    [(1024, 768), (1152, 864), (1280, 1024), (1680, 1050), (1600, 1200), (1800, 1440), (2048, 1536)]
        .iter()
        .any(|&(mw, mh)| w >= mw && h == mh)
}

#[cfg(test)]
mod tests;

/// LanguageManagerInterface as the language part of `DoPreferencesChanged` reads it.
pub(crate) trait StartupLanguages {
    fn id_from_english_name(&self, name: &str) -> Option<u32>;
    fn id_from_local_name(&self, name: &str) -> Option<u32>;
    fn can_switch(&self, id: u32) -> bool;
    fn system_language(&self) -> u32;
}

impl StartupLanguages for framework::language::LanguageManager {
    fn id_from_english_name(&self, name: &str) -> Option<u32> {
        self.get_language_id_from_english_name(name)
    }
    fn id_from_local_name(&self, name: &str) -> Option<u32> {
        self.get_language_id_from_local_name(name)
    }
    fn can_switch(&self, id: u32) -> bool {
        self.can_switch_to_language(id)
    }
    fn system_language(&self) -> u32 {
        self.get_current_system_language()
    }
}

/// Chooses the startup language. A non-empty preferred language name, matched by English or local name and switchable, wins. Otherwise the installed-language lookup's ID is used if the lookup succeeds and that ID is switchable; else the system language if switchable; else the first switchable ID from 1 to 45; else none, and no language is set.
pub(crate) fn choose_startup_language(
    name: &str,
    lm: &dyn StartupLanguages,
    installed: fn(&mut u32, &mut u32) -> bool,
) -> Option<u32> {
    if !name.is_empty()
        && let Some(id) = lm.id_from_english_name(name).or_else(|| lm.id_from_local_name(name))
        && lm.can_switch(id)
    {
        return Some(id);
    }
    // l264.fb0 starts at 1; the installed IDs overwrite it (l264.f80 the country, unused).
    let (mut id, mut country) = (1u32, 0u32);
    let mut ok = installed(&mut id, &mut country) && lm.can_switch(id);
    if !ok {
        id = lm.system_language();
        ok = lm.can_switch(id);
    }
    if ok {
        return Some(id);
    }
    (1..45).find(|&i| lm.can_switch(i))
}
