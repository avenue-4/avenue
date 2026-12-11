//! Control group for a set of sound tracks, created with a volume of 1024.
//! It only stores the ids of its tracks, a volume, an id and a name.
//! All other sound-interface methods are stubs that return fixed values.
//! Tracks read the group's volume in `PlayPause`; a group at volume 0 keeps them from starting.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;

use crate::com::Object;
use crate::interfaces::{SndDup, SndInterface, SndStreamingType};

pub struct HitControlGroup {
    /// f18
    id: Cell<u32>,
    /// f1c
    volume: Cell<i32>,
    /// f20: set<int> of track ids.
    tracks: RefCell<BTreeSet<i32>>,
    /// f38
    name: RefCell<String>,
}

impl HitControlGroup {
    pub fn new(id: i32) -> Rc<Self> {
        Rc::new(HitControlGroup {
            id: Cell::new(id.cast_unsigned()),
            volume: Cell::new(1024),
            tracks: RefCell::new(BTreeSet::new()),
            name: RefCell::new(String::new()),
        })
    }

    /// AddTrack(int): inserted into the set.
    pub fn add_track(&self, t: i32) {
        self.tracks.borrow_mut().insert(t);
    }

    pub fn tracks(&self) -> Vec<i32> {
        self.tracks.borrow().iter().copied().collect()
    }

    /// `AsSnd`.
    pub fn as_igzsnd(self: &Rc<Self>) -> Option<Rc<dyn SndInterface>> {
        Some(Rc::clone(self) as Rc<dyn SndInterface>)
    }

    /// SetRegisterVal(int, int) / (int, int, bool): return 0.
    pub fn set_register_val(&self, _id: i32, _v: i32) -> bool {
        false
    }
    /// `GetRegisterVal`: 0.
    pub fn get_register_val(&self, _id: i32) -> i32 {
        0
    }
    /// RegisterVal(int): 1.
    pub fn register_val(&self, _id: i32) -> i32 {
        1
    }
}

// cIHitControlGroup has this single implementation and no CLSID: the
// concrete face is keyed by the interface's IID.
crate::concrete_face!(HitControlGroup = super::IID_IHITCONTROLGROUP);

impl Object for HitControlGroup {
    framework::interfaces! { HitControlGroup {
        id super::IID_IHITCONTROLGROUP => |s| s.clone() as framework::DynObj,
        dyn Object,
    } }
}

impl SndInterface for HitControlGroup {
    fn init(&self) -> bool {
        true
    }
    fn shutdown(&self) -> bool {
        true
    }
    fn play(&self, _v: i32, _l: bool, _d: SndDup) -> bool {
        false
    }
    fn play_args(&self, _a: i32, _b: i32, _c: i32, _d: i32) -> bool {
        true
    }
    fn is_playing(&self) -> bool {
        true
    }
    fn stop(&self) -> bool {
        true
    }
    fn kill(&self) -> bool {
        true
    }
    fn stop_all_instances(&self) -> bool {
        false
    }
    fn get_use_count(&self) -> i32 {
        0
    }
    fn get_id(&self) -> u32 {
        self.id.get()
    }
    fn set_id(&self, id: u32) {
        self.id.set(id);
    }
    fn load(&self) -> bool {
        true
    }
    fn unload(&self) -> bool {
        true
    }
    fn is_loaded(&self) -> bool {
        true
    }
    fn pause(&self, _b: bool) -> bool {
        true
    }
    fn unpause(&self) -> bool {
        true
    }
    fn is_paused(&self) -> bool {
        true
    }
    fn get_volume(&self) -> i32 {
        self.volume.get()
    }
    fn set_volume(&self, v: i32) -> bool {
        self.volume.set(v);
        true
    }
    fn fade_volume(&self, _f: i32, _t: i32, _ms: u32, _e: bool) -> bool {
        false
    }
    fn is_fading(&self) -> bool {
        false
    }
    fn get_pan(&self) -> i32 {
        0
    }
    fn set_pan(&self, _p: i32) -> bool {
        true
    }
    fn get_frequency(&self) -> i32 {
        0
    }
    fn set_frequency(&self, _f: i32) -> bool {
        false
    }
    fn get_original_frequency(&self) -> i32 {
        0
    }
    fn set_effects_type(&self, _t: i32, _x: u32) -> bool {
        true
    }
    fn set_effects_level(&self, _l: i32, _x: u32) -> bool {
        true
    }
    fn get_sound_priority(&self) -> i32 {
        0
    }
    fn set_sound_priority(&self, _p: i32) {}
    fn set_name(&self, name: &str) -> bool {
        *self.name.borrow_mut() = name.to_string();
        true
    }
    fn get_name(&self) -> Option<String> {
        Some(self.name.borrow().clone())
    }
    fn set_sound_file(&self, _p: &str, _s: SndStreamingType) -> bool {
        false
    }
}
