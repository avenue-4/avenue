use super::*;
use av_iface::sl;
use sound::gzsound::sys::SndSys;

/// Plumbing (not a fidelity test): with the port's service (`SndSys`) in `SL::spSS`, the downcast finds the object,
/// `EventCreate` answers to the IID SndEventStd and the event enters the queue.
#[test]
fn snd_sys_in_sp_ss_queues_the_event() {
    let s = SndSys::new();
    assert!(s.init());
    ctx().set_ss(Some(Rc::new(sl::SndSysFace(s.clone())) as Rc<dyn sl::SndSysInterface>));
    ViewInputControlTorch::send_torch_tool_audio_message(0x2a10_6113, 1, 2, 3);
    ctx().set_ss(None);
    assert_eq!(s.queued_events(), 1);
}
