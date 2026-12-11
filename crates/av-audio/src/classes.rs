//! `CLASSES`: the CLSIDs of this crate's classes and their `COM_Create<Class>` constructors, in the order the director registers them.
//! The director registers them from this table (`add_classes`); the test facade reads it too (`World::builder().classes(av_audio::CLASSES)`, docs/CONTRACT-TESTS.md).
//! Not here: the two radio classes registered by the same constructor, and objects of the `sound` crate (framework COM classes). The director adds the radio classes itself, between the listener and the first filter.

use std::rc::Rc;

use framework::Object;
use framework::class_registry::ComClass;

use crate::audio_ambience_filters as filters;

/// (CLSID, `COM_Create<Class>`), in the director's `AddCls` order.
pub const CLASSES: &[ComClass] = &[
    // AudioSemManager
    ComClass::new(0xaa355871, || -> Rc<dyn Object> { crate::audio_emanation_model::AudioSemManager::create() }),
    // AudioScapeManager
    ComClass::new(0x29e2797f, || -> Rc<dyn Object> { crate::audio_scape_manager::AudioScapeManager::create() }),
    // AudioEventHandler
    ComClass::new(0xbdb6171e, || -> Rc<dyn Object> {
        crate::audio_com_director::ComEventHandler::create(crate::audio_event_handler::AudioEventHandler::create())
    }),
    // AudioEventHandlerDisasterFire
    ComClass::new(0x69e500bc, || -> Rc<dyn Object> {
        crate::audio_event_handler_disaster_fire::AudioEventHandlerDisasterFire::create()
    }),
    // AudioAmbienceManager
    ComClass::new(0x6a12f51c, || -> Rc<dyn Object> { crate::audio_ambience_manager::AudioAmbienceManager::create() }),
    // AudioSoundManager
    ComClass::new(0x4a47dc0d, || -> Rc<dyn Object> { crate::audio_sound_manager::AudioSoundManager::create() }),
    // AudioListener
    ComClass::new(0xca4a66b9, || -> Rc<dyn Object> { crate::audio_listener::AudioListener::create() }),
    // cAmbienceFilterIsDay
    ComClass::new(0xca426982, || -> Rc<dyn Object> { filters::AmbienceFilterIsDay::create() }),
    // cAmbienceFilterIsNight
    ComClass::new(0x8a401e0f, || -> Rc<dyn Object> { filters::AmbienceFilterIsNight::create() }),
    // cAmbienceFilterIsZoom5
    ComClass::new(0x2a426986, || -> Rc<dyn Object> { filters::AmbienceFilterIsZoom5::create() }),
    // cAmbienceFilterIsZoom4
    ComClass::new(0x8a42698a, || -> Rc<dyn Object> { filters::AmbienceFilterIsZoom4::create() }),
    // cAmbienceFilterIsZoom3
    ComClass::new(0x6a42698e, || -> Rc<dyn Object> { filters::AmbienceFilterIsZoom3::create() }),
    // cAmbienceFilterIsZoom2
    ComClass::new(0x0a426991, || -> Rc<dyn Object> { filters::AmbienceFilterIsZoom2::create() }),
    // cAmbienceFilterIsZoom1
    ComClass::new(0x6a426995, || -> Rc<dyn Object> { filters::AmbienceFilterIsZoom1::create() }),
    // cAmbienceFilterIsAlways
    ComClass::new(0x0a426998, || -> Rc<dyn Object> { filters::AmbienceFilterIsAlways::create() }),
    // cAmbienceFilterIsPipeView
    ComClass::new(0xaa54e710, || -> Rc<dyn Object> { filters::AmbienceFilterIsPipeView::create() }),
    // cAmbienceFilterIsSubwayView
    ComClass::new(0xaa54e715, || -> Rc<dyn Object> { filters::AmbienceFilterIsSubwayView::create() }),
    // cAmbienceFilterIsSurfaceView
    ComClass::new(0x0a54e719, || -> Rc<dyn Object> { filters::AmbienceFilterIsSurfaceView::create() }),
    // cAmbienceFilterIsSimSpeedPaused
    ComClass::new(0x0b817c41, || -> Rc<dyn Object> { filters::AmbienceFilterIsSimSpeedPaused::create() }),
    // cAmbienceFilterIsSimSpeedSlow
    ComClass::new(0xab817c0b, || -> Rc<dyn Object> { filters::AmbienceFilterIsSimSpeedSlow::create() }),
    // cAmbienceFilterIsSimSpeedMedium
    ComClass::new(0xcb817c1b, || -> Rc<dyn Object> { filters::AmbienceFilterIsSimSpeedMedium::create() }),
    // cAmbienceFilterIsSimSpeedFast
    ComClass::new(0x2b817c27, || -> Rc<dyn Object> { filters::AmbienceFilterIsSimSpeedFast::create() }),
    // cAmbienceFilterIsDrivingMode
    ComClass::new(0x8b817c32, || -> Rc<dyn Object> { filters::AmbienceFilterIsDrivingMode::create() }),
    // cAmbienceOccupantFilterIsDistressed
    ComClass::new(0x0a401ba0, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsDistressed::create() }),
    // cAmbienceOccupantFilterIsIndustrialDirty
    ComClass::new(0x4a401ba7, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsIndustrialDirty::create() }),
    // cAmbienceOccupantFilterIsIndustrialClean
    ComClass::new(0xca401bae, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsIndustrialClean::create() }),
    // cAmbienceOccupantFilterIsNature
    ComClass::new(0x6a401bb3, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsNature::create() }),
    // cAmbienceOccupantFilterIsTraffic
    ComClass::new(0x6a401bba, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsTraffic::create() }),
    // cAmbienceOccupantFilterIsLandfill
    ComClass::new(0x0a42b520, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsLandfill::create() }),
    // cAmbienceOccupantFilterIsBuilding
    ComClass::new(0x6a43c75d, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsBuilding::create() }),
    // cAmbienceOccupantFilterIsVehicle
    ComClass::new(0xca5a6a5f, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsVehicle::create() }),
    // cAmbienceOccupantFilterIsEmergencyVehicle
    ComClass::new(0x0a5a6a64, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsEmergencyVehicle::create() }),
    // cAmbienceOccupantFilterIsFarmVehicle
    ComClass::new(0x2a5a6a68, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsFarmVehicle::create() }),
    // cAmbienceOccupantFilterIsCivillianVehicle
    ComClass::new(0x6a5a6a6b, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsCivillianVehicle::create() }),
    // cAmbienceOccupantFilterIsTaxi
    ComClass::new(0x4a5a6a6f, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsTaxi::create() }),
    // cAmbienceOccupantFilterIsRichVehicle
    ComClass::new(0x0a5a6a72, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsRichVehicle::create() }),
    // cAmbienceOccupantFilterIsCheapVehicle
    ComClass::new(0x0a5a6a76, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsCheapVehicle::create() }),
    // cAmbienceOccupantFilterIsSoccerMom
    ComClass::new(0xaa5a6a7a, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsSoccerMom::create() }),
    // cAmbienceOccupantFilterIsTvReporter
    ComClass::new(0xaa5a6a7d, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsTvReporter::create() }),
    // cAmbienceOccupantFilterIsTrain
    ComClass::new(0xca5a6a81, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsTrain::create() }),
    // cAmbienceOccupantFilterIsBus
    ComClass::new(0x2a5a6a84, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsBus::create() }),
    // cAmbienceOccupantFilterIsMovingVan
    ComClass::new(0x4a5a6a88, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsMovingVan::create() }),
    // cAmbienceOccupantFilterIsGarbageTruck
    ComClass::new(0xea5a6a8b, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsGarbageTruck::create() }),
    // cAmbienceOccupantFilterIsMySim
    ComClass::new(0x6a5a6a8f, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsMySim::create() }),
    // cAmbienceOccupantFilterIsResidential
    ComClass::new(0x4a5d0eb0, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsResidential::create() }),
    // cAmbienceOccupantFilterIsCommercial
    ComClass::new(0xaa5d0eb5, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsCommercial::create() }),
    // cAmbienceOccupantFilterIsAgriculture
    ComClass::new(0xea5f4954, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsAgriculture::create() }),
    // cAmbienceOccupantFilterIsOnFire
    ComClass::new(0x8a5f603e, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsOnFire::create() }),
    // cAmbienceOccupantFilterIsAbandoned
    ComClass::new(0x8a60f033, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsAbandoned::create() }),
    // cAmbienceOccupantFilterIsConstructionVehicle
    ComClass::new(0x2a872395, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsConstructionVehicle::create() }),
    // cAmbienceOccupantFilterIsLowWealth
    ComClass::new(0xca9d68a1, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsLowWealth::create() }),
    // cAmbienceOccupantFilterIsMediumWealth
    ComClass::new(0xca9d68a5, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsMediumWealth::create() }),
    // cAmbienceOccupantFilterIsHighWealth
    ComClass::new(0xaa9d68a9, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsHighWealth::create() }),
    // cAmbienceOccupantFilterIsPowered
    ComClass::new(0x2aa17957, || -> Rc<dyn Object> { filters::AmbienceOccupantFilterIsPowered::create() }),
    // cAmbienceCellFilterIsEmpty
    ComClass::new(0x8a427f7c, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsEmpty::create() }),
    // cAmbienceCellFilterIsRoad
    ComClass::new(0xea4298fc, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsRoad::create() }),
    // cAmbienceCellFilterIsRail
    ComClass::new(0x2a429900, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsRail::create() }),
    // cAmbienceCellFilterIsSubway
    ComClass::new(0x4a429903, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsSubway::create() }),
    // cAmbienceCellFilterIsPipe
    ComClass::new(0x2a429907, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsPipe::create() }),
    // cAmbienceCellFilterIsWater
    ComClass::new(0xca42990a, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsWater::create() }),
    // cAmbienceCellFilterIsResidential
    ComClass::new(0x8a53e23e, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsResidential::create() }),
    // cAmbienceCellFilterIsCommercial
    ComClass::new(0xca53e243, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsCommercial::create() }),
    // cAmbienceCellFilterIsIndustrial
    ComClass::new(0x0a53e247, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsIndustrial::create() }),
    // cAmbienceCellFilterIsAirport
    ComClass::new(0x4a53e24b, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsAirport::create() }),
    // cAmbienceCellFilterIsSeaport
    ComClass::new(0x2a53e24f, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsSeaport::create() }),
    // cAmbienceCellFilterIsSpaceport
    ComClass::new(0xca53e252, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsSpaceport::create() }),
    // cAmbienceCellFilterIsLandfill
    ComClass::new(0x0a53e290, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsLandfill::create() }),
    // cAmbienceCellFilterIsContruction
    ComClass::new(0x2a53f0c3, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsContruction::create() }),
    // cAmbienceCellFilterIsLowGrowthStage
    ComClass::new(0x8a53f0e4, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsLowGrowthStage::create() }),
    // cAmbienceCellFilterIsMediumGrowthStage
    ComClass::new(0x4a53f0e8, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsMediumGrowthStage::create() }),
    // cAmbienceCellFilterIsHighGrowthStage
    ComClass::new(0x8a53f584, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsHighGrowthStage::create() }),
    // cAmbienceCellFilterIsHighCrime
    ComClass::new(0xea5a6fce, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsHighCrime::create() }),
    // cAmbienceCellFilterIsMediumCrime
    ComClass::new(0x8a5a6fd1, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsMediumCrime::create() }),
    // cAmbienceCellFilterIsLowCrime
    ComClass::new(0xea5a6fd4, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsLowCrime::create() }),
    // cAmbienceCellFilterIsLowDesirability
    ComClass::new(0x6a5d0682, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsLowDesirability::create() }),
    // cAmbienceCellFilterIsMediumDesirability
    ComClass::new(0x0a5d068d, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsMediumDesirability::create() }),
    // cAmbienceCellFilterIsHighDesirability
    ComClass::new(0x2a5d0691, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsHighDesirability::create() }),
    // cAmbienceCellFilterIsUnzoned
    ComClass::new(0xea5f495c, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsUnzoned::create() }),
    // cAmbienceCellFilterIsStreet
    ComClass::new(0x4a60d870, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsStreet::create() }),
    // cAmbienceCellFilterIsHighway
    ComClass::new(0x8a60d873, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsHighway::create() }),
    // cAmbienceCellFilterIsAgriculture
    ComClass::new(0x6a60f166, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsAgriculture::create() }),
    // cAmbienceCellFilterIsDistressed
    ComClass::new(0xea80835e, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsDistressed::create() }),
    // cAmbienceCellFilterIsIndustrialDirty
    ComClass::new(0x0a808367, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsIndustrialDirty::create() }),
    // cAmbienceCellFilterIsIndustrialClean
    ComClass::new(0xca80836c, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsIndustrialClean::create() }),
    // cAmbienceCellFilterIsBuilding
    ComClass::new(0x2a808371, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsBuilding::create() }),
    // cAmbienceCellFilterIsAbandoned
    ComClass::new(0x4a808375, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsAbandoned::create() }),
    // cAmbienceCellFilterIsZoo
    ComClass::new(0x4a8084f4, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsZoo::create() }),
    // cAmbienceCellFilterIsLowWealth
    ComClass::new(0x2a9d6690, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsLowWealth::create() }),
    // cAmbienceCellFilterIsMediumWealth
    ComClass::new(0xaa9d6694, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsMediumWealth::create() }),
    // cAmbienceCellFilterIsHighWealth
    ComClass::new(0x2a9d6697, || -> Rc<dyn Object> { filters::AmbienceCellFilterIsHighWealth::create() }),
];
