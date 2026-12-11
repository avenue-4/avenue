//! A fake cISCLua for the script-system tests: answers come from a queue and every call is
//! logged (shared by `tests_init_scripts`).
use super::*;
use std::collections::VecDeque;

#[allow(non_camel_case_types)]
type lua_CFunction = unsafe extern "C" fn(*mut av_iface::lua_State) -> std::ffi::c_int;

pub(super) struct FakeLua {
    q: RefCell<VecDeque<String>>,
    pub(super) log: RefCell<String>,
    /// The functions Register received, in order (M-av_automata-07).
    pub(super) registered: RefCell<Vec<lua_CFunction>>,
}
impl FakeLua {
    pub(super) fn new(q: &str) -> Rc<Self> {
        let q = q.split(',').filter(|s| !s.is_empty()).map(String::from).collect();
        Rc::new(Self { q: RefCell::new(q), log: RefCell::new(String::new()), registered: RefCell::new(Vec::new()) })
    }
    pub(super) fn ans(&self) -> String {
        self.q.borrow_mut().pop_front().unwrap_or_else(|| "0".into())
    }
    pub(super) fn l(&self, s: &str) {
        let mut log = self.log.borrow_mut();
        log.push_str(s);
        log.push(' ');
    }
    /// atoi of the answer.
    fn int(&self, name: &str, a: i32) -> i32 {
        let s = self.ans();
        let v = s.parse::<i64>().map_or(0, framework::cast::IntCast::trunc::<i32>);
        self.l(&format!("{name}({a})={v}"));
        v
    }
}
impl Object for FakeLua {
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => {
                unimplemented!()
            }
            framework::refcount::Op::Release => {
                unimplemented!()
            }
            framework::refcount::Op::Get => {
                unimplemented!()
            }
        }
    }
}
macro_rules! no {
    ($($f:ident($($a:ty),*) $(-> $r:ty)?;)*) => { $(fn $f(&self, $(_: $a),*) $(-> $r)? { unimplemented!() })* }
}
impl LuaInterface for FakeLua {
    fn get_top(&self) -> i32 {
        let v = self.ans().parse::<i64>().map_or(0, framework::cast::IntCast::trunc::<i32>);
        self.l(&format!("GetTop={v}"));
        v
    }
    fn pop(&self, a: i32) {
        self.l(&format!("Pop({a})"));
    }
    fn is_number(&self, a: i32) -> bool {
        self.int("IsNumber", a) != 0
    }
    fn is_boolean(&self, a: i32) -> bool {
        self.int("IsBoolean", a) != 0
    }
    fn to_uint32(&self, a: i32) -> u32 {
        self.int("ToUint32", a).cast_unsigned()
    }
    fn to_sint32(&self, a: i32) -> i32 {
        self.int("ToSint32", a)
    }
    fn to_number(&self, a: i32) -> f64 {
        let v: f64 = self.ans().parse().unwrap();
        self.l(&format!("ToNumber({a})={:016x}", v.to_bits()));
        v
    }
    fn to_string(&self, a: i32) -> Option<String> {
        let v = self.ans();
        self.l(&format!("ToString({a})={v}"));
        if v == "null" { None } else { Some(v) }
    }
    fn to_boolean(&self, a: i32) -> bool {
        self.int("ToBoolean", a) != 0
    }
    fn push_nil(&self) {
        self.l("PushNil");
    }
    fn push_string(&self, a: &str) {
        self.l(&format!("PushString({a})"));
    }
    fn get_table(&self, a: i32) {
        self.l(&format!("GetTable({a})"));
    }
    fn raw_get_i(&self, a: i32, b: i32) {
        self.l(&format!("RawGetI({a},{b})"));
    }
    fn next(&self, a: i32) -> bool {
        self.int("Next", a) != 0
    }
    fn get_n(&self, a: i32) -> i32 {
        self.int("GetN", a)
    }
    fn is_table(&self, a: i32) -> bool {
        self.int("IsTable", a) != 0
    }
    fn is_nil(&self, a: i32) -> bool {
        self.int("IsNil", a) != 0
    }
    // R8-O0-15 (scripts_r8_o0_15.c): the slots ImportSingleOccupantGroup adds.
    fn is_string(&self, a: i32) -> bool {
        self.int("IsString", a) != 0
    }
    fn push_value(&self, a: i32) {
        self.l(&format!("PushValue({a})"));
    }
    fn raw_set(&self, a: i32) {
        self.l(&format!("RawSet({a})"));
    }
    fn ref_(&self, a: i32) -> i32 {
        self.int("Ref", a)
    }
    fn unref(&self, a: i32) {
        self.l(&format!("Unref({a})"));
    }
    fn push_user_data(&self, _p: *mut c_void, a: i32) -> i32 {
        self.l(&format!("PushUserData({a})"));
        0
    }
    // M-av_automata-07: the slots InitScripts and the LUAExtension_* use.
    fn register(&self, f: lua_CFunction, name: &str) {
        self.registered.borrow_mut().push(f);
        self.l(&format!("Register({name})"));
    }
    fn push_number(&self, v: f64) {
        self.l(&format!("PushNumber({v})"));
    }
    fn set_global(&self, a: &str) {
        self.l(&format!("SetGlobal({a})"));
    }
    fn get_global(&self, a: &str) {
        self.l(&format!("GetGlobal({a})"));
    }
    fn close(&self) -> bool {
        self.l("Close");
        true
    }
    no! {
        open(i32) -> bool; as_igz_lua5() -> Option<Rc<dyn Lua5Interface>>; set_top(i32);
        type_(i32) -> i32; to_user_tag(i32) -> u32;
        get_ref(i32);
        remove(i32); insert(i32); type_name(i32) -> Option<String>; is_c_function(i32) -> bool; tag(i32) -> i32;
        equal(i32, i32) -> bool; less_than(i32, i32) -> bool;
        strlen(i32) -> usize; to_c_function(i32) -> Option<lua_CFunction>;
        to_user_data(i32) -> *mut c_void; push_l_string(&str, i32);
        push_c_closure(lua_CFunction, i32); push_user_tag(*mut c_void, i32) -> i32; push_boolean(bool);
        raw_get(i32); get_globals(); get_tag_method(i32, &str);
        new_table(); set_table(i32); raw_set_i(i32, i32); set_tag_method(i32, &str);
        call_protected(i32, i32) -> i32; raw_call(i32, i32); do_file(&str) -> i32;
        do_string(&str) -> i32; do_buffer(&[u8], &str) -> i32; get_gc_count() -> i32;
        get_gc_threshold() -> i32; set_gc_threshold(i32); new_tag() -> i32; copy_tag_methods(i32, i32) -> i32;
        set_tag(i32) -> i32; error(&str) -> i32; concat(i32);
        new_user_data(i32) -> *mut c_void;
        clone_tag(i32) -> i32; is_function(i32) -> bool; is_user_data(i32) -> bool;
        to_data_registry_entry_id(Option<&Rc<dyn GameDataRegistryInterface>>, i32) -> u64;
        to_data_registry_node(Option<&Rc<dyn GameDataRegistryInterface>>, i32) -> Option<Rc<dyn ::framework::Object>>;
        to_data_registry_value(Option<&Rc<dyn GameDataRegistryInterface>>, i32) -> u64;
    }
}
