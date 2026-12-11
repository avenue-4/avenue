//! Message subscriptions made by the renderer and lighting manager init, by raw message id, because the census compares ids rather than names.

use av_render::lighting_manager::LIGHTING_MESSAGES;
use av_render::render_3d::RENDER_MESSAGES;

/// The lighting manager's init subscribes to seven notifications, including 0xc53d10aa, 0xc9f775bb and 0xea3b0af1.
/// The lighting manager reacts to exemplar changes, effects parsing and long terrain operations only through these registrations. They were missing at the region point because the region screen skipped application services setup. That setup now always runs, so init and these ids are reached.
#[test]
fn lighting_manager_init_subscribes_the_census_messages() {
    for id in [0xc53d_10aau32, 0xc9f7_75bb, 0xea3b_0af1] {
        assert!(LIGHTING_MESSAGES.contains(&id), "cSC4LightingManager::Init must subscribe {id:#x}");
    }
    assert_eq!(LIGHTING_MESSAGES.len(), 7, "the seven AddNotification calls of");
}

/// The renderer's init subscribes to eleven notifications, including the view zoom, change, rotate and refresh ids, and 0xc53d10aa and 0xc9f775bb.
/// The renderer redraws on view and exemplar changes only through these registrations. They were missing at the region point for the same reason as the lighting manager's.
#[test]
fn render_init_subscribes_the_census_messages() {
    for id in [0xa6b7_9601u32, 0xa6b7_9602, 0xa6b7_9612, 0xa6b7_9621, 0xc53d_10aa, 0xc9f7_75bb] {
        assert!(RENDER_MESSAGES.contains(&id), "cSC43DRender::Init must subscribe {id:#x}");
    }
    assert_eq!(RENDER_MESSAGES.len(), 11, "the eleven AddNotification calls of");
}

/// The raw ids found missing at the region point are in the lists that init subscribes to: renderer 0x4a9f2ffe, 0x6acb92a9, 0x870bc918 and 0x8acaa95f; lighting manager 0x278e6003, 0x2b96b3ea and 0x6a3b0afd.
/// The census compares raw ids rather than catalog names, so a renamed or mistyped catalog entry would silently drop a subscription. These objects are only created because the region screen runs application services setup unconditionally.
#[test]
fn census_raw_ids_are_subscribed_by_render_and_lighting() {
    for id in [0x4a9f_2ffeu32, 0x6acb_92a9, 0x870b_c918, 0x8aca_a95f] {
        assert!(RENDER_MESSAGES.contains(&id), "cSC43DRender::Init must subscribe {id:#x}");
    }
    for id in [0x278e_6003u32, 0x2b96_b3ea, 0x6a3b_0afd] {
        assert!(LIGHTING_MESSAGES.contains(&id), "cSC4LightingManager::Init must subscribe {id:#x}");
    }
}
