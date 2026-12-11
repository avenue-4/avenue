//! The sound manager service.
//! GetSound(name) hashes the name with `CRC24` (case sensitive) and ORs in 0xFF000000. GetSound(id) answers from the registered sounds first, then asks every sound creator, most recently registered first (registration pushes to the front). It fails while the sound system has no renderer (`NumRenderers()` == 0).
//! Data sources work the same way: registered ones by id, then every data source creator in ascending class id order.
//! The manager is a 250 ms update target. Its update only looks at the front of the auto-play list and drops it when it has stopped playing. PCM players report their real playing state (see `mac::pcm_player`), so auto-played PCM sounds are dropped once they end rather than staying in the list forever.

use framework::collections::HashMap;
use framework::libcxx::UnorderedMap;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

use persist::ResourceKey;

use crate::com::{self, DynObj, Object, thin};
use crate::gzsound::sys::SndSys;
use crate::ids;
use crate::interfaces::*;
use crate::resources;

/// Sound id of a name: `CRC24(name) | 0xFF000000`.
pub fn sound_id_from_name(name: &str) -> u32 {
    framework::crc24(name.as_bytes(), false) | 0xFF00_0000
}

/// Resource key of a sound sample: `{0x2026960B, group, id}`.
pub fn sound_key(group: u32, id: u32) -> ResourceKey {
    resources::key(ids::TYPE_SOUND, group, id)
}

pub struct SndMgrImpl {
    service_id: Cell<u32>,
    running: Cell<bool>,
    /// f38
    init: Cell<bool>,
    /// f40
    sys: RefCell<Option<Rc<SndSys>>>,
    /// systemSndVol
    system_snd_vol: Cell<i32>,
    /// f58: registered sounds by id, a libc++ `unordered_map<unsigned, AutoRefCount<SndInterface>>`
    /// whose node order Shutdown and UnregisterSnd(SndInterface*) walk (B0278).
    sounds: RefCell<UnorderedMap<u32, Rc<dyn SndInterface>>>,
    /// f88: system sound slot → sound id.
    system_snds: RefCell<HashMap<i32, u32>>,
    /// fb8: sound creators, front = most recent.
    creators: RefCell<VecDeque<Rc<dyn SoundCreator>>>,
    /// fd8: auto-play list.
    autoplay: RefCell<VecDeque<Rc<dyn SndInterface>>>,
    /// ff8: data source creators by class id.
    ds_creators: RefCell<BTreeMap<u32, Rc<dyn SndDataSourceCreator>>>,
    /// f118: registered data sources by id.
    data_sources: RefCell<BTreeMap<u32, Rc<dyn SndDataSource>>>,
    /// f150 / f154
    player_2d_clsid: Cell<u32>,
    player_3d_clsid: Cell<u32>,
}

impl SndMgrImpl {
    /// Creates a new sound manager.
    pub fn new() -> Rc<Self> {
        Rc::new(SndMgrImpl {
            service_id: Cell::new(ids::SERVICE_GZSNDMGR),
            running: Cell::new(false),
            init: Cell::new(false),
            sys: RefCell::new(None),
            system_snd_vol: Cell::new(1024),
            sounds: RefCell::new(UnorderedMap::new()),
            system_snds: RefCell::new(HashMap::default()),
            creators: RefCell::new(VecDeque::new()),
            autoplay: RefCell::new(VecDeque::new()),
            ds_creators: RefCell::new(BTreeMap::new()),
            data_sources: RefCell::new(BTreeMap::new()),
            player_2d_clsid: Cell::new(0),
            player_3d_clsid: Cell::new(0),
        })
    }

    pub fn me(self: &Rc<Self>) -> Rc<SndMgrImpl> {
        Rc::clone(self)
    }

    pub fn get_service_id(&self) -> u32 {
        self.service_id.get()
    }
    pub fn set_service_id(&self, id: u32) {
        self.service_id.set(id);
    }
    pub fn get_service_priority(&self) -> i32 {
        ids::PRIORITY_GZSNDMGR
    }
    pub fn is_service_running(&self) -> bool {
        self.running.get()
    }
    pub fn set_service_running(&self, b: bool) {
        self.running.set(b);
    }

    /// Takes the sound system and registers the manager as a 250 ms update target.
    pub fn init(self: &Rc<Self>) -> bool {
        if self.init.get() {
            return true;
        }
        self.init.set(true);
        let sys = com::snd_sys();
        *self.sys.borrow_mut() = sys.clone();
        let Some(sys) = sys else { return false };
        let me: Rc<dyn SndUpdateTarget> = self.clone();
        sys.register_target(me, 250);
        true
    }

    /// Clears the auto-play list, system sounds, registered sounds, creators and data source creators.
    pub fn shutdown(&self) -> bool {
        let a: Vec<_> = self.autoplay.borrow_mut().drain(..).collect();
        drop(a);
        self.system_snds.borrow_mut().clear();
        // Clearing the sound map releases its nodes from the first one, in list order. The entries are taken out first so no borrow is held while a sound is released.
        let s: Vec<_> = {
            let mut m = self.sounds.borrow_mut();
            let ids: Vec<u32> = m.keys().copied().collect();
            let v = ids.iter().filter_map(|id| m.remove(id)).collect();
            m.clear();
            v
        };
        drop(s);
        let c: Vec<_> = self.creators.borrow_mut().drain(..).collect();
        drop(c);
        let d = std::mem::take(&mut *self.ds_creators.borrow_mut());
        drop(d);
        self.init.set(false);
        true
    }

    // -- system sounds ------------------------------------------------------

    pub fn set_system_snd_vol(&self, v: i32) {
        self.system_snd_vol.set(v);
    }
    pub fn get_system_snd_vol(&self) -> i32 {
        self.system_snd_vol.get()
    }
    /// SystemSndID(n): the sound id of slot n, 0 when unset.
    pub fn system_snd_id(&self, n: i32) -> u32 {
        self.system_snds.borrow().get(&n).copied().unwrap_or(0)
    }
    /// SetSystemSndID(n, id): replaces the slot (erase + insert).
    pub fn set_system_snd_id(&self, n: i32, id: u32) {
        self.system_snds.borrow_mut().insert(n, id);
    }

    /// GetResource(key) on the persist resource manager.
    pub fn get_resource(&self, key: &ResourceKey) -> Option<resources::Resource> {
        resources::get_resource(key)
    }

    // -- registered sounds --------------------------------------------------

    /// RegisterSnd(snd, id): inserted only when the id is free.
    pub fn register_snd(&self, snd: Rc<dyn SndInterface>, id: u32) {
        self.sounds.borrow_mut().insert(id, snd);
    }
    /// The ids of f58, in its node order (Shutdown's and `UnregisterSnd`'s walk).
    pub fn registered_snd_ids(&self) -> Vec<u32> {
        self.sounds.borrow().keys().copied().collect()
    }
    pub fn unregister_snd_id(&self, id: u32) {
        let old = self.sounds.borrow_mut().remove(&id);
        drop(old);
    }
    pub fn unregister_snd(&self, snd: &Rc<dyn SndInterface>) {
        let addr = thin(snd);
        // Unregistering a sound removes the first match in the map's node order.
        let key = self.sounds.borrow().iter().find(|(_, s)| thin(s) == addr).map(|(k, _)| *k);
        if let Some(k) = key {
            let old = self.sounds.borrow_mut().remove(&k);
            drop(old);
        }
    }

    // -- creators -----------------------------------------------------------

    /// `RegisterSndCreator`: removed first, then pushed to the front.
    pub fn register_snd_creator(&self, c: Rc<dyn SoundCreator>) -> bool {
        self.remove_snd_creator(&c);
        self.creators.borrow_mut().push_front(c);
        true
    }

    pub fn remove_snd_creator(&self, c: &Rc<dyn SoundCreator>) -> bool {
        let addr = thin(c);
        let mut v = self.creators.borrow_mut();
        match v.iter().position(|x| thin(x) == addr) {
            Some(i) => {
                let old = v.remove(i);
                drop(v);
                drop(old);
                true
            }
            None => false,
        }
    }

    /// GetSound(StringInterface&, …): CRC24(name) | 0xFF000000.
    pub fn get_sound_by_name(
        &self,
        name: &str,
        flags: u32,
        variant: Option<&framework::VariantValue>,
        iid: u32,
    ) -> Option<DynObj> {
        self.get_sound(sound_id_from_name(name), flags, variant, iid)
    }

    /// GetSound(id, a3, variant, iid): the boundary form of [`Self::get_snd`], answering the interface `iid` of the sound. A creator whose sound does not answer `iid` is skipped.
    pub fn get_sound(
        &self,
        id: u32,
        flags: u32,
        variant: Option<&framework::VariantValue>,
        iid: u32,
    ) -> Option<DynObj> {
        let sys = self.sys.borrow().clone().or_else(com::snd_sys)?;
        if sys.num_renderers() == 0 {
            return None;
        }
        let registered = self.sounds.borrow().get(&id).cloned();
        if let Some(s) = registered {
            return s.by_id(iid);
        }
        let creators: Vec<_> = self.creators.borrow().iter().cloned().collect();
        for c in creators {
            if let Some(r) = c.create(id, flags, variant).and_then(|s| s.by_id(iid)) {
                return Some(r);
            }
        }
        None
    }

    /// The sound `id`: the registered one, else the first one a creator makes (most recently registered creator first). `None` without a renderer.
    pub fn get_snd(
        &self,
        id: u32,
        flags: u32,
        variant: Option<&framework::VariantValue>,
    ) -> Option<Rc<dyn SndInterface>> {
        let sys = self.sys.borrow().clone().or_else(com::snd_sys)?;
        if sys.num_renderers() == 0 {
            return None;
        }
        let registered = self.sounds.borrow().get(&id).cloned();
        if registered.is_some() {
            return registered;
        }
        let creators: Vec<_> = self.creators.borrow().iter().cloned().collect();
        creators.into_iter().find_map(|c| c.create(id, flags, variant))
    }

    /// [`Self::get_snd`] by name: CRC24(name) | 0xFF000000.
    pub fn get_snd_by_name(
        &self,
        name: &str,
        flags: u32,
        variant: Option<&framework::VariantValue>,
    ) -> Option<Rc<dyn SndInterface>> {
        self.get_snd(sound_id_from_name(name), flags, variant)
    }

    // -- auto play ------------------------------------------------------------

    pub fn add_snd_to_auto_play_list(&self, snd: Rc<dyn SndInterface>) -> bool {
        self.autoplay.borrow_mut().push_back(snd);
        true
    }

    /// SndAutoPlay(id, volume): registered sound or GetSound(id), added to
    /// the auto-play list, then Play(volume, false, 1).
    pub fn snd_auto_play_vol(&self, id: u32, volume: i32) -> bool {
        let registered = self.sounds.borrow().get(&id).cloned();
        let snd = match registered {
            Some(s) => s,
            None => match self.get_snd(id, 0, None) {
                Some(s) => s,
                None => return false,
            },
        };
        self.add_snd_to_auto_play_list(snd.clone());
        snd.play(volume, false, 1)
    }

    /// SndAutoPlay(id) at the system sound volume.
    pub fn snd_auto_play(&self, id: u32) -> bool {
        self.snd_auto_play_vol(id, self.system_snd_vol.get())
    }

    /// SystemSndAutoPlay(n, volume): the sound of slot n (0 when unset).
    pub fn system_snd_auto_play_vol(&self, n: u32, volume: i32) -> bool {
        let id = self.system_snds.borrow().get(&(n.cast_signed())).copied().unwrap_or(0);
        self.snd_auto_play_vol(id, volume)
    }

    pub fn system_snd_auto_play(&self, n: u32) -> bool {
        self.system_snd_auto_play_vol(n, self.system_snd_vol.get())
    }

    /// Size of the auto-play list (diagnostics).
    pub fn auto_play_list_len(&self) -> usize {
        self.autoplay.borrow().len()
    }

    // -- data sources -----------------------------------------------------------

    /// RegisterSndDataSourceCreator(c, clsid): replaces the creator of that class id.
    pub fn register_snd_data_source_creator(&self, c: Rc<dyn SndDataSourceCreator>, clsid: u32) -> bool {
        self.remove_snd_data_source_creator_id(clsid);
        self.ds_creators.borrow_mut().insert(clsid, c);
        true
    }

    pub fn remove_snd_data_source_creator(&self, c: &Rc<dyn SndDataSourceCreator>) -> bool {
        let addr = thin(c);
        let key = self.ds_creators.borrow().iter().find(|(_, x)| thin(x) == addr).map(|(k, _)| *k);
        match key {
            Some(k) => {
                let old = self.ds_creators.borrow_mut().remove(&k);
                drop(old);
                true
            }
            None => false,
        }
    }

    pub fn remove_snd_data_source_creator_id(&self, clsid: u32) -> bool {
        let old = self.ds_creators.borrow_mut().remove(&clsid);
        old.is_some()
    }

    /// GetSndDataSourceCreator(clsid): the creator registered under that class id.
    pub fn get_snd_data_source_creator(&self, clsid: u32) -> Option<Rc<dyn SndDataSourceCreator>> {
        self.ds_creators.borrow().get(&clsid).cloned()
    }

    /// GetSndDataSource(id, a3, variant): registered data source, else
    /// the creators in ascending class id order.
    pub fn get_snd_data_source(
        &self,
        id: u32,
        flags: u32,
        variant: Option<&framework::VariantValue>,
    ) -> Option<Rc<dyn SndDataSource>> {
        let registered = self.data_sources.borrow().get(&id).cloned();
        if registered.is_some() {
            return registered;
        }
        let creators: Vec<_> = self.ds_creators.borrow().values().cloned().collect();
        creators.into_iter().find_map(|c| c.create_snd_data_source(id, flags, variant))
    }

    /// RegisterSndDataSource(ds, id): inserted only when the id is free.
    pub fn register_snd_data_source(&self, ds: Rc<dyn SndDataSource>, id: u32) {
        self.data_sources.borrow_mut().entry(id).or_insert(ds);
    }

    pub fn unregister_snd_data_source_id(&self, id: u32) {
        let old = self.data_sources.borrow_mut().remove(&id);
        drop(old);
    }

    pub fn unregister_snd_data_source(&self, ds: &Rc<dyn SndDataSource>) {
        let addr = thin(ds);
        let key = self.data_sources.borrow().iter().find(|(_, x)| thin(x) == addr).map(|(k, _)| *k);
        if let Some(k) = key {
            let old = self.data_sources.borrow_mut().remove(&k);
            drop(old);
        }
    }

    // -- default players --------------------------------------------------------

    pub fn set_default_snd_data_source_player_2d_class_id(&self, clsid: u32) -> bool {
        self.player_2d_clsid.set(clsid);
        true
    }
    pub fn get_default_snd_data_source_player_2d_class_id(&self) -> u32 {
        self.player_2d_clsid.get()
    }
    pub fn set_default_snd_data_source_player_3d_class_id(&self, clsid: u32) -> bool {
        self.player_3d_clsid.set(clsid);
        true
    }
    pub fn get_default_snd_data_source_player_3d_class_id(&self) -> u32 {
        self.player_3d_clsid.get()
    }
}

crate::concrete_face!(SndMgrImpl = ids::IID_IGZSNDMGR);

impl Object for SndMgrImpl {
    // Exposes the sound manager interface, then the system service and base unknown interfaces (ID 1). The update-target part is handed to RegisterTarget directly, never through the interface lookup.
    framework::interfaces! { SndMgrImpl {
        dyn Object,
        id ids::IID_IGZSNDMGR => |s| s.clone() as framework::DynObj,
        id ids::IID_IGZSYSTEMSERVICE => |s| s.clone() as framework::DynObj,
    } }
}

impl SndUpdateTarget for SndMgrImpl {
    /// Drops the front of the auto-play list when it is no longer playing.
    fn update(&self, _dt: i32) -> bool {
        let front = self.autoplay.borrow().front().cloned();
        if let Some(s) = front
            && !s.is_playing()
        {
            let old = self.autoplay.borrow_mut().pop_front();
            drop(old);
        }
        false
    }
}

/// A completion function object that does nothing (interface answers 456538054 and 1).
pub struct CompletionObj;

/// IID cCompletionObj answers besides Object.
pub const IID_COMPLETIONOBJ: u32 = 456538054;

impl CompletionObj {
    pub fn new() -> Rc<Self> {
        Rc::new(CompletionObj)
    }
}

impl Object for CompletionObj {
    framework::interfaces! { CompletionObj {
        dyn SndCompletionFunctionObject,
        dyn Object,
    } }
}

impl SndCompletionFunctionObject for CompletionObj {
    fn do_completion_function(&self, _snd: Option<Rc<dyn SndInterface>>) {}
}

#[cfg(test)]
mod tests;
