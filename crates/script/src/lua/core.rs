//! Every `lua_State` carries the owner pointer at `((void**)L)[-1]` (16-byte `LUA_USERSTATE`, see `lua50-sys`). For the main state it points to the main [`ThreadObj`], and for a coroutine to that coroutine's [`ThreadObj`]. The thread registry is reached through `G(L)->mainthread[-1]`, the same way as `get_thread_registry`.
//! Interior mutability: callbacks re-enter the registry while Rust code is inside `lua_resume`/`lua_pcall`, so no `RefCell` borrow is ever held across a call into Lua.

use framework::collections::{HashMap, HashSet};
use std::cell::{Cell, RefCell};
use std::ffi::{CStr, CString, c_int, c_void};
use std::fmt::Write as _;
use std::ptr;
use std::rc::Rc;

use super::state::*;
use crate::ids;
use crate::lua_cfunction;
use framework::cast::*;

/// Error reporter: `(thread id or None, status, message)`.
/// Original: `void (*)(Lua5Thread*, int, const char*)`.
pub type ErrorReporter = Rc<dyn Fn(Option<i32>, i32, &str)>;

/// Thread flags (create-string letters).
pub const THREAD_FLAG_KEEP: u32 = 0x1; // 'L'
pub const THREAD_FLAG_PARENTED: u32 = 0x10; // 'P'
pub const THREAD_FLAG_PARENT_RESUME_ONLY: u32 = 0x100; // 'R'
pub const THREAD_FLAG_RUNNING: u32 = 0x1000_0000;

/// Library flags passed to [`open`].
pub const OPEN_IO: i32 = 0x2;
pub const OPEN_STRING: i32 = 0x4;
pub const OPEN_MATH: i32 = 0x8;
pub const OPEN_DEBUG: i32 = 0x10;
pub const OPEN_TABLE: i32 = 0x20;
pub const OPEN_COMPAT_LUA4: i32 = 0x40;

/// C `(int)double` on x86-64 (`cvttsd2si`): truncation, out of range -> `INT_MIN`.
#[inline]
pub(crate) fn d2i(x: f64) -> i32 {
    if x.is_nan() || x >= 2147483648.0 || x <= -2147483649.0 { i32::MIN } else { x.trunc_sat::<i32>() }
}

/// C `(long)double` (`cvttsd2si` 64-bit), used by `ToUint32`.
#[inline]
pub(crate) fn d2l(x: f64) -> i64 {
    if x.is_nan() || x >= 9.223_372_036_854_776e18 || x < -9.223_372_036_854_776e18 {
        i64::MIN
    } else {
        x.trunc_sat::<i64>()
    }
}

/// The Lua5Thread attached to a state (its user slot), `None` when there is none.
///
/// The slot is written only by `rt_init` and `rt_create_thread`, with the address of a
/// [`ThreadObj`] that the registry (or [`Core`] for the main thread) keeps alive, and it is cleared
/// by `rt_destroy_thread` before that object is dropped.
pub(crate) fn thread_of<'a>(l: LuaState) -> Option<&'a ThreadObj> {
    // SAFETY: see above; a null slot is `None`.
    unsafe { (l.user_slot() as *const ThreadObj).as_ref() }
}

/// The address stored in the slot, for identity comparisons.
pub(crate) fn slot(l: LuaState) -> *const ThreadObj {
    l.user_slot() as *const ThreadObj
}

fn set_slot(l: LuaState, p: *const ThreadObj) {
    l.set_user_slot(p as *mut c_void);
}

/// `get_thread_registry`: `mainthread[-1] -> owner`.
pub(crate) fn core_of<'a>(l: LuaState) -> Option<&'a Core> {
    owner_of(thread_of(l.main_thread())?)
}

/// `lua_tostring` as text. Lua strings are bytes: bytes that are not UTF-8
/// (the game's Windows-1252 script text) become U+FFFD instead of cutting the
/// rest of the string off; [`Thread::to_bytes`] gives the exact bytes.
pub(crate) fn to_str(l: LuaState, idx: c_int) -> Option<String> {
    l.to_string_lossy(idx)
}

pub(crate) fn push_str(l: LuaState, s: &str) {
    l.push_bytes(s.as_bytes());
}

/// `&str` view of [`c_prefix`] (a NUL is ASCII, so the cut is a char boundary).
pub(crate) fn c_prefix_str(s: &str) -> &str {
    s.find('\0').map_or(s, |n| &s[..n])
}

/// What a `const char*` parameter of the original sees: the bytes up to the
/// first NUL (`CString::new` would reject an interior NUL instead).
pub(crate) fn c_prefix(s: impl AsRef<[u8]>) -> CString {
    let b = s.as_ref();
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    CString::new(&b[..n]).expect("no NUL before n")
}

// ---------------------------------------------------------------------------
// Lua5Thread

/// Lua5Thread: one per registered `lua_State`.
pub struct ThreadObj {
    /// Plain-data part (thread id and the caller's user context).
    st: RefCell<ThreadState>,
    context: Cell<Option<LuaState>>,
    owner: Cell<*const Core>,
}

/// Plain-data, `Send + Sync` state of a [`ThreadObj`]. Kept free of pointers so it can be pinned thread-safe.
#[derive(Clone, Copy, Debug)]
struct ThreadState {
    id: i32,
    user_context: usize,
}

impl Default for ThreadState {
    fn default() -> Self {
        Self { id: -1, user_context: 0 }
    }
}

const _: () = {
    fn ok<T: Send + Sync>() {}
    let _ = ok::<ThreadState>;
};

impl ThreadObj {
    fn new() -> Self {
        Self { st: RefCell::new(ThreadState::default()), context: Cell::new(None), owner: Cell::new(ptr::null()) }
    }

    /// `OnCreate(lua, L, id)`: store, then `Register("_ALERT", alert_lua_extension)`.
    fn on_create(&self, owner: *const Core, l: LuaState, id: i32) -> bool {
        self.st.borrow_mut().id = id;
        self.context.set(Some(l));
        self.owner.set(owner);
        l.push_cstr(c"_ALERT");
        l.push_cclosure(alert_lua_extension, 0);
        l.set_table(LUA_GLOBALSINDEX);
        true
    }

    fn on_destroy(&self) -> bool {
        self.context.set(None);
        self.owner.set(ptr::null());
        self.st.borrow_mut().id = -1;
        true
    }
}

// `alert_lua_extension` - the `_ALERT` global of every thread.
lua_cfunction!(fn alert_lua_extension(l) {
    let Some(t) = thread_of(l) else { return 0 };
    let Some(owner) = owner_of(t) else { return 0 };
    let Some(rep) = owner.reporter.borrow().clone() else { return 0 };
    if l.type_of(-1) != LUA_TSTRING {
        return 0;
    }
    let msg = to_str(l, -1).unwrap_or_default();
    rep(Some(t.st.borrow().id), 1, &msg);
    0
});

/// The Core a thread object belongs to (`None` once it is destroyed).
fn owner_of<'a>(t: &ThreadObj) -> Option<&'a Core> {
    // SAFETY: `owner` is set by `on_create` to the Core that owns the registry (boxed, so stable)
    // and cleared by `on_destroy`; the Core outlives every state it opened.
    unsafe { t.owner.get().as_ref() }
}

/// The default error reporter builds this text and then discards it (there is no output call in the Mac build), so it has no visible effect. The text is exposed for tests and tools.
pub fn default_error_report_text(thread_id: Option<i32>, status: i32, msg: &str) -> String {
    let kind = match status {
        1 => "Run-time\n",
        2 => "File-related\n",
        3 => "Syntax\n",
        4 => "Allocation\n",
        _ => "Unknown\n", // 5 and anything else
    };
    let rule = "=".repeat(91);
    let mut s = String::from("GZLua5 script error !\n\n");
    s.push_str("  Thread ID :\t");
    match thread_id {
        None => s.push_str("Unknown\n"),
        Some(id) => {
            let _ = writeln!(s, "{id}");
        }
    }
    s.push_str(" Error Type :\t");
    s.push_str(kind);
    let _ = write!(s, "\n{rule}\n{msg}\n{rule}\n\n");
    s
}

fn default_error_reporter() -> ErrorReporter {
    Rc::new(|id, status, msg| {
        let _ = default_error_report_text(id, status, msg);
    })
}

// ---------------------------------------------------------------------------
// Lua5ThreadLib::cThreadRegistry

struct CThread {
    state: LuaState,
    parent: Option<LuaState>,
    children: Vec<LuaState>,
    flags: u32,
    class: u32,
    /// Coroutine thread objects are owned here (released on destroy); the
    /// main thread object lives in [`Core`]. Held only for ownership.
    #[allow(dead_code, reason = "held only for ownership; dropping the thread releases the object")]
    owned: Option<Box<ThreadObj>>,
}

struct Registry {
    threads: HashMap<i32, CThread>,
    /// Node order of the original `std::unordered_map<int, cThread>(1000)`.
    order: LibcxxIntMapOrder,
    next_id: i32,
}

impl Default for Registry {
    fn default() -> Self {
        // cThreadRegistry(): unordered_map(1000) -> 1009 buckets.
        Self { threads: HashMap::default(), order: LibcxxIntMapOrder::with_buckets(1000), next_id: 0 }
    }
}

impl Registry {
    fn insert(&mut self, id: i32, t: CThread) {
        if self.threads.insert(id, t).is_none() {
            self.order.insert(id);
        }
    }
    fn remove(&mut self, id: i32) -> Option<CThread> {
        let t = self.threads.remove(&id);
        if t.is_some() {
            self.order.remove(id);
        }
        t
    }
}

/// Node order of a libc++ `std::unordered_map<int, T>` (Xcode 9.4.1
/// `__hash_table`): the singly linked node list, the per-bucket "node before
/// my first" pointers, insertion at the list head for an empty bucket or
/// right after the bucket's previous node otherwise, growth to
/// `max(2*bc + !pow2, size+1)` rounded to a prime at load factor 1.0, the
/// relinking `__rehash` and `remove`. `cThreadRegistry::Shutdown` destroys
/// `begin()` until the map is empty, so this order is the shutdown order.
#[derive(Debug, Default)]
pub(crate) struct LibcxxIntMapOrder {
    first: Option<i32>,
    next: HashMap<i32, Option<i32>>,
    buckets: Vec<Option<Link>>,
    size: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Link {
    Head,
    Node(i32),
}

impl LibcxxIntMapOrder {
    /// `std::hash<int>`: the value as `size_t` (sign-extended).
    fn hash(k: i32) -> usize {
        i64::from(k).wrap::<usize>()
    }
    fn constrain(h: usize, bc: usize) -> usize {
        if bc.is_power_of_two() {
            h & (bc - 1)
        } else if h < bc {
            h
        } else {
            h % bc
        }
    }
    fn is_pow2(bc: usize) -> bool {
        bc > 2 && bc.is_power_of_two()
    }
    /// `std::__next_prime(n)`: the smallest prime >= n.
    // The search is bounded in practice: a prime always exists above `n`, and trial division stops at the root.
    #[allow(clippy::maybe_infinite_iter)]
    fn next_prime(n: usize) -> usize {
        let is_prime = |p: usize| p >= 2 && (2..).take_while(|d| d * d <= p).all(|d| !p.is_multiple_of(d));
        (n..).find(|&p| is_prime(p)).expect("a prime")
    }
    fn next_pow2(n: usize) -> usize {
        if n < 2 { n } else { n.next_power_of_two() }
    }

    pub(crate) fn with_buckets(n: usize) -> Self {
        let mut m = Self::default();
        m.rehash(n);
        m
    }
    pub(crate) fn first(&self) -> Option<i32> {
        self.first
    }
    #[cfg(test)]
    pub(crate) fn bucket_count(&self) -> usize {
        self.buckets.len()
    }
    #[cfg(test)]
    pub(crate) fn keys(&self) -> Vec<i32> {
        let mut v = Vec::with_capacity(self.size);
        let mut c = self.first;
        while let Some(k) = c {
            v.push(k);
            c = self.next[&k];
        }
        v
    }

    fn next_of(&self, l: Link) -> Option<i32> {
        match l {
            Link::Head => self.first,
            Link::Node(k) => self.next[&k],
        }
    }
    fn set_next(&mut self, l: Link, v: Option<i32>) {
        match l {
            Link::Head => self.first = v,
            Link::Node(k) => {
                self.next.insert(k, v);
            }
        }
    }

    /// `rehash(n)`.
    fn rehash(&mut self, n: usize) {
        let n = if n == 1 {
            2
        } else if n & n.wrapping_sub(1) != 0 {
            Self::next_prime(n)
        } else {
            n
        };
        let bc = self.buckets.len();
        if n > bc {
            self.rehash_to(n);
        } else if n < bc {
            let need = (self.size.to_f32_lossy()).ceil().trunc_sat::<usize>();
            let alt = if Self::is_pow2(bc) { Self::next_pow2(need) } else { Self::next_prime(need) };
            let n = n.max(alt);
            if n < bc {
                self.rehash_to(n);
            }
        }
    }

    /// `__rehash(nbc)`.
    fn rehash_to(&mut self, nbc: usize) {
        self.buckets = vec![None; nbc];
        if nbc == 0 {
            return;
        }
        let Some(cp) = self.first else { return };
        let mut phash = Self::constrain(Self::hash(cp), nbc);
        self.buckets[phash] = Some(Link::Head);
        let mut pp = Link::Node(cp);
        let mut cur = self.next_of(pp);
        while let Some(c) = cur {
            let chash = Self::constrain(Self::hash(c), nbc);
            if chash == phash {
                pp = Link::Node(c);
            } else if self.buckets[chash].is_none() {
                self.buckets[chash] = Some(pp);
                pp = Link::Node(c);
                phash = chash;
            } else {
                // keys are unique: the run of equal keys starting at `c` is `c` alone
                let after = self.next[&c];
                self.set_next(pp, after);
                let before = self.buckets[chash].expect("checked");
                let bnext = self.next_of(before);
                self.set_next(Link::Node(c), bnext);
                self.set_next(before, Some(c));
            }
            cur = self.next_of(pp);
        }
    }

    /// `__emplace_unique_key_args` for a key that is not present.
    pub(crate) fn insert(&mut self, k: i32) {
        let mut bc = self.buckets.len();
        if bc == 0 || (self.size + 1).to_f32_lossy() > bc.to_f32_lossy() {
            let grow = 2 * bc + usize::from(!Self::is_pow2(bc));
            let need = ((self.size + 1).to_f32_lossy()).ceil().trunc_sat::<usize>();
            self.rehash(grow.max(need));
            bc = self.buckets.len();
        }
        let chash = Self::constrain(Self::hash(k), bc);
        match self.buckets[chash] {
            None => {
                let old = self.first;
                self.next.insert(k, old);
                self.first = Some(k);
                self.buckets[chash] = Some(Link::Head);
                if let Some(n) = old {
                    self.buckets[Self::constrain(Self::hash(n), bc)] = Some(Link::Node(k));
                }
            }
            Some(pn) => {
                let after = self.next_of(pn);
                self.next.insert(k, after);
                self.set_next(pn, Some(k));
            }
        }
        self.size += 1;
    }

    /// `remove(find(k))`.
    pub(crate) fn remove(&mut self, k: i32) {
        let bc = self.buckets.len();
        let chash = Self::constrain(Self::hash(k), bc);
        let mut pn = self.buckets[chash].expect("present");
        while self.next_of(pn) != Some(k) {
            pn = Link::Node(self.next_of(pn).expect("present"));
        }
        let cn_next = self.next[&k];
        let pn_elsewhere = match pn {
            Link::Head => true,
            Link::Node(p) => Self::constrain(Self::hash(p), bc) != chash,
        };
        if pn_elsewhere && cn_next.is_none_or(|n| Self::constrain(Self::hash(n), bc) != chash) {
            self.buckets[chash] = None;
        }
        if let Some(n) = cn_next {
            let nh = Self::constrain(Self::hash(n), bc);
            if nh != chash {
                self.buckets[nh] = Some(pn);
            }
        }
        self.set_next(pn, cn_next);
        self.next.remove(&k);
        self.size -= 1;
    }
}

/// Lua5 internals (boxed so the owner pointer is stable).
pub struct Core {
    /// The VM, owned here: `Close()` drops it after the registry shutdown.
    vm: RefCell<Option<LuaVm>>,
    main_l: Cell<Option<LuaState>>,
    main: Box<ThreadObj>,
    reg: RefCell<Registry>,
    reporter: RefCell<Option<ErrorReporter>>,
    /// CLSIDs COM can instantiate with IID Lua5Thread.
    classes: RefCell<HashSet<u32>>,
}

impl Core {
    fn find<R>(&self, id: i32, f: impl FnOnce(&mut CThread) -> R) -> Option<R> {
        self.reg.borrow_mut().threads.get_mut(&id).map(f)
    }

    /// `cThreadRegistry::Init(lua, L)`.
    fn rt_init(&self, l: LuaState) -> bool {
        let id = self.reg.borrow().next_id;
        if !self.main.on_create(self, l, id) {
            return false;
        }
        // registry[lightuserdata(L)] = lightuserdata(registry)
        l.push_light_userdata(l.as_ptr().cast::<c_void>());
        l.push_light_userdata(&raw const self.reg as *mut c_void);
        l.set_table(LUA_REGISTRYINDEX);
        set_slot(l, &raw const *self.main);
        let mut r = self.reg.borrow_mut();
        let id = r.next_id;
        r.next_id += 1;
        r.insert(
            id,
            CThread { state: l, parent: None, children: Vec::new(), flags: THREAD_FLAG_RUNNING, class: 0, owned: None },
        );
        true
    }

    /// `cThreadRegistry::CreateThread(L, flags, classCLSID)`.
    pub(crate) fn rt_create_thread(&self, l: LuaState, flags: u32, class: u32) -> i32 {
        let new_l = l.new_thread();
        l.xmove(new_l, 2);
        if !self.classes.borrow().contains(&class) {
            return -1;
        }
        let obj = Box::new(ThreadObj::new());
        let next = self.reg.borrow().next_id;
        if !obj.on_create(self, new_l, next) {
            return -1;
        }
        let mut flags = flags;
        let mut parent = None;
        let id;
        if flags & THREAD_FLAG_PARENTED == 0 {
            let mut r = self.reg.borrow_mut();
            id = r.next_id;
            r.next_id += 1;
        } else {
            parent = Some(l);
            let Some(creator) = thread_of(l) else {
                // flags lose P/R and the creation fails (l64.fc stays -1).
                flags &= !(THREAD_FLAG_PARENTED | THREAD_FLAG_PARENT_RESUME_ONLY);
                let _ = (flags, parent);
                return -1;
            };
            let pid = creator.st.borrow().id;
            let mut r = self.reg.borrow_mut();
            match r.threads.get_mut(&pid) {
                None => return -1,
                Some(p) => {
                    p.children.push(new_l);
                    id = r.next_id;
                    r.next_id += 1;
                }
            }
        }
        let objp: *const ThreadObj = &raw const *obj;
        self.reg
            .borrow_mut()
            .insert(id, CThread { state: new_l, parent, children: Vec::new(), flags, class, owned: Some(obj) });
        set_slot(new_l, objp);
        new_l.push_light_userdata(new_l.as_ptr().cast::<c_void>());
        new_l.push_value(-2);
        new_l.raw_set(LUA_REGISTRYINDEX);
        new_l.set_top(1);
        id
    }

    /// `cThreadRegistry::IsValidThread(id)`.
    pub(crate) fn rt_is_valid(&self, id: i32) -> bool {
        let Some(state) = self.find(id, |t| t.state) else { return false };
        thread_of(state).is_some_and(|t| t.st.borrow().id == id)
    }

    /// `cThreadRegistry::DestroyThread(L, id)`; `l` is the caller's state (`None`: NULL).
    pub(crate) fn rt_destroy_thread(&self, l: Option<LuaState>, id: i32) -> bool {
        let Some((flags, state, parent)) = self.find(id, |t| (t.flags, t.state, t.parent)) else {
            return false;
        };
        if flags & THREAD_FLAG_PARENTED != 0 && Some(state) != l && l.is_some() && parent != l {
            return false;
        }
        loop {
            let last = self.find(id, |t| t.children.last().copied()).flatten();
            let Some(child) = last else { break };
            let Some(cobj) = thread_of(child) else {
                // The original spins forever here (`do {} while (last[-1] == 0)`);
                // drop the dangling entry instead of hanging.
                self.find(id, |t| t.children.pop());
                continue;
            };
            let cid = cobj.st.borrow().id;
            self.rt_destroy_thread(Some(state), cid);
            // A child that could not be destroyed would loop forever in the
            // original as well; it cannot happen because the caller is its parent.
        }
        let Some(obj) = thread_of(state) else { return false };
        if !obj.on_destroy() {
            return false;
        }
        if flags & THREAD_FLAG_PARENTED != 0
            && let Some(pobj) = parent.and_then(thread_of)
        {
            let pid = pobj.st.borrow().id;
            self.find(pid, |p| {
                if let Some(i) = p.children.iter().position(|&c| c == state) {
                    p.children.swap_remove(i);
                }
            });
        }
        state.push_light_userdata(state.as_ptr().cast::<c_void>());
        state.push_nil();
        state.raw_set(LUA_REGISTRYINDEX);
        set_slot(state, ptr::null());
        let removed = self.reg.borrow_mut().remove(id);
        drop(removed); // Release() of the thread object
        true
    }

    /// `cThreadRegistry::GetThreadStatus(id)`: -1 unknown, 0 dead, 1 suspended, 2 running.
    pub(crate) fn rt_status(&self, id: i32) -> i32 {
        let Some((flags, state)) = self.find(id, |t| (t.flags, t.state)) else { return -1 };
        if flags & THREAD_FLAG_RUNNING != 0 {
            return 2;
        }
        let mut ar = lua_Debug::default();
        i32::from(state.get_stack(0, &mut ar) || state.top() != 0)
    }

    /// `cThreadRegistry::GetParentID(id)`.
    pub(crate) fn rt_parent_id(&self, id: i32) -> i32 {
        let Some(parent) = self.find(id, |t| t.parent) else { return -1 };
        let Some(parent) = parent else { return -1 };
        if id == -1 {
            return -1;
        }
        let Some(p) = thread_of(parent) else { return -1 };
        let pid = p.st.borrow().id;
        if self.find(pid, |_| ()).is_none() {
            return -1;
        }
        pid
    }

    pub(crate) fn rt_class(&self, id: i32) -> Option<u32> {
        self.find(id, |t| t.class)
    }

    /// `cThreadRegistry::GetThreadContext(id)`.
    pub(crate) fn rt_context(&self, id: i32) -> Option<LuaState> {
        self.find(id, |t| t.state)
    }

    /// `cThreadRegistry::ResumeThread(L, id, nargs)`.
    pub(crate) fn rt_resume(&self, l: LuaState, id: i32, nargs: c_int) -> c_int {
        let info = self.find(id, |t| (t.flags, t.state, t.parent));
        // The three messages of `lua_pushfstring(l, "...%d...", id)`.
        let text = match info {
            None => format!("Resuming Lua thread with invalid ID: {id}."),
            Some((flags, _, _)) if flags & THREAD_FLAG_RUNNING != 0 => format!("Lua thread {id} is already running."),
            Some((flags, _, parent)) if flags & THREAD_FLAG_PARENT_RESUME_ONLY != 0 && parent != Some(l) => {
                format!("Lua thread {id} is only resumable by its parent.")
            }
            Some((flags, t, _)) => {
                l.xmove(t, nargs);
                self.find(id, |e| e.flags |= THREAD_FLAG_RUNNING);
                let st = t.resume(nargs);
                self.find(id, |e| e.flags &= !THREAD_FLAG_RUNNING);
                let n = t.top();
                t.xmove(l, n);
                if flags & THREAD_FLAG_KEEP != 0 {
                    return st;
                }
                if self.rt_status(id) != 0 {
                    return st;
                }
                self.rt_destroy_thread(Some(t), id);
                return st;
            }
        };
        l.push_message(&text);
        1
    }

    /// `cThreadRegistry::Shutdown()`: `DestroyThread(NULL, begin()->first)`
    /// while the map is not empty, in the libc++ node order (for ids below the
    /// 1009 buckets: newest first).
    fn rt_shutdown(&self) {
        loop {
            let first = self.reg.borrow().order.first();
            let Some(id) = first else { break };
            if !self.rt_destroy_thread(None, id) {
                // The original would spin here forever; with L == NULL the
                // only failure is a thread object already gone.
                self.reg.borrow_mut().remove(id);
            }
        }
    }

    /// Ids in the order `Shutdown` would destroy them if none had children.
    pub(crate) fn rt_shutdown_order(&self) -> Vec<i32> {
        let r = self.reg.borrow();
        let mut v = Vec::new();
        let mut c = r.order.first();
        while let Some(k) = c {
            v.push(k);
            c = r.order.next[&k];
        }
        v
    }
}

/// How many times [`settop_clamped`] had to clamp in this process (the first one is logged).
static SETTOP_CLAMPS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The number of SetTop/Pop calls [`settop_clamped`] kept from going under the stack base (B0003).
pub fn settop_clamp_count() -> u32 {
    SETTOP_CLAMPS.load(std::sync::atomic::Ordering::Relaxed)
}

/// `lua_settop(l, idx)` for the thread wrappers (`SetTop`, `Pop`), keeping the stack above its base.
/// Plumbing divergence (B0003, memory safety only): Lua 5.0's `lua_settop` does not check a negative index, and its `api_check` is compiled out, as in the vendored tree. A pop of more slots than `lua_gettop` moves `L->top` under `L->base`; the next push writes a `TObject` below the stack allocation, into whatever heap block precedes it (the intermittent SIGBUS: a corrupt `Rc<dyn ISCProperty>` in `SCResExemplar`, `BTree` nodes, the AGX driver). Script code reaches this only when a script table is missing: `SCLuaTableRef`'s by-name constructor pops, and every Import* pops again at its end, e.g. `ImportAttractorTemplates`. Its memory damage is undefined behaviour, not a behaviour to reproduce. Here such a pop empties the stack (`settop(0)`, the same visible state) and the first one is logged.
fn settop_clamped(l: LuaState, idx: c_int) {
    if idx < 0 {
        let top = l.top();
        if -(idx + 1) > top {
            if SETTOP_CLAMPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 0 {
                eprintln!("[lua] settop({idx}) with {top} slot(s) on the stack: clamped to 0 (B0003; logged once)");
            }
            l.set_top(0);
            return;
        }
    }
    l.set_top(idx);
}

// ---------------------------------------------------------------------------
// Lua5ThreadLib - replacement `coroutine.*`

fn parse_flags(s: &[u8]) -> u32 {
    let mut f = 0;
    for &c in s {
        match c {
            b'L' | b'l' => f |= THREAD_FLAG_KEEP,
            b'P' | b'p' => f |= THREAD_FLAG_PARENTED,
            b'R' | b'r' => f |= THREAD_FLAG_PARENT_RESUME_ONLY,
            _ => {}
        }
    }
    f
}

/// `thread_id_param`: no argument -> current thread id; else the number at the top.
fn thread_id_param(l: LuaState) -> i32 {
    if l.top() <= 0 {
        return thread_of(l).map_or(-1, |t| t.st.borrow().id);
    }
    if l.type_of(-1) != LUA_TNUMBER {
        l.type_error(1, c"numeric thread ID");
    }
    d2i(l.to_number(-1))
}

lua_cfunction!(fn co_resume(l) {
    let top = l.top();
    if top > 0
        && let Some(core) = core_of(l) {
            let id = d2i(l.to_number(1));
            if core.rt_resume(l, id, top - 1) == 0 {
                l.push_boolean(true);
                let n = l.top();
                l.insert(1 - n);
                return n - 1;
            }
        }
    l.push_boolean(false);
    l.insert(-2);
    2
});

/// The body of `co_create`, also called by `co_wrap` (a plain call in the original too).
fn co_create_impl(l: LuaState) -> c_int {
    let top = l.top();
    if top > 0 && l.type_of(1) == LUA_TFUNCTION && !l.is_cfunction(1) {
        let (flags, class) = if top >= 2 {
            l.check_type(2, LUA_TSTRING);
            let s = l.to_bytes(2).unwrap_or_default();
            // The original reads a C string: the bytes up to the first NUL.
            let flags = parse_flags(c_prefix(&s).as_bytes());
            // The original reads the class from index 2 (the flag string), not 3.
            let class = if top >= 3 { d2i(l.to_number(2)).cast_unsigned() } else { ids::CLSID_GZLUA5_THREAD };
            (flags, class)
        } else {
            (0, ids::CLSID_GZLUA5_THREAD)
        };
        let id = match core_of(l) {
            Some(core) => {
                l.set_top(-top);
                core.rt_create_thread(l, flags, class)
            }
            None => -1,
        };
        l.push_number(f64::from(id));
    } else {
        l.raise(c"Lua function is expected as the first parameter.");
        l.push_number(-1.0);
    }
    1
}

lua_cfunction!(fn co_create(l) {
    co_create_impl(l)
});

lua_cfunction!(fn co_wrap(l) {
    co_create_impl(l);
    l.push_cclosure(co_wrap_internal, 1);
    1
});

lua_cfunction!(fn co_wrap_internal(l) {
    let id = d2i(l.to_number(lua_upvalueindex(1)));
    l.push_number(f64::from(id));
    l.insert(1);
    if let Some(core) = core_of(l) {
        let id = d2i(l.to_number(1));
        let n = l.top();
        core.rt_resume(l, id, n - 1);
    }
    l.top() - 1
});

lua_cfunction!(fn co_destroy(l) {
    let cur_id = thread_of(l).map_or(-1, |t| t.st.borrow().id);
    let id = thread_id_param(l);
    let core = core_of(l);
    if id > 0 {
        if let Some(core) = core
            && core.rt_is_valid(id) {
                let ok = core.rt_destroy_thread(Some(l), id);
                l.push_boolean(ok);
                if !ok {
                    l.push_message(&format!("Lua thread {id} can only be killed by itlself or its parent."));
                    return 2;
                }
                if cur_id != id || l.nccalls() != 0 {
                    return 1;
                }
                return l.yield_(1);
            }
        l.push_boolean(false);
    } else {
        l.push_boolean(false);
        if id == 0 {
            l.push_message("Destruction of the main Lua thread is disallowed.");
            return 2;
        }
    }
    l.push_message(&format!("Bad Lua thread ID: {id}"));
    2
});

lua_cfunction!(fn co_valid(l) {
    let id = thread_id_param(l);
    let v = id != -1 && core_of(l).is_some_and(|c| c.rt_is_valid(id));
    l.push_boolean(v);
    1
});

lua_cfunction!(fn co_id(l) {
    l.push_number(thread_of(l).map_or(-1.0, |t| f64::from(t.st.borrow().id)));
    1
});

lua_cfunction!(fn co_status(l) {
    let id = thread_id_param(l);
    let st = core_of(l).map_or(-1, |c| c.rt_status(id));
    let s: &CStr = match st {
        0 => c"dead",
        1 => c"suspended",
        2 => c"running",
        _ => c"invalid",
    };
    l.push_cstr(s);
    1
});

lua_cfunction!(fn co_class(l) {
    let id = thread_id_param(l);
    let c = core_of(l).and_then(|c| c.rt_class(id));
    l.push_number(c.map_or(0.0, |c| f64::from(c.cast_signed())));
    1
});

lua_cfunction!(fn co_parent(l) {
    let id = thread_id_param(l);
    let p = core_of(l).map_or(-1, |c| c.rt_parent_id(id));
    l.push_number(f64::from(p));
    1
});

/// `Lua5ThreadLib::OpenLib`: overwrite fields of the existing `coroutine` table.
fn thread_lib_open(l: LuaState) -> bool {
    let top = l.top();
    l.push_cstr(c"coroutine");
    l.get_table(LUA_GLOBALSINDEX);
    let ok = l.type_of(-1) == LUA_TTABLE;
    if ok {
        let funcs: [(&CStr, lua_CFunction); 9] = [
            (c"resume", co_resume),
            (c"create", co_create),
            (c"wrap", co_wrap),
            (c"destroy", co_destroy),
            (c"valid", co_valid),
            (c"id", co_id),
            (c"status", co_status),
            (c"class", co_class),
            (c"parent", co_parent),
        ];
        for (name, f) in funcs {
            l.push_cstr(name);
            l.push_cclosure(f, 0);
            l.set_table(-3);
        }
    }
    l.set_top(top);
    ok
}

// ---------------------------------------------------------------------------
// Lua5

/// Lua5: the main Lua state plus the thread registry.
pub struct Lua5 {
    core: Box<Core>,
}

impl Default for Lua5 {
    fn default() -> Self {
        Self::new()
    }
}

impl Lua5 {
    /// Constructor. The default thread class (`724046071`) is registered.
    pub fn new() -> Self {
        let core = Box::new(Core {
            vm: RefCell::new(None),
            main_l: Cell::new(None),
            main: Box::new(ThreadObj::new()),
            reg: RefCell::new(Registry::default()),
            reporter: RefCell::new(Some(default_error_reporter())),
            classes: RefCell::new(HashSet::from_iter([ids::CLSID_GZLUA5_THREAD])),
        });
        Self { core }
    }

    /// Makes another thread class CLSID creatable (COM registration).
    pub fn register_thread_class(&self, clsid: u32) {
        self.core.classes.borrow_mut().insert(clsid);
    }

    /// The main state (null before `open` and after `close`).
    pub fn state(&self) -> *mut lua_State {
        self.core.main_l.get().map_or(ptr::null_mut(), LuaState::as_ptr)
    }

    /// The main state as a handle, `None` before `open` and after `close`.
    pub fn main_state(&self) -> Option<LuaState> {
        self.core.main_l.get()
    }

    /// Opens the Lua state with the given library `flags`.
    pub fn open(&mut self, flags: i32) -> bool {
        if self.core.main_l.get().is_some() {
            return false;
        }
        let Some(vm) = LuaVm::open() else { return false };
        let l = vm.state();
        *self.core.vm.borrow_mut() = Some(vm);
        self.core.main_l.set(Some(l));
        if !self.core.rt_init(l) {
            return false;
        }
        l.open_base();
        if flags & OPEN_IO != 0 {
            l.open_io();
        }
        if flags & OPEN_STRING != 0 {
            l.open_string();
        }
        if flags & OPEN_MATH != 0 {
            l.open_math();
        }
        if flags & OPEN_DEBUG != 0 {
            l.open_debug();
        }
        if flags & OPEN_TABLE != 0 {
            l.open_table();
        }
        if flags & OPEN_COMPAT_LUA4 != 0 {
            super::compat::open_lib(&self.main_thread());
        }
        thread_lib_open(l);
        l.set_top(0);
        true
    }

    /// Closes the Lua state.
    pub fn close(&mut self) -> bool {
        if self.core.main_l.get().is_none() {
            return true;
        }
        self.core.rt_shutdown();
        // lua_close: the VM is dropped with its last handle cleared first.
        self.core.main_l.set(None);
        drop(self.core.vm.borrow_mut().take());
        true
    }

    /// The main state as a thread (`Lua5` is-a `Lua5Thread`).
    pub fn main_thread(&self) -> Thread {
        Thread { obj: &raw const *self.core.main }
    }

    /// Creates a thread, returning its id or -1.
    /// The new thread's function is the value below the top of the main stack (the registry moves two values: the function and the new thread).
    pub fn create_thread(&self, flags: u32, class: u32) -> i32 {
        match self.main_state() {
            Some(l) => self.core.rt_create_thread(l, flags, class),
            // lua_newthread(NULL): the original crashes; there is no state to create on.
            None => panic!("cGZLua5::CreateThread before Open"),
        }
    }

    /// Returns the thread with the given `id`, if any.
    pub fn get_thread(&self, id: i32) -> Option<Thread> {
        let l = self.core.rt_context(id)?;
        let t = slot(l);
        if t.is_null() { None } else { Some(Thread { obj: t }) }
    }

    /// Destroys the thread with the given `id`. Called from the main state.
    pub fn destroy_thread(&self, id: i32) -> bool {
        self.core.rt_destroy_thread(self.main_state(), id)
    }

    /// Registry status of a thread id (-1 unknown, 0 dead, 1 suspended, 2 running).
    pub fn thread_status(&self, id: i32) -> i32 {
        self.core.rt_status(id)
    }

    /// Resumes the thread with the given `id` and `nargs` arguments. When `keep_results` is false the results are popped. Returns `(ok, nresults)`.
    pub fn resume_thread(&self, id: i32, nargs: i32, keep_results: bool) -> (bool, i32) {
        let l = self.main_state().expect("cGZLua5::ResumeThread before Open");
        let before = l.top();
        let st = self.core.rt_resume(l, id, nargs);
        if st != 0 {
            let rep = self.core.reporter.borrow().clone();
            if let Some(rep) = rep {
                let tid = self.core.rt_context(id).and_then(thread_of).map(|t| t.st.borrow().id);
                let msg = to_str(l, -1);
                rep(tid, st, msg.as_deref().unwrap_or("<unknown description>"));
            }
        }
        let after = l.top();
        let n = nargs - before + after;
        if !keep_results {
            l.set_top(!n);
        }
        (st == 0, n)
    }

    pub fn gc_count(&self) -> i32 {
        self.main_state().expect("cGZLua5::GetGCCount before Open").gc_count()
    }
    pub fn gc_threshold(&self) -> i32 {
        self.main_state().expect("cGZLua5::GetGCThreshold before Open").gc_threshold()
    }
    pub fn set_gc_threshold(&self, n: i32) {
        self.main_state().expect("cGZLua5::SetGCThreshold before Open").set_gc_threshold(n);
    }

    /// Installs `rep` if one is given or `use_default_if_none` is false; otherwise installs the default reporter.
    pub fn set_error_reporter(&self, rep: Option<ErrorReporter>, use_default_if_none: bool) {
        let r = if rep.is_some() || !use_default_if_none { rep } else { Some(default_error_reporter()) };
        *self.core.reporter.borrow_mut() = r;
    }

    pub fn error_reporter(&self) -> Option<ErrorReporter> {
        self.core.reporter.borrow().clone()
    }

    /// Registry ids in the original `unordered_map` node order: the order in
    /// which `Close()` (`cThreadRegistry::Shutdown`) destroys them (a parented
    /// thread is destroyed earlier, with its parent, when the parent comes first).
    pub fn shutdown_order(&self) -> Vec<i32> {
        self.core.rt_shutdown_order()
    }

    /// Ids currently in the registry (sorted).
    pub fn thread_ids(&self) -> Vec<i32> {
        // order-free: sorted (unique ids) right below
        let mut v: Vec<i32> = self.core.reg.borrow().threads.keys().copied().collect();
        v.sort_unstable();
        v
    }
}

impl Drop for Lua5 {
    fn drop(&mut self) {
        self.close();
    }
}

// ---------------------------------------------------------------------------
// Lua5Thread handle

/// A non-owning handle to a Lua5Thread (valid while the thread exists).
#[derive(Clone, Copy)]
pub struct Thread {
    obj: *const ThreadObj,
}

impl Thread {
    /// The Lua5Thread stored at `L[-1]` (the per-state user slot), or `None` when the state has
    /// no thread attached.
    ///
    /// # Safety
    /// `l` must be a live state created by this crate.
    pub unsafe fn from_state(l: *mut lua_State) -> Option<Thread> {
        // SAFETY: the caller vouches for a live state.
        let l = unsafe { LuaState::from_raw_opt(l) }?;
        let t = slot(l);
        if t.is_null() { None } else { Some(Thread { obj: t }) }
    }
    /// The thread of a state handle.
    pub fn of(l: LuaState) -> Option<Thread> {
        let t = slot(l);
        if t.is_null() { None } else { Some(Thread { obj: t }) }
    }
    fn o(&self) -> &ThreadObj {
        // SAFETY: a handle is valid while the thread exists (see the type docs): the object is
        // kept alive by the registry and its slot is cleared before it is dropped.
        unsafe { &*self.obj }
    }
    pub fn as_ptr(&self) -> *const c_void {
        self.obj.cast::<c_void>()
    }
    /// The raw context (null once destroyed).
    pub fn context(&self) -> *mut lua_State {
        self.o().context.get().map_or(ptr::null_mut(), LuaState::as_ptr)
    }
    /// The context as a handle, `None` once the thread is destroyed.
    pub fn state(&self) -> Option<LuaState> {
        self.o().context.get()
    }
    /// The context for the thin wrappers below: calling them on a destroyed thread is the
    /// original's NULL dereference.
    fn l(self) -> LuaState {
        self.o().context.get().expect("cGZLua5Thread used after Destroy (the original dereferences NULL)")
    }
    pub fn id(&self) -> i32 {
        self.o().st.borrow().id
    }
    pub fn user_context(&self) -> usize {
        self.o().st.borrow().user_context
    }
    pub fn set_user_context(&self, v: usize) {
        self.o().st.borrow_mut().user_context = v;
    }
    fn owner(&self) -> Option<&Core> {
        owner_of(self.o())
    }
    fn reporter(self) -> Option<ErrorReporter> {
        self.owner().and_then(|c| c.reporter.borrow().clone())
    }

    /// `IsValid`: `context != 0 && context[-1] == this && id != -1`.
    pub fn is_valid(&self) -> bool {
        self.state().is_some_and(|l| slot(l) == self.obj) && self.id() != -1
    }
    /// `Status()`.
    pub fn status(&self) -> i32 {
        let Some(l) = self.state() else { return -1 };
        if self.id() == -1 {
            return -1;
        }
        match core_of(l) {
            Some(c) => c.rt_status(self.id()),
            None => -1,
        }
    }
    /// `Destroy()` (caller = the thread itself).
    pub fn destroy(&self) -> bool {
        let Some(l) = self.state() else { return false };
        match core_of(l) {
            Some(c) => c.rt_destroy_thread(Some(l), self.id()),
            None => false,
        }
    }

    // -- thin wrappers (1:1 with the lua_* call on `context`) --
    pub fn get_top(&self) -> i32 {
        self.l().top()
    }
    pub fn set_top(&self, i: i32) {
        settop_clamped(self.l(), i);
    }
    pub fn pop(&self, n: i32) {
        settop_clamped(self.l(), !n);
    }
    pub fn push_value(&self, i: i32) {
        self.l().push_value(i);
    }
    pub fn insert(&self, i: i32) {
        self.l().insert(i);
    }
    pub fn remove(&self, i: i32) {
        self.l().remove(i);
    }
    pub fn type_of(&self, i: i32) -> i32 {
        self.l().type_of(i)
    }
    pub fn is_string(&self, i: i32) -> bool {
        self.l().is_string(i)
    }
    pub fn is_number(&self, i: i32) -> bool {
        self.l().is_number(i)
    }
    pub fn is_none_or_nil(&self, i: i32) -> bool {
        self.type_of(i) <= 0
    }
    pub fn to_number(&self, i: i32) -> f64 {
        self.l().to_number(i)
    }
    /// `ToUint32` = `(long)double`, truncated to 32 bits.
    pub fn to_uint32(&self, i: i32) -> u32 {
        d2l(self.to_number(i)).trunc::<u32>()
    }
    /// `ToSint32` = `(int)double`.
    pub fn to_sint32(&self, i: i32) -> i32 {
        d2i(self.to_number(i))
    }
    pub fn to_boolean(&self, i: i32) -> bool {
        self.l().to_boolean(i)
    }
    pub fn to_string(&self, i: i32) -> Option<String> {
        to_str(self.l(), i)
    }
    pub fn push_nil(&self) {
        self.l().push_nil();
    }
    pub fn push_number(&self, n: f64) {
        self.l().push_number(n);
    }
    /// `PushString(const char*)` = `lua_pushstring`: the text up to the first NUL.
    pub fn push_string(&self, s: &str) {
        self.l().push_str(s);
    }
    /// `PushLString(p, n)` = `lua_pushlstring` (embedded NULs kept).
    pub fn push_lstring(&self, s: &[u8]) {
        self.l().push_bytes(s);
    }
    pub fn push_boolean(&self, b: bool) {
        self.l().push_boolean(b);
    }
    pub fn push_light_user_data(&self, p: *mut c_void) {
        self.l().push_light_userdata(p);
    }
    pub fn push_new_table(&self) {
        self.l().new_table();
    }
    pub fn push_cclosure(&self, f: lua_CFunction, n: i32) {
        self.l().push_cclosure(f, n);
    }
    pub fn get_table(&self, i: i32) {
        self.l().get_table(i);
    }
    pub fn set_table(&self, i: i32) {
        self.l().set_table(i);
    }
    pub fn raw_get(&self, i: i32) {
        self.l().raw_get(i);
    }
    pub fn raw_set(&self, i: i32) {
        self.l().raw_set(i);
    }
    pub fn set_meta_table(&self, i: i32) -> i32 {
        self.l().set_metatable(i)
    }
    /// `GetUpValueIndex(i)` = `-10001 - i`.
    pub fn up_value_index(&self, i: i32) -> i32 {
        lua_upvalueindex(i)
    }
    /// `GetGlobal(name)`: pushstring + `gettable(GLOBALS)`.
    pub fn get_global(&self, name: &str) {
        let l = self.l();
        push_str(l, c_prefix_str(name));
        l.get_table(LUA_GLOBALSINDEX);
    }
    /// `SetGlobal(name)`: pushstring, insert(-2), `settable(GLOBALS)`.
    pub fn set_global(&self, name: &str) {
        let l = self.l();
        push_str(l, c_prefix_str(name));
        l.insert(-2);
        l.set_table(LUA_GLOBALSINDEX);
    }
    /// `Register(f, name)`.
    pub fn register(&self, f: lua_CFunction, name: &str) {
        let l = self.l();
        push_str(l, c_prefix_str(name));
        l.push_cclosure(f, 0);
        l.set_table(LUA_GLOBALSINDEX);
    }
    /// `Pause(n)` = `lua_yield(context, n)`.
    pub fn pause(&self, n: i32) -> i32 {
        self.l().yield_(n)
    }

    // The remaining thread wrappers map one-to-one onto the Lua API.
    // `replace(i)` is `lua_replace`.
    pub fn replace(&self, i: i32) {
        self.l().replace(i);
    }
    /// `Move(to, n)` = `lua_xmove(context, to, n)`.
    // `to` is turned into a `LuaState` handle that is only used on the live state the interface guarantees.
    #[allow(clippy::not_unsafe_ptr_arg_deref)]
    pub fn move_to(&self, to: *mut lua_State, n: i32) {
        // SAFETY: `to` is a live state of the same VM, as the interface requires.
        let to = unsafe { LuaState::from_raw(to) };
        self.l().xmove(to, n);
    }
    /// `GrowStack(n)` = `lua_checkstack != 0`.
    pub fn grow_stack(&self, n: i32) -> bool {
        self.l().check_stack(n)
    }
    /// `TypeName(t)` = `lua_typename`.
    pub fn type_name(&self, t: i32) -> &'static str {
        self.l().type_name(t)
    }
    pub fn is_cfunction(&self, i: i32) -> bool {
        self.l().is_cfunction(i)
    }
    /// `IsFunction` = type 6.
    pub fn is_function(&self, i: i32) -> bool {
        self.type_of(i) == LUA_TFUNCTION
    }
    /// `IsTable` = type 5.
    pub fn is_table(&self, i: i32) -> bool {
        self.type_of(i) == LUA_TTABLE
    }
    /// `IsUserData` = `lua_isuserdata` (full or light).
    pub fn is_user_data(&self, i: i32) -> bool {
        self.l().is_userdata(i)
    }
    /// `IsLightUserData` = type 2.
    pub fn is_light_user_data(&self, i: i32) -> bool {
        self.type_of(i) == LUA_TLIGHTUSERDATA
    }
    /// `IsBoolean` = type 1.
    pub fn is_boolean(&self, i: i32) -> bool {
        self.type_of(i) == LUA_TBOOLEAN
    }
    /// `IsNil` = type 0.
    pub fn is_nil(&self, i: i32) -> bool {
        self.type_of(i) == LUA_TNIL
    }
    /// `IsNone` = type -1.
    pub fn is_none(&self, i: i32) -> bool {
        self.type_of(i) == LUA_TNONE
    }
    pub fn equal(&self, a: i32, b: i32) -> bool {
        self.l().equal(a, b)
    }
    pub fn raw_equal(&self, a: i32, b: i32) -> bool {
        self.l().raw_equal(a, b)
    }
    pub fn less_than(&self, a: i32, b: i32) -> bool {
        self.l().less_than(a, b)
    }
    /// `Strlen(i)` = `lua_strlen`.
    pub fn strlen(&self, i: i32) -> usize {
        self.l().str_len(i)
    }
    /// `ToString` as raw bytes (`lua_tostring` + `lua_strlen`).
    pub fn to_bytes(&self, i: i32) -> Option<Vec<u8>> {
        self.l().to_bytes(i)
    }
    pub fn to_cfunction(&self, i: i32) -> Option<lua_CFunction> {
        self.l().to_cfunction(i)
    }
    pub fn to_user_data(&self, i: i32) -> *mut c_void {
        self.l().to_userdata(i)
    }
    pub fn to_thread(&self, i: i32) -> *mut lua_State {
        self.l().to_thread(i).map_or(ptr::null_mut(), LuaState::as_ptr)
    }
    /// `PushNewUserData(n)` = `lua_newuserdata`.
    pub fn push_new_user_data(&self, n: i32) -> *mut c_void {
        self.l().new_userdata(n.wrap::<usize>())
    }
    pub fn raw_get_i(&self, i: i32, n: i32) {
        self.l().raw_get_i(i, n);
    }
    pub fn raw_set_i(&self, i: i32, n: i32) {
        self.l().raw_set_i(i, n);
    }
    /// `GetFunctionEnvironment(i)` = `lua_getfenv`.
    pub fn get_function_environment(&self, i: i32) {
        self.l().get_fenv(i);
    }
    /// `SetFunctionEnvironment(i)` = `lua_setfenv`.
    pub fn set_function_environment(&self, i: i32) -> i32 {
        self.l().set_fenv(i)
    }
    pub fn get_meta_table(&self, i: i32) -> i32 {
        i32::from(self.l().get_metatable(i))
    }
    /// `GetRegistryTable()` = `pushvalue(-10000)`.
    pub fn get_registry_table(&self) {
        self.l().push_value(LUA_REGISTRYINDEX);
    }
    /// `GetGlobalTable()` = `pushvalue(-10001)`.
    pub fn get_global_table(&self) {
        self.l().push_value(LUA_GLOBALSINDEX);
    }
    /// `Call(nargs, nresults)` = `lua_call` (unprotected).
    pub fn call(&self, nargs: i32, nresults: i32) {
        self.l().call(nargs, nresults);
    }
    /// `Load(reader, data, chunkname)` = `lua_load` (no error report).
    ///
    /// # Safety
    /// `reader` is called with `data` and must follow the `lua_Chunkreader` contract; `data` must
    /// stay valid for the call.
    pub unsafe fn load(&self, reader: lua_Chunkreader, user_data: *mut c_void, name: &str) -> i32 {
        // SAFETY: forwarded from the caller.
        unsafe { self.l().load(reader, user_data, name) }
    }
    /// `Error(msg)`: the message argument is ignored, `lua_error(context)`
    /// raises the value at the top.
    pub fn error(&self, _msg: &str) -> i32 {
        self.l().error()
    }
    pub fn next(&self, i: i32) -> i32 {
        i32::from(self.l().next(i))
    }
    pub fn concat(&self, n: i32) {
        self.l().concat(n);
    }
    /// `Ref()` = `luaL_ref(L, REGISTRY)`.
    pub fn r#ref(&self) -> i32 {
        self.l().registry_ref()
    }
    /// `GetRef(r)` = `lua_rawgeti(L, REGISTRY, r)`.
    pub fn get_ref(&self, r: i32) {
        self.l().raw_get_i(LUA_REGISTRYINDEX, r);
    }
    /// `Unref(r)` = `luaL_unref(L, REGISTRY, r)`.
    pub fn unref(&self, r: i32) {
        self.l().registry_unref(r);
    }

    /// Sandbox rule: a buffer starting with ESC is a precompiled binary chunk, which skips the compiler's checks.
    /// Unless `AVENUE_LUA_IO` is set, such a buffer is refused: an error message is left on the stack and `true` is returned.
    fn refuse_binary_chunk(self, buf: &[u8]) -> bool {
        if buf.first() != Some(&0x1B) || std::env::var_os("AVENUE_LUA_IO").is_some() {
            return false;
        }
        self.l().push_bytes(b"binary chunks are not allowed");
        true
    }

    fn report_load_error(self, status: c_int) {
        if self.type_of(-1) != LUA_TSTRING {
            return;
        }
        let msg = self.to_string(-1).unwrap_or_default();
        if let Some(rep) = self.reporter() {
            rep(Some(self.id()), status, &msg);
        }
    }

    /// `LoadFile(path)` (reports syntax/file errors through the owner).
    pub fn load_file(&self, path: &str) -> i32 {
        let c = c_prefix(path);
        let st = self.l().load_file(&c);
        if st != 0 {
            self.report_load_error(st);
        }
        st
    }
    /// `LoadString(s)` = `luaL_loadbuffer(L, s, strlen(s), s)` (chunk name = source).
    pub fn load_string(&self, s: &str) -> i32 {
        let c = c_prefix(s);
        let st = self.l().load_buffer(c.as_bytes(), &c);
        if st != 0 {
            self.report_load_error(st);
        }
        st
    }
    /// `LoadBuffer(buf, len, name)`.
    pub fn load_buffer(&self, buf: &[u8], name: &str) -> i32 {
        if self.refuse_binary_chunk(buf) {
            self.report_load_error(LUA_ERRSYNTAX);
            return LUA_ERRSYNTAX;
        }
        let n = c_prefix(name);
        let st = self.l().load_buffer(buf, &n);
        if st != 0 {
            self.report_load_error(st);
        }
        st
    }
    /// `DoString(s)` = `lua_dostring` (errors go to `_ALERT`).
    pub fn do_string(&self, s: &str) -> i32 {
        self.l().do_string(&c_prefix(s))
    }
    /// `DoBuffer(buf, len, name)` = `lua_dobuffer`.
    pub fn do_buffer(&self, buf: &[u8], name: &str) -> i32 {
        if self.refuse_binary_chunk(buf) {
            return LUA_ERRSYNTAX;
        }
        self.l().do_buffer(buf, &c_prefix(name))
    }
    /// `DoFile(path)` = `lua_dofile`.
    pub fn do_file(&self, path: &str) -> i32 {
        self.l().do_file(&c_prefix(path))
    }

    /// `CallProtected(nargs, nresults, errfunc, popOnError)`.
    pub fn call_protected(&self, nargs: i32, nresults: i32, errfunc: i32, pop_on_error: bool) -> i32 {
        let l = self.l();
        let rep = self.reporter();
        let st = if errfunc != 0 || rep.is_none() {
            l.pcall(nargs, nresults, errfunc)
        } else {
            let base = l.top() - nargs;
            l.push_bytes(b"_TRACEBACK");
            l.raw_get(LUA_GLOBALSINDEX);
            l.insert(base);
            let st = l.pcall(nargs, nresults, base);
            l.remove(base);
            st
        };
        if st == 0 {
            return st;
        }
        let msg = self.to_string(-1).unwrap_or_default();
        // GetLua()->GetErrorReporter() is read again after the call.
        if let Some(rep) = self.reporter() {
            rep(Some(self.id()), st, &msg);
        }
        if pop_on_error {
            self.pop(1);
        }
        st
    }
}

#[cfg(test)]
mod tests;
