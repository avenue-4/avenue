use av_api::prelude::ctx;
// Unit tests of the SND link (glue: each method reaches the library entry point it cites, with
// the game's arguments, over a private offline instance). The library itself is compared with the
// original in `crates/av-sndcodec/tests/*_orig.rs`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_sndcodec::globals::{SNDGS, sndgs};
use av_sndcodec::state::{SNDLOCK, SndCell};

use super::*;
use crate::audio_aems_event_system::{
    AemsServices, AudioAEMSEventSystem, HEAP_SIZE, SNDSYSI_INIT_FLAGS, set_aems_services, set_easnd, set_sb_initialized,
};
use av_iface::{AEMSEvents, AEMSEvents_AEMSEventType, PersistResourceKey, PropertyHolderInterface};

/// A link over a fresh instance whose driver runs offline (no timer thread, no device).
fn link(cell: &'static SndCell) -> EaSndLink {
    cell.with(|s| s.drv_offline = true);
    EaSndLink::new(cell)
}

/// Offline, the timer thread function runs once with `snddrv[1] = 0` before `SNDSYS_restore`
/// (as the library's own offline sessions do), so `SNDDRV_destroywintimer` finds it ended.
fn end_timer(cell: &'static SndCell) {
    use av_sndcodec::globals::{SNDDRV, SNDDS, snddrv, sndds};
    cell.with(|s| {
        if s.r8(SNDDRV + snddrv::RUNNING) != 0 {
            s.w8(SNDDRV + snddrv::RUN, 0);
            av_sndcodec::win::sdirectx::snddrv_wintimer(s, SNDDS + sndds::THREADID);
        }
    });
}

/// getopts + setopts + `SNDSYSI_init(heap`, 200000, 469760), as Init does.
fn init(l: &EaSndLink) -> [u8; OPTS_SIZE] {
    let mut opts = [0xa5u8; OPTS_SIZE];
    assert!(l.getopts(&mut opts) >= 0);
    assert_eq!(l.setopts(&opts), 0);
    let mut heap = vec![0u8; HEAP_SIZE];
    assert_eq!(l.sysi_init(&mut heap, HEAP_SIZE.trunc::<i32>(), SNDSYSI_INIT_FLAGS), 0);
    opts
}

fn dat_resource(group: u32, instance: u32) -> Option<Vec<u8>> {
    use persist::dbpf::{DBPF, TGI};
    let dir = std::path::Path::new(&std::env::var("HOME").ok()?)
        .join("Library/Application Support/Steam/steamapps/common/SimCity 4 Deluxe/Sim City 4 Deluxe Edition.app/Contents/GameData");
    let mut dats: Vec<_> = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "dat"))
        .collect();
    dats.sort();
    let tgi = TGI { type_id: 0, group_id: group, instance_id: instance };
    for p in dats {
        let mut f = std::io::BufReader::new(std::fs::File::open(&p).ok()?);
        let Ok(d) = DBPF::read(&mut f) else { continue };
        if let Some(e) = d.get_entry(&tgi) {
            return d.read_entry(&mut f, e).ok();
        }
    }
    None
}

#[test]
fn modulebankmalloc_returns_the_bank() {
    let mut s = av_sndcodec::Snd::new();
    assert_eq!(modulebankmalloc(&mut s, 0x1234_5678, 10, 20), 0x1234_5678);
    let _l = EaSndLink::new(&av_sndcodec::state::SND);
    assert_eq!(av_sndcodec::dispatch::AEMS_BANKMALLOC.get(MODULEBANKMALLOC)(&mut s, 77, 1, 2), 77);
}

#[test]
fn getopts_copies_the_block_and_setopts_takes_it() {
    static C: SndCell = SndCell::new();
    let l = link(&C);
    let mut opts = [0xa5u8; OPTS_SIZE];
    let r = l.getopts(&mut opts);
    assert!(r >= 0);
    // The block is the first 0x100 bytes of the sound system's global state, with the first call's
    // defaults (the bank count is 16 banks).
    let gs = C.with(|s| s.bytes(SNDGS, OPTS_SIZE).to_vec());
    assert_eq!(&opts[..], &gs[..]);
    assert_eq!(u16::from_le_bytes([opts[0x28], opts[0x29]]), 16);
    // The temporary region is gone.
    let n = C.with(|s| s.region_count());
    let mut o2 = opts;
    o2[0x4c] = 0x33;
    assert_eq!(l.setopts(&o2), 0);
    assert_eq!(C.with(|s| (s.r8(SNDGS + 0x4c), s.region_count())), (0x33, n));
}

#[test]
fn calls_before_init_fail_as_the_library_does() {
    static C: SndCell = SndCell::new();
    let l = link(&C);
    assert_eq!(l.mastervol(100), -10);
    assert_eq!(l.fxinitbus(0, 1, 37, 0, 0), -10);
    assert_eq!(l.aems_setglobal(0, 5), -10);
    let mut ev = 3;
    assert_eq!(l.aems_beginevent(&mut ev), -10);
    assert_eq!(ev, 3);
    l.aems_endevent(0, &mut ev);
    assert_eq!(l.restore(), -14);
    assert_eq!(l.aems_addsystem(&[0u8; 64]), -10);
    let bank = AudioAEMSSoundBank::new();
    *bank.data.borrow_mut() = vec![0; 64];
    assert_eq!(l.aems_addmodulebank(&bank, 0, 0), -10);
    assert_eq!(l.heap_region(), 0);
}

#[test]
fn sysi_init_takes_a_heap_region_and_restore_releases_it() {
    static C: SndCell = SndCell::new();
    let l = link(&C);
    let regions = C.with(|s| s.region_count());
    init(&l);
    let h = l.heap_region();
    assert_ne!(h, 0);
    assert!(C.with(|s| s.is_mapped(h, HEAP_SIZE) && !s.is_mapped(h, HEAP_SIZE + 1)));
    assert_eq!(C.with(|s| s.r8(SNDGS + sndgs::INITED)), 1);
    // Already initialized: 0, the heap is not taken (the extra region is released at once).
    let n = C.with(|s| s.region_count());
    let mut heap = vec![0u8; HEAP_SIZE];
    assert_eq!(l.sysi_init(&mut heap, HEAP_SIZE.trunc::<i32>(), SNDSYSI_INIT_FLAGS), 0);
    assert_eq!((l.heap_region(), C.with(|s| s.region_count())), (h, n));
    // The calls that need an initialized library now succeed.
    assert_eq!(l.fxinitbus(0, 1, 37, 0, 0), 0);
    assert_eq!(l.mastervol(64), 0);
    assert_eq!(C.with(|s| s.r8(SNDGS + sndgs::MASTERVOL)), 64);
    end_timer(&C);
    assert!(l.restore() >= 0);
    assert_eq!(C.with(|s| s.r8(SNDGS + sndgs::INITED)), 0);
    assert_eq!(l.heap_region(), 0);
    assert!(!C.with(|s| s.is_mapped(h, 1)));
    assert!(C.with(|s| s.region_count()) <= n, "restore leaves no region of the link behind");
    let _ = regions;
    assert_eq!(l.restore(), -14);
}

#[test]
fn critical_section_takes_the_library_lock_for_the_caller() {
    static C: SndCell = SndCell::new();
    let l = link(&C);
    init(&l);
    let d0 = SNDLOCK.depth_here();
    l.entercritical();
    assert_eq!(C.with(|s| s.r8(SNDGS + sndgs::CRITDEPTH)), 1);
    assert_eq!(SNDLOCK.depth_here(), d0 + 1, "the game thread keeps the mutex until leavecritical");
    l.entercritical();
    assert_eq!(C.with(|s| s.r8(SNDGS + sndgs::CRITDEPTH)), 2);
    l.leavecritical();
    l.leavecritical();
    assert_eq!(C.with(|s| s.r8(SNDGS + sndgs::CRITDEPTH)), 0);
    assert_eq!(SNDLOCK.depth_here(), d0);
    end_timer(&C);
    assert!(l.restore() >= 0);
}

#[test]
fn aems_session_on_real_data() {
    // The AEMS system resource (SYSTEM_KEY) and bank 0x0bbcea12 of SimCity_1.dat (the default
    // instance 0xebf4b7f7 is not in this install, see crates/av-sndcodec/tests/aems_system_orig.rs).
    let (Some(sys), Some(bank_bytes)) =
        (dat_resource(0x8a59_71c5, 0x6b95_5c37), dat_resource(0x8a59_71c5, 0x0bbc_ea12))
    else {
        eprintln!("no game data: skipped");
        return;
    };
    static C: SndCell = SndCell::new();
    let l = link(&C);
    init(&l);
    l.entercritical();
    l.aems_removesystem();
    assert_eq!(l.aems_addsystem(&sys), 0);
    l.leavecritical();
    assert!(C.with(|s| s.aems_external.contains_key(&None)));
    let bank = AudioAEMSSoundBank::new();
    *bank.data.borrow_mut() = bank_bytes.clone();
    assert_eq!(l.aems_addmodulebank(&bank, 0, 0), 0);
    let region = C.with(|s| s.aems_external[&Some(0)]);
    // Resolved in place: the region holds the bank (the caller's vector is not touched).
    assert_eq!(*bank.data.borrow(), bank_bytes);
    assert!(C.with(|s| s.is_mapped(region, bank_bytes.len())));
    // Engine event 14 (Vehicle 0x... StartSound(14)) and the three globals.
    // This bank has no module for it, so the begin triggers fail (the library's result is
    // returned as is); the instance id was taken all the same.
    let id0 = C.with(|s| s.ri32(av_sndcodec::globals::SNDAEMS + av_sndcodec::globals::sndaems::NEXTID));
    let mut ev = 14;
    l.entercritical();
    let h = l.aems_beginevent(&mut ev);
    l.leavecritical();
    assert_eq!(ev, 14);
    assert_eq!(C.with(|s| s.ri32(av_sndcodec::globals::SNDAEMS + av_sndcodec::globals::sndaems::NEXTID)), id0 + 1);
    let h = if h < 0 { id0 } else { h };
    for g in 0..3 {
        assert_eq!(l.aems_setglobal(g, 64), 0);
    }
    l.aems_endevent(h, &mut ev);
    l.aems_removemodulebank(0);
    assert!(!C.with(|s| s.aems_external.contains_key(&Some(0))));
    assert!(!C.with(|s| s.is_mapped(region, 1)));
    l.aems_removesystem();
    assert!(C.with(|s| s.aems_external.is_empty()));
    end_timer(&C);
    assert!(l.restore() >= 0);
}

/// The services AudioAEMSEventSystem reads outside the library: sound on at volume 1024, no
/// tuning exemplar (`ReadTuningValues` fails and the defaults stay).
#[derive(Default)]
struct Services {
    registered: Cell<i32>,
    log: RefCell<Vec<String>>,
}

impl AemsServices for Services {
    fn register_snd_event_handler(&self, _: &Rc<AudioAEMSEventSystem>) {
        self.registered.set(self.registered.get() + 1);
    }
    fn unregister_snd_event_handler(&self, _: &Rc<AudioAEMSEventSystem>) {
        self.registered.set(self.registered.get() - 1);
    }
    fn preferences_sound(&self) -> (bool, i32) {
        (true, 1024)
    }
    fn get_tuning_holder(&self, k: &PersistResourceKey) -> Option<Option<Rc<dyn PropertyHolderInterface>>> {
        self.log.borrow_mut().push(format!("{:08x}", k.instance_id));
        None
    }
}

/// `GetResourceAsFile`'s resource manager with no record (the AEMS system resource is not
/// found: `LoadFromResource` returns false, as with a missing resource); it logs the instance
/// ids `OpenDBRecord` was asked for.
fn rm_without_records() -> (Rc<av_iface::sl::FnResourceManager>, Rc<RefCell<Vec<u32>>>) {
    let asked = Rc::new(RefCell::new(Vec::new()));
    let log = asked.clone();
    let rm = av_iface::sl::FnResourceManager {
        open_db_record_rw: Some(Box::new(move |key, _write| {
            log.borrow_mut().push(key.instance_id);
            None
        })),
        ..Default::default()
    };
    (Rc::new(rm), asked)
}

/// A library that only logs the module banks removed from it.
#[derive(Default)]
struct RemovedBanks(Cell<i32>);

impl EaSnd for RemovedBanks {
    fn entercritical(&self) {}
    fn leavecritical(&self) {}
    fn getopts(&self, _: &mut [u8]) -> i32 {
        unreachable!()
    }
    fn setopts(&self, _: &[u8]) -> i32 {
        unreachable!()
    }
    fn sysi_init(&self, _: &mut [u8], _: i32, _: i32) -> i32 {
        unreachable!()
    }
    fn fxinitbus(&self, _: i32, _: i32, _: i32, _: i32, _: i32) -> i32 {
        unreachable!()
    }
    fn mastervol(&self, _: i32) -> i32 {
        unreachable!()
    }
    fn restore(&self) -> i32 {
        unreachable!()
    }
    fn aems_addsystem(&self, _: &[u8]) -> i32 {
        unreachable!()
    }
    fn aems_removesystem(&self) {
        unreachable!()
    }
    fn aems_beginevent(&self, _: &mut i32) -> i32 {
        unreachable!()
    }
    fn aems_endevent(&self, _: i32, _: &mut i32) {
        unreachable!()
    }
    fn aems_setglobal(&self, _: i32, _: i32) -> i32 {
        unreachable!()
    }
    fn aems_addmodulebank(&self, _: &AudioAEMSSoundBank, _: i32, _: i32) -> i32 {
        unreachable!()
    }
    fn aems_removemodulebank(&self, _: i32) {
        self.0.set(self.0.get() + 1);
    }
}

/// Behaviour: unloading a sound bank for a holder without the bank property removes the bank with instance -336310793 (B0064).
/// Why: the original's UnloadSoundBank starts from that default instance; any other value matches no loaded bank and leaves it playing.
#[test]
fn b0064_unload_sound_bank_without_the_property_removes_the_originals_default_bank() {
    let lib = Rc::new(RemovedBanks::default());
    set_easnd(Some(lib.clone() as Rc<dyn EaSnd>));
    let es = AudioAEMSEventSystem::new();
    let bank = AudioAEMSSoundBank::new();
    let instance_id = (-336_310_793i32).cast_unsigned();
    bank.key.set(PersistResourceKey { type_id: 0, group_id: 0x8a59_71c5, instance_id });
    es.banks.borrow_mut().push(bank);
    let holder: Rc<dyn PropertyHolderInterface> = ::av_lib::property::PropertyHolder::new().into_rc();
    let unloaded = AEMSEvents::unload_sound_bank(&*es, Some(&holder), 0x1234);
    set_easnd(None);
    assert!(unloaded);
    assert!(es.banks.borrow().is_empty());
    assert_eq!(lib.0.get(), 1);
}

#[test]
fn event_system_runs_over_the_link() {
    let (rm, asked) = rm_without_records();
    ctx().set_rm(Some(rm));
    static C: SndCell = SndCell::new();
    let l = Rc::new(link(&C));
    set_easnd(Some(l.clone() as Rc<dyn EaSnd>));
    let sv = Rc::new(Services::default());
    set_aems_services(Some(sv.clone() as Rc<dyn AemsServices>));
    set_sb_initialized(false);
    let es = AudioAEMSEventSystem::new();
    // ReadTuningValues fails without the exemplar and leaves the curve empty (UpdateVolume would
    // then read through the null vector, as in the original); the one-point curve it would set.
    es.response_curve.borrow_mut().set_response_curve_data(&[av_iface::types::GridPoint { x: 0.0, y: 1.0 }]);
    assert!(es.init());
    assert_eq!(sv.registered.get(), 1);
    assert_eq!(*sv.log.borrow(), vec!["6a359c5c".to_string()]);
    assert_eq!(*asked.borrow(), vec![0x6b95_5c37], "Init asked for the AEMS system resource");
    // Init went through the library's option get and set calls, system init, bus init and master
    // volume setup: the options block is the sound system's global state and the master volume is
    // set by the volume update as `(int)(curve(1.0 * 1.0 * 0.0) * 127)` with the default one-point
    // curve.
    assert_eq!(C.with(|s| s.r8(SNDGS + sndgs::INITED)), 1);
    assert_eq!(u16::from_le_bytes([es.opts.borrow()[0x28], es.opts.borrow()[0x29]]), 16);
    assert_ne!(l.heap_region(), 0);
    let want = ((es.response_curve.borrow().get_output_value(0.0) * 127.0).trunc_sat::<i32>()).trunc::<u8>();
    assert_eq!(C.with(|s| s.r8(SNDGS + sndgs::MASTERVOL)), want);
    assert_eq!(es.update_volume(), 0);
    // No system was loaded, so nothing may begin (the library would read the null event table,
    // as the original); a type that is not playing ends without reaching the library.
    assert!(!AEMSEvents::end_sound(&*es, AEMSEvents_AEMSEventType(14)));
    end_timer(&C);
    assert!(es.shutdown());
    assert_eq!(sv.registered.get(), 0);
    assert_eq!(C.with(|s| s.r8(SNDGS + sndgs::INITED)), 0);
    assert_eq!(l.heap_region(), 0);
    set_easnd(None);
    set_aems_services(None);
    ctx().set_rm(None);
}
