//! The prop manager test that wraps the class object in the app's `com::ComRc` (moved out of
//! av_city's `prop_manager/tests_create_prop_and_legacy_messages.rs` with the split, step 3a).
use ::av_city::prop_manager::*;
use av_iface::*;

/// A `CreateInstance` that answers wins over the fallback.
#[test]
fn create_prop_prefers_create_instance() {
    // The hook's signature distinguishes "no answer" from "answered with null".
    #[allow(clippy::option_option)]
    fn getter(iid: u32) -> Option<Option<Box<dyn Object>>> {
        if iid != IID_PROP_OCCUPANT_CLASS {
            return None;
        }
        // the class object answers 0xe9793a65 as the original's PropOccupant does
        Some(Some(Box::new(crate::com::ComRc(::av_lib::prop_occupant::PropOccupantObject::new()))))
    }
    let _fw = av_testkit::framework_with_class_getter(PROP_CLASS_VISUAL_EFFECT, getter);
    let p = new_prop_occupant(PROP_CLASS_VISUAL_EFFECT);
    assert!(p.clone().by_id(PROP_CLASS_VISUAL_EFFECT).is_none());
}
