//! The class registry: the factories that make objects from a class ID.
//!
//! Saves, resources and scripts name the classes they need by number. Each crate lists the
//! classes it makes ([`ComClass`]) and the app registers them in the root [`COMDllDirector`];
//! [`COM`] answers a class ID with a new object (or the shared one), and hands out the GUIDs
//! new objects are filed under.
use crate::cast::*;
use crate::object::{DynObj, Object};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

pub type ClsId = u32;

/// Factory function signature matching `COM_Create`* pattern.
/// The original stores these as function pointers keyed by CLSID.
pub type ClassObjectFactory = fn() -> Box<dyn Object>;

/// `COM_Create<Class>` of a class whose object lives in an `Rc` (`Rc::new_cyclic` for its
/// `me: Weak<Self>`): the form a crate's `CLASSES` table lists.
pub type ComCreate = fn() -> std::rc::Rc<dyn Object>;

/// One `AddCls` entry a crate owns (docs/ARCHITECTURE-TARGET.md section 4, "Classes are registered
/// by their crate"): the CLSID and its `GZCOM_Create<Class>`. A crate lists its classes as
/// `pub const CLASSES: &[ComClass]`; the director stores the factory as it is
/// ([`COMDllDirector::add_class_rc`]).
#[derive(Clone, Copy)]
pub struct ComClass {
    pub clsid: ClsId,
    pub create: ComCreate,
}

impl ComClass {
    pub const fn new(clsid: ClsId, create: ComCreate) -> ComClass {
        ComClass { clsid, create }
    }
}

impl std::fmt::Debug for ComClass {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ComClass({:#010x})", self.clsid)
    }
}

/// The object a type-1 entry made: the boxed one of a [`ClassObjectFactory`] or the `Rc` of a
/// [`ComCreate`]. Each path hands it out in the form its caller asks for.
enum Made {
    Boxed(Box<dyn Object>),
    Shared(std::rc::Rc<dyn Object>),
}

impl Made {
    fn into_box(self) -> Box<dyn Object> {
        match self {
            Made::Boxed(b) => b,
            Made::Shared(rc) => Box::new(SharedBox(rc)),
        }
    }
    fn into_rc(self) -> std::rc::Rc<dyn Object> {
        match self {
            Made::Boxed(b) => std::rc::Rc::from(b),
            Made::Shared(rc) => rc,
        }
    }
}

/// An `Rc` object as the box the untyped `GetClassObject` hands out (the callers of
/// [`COM::get_class_object`], a `Box`): every `Object` slot goes to the object. A boxed
/// factory's object moves into an `Rc` to be asked (the interface lookup takes the `Rc`), so the box
/// handed back holds that `Rc` ([`shared_rc`] reads it).
struct SharedBox(Rc<dyn Object>);

/// The `Rc` inside a box the untyped `GetClassObject` handed out (None for any other object).
pub fn shared_rc(obj: &dyn Object) -> Option<Rc<dyn Object>> {
    obj.shared_rc_inside()
}

impl Object for SharedBox {
    fn shared_rc_inside(&self) -> Option<Rc<dyn Object>> {
        Some(self.0.clone())
    }
    fn by_id(self: Rc<Self>, id: u32) -> Option<DynObj> {
        self.0.clone().by_id(id)
    }
    fn count_op(&self, op: crate::refcount::Op) -> u32 {
        self.0.count_op(op)
    }
    fn sync_role(self: Rc<Self>, handle: *const (), want: std::any::TypeId) -> bool {
        self.0.clone().sync_role(handle, want)
    }
}

/// COM's system service ID (`SystemService(-1546809933, 10000000)`).
pub const COM_SERVICE_ID: u32 = (-1_546_809_933i32).cast_unsigned();
pub const COM_SERVICE_PRIORITY: i32 = 10_000_000;
/// IID COM answers in the interface lookup (COM).
pub const IID_IGZCOM: u32 = 1_111_569_165;
/// CLSID that `GetClassObject` hands to the framework's the interface lookup.
pub const CLSID_GZFRAMEWORK: ClsId = 1000;
/// The director ID of the app's root COM director.
pub const COM_DIRECTOR_ID: u32 = (-1_546_987_622i32).cast_unsigned();
/// `COMLibrary` the interface lookup IID.
pub const IID_IGZCOMLIBRARY: u32 = 131_371_566;

/// Julian day of the time reference date; day 0 maps to Julian day 2415386.
const REF_JDAY: u32 = 2_415_386;

/// The `struct tm` fields `GetGuidGenSeconds` reads, in local time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalTime {
    pub sec: u32,
    pub min: u32,
    pub hour: u32,
    pub mday: u32,
    /// 0-based month (`tm_mon`).
    pub mon: u32,
    /// Years since 1900 (`tm_year`).
    pub year: u32,
}

/// Wall clock seen by GUID generation: `time(0)` and `localtime`.
pub trait GuidClock {
    fn now(&self) -> i64;
    fn local(&self, t: i64) -> LocalTime;
    /// Sleeps the current thread for 250 ms.
    fn sleep_quarter_second(&self) {
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

/// The real clock (`localtime_r` / _`localtime64_s`).
pub struct SystemClock;

impl GuidClock for SystemClock {
    fn now(&self) -> i64 {
        // time(0) through the platform clock (crate::clock; fixed in deterministic mode).
        crate::clock::c_time()
    }

    fn local(&self, t: i64) -> LocalTime {
        local_time(t)
    }
}

/// `localtime_r` of `t` (`crate::os::localtime`: _`localtime64_s` on Windows); the epoch's fields when
/// the C library rejects `t`.
fn local_time(t: i64) -> LocalTime {
    let tm = crate::os::localtime(t).unwrap_or_default();
    LocalTime {
        sec: tm.sec.cast_unsigned(),
        min: tm.min.cast_unsigned(),
        hour: tm.hour.cast_unsigned(),
        mday: tm.mday.cast_unsigned(),
        mon: tm.mon.cast_unsigned(),
        year: tm.year.cast_unsigned(),
    }
}

/// Seconds since 1997-02-02 in local time, computed with u32 arithmetic. `today` is the date captured by the date constructor and `now` is the local time read separately.
pub fn guid_gen_seconds(today: LocalTime, now: LocalTime) -> u32 {
    use crate::date::JulianDate;
    let base = JulianDate::new(2, 2, 1997).jday();
    let today = JulianDate::new(today.mon + 1, today.mday, today.year + 1900).jday();
    let date = JulianDate::new(now.mon + 1, now.mday, now.year + 1900).jday();
    let total_secs = if date == 0 {
        0
    } else {
        date.wrapping_sub(REF_JDAY).wrapping_mul(86_400).wrapping_add(now.hour * 3600 + (now.sec + now.min * 60))
    };
    let base_secs = today.wrapping_sub(base).wrapping_mul(86_400);
    let day_secs = total_secs % 86_400;
    let min_rem = day_secs % 3600;
    let hour_secs = total_secs % 3600;
    let sec_of_min = total_secs % 60;
    let sec_rem = hour_secs % 60;
    day_secs
        .wrapping_add(hour_secs)
        .wrapping_add(sec_of_min)
        .wrapping_sub(sec_rem)
        .wrapping_sub(min_rem)
        .wrapping_add(base_secs)
}

struct GuidState {
    rng: crate::random::Random,
    /// fa8: earliest `time(0)` the next `CreateGuid` may run at. The original keeps
    /// it in a 32-bit int and compares it sign-extended with the 64-bit time, so
    /// from 2038-01-19 03:14:07 on it is negative and the calls stop waiting.
    next_time: i32,
}

/// Answers `GetClassObject(CLSID_GZFRAMEWORK, iid)`: the framework's the interface lookup.
/// Shared (`Rc`): `InitializeCOM` hands it to every director, as the original
/// hands them the COM whose `FrameWork()` returns it.
pub type FrameworkLookup = std::rc::Rc<dyn Fn(u32) -> Option<Box<dyn Object>>>;

/// The COM registry as it behaves on macOS.
/// Every module is linked statically, so library loading always fails. The CLSID registry is never filled, and class lookup always uses the fallbacks: CLSID 1000 goes to the framework's the interface lookup, and any other CLSID goes to the app's root COM director, where classes are registered with `register_class` and directors with `add_director`.
pub struct COM {
    /// `GetCOMDllDirector()` (a COMDirector).
    root: COMDllDirector,
    /// f80: the framework, for CLSID 1000.
    framework: Option<FrameworkLookup>,
    /// f60: library paths ever added (a `std::set` ordered by path).
    libraries: std::collections::BTreeSet<String>,
    /// f41.
    initialized: bool,
    guid: std::sync::Mutex<GuidState>,
}

impl Default for COM {
    fn default() -> Self {
        Self::new()
    }
}

impl COM {
    /// The constructor seeds its Random with -1 (time based).
    pub fn new() -> Self {
        Self::with_seed(u32::MAX)
    }

    /// Same as [`COM::new`] with an explicit Random seed.
    pub fn with_seed(seed: u32) -> Self {
        Self {
            root: COMDllDirector::new(),
            framework: None,
            libraries: std::collections::BTreeSet::new(),
            initialized: false,
            guid: std::sync::Mutex::new(GuidState { rng: crate::random::Random::new(seed), next_time: 0 }),
        }
    }

    /// Once initialised, this only answers true. Otherwise it stores the framework (from `GetFramework()`) and calls `initialize_com` on the root director with this COM and the current app path. The root director passes both to every director added so far. This COM counts as initialised only when that call returns true.
    pub fn real_init(&mut self, framework: FrameworkLookup, app_path: &str) -> bool {
        if self.initialized {
            return true;
        }
        self.framework = Some(framework.clone());
        if !self.root.initialize_com(Some(framework), app_path) {
            return false;
        }
        self.initialized = true;
        true
    }

    /// `RealShutdown`: drops the framework pointer (`FreeAllLibraries` has nothing
    /// to free on the Mac).
    pub fn real_shutdown(&mut self) {
        if self.initialized {
            self.framework = None;
            self.initialized = false;
        }
    }

    pub fn is_initialized(&self) -> bool {
        self.initialized
    }

    /// The root director classes are registered in.
    pub fn root_director(&self) -> &COMDllDirector {
        &self.root
    }

    pub fn root_director_mut(&mut self) -> &mut COMDllDirector {
        &mut self.root
    }

    /// Registers a class with the root COM director.
    pub fn register_class(&mut self, clsid: ClsId, factory: ClassObjectFactory) {
        self.root.add_class(clsid, factory);
    }

    /// `AddLibrary`: the first call for a path records it and fails (the library
    /// cannot load); a repeated call finds it in the set and succeeds.
    pub fn add_library(&mut self, path: &str) -> bool {
        !self.libraries.insert(path.to_string())
    }

    /// `EnumerateLibraries`: paths in set order.
    pub fn libraries(&self) -> impl Iterator<Item = &str> {
        self.libraries.iter().map(String::as_str)
    }

    /// `GetClassObject(clsid, iid)`. The CLSID registry is always empty on the
    /// Mac, so: CLSID 1000 → framework the interface lookup, else root director.
    pub fn get_class_object(&self, clsid: ClsId, iid: u32) -> Option<Box<dyn Object>> {
        if clsid == CLSID_GZFRAMEWORK {
            return self.framework.as_ref().and_then(|qi| qi(iid));
        }
        self.root.get_class_object(clsid, iid)
    }

    /// [`get_class_object`](Self::get_class_object) handing out the object's `Rc`: a class of a
    /// crate's `CLASSES` comes as its factory made it; a boxed one moves into an `Rc`. What
    /// `ctx().create` uses.
    pub fn get_class_object_rc(&self, clsid: ClsId, iid: u32) -> Option<std::rc::Rc<dyn Object>> {
        if clsid == CLSID_GZFRAMEWORK {
            return self.framework.as_ref().and_then(|qi| qi(iid)).map(std::rc::Rc::from);
        }
        self.root.get_class_object_rc(clsid, iid)
    }

    /// `CreateGuid`: at most one per second (it sleeps 250 ms until `time(0)`
    /// reaches the stored next time), high 3 bits from Random, low 29 bits
    /// from `GetGuidGenSeconds`.
    pub fn create_guid(&self) -> u32 {
        self.create_guid_with(&SystemClock)
    }

    pub fn create_guid_with(&self, clock: &dyn GuidClock) -> u32 {
        let mut g = self.guid.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        while clock.now() < i64::from(g.next_time) {
            clock.sleep_quarter_second();
        }
        let high = g.rng.random_uint32_uniform(8);
        let secs = guid_gen_seconds(clock.local(clock.now()), clock.local(clock.now()));
        g.next_time = (clock.now().trunc::<i32>()).wrapping_add(1);
        high << 29 | secs & 0x1FFF_FFFF
    }

    /// `CreateGuids(out, count)`: one time read; GUID i is
    /// `(seconds + i / 8) & 0x1FFFFFFF | (i & 7) << 29`, no random bits. The next
    /// GUID may come `(count + 7) / 8` seconds later.
    pub fn create_guids(&self, count: u32) -> Vec<u32> {
        self.create_guids_with(count, &SystemClock)
    }

    pub fn create_guids_with(&self, count: u32, clock: &dyn GuidClock) -> Vec<u32> {
        let mut g = self.guid.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if count == 0 {
            return Vec::new();
        }
        while clock.now() < i64::from(g.next_time) {
            clock.sleep_quarter_second();
        }
        let secs = guid_gen_seconds(clock.local(clock.now()), clock.local(clock.now()));
        let out =
            (0..count).map(|i| ((i >> 3).wrapping_add(secs)) & 0x1FFF_FFFF | i.wrapping_mul(0x2000_0000)).collect();
        g.next_time = (clock.now().trunc::<i32>()).wrapping_add((count.wrapping_add(7) >> 3).cast_signed());
        out
    }
}

/// What is stored with a CLSID when a class is added.
#[derive(Clone)]
enum ClassObjectEntry {
    /// Type 1, `AddCls(clsid, cObject *(*)())`: a new object per call,
    /// asked for the IID.
    Create(ClassObjectFactory),
    /// Type 1 with a `COM_Create<Class>` that returns an `Rc` (a crate's `CLASSES`). The
    /// lookup is the one of `Create`; only the object's container differs.
    CreateRc(ComCreate),
    /// Type 2, `AddCls(clsid, bool (*)(unsigned iid, void **out))`: the function
    /// answers the IID itself (COMDllGenericClassFactoryT<T>`::CreateInstance`).
    Getter(ClassObjectGetter),
    /// Type 1 whose factory is kept in a crate's own typed class registry (`Window`'s
    /// `av_win::com`): the function gets the CLSID, creates the object there and answers the IID
    /// as a type 1 entry does (a new object per call, asked for the IID).
    Forward(ClassObjectForward),
}

/// The factory of a [`COMDllDirector::add_class_forward`] entry: `(clsid, iid) -> object`, `None` when the class does not answer.
/// Unlike the original game, `Window`'s factories return the typed `WinObject`, not an `Object` pointer, and `Window`'s windows create each other through `Window`'s own registry. This entry puts the same CLSIDs in COM's director tree so that `get_class_object` and `enum_class_objects` can see
/// them.
pub type ClassObjectForward = fn(ClsId, u32) -> Option<Box<dyn Object>>;

/// Type 2 `AddCls` entry: the function answers the IID itself. `None` when the class does not
/// answer the IID; `Some(None)` when it reports success without handing out an object, as the
/// original allows; `Some(Some(obj))` otherwise.
pub type ClassObjectGetter = fn(u32) -> Option<Option<Box<dyn Object>>>;

/// The node order of libc++'s `std::unordered_map<unsigned, std::pair<void (*)(), int>>`
/// (f68 of COMDllDirector), which `EnumClassObjects` walks from the first node
/// (f78). `std::hash<unsigned>` is the identity; `max_load_factor` 1.
///
/// Only what `AddCls` and the walk need: unique insertion (`__node_insert_unique`,
/// the growth rule `max(2 * bc + !is_hash_power2(bc), ceil((size + 1) / mlf))`
/// rounded up to a prime unless it is a power of two, and `__rehash`, which
/// splices each node after the first node of its new bucket).
struct LibcxxHashMap<V> {
    /// (key, value, next node).
    nodes: Vec<(u32, V, Option<usize>)>,
    /// `__p1_.__next_`.
    first: Option<usize>,
    /// Bucket -> the node before the bucket's first node (`None` in the slot:
    /// empty bucket; `Some(None)`: the before-begin node).
    // `None` is an empty bucket and `Some(None)` the before-begin node: the two states are distinct.
    #[allow(clippy::option_option)]
    buckets: Vec<Option<Option<usize>>>,
}

impl<V> LibcxxHashMap<V> {
    fn new() -> Self {
        Self { nodes: Vec::new(), first: None, buckets: Vec::new() }
    }

    fn constrain(h: u32, bc: usize) -> usize {
        let h = h as usize;
        if bc.is_power_of_two() {
            h & (bc - 1)
        } else if h < bc {
            h
        } else {
            h % bc
        }
    }

    // Both searches end: the prime test stops at the square root and a prime always exists above `n`.
    #[allow(clippy::maybe_infinite_iter)]
    fn next_prime(n: usize) -> usize {
        let is_prime = |n: usize| n >= 2 && (2..).take_while(|d| d * d <= n).all(|d| !n.is_multiple_of(d));
        (n..).find(|&n| is_prime(n)).unwrap_or(n)
    }

    fn next(&self, at: Option<usize>) -> Option<usize> {
        match at {
            None => self.first,
            Some(i) => self.nodes[i].2,
        }
    }

    fn set_next(&mut self, at: Option<usize>, to: Option<usize>) {
        match at {
            None => self.first = to,
            Some(i) => self.nodes[i].2 = to,
        }
    }

    fn get(&self, key: u32) -> Option<&V> {
        let bc = self.buckets.len();
        if bc == 0 {
            return None;
        }
        let b = Self::constrain(key, bc);
        let mut at = self.next(self.buckets[b]?);
        while let Some(i) = at {
            let k = self.nodes[i].0;
            if k == key {
                return Some(&self.nodes[i].1);
            }
            if Self::constrain(k, bc) != b {
                return None;
            }
            at = self.nodes[i].2;
        }
        None
    }

    /// `rehash(n)` as `__node_insert_unique` calls it (it only grows here).
    fn rehash(&mut self, n: usize) {
        let n = if n == 1 {
            2
        } else if n & (n - 1) != 0 {
            Self::next_prime(n)
        } else {
            n
        };
        if n > self.buckets.len() {
            self.rehash_to(n);
        }
    }

    /// `__rehash(nbc)`.
    fn rehash_to(&mut self, nbc: usize) {
        self.buckets = vec![None; nbc];
        let Some(mut cp) = self.first else { return };
        let mut phash = Self::constrain(self.nodes[cp].0, nbc);
        self.buckets[phash] = Some(None);
        let mut pp = cp;
        while let Some(c) = self.nodes[pp].2 {
            cp = c;
            let chash = Self::constrain(self.nodes[cp].0, nbc);
            if chash == phash {
                pp = cp;
            } else if self.buckets[chash].is_none() {
                self.buckets[chash] = Some(Some(pp));
                pp = cp;
                phash = chash;
            } else {
                // Keys are unique: the run of equal keys is the node alone.
                let before = self.buckets[chash].unwrap();
                self.nodes[pp].2 = self.nodes[cp].2;
                let after = self.next(before);
                self.nodes[cp].2 = after;
                self.set_next(before, Some(cp));
            }
        }
    }

    /// `emplace`: false (and nothing changes) when the key is there.
    fn insert(&mut self, key: u32, value: V) -> bool {
        if self.get(key).is_some() {
            return false;
        }
        let bc = self.buckets.len();
        let size = self.nodes.len();
        if size + 1 > bc || bc == 0 {
            let pow2 = bc > 2 && bc.is_power_of_two();
            self.rehash((2 * bc + usize::from(!pow2)).max(size + 1));
        }
        let bc = self.buckets.len();
        let b = Self::constrain(key, bc);
        let nd = self.nodes.len();
        match self.buckets[b] {
            None => {
                self.nodes.push((key, value, self.first));
                self.first = Some(nd);
                self.buckets[b] = Some(None);
                if let Some(n) = self.nodes[nd].2 {
                    let nb = Self::constrain(self.nodes[n].0, bc);
                    self.buckets[nb] = Some(Some(nd));
                }
            }
            Some(pn) => {
                let after = self.next(pn);
                self.nodes.push((key, value, after));
                self.set_next(pn, Some(nd));
            }
        }
        true
    }

    /// Node order, from the first node.
    fn iter(&self) -> impl Iterator<Item = (u32, &V)> {
        let mut at = self.first;
        std::iter::from_fn(move || {
            let i = at?;
            at = self.nodes[i].2;
            Some((self.nodes[i].0, &self.nodes[i].1))
        })
    }
}

/// What `InitializeCOM` stores: the COM (f40) and its framework (f48).
#[derive(Clone)]
struct ComLink {
    framework: Option<FrameworkLookup>,
}

/// COMDllDirector — base class for DLL directors that register
/// class factories with the COM system.
/// Each game module has one of these.
pub struct COMDllDirector {
    ref_count: AtomicU32,
    /// f18: the path `InitializeCOM` received.
    library_path: std::cell::RefCell<String>,
    /// f40/f48, set by `InitializeCOM`.
    com: std::cell::RefCell<Option<ComLink>>,
    /// f50: the vector `AddDirector` fills. A director can be listed by several
    /// parents (and more than once), as in the original.
    child_directors: Vec<std::rc::Rc<COMDllDirector>>,
    /// f68: CLSID -> (function, type).
    class_factories: LibcxxHashMap<ClassObjectEntry>,
}

impl Default for COMDllDirector {
    fn default() -> Self {
        Self::new()
    }
}

impl COMDllDirector {
    pub fn new() -> Self {
        Self {
            ref_count: AtomicU32::new(0),
            library_path: std::cell::RefCell::new(String::new()),
            com: std::cell::RefCell::new(None),
            child_directors: Vec::new(),
            class_factories: LibcxxHashMap::new(),
        }
    }

    /// Initialises the directors with a COM interface and a path. The framework is the interface returned by the COM's `FrameWork()`. Stores both and the path, then passes the same two to every child director in list order.
    /// Always returns true. Failure happens only for a null COM interface, which is handled by [`Self::initialize_com_null`].
    #[allow(
        clippy::needless_pass_by_value,
        reason = "the public signature takes the lookup by value and tests pass it that way"
    )]
    pub fn initialize_com(&self, framework: Option<FrameworkLookup>, path: &str) -> bool {
        *self.com.borrow_mut() = Some(ComLink { framework: framework.clone() });
        *self.library_path.borrow_mut() = path.to_string();
        for child in &self.child_directors {
            child.initialize_com(framework.clone(), path);
        }
        true
    }

    /// `InitializeCOM(NULL, path)`: false, nothing changes.
    pub fn initialize_com_null(&self) -> bool {
        false
    }

    /// `COM()` is not null: `InitializeCOM` ran.
    pub fn has_com(&self) -> bool {
        self.com.borrow().is_some()
    }

    /// `FrameWork()` (f48): what the COM's `FrameWork()` returned.
    pub fn framework(&self) -> Option<FrameworkLookup> {
        self.com.borrow().as_ref().and_then(|c| c.framework.clone())
    }

    /// `GetLibraryPath`.
    pub fn library_path(&self) -> String {
        self.library_path.borrow().clone()
    }

    /// Adds a child director. First the child is initialised with this COM and the path (a no-op while this director has no COM interface). Then the child's own children are added to this director, each through this same method, and then the child itself.
    /// A grandchild is therefore reached once per path leading to it. That only shows when its object refuses the IID (the factory then runs once per path) and in `enum_class_objects`.
    pub fn add_director(&mut self, child: COMDllDirector) {
        self.add_shared_director(std::rc::Rc::new(child));
    }

    /// `AddDirector` with a director the caller keeps a reference to.
    pub fn add_shared_director(&mut self, child: std::rc::Rc<COMDllDirector>) {
        let link = self.com.borrow().clone();
        if let Some(link) = link {
            child.initialize_com(link.framework, &self.library_path());
        }
        for grandchild in child.child_directors.clone() {
            self.add_shared_director(grandchild);
        }
        self.child_directors.push(child);
    }

    /// `AddCls(clsid, cObject *(*)())` (type 1): a CLSID this director
    /// already has keeps its first entry, of either type.
    pub fn add_class(&mut self, clsid: ClsId, factory: ClassObjectFactory) {
        self.class_factories.insert(clsid, ClassObjectEntry::Create(factory));
    }

    /// `AddCls(clsid, cObject *(*)())` (type 1) with a factory that returns an `Rc` (a
    /// crate's `CLASSES`, [`ComClass`]): the first-entry rule of [`add_class`](Self::add_class).
    pub fn add_class_rc(&mut self, clsid: ClsId, factory: ComCreate) {
        self.class_factories.insert(clsid, ClassObjectEntry::CreateRc(factory));
    }

    /// [`add_class_rc`](Self::add_class_rc) for every entry of a crate's `CLASSES`, in order.
    pub fn add_classes(&mut self, classes: &[ComClass]) {
        for c in classes {
            self.add_class_rc(c.clsid, c.create);
        }
    }

    /// `AddCls(clsid, cObject *(*)())` (type 1) of a class kept in a crate's own typed
    /// registry ([`ClassObjectForward`]): the first-entry rule of [`add_class`](Self::add_class).
    pub fn add_class_forward(&mut self, clsid: ClsId, forward: ClassObjectForward) {
        self.class_factories.insert(clsid, ClassObjectEntry::Forward(forward));
    }

    /// Registers a class served by a getter function (type 2). Lookups return whatever the getter returns.
    pub fn add_class_getter(&mut self, clsid: ClsId, getter: ClassObjectGetter) {
        self.class_factories.insert(clsid, ClassObjectEntry::Getter(getter));
    }

    /// Looks up a class object: the children first, then this director's own entry.
    /// Type 1 creates the object and asks it for the IID. If it refuses, the object gets an `AddRef` and a Release (which frees it) and the answer is `None`. Type 2 returns whatever the getter returns.
    pub fn get_class_object(&self, clsid: ClsId, iid: u32) -> Option<Box<dyn Object>> {
        self.find_class_object(clsid, iid).flatten()
    }

    /// [`get_class_object`](Self::get_class_object) handing out the object's `Rc` (the same
    /// lookup; a boxed object moves into an `Rc`).
    pub fn get_class_object_rc(&self, clsid: ClsId, iid: u32) -> Option<std::rc::Rc<dyn Object>> {
        let mut out = None;
        if self.lookup(clsid, iid, &mut out) { out.map(Made::into_rc) } else { None }
    }

    /// Looks up `clsid` and keeps "found" apart from "has an object": `None` when no director
    /// on the way answers, `Some(None)` when one answers without an object (a getter that
    /// reports success but hands nothing out), `Some(Some(obj))` otherwise.
    pub fn find_class_object(&self, clsid: ClsId, iid: u32) -> Option<Option<Box<dyn Object>>> {
        let mut made = None;
        let found = self.lookup(clsid, iid, &mut made);
        found.then(|| made.map(Made::into_box))
    }

    /// The lookup behind [`get_class_object`], over either container the object may come from.
    fn lookup(&self, clsid: ClsId, iid: u32, out: &mut Option<Made>) -> bool {
        for child in &self.child_directors {
            if child.lookup(clsid, iid, out) {
                return true;
            }
        }
        let Some(entry) = self.class_factories.get(clsid) else { return false };
        let made = match entry {
            ClassObjectEntry::Create(f) => Made::Boxed(f()),
            ClassObjectEntry::CreateRc(f) => Made::Shared(f()),
            ClassObjectEntry::Getter(getter) => {
                let Some(answer) = getter(iid) else { return false };
                if let Some(b) = answer {
                    *out = Some(Made::Boxed(b));
                }
                return true;
            }
            ClassObjectEntry::Forward(forward) => {
                let Some(b) = forward(clsid, iid) else { return false };
                *out = Some(Made::Boxed(b));
                return true;
            }
        };
        // The interface lookup with its AddRef, asked on the object's `Rc` (a boxed object moves
        // into one). Only a counted class's RefCount sees the AddRef; on the others it answers 1.
        let rc = made.into_rc();
        let found = rc.clone().by_id(iid).is_some();
        if found {
            crate::refcount::add_ref(&*rc); // Takes a reference on the object.
            *out = Some(Made::Shared(rc));
            true
        } else {
            // A refusal: an AddRef and a Release, which frees the object. On a counted class the Release runs its last-release action; elsewhere dropping the `Rc` frees it.
            crate::refcount::add_ref(&*rc); // Takes a reference on the object.
            crate::refcount::release(&*rc); // Releases the reference.
            false
        }
    }

    /// Enumerates class objects. Every child director is enumerated first, in list order. Then the callback is called with each of this director's CLSIDs and 0, in the internal node order of its hash map.
    pub fn enum_class_objects(&self, callback: &mut dyn FnMut(ClsId, u32)) {
        for child in &self.child_directors {
            child.enum_class_objects(callback);
        }
        for (clsid, _) in self.class_factories.iter() {
            callback(clsid, 0);
        }
    }

    /// `CanUnloadNow`, as the binary has it: true when the director's own
    /// reference count is not zero, otherwise true unless a child says no. The
    /// children answer by the same rule, so the base class never says no.
    pub fn can_unload_now(&self) -> bool {
        if self.ref_count.load(Ordering::Relaxed) != 0 {
            return true;
        }
        self.child_directors.iter().all(|d| d.can_unload_now())
    }

    /// `AddRef` (the count `CanUnloadNow` reads).
    pub fn add_ref(&self) -> u32 {
        self.ref_count.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// `RemoveRef`: stays at 0.
    pub fn remove_ref(&self) -> u32 {
        let count = self.ref_count.load(Ordering::Relaxed);
        if count == 0 {
            return 0;
        }
        self.ref_count.store(count - 1, Ordering::Relaxed);
        count - 1
    }
}

/// The persistent resource base. It holds the reference count at offset 0x8 of a 0x20-byte layout. The resource key at offset 0x10 stays with the owner, which has the key type.
/// Embedded as a base by the resource classes (for example the property resource, at offset 0x30).
#[derive(Debug, Default)]
pub struct PersistResource {
    /// The count of references held to this resource, updated atomically.
    ref_count: AtomicU32,
}

impl PersistResource {
    /// Starts the reference count at 0.
    pub fn new() -> Self {
        Self { ref_count: AtomicU32::new(0) }
    }

    /// Atomically adds 1 to the count and returns the new count.
    pub fn add_ref(&self) -> u32 {
        self.ref_count.fetch_add(1, Ordering::SeqCst).wrapping_add(1)
    }

    /// Atomically subtracts 1 from the count. A non-zero new count is returned as is; a count of 0 wraps to 0xFFFFFFFF.
    /// Reaching 0 is where the object would be deleted: the deleting destructor (virtual slot 13, at offset 0x68) would run and 0 would be returned. Here the owner's `Rc` frees the object, so reaching 0 only returns 0.
    pub fn release(&self) -> u32 {
        let v = self.ref_count.fetch_sub(1, Ordering::SeqCst).wrapping_sub(1);
        if v != 0 {
            return v;
        }
        0
    }

    /// Returns the reference count.
    pub fn ref_count(&self) -> u32 {
        self.ref_count.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests;
