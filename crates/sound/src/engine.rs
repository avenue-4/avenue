//! Boot sequence of the sound module as the application drives it.
//! 1. Registers the class of every director (`Sound`, `SndSysMac`, `HitMan` with its property-set serializers, Freshness, and the radio classes of the COM director), plus the `Persist` class the sound INI needs.
//! 2. The COM director's `OnStart` adds itself as a hook, then for `Sound`, `SndSysMac`, `HitMan` and Freshness, in that order, adds the director and runs its `OnStart`. `Sound` adds the sound system and sound manager as system services, `SndSysMac` adds the Mac sound system, and `HitMan` adds the hit manager and hit debug info. `Sound` and `HitMan` hook themselves; `SndSysMac` and Freshness do not.
//! 3. The framework initialises the system services. Adding a service inserts it after those of equal priority. Init walks the list from the end, Shutdown from the start, and the running flag is set after a successful Init or Shutdown. With priorities of 500000 (sound system), 500000 (Mac sound system), 499999 (hit manager), 499998 (sound manager) and 499998 (hit debug info), Init runs the Mac sound system, sound system, hit manager, hit debug info, then sound manager.
//! 4. Pre-app-init hooks run in registration order (the framework appends them to a list and walks it from the front). Only `HitMan` has one: it sets up resource factories and the data-source channel creator.
//! 5. Post-app-init hooks run in the same order. The COM director goes first: it reads the sound INI (`ids::KEY_SOUND_INI`) through the INI's default-entry enumeration. Then, only when the INI was found and enumeration returned true, it gets the radio class object (class ID 1560009663), runs its Init, and adds it as a system service. Then `Sound` runs its post-app-init (the property cache's global instance).
//! 6. Shutdown: pre-app-shutdown hooks run in order (`Sound` disables updates, and `HitMan` shuts down the hit manager and hit debug info). Then the services' Shutdown runs from the start of the list: the radio (priority 499990), sound manager, hit debug info, hit manager, sound system, then Mac sound system.
//!    Not here: the rest of the game layer (the COM director's sound manager, listener and sem manager, and the sound event handler), which belongs to the game. The sem manager's Init swaps `HitMan`'s two default sems for the game's emanation models and adds sem 0x0A63A543. Without it, tracks use the default sems and the 178 definitions with sem 0x0A63A543 get none (docs/reference/sound.md).
//!    [`crate::radio::director::audio_event_handler_init`] mirrors the radio calls of the event handler's Init, for hosts that want music.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::clock;
use crate::com;
use crate::freshness;
use crate::gzsound;
use crate::gzsound::mgr::SndMgrImpl;
use crate::gzsound::sys::SndSys;
use crate::hitman;
use crate::hitman::debug::HitDebugInfo;
use crate::hitman::hitman::HitMan;
use crate::hitres;
use crate::ids;
use crate::mac;
use crate::mac::sys_mac::SndSysMac;
use crate::radio;
use crate::radio::radio::Radio;
use crate::resources;
use framework::cast::*;

/// What the application provides to the sound module.
#[derive(Clone, Debug, Default)]
pub struct BootConfig {
    /// .dat files registered with the resource manager before the
    /// directors run (the game registers its data files first).
    pub dat_files: Vec<PathBuf>,
    /// The file system's data directory, with its trailing separator. `None` behaves like a missing file-system service: no radio stations, and no .hit file path prefix.
    pub data_directory: Option<String>,
    /// The file system's application directory, with its trailing separator. The hit track data block's filename setter uses it to make .hit file names absolute. `None` means empty.
    pub app_directory: Option<String>,
    /// LanguageManagerInterface's current language (the radio's Init); 1 is
    /// English, the language manager's default.
    pub language: u32,
}

impl BootConfig {
    /// The installed game: Sound.dat (sounds, tracks, hit lists, scores) and
    /// `SimCity_1.dat` (the sound INI), `GameData` as the data directory.
    pub fn installed_game() -> Option<BootConfig> {
        let dir = crate::testdata::game_dir()?;
        let mut data_directory = dir.to_string_lossy().into_owned();
        data_directory.push('/');
        Some(BootConfig {
            dat_files: vec![dir.join("Sound.dat"), dir.join("SimCity_1.dat")],
            data_directory: Some(data_directory),
            app_directory: None,
            language: 1,
        })
    }
}

/// One entry of the framework's system service list.
struct Service {
    name: &'static str,
    priority: i32,
    init: Box<dyn Fn() -> bool>,
    shutdown: Box<dyn Fn() -> bool>,
    set_running: Box<dyn Fn(bool)>,
}

/// Framework's system service list, as far as the sound services go.
#[derive(Default)]
struct Services {
    list: Vec<Service>,
}

impl Services {
    /// `AddSystemService`: after the services of lower or equal priority.
    fn add(&mut self, s: Service) {
        let at = self.list.iter().position(|x| x.priority > s.priority).unwrap_or(self.list.len());
        self.list.insert(at, s);
    }

    /// The framework's Init: from the end of the list.
    fn init_all(&self) {
        for s in self.list.iter().rev() {
            if (s.init)() {
                (s.set_running)(true);
            }
        }
    }

    /// The framework's Shutdown: from the start of the list.
    fn shutdown_all(&self) {
        for s in &self.list {
            if (s.shutdown)() {
                (s.set_running)(false);
            }
        }
    }

    fn names(&self) -> Vec<&'static str> {
        self.list.iter().map(|s| s.name).collect()
    }
}

/// The running sound services.
pub struct SoundEngine {
    pub sys: Rc<SndSys>,
    pub mgr: Rc<SndMgrImpl>,
    pub renderer: Rc<SndSysMac>,
    pub hitman: Rc<HitMan>,
    pub debug_info: Rc<HitDebugInfo>,
    /// Radio, when its Init succeeded (it needs the data directory).
    pub radio: Option<Rc<Radio>>,
    services: RefCell<Services>,
    last_tick: Cell<u64>,
}

/// Registers the classes of every director (their `AddCls` calls) and the
/// stand-ins for the `Persist` classes the sound INI creates.
pub fn add_classes() {
    gzsound::director::add_classes();
    mac::director::add_classes();
    hitman::director::add_classes();
    // cHitManCOMDirector's AddCls of cPropertySetUint32XmlReader and the
    // HitFactory serializers behind cHitPropertySet(Track)Resource.
    hitres::install();
    freshness::director::add_classes();
    radio::director::add_classes();
    hitman::ini::register_persist_stand_ins();
}

/// The four child directors the COM director adds under the framework's COM root, in this order: `Sound`, `SndSysMac`, `HitMan`, Freshness. Their `OnStart` runs in [`boot_with`] (module notes of `avenue::app::sound`).
pub fn com_directors() -> [framework::class_registry::COMDllDirector; 4] {
    [
        gzsound::director::com_director(),
        mac::director::com_director(),
        hitman::director::com_director(),
        freshness::director::com_director(),
    ]
}

/// Boots the sound module with the given .dat files registered as segments
/// and no data directory.
pub fn boot(dat_files: &[&Path]) -> std::io::Result<SoundEngine> {
    boot_with(&BootConfig {
        dat_files: dat_files.iter().map(|p| p.to_path_buf()).collect(),
        data_directory: None,
        app_directory: None,
        language: 1,
    })
}

/// Boots the sound module the way the application does (see the module
/// notes for the order).
pub fn boot_with(cfg: &BootConfig) -> std::io::Result<SoundEngine> {
    for p in &cfg.dat_files {
        resources::add_dat_file(p)?;
    }
    if let Some(dir) = &cfg.data_directory {
        com::add_service::<String>(ids::SERVICE_FILESYSTEM, dir.clone());
    }
    if let Some(dir) = &cfg.app_directory {
        com::add_service(ids::SERVICE_FILESYSTEM, crate::rzutil::AppDirectory(dir.clone()));
    }
    add_classes();

    // The COM director's OnStart runs the sub-directors in order.
    gzsound::director::on_start();
    mac::director::on_start();
    hitman::director::on_start();
    freshness::director::on_start();

    let missing = |what: &str| std::io::Error::other(format!("no {what}"));
    let sys = com::snd_sys().ok_or_else(|| missing("cGZSndSys"))?;
    let mgr = com::snd_mgr().ok_or_else(|| missing("cGZSndMgr"))?;
    let renderer =
        com::get_service::<Rc<SndSysMac>>(ids::SERVICE_GZSNDSYSMAC).ok_or_else(|| missing("cGZSndSysMac"))?;
    let hm = hitman::hm().ok_or_else(|| missing("cHitMan"))?;
    let debug_info = hitman::hit_debug_info().ok_or_else(|| missing("cHitDebugInfo"))?;

    // AddSystemService calls, in the order the directors made them.
    let mut services = Services::default();
    {
        let (a, b, c) = (sys.clone(), sys.clone(), sys.clone());
        services.add(Service {
            name: "cGZSndSys",
            priority: sys.get_service_priority(),
            init: Box::new(move || a.init()),
            shutdown: Box::new(move || b.shutdown()),
            set_running: Box::new(move |r| c.set_service_running(r)),
        });
    }
    {
        let (a, b, c) = (mgr.clone(), mgr.clone(), mgr.clone());
        services.add(Service {
            name: "cGZSndMgr",
            priority: mgr.get_service_priority(),
            init: Box::new(move || a.init()),
            shutdown: Box::new(move || b.shutdown()),
            set_running: Box::new(move |r| c.set_service_running(r)),
        });
    }
    {
        let (a, b, c) = (renderer.clone(), renderer.clone(), renderer.clone());
        services.add(Service {
            name: "cGZSndSysMac",
            priority: renderer.get_service_priority(),
            init: Box::new(move || a.init()),
            shutdown: Box::new(move || b.shutdown()),
            set_running: Box::new(move |r| c.set_service_running(r)),
        });
    }
    {
        let (a, b, c) = (hm.clone(), hm.clone(), hm.clone());
        services.add(Service {
            name: "cHitMan",
            priority: hm.get_service_priority(),
            init: Box::new(move || a.init()),
            shutdown: Box::new(move || b.shutdown()),
            set_running: Box::new(move |r| c.set_service_running(r)),
        });
    }
    {
        let (a, b) = (debug_info.clone(), debug_info.clone());
        services.add(Service {
            name: "cHitDebugInfo",
            priority: debug_info.get_service_priority(),
            init: Box::new(move || a.init()),
            shutdown: Box::new(move || b.shutdown()),
            set_running: Box::new(|_| {}),
        });
    }
    services.init_all();

    // HookPreAppInit (hook order: Audio, Sound, HitMan; only HitMan
    // has one).
    hitman::director::pre_app_init();

    // HookPostAppInit: the COM director's post-app-init runs first.
    let (t, g, i) = ids::KEY_SOUND_INI;
    let ini_ok = match resources::read_record(&resources::key(t, g, i)) {
        Some(ini) => hitman::ini::HitIniFile::new(&ini).enum_default_entries(),
        None => false,
    };
    let radio = if ini_ok { radio::director::post_app_init(cfg.data_directory.as_deref(), cfg.language) } else { None };
    if let Some(r) = &radio {
        let (a, b, c) = (r.clone(), r.clone(), r.clone());
        services.add(Service {
            name: "cRZRadio",
            priority: r.get_service_priority(),
            init: Box::new(move || a.init()),
            shutdown: Box::new(move || b.shutdown()),
            set_running: Box::new(move |v| c.set_service_running(v)),
        });
    }
    // then `Sound`'s post-app-init.
    gzsound::director::post_app_init();

    Ok(SoundEngine {
        sys,
        mgr,
        renderer,
        hitman: hm,
        debug_info,
        radio,
        services: RefCell::new(services),
        last_tick: Cell::new(clock::now_ms()),
    })
}

/// One service of the sound engine as the framework's service list holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameworkService {
    pub class_name: &'static str,
    pub id: u32,
    pub priority: i32,
    /// Adds it to the framework's tick list and to its idle list.
    pub ticks_and_idles: bool,
}

impl SoundEngine {
    /// The services the framework lists besides the sound system (which the host's pump stands for).
    /// These are what the registry census reads from `Framework`'s service list.
    /// Unlike the original game, the engine keeps its own system-service list and has already run every Init (`boot_with`),
    /// so the host adds these to the framework as passive entries.
    /// The engine's pump keeps driving them.
    /// IDs and priorities are those of each service's constructor.
    pub fn framework_services(&self) -> Vec<FrameworkService> {
        let mut v = vec![
            FrameworkService {
                class_name: "cGZSndSysMac",
                id: self.renderer.get_service_id(),
                priority: self.renderer.get_service_priority(),
                ticks_and_idles: false,
            },
            FrameworkService {
                class_name: "cHitMan",
                id: self.hitman.get_service_id(),
                priority: self.hitman.get_service_priority(),
                ticks_and_idles: false,
            },
            FrameworkService {
                class_name: "cHitDebugInfo",
                id: self.debug_info.get_service_id(),
                priority: self.debug_info.get_service_priority(),
                ticks_and_idles: false,
            },
            FrameworkService {
                class_name: "cGZSndMgr",
                id: self.mgr.get_service_id(),
                priority: self.mgr.get_service_priority(),
                ticks_and_idles: false,
            },
        ];
        if self.radio.is_some() {
            v.push(FrameworkService {
                class_name: "cRZRadio",
                id: radio::SERVICE_RADIO,
                priority: radio::PRIORITY_RADIO,
                ticks_and_idles: true,
            });
        }
        v
    }

    /// Drives the 20 ms sound timer and the SDL fade timers, then the
    /// framework tick of the services that asked for it (the radio's
    /// `AddToTick`); call often from the host loop.
    pub fn pump(&self) {
        self.sys.pump();
        let now = clock::now_ms();
        let dt = now.saturating_sub(self.last_tick.replace(now)).trunc::<u32>();
        if let Some(r) = &self.radio
            && r.is_ticking()
        {
            r.on_tick(dt);
        }
    }

    /// The services in the framework's list order (Init runs them from the
    /// end, Shutdown from the start).
    pub fn service_order(&self) -> Vec<&'static str> {
        self.services.borrow().names()
    }

    /// `HookPreAppShutdown`, then the services' Shutdown.
    pub fn shutdown(&self) {
        gzsound::director::pre_app_shutdown();
        hitman::director::pre_app_shutdown();
        self.services.borrow().shutdown_all();
    }
}

#[cfg(test)]
mod framework_service_tests {
    use super::*;

    /// Checks the (ID, priority) of every framework service other than the sound system, against the expected registry listing.
    #[test]
    fn service_ids_and_priorities_are_the_censuses() {
        assert_eq!((ids::SERVICE_GZSNDSYSMAC, ids::PRIORITY_GZSNDSYSMAC), (0xe9d2_7715, 500_000));
        assert_eq!((ids::SERVICE_HITMAN, ids::PRIORITY_HITMAN), (0x1b2c_e671, 499_999));
        assert_eq!(ids::SERVICE_HITDEBUGINFO, 0xfbc9_cd04);
        assert_eq!((ids::SERVICE_GZSNDMGR, ids::PRIORITY_GZSNDMGR), (0x1af8_5bfb, 499_998));
        assert_eq!((radio::SERVICE_RADIO, radio::PRIORITY_RADIO), (0x1d07_b39f, 499_990));
        assert_eq!((ids::SERVICE_GZSNDSYS, ids::PRIORITY_GZSNDSYS), (0x23ce_cba0, 500_000));
    }
}

#[cfg(test)]
mod com_director_tests {
    use super::*;

    /// Checks the 24 sound class IDs. The COM director's `OnStart` adds the `Sound`, `SndSysMac`, `HitMan` and Freshness directors under the COM root. Their `AddCls` registrations (each constructor's, in order) are therefore listed by the root's enumeration and creatable through its class-object lookup, not only through the sound module's own registry.
    #[test]
    fn sound_directors_are_gzcom_directors() {
        let mut root = framework::class_registry::COMDllDirector::new();
        for d in com_directors() {
            root.add_director(d);
        }
        let mut listed = Vec::new();
        root.enum_class_objects(&mut |clsid, _| listed.push(clsid));
        let expected: [u32; 24] = [
            // SoundCOMDirector
            0xe41ce9fd, 0x7af85b98, 0xdc1f73d6, 0x9d4c6b95, 0x7dc495cc, 0xbdf613b4,
            // SndSysMacCOMDirector
            0xfded7f31, 0xfded7f34, 0xe9d28415, // cHitManCOMDirector
            0x7b1bd993, 0x3bc9e6e0, 0x5b945038, 0xdc45dcb1, 0x2b2eb869, 0xa3cd96cf, 0x3b1ea5be, 0x3d802d67, 0xaba06ef4,
            0x7b1acfcd, // cFreshnessCOMDirector
            0x3c1cf59e, 0x5c1cf5a3, 0xbdda72dd, 0x7dd9c9f2, 0xbdd9d7a5,
        ];
        let mut sorted = listed.clone();
        sorted.sort_unstable();
        let mut want = expected.to_vec();
        want.sort_unstable();
        assert_eq!(sorted, want);
        assert!(root.get_class_object_rc(ids::CLSID_HITLIST, ids::IID_IGZUNKNOWN).is_some());
    }
}
