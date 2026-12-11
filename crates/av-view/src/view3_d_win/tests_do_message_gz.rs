use super::view3d_win::*;
use framework::message2::{MessageRef, StandardMessage};

fn msg(t: u32) -> MessageRef {
    StandardMessage::with_type(t)
}

/// `DoMessage` always returns `true`, and the call it makes empties the deferred list and both stacks.
#[test]
fn do_message2_city_shutdown_clears() {
    let v = View3DWin::blank();
    v.o2a.deferred_messages.borrow_mut().push_back(Some(msg(1)));
    assert!(v.do_message2(&msg(M2_CITY_SHUTDOWN)));
    assert!(v.o2a.deferred_messages.borrow().is_empty());
    // An unknown type: nothing, true.
    assert!(v.do_message2(&msg(0x1234_5678)));
}

/// The constants below are checked against the message switch and the compiled comparison: `0x4b99446a`, `0xc998bb81`, `0x8991ee08`, and `0x49923239`.
#[test]
fn do_message2_constants() {
    assert_eq!(IID_COMMAND_DISPATCHER_MESSAGE, 1_268_335_722);
    assert_eq!(M2_REDRAW_ZOOM, (-1_497_917_950i32).cast_unsigned());
    assert_eq!(M2_REDRAW, (-1_497_917_934i32).cast_unsigned());
    assert_eq!(M2_HIDDEN_PAUSE, (-1_497_917_919i32).cast_unsigned());
    assert_eq!(M2_ALERT_ON, (-1_441_062_910i32).cast_unsigned());
    assert_eq!(M2_ALERT_OFF, (-904_192_412i32).cast_unsigned());
    assert_eq!(M2_BUDGET_FAILURE, (-1_436_749_341i32).cast_unsigned());
    assert_eq!(
        M2_PAUSE_CHANGED,
        [(-1_434_470_432i32).cast_unsigned(), (-1_413_756_316i32).cast_unsigned(), 1_249_884_130]
    );
    assert_eq!(M2_MISSION_DONE, (-1_408_746_115i32).cast_unsigned());
    assert_eq!([M2_LOAD, M2_REMOVE_CONTROLS, M2_SAVE], [650_523_457, 650_523_459, 650_523_460]);
    assert_eq!(M2_BUDGET, [124_975_828, 148_554_727, 148_554_728]);
    assert_eq!([M2_CITY_NAME, M2_FORCE_REDRAW], [179_934_080, 114_144_859]);
    assert_eq!(
        [M2_PRE_CITY_INIT, M2_POST_CITY_INIT, M2_CITY_SHUTDOWN, M2_CITY_ESTABLISHED, M2_CITY_OBLITERATED],
        [651_370_176, 651_370_177, 651_370_178, 651_370_180, 651_370_181]
    );
    assert_eq!([M2_SPEED_BUTTONS, M2_PROGRESS_CAPTION, M2_MAYOR_RATING], [1_249_884_137, 1_245_996_671, 1_721_067_542]);
    assert_eq!([M2_CLOCK_24, M2_AMBIENT_LIGHT, M2_SIM_CLOCK], [1_148_682_801, 1_148_682_803, 1_721_067_540]);
    assert_eq!(IID_PROGRESS_CAPTION_STRING, 144_408_008);
    assert_eq!(ALERT_SECONDARY_MENU, 1_234_317_881);
    assert_eq!(MSG_CHEAT_CODE, 588_130_220);
    assert_eq!(MSG_CATALOG_ITEM, 1_238_995_924);
    assert_eq!(MSG_ADVICE_LINKS, [1_784_405_965, 1_785_858_451, (-363_077_700i32).cast_unsigned()]);
    assert_eq!(MSG_HTML_LINK, (-458_728_047i32).cast_unsigned());
}

/// Calling shutdown before init returns `true` immediately; init clears one of the struct's fields.
#[test]
fn shutdown_before_init() {
    let v = View3DWin::blank();
    v.put_init_result(false);
    assert!(v.shutdown_view());
}

fn _types(m: &MessageRef) -> u32 {
    m.get_type()
}
