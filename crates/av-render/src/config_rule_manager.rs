/// An option group is 32 bytes: a u32 at offset 0 and a vector of property sets at offset 8, each element 0x48 bytes.
/// Element counts are recovered by dividing the byte length by 9 words, done as a multiply by the modular inverse of 9.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OptionGroup {
    pub auto_setting: u32,
    /// One property set per option.
    pub sets: Vec<PropertySet>,
}

impl OptionGroup {
    /// Creates an empty option group: the u32 is zero and the vector is empty.
    pub fn new() -> Self {
        OptionGroup { auto_setting: 0, sets: Vec::new() }
    }
}

/// Unprocessed switch characters: `-`.
pub const K_UNPROCESSED_SWITCH_CHARS: &str = "-";
/// Switch characters: `-+`.
pub const K_SWITCH_CHARS: &str = "-+";
/// Comment marker: `#`.
pub const K_COMMENT: &str = "#";
/// Whitespace characters: space, tab, newline and carriage return.
pub const K_WHITE_SPACE: &str = " \t\n\r";
/// Quote characters: `'` and `"`.
pub const K_QUOTES: &str = "'\"";
/// Opening bracket characters: `[`, `(` and `{`.
pub const K_OPEN_BRACKETS: &str = "[({";
/// Closing bracket characters: `]`, `)` and `}`.
pub const K_CLOSE_BRACKETS: &str = "])}";
/// Variable start character: `$`.
pub const K_VARIABLE_START: &str = "$";

/// Static setup for this module is empty: the string constants are `const`, so nothing is built at run time.
/// Header constants (percentages, colours) are defined where their types live; this module keeps its own copies of the string constants above.
pub fn global_init() {}

/// A property set is 0x48 bytes: a list of (int, bool) pairs at offset 0, a list of (int, int) pairs at 0x18, and a list of (int, float) pairs at 0x30.
/// Default creates three empty lists; Clone copies the three lists; dropping frees them.
/// Only the data is held here, as the config rule stores it; its methods are implemented elsewhere.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PropertySet {
    pub bools: Vec<(i32, bool)>,
    pub ints: Vec<(i32, i32)>,
    pub floats: Vec<(i32, f32)>,
}

/// The string and number index enums are u32; scalar fields keep their offsets as names until a reader is ported.
/// Dropping the rule frees the property set, the vectors and the long string in reverse field order, as Rust's field drop does.
pub struct ConfigRule {
    /// A string for the rule's label.
    pub name: String,
    pub depth: u32,
    pub continue_flag: u8,
    pub match_any: u8,
    pub flag_values: u64,
    pub flag_mask: u64,
    /// A list of pairs: a config string key and a string.
    pub string_matches: Vec<(u32, framework::string::EngineString)>,
    /// A list of pairs: a config string key and a string.
    pub string_mismatches: Vec<(u32, framework::string::EngineString)>,
    /// A list of pairs: a config number key and an integer.
    pub min_numbers: Vec<(u32, i32)>,
    /// A list of pairs: a config number key and an integer.
    pub max_numbers: Vec<(u32, i32)>,
    pub property_set: PropertySet,
    /// A list of pairs of two integers.
    pub option_group_settings: Vec<(i32, i32)>,
}

/// Default rule name is `"unknown"`.
pub const CONFIG_RULE_DEFAULT_NAME: &str = "unknown";

impl ConfigRule {
    /// Default rule: name `"unknown"`, scalar fields zero, and every vector empty.
    pub fn new() -> Self {
        ConfigRule {
            name: CONFIG_RULE_DEFAULT_NAME.to_string(),
            depth: 0,
            continue_flag: 0,
            match_any: 0,
            flag_values: 0,
            flag_mask: 0,
            string_matches: Vec::new(),
            string_mismatches: Vec::new(),
            min_numbers: Vec::new(),
            max_numbers: Vec::new(),
            property_set: PropertySet::default(),
            option_group_settings: Vec::new(),
        }
    }
}

impl Default for ConfigRule {
    fn default() -> Self {
        Self::new()
    }
}

fn copy_strings(v: &[(u32, framework::string::EngineString)]) -> Vec<(u32, framework::string::EngineString)> {
    v.iter().map(|(k, s)| (*k, framework::string::EngineString::from_str(s.as_str()))).collect()
}

impl Clone for ConfigRule {
    /// Clone copies the name, the small scalar fields, then the vectors and property set in field order.
    fn clone(&self) -> Self {
        ConfigRule {
            name: self.name.clone(),
            depth: self.depth,
            continue_flag: self.continue_flag,
            match_any: self.match_any,
            flag_values: self.flag_values,
            flag_mask: self.flag_mask,
            string_matches: copy_strings(&self.string_matches),
            string_mismatches: copy_strings(&self.string_mismatches),
            min_numbers: self.min_numbers.clone(),
            max_numbers: self.max_numbers.clone(),
            property_set: self.property_set.clone(),
            option_group_settings: self.option_group_settings.clone(),
        }
    }
}

// Not ported here: LogOptions, SetOptionsFromConfiguration, LogConfigurationToFile, ApplyOptionGroupSetting, GetOptionGroupAutoSetting and property-set Apply.
// System queries in GatherInformation (user, version, CPU, memory, graphics driver and antialiasing) go through [`ConfigSystemInfo`], set with [`set_config_system_info`], since there is no version object here and the graphics system is wgpu. The flag and number logic around them is unchanged.
// ParseConfigFile builds `FileParser::new()` directly rather than looking up the parser through a component factory; it is the same class.
// The "log open" flag on the text file is [`TextFile::is_open`].

use av_iface::prelude::ctx;
use av_iface::*;
use framework::cast::*;
use framework::stream::{CreateDisposition, FileAccess, TextFile};
use framework::string::EngineString;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A callback that applies one property set, with the render properties it targets.
type ApplyRule<'a> = dyn FnMut(&PropertySet, Option<&Rc<dyn RenderPropertiesInterface>>) + 'a;

/// The manager's flags are a 7-bit bitset, named by the parse-config flag list.
/// The video preferences offset 0xf0c is where the "pick video settings automatically" flag sits in the preferences block (its first byte); it matches the app-side `VIDEO_AUTO` offset.
const PREFS_VIDEO_AUTO: usize = 0xf0c;

pub const K_PARSE_CONFIG_FLAGS: [&str; 7] =
    ["hardwareDriver", "DXT", "fullscreen", "MMX", "FPU", "backingStore", "forcedFSAA"];
/// Names for the 16 string slots of the manager.
pub const K_PARSE_CONFIG_STRINGS: [&str; 16] = [
    "userName",
    "appName",
    "version",
    "osVersion",
    "computerName",
    "CPU",
    "sglDriverName",
    "sglDriverVersion",
    "driverName",
    "driverVersion",
    "cardName",
    "cardVersion",
    "cardIdentity",
    "soundDriverName",
    "soundCardName",
    "buildType",
];
/// Names for the 11 number slots of the manager.
pub const K_PARSE_CONFIG_NUMBERS: [&str; 11] = [
    "cpuSpeed",
    "memory",
    "freeMemory",
    "screenWidth",
    "screenHeight",
    "screenBPP",
    "videoMemory",
    "textureMemory",
    "textureStages",
    "bogoFPS",
    "bogoMPPS",
];

/// The record the graphics driver fills in for `GatherInformation`: a string in `name` and
/// the bytes/word the flags and numbers read.
#[derive(Default)]
pub struct DriverInfo {
    /// A string.
    pub name: EngineString,
    /// Low byte: the flag for full screen mode (flag 2).
    pub fullscreen: u8,
    /// The texture stage count (number 8), converted from the u32.
    pub texture_stages: u32,
    /// The "DXT" flag (flag 1).
    pub dxt: u8,
    /// Flag 0; set to false when render property 0 is false.
    pub hardware_driver: u8,
}

/// The system queries that gathering makes, in call order.
pub trait ConfigSystemInfo {
    /// User name reported by the system.
    fn user_name(&self) -> String;
    /// Name of the running module.
    fn module_name(&self) -> String;
    /// Version of the running module.
    fn module_version(&self) -> String;
    /// Operating system version.
    fn system_version(&self) -> String;
    /// CPU name.
    fn cpu_name(&self) -> String;
    /// Host name of the machine.
    fn host_name(&self) -> String;
    /// CPU feature flags.
    fn cpu_flags(&self) -> u32;
    /// CPU speed.
    fn cpu_speed(&self) -> u32;
    /// Returns three u32 values: screen width, height, bpp.
    fn screen_mode(&self) -> [u32; 3];
    /// Two values describing the system memory.
    fn system_memory(&self) -> (u32, u32);
    /// Takes 2 for video memory and 0 for texture memory.
    fn graphic_memory(&self, which: u32) -> u32;
    /// Asks the graphics system for its driver, then asks the driver for the
    /// info record.
    fn driver_info(&self) -> DriverInfo;
    /// Whether antialiasing is enabled on the graphics device.
    fn antialiasing_enabled(&self) -> bool;
    /// The driver's description, with lines split by '\n'.
    fn driver_description(&self) -> String;
    /// Whether the renderer has a backing store (the "backingStore" rule flag). Defaults to `true`, like a normal machine.
    fn backing_store(&self) -> bool {
        true
    }
}

thread_local! {
    static SYSTEM_INFO: RefCell<Option<Rc<dyn ConfigSystemInfo>>> = RefCell::new(None);
}

/// Installs the system queries `GatherInformation` reads.
pub fn set_config_system_info(info: Option<Rc<dyn ConfigSystemInfo>>) {
    SYSTEM_INFO.with(|s| *s.borrow_mut() = info);
}

/// Whether a `ConfigSystemInfo` is installed.
pub fn has_config_system_info() -> bool {
    SYSTEM_INFO.with(|s| s.borrow().is_some())
}

fn config_system_info() -> Rc<dyn ConfigSystemInfo> {
    SYSTEM_INFO.with(|s| s.borrow().clone()).expect("set_config_system_info: no ConfigSystemInfo installed")
}

/// The first date is the local date, stored as a Julian day, and the seconds are (jday - reference jday) * 86400 + (hour * 3600 + (sec + min * 60)), wrapping as u32.
/// Seconds are 0 when the Julian day is 0. The first date is formatted as a date string.
fn log_date_and_seconds(clock: &dyn framework::class_registry::GuidClock) -> (String, u32) {
    use framework::date::JulianDate;
    let t = clock.now();
    let lt = clock.local(t);
    let today = JulianDate::new(lt.mon.wrapping_add(1), lt.mday, lt.year.wrapping_add(1900));
    let t = clock.now();
    let lt = clock.local(t);
    let jday = JulianDate::new(lt.mon.wrapping_add(1), lt.mday, lt.year.wrapping_add(1900)).jday();
    // The time reference date is the date (0, 0), Julian day 2415386.
    let ref_jday = JulianDate::from_day_year(0, 0).jday();
    let secs = if jday == 0 {
        0
    } else {
        jday.wrapping_sub(ref_jday)
            .wrapping_mul(86_400)
            .wrapping_add(lt.hour.wrapping_mul(3600).wrapping_add(lt.sec.wrapping_add(lt.min.wrapping_mul(60))))
    };
    let mut s = EngineString::new();
    today.date_string(&mut s, 0);
    (s.to_string(), secs)
}

/// Formats a float the way C's `%g` does.
fn c_format_g(x: f64) -> String {
    let mut buf = [0 as std::ffi::c_char; 64];
    // SAFETY: 64 bytes hold any "%g" of a double; snprintf NUL-terminates inside the buffer.
    unsafe { framework::string::c_locale::snprintf_f64(buf.as_mut_ptr(), buf.len(), c"%g".as_ptr(), x) };
    // SAFETY: NUL-terminated by snprintf above.
    unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) }.to_string_lossy().into_owned()
}

impl PropertySet {
    /// For each pair, the bool, int and float values are passed to the render's setters in list order.
    /// The render pointer is not checked for null.
    pub fn apply(&self, render: Option<&Rc<dyn RenderPropertiesInterface>>) {
        let rp = render.expect("cISC4RenderProperties* (the original does not check)");
        for &(id, v) in &self.bools {
            rp.set_bool_value(id.cast_unsigned(), v);
        }
        for &(id, v) in &self.ints {
            rp.set_int_value(id.cast_unsigned(), v);
        }
        for &(id, v) in &self.floats {
            rp.set_float_value(id.cast_unsigned(), v);
        }
    }
}

/// Option lines in order, each as (preferences byte, option group queried for its auto setting, text printed before the numbers).
const LOG_OPTIONS: [(usize, u32, &str); 12] = [
    (3853, 0, "Visual Effects       current: "),
    (3854, 1, "Cars/Sims            current: "),
    (3855, 2, "Shadows              current: "),
    (3857, 4, "Atmospheric effects  current: "),
    (3858, 5, "Water effects        current: "),
    (3859, 6, "Software/Hardware    current: "),
    (3860, 7, "Cursor               current: "),
    (3864, 10, "VariableSpeedAutomata current: "),
    (3861, 8, "Translucent UI       current: "),
    (3862, 9, "Graphic Detail       current: "),
    (3880, 15, "Building Load Speed  current: "),
    (3856, 3, "Texture Quality      current: "),
];

/// ConfigRuleManager (0x248 bytes). Members in offset order.
pub struct ConfigRuleManager {
    /// A list of config rules.
    pub rules: RefCell<Vec<ConfigRule>>,
    /// A list of option groups.
    pub option_groups: RefCell<Vec<OptionGroup>>,
    /// A set of 7 bits, named by [`K_PARSE_CONFIG_FLAGS`].
    pub flags: Cell<u64>,
    /// A list of 16 strings, named by [`K_PARSE_CONFIG_STRINGS`].
    pub strings: RefCell<Vec<EngineString>>,
    /// A list of 11 decimal numbers, named by [`K_PARSE_CONFIG_NUMBERS`].
    pub numbers: RefCell<Vec<f32>>,
    /// A shared handle to the render properties, if set.
    pub render_properties: RefCell<Option<Rc<dyn RenderPropertiesInterface>>>,
    /// A string: the location of the log file.
    pub log_path: RefCell<EngineString>,
    /// A string: the line being logged.
    pub line: RefCell<EngineString>,
    /// The config log, a text file.
    pub log: RefCell<TextFile>,
}

impl ConfigRuleManager {
    /// Starts with zeroed vectors and bitset, two empty strings, an empty text file, then the string list is sized to 16 and the number list to 11 zeros.
    /// Drop releases the text file, the strings, the shared reference held by the manager, and the vectors, in reverse field order.
    pub fn new() -> Rc<Self> {
        Rc::new(ConfigRuleManager {
            rules: RefCell::new(Vec::new()),
            option_groups: RefCell::new(Vec::new()),
            flags: Cell::new(0),
            strings: RefCell::new((0..16).map(|_| EngineString::new()).collect()),
            numbers: RefCell::new(vec![0.0; 11]),
            render_properties: RefCell::new(None),
            log_path: RefCell::new(EngineString::new()),
            line: RefCell::new(EngineString::new()),
            log: RefCell::new(TextFile::new()),
        })
    }

    /// `if (this[0x108]) { line.Sprintf(...); log.WriteLine(line.c_str(), line.size()); }`, the
    /// pattern every log line of the class repeats.
    fn log_line(&self, text: &str) {
        if !self.log.borrow().is_open() {
            return;
        }
        *self.line.borrow_mut() = EngineString::from_str(text);
        let _ = self.log.borrow_mut().write_line(text);
    }

    fn set_flag(&self, bit: u32, on: bool) {
        let f = self.flags.get();
        self.flags.set(if on { f | (1 << bit) } else { f & !(1 << bit) });
    }

    /// Gathers the system information the config rule uses.
    pub fn gather_information(&self) {
        self.flags.set(0);
        {
            let mut s = self.strings.borrow_mut();
            s[15] = EngineString::new();
            s[15].append("Release");
        }
        let sys = config_system_info();
        {
            let mut s = self.strings.borrow_mut();
            s[0] = EngineString::from_str(&sys.user_name());
            s[1] = EngineString::from_str(&sys.module_name());
            s[2] = EngineString::from_str(&sys.module_version());
            s[3] = EngineString::from_str(&sys.system_version());
            s[5] = EngineString::from_str(&sys.cpu_name());
            s[4] = EngineString::from_str(&sys.host_name());
        }
        let cpu = sys.cpu_flags();
        self.set_flag(3, cpu & 0x80_0000 != 0);
        self.set_flag(4, cpu & 1 != 0);
        // `movl %eax,%eax; cvtsi2ss %rax`: the u32 widened, then to float.
        self.numbers.borrow_mut()[0] = sys.cpu_speed().to_f32_lossy();
        let mode = sys.screen_mode();
        {
            let mut n = self.numbers.borrow_mut();
            n[3] = mode[0].to_f32_lossy();
            n[4] = mode[1].to_f32_lossy();
            n[5] = mode[2].to_f32_lossy();
        }
        let (mem, free) = sys.system_memory();
        {
            let mut n = self.numbers.borrow_mut();
            n[1] = mem.to_f32_lossy();
            n[2] = free.to_f32_lossy();
        }
        let video = sys.graphic_memory(2);
        self.numbers.borrow_mut()[6] = video.to_f32_lossy();
        let texture = sys.graphic_memory(0);
        self.numbers.borrow_mut()[7] = texture.to_f32_lossy();
        let info = sys.driver_info();
        self.numbers.borrow_mut()[8] = info.texture_stages.to_f32_lossy();
        self.set_flag(6, sys.antialiasing_enabled());
        // A driver flag of 0 means no hardware driver, and the render property is set to false.
        let hw = if info.hardware_driver == 0 {
            false
        } else {
            let rp = self.render_properties.borrow().clone().expect("+0x80 (the original does not check)");
            !rp.bool_value(0)
        };
        self.set_flag(0, hw);
        self.set_flag(1, info.dxt != 0);
        self.set_flag(2, info.fullscreen != 0);
        self.set_flag(5, sys.backing_store());
        let mut desc = EngineString::from_str(&sys.driver_description());
        let next = |d: &mut EngineString| ::av_res::res_command_parser::next_token(d, Some("\n"));
        let _ = next(&mut desc);
        for i in 6..=11 {
            let t = next(&mut desc);
            self.strings.borrow_mut()[i] = EngineString::from_str(t.as_str());
        }
        let mut s = self.strings.borrow_mut();
        s[13] = EngineString::from_str("Unknown");
        s[14] = EngineString::from_str("Unknown");
    }

    /// Reads "Graphics Rules.sgr" from the data directory (flags 1) and "Graphics Options.sgr" from the user data directory (flags 0) via a rule parser. On success the rules and option groups are swapped in.
    pub fn parse_config_file(&self) -> bool {
        use crate::rule_parser::RuleParser;
        use ::av_res::res_command_parser::{CommandParserInterface, FileParser};
        let fp = FileParser::new();
        let parser = RuleParser::new();
        {
            let s = self.strings.borrow();
            let id = s[11].as_str().as_bytes();
            if id.len() >= 27 {
                // std::string(s, 8, 4) and (s, 22, 4): the PCI vendor and device ids.
                parser.vendor_id_148.set(av_win::controls::grid::script::ato_uint32_hex_a(&id[8..12]));
                parser.card_id_14c.set(av_win::controls::grid::script::ato_uint32_hex_a(&id[22..26]));
            }
        }
        let mut path = EngineString::new();
        ::av_lib::sl_accessor::data_directory(&mut path);
        path.append("Graphics Rules.sgr");
        fp.init();
        fp.set_parser(Some(&(parser.clone() as Rc<dyn CommandParserInterface>)));
        fp.add_input_file_path(path.as_str(), 1);
        ::av_lib::sl_accessor::user_data_directory(&mut path);
        path.append("Graphics Options.sgr");
        fp.add_input_file_path(path.as_str(), 0);
        let app = ctx().sc4();
        let prefs = app.get_preferences();
        let video_auto = match Some(&prefs) {
            Some(p) => p.u8_at(PREFS_VIDEO_AUTO),
            None => panic!("GetPreferences is not the avenue SC4Preferences"),
        };
        parser.set_variable("prefsFirstTime", if video_auto == 0 { "0" } else { "1" });
        {
            let mut s = self.strings.borrow_mut();
            s[12] = EngineString::from_str(s[10].as_str());
        }
        let ok = fp.parse_files();
        if ok {
            std::mem::swap(&mut *self.rules.borrow_mut(), &mut *parser.rules.borrow_mut());
            std::mem::swap(&mut *self.option_groups.borrow_mut(), &mut *parser.option_groups.borrow_mut());
            if parser.card_found.get() != 0 {
                let text = format!("{}, {}", parser.vendor_name.borrow().as_str(), parser.card_name.borrow().as_str());
                self.strings.borrow_mut()[12] = EngineString::from_str(&text);
            }
        }
        fp.shutdown();
        ok
    }

    /// Installs three fallback rules: "standard software", "standard hardware" and "two stages".
    pub fn set_fallback_rules(&self) {
        self.log_line("Using fallback rules.\n");
        self.rules.borrow_mut().clear();
        let rp = self.render_properties.borrow().clone().expect("+0x80 (the original does not check)");
        let id = |name: &str| rp.bool_property_id_from_name(name);
        let mut soft = ConfigRule::new();
        soft.name = "standard software".to_string();
        soft.flag_values &= !1; // andb $-2, +0x20
        soft.flag_mask |= 1; // orb $1, +0x28
        for name in ["RenderCloudsAndFog", "RenderShadows", "RenderDecals", "UseSecondStage"] {
            let v = id(name);
            soft.property_set.bools.push((v, false));
        }
        self.rules.borrow_mut().push(soft.clone());
        let mut hard = ConfigRule::new();
        hard.name = "standard hardware".to_string();
        for (name, on) in
            [("RenderCloudsAndFog", true), ("RenderShadows", true), ("RenderDecals", true), ("UseSecondStage", false)]
        {
            let v = id(name);
            hard.property_set.bools.push((v, on));
        }
        self.rules.borrow_mut().push(hard.clone());
        let mut two = ConfigRule::new();
        two.name = "two stages".to_string();
        two.depth = 1;
        two.min_numbers.push((8, 2)); // movabsq $0x200000008: textureStages >= 2
        let v = id("UseSecondStage");
        two.property_set.bools.push((v, true));
        self.rules.borrow_mut().push(two.clone());
    }

    pub fn log_config_info(&self) {
        self.log_config_info_with(&framework::class_registry::SystemClock);
    }

    /// Logs the configuration info, stamping the date from the given clock (current time, converted to local time).
    pub fn log_config_info_with(&self, clock: &dyn framework::class_registry::GuidClock) {
        if !self.log.borrow().is_open() {
            return;
        }
        let (date, secs) = log_date_and_seconds(clock);
        self.log_line(&format!("Log generated on {}, {:02}:{:02}", date, secs % 86400 / 3600, secs % 3600 / 60));
        self.log_config_tables();
    }

    /// Logs everything after the date line: the flags as "name = true/false", the 16 strings and the 11 numbers as "name = %g", each block followed by a blank line, then the title and its underline, and a final blank line. Before each line, the log output state is re-checked.
    fn log_config_tables(&self) {
        for t in ["", "Flags", "-----"] {
            self.log_line(t);
        }
        for (i, name) in K_PARSE_CONFIG_FLAGS.iter().enumerate() {
            let on = self.flags.get() >> i & 1 != 0;
            self.log_line(&format!("{} = {}", name, if on { "true" } else { "false" }));
        }
        for t in ["", "Strings", "-------"] {
            self.log_line(t);
        }
        for (i, name) in K_PARSE_CONFIG_STRINGS.iter().enumerate() {
            let v = self.strings.borrow()[i].as_str().to_string();
            self.log_line(&format!("{name} = {v}"));
        }
        for t in ["", "Numbers", "-------"] {
            self.log_line(t);
        }
        for (i, name) in K_PARSE_CONFIG_NUMBERS.iter().enumerate() {
            // Numbers are formatted with libc-style `%g` after widening the float to double. No comma-to-dot replacement is applied.
            let x = f64::from(self.numbers.borrow()[i]);
            self.log_line(&format!("{} = {}", name, c_format_g(x)));
        }
        self.log_line("");
    }

    /// Returns true as soon as one of the rule's conditions holds.
    pub fn rule_applies_match_any(&self, r: &ConfigRule) -> bool {
        if (r.flag_values ^ (r.flag_mask & !self.flags.get())) & 0x7f != 0 {
            return true;
        }
        let n = self.numbers.borrow();
        if r.min_numbers.iter().any(|&(k, v)| n[k as usize] >= v.to_f32_lossy()) {
            return true;
        }
        if r.max_numbers.iter().any(|&(k, v)| v.to_f32_lossy() >= n[k as usize]) {
            return true;
        }
        let s = self.strings.borrow();
        let wm = |k: u32, p: &EngineString| {
            av_win::controls::file_browser::fs::wildcard_match(s[k as usize].as_str(), p.as_str(), false)
        };
        if r.string_matches.iter().any(|(k, p)| wm(*k, p)) {
            return true;
        }
        r.string_mismatches.iter().any(|(k, p)| !wm(*k, p))
    }

    /// Returns false as soon as one of the rule's conditions fails.
    pub fn rule_applies_match_all(&self, r: &ConfigRule) -> bool {
        if (r.flag_values ^ (self.flags.get() & r.flag_mask)) & 0x7f != 0 {
            return false;
        }
        let n = self.numbers.borrow();
        if r.min_numbers.iter().any(|&(k, v)| v.to_f32_lossy() > n[k as usize]) {
            return false;
        }
        if r.max_numbers.iter().any(|&(k, v)| n[k as usize] > v.to_f32_lossy()) {
            return false;
        }
        let s = self.strings.borrow();
        let wm = |k: u32, p: &EngineString| {
            av_win::controls::file_browser::fs::wildcard_match(s[k as usize].as_str(), p.as_str(), false)
        };
        if r.string_matches.iter().any(|(k, p)| !wm(*k, p)) {
            return false;
        }
        !r.string_mismatches.iter().any(|(k, p)| wm(*k, p))
    }

    /// The rule's match-any flag selects "match any" rather than "match all".
    pub fn rule_applies(&self, r: &ConfigRule) -> bool {
        if r.match_any == 0 { self.rule_applies_match_all(r) } else { self.rule_applies_match_any(r) }
    }

    pub fn apply_rules(&self) {
        self.apply_rules_with(&mut |set, rp| set.apply(rp));
    }

    /// Same as [`apply_rules`](Self::apply_rules), but each property set is applied through the supplied callback (used for testing).
    /// The rules form a tree ordered by depth (compared as unsigned). A rule that applies and is not marked "continue" records its depth, and rules deeper than a recorded one are skipped. A rule that fails skips to the next rule at its depth or shallower, or ends the walk.
    pub fn apply_rules_with(&self, apply: &mut ApplyRule<'_>) {
        let mut stack: Vec<u32> = Vec::new();
        self.log_line("Rules");
        self.log_line("-----");
        let rules = self.rules.borrow();
        let end = rules.len();
        let mut it = 0usize;
        while it != end {
            if let Some(&back) = stack.last().filter(|&&b| rules[it].depth <= b) {
                if rules[it].depth >= back {
                    // Skips forward to the first rule after `it` whose depth is shallower than `back`.
                    let mut j = it + 1;
                    loop {
                        if j == end {
                            it = end;
                            break;
                        }
                        let deeper = rules[j].depth >= back;
                        j += 1;
                        if !deeper {
                            it = j - 1;
                            break;
                        }
                    }
                }
                stack.pop();
                continue;
            }
            if !self.rule_applies(&rules[it]) {
                let depth = rules[it].depth;
                match (it + 1..end).find(|&j| rules[j].depth <= depth) {
                    Some(j) => {
                        it = j;
                        continue;
                    }
                    None => break,
                }
            }
            let rp = self.render_properties.borrow().clone();
            apply(&rules[it].property_set, rp.as_ref());
            for &(group, option) in &rules[it].option_group_settings {
                let mut groups = self.option_groups.borrow_mut();
                // `movslq` then an unsigned compare with the size: a negative index resizes.
                if i64::from(group).cast_unsigned() >= groups.len() as u64 {
                    groups.resize_with((i64::from(group) + 1).wrap::<usize>(), OptionGroup::new);
                }
                groups[group.wrap::<usize>()].auto_setting = option.cast_unsigned();
            }
            let rp = rp.expect("+0x80 (the original does not check)");
            if rp.bool_value(0) {
                self.flags.set(self.flags.get() & !1);
            }
            if rules[it].continue_flag == 0 {
                stack.push(rules[it].depth);
            }
            it += 1;
        }
        drop(rules);
        self.log_line("");
    }

    /// The preferences come from the global game object's preferences accessor. A record that is not an [`Preferences`](crate::app::prefs::Preferences) is treated as null.
    pub fn log_options(&self) {
        if !self.log.borrow().is_open() {
            return;
        }
        let app = ctx().sc4();
        let prefs = app.get_preferences();
        let bytes = prefs.bytes_mut();
        self.log_options_with_prefs(Some(&bytes[..]));
    }

    /// [`log_options`](Self::log_options) with the preferences bytes given (`None` = null).
    /// The original returns a leftover int its caller ignores.
    pub fn log_options_with_prefs(&self, prefs: Option<&[u8]>) {
        let open = || self.log.borrow().is_open();
        if !open() {
            return;
        }
        self.log_line("Options");
        self.log_line("-------");
        if let Some(p) = prefs {
            for &(off, group, text) in &LOG_OPTIONS {
                if !open() {
                    break;
                }
                let current = i32::from(p[off]);
                // Looks up the recommended value via `get_option_group_auto_setting`.
                let recommended = self.get_option_group_auto_setting(tVideoOptionGroup(group));
                self.log_line(&format!("{text}{current:3} recommended: {recommended:3}"));
            }
        }
        self.log_line("");
        self.log_line("Properties");
        self.log_line("-------");
        let rp = self.render_properties.borrow().clone().expect("+0x80 (the original does not check)");
        // Each loop is a do-while on the count re-read after every item (signed int compares).
        let n = rp.num_bool_properties().trunc::<i32>();
        if n > 0 {
            let mut i = 0i32;
            loop {
                if open() {
                    let name = rp.name_from_bool_property_id(i.cast_unsigned());
                    let v = rp.bool_value(i.cast_unsigned());
                    self.log_line(&format!("{} = {}", name, if v { "true" } else { "false" }));
                }
                i += 1;
                if i >= rp.num_bool_properties().trunc::<i32>() {
                    break;
                }
            }
        }
        self.log_line("");
        let n = rp.num_int_properties();
        if n > 0 {
            let mut i = 0i32;
            loop {
                if open() {
                    let name = rp.name_from_int_property_id(i.cast_unsigned());
                    let v = rp.int_value(i.cast_unsigned());
                    self.log_line(&format!("{name} = {v}"));
                }
                i += 1;
                if i >= rp.num_int_properties() {
                    break;
                }
            }
        }
        self.log_line("");
        let n = rp.num_float_properties();
        if n > 0 {
            let mut i = 0i32;
            loop {
                if open() {
                    let name = rp.name_from_float_property_id(i.cast_unsigned());
                    let v = rp.float_value(i.cast_unsigned());
                    let mut g = EngineString::new();
                    // "%s = %g" with the float widened to double.
                    ::av_res::res_command_parser::d_to_str_english(f64::from(v), &mut g);
                    self.log_line(&format!("{} = {}", name, g.as_str()));
                }
                i += 1;
                if i >= rp.num_float_properties() {
                    break;
                }
            }
        }
        self.log_line("");
    }

    /// Takes the command line, with the program name first. The framework's command line is copied into an argument parser, then the "writeLog" switch is looked up. The log is written unless that switch is present with the value "off" (the value is lowercased first). A comparison with "on" is also made, but its result is unused.
    pub fn set_options_from_configuration_args(&self, args: &[String]) {
        let mut v: Vec<u8> = Vec::new();
        let mut write_log = true;
        if crate::app_statics::cmd_line_is_switch_present(args, "writeLog", &mut v, true) {
            v.make_ascii_lowercase();
            if v == b"off" {
                write_log = false;
            }
        }
        if write_log {
            {
                let mut path = self.log_path.borrow_mut();
                ::av_lib::sl_accessor::user_data_directory(&mut path);
                // The computer name: element 4 of `strings`.
                let name = self.strings.borrow()[4].as_str().to_string();
                path.append(&name);
                path.append("-config-log.txt");
            }
            self.open_log(self.log_path.borrow().as_str());
            self.log_config_info();
        }
        self.apply_rules();
        if write_log {
            self.log_options();
            if self.log.borrow().is_open() {
                let _ = self.log.borrow_mut().close();
            }
        }
    }

    /// Sets the path on the log file and opens it as a text file. The open result is not checked.
    fn open_log(&self, path: &str) {
        let mut log = self.log.borrow_mut();
        log.inner_mut().set_path(path);
        let _ = log.open(FileAccess::Write, CreateDisposition::CreateAlways);
    }
}

impl Object for ConfigRuleManager {
    // Interface query: the manager's own interface ID returns this object. All other IDs are delegated to the base unknown implementation, which handles interface ID 1.
    framework::interfaces! { ConfigRuleManager {
        dyn ConfigRuleManagerInterface,
        dyn Object,
    } }
    // Reference counting is left to `Rc`. Releasing the last reference takes no extra action.
}

impl ConfigRuleManagerInterface for ConfigRuleManager {
    /// If parsing the config file fails, the fallback rules are installed and `false` is returned explicitly, rather than whatever the fallback call leaves behind.
    fn init(&self, render_properties: Option<&Rc<dyn RenderPropertiesInterface>>) -> bool {
        *self.render_properties.borrow_mut() = render_properties.cloned();
        self.gather_information();
        if self.parse_config_file() {
            return true;
        }
        self.set_fallback_rules();
        false
    }
    /// See [`set_options_from_configuration_args`](ConfigRuleManager::set_options_from_configuration_args).
    fn set_options_from_configuration(&self) {
        let args = ctx().try_fw().map_or_default(|f| f.command_line());
        self.set_options_from_configuration_args(&args);
    }
    /// Gathers information, then opens the log at the given path. Returns false if the log did not open. Otherwise it logs the configuration info, closes the log and returns true.
    fn log_configuration_to_file(&self, log_path: &str) -> bool {
        self.gather_information();
        self.open_log(log_path);
        if !self.log.borrow().is_open() {
            return false;
        }
        self.log_config_info();
        let _ = self.log.borrow_mut().close();
        true
    }
    /// Both indices are unsigned and bounds-checked. Then the chosen option's property set is applied.
    fn apply_option_group_setting(&self, video_option_group: tVideoOptionGroup, video_setting: tVideoSetting) {
        let groups = self.option_groups.borrow();
        let Some(g) = groups.get(video_option_group.0 as usize) else { return };
        let Some(set) = g.sets.get(video_setting.0 as usize) else { return };
        let rp = self.render_properties.borrow().clone();
        set.apply(rp.as_ref());
    }
    /// Returns the group's auto setting, or 0 if the group index is out of range.
    fn get_option_group_auto_setting(&self, video_option_group: tVideoOptionGroup) -> i32 {
        self.option_groups.borrow().get(video_option_group.0 as usize).map_or(0, |g| g.auto_setting.cast_signed())
    }
}

#[cfg(test)]
mod tests_city_detail_auto;

#[cfg(test)]
mod tests_backing_store {
    use super::*;

    /// A synthetic system whose backing store answer is chosen by the test.
    struct BackingSystem(bool);
    impl ConfigSystemInfo for BackingSystem {
        fn user_name(&self) -> String {
            String::new()
        }
        fn module_name(&self) -> String {
            String::new()
        }
        fn module_version(&self) -> String {
            String::new()
        }
        fn system_version(&self) -> String {
            String::new()
        }
        fn cpu_name(&self) -> String {
            String::new()
        }
        fn host_name(&self) -> String {
            String::new()
        }
        fn cpu_flags(&self) -> u32 {
            0
        }
        fn cpu_speed(&self) -> u32 {
            2400
        }
        fn screen_mode(&self) -> [u32; 3] {
            [1024, 768, 32]
        }
        fn system_memory(&self) -> (u32, u32) {
            (4096, 2048)
        }
        fn graphic_memory(&self, _which: u32) -> u32 {
            512
        }
        fn driver_info(&self) -> DriverInfo {
            DriverInfo {
                name: EngineString::from_str("test"),
                fullscreen: 0,
                texture_stages: 2,
                dxt: 1,
                hardware_driver: 1,
            }
        }
        fn antialiasing_enabled(&self) -> bool {
            false
        }
        fn driver_description(&self) -> String {
            String::new()
        }
        fn backing_store(&self) -> bool {
            self.0
        }
    }

    /// A synthetic "no backing store" rule (match all, flag 5 clear) applies only when the system reports no backing store.
    #[test]
    fn no_backing_store_rule_follows_the_system_answer() {
        let probe = |backing: bool| {
            let rp: Rc<dyn RenderPropertiesInterface> = crate::render_properties::RenderProperties::new();
            set_config_system_info(Some(Rc::new(BackingSystem(backing))));
            let m = ConfigRuleManager::new();
            *m.render_properties.borrow_mut() = Some(rp);
            m.gather_information();
            set_config_system_info(None);
            let rule = ConfigRule { flag_mask: 1 << 5, flag_values: 0, match_any: 0, ..ConfigRule::default() };
            (m.flags.get() & (1 << 5) != 0, m.rule_applies(&rule))
        };
        assert_eq!(probe(false), (false, true), "no backing store: the software-mode rule applies");
        assert_eq!(probe(true), (true, false), "backing store: hardware mode is preserved");
    }
}
