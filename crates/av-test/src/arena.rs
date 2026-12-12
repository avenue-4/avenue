//! Pointer order equals allocation order in deterministic mode.
//! Several containers are ordered by object address (the simulator's agent set, compared by message-target pointer; lot and developer sets and maps; see [`POINTER_ORDERED`]), so with the system heap the order of agents and lots changes between runs. Deterministic mode serves every allocation from a bump arena whose addresses only grow and are never reused, so pointer order equals allocation order.
//! The port keys the same containers by `Rc` address (`framework::libcxx::ByAddress`, a `BTreeMap<usize, _>` of `Rc::as_ptr`), so it gets the same rule: this global allocator serves every allocation of the game thread from a bump arena at a fixed address, so address hashes (libc++ `std::hash<T*>` in `framework::libcxx::UnorderedMap`) repeat too, once [`enter_game_thread`] turns it on for that thread. Other threads, and every thread before that, use the system heap.
//! Freed arena memory is never reused. A page whose blocks are all freed, and that the bump has moved past, goes back to the system as a fresh PROT_NONE mapping (madvise does not lower the resident size on macOS), so only live memory stays resident.
//! Each arena page is its own VM object, mapped when the bump first reaches it (see [`vm::map_page`]). macOS frees the RAM of an unmapped range only while no other map entry refers to the same object. With one 2 TiB mapping (one object), a live page between two returned pages kept the object shared, so every page returned after it stayed in RAM: invisible to footprint tools and guards, yet dirty memory the system had to compress and swap until the worker exited. In one staged-city run about 23 GB was hidden within 35 s, and long city runs filled a 64 GB Mac and its swap, causing three hard freezes.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

/// The containers of the port the arena orders, with the original's address. Every one is keyed
/// by the address of an `Rc` allocated on the game thread, so in deterministic mode its order is
/// the allocation order, as under the dylib. The tract developer's lot and configuration sets and
/// the advisors' current-advice maps are not listed: they key on a creation serial (the advice
/// session ID), which gives the same order without the arena.
pub const POINTER_ORDERED: &[(&str, &str)] = &[
    (
        "cSC4Simulator agent sets (11 std::set<AgentInfo> by cIGZMessageTarget2*, +0x168 - k*0x18)",
        "SC4Simulator::AddAgent SC4Simulator.cpp:1171; crates/av-ui/src/simulator.rs agents (target_key)",
    ),
    (
        "cSC4TractDeveloper lot outcomes (std::map<cISC4Lot*, ...>)",
        "crates/av-sim/src/tract_developer.rs lot_outcomes (ByAddress)",
    ),
    (
        "cSC4DepartmentBudget funded objects (std::set<pair<cISCPropertyHolder*, uint>>)",
        "crates/av-sim/src/department_budget.rs:142",
    ),
    (
        "cSC4DemandSimulator city values (std::map<cISC4RegionalCity*, float>)",
        "crates/av-sim/src/demand_simulator.rs:29",
    ),
    (
        "cSC4NeighborsSimulator regional-city set (std::map<cISC4RegionalCity*, ...>)",
        "crates/av-sim/src/neighbors_simulator.rs:2214",
    ),
    (
        "Demolition / zone-manager occupant and lot sets (std::set<cISC4Occupant*>, std::set<cISC4Lot*>)",
        "ISC4Demolition::DemolishRegion / ISC4ZoneManager::PlaceZone out-sets (ByAddress)",
    ),
    (
        "Network lot configuration set (std::set<cISC4NetworkLotConfiguration*>)",
        "ISC4NetworkLotManager::GetNetworkLotConfigurationSet (ByAddress)",
    ),
    (
        "Address-hashed unordered sets (std::hash<T*>: lot pointer sets of the zone developer)",
        "crates/av-sim/src/zone_developer.rs:3834, 4658 (LotPointerHash)",
    ),
];

/// Arena size reserved (address space only, `MAP_NORESERVE`). 2 TiB: the staged-city scenarios
/// (scenarios/play/cities.lua, years of a founded city) allocate ~12 MB a frame and ran out of
/// 256 GiB after ~21000 frames ("memory allocation of N bytes failed", SIGABRT). The page counts
/// (4 bytes per 16 KiB page, 512 MiB of address space) are touched only where the bump has been.
const ARENA_SIZE: usize = 2 << 40;
/// Where the arena is asked to live (a hint: the same in every run when free).
const ARENA_HINT: usize = 0x2000_0000_0000;
/// The page the live counts are kept for (arm64 macOS).
const PAGE: usize = 16 << 10;

static BASE: AtomicUsize = AtomicUsize::new(0);
/// Held while the first entry reserves the arena, so threads entering at the same moment wait for that one
/// reservation instead of each making their own (a spin flag: the allocator path must not allocate).
static RESERVING: AtomicBool = AtomicBool::new(false);
static END: AtomicUsize = AtomicUsize::new(0);
static BUMP: AtomicUsize = AtomicUsize::new(0);
/// The bump of the presentation region (B0330): the upper half of the reservation, for what the
/// game thread allocates inside a `framework::clock::PresentationGuard` (the 3D view's draw).
static PBUMP: AtomicUsize = AtomicUsize::new(0);
/// How far each region is mapped (page aligned): [base, MAPPED) of the simulation region and
/// [base + `ARENA_SIZE` / 2, PMAPPED) of the presentation one; the rest of the reservation is
/// `PROT_NONE` until a bump reaches it ([`ensure_mapped`]).
static MAPPED: AtomicUsize = AtomicUsize::new(0);
static PMAPPED: AtomicUsize = AtomicUsize::new(0);
static LIVE: AtomicUsize = AtomicUsize::new(0);
/// Per arena page: blocks that touch it (an `AtomicU32` array, `MAP_NORESERVE`).
static COUNTS: AtomicUsize = AtomicUsize::new(0);
/// Pages given back so far.
static RELEASED: AtomicUsize = AtomicUsize::new(0);
/// Blocks handed out so far ([`allocations`]).
static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);
/// FNV-1a of the layouts the simulation region handed out, in order ([`sequence`]).
static SEQUENCE: AtomicU64 = AtomicU64::new(FNV_OFFSET);
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

thread_local! {
    static GAME: Cell<bool> = const { Cell::new(false) };
}

/// The global allocator of binaries that link the kernel (see the module doc).
pub struct DeterministicArena;

#[global_allocator]
static ALLOCATOR: DeterministicArena = DeterministicArena;

fn on_game_thread() -> bool {
    GAME.try_with(std::cell::Cell::get).unwrap_or(false)
}

/// The arena's virtual memory calls. Unix: anonymous mmap; Windows: `VirtualAlloc` (below).
#[cfg(unix)]
mod vm {
    /// An anonymous private read/write mapping of `size` bytes (`hint` is only a hint).
    pub fn map(hint: usize, size: usize) -> Option<usize> {
        map_with(hint, size, libc::PROT_READ | libc::PROT_WRITE)
    }

    /// Address space only: an anonymous `PROT_NONE` mapping of `size` bytes (`hint` is only a hint),
    /// whose pages [`map_page`] makes usable one at a time.
    pub fn reserve(hint: usize, size: usize) -> Option<usize> {
        map_with(hint, size, libc::PROT_NONE)
    }

    fn map_with(hint: usize, size: usize, prot: libc::c_int) -> Option<usize> {
        // SAFETY: an anonymous private mapping; the hint is only a hint.
        let p = unsafe {
            libc::mmap(
                hint as *mut libc::c_void,
                size,
                prot,
                libc::MAP_ANON | libc::MAP_PRIVATE | libc::MAP_NORESERVE,
                -1,
                0,
            )
        };
        (p != libc::MAP_FAILED).then_some(p as usize)
    }

    /// The `fd` of an anonymous mmap for arena page number `index`. macOS: a VM tag that differs
    /// between neighbouring pages (`VM_MEMORY_APPLICATION_SPECIFIC_1` / _2, `VM_MAKE_TAG`), so the
    /// kernel cannot coalesce a page into its neighbour's VM object (`vm_map_enter` extends the
    /// previous entry's object when the tags match): each page stays an object of its own, which
    /// [`release_page`] really frees (see the module doc). Elsewhere -1: Linux frees the pages of
    /// an unmapped range whatever shares its VMA.
    fn page_fd(index: usize) -> libc::c_int {
        #[cfg(target_os = "macos")]
        {
            use framework::cast::*;
            // VM_MEMORY_APPLICATION_SPECIFIC_1 of <mach/vm_statistics.h> (libc's is deprecated);
            // VM_MAKE_TAG(tag) is tag << 24.
            const APPLICATION_SPECIFIC_1: libc::c_int = 240;
            (APPLICATION_SPECIFIC_1 + (index & 1).trunc::<libc::c_int>()) << 24
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = index;
            -1
        }
    }

    /// Makes `[addr, addr + size)` of a [`reserve`]d range read/write, as a VM object of its own
    /// (arena page number `index`, see [`page_fd`]). Fresh pages read as zero.
    pub fn map_page(addr: usize, size: usize, index: usize) -> bool {
        // SAFETY: the caller owns the range (arena pages no bump has reached yet).
        let p = unsafe {
            libc::mmap(
                addr as *mut libc::c_void,
                size,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_ANON | libc::MAP_PRIVATE | libc::MAP_FIXED | libc::MAP_NORESERVE,
                page_fd(index),
                0,
            )
        };
        p as usize == addr
    }

    /// A fresh `PROT_NONE` mapping over `[addr, addr + size)` (gives the pages back to the system).
    pub fn release_page(addr: usize, size: usize) {
        // SAFETY: the caller owns the range (arena pages no block uses any more).
        unsafe {
            libc::mmap(
                addr as *mut libc::c_void,
                size,
                libc::PROT_NONE,
                libc::MAP_ANON | libc::MAP_PRIVATE | libc::MAP_FIXED | libc::MAP_NORESERVE,
                -1,
                0,
            )
        };
    }
}

/// Windows: the same layout as unix with `VirtualAlloc`. The reservation is asked for at the hint
/// first (the same address as on unix, so address-hashed sets iterate alike on every host), then
/// anywhere. Pages are committed when a bump reaches them and decommitted when given back, which
/// returns their RAM and commit charge.
#[cfg(windows)]
mod vm {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_DECOMMIT, MEM_RESERVE, PAGE_NOACCESS, PAGE_READWRITE, VirtualAlloc, VirtualFree,
    };

    fn alloc(hint: usize, size: usize, kind: u32, protect: u32) -> Option<usize> {
        // SAFETY: a fresh private allocation; a non-null address is only a request (it fails when taken).
        let p = unsafe { VirtualAlloc(hint as *const _, size, kind, protect) };
        let p = if p.is_null() && hint != 0 {
            // SAFETY: as above, anywhere.
            unsafe { VirtualAlloc(std::ptr::null(), size, kind, protect) }
        } else {
            p
        };
        (!p.is_null()).then_some(p as usize)
    }

    /// A private read/write committed range of `size` bytes, zeroed (`hint` is only a hint).
    pub fn map(hint: usize, size: usize) -> Option<usize> {
        alloc(hint, size, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE)
    }

    /// Address space only (`hint` is only a hint), whose pages [`map_page`] commits one at a time.
    pub fn reserve(hint: usize, size: usize) -> Option<usize> {
        alloc(hint, size, MEM_RESERVE, PAGE_NOACCESS)
    }

    /// Commits `[addr, addr + size)` of a [`reserve`]d range read/write. Fresh pages read as zero.
    pub fn map_page(addr: usize, size: usize, _index: usize) -> bool {
        // SAFETY: the caller owns the range (arena pages no bump has reached yet).
        let p = unsafe { VirtualAlloc(addr as *const _, size, MEM_COMMIT, PAGE_READWRITE) };
        p as usize == addr
    }

    /// Decommits `[addr, addr + size)` (gives the pages back to the system; the range stays reserved).
    pub fn release_page(addr: usize, size: usize) {
        // SAFETY: the caller owns the range (arena pages no block uses any more).
        unsafe { VirtualFree(addr as *mut _, size, MEM_DECOMMIT) };
    }
}

fn in_arena(p: *mut u8) -> bool {
    let a = p as usize;
    a >= BASE.load(Ordering::Relaxed) && a < END.load(Ordering::Relaxed)
}

fn reserve() -> bool {
    if BASE.load(Ordering::Acquire) != 0 {
        return true;
    }
    while RESERVING.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
        std::hint::spin_loop();
    }
    // Another thread may have reserved it while this one waited.
    let reserved = BASE.load(Ordering::Acquire) != 0 || reserve_first();
    RESERVING.store(false, Ordering::Release);
    reserved
}

/// Makes the one reservation of the process (called with `RESERVING` held).
fn reserve_first() -> bool {
    // Address space only: the pages are mapped one at a time as the bumps reach them
    // (ensure_mapped, module doc).
    let Some(p) = vm::reserve(ARENA_HINT, ARENA_SIZE) else { return false };
    // One u32 per page.
    let Some(c) = vm::map(0, ARENA_SIZE / PAGE * 4) else { return false };
    COUNTS.store(c, Ordering::Relaxed);
    let base = p;
    BUMP.store(base, Ordering::Relaxed);
    PBUMP.store(base + ARENA_SIZE / 2, Ordering::Relaxed);
    MAPPED.store(base, Ordering::Relaxed);
    PMAPPED.store(base + ARENA_SIZE / 2, Ordering::Relaxed);
    END.store(base + ARENA_SIZE, Ordering::Relaxed);
    BASE.store(base, Ordering::Release);
    true
}

/// From now on this thread's allocations come from the arena (the kernel's game thread, in
/// deterministic mode). False when the arena could not be reserved.
/// The job pools are built first, on the system heap (`framework::threads::start_pools`): a pool allocates per
/// worker, so one built by the game thread's first parallel job would put a worker-count-dependent run of blocks
/// into the arena and change the allocation order of everything after it.
pub fn enter_game_thread() -> bool {
    framework::threads::start_pools();
    if !reserve() {
        return false;
    }
    let _ = GAME.try_with(|g| g.set(true));
    true
}

/// Blocks the arena handed out so far. With [`stats`]' bytes handed out, the test kernel's
/// determinism check compares the game thread's allocation sequence frame by frame (B0330: a
/// std `HashMap` with its per-process random hasher grew at other points in each run, which moved
/// later objects to other addresses and reordered the address-hashed sets).
pub fn allocations() -> usize {
    ALLOCATIONS.load(Ordering::Relaxed)
}

/// A fingerprint of the order of the simulation region's allocations so far: FNV-1a over each block's (size, alignment). Blocks of the same sizes in a different order give a different value.
/// The message server's notification table, a std `HashMap` with a per-process hasher, grew at a different point of city loading on each run. Per-frame block and byte counts stayed equal while every later object sat at a different address.
pub fn sequence() -> u64 {
    SEQUENCE.load(Ordering::Relaxed)
}

/// (bytes handed out, bytes live, bytes of pages given back) of the arena.
pub fn stats() -> (usize, usize, usize) {
    (
        BUMP.load(Ordering::Relaxed).saturating_sub(BASE.load(Ordering::Relaxed)),
        LIVE.load(Ordering::Relaxed),
        RELEASED.load(Ordering::Relaxed) * PAGE,
    )
}

/// The arena's base address (0 when not reserved).
pub fn base() -> usize {
    BASE.load(Ordering::Relaxed)
}

unsafe fn arena_alloc(layout: Layout) -> *mut u8 {
    let align = layout.align().max(16);
    let size = layout.size().max(1);
    // The bump advances by an amount that depends only on the layout, not on the current bump position. An over-aligned block (align > 16) reserves `align - 16` bytes of slack and is placed inside it. Aligning the bump itself would make the padding depend on where the bump stood, so a different boot length would shift every later block's offset and the order of address-hashed sets.
    let slack = align - 16;
    // Drawing allocates from the presentation region. Its buffer sizes depend on what the renderer drew before (terrain texture spans, vertex copies), so if they shared the simulation's region they would shift later simulation objects by an amount that depends on boot length. The animation tick manager's buckets, hashed by `address >> 3`, would then tick two construction occupants in a different order.
    let presentation = framework::clock::in_presentation();
    let (bump, end) = if presentation {
        (&PBUMP, END.load(Ordering::Relaxed))
    } else {
        (&BUMP, BASE.load(Ordering::Relaxed) + ARENA_SIZE / 2)
    };
    let mut cur = bump.load(Ordering::Relaxed);
    loop {
        let start = (cur + align - 1) & !(align - 1);
        let next = cur + slack + ((size + 15) & !15);
        if next > end {
            return std::ptr::null_mut();
        }
        match bump.compare_exchange_weak(cur, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => {
                if !ensure_mapped(if presentation { &PMAPPED } else { &MAPPED }, next) {
                    return std::ptr::null_mut();
                }
                LIVE.fetch_add(size, Ordering::Relaxed);
                ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
                if !presentation {
                    // Only the game thread allocates here, so a load and a store keep the order.
                    let v = (layout.size() as u64) << 8 | u64::from(layout.align().trailing_zeros());
                    SEQUENCE.store((SEQUENCE.load(Ordering::Relaxed) ^ v).wrapping_mul(FNV_PRIME), Ordering::Relaxed);
                }
                for pg in pages(start, size) {
                    count(pg).fetch_add(1, Ordering::Relaxed);
                }
                return start as *mut u8;
            }
            Err(c) => cur = c,
        }
    }
}

/// Maps the pages of a region up to `end` (the bump after a block), each as a VM object of its
/// own ([`vm::map_page`], module doc). Only the game thread allocates in the arena, so nothing
/// races on `mapped`; a page behind it is never mapped again.
fn ensure_mapped(mapped: &AtomicUsize, end: usize) -> bool {
    let base = BASE.load(Ordering::Relaxed);
    let mut at = mapped.load(Ordering::Relaxed);
    while at < end {
        if !vm::map_page(at, PAGE, (at - base) / PAGE) {
            mapped.store(at, Ordering::Relaxed);
            return false;
        }
        at += PAGE;
    }
    mapped.store(at, Ordering::Relaxed);
    true
}

/// Page indices a block covers.
fn pages(start: usize, size: usize) -> std::ops::RangeInclusive<usize> {
    let base = BASE.load(Ordering::Relaxed);
    let end = start + ((size.max(1) + 15) & !15) - 1;
    (start - base) / PAGE..=(end - base) / PAGE
}

fn count(page: usize) -> &'static std::sync::atomic::AtomicU32 {
    // SAFETY: COUNTS maps one AtomicU32 per arena page, so `page` stays inside the mapping.
    let slot = unsafe { (COUNTS.load(Ordering::Relaxed) as *const std::sync::atomic::AtomicU32).add(page) };
    // SAFETY: the counters are zero-initialized and never unmapped, so the reference is valid for 'static.
    unsafe { &*slot }
}

unsafe fn arena_free(p: *mut u8, size: usize) {
    LIVE.fetch_sub(size.max(1), Ordering::Relaxed);
    let base = BASE.load(Ordering::Relaxed);
    // The bump of the region the block is in.
    let bump = if (p as usize) < base + ARENA_SIZE / 2 { &BUMP } else { &PBUMP };
    let bump_page = (bump.load(Ordering::Relaxed) - base) / PAGE;
    for pg in pages(p as usize, size) {
        if count(pg).fetch_sub(1, Ordering::Relaxed) == 1 && pg < bump_page {
            // A whole page of the arena with no live block, behind the bump, so never handed out
            // again.
            vm::release_page(base + pg * PAGE, PAGE);
            RELEASED.fetch_add(1, Ordering::Relaxed);
        }
    }
}

// SAFETY: every method either hands out disjoint arena blocks that honour the layout, or delegates to `System`.
unsafe impl GlobalAlloc for DeterministicArena {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if on_game_thread() {
            // SAFETY: the arena hands out fresh, aligned, never reused memory.
            return unsafe { arena_alloc(layout) };
        }
        // SAFETY: forwarded as is.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if on_game_thread() {
            // Fresh anonymous memory is zero, and arena memory is never reused.
            // SAFETY: as alloc.
            return unsafe { arena_alloc(layout) };
        }
        // SAFETY: forwarded as is.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        if in_arena(block) {
            // SAFETY: an arena block of this layout.
            unsafe { arena_free(block, layout.size()) };
            return;
        }
        // SAFETY: a system block (the arena never hands those out).
        unsafe { System.dealloc(block, layout) }
    }

    unsafe fn realloc(&self, old_block: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if !in_arena(old_block) && !on_game_thread() {
            // SAFETY: a system block reallocated by the system.
            return unsafe { System.realloc(old_block, layout, new_size) };
        }
        // SAFETY: the new layout is valid (GlobalAlloc::realloc contract).
        let new_layout = unsafe { Layout::from_size_align_unchecked(new_size, layout.align()) };
        // SAFETY: as `alloc`, with a valid layout.
        let n = unsafe { self.alloc(new_layout) };
        if !n.is_null() {
            // SAFETY: `n` is a fresh block of `new_size` bytes and `ptr` holds `layout.size()` bytes; they do not overlap.
            unsafe { std::ptr::copy_nonoverlapping(old_block, n, layout.size().min(new_size)) };
            // SAFETY: `ptr` came from this allocator with `layout` (the `realloc` contract).
            unsafe { self.dealloc(old_block, layout) };
        }
        n
    }
}

#[cfg(test)]
mod tests;
