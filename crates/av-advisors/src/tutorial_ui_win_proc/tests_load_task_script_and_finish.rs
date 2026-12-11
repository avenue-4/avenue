//! Unit tests of `load_task_script`, `finish_tutorial`, and the `env_*` adapters for the message, tutorial reset, and building-position checks, run over the generated fakes.
use super::*;
use av_iface::*;
use framework::message2::{Message2, StandardMessage};
use std::rc::Rc;

#[test]
fn message_rect_reads_the_void2_region_bounds() {
    let region = Box::new(CellRegion::<i32> { bounds: GridRect { x1: 3, y1: 4, x2: 9, y2: 12 }, ..Default::default() });
    let m = StandardMessage::with_type(MSG_AREA_SELECTED);
    m.set_void_object(
        2,
        Some(framework::concrete_slot::published::<dyn av_iface::CellRegionHolderInterface>(
            av_iface::CellRegionHolder::new((*region).clone()),
        ) as Rc<dyn Object>),
    );
    let m: MessageRef = m;
    assert_eq!(env_message_rect(&m), Rect::new(3, 4, 9, 12));
}

#[test]
#[should_panic(expected = "GetVoid2 null")]
fn message_rect_null_void2_panics() {
    let m: MessageRef = StandardMessage::with_type(MSG_AREA_SELECTED);
    env_message_rect(&m);
}
