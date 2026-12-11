//! Two sound creators.
//! - Track-segment creator (registered under the INI's [`SndCreators`] section): Create(id) probes each registered group in order for the property sets `{0x0B8D821A, group, id}` and then `{0x0B9EB87E, group, id}`. On a hit it asks the hit manager for a new track player, sets its track definition, resets it and returns it.
//! - Data-source channel creator (class id 724482153, registered during pre-app initialisation): Create(id) gets the data source from the sound manager, makes a channel, calls SetDataSource(ds, 2), sets the channel's -11757634 property to 0xCB954E2C (the channel defaults) with notification, then returns the channel.
//!   Both answer the interface ids 1, 460098328, 989431407 and 1535972124 with the one trait they share (three sub-objects).

use std::cell::RefCell;
use std::rc::Rc;

use crate::com::{self, DynObj, Object};
use crate::gzsound::mgr::SndMgrImpl;
use crate::ids;
use crate::interfaces::*;
use crate::resources;

use super::channel::HitChannel;
use super::regs;

/// The creator's SndDefList / SndDefParserHolder parts: the
/// creator itself (one object here).
fn creator_face<T: SoundCreator>(s: &Rc<T>) -> DynObj {
    framework::answer!(dyn SoundCreator, s.clone())
}

/// `RegisterTrackDefParser`: the parser's definition-parser interface, kept.
fn take_parser(slot: &RefCell<Option<DynObj>>, parser: Option<Rc<dyn Object>>) -> bool {
    let p = parser.and_then(|p| p.clone().by_id(super::IID_IGZSNDDEFPARSER));
    let old = std::mem::replace(&mut *slot.borrow_mut(), p);
    drop(old);
    true
}

pub struct HitSegmentTrackCreator {
    /// f28: groups in registration order.
    groups: RefCell<Vec<u32>>,
    /// f40
    parser: RefCell<Option<DynObj>>,
}

impl HitSegmentTrackCreator {
    /// `CreatecHitSegmentTrackCreator` (CLSID -599401295).
    pub fn new() -> Rc<Self> {
        Rc::new(HitSegmentTrackCreator { groups: RefCell::new(Vec::new()), parser: RefCell::new(None) })
    }

    pub fn groups(&self) -> Vec<u32> {
        self.groups.borrow().clone()
    }

    /// The track definition Create would use for `id` (diagnostics).
    pub fn find_track_def(&self, id: u32) -> Option<Rc<crate::property_set::PropertySet>> {
        let groups = self.groups.borrow().clone();
        for g in groups {
            for t in [ids::TYPE_TRACKDEF, ids::TYPE_TRACKDEF_2] {
                let key = resources::key(t, g, id);
                if let Some(d) = resources::get_property_set(&key) {
                    return Some(d);
                }
            }
        }
        None
    }
}

impl Object for HitSegmentTrackCreator {
    // 1, SndDefList, SoundCreator and SndDefParserHolder: the creator
    framework::interfaces! { HitSegmentTrackCreator {
        dyn Object,
        id super::IID_IGZSNDDEFLIST => creator_face,
        dyn SoundCreator,
        id super::IID_IGZSNDDEFPARSERHOLDER => creator_face,
    } }
}

impl SoundCreator for HitSegmentTrackCreator {
    fn create(&self, id: u32, _a3: u32, _variant: Option<&framework::VariantValue>) -> Option<Rc<dyn SndInterface>> {
        let def = self.find_track_def(id)?;
        let hm = super::hm()?;
        let track = hm.create_track_player();
        track.set_track_def(def);
        track.reset();
        Some(track)
    }

    fn register_sound_def(
        &self,
        group: u32,
        _name: &str,
        _a4: u32,
        _variant: Option<&framework::VariantValue>,
    ) -> bool {
        self.groups.borrow_mut().push(group);
        true
    }

    fn register_track_def_parser(&self, parser: Option<Rc<dyn Object>>) -> bool {
        take_parser(&self.parser, parser)
    }
}

pub struct HitSegmentDataSourceChannelCreator {
    /// f20
    groups: RefCell<Vec<u32>>,
    /// f40
    parser: RefCell<Option<DynObj>>,
    /// f48
    mgr: Option<Rc<SndMgrImpl>>,
}

impl HitSegmentDataSourceChannelCreator {
    /// `CreatecHitSegmentDataSourceChannelCreator` (CLSID 724482153).
    pub fn new() -> Rc<Self> {
        Rc::new(HitSegmentDataSourceChannelCreator {
            groups: RefCell::new(Vec::new()),
            parser: RefCell::new(None),
            mgr: com::snd_mgr(),
        })
    }
}

impl Object for HitSegmentDataSourceChannelCreator {
    // 1, SndDefList, SoundCreator and SndDefParserHolder: the creator
    framework::interfaces! { HitSegmentDataSourceChannelCreator {
        dyn Object,
        id super::IID_IGZSNDDEFLIST => creator_face,
        dyn SoundCreator,
        id super::IID_IGZSNDDEFPARSERHOLDER => creator_face,
    } }
}

impl SoundCreator for HitSegmentDataSourceChannelCreator {
    fn create(
        &self,
        id: u32,
        sound_kind: u32,
        variant: Option<&framework::VariantValue>,
    ) -> Option<Rc<dyn SndInterface>> {
        let mgr = self.mgr.clone().or_else(com::snd_mgr)?;
        let ds = mgr.get_snd_data_source(id, sound_kind, variant)?;
        // A channel exists only when its class is registered.
        if !com::has_class(ids::CLSID_HITCHANNEL) {
            return None;
        }
        let channel = HitChannel::new();
        channel.set_data_source(Some(ds), 2);
        SndRegisterSet::set_register_val(
            &*channel,
            regs::PARENT,
            ids::INSTANCE_HIT_CHANNEL_DEFAULTS.cast_signed(),
            false,
        );
        Some(channel)
    }

    fn register_sound_def(
        &self,
        group: u32,
        _name: &str,
        _a4: u32,
        _variant: Option<&framework::VariantValue>,
    ) -> bool {
        self.groups.borrow_mut().push(group);
        true
    }

    fn register_track_def_parser(&self, parser: Option<Rc<dyn Object>>) -> bool {
        take_parser(&self.parser, parser)
    }
}
