//! Helpers that read Lua tables through `cISCLua`.
//! Every function keeps a fixed call order on the interface, so a fake `cISCLua` sees the same sequence of calls.
//! Intentional differences, all forced by the Rust types of `ISCLua`:
//! - `ToString` returns `Option<String>`; a NULL string reads as "" instead of crashing.
//! - `DoBuffer` takes `&str`: the resource bytes go through `from_utf8_lossy` (Lua scripts are ASCII).
//! - Script resources come from the resource manager (`ctx().try_rm`) as `persist::binary_resource`; `GetData` hands out a copy.
//! - The two `lua_CFunction`s take the `cISCLua` obtained by querying the `lua_State`'s extra slot for the interface; the trampoline belongs to the script crate, which owns that slot.

use av_iface::prelude::ctx;
use std::collections::BTreeMap;
use std::rc::Rc;

use av_iface::{LuaInterface, PersistResourceKey};
use framework::cmdline::CmdLine;
use framework::libcxx::UnorderedMap;
use framework::path::Path;
use framework::xglobal::atou32_hex;
use persist::binary_resource::PersistBinaryResourceInterface;

/// Resource type of Lua scripts.
pub const K_LUA_SCRIPT_TYPE: u32 = 0xCA63_E2A3;
/// IID requested from the resource manager when fetching script resources.
pub const K_IID_SCRIPT_RESOURCE: u32 = 0xCA63_D8E9;
/// Interface ID of `cISCLua`, requested from the owner of the `lua_State`.
pub const K_IID_ISCLUA: u32 = 0xEA10_C4A2;
/// Lua 5.0 `LUA_TSTRING` type tag, compared against `Type(-1)`.
const LUA_TSTRING: i32 = 4;

/// Calls the resource manager's `get_resource` with the script resource key and the persist binary
/// resource type id, returning the resource's persist binary resource face.
/// Panics if the resource manager is null; the original does not check for this.
fn get_script_resource(key: &PersistResourceKey) -> Option<Rc<dyn PersistBinaryResourceInterface>> {
    // K_IID_SCRIPT_RESOURCE is PersistBinaryResourceInterface's IID.
    av_iface::sl::get_resource::<dyn PersistBinaryResourceInterface>(key)
}

use framework::x86::cvttsd2si64;

use framework::cast::*;
use framework::x86::cvttsd2si as cvttsd2si32;

/// Float-to-int rounding: `bits((float)d + 12582912.0f) - 0x4B400000`.
/// Rounds to nearest, ties to even; valid for |x| < 2^22.
fn round_magic(d: f64) -> i32 {
    ((d.to_f32_lossy() + 12582912.0f32).to_bits().cast_signed()).wrapping_sub(1262485504)
}

/// Derives the resource instance ID from a string: the CRC-24 of the string, with the top byte forced to 0xFF.
pub fn get_resource_id_from_string(s: &str) -> u32 {
    framework::crc24(s.as_bytes(), false) | 0xFF00_0000
}

/// `SCLuaHelp` (namespace of static helpers).
pub struct LuaHelp;

impl LuaHelp {
    pub fn read_table_field_string(lua: &dyn LuaInterface, name: &str, out: &mut String, idx: i32) -> bool {
        lua.push_string(name);
        lua.get_table(idx);
        let ok = if lua.is_nil(-1) {
            out.clear();
            false
        } else {
            *out = lua.to_string(-1).unwrap_or_default();
            true
        };
        lua.pop(1);
        ok
    }

    pub fn read_table_field_f32(lua: &dyn LuaInterface, name: &str, out: &mut f32, idx: i32) -> bool {
        lua.push_string(name);
        lua.get_table(idx);
        let ok = if lua.is_nil(-1) {
            *out = 0.0;
            false
        } else {
            *out = lua.to_number(-1).to_f32_lossy();
            true
        };
        lua.pop(1);
        ok
    }

    pub fn read_table_field_u32(lua: &dyn LuaInterface, name: &str, out: &mut u32, idx: i32) -> bool {
        lua.push_string(name);
        lua.get_table(idx);
        let ok = if lua.is_nil(-1) {
            *out = 0;
            false
        } else {
            *out = lua.to_uint32(-1);
            true
        };
        lua.pop(1);
        ok
    }

    pub fn read_table_field_i32(lua: &dyn LuaInterface, name: &str, out: &mut i32, idx: i32) -> bool {
        lua.push_string(name);
        lua.get_table(idx);
        let ok = if lua.is_nil(-1) {
            *out = 0;
            false
        } else {
            *out = lua.to_sint32(-1);
            true
        };
        lua.pop(1);
        ok
    }

    /// Unlike the others, it tests `IsBoolean(-1)` rather than `IsNil`.
    pub fn read_table_field_bool(lua: &dyn LuaInterface, name: &str, out: &mut bool, idx: i32) -> bool {
        lua.push_string(name);
        lua.get_table(idx);
        let ok = if lua.is_boolean(-1) {
            *out = lua.to_boolean(-1);
            true
        } else {
            *out = false;
            false
        };
        lua.pop(1);
        ok
    }

    /// Table: `resize(n)` keeps the old elements, and a nil entry leaves its slot as it was.
    /// Not a table: `clear()` then `push_back(ToString(idx))`.
    pub fn read_table_as_array_string(lua: &dyn LuaInterface, v: &mut Vec<String>, idx: i32) -> bool {
        if lua.is_table(idx) {
            let n = lua.get_n(idx);
            if n <= 0 {
                return false;
            }
            v.resize(n.wrap::<usize>(), String::new());
            for i in 0..n {
                lua.raw_get_i(idx, i + 1);
                if !lua.is_nil(-1) {
                    v[i.wrap::<usize>()] = lua.to_string(-1).unwrap_or_default();
                }
                lua.pop(1);
            }
            return true;
        }
        v.clear();
        v.push(lua.to_string(idx).unwrap_or_default());
        true
    }

    pub fn read_table_as_array_f32(lua: &dyn LuaInterface, v: &mut Vec<f32>, idx: i32) -> bool {
        if !lua.is_table(idx) {
            v.clear();
            v.push(lua.to_number(idx).to_f32_lossy());
            return true;
        }
        let n = lua.get_n(idx);
        if n <= 0 {
            return false;
        }
        v.resize(n.wrap::<usize>(), 0.0);
        for i in 1..=n {
            lua.raw_get_i(idx, i);
            if !lua.is_nil(-1) {
                v[(i - 1).wrap::<usize>()] = lua.to_number(-1).to_f32_lossy();
            }
            lua.pop(1);
        }
        true
    }

    /// `(unsigned)(long)ToNumber`: 64-bit truncation, low 32 bits.
    pub fn read_table_as_array_u32(lua: &dyn LuaInterface, v: &mut Vec<u32>, idx: i32) -> bool {
        if !lua.is_table(idx) {
            v.clear();
            v.push(cvttsd2si64(lua.to_number(idx)).trunc::<u32>());
            return true;
        }
        let n = lua.get_n(idx);
        if n <= 0 {
            return false;
        }
        v.resize(n.wrap::<usize>(), 0);
        for i in 1..=n {
            lua.raw_get_i(idx, i);
            if !lua.is_nil(-1) {
                v[(i - 1).wrap::<usize>()] = cvttsd2si64(lua.to_number(-1)).trunc::<u32>();
            }
            lua.pop(1);
        }
        true
    }

    /// Not a table: `(int)ToNumber` truncates; table entries go through the `+12582912.0f` rounding.
    pub fn read_table_as_array_i32(lua: &dyn LuaInterface, v: &mut Vec<i32>, idx: i32) -> bool {
        if !lua.is_table(idx) {
            v.clear();
            v.push(cvttsd2si32(lua.to_number(idx)));
            return true;
        }
        let n = lua.get_n(idx);
        if n <= 0 {
            return false;
        }
        v.resize(n.wrap::<usize>(), 0);
        for i in 1..=n {
            lua.raw_get_i(idx, i);
            if !lua.is_nil(-1) {
                v[(i - 1).wrap::<usize>()] = round_magic(lua.to_number(-1));
            }
            lua.pop(1);
        }
        true
    }

    pub fn read_table_as_list_string(lua: &dyn LuaInterface, l: &mut Vec<String>, mut idx: i32) -> bool {
        l.clear();
        if idx < 0 {
            idx = idx + lua.get_top() + 1;
        }
        lua.push_nil();
        while lua.next(idx) {
            l.push(lua.to_string(-1).unwrap_or_default());
            lua.pop(1);
        }
        !l.is_empty()
    }

    pub fn read_table_as_list_u32(lua: &dyn LuaInterface, l: &mut Vec<u32>, mut idx: i32) -> bool {
        l.clear();
        if idx < 0 {
            idx = idx + lua.get_top() + 1;
        }
        lua.push_nil();
        while lua.next(idx) {
            l.push(cvttsd2si64(lua.to_number(-1)).trunc::<u32>());
            lua.pop(1);
        }
        !l.is_empty()
    }

    /// Key `ToString(-2)`, value `ToNumber(-1)` rounded; `insert` keeps the first value of a key.
    pub fn read_table_as_map(lua: &dyn LuaInterface, m: &mut UnorderedMap<String, i32>, mut idx: i32) -> bool {
        m.clear();
        if idx < 0 {
            idx = idx + lua.get_top() + 1;
        }
        lua.push_nil();
        while lua.next(idx) {
            let key = lua.to_string(-2).unwrap_or_default();
            let value = round_magic(lua.to_number(-1));
            m.insert(key, value);
            lua.pop(1);
        }
        !m.is_empty()
    }

    /// On success the value stays on the stack.
    pub fn get_field(lua: &dyn LuaInterface, name: &str, idx: i32) -> bool {
        lua.push_string(name);
        lua.get_table(idx);
        if !lua.is_nil(-1) {
            return true;
        }
        lua.pop(1);
        false
    }

    pub fn get_global(lua: &dyn LuaInterface, name: &str) -> bool {
        lua.get_global(name);
        if !lua.is_nil(-1) {
            return true;
        }
        lua.pop(1);
        false
    }

    /// A number fills both ends; a table gives `{t[1], t[2] or t[1]}`. An empty table panics.
    pub fn read_table_range_f32(lua: &dyn LuaInterface, name: &str, out: &mut [f32; 2], idx: i32) -> bool {
        if !Self::get_field(lua, name, idx) {
            return false;
        }
        if lua.is_table(-1) {
            let mut v = Vec::new();
            Self::read_table_as_array_f32(lua, &mut v, -1);
            out[0] = v[0];
            out[1] = if v.len() > 1 { v[1] } else { out[0] };
        } else {
            let v = lua.to_number(-1).to_f32_lossy();
            out[0] = v;
            out[1] = v;
        }
        lua.pop(1);
        true
    }

    pub fn read_table_range_i32(lua: &dyn LuaInterface, name: &str, out: &mut [i32; 2], idx: i32) -> bool {
        if !Self::get_field(lua, name, idx) {
            return false;
        }
        if lua.is_table(-1) {
            let mut v = Vec::new();
            Self::read_table_as_array_i32(lua, &mut v, -1);
            out[0] = v[0];
            out[1] = if v.len() > 1 { v[1] } else { out[0] };
        } else {
            let v = round_magic(lua.to_number(-1));
            out[0] = v;
            out[1] = v;
        }
        lua.pop(1);
        true
    }

    /// 2 = resource missing (or negative size), 0 = empty resource, else `DoBuffer`'s result.
    pub fn load_resource_script_key(lua: &dyn LuaInterface, key: &PersistResourceKey, name: &str) -> i32 {
        let Some(res) = get_script_resource(key) else { return 2 };
        let data = res.get_data();
        let size = res.get_data_length().cast_signed();
        match data {
            Some(bytes) if size > 0 => {
                let n = (size.wrap::<usize>()).min(bytes.len());
                lua.do_buffer(&bytes[..n], name)
            }
            Some(_) if size != 0 => 2,
            _ => 0,
        }
    }

    /// Key: type 0xCA63E2A3, the group, instance = `sc4_get_resource_id_from_string(file name)`.
    pub fn load_resource_script(lua: &dyn LuaInterface, group: u32, path: &str) -> i32 {
        let p = Path::from_path(path);
        let file_name = p.filename().to_string();
        let instance = get_resource_id_from_string(&file_name);
        let key = PersistResourceKey { type_id: K_LUA_SCRIPT_TYPE, group_id: group, instance_id: instance };
        Self::load_resource_script_key(lua, &key, &file_name)
    }

    /// `lua` is the `cISCLua` of the state (see the module doc). Pushes 0 on success, else nil.
    pub fn lua_extension_dofile_from_resource(lua: &dyn LuaInterface) -> i32 {
        if lua.get_top() > 0 && lua.type_(-1) == LUA_TSTRING {
            lua.get_global("current_resource_group_id_ca636e36");
            let group = if lua.is_number(-1) { cvttsd2si32(lua.to_number(-1)) } else { 0 };
            lua.pop(1);
            match lua.to_string(-1) {
                None => lua.push_nil(),
                Some(name) => {
                    if Self::load_resource_script(lua, group.cast_unsigned(), &name) == 0 {
                        lua.push_number(0.0);
                    } else {
                        lua.push_nil();
                    }
                }
            }
        } else {
            lua.push_nil();
        }
        1
    }

    /// Lists the plain files of `dir` that match "*.lua" (the filter is read at call time; entries come in directory-listing order, case-insensitive).
    /// For each, the key {0xCA63E2A3, group, `sc4_get_resource_id_from_string(file` name)}: when the resource manager has that script resource, the file (directory path + name) is opened (`Open(1, 2, 1)`); an empty one counts as updated, else its bytes go to the resource's `SetData`, which counts as updated when it returns true.
    /// Returns the number of files minus the updated ones.
    /// The resource manager handle taken at the start is released right away and has no effect.
    pub fn update_resources_from_directory(group: u32, dir: &str) -> i32 {
        use framework::directory::DirectoryListing;
        use framework::file::{AccessMode, CreateDisposition, DiskFile};
        let mut d = DirectoryListing::new(dir, false, false, false);
        d.set_filter("*.lua", true);
        let mut files = Vec::new();
        d.read_directory_file_entries_into_string_list(&mut files);
        let base = d.path().to_string_lossy().into_owned();
        let mut updated: i32 = 0;
        for name in &files {
            // Path(base + name).GetFileName(): the name with its extension.
            let full = format!("{base}{name}");
            let p = Path::from_path(&full);
            let key = PersistResourceKey {
                type_id: K_LUA_SCRIPT_TYPE,
                group_id: group,
                instance_id: get_resource_id_from_string(p.filename()),
            };
            let Some(res) = get_script_resource(&key) else { continue };
            let mut f = DiskFile::with_path(&full);
            if f.open(AccessMode::Read, CreateDisposition::OpenExisting, 1).is_err() {
                continue;
            }
            let len = f.length().map_or(0, framework::cast::IntCast::trunc::<i32>);
            if len > 0 {
                let mut buf = vec![0u8; len.wrap::<usize>()];
                let mut got = 0;
                while got < buf.len() {
                    match f.read(&mut buf[got..]) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => got += n,
                    }
                }
                if got == buf.len() {
                    updated += i32::from(res.set_data(Some(&buf)));
                }
            } else {
                updated += 1;
            }
        }
        files.len().trunc::<i32>() - updated
    }

    /// Sets the Lua global `current_resource_group_id_ca636e36` to `group`, then takes the framework's resource manager and its key list of type 0xca63e2a3 (`GetAvailableResourceListForType`). For each key of `group`, the script resource longer than `K_PACKAGE_SIGNATURE_PREFIX_LEN + 10` that starts with "--#": the first `min(size, 512) - 1` bytes go through `sscanf("--#%[^#]s")`; the match becomes a command line whose `-package:<hex>` switch (`IsSwitchPresent` with quotes stripped, `AtoUint32HexA`) gives the package number. A non-zero number not seen yet maps to the key's index (an ordered map, signed key order).
    /// Then, with `first != 0`, the package equal to `first` loads first (`LoadResourceScript`, name "") and is removed from the map if it loaded (returned 0); the rest load in map order.
    /// Returns the number of packages minus the successful `DoBuffer` loads (return value 0): the packages that failed.
    pub fn load_package_scripts(lua: &dyn LuaInterface, group: u32, first: u32) -> i32 {
        // The same object the resource manager handle holds, taken from the service registry.
        // Unlike the original game, the service registry hands out the app's face of it, so the persist face comes from the
        // resource manager.
        // A null handle would crash on first use.
        let rm = ctx().rm();
        lua.push_number(f64::from(group));
        lua.set_global("current_resource_group_id_ca636e36");
        let list = rm
            .get_available_resource_list_for_type(K_LUA_SCRIPT_TYPE)
            .expect("GetAvailableResourceListForType gave no list (the original dereferences null)");
        let mut packages: BTreeMap<i32, u32> = BTreeMap::new();
        let n = list.size().cast_signed();
        for i in 0..n.max(0).cast_unsigned() {
            let key = list.get_key(i);
            if key.group_id != group {
                continue;
            }
            let Some(res) = get_script_resource(&key) else { continue };
            let size = res.get_data_length().cast_signed();
            let Some(data) = res.get_data() else { continue };
            if size <= K_PACKAGE_SIGNATURE_PREFIX_LEN.cast_signed() + 10 || !data.starts_with(b"--#") {
                continue;
            }
            // The original NULs byte `min(size, 512) - 1` for the sscanf and puts it back after.
            let end = (size.min(512) - 1).wrap::<usize>();
            let head = &data[3..end];
            let len = head.iter().position(|&c| c == b'#' || c == 0).unwrap_or(head.len());
            if len == 0 {
                continue; // sscanf matched nothing: 0
            }
            let cmd = CmdLine::from_command_line(&String::from_utf8_lossy(&head[..len]));
            let mut value = String::new();
            if cmd.is_switch_present_value("package", &mut value, true) {
                let pkg = atou32_hex(value.as_bytes()).cast_signed();
                if pkg != 0 {
                    packages.entry(pkg).or_insert(i);
                }
            }
        }
        let count = packages.len().trunc::<i32>();
        let mut loaded = 0i32;
        if first != 0 {
            let first = first.cast_signed();
            if let Some((&k, &idx)) = packages.range(first..).next()
                && k <= first
                && Self::load_resource_script_key(lua, &list.get_key(idx), "") == 0
            {
                packages.remove(&k);
                loaded = 1;
            }
        }
        for &idx in packages.values() {
            loaded += i32::from(Self::load_resource_script_key(lua, &list.get_key(idx), "") == 0);
        }
        count - loaded
    }

    /// Calls `tostring` on every argument and prints nothing (output is disabled).
    pub fn lua_extension_print(lua: &dyn LuaInterface) -> i32 {
        let n = lua.get_top();
        lua.get_global("tostring");
        for i in 1..=n {
            lua.push_value(-1);
            lua.push_value(i);
            lua.raw_call(1, 1);
            if lua.to_string(-1).is_none() {
                lua.error("`tostring' must return a string to `print'");
            }
            lua.pop(1);
        }
        0
    }
}

/// `SCLuaTableRef` (sizeof 0x38): a table on the Lua stack, by index or by global name.
pub struct LuaTableRef {
    /// The Lua state handle, a reference-counted pointer to the Lua interface.
    pub lua: Rc<dyn LuaInterface>,
    /// The global name, a string (empty when built by index).
    pub name: String,
    /// Absolute stack index of the table.
    pub index: i32,
    /// Set by the by-name constructor when the global is not a table.
    pub at_end: bool,
}

impl LuaTableRef {
    pub fn new(lua: Rc<dyn LuaInterface>, idx: i32) -> Self {
        let mut index = idx;
        if idx < 0 {
            index = lua.get_top() + index + 1;
        }
        Self { lua, name: String::new(), index, at_end: false }
    }

    /// With an empty name the constructor returns early without setting its later fields; here they stay 0/false.
    pub fn new_named(lua: Rc<dyn LuaInterface>, name: &str) -> Self {
        let mut t = Self { lua, name: name.to_string(), index: 0, at_end: false };
        if t.name.is_empty() {
            return t;
        }
        t.lua.get_global(&t.name);
        if t.lua.is_table(-1) {
            t.index = t.lua.get_top();
            t.at_end = false;
        } else {
            t.index = -1;
            t.at_end = true;
            t.lua.pop(1);
        }
        t
    }

    pub fn begin(&mut self) -> bool {
        if self.index >= 0 {
            self.lua.push_nil();
            if self.lua.next(self.index) {
                self.at_end = false;
                return true;
            }
        }
        self.at_end = true;
        false
    }

    // Not an `Iterator`: it advances the Lua table cursor and reports whether an entry exists.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> bool {
        if self.at_end {
            return false;
        }
        self.lua.pop(1);
        if self.lua.next(self.index) {
            return true;
        }
        self.at_end = true;
        false
    }
}

pub const K_PACKAGE_SIGNATURE_PREFIX: &str = "--#-packages:";

/// Length of the signature prefix (`strlen` of it).
/// The static initializer is folded into this constant.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_truncation)]
pub const K_PACKAGE_SIGNATURE_PREFIX_LEN: u32 = K_PACKAGE_SIGNATURE_PREFIX.len() as u32;
