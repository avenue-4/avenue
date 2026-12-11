//! The av_iface records the view hands out: the view-level information record, and the view-filter record whose occupant filter sits at offset zero. They are read and written through the current view-level and view-filter info accessors.
use super::view3d_win::*;
use av_iface::{OccupantFilterInterface, ViewLevelInfo};
use std::rc::Rc;

#[test]
fn view_level_info_round_trip() {
    let v = View3DWin::new_members();
    let mut out = ViewLevelInfo { level: 9, reserved: 5 };
    v.get_current_view_level_info(&mut out);
    assert_eq!(
        out,
        ViewLevelInfo { level: v.get_current_view_level().cast_unsigned(), reserved: 5 },
        "only +0x0 written"
    );
    let mut info = ViewLevelInfo::new(3);
    v.set_current_view_level_info(&mut info);
    assert_eq!(v.get_current_view_level(), 3);
    // The same level again: nothing changes (the early return).
    v.set_current_view_level_info(&mut info);
    assert_eq!(v.get_current_view_level(), 3);
    v.set_current_view_level(1);
    let mut out = ViewLevelInfo::default();
    v.get_current_view_level_info(&mut out);
    assert_eq!(out.level, 1);
}

#[test]
fn view_filter_info_is_the_filter() {
    let v = View3DWin::new_members();
    assert!(v.current_view_filter_info().is_none());
    let f: Rc<dyn OccupantFilterInterface> = ::av_lib::occupant_filter::DefaultOccupantFilter::default().into_rc();
    assert!(v.set_current_view_filter_info(&Some(f.clone())));
    let out = v.current_view_filter_info();
    assert!(Rc::ptr_eq(out.as_ref().unwrap(), &f), "the same filter, no wrapper");
    // Setting the same filter keeps it; None clears it.
    assert!(v.set_current_view_filter_info(&Some(f.clone())));
    assert!(Rc::ptr_eq(v.view_filter_info.borrow().as_ref().unwrap(), &f));
    assert!(v.set_current_view_filter_info(&None));
    assert!(v.view_filter_info.borrow().is_none());
}
