//! `framework::message2`: the message server and the standard message type, with the delayed list, posting, cancelling, tick and send paths. `port_output` runs a scenario with fake targets and real messages and logs every delivery; the tests compare sections of that log with reference output recorded for the same script.
//! Reference counts: targets hold one reference from the server's `AddRef`, so a target prints `strong_count - 1`, because `TARGETS` holds one `Rc` per target. Messages hold the test's own reference (one `Rc` held by a local or by `MSGS`).

use framework::message2::{
    Message2, MessageRef, MessageServer2, MessageServer2Interface, MessageTarget2Interface, StandardMessage, TargetRef,
};
use std::cell::{Cell, RefCell};
use std::fmt::Write as _;
use std::rc::{Rc, Weak};

const A: u32 = 0xa;
const B: u32 = 0xb;
const C: u32 = 0xc;

thread_local! {
    static LOG: RefCell<String> = const { RefCell::new(String::new()) };
    static SERVER: RefCell<Option<Rc<MessageServer2>>> = const { RefCell::new(None) };
    /// t0 ("u", unused here) .. t7: the test's reference to each target.
    static TARGETS: RefCell<Vec<TargetRef>> = const { RefCell::new(Vec::new()) };
    /// M[d1] of message2.c: the test's reference to each numbered message.
    static MSGS: RefCell<Vec<(u64, MessageRef)>> = const { RefCell::new(Vec::new()) };
    static MX_ROUND: Cell<u32> = const { Cell::new(0) };
}

fn say(line: impl AsRef<str>) {
    LOG.with(|l| {
        let mut l = l.borrow_mut();
        l.push_str(line.as_ref());
        l.push('\n');
    });
}

fn srv() -> Rc<MessageServer2> {
    SERVER.with(|s| s.borrow().clone().expect("server"))
}

/// Runs `f` on target `i` without taking a reference (TARGETS is only read).
fn with_t<R>(i: usize, f: impl FnOnce(&TargetRef) -> R) -> R {
    TARGETS.with(|t| f(&t.borrow()[i]))
}

fn refs_of(i: usize) -> usize {
    with_t(i, |t| Rc::strong_count(t) - 1)
}

fn refs(tag: &str) {
    let mut s = tag.to_string();
    for i in 1..8 {
        let _ = write!(s, " t{i}={}", refs_of(i));
    }
    say(s);
}

/// message2.c `msg()`: new StandardMessage, `SetType`, `SetData1`.
fn new_msg(t: u32, d1: u64) -> MessageRef {
    let m = StandardMessage::new();
    m.set_type(t);
    m.set_data(1, d1);
    m
}

/// Hands the message to `MSGS` (the reference the C test keeps in M[]).
fn keep(d1: u64, m: MessageRef) {
    MSGS.with(|ms| ms.borrow_mut().push((d1, m)));
}

/// message2.c `struct tgt` with `t_do`.
struct Target {
    name: &'static str,
    me: Weak<Target>,
}

impl MessageTarget2Interface for Target {
    fn do_message(&self, msg: &MessageRef) -> bool {
        let d1 = msg.get_data(1);
        say(format!(
            "  {} type=0x{:x} d1={} refs={} mrefs={}",
            self.name,
            msg.get_type(),
            d1,
            self.me.strong_count() - 1,
            Rc::strong_count(msg)
        ));
        act(self.name, d1);
        true
    }
}

/// message2.c `act()`: the programmed reactions.
fn act(name: &str, d1: u64) {
    let s = srv();
    match (name, d1) {
        ("t1", 3) => {
            say(format!("  t1: Add t4 A -> {}", i32::from(with_t(4, |t| s.add_notification(t, A)))));
            say(format!("  t1: Remove t3 A -> {}", i32::from(with_t(3, |t| s.remove_notification(t, A)))));
        }
        ("t4", 9) => {
            let m = new_msg(A, 10);
            let r = s.message_post(&m, false);
            keep(10, m);
            say(format!("  t4: Post m10 back -> {}", i32::from(r)));
        }
        ("t4", 11) => {
            let m = new_msg(A, 14);
            let r = s.message_post(&m, false);
            keep(14, m);
            say(format!("  t4: Post m14 back -> {}", i32::from(r)));
            let m = new_msg(A, 15);
            let r = s.message_post(&m, true);
            keep(15, m);
            say(format!("  t4: Post m15 front -> {}", i32::from(r)));
        }
        ("t2", 17) => {
            let m = new_msg(B, 23);
            let r = with_t(2, |t| s.general_message_post_to_target(&m, t));
            keep(23, m);
            say(format!("  t2: General m23 t2 -> {}", i32::from(r)));
            say(format!("  t2: OnTick -> {}", i32::from(s.on_tick(0))));
        }
        ("t3", 20) => {
            let m = new_msg(B, 21);
            let r = with_t(2, |t| s.general_message_post_to_target(&m, t));
            keep(21, m);
            say(format!("  t3: General m21 t2 -> {}", i32::from(r)));
        }
        _ => {}
    }
}

/// MX: type C, data1 30; `GetType` changes the notifications (`MessageSend` calls it
/// while its flag is 1).
struct FakeMsg;

impl Message2 for FakeMsg {
    fn get_type(&self) -> u32 {
        let s = srv();
        match MX_ROUND.replace(0) {
            1 => {
                say(format!("  mx.GetType: Add t5 C -> {}", i32::from(with_t(5, |t| s.add_notification(t, C)))));
                say(format!("  mx.GetType: Remove t2 0 -> {}", i32::from(with_t(2, |t| s.remove_notification(t, 0)))));
                say(format!("  mx.GetType: Add t6 C -> {}", i32::from(with_t(6, |t| s.add_notification(t, C)))));
                say(format!("  mx.GetType: refs t2={} t5={} t6={}", refs_of(2), refs_of(5), refs_of(6)));
            }
            2 => {
                say(format!("  mx.GetType: Remove t7 C -> {}", i32::from(with_t(7, |t| s.remove_notification(t, C)))));
                say(format!("  mx.GetType: Add t2 C -> {}", i32::from(with_t(2, |t| s.add_notification(t, C)))));
                say(format!("  mx.GetType: Remove t5 C -> {}", i32::from(with_t(5, |t| s.remove_notification(t, C)))));
                say(format!("  mx.GetType: Add t5 C -> {}", i32::from(with_t(5, |t| s.add_notification(t, C)))));
            }
            _ => {}
        }
        C
    }
    fn get_data(&self, n: usize) -> u64 {
        assert_eq!(n, 1, "mx: unexpected slot");
        30
    }
    fn set_type(&self, _: u32) {
        panic!("mx: unexpected slot")
    }
    fn get_has_data(&self, _: usize) -> bool {
        panic!("mx: unexpected slot")
    }
    fn set_data(&self, _: usize, _: u64) {
        panic!("mx: unexpected slot")
    }
    fn get_string(&self) -> Option<String> {
        panic!("mx: unexpected slot")
    }
    fn set_string(&self, _: Option<String>) {
        panic!("mx: unexpected slot")
    }
    fn get_unknown(&self) -> Option<Rc<dyn framework::Object>> {
        panic!("mx: unexpected slot")
    }
    fn set_unknown(&self, _: Option<Rc<dyn framework::Object>>) {
        panic!("mx: unexpected slot")
    }
}

fn hasdata(m: &StandardMessage) -> String {
    (1..=4).map(|n| if m.get_has_data(n) { '1' } else { '0' }).collect()
}

fn send(s: &MessageServer2, n: u64, t: u32) {
    let m = new_msg(t, n);
    say(format!("Send m{n} type=0x{t:x}"));
    let r = s.message_send(&m);
    say(format!("Send m{n} -> {}", i32::from(r)));
    keep(n, m);
}

fn post(s: &MessageServer2, n: u64, t: u32, front: bool) {
    let m = new_msg(t, n);
    let r = s.message_post(&m, front);
    keep(n, m);
    say(format!("Post m{n} {} -> {}", if front { "front" } else { "back" }, i32::from(r)));
}

fn general(s: &MessageServer2, n: u64, t: u32, target: usize) {
    let m = new_msg(t, n);
    let r = with_t(target, |tg| s.general_message_post_to_target(&m, tg));
    keep(n, m);
    say(format!("General m{n} t{target} -> {}", i32::from(r)));
}

/// Fresh log, message list and targets (named as in message2.c).
fn reset(names: &[&'static str]) {
    LOG.with(|l| l.borrow_mut().clear());
    MSGS.with(|m| m.borrow_mut().clear());
    TARGETS.with(|t| {
        *t.borrow_mut() =
            names.iter().map(|&name| Rc::new_cyclic(|me| Target { name, me: me.clone() }) as TargetRef).collect();
    });
}

fn port_output() -> String {
    reset(&["u", "t1", "t2", "t3", "t4", "t5", "t6", "t7"]);

    say("# cRZMessage2Standard has-flags (+0xc)");
    let f = StandardMessage::new();
    say(format!("new type=0x{:x} has=0x{:02x} hasdata={}", f.get_type(), f.has(), hasdata(&f)));
    for n in 1..=4 {
        f.set_data(n, 100 + n as u64);
        say(format!("SetData{n} has=0x{:02x} hasdata={}", f.has(), hasdata(&f)));
    }
    let g = StandardMessage::new();
    g.set_data(3, 0x1234); // Stores the value in the slot of data 3.
    say(format!("SetVoid3 has=0x{:02x} data3=0x{:x} hasdata={}", g.has(), g.get_data(3), hasdata(&g)));
    struct Unknown;
    impl framework::Object for Unknown {}
    let u: Rc<dyn framework::Object> = Rc::new(Unknown);
    g.set_unknown(Some(u.clone()));
    say(format!("SetIGZUnknown(u) has=0x{:02x} u.refs={}", g.has(), Rc::strong_count(&u) - 1));
    g.set_unknown(None);
    say(format!("SetIGZUnknown(NULL) has=0x{:02x} u.refs={}", g.has(), Rc::strong_count(&u) - 1));
    g.set_string(Some("s".into()));
    say(format!("SetString(s) has=0x{:02x}", g.has()));
    g.set_string(None);
    say(format!("SetString(NULL) has=0x{:02x}", g.has()));

    let s = MessageServer2::new();
    SERVER.with(|x| *x.borrow_mut() = Some(s.clone()));
    let add = |i: usize, t: u32, tag: &str| {
        say(format!("Add t{i} {tag} -> {}", i32::from(with_t(i, |tg| s.add_notification(tg, t)))));
    };
    let remove = |i: usize, t: u32, tag: &str| {
        say(format!("Remove t{i} {tag} -> {}", i32::from(with_t(i, |tg| s.remove_notification(tg, t)))));
    };
    let tick = || say(format!("OnTick -> {}", i32::from(s.on_tick(0))));
    let size = || say(format!("QueueSize {}", s.get_message_queue_size()));

    say("# AddNotification and MessageSend: exact type, then type 0; snapshot refs");
    add(1, A, "A");
    add(2, 0, "0");
    add(3, A, "A");
    add(1, A, "A");
    add(2, A, "A");
    refs("refs");
    send(&s, 1, A);
    send(&s, 2, B);
    remove(4, A, "A");
    remove(3, B, "B");

    say("# Changes from inside DoMessage (t1 on m3: Add t4 A, Remove t3 A)");
    send(&s, 3, A);
    send(&s, 4, A);
    remove(2, A, "A");
    add(2, A, "A");
    send(&s, 5, A);
    refs("refs");

    say("# Delayed changes queued while +0xb4 is set (mx.GetType)");
    add(6, C, "C");
    let mx: MessageRef = Rc::new(FakeMsg);
    MX_ROUND.set(1);
    say(format!("Send mx type=0x{C:x}"));
    say(format!("Send mx -> {}", i32::from(s.message_send(&mx))));
    refs("refs");
    add(7, C, "C");
    refs("refs");
    send(&s, 6, C);
    send(&s, 7, A);
    MX_ROUND.set(2);
    say(format!("Send mx type=0x{C:x}"));
    say(format!("Send mx -> {}", i32::from(s.message_send(&mx))));
    refs("refs");
    send(&s, 8, C);
    refs("refs");

    say("# MessagePost / OnTick: always clear (ctor default), then only the n queued at the start");
    post(&s, 9, A, false);
    size();
    tick();
    size();
    s.set_always_clear_queue_on_tick(false);
    say("SetAlwaysClearQueueOnTick(0)");
    post(&s, 11, A, false);
    post(&s, 12, A, false);
    post(&s, 13, A, true);
    size();
    tick();
    size();
    tick();
    size();
    tick();

    say("# GeneralMessagePostToTarget / CancelGeneralMessagePostsToTarget");
    general(&s, 16, B, 3);
    general(&s, 17, B, 2);
    general(&s, 18, B, 2);
    general(&s, 19, B, 3);
    general(&s, 20, B, 3);
    refs("refs");
    say(format!("Cancel t3 -> {}", i32::from(with_t(3, |t| s.cancel_general_message_posts_to_target(t)))));
    refs("refs");
    post(&s, 22, A, false);
    tick();
    tick();
    say(format!("Cancel t2 -> {}", i32::from(with_t(2, |t| s.cancel_general_message_posts_to_target(t)))));

    say("# Final references");
    refs("refs");
    let mut line = String::from("mrefs");
    MSGS.with(|ms| {
        let mut ms = ms.borrow_mut();
        ms.sort_by_key(|(d1, _)| *d1);
        for (d1, m) in ms.iter() {
            let _ = write!(line, " m{d1}={}", Rc::strong_count(m));
        }
    });
    let _ = write!(line, " mx={}", Rc::strong_count(&mx));
    say(line);
    LOG.with(|l| l.borrow().clone())
}

/// The standard message's has-flags: `SetData1..4`, `SetVoid3` and the unknown/string slots
/// set and clear their bits as the original does.
#[test]
fn message2_standard_message_has_flags() {
    let out = port_output();
    let section = out.split("# ").nth(1).expect("section");
    assert_eq!(
        format!("# {section}"),
        "# cRZMessage2Standard has-flags (+0xc)
new type=0x0 has=0x00 hasdata=0000
SetData1 has=0x02 hasdata=1000
SetData2 has=0x06 hasdata=1100
SetData3 has=0x0e hasdata=1110
SetData4 has=0x1e hasdata=1111
SetVoid3 has=0x08 data3=0x1234 hasdata=0010
SetIGZUnknown(u) has=0x88 u.refs=1
SetIGZUnknown(NULL) has=0x08 u.refs=0
SetString(s) has=0x48
SetString(NULL) has=0x08
"
    );
}

/// Exact-type listeners are notified first, then type 0 listeners. A target registered twice is notified twice. The test also checks the reference counts each target and message shows during delivery.
#[test]
fn message2_send_notifies_exact_type_then_type_zero() {
    let out = port_output();
    let section = out.split("# ").nth(2).expect("section");
    assert_eq!(
        format!("# {section}"),
        "# AddNotification and MessageSend: exact type, then type 0; snapshot refs
Add t1 A -> 1
Add t2 0 -> 1
Add t3 A -> 1
Add t1 A -> 1
Add t2 A -> 1
refs t1=1 t2=2 t3=1 t4=0 t5=0 t6=0 t7=0
Send m1 type=0xa
  t1 type=0xa d1=1 refs=2 mrefs=1
  t3 type=0xa d1=1 refs=2 mrefs=1
  t2 type=0xa d1=1 refs=4 mrefs=1
  t2 type=0xa d1=1 refs=4 mrefs=1
Send m1 -> 1
Send m2 type=0xb
  t2 type=0xb d1=2 refs=3 mrefs=1
Send m2 -> 1
Remove t4 A -> 1
Remove t3 B -> 1
"
    );
}

/// Covers posting general messages to a target, cancelling those posts, and the delivery order of `OnTick`, with the references each target and message holds.
#[test]
fn message2_general_posts_are_cancelled_per_target() {
    let out = port_output();
    let section = out.split("# ").nth(6).expect("section");
    assert_eq!(
        format!("# {section}"),
        "# GeneralMessagePostToTarget / CancelGeneralMessagePostsToTarget
General m16 t3 -> 0
General m17 t2 -> 0
General m18 t2 -> 0
General m19 t3 -> 0
General m20 t3 -> 0
refs t1=1 t2=4 t3=3 t4=1 t5=1 t6=1 t7=0
Cancel t3 -> 0
refs t1=1 t2=4 t3=1 t4=1 t5=1 t6=1 t7=0
Post m22 back -> 1
  t1 type=0xa d1=22 refs=2 mrefs=2
  t4 type=0xa d1=22 refs=2 mrefs=2
  t2 type=0xa d1=22 refs=5 mrefs=2
  t2 type=0xb d1=17 refs=4 mrefs=2
  t2: General m23 t2 -> 0
  t2 type=0xb d1=18 refs=5 mrefs=2
  t3 type=0xb d1=20 refs=1 mrefs=2
  t3: General m21 t2 -> 0
  t2: OnTick -> 1
OnTick -> 1
  t2 type=0xb d1=23 refs=4 mrefs=2
  t2 type=0xb d1=21 refs=3 mrefs=2
OnTick -> 1
Cancel t2 -> 0
"
    );
}

/// After the whole scenario every target holds only the test reference and every message count returns to 1.
#[test]
fn message2_references_balance_at_the_end() {
    let out = port_output();
    let section = out.split("# ").nth(7).expect("section");
    assert_eq!(
        format!("# {section}"),
        "# Final references
refs t1=1 t2=2 t3=0 t4=1 t5=1 t6=1 t7=0
mrefs m1=1 m2=1 m3=1 m4=1 m5=1 m6=1 m7=1 m8=1 m9=1 m10=1 m11=1 m12=1 m13=1 m14=1 m15=1 m16=1 m17=1 m18=1 m19=1 m20=1 m21=1 m22=1 m23=1 mx=1
"
    );
}

/// Erasing the last entry of [m5->t2, m6->t3] (position 1 > (2 - 1) / 2) shifts an empty tail, which leaves the saved `it + 1` past the new end. Walking off the deque this way is undefined behaviour, so the reference run crashes. This port stops at the end: the cancel removes m6 and the tick delivers m5 alone.
#[test]
fn cancel_of_the_last_entry_stops_at_the_end_of_the_deque() {
    reset(&["u", "t1", "t2", "t3"]);
    let s = MessageServer2::new();
    SERVER.with(|x| *x.borrow_mut() = Some(s.clone()));
    let (m5, m6) = (new_msg(B, 5), new_msg(B, 6));
    assert!(!with_t(2, |t| s.general_message_post_to_target(&m5, t)));
    assert!(!with_t(3, |t| s.general_message_post_to_target(&m6, t)));
    assert!(!with_t(3, |t| s.cancel_general_message_posts_to_target(t)));
    assert_eq!(Rc::strong_count(&m6), 1);
    assert!(s.on_tick(0));
    let log = LOG.with(std::cell::RefCell::take);
    assert_eq!(log, "  t2 type=0xb d1=5 refs=1 mrefs=2\n");
}
