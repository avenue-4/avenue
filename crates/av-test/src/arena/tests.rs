use super::*;
#[cfg(target_os = "macos")]
use framework::cast::*;

/// The arena's bump is process-wide: the tests that measure it take turns.
static BUMP_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// On the game thread addresses grow with the allocation order and are never reused, on every
/// host (Windows included: B0669, deterministic mode could not boot there without the arena).
#[test]
fn game_thread_addresses_follow_allocation_order() {
    let _turn = BUMP_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    std::thread::spawn(|| {
        assert!(enter_game_thread());
        let a = Box::new([0u8; 40]);
        let pa = &raw const *a as usize;
        drop(a);
        let b = Box::new([0u8; 40]);
        let c = Box::new(7u64);
        let (pb, pc) = (&raw const *b as usize, &raw const *c as usize);
        assert!(pa < pb && pb < pc, "{pa:#x} {pb:#x} {pc:#x}");
        assert!(pa >= base());
    })
    .join()
    .unwrap();
    // Other threads keep the system heap.
    let d = Box::new(1u32);
    assert!(!in_arena(&raw const *d as *mut u8));
}

/// The arena sits at the same address on every host and in every run, so address-hashed sets
/// (`address >> 3` tick buckets, `std::hash<T*>`) iterate the same on macOS, Linux and Windows.
#[test]
fn the_arena_sits_at_its_fixed_address() {
    std::thread::spawn(|| {
        assert!(enter_game_thread());
        assert_eq!(base(), ARENA_HINT);
    })
    .join()
    .unwrap();
}

/// Behaviour: game threads that enter the arena at the same moment, before it exists, share one reservation at its
/// fixed address. Why: the arena is reserved on the first entry; two threads that both saw no arena each reserved a
/// range, the later store won, and the arena moved one arena size past its fixed address (the other range leaked).
/// The arena of a test process may already exist, so the check runs in fresh child processes of this test binary.
#[test]
fn concurrent_first_entries_reserve_one_arena() {
    const CHILD: &str = "AVENUE_ARENA_RACE_CHILD";
    const THREADS: usize = 8;
    if std::env::var_os(CHILD).is_some() {
        let start = std::sync::Arc::new(std::sync::Barrier::new(THREADS));
        let threads: Vec<_> = (0..THREADS)
            .map(|_| {
                let start = start.clone();
                std::thread::spawn(move || {
                    start.wait();
                    assert!(enter_game_thread());
                    base()
                })
            })
            .collect();
        let bases: Vec<usize> = threads.into_iter().map(|t| t.join().unwrap()).collect();
        assert!(bases.iter().all(|&b| b == ARENA_HINT), "bases {bases:x?}, want {ARENA_HINT:x}");
        return;
    }
    let exe = std::env::current_exe().unwrap();
    for run in 0..10 {
        let out = std::process::Command::new(&exe)
            .args(["arena::tests::concurrent_first_entries_reserve_one_arena", "--exact", "--test-threads=1"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "run {run}: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

/// Behaviour: the game thread's allocation order in the arena, from its entry through a parallel grid job
/// (`map_cells`, which runs on rayon's global pool) and a one-band job of the job pool (`bands_with`), is the same
/// with one worker and with eight. Why: the game is single-threaded, so the worker count must not change the
/// allocation order that places every later game object. Rayon builds its global pool on the first parallel job,
/// and the job pool on the first `bands_with` call; when the game thread made that call inside the arena (the boot's
/// parallel plugin read), the pool's per-worker queues, sleep states and thread handles became game-thread blocks,
/// so a sequential and an eight-worker run allocated differently from then on. Each worker count runs in a fresh
/// child process of this test binary (the pools and the allocation order are per process).
#[test]
fn game_thread_allocation_order_does_not_depend_on_the_worker_count() {
    const CHILD: &str = "AVENUE_ARENA_WORKERS_CHILD";
    const ORDER: &str = "game thread allocation order: ";
    if std::env::var_os(CHILD).is_some() {
        let (order, on_pool) = std::thread::spawn(|| {
            let game = std::thread::current().id();
            assert!(enter_game_thread());
            let on_pool = AtomicBool::new(false);
            let mut cells = vec![0u32; 4 * av_lib::map_utilities::PARALLEL_MIN_CELLS];
            av_lib::map_utilities::map_cells(&mut cells, |i, v| {
                if std::thread::current().id() != game {
                    on_pool.store(true, Ordering::Relaxed);
                }
                *v = u32::try_from(i).unwrap() * 3 + 1;
            });
            assert_eq!((cells[0], cells[1], cells[16_383]), (1, 4, 49_150));
            let bands = framework::threads::bands_with(1, 10, |r| (r.start, r.end));
            assert_eq!(bands, [(0, 10)]);
            (sequence(), on_pool.load(Ordering::Relaxed))
        })
        .join()
        .unwrap();
        assert!(on_pool, "the grid job ran on the game thread alone, not on the pool");
        println!("{ORDER}{order:016x}");
        return;
    }
    let exe = std::env::current_exe().unwrap();
    let order = |workers: &str| {
        let out = std::process::Command::new(&exe)
            .args([
                "arena::tests::game_thread_allocation_order_does_not_depend_on_the_worker_count",
                "--exact",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(CHILD, "1")
            .env("RAYON_NUM_THREADS", workers)
            .env("AVENUE_THREADS", workers)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{workers} worker(s): {stdout}{}", String::from_utf8_lossy(&out.stderr));
        // libtest prints the test's name on the same line before the test's own output.
        let order = stdout.lines().find_map(|l| l.split_once(ORDER)).map(|(_, order)| order.trim().to_owned());
        order.expect("the child's allocation order")
    };
    assert_eq!(order("1"), order("8"), "allocation order with 1 worker vs 8 workers");
}

/// A page given back to the system is decommitted on Windows (its RAM and commit charge go back),
/// while the pages around it stay usable.
#[cfg(windows)]
#[test]
fn a_given_back_page_is_decommitted() {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, MEMORY_BASIC_INFORMATION, VirtualQuery};
    let state = |addr: usize| {
        // SAFETY: an all-zero MEMORY_BASIC_INFORMATION is a valid out buffer.
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: VirtualQuery only reads the process's own address map.
        let n =
            unsafe { VirtualQuery(addr as *const _, &raw mut info, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) };
        assert_ne!(n, 0, "VirtualQuery");
        info.State
    };
    let _turn = BUMP_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    std::thread::spawn(move || {
        assert!(enter_game_thread());
        let pad = (PAGE - stats().0 % PAGE) % PAGE;
        let _pad = (pad > 0).then(|| vec![0u8; pad].into_boxed_slice());
        let given = vec![0xa5u8; PAGE].into_boxed_slice();
        let kept = vec![0x5au8; PAGE].into_boxed_slice();
        let at = given.as_ptr() as usize;
        assert_eq!(state(at), MEM_COMMIT);
        drop(given);
        assert_eq!(state(at), MEM_RESERVE, "the page went back to the system");
        assert_eq!(kept[PAGE - 1], 0x5a);
    })
    .join()
    .unwrap();
}

/// Each block advances the bump by an amount that depends only on its layout, not on where the bump currently stands. Previously an over-aligned block was padded up to its alignment from the bump's position, so the same allocation sequence started 16 bytes later (another boot length) and placed later blocks at different relative offsets. That changed the iteration order of the animation tick manager's address-hashed tick buckets (`address >> 3`).
#[test]
fn bump_advance_does_not_depend_on_the_position() {
    #[repr(align(256))]
    struct Wide {
        _bytes: [u8; 256],
    }
    let _turn = BUMP_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    std::thread::spawn(|| {
        assert!(enter_game_thread());
        // The same sequence (a small block, an over-aligned one, a small one) from two
        // positions 16 bytes apart: the distance from the first to the last block is equal.
        let mut spans = Vec::new();
        for shift in [0usize, 1] {
            let pad: Vec<Box<[u8; 16]>> = (0..shift).map(|_| Box::new([0u8; 16])).collect();
            let a = Box::new([0u8; 16]);
            let w = Box::new(Wide { _bytes: [0u8; 256] });
            let c = Box::new([0u8; 16]);
            let (pa, pw, pc) = (&raw const *a as usize, &raw const *w as usize, &raw const *c as usize);
            assert_eq!(pw % 256, 0, "the over-aligned block keeps its alignment");
            assert!(pa < pw && pw + 256 <= pc, "{pa:#x} {pw:#x} {pc:#x}");
            spans.push(pc - pa);
            drop(pad);
        }
        assert_eq!(spans[0], spans[1], "the bump moved by a position-dependent amount");
    })
    .join()
    .unwrap();
}

/// `struct proc_regioninfo` of <`sys/proc_info.h`> (`proc_pidinfo` `PROC_PIDREGIONINFO`, 96 bytes).
#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Default)]
struct ProcRegionInfo {
    protection: u32,
    max_protection: u32,
    inheritance: u32,
    flags: u32,
    offset: u64,
    behavior: u32,
    user_wired_count: u32,
    user_tag: u32,
    pages_resident: u32,
    pages_shared_now_private: u32,
    pages_swapped_out: u32,
    pages_dirtied: u32,
    ref_count: u32,
    shadow_depth: u32,
    share_mode: u32,
    private_pages_resident: u32,
    shared_pages_resident: u32,
    obj_id: u32,
    depth: u32,
    address: u64,
    size: u64,
}

/// The VM region of this process at `addr` (the one that holds it or the next one).
#[cfg(target_os = "macos")]
fn region_at(addr: usize) -> ProcRegionInfo {
    const PROC_PIDREGIONINFO: libc::c_int = 7;
    let mut r = ProcRegionInfo::default();
    let size = std::mem::size_of::<ProcRegionInfo>().trunc::<libc::c_int>();
    // SAFETY: `getpid` has no preconditions.
    let pid = unsafe { libc::getpid() };
    // SAFETY: the buffer is a proc_regioninfo of the size passed.
    let n =
        unsafe { libc::proc_pidinfo(pid, PROC_PIDREGIONINFO, addr as u64, (&raw mut r).cast::<libc::c_void>(), size) };
    assert_eq!(n, size, "proc_pidinfo(PROC_PIDREGIONINFO)");
    r
}

/// 2026-11-19/20, three hard freezes of the owner's Mac: a page the arena gave back left the
/// process (RSS, `phys_footprint`, `footprint`, `vmmap` and every guard went down) but not RAM.
/// XNU frees the pages of an unmapped range of an anonymous VM object only while no other map
/// entry refers to that object (`vm_map_delete`), and the arena was one 2 TiB mapping, so one
/// object: once a live page sat between two given-back ones, every page given back after it
/// stayed resident, dirty, until the process exited (a staged-city worker hid ~23 GB in 35 s;
/// system anonymous pages 16 -> 40 GB, back to 16 GB at its exit). Now each arena page is a VM
/// object of its own: the live pages left between given-back ones are each the only user of
/// their object (ref count 1, distinct objects), which is what lets the kernel free a page when
/// it is given back. On the old layout they all shared one object (ref count = number of pieces).
#[cfg(target_os = "macos")]
#[test]
fn given_back_pages_do_not_share_a_vm_object_with_live_ones() {
    let _turn = BUMP_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    std::thread::spawn(|| {
        const N: usize = 64;
        assert!(enter_game_thread());
        let mut kept: Vec<Box<[u8]>> = Vec::with_capacity(N);
        let mut given: Vec<Box<[u8]>> = Vec::with_capacity(N);
        // The bump on a page boundary, so each block below is exactly one page.
        let pad = (PAGE - stats().0 % PAGE) % PAGE;
        let _pad = (pad > 0).then(|| vec![0u8; pad].into_boxed_slice());
        for i in 0..2 * N {
            let b = vec![0xa5u8; PAGE].into_boxed_slice();
            assert_eq!(b.as_ptr() as usize % PAGE, 0, "block {i} is not page aligned");
            if i % 2 == 0 { given.push(b) } else { kept.push(b) }
        }
        let released = stats().2;
        // The blocks only (the Vec's own buffer stays, so no other page changes).
        given.clear();
        assert_eq!(stats().2 - released, N * PAGE, "every other page goes back to the system");
        let mut objects = std::collections::BTreeSet::new();
        for b in &kept {
            let r = region_at(b.as_ptr() as usize);
            assert_eq!((r.address.wrap::<usize>(), r.size.wrap::<usize>()), (b.as_ptr() as usize, PAGE), "a live page is its own region");
            assert_eq!(r.ref_count, 1, "a live arena page shares its VM object with other map entries (obj {:#x}): pages given back next to it stay in RAM", r.obj_id);
            objects.insert(r.obj_id);
            assert_eq!(b[0], 0xa5);
        }
        assert_eq!(objects.len(), N, "live arena pages share VM objects");
    })
    .join()
    .unwrap();
}
