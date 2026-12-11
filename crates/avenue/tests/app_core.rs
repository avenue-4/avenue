//! Core app tests: covers the constructor and the interface lookup, and `DoMessage` for the message-2 interface, using a stubbed resource manager and message service (MS2).

use std::cell::RefCell;
use std::rc::Rc;

use avenue::app::Application;
use framework::message2::{MessageRef, MessageServer2Interface, TargetRef};

thread_local!(static LOG: RefCell<String> = const { RefCell::new(String::new()) });
fn log(s: &str) {
    LOG.with(|l| l.borrow_mut().push_str(s));
}
fn take() -> String {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

struct FakeMs2;
impl MessageServer2Interface for FakeMs2 {
    fn message_send(&self, m: &MessageRef) -> bool {
        log(&format!("MS2.MessageSend type=0x{:08x} data1={}\n", m.get_type(), m.get_data(1)));
        true
    }
    fn message_post(&self, m: &MessageRef, f: bool) -> bool {
        log(&format!("MS2.MessagePost type=0x{:08x} data1={} flag={}\n", m.get_type(), m.get_data(1), u8::from(f)));
        true
    }
    fn add_notification(&self, _: &TargetRef, _: u32) -> bool {
        true
    }
    fn remove_notification(&self, _: &TargetRef, _: u32) -> bool {
        true
    }
    fn general_message_post_to_target(&self, m: &MessageRef, _: &TargetRef) -> bool {
        log(&format!("MS2.GeneralMessagePostToTarget type=0x{:08x}\n", m.get_type()));
        true
    }
    fn cancel_general_message_posts_to_target(&self, _: &TargetRef) -> bool {
        true
    }
    fn on_tick(&self, _: u32) -> bool {
        true
    }
    fn get_message_queue_size(&self) -> u32 {
        0
    }
    fn set_always_clear_queue_on_tick(&self, _: bool) {}
}

struct FakeRm;
impl avenue::iface::PersistResourceManagerInterface for FakeRm {
    fn get_resource_data(&self, _: &persist::ResourceKey) -> Option<Vec<u8>> {
        unimplemented!()
    }
    fn test_for_key(&self, _: &persist::ResourceKey) -> bool {
        unimplemented!()
    }
    fn get_resource_key_list(&self, _: Option<u32>) -> Vec<persist::ResourceKey> {
        unimplemented!()
    }
    fn register_object_factory(
        &self,
        _: u32,
        _: u32,
        _: Option<&std::rc::Rc<dyn persist::iface::PersistResourceFactory>>,
    ) -> bool {
        unimplemented!()
    }
    fn find_object_factory(&self, _: u32) -> Option<u32> {
        unimplemented!()
    }
    fn register_db_segment(&self, _: avenue::iface::SegmentRef) -> bool {
        unimplemented!()
    }
    fn register_db_segment_back(&self, _: avenue::iface::SegmentRef) -> bool {
        unimplemented!()
    }
    fn unregister_db_segment(&self, _: &avenue::iface::SegmentRef) -> bool {
        unimplemented!()
    }
    fn get_segment_count(&self) -> u32 {
        unimplemented!()
    }
    fn get_segment_by_index(&self, _: u32) -> Option<avenue::iface::SegmentRef> {
        unimplemented!()
    }
    fn force_garbage_collection(&self) -> bool {
        log("rm.ForceGarbageCollection\n");
        true
    }
}

fn install_fakes() {
    let ms2: Rc<dyn MessageServer2Interface> = Rc::new(FakeMs2);
    let rm: Rc<dyn avenue::iface::PersistResourceManagerInterface> = Rc::new(FakeRm);
    av_iface::prelude::ctx().add_service_face_any::<dyn MessageServer2Interface>(0x04fa845b, 0x652294c7, ms2.clone());
    avenue::sl::update(|g| {
        g.ms2 = Some(ms2);
        g.rm = Some(rm);
    });
}

/// Posting an app-level message: the expected trace shows a send/post of message type `0x28e9397b` with both void1 and unknown set to app+24, and the message-post pointer is null (flag 0).
#[test]
fn post_app_message_sends_or_posts() {
    let app = Application::new("SimCity 4");
    install_fakes();
    take();
    app.post_app_message(0x28e9397b, false);
    app.post_app_message(0x28e9397b, true);
    let h = app.app_handle();
    assert_eq!(h, Rc::as_ptr(&app) as u64 + 0x18);
    assert_eq!(
        take(),
        format!("MS2.MessageSend type=0x28e9397b data1={h}\nMS2.MessagePost type=0x28e9397b data1={h} flag=0\n")
    );
    avenue::sl::clear();
}

/// `DoMessage` for generic messages: message `0x230e27ac` with f8 = `0x8b6d4f8d` posts
/// `0xba44eb51` with data 1 = 60. The pause cheat toggles a field on the app.
#[test]
fn do_message1_gc_and_pause_cheats() {
    let app = Application::new("SimCity 4");
    install_fakes();
    take();
    let mut m = av_win::Message { msg_type: 0x230e27ac, p1: 0x8b6d4f8d, p2: 0, p3: 0, obj: None };
    assert!(app.do_message1(&mut m));
    assert_eq!(take(), "MS2.MessagePost type=0xba44eb51 data1=60 flag=0\n");
    let mut c = av_win::Message {
        msg_type: 0x230e27ac,
        p1: 0x2ab5c431,
        p2: 0,
        p3: 0,
        obj: Some(av_win::message::WinPayload::Text(Rc::new(framework::EngineString::from_str("pause on")))),
    };
    assert!(app.do_message1(&mut c));
    assert_eq!(app.get_preferences().borrow().u8_at(0x4a4), 1);
    m.p1 = 0x12345678;
    assert!(!app.do_message1(&mut m));
    avenue::sl::clear();
}

/// Idle processing, driven by the timer's elapsed-time setting: unit 4 is milliseconds, 5 is seconds (x1000), and 6 is minutes (x60000).
#[test]
fn on_idle_posts_gc_messages() {
    let app = Application::new("SimCity 4");
    install_fakes();
    take();
    let t = &app.idle_timers_for_tests();
    t.t410.set_elapsed_time(1001);
    t.t440.set_elapsed_time(300);
    assert!(!app.on_idle(0));
    assert_eq!(take(), "MS2.MessagePost type=0xba44eb51 data1=60 flag=0\n");
    t.t410.set_elapsed_time(1001);
    t.t428.set_elapsed_time(31);
    t.t3f0.set_elapsed_time(6);
    app.on_idle(0);
    assert_eq!(take(), "MS2.MessagePost type=0xba44eb51 data1=31 flag=0\nrm.ForceGarbageCollection\n");
    // Sets the elapsed time to 25 s.
    assert!((25..27).contains(&t.t428.get_elapsed_time()));
    avenue::sl::clear();
}

/// COM directory registration: the WWW director's HTML window class (CLSID `0xaa12e5f5`) is registered. The WWW system object is not a COM class, since system services create it, so nothing from WWW is reported.
#[test]
fn add_com_directors_registers_gzwww() {
    let _fw = av_base::Framework::new();
    let app = Application::new("SimCity 4");
    assert!(app.add_com_directors());
    assert!(av_win::com::create_window(av_win::html::CLSID_GZ_WIN_HTML).is_some());
    assert!(!avenue::not_ported::reported().iter().any(|(c, _)| c.contains("GZWWW")));
    avenue::sl::clear();
}
