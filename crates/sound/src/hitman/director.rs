//! The COM director for the hit-manager sound subsystem.
//! Registers these classes with the director: the hit manager, hit debug info, resource factory, segment track creator, segment data source channel creator, track player, channel, INI file reader, uint32 property-set XML reader (the `hitres` module's class, which `hitres::install` also registers), and hit list.
//! On start, the hit manager and hit debug info become system services, so the framework calls their Init in priority order (the hit manager at priority 499999).
//! Registers the resource factory for resource types 0xDB9A4F83, 0xA3CD96CF, 0x7B1ACFCD and 0xEBFEE345 (0x0B8D821A comes from the INI), and registers the data source channel creator with the sound manager.
//! On pre-app shutdown, shuts down the hit manager and hit debug info.

use std::rc::Rc;

use framework::class_registry::COMDllDirector;
use framework::class_registry::ComClass;

use crate::com::{self, Object};
use crate::ids;
use crate::interfaces::{SndInterface, SoundCreator};
use crate::resources::ResourceFactory;

use super::channel::HitChannel;
use super::creators::{HitSegmentDataSourceChannelCreator, HitSegmentTrackCreator};
use super::debug::HitDebugInfo;
use super::hit_list::HitList;
use super::hitman::HitMan;
use super::ini::HitIniFile;
use super::resource::{HitResourceFactory, register_hit_resource_factory};
use super::track::HitTrackPlayer;

/// `cHitManCOMDirector::GetDirectorID`.
pub const DIRECTOR_ID: u32 = ids::DIRECTOR_HITMAN;

/// The `AddCls` calls made by the director's constructor, in order.
pub const CLASSES: &[ComClass] = &[
    ComClass { clsid: ids::CLSID_HITMAN, create: || HitMan::new() as Rc<dyn Object> },
    ComClass { clsid: ids::CLSID_HITDEBUGINFO, create: || HitDebugInfo::new() as Rc<dyn Object> },
    ComClass { clsid: ids::CLSID_HITRESOURCEFACTORY, create: || HitResourceFactory::new() as Rc<dyn Object> },
    ComClass { clsid: ids::CLSID_HITSEGMENTTRACKCREATOR, create: || HitSegmentTrackCreator::new() as Rc<dyn Object> },
    ComClass {
        clsid: ids::CLSID_HITSEGMENTDATASOURCECHANNELCREATOR,
        create: || HitSegmentDataSourceChannelCreator::new() as Rc<dyn Object>,
    },
    ComClass { clsid: ids::CLSID_HITTRACKPLAYER, create: || HitTrackPlayer::new() as Rc<dyn Object> },
    ComClass { clsid: ids::CLSID_HITCHANNEL, create: || HitChannel::new() as Rc<dyn Object> },
    ComClass { clsid: ids::CLSID_HITINIFILE, create: || HitIniFile::new_empty() as Rc<dyn Object> },
    ComClass {
        clsid: crate::hitres::xml_reader::CLSID_PROPERTY_SET_UINT32_XML_READER,
        create: || crate::hitres::xml_reader::PropertySetUint32XmlReader::new() as Rc<dyn Object>,
    },
    ComClass { clsid: ids::CLSID_HITLIST, create: || HitList::new() as Rc<dyn Object> },
];

/// The director's `AddCls` calls ([`CLASSES`]) in the sound module's registry.
pub fn add_classes() {
    for c in CLASSES {
        com::register_class(c.clsid, c.create);
    }
    com::register::<dyn ResourceFactory>(ids::CLSID_HITRESOURCEFACTORY, || {
        HitResourceFactory::new() as Rc<dyn ResourceFactory>
    });
    com::register::<dyn SoundCreator>(ids::CLSID_HITSEGMENTTRACKCREATOR, || {
        HitSegmentTrackCreator::new() as Rc<dyn SoundCreator>
    });
    com::register::<dyn SoundCreator>(ids::CLSID_HITSEGMENTDATASOURCECHANNELCREATOR, || {
        HitSegmentDataSourceChannelCreator::new() as Rc<dyn SoundCreator>
    });
    com::register::<dyn SndInterface>(ids::CLSID_HITTRACKPLAYER, || HitTrackPlayer::new() as Rc<dyn SndInterface>);
    com::register::<dyn SndInterface>(ids::CLSID_HITCHANNEL, || HitChannel::new() as Rc<dyn SndInterface>);
}

/// This director is added under the root of the COM director tree by the audio director's start-up, so its classes are resolved through the COM framework's class-object lookup and enumeration.
pub fn com_director() -> COMDllDirector {
    let mut d = COMDllDirector::new();
    d.add_classes(CLASSES);
    d
}

/// `cHitManCOMDirector::OnStart`: the two services.
pub fn on_start() -> bool {
    com::add_service(ids::SERVICE_HITMAN, HitMan::new());
    com::add_service(ids::SERVICE_HITDEBUGINFO, HitDebugInfo::new());
    true
}

/// `cHitManCOMDirector::PreAppInit`.
pub fn pre_app_init() -> bool {
    for t in [ids::TYPE_HITPROPERTYSET_2, ids::TYPE_HITTRACKPLAYER, ids::TYPE_HITLIST, ids::TYPE_HITPROPERTYSET] {
        register_hit_resource_factory(ids::CLSID_HITRESOURCEFACTORY, t);
    }
    let c = com::create::<dyn SoundCreator>(ids::CLSID_HITSEGMENTDATASOURCECHANNELCREATOR);
    if let (Some(mgr), Some(c)) = (com::snd_mgr(), c) {
        mgr.register_snd_creator(c);
    }
    true
}

/// `cHitManCOMDirector::PreAppShutdown`.
pub fn pre_app_shutdown() -> bool {
    if let Some(hm) = super::hm() {
        hm.shutdown();
    }
    if let Some(d) = super::hit_debug_info() {
        d.shutdown();
    }
    true
}
