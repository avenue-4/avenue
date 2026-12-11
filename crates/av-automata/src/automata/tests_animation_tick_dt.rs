//! B0383: the animation tick's `GetData3` holds a float's bit pattern, which is the band's milliseconds.
//! The tick stores the delta times `0.001f` as those bits, and the manager reads them back as a float to use as the dt. Read as an integer, the dt is a bit pattern (about 1.1e9 for 33 ms), so the bits must be reinterpreted as a float that cars and stop timers can run on.
use super::*;
use av_iface::*;
use framework::message2::{Message2 as _, MessageRef, StandardMessage};

/// A manager that records the arguments of the animation tick it receives.
struct Mgr {
    seen: Cell<(u64, f32)>,
}
impl Object for Mgr {}
impl FakeAutomataManagerInterface for Mgr {
    fn do_animation_tick(&self, ticks: u32, dt: f32) -> bool {
        self.seen.set((u64::from(ticks), dt));
        true
    }
}

/// The tick message as the tick manager fills it for one band of `us` microseconds.
fn tick_message(us: u32) -> MessageRef {
    let m = StandardMessage::with_type(MSG_ANIMATION_TICK);
    m.set_data(2, u64::from(us));
    m.set_data(3, u64::from((us.to_f32_lossy() * 0.001f32).to_bits()));
    m
}

/// Behaviour: a 33 ms animation tick reaches the manager's animation tick handler as dt = 33.0, and the band's microseconds arrive as `ticks`.
/// Why: message dispatch passes `GetData2` and the float bits of `GetData3` through unchanged. The automata's per-tick motion and stop-sign timers are measured in milliseconds of that dt.
#[test]
fn animation_tick_dt_is_the_float_in_data3() {
    let fake = Rc::new(Mgr { seen: Cell::new((0, f32::NAN)) });
    let m = AutomataManager::new();
    assert!(m.do_message_2(&*fake, &tick_message(33_000)));
    assert_eq!(fake.seen.get(), (33_000, 33.0), "GetData2 and the float of GetData3");
}
