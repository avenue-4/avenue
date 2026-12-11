//! Tests for the message queue and its manager. The queue supports pushing to the back or front, six kinds of find-and-remove, removing all messages, peek and get variants, and reporting its message count. The manager handles fetching, adding, removing, and counting queues.
//! Each scenario runs standard messages through `port_output`, and the test compares its log line by line with the output recorded from the reference run.

use std::fmt::Write;
use std::rc::Rc;

use framework::Object;
use framework::message_queue2::{MessageQueue2, MessageQueueManager2, MessageQueueManager2Interface, QueueRef};
use framework::message2::{Message2, MessageRef, StandardMessage};

fn msg(t: u32, d1: u64) -> MessageRef {
    let m = StandardMessage::new();
    m.set_type(t);
    m.set_data(1, d1);
    m
}

fn d1(m: Option<&MessageRef>) -> u64 {
    m.map_or(0, |m| m.get_data(1))
}

fn port_output() -> String {
    let mut o = String::new();
    let qc = MessageQueue2::new();
    let q: QueueRef = qc.clone();
    let qi = |iid| i32::from(qc.clone().by_id(iid).is_some());
    writeln!(o, "qi a52294cd={} 1={} 652294bc={}", qi(0xa52294cd), qi(1), qi(0x652294bc)).unwrap();
    let dump = |o: &mut String, tag: &str| {
        writeln!(
            o,
            "{tag} count={} front=0x{:x} back=0x{:x}",
            q.get_message_count(),
            q.peek_front_type(),
            q.peek_back_type()
        )
        .unwrap();
    };
    let get = |o: &mut String, tag: &str, m: Option<MessageRef>| {
        writeln!(o, "{tag} -> {} d1={}", i32::from(m.is_some()), d1(m.as_ref())).unwrap();
    };
    dump(&mut o, "empty");
    get(&mut o, "get_front empty", q.get_front_message());
    get(&mut o, "peek_back empty", q.peek_back_message());
    for (t, d) in [(0xa, 1), (0xb, 2), (0xa, 3), (0xc, 4)] {
        q.push_back(Some(msg(t, d)));
    }
    q.push_front(Some(msg(0xb, 5)));
    q.push_back(Some(msg(0xa, 6)));
    q.push_back(Some(msg(0xb, 7)));
    dump(&mut o, "filled");
    writeln!(o, "peek_any_type a={} d={}", i32::from(q.peek_anywhere_type(0xa)), i32::from(q.peek_anywhere_type(0xd)))
        .unwrap();
    get(&mut o, "peek_front", q.peek_front_message());
    get(&mut o, "peek_back", q.peek_back_message());
    let (pa, pb, pc, pd) = (msg(0xa, 100), msg(0xb, 101), msg(0xc, 102), msg(0xd, 103));
    get(&mut o, "peek_any c", q.peek_anywhere_message(&*pc));
    get(&mut o, "peek_any d", q.peek_anywhere_message(&*pd));
    writeln!(o, "rm_first_type a={}", i32::from(q.remove_first_found_type(0xa))).unwrap();
    dump(&mut o, "r1");
    writeln!(o, "rm_last_type b={}", i32::from(q.remove_last_found_type(0xb))).unwrap();
    dump(&mut o, "r2");
    writeln!(o, "rm_first_msg b={}", i32::from(q.remove_first_found(&*pb))).unwrap();
    dump(&mut o, "r3");
    writeln!(o, "rm_last_msg a={}", i32::from(q.remove_last_found(&*pa))).unwrap();
    dump(&mut o, "r4");
    writeln!(
        o,
        "rm_first_type d={} rm_last_msg d={}",
        i32::from(q.remove_first_found_type(0xd)),
        i32::from(q.remove_last_found(&*pd))
    )
    .unwrap();
    get(&mut o, "get_any a", q.get_anywhere_message(&*pa));
    dump(&mut o, "r5");
    q.push_back(Some(msg(0xb, 8)));
    q.push_front(Some(msg(0xc, 9)));
    q.push_back(Some(msg(0xc, 10)));
    dump(&mut o, "r6");
    writeln!(o, "rm_all_type c={}", q.remove_all_found_type(0xc)).unwrap();
    dump(&mut o, "r7");
    q.push_back(Some(msg(0xa, 11)));
    writeln!(o, "rm_all_msg b={}", q.remove_all_found(&*pb)).unwrap();
    dump(&mut o, "r8");
    q.push_back(Some(msg(0xc, 12)));
    q.push_back(Some(msg(0xb, 13)));
    get(&mut o, "get_back", q.get_back_message());
    get(&mut o, "get_front", q.get_front_message());
    get(&mut o, "get_front_block", Some(q.get_front_message_block()));
    dump(&mut o, "r9");
    q.push_back(Some(msg(0xa, 14)));
    q.push_back(Some(msg(0xa, 15)));
    get(&mut o, "get_back_block", Some(q.get_back_message_block()));
    writeln!(o, "rm_all={}", q.remove_all()).unwrap();
    dump(&mut o, "r10");

    let mg = MessageQueueManager2::new();
    writeln!(o, "mqi 652294bc={}", i32::from(mg.clone().by_id(0x652294bc).is_some())).unwrap();
    let b = |v: bool| i32::from(v);
    let (a1, a2, a3) = (mg.add_queue(5), mg.add_queue(5), mg.add_queue(2));
    writeln!(o, "add 5={} 5={} 2={}", b(a1), b(a2), b(a3)).unwrap();
    let (w1, w2, w3) =
        (mg.add_queue_with(9, None), mg.add_queue_with(2, Some(q.clone())), mg.add_queue_with(4, Some(q.clone())));
    writeln!(o, "add_with 9 null={} 2 q={} 4 q={}", b(w1), b(w2), b(w3)).unwrap();
    writeln!(o, "count={}", mg.get_queue_count()).unwrap();
    let g = mg.get_queue(7);
    writeln!(o, "get 7={} null={}", b(g.is_some()), b(g.is_none())).unwrap();
    let g = mg.get_queue(4);
    writeln!(o, "get 4={} same={}", b(g.is_some()), b(g.as_ref().is_some_and(|g| Rc::ptr_eq(g, &q)))).unwrap();
    let g = mg.get_queue(5);
    writeln!(o, "get 5={} new={}", b(g.is_some()), b(g.as_ref().is_some_and(|g| !Rc::ptr_eq(g, &q)))).unwrap();
    let q5 = g.unwrap();
    let (p1, p2) = (mg.remove_queue_ptr(Some(&q)), mg.remove_queue_ptr(Some(&q)));
    writeln!(o, "rm_ptr q={} q={}", b(p1), b(p2)).unwrap();
    writeln!(o, "count={}", mg.get_queue_count()).unwrap();
    let (p3, p4) = (mg.remove_queue_ptr(None), mg.remove_queue_ptr(Some(&q5)));
    writeln!(o, "rm_ptr null={} rm_ptr q5={}", b(p3), b(p4)).unwrap();
    let (r1, r2, r3) = (mg.remove_queue(5), mg.remove_queue(2), mg.remove_queue(2));
    writeln!(o, "rm_id 5={} 2={} 2={}", b(r1), b(r2), b(r3)).unwrap();
    writeln!(o, "count={}", mg.get_queue_count()).unwrap();
    let (x1, x2, x3) = (mg.add_queue(1), mg.add_queue(3), mg.remove_all_queues());
    writeln!(o, "add 1={} 3={} all={} count={}", b(x1), b(x2), b(x3), mg.get_queue_count()).unwrap();
    writeln!(o, "init={} shutdown={}", b(mg.init()), b(mg.shutdown())).unwrap();
    o
}

/// MessageQueue2: the queue's push/peek/remove/get calls keep the order the original keeps
/// (front/back, first/last/all found by type or by message, the empty-queue results) and
/// interface answers only the queue and `Object` ids.
#[test]
fn message_queue2_matches_the_original_log() {
    let out = port_output();
    let lines: Vec<&str> = out.lines().collect();
    let expected = [
        "qi a52294cd=1 1=1 652294bc=0",
        "empty count=0 front=0x0 back=0x0",
        "get_front empty -> 0 d1=0",
        "peek_back empty -> 0 d1=0",
        "filled count=7 front=0xb back=0xb",
        "peek_any_type a=1 d=0",
        "peek_front -> 1 d1=5",
        "peek_back -> 1 d1=7",
        "peek_any c -> 1 d1=4",
        "peek_any d -> 0 d1=0",
        "rm_first_type a=1",
        "r1 count=6 front=0xb back=0xb",
        "rm_last_type b=1",
        "r2 count=5 front=0xb back=0xa",
        "rm_first_msg b=1",
        "r3 count=4 front=0xb back=0xa",
        "rm_last_msg a=1",
        "r4 count=3 front=0xb back=0xc",
        "rm_first_type d=0 rm_last_msg d=0",
        "get_any a -> 1 d1=3",
        "r5 count=2 front=0xb back=0xc",
        "r6 count=5 front=0xc back=0xc",
        "rm_all_type c=3",
        "r7 count=2 front=0xb back=0xb",
        "rm_all_msg b=2",
        "r8 count=1 front=0xa back=0xa",
        "get_back -> 1 d1=13",
        "get_front -> 1 d1=11",
        "get_front_block -> 1 d1=12",
        "r9 count=0 front=0x0 back=0x0",
        "get_back_block -> 1 d1=15",
        "rm_all=1",
        "r10 count=0 front=0x0 back=0x0",
    ];
    assert_eq!(lines[..33], expected);
}

/// MessageQueueManager2: queues by id, a queue shared under two ids is removed once per
/// pointer, `RemoveAllQueues`, and the `Init`/`Shutdown` results.
#[test]
fn message_queue_manager2_matches_the_original_log() {
    let out = port_output();
    let lines: Vec<&str> = out.lines().collect();
    let expected = [
        "mqi 652294bc=1",
        "add 5=1 5=0 2=1",
        "add_with 9 null=1 2 q=0 4 q=1",
        "count=4",
        "get 7=0 null=1",
        "get 4=1 same=1",
        "get 5=1 new=1",
        "rm_ptr q=1 q=0",
        "count=3",
        "rm_ptr null=1 rm_ptr q5=1",
        "rm_id 5=0 2=1 2=0",
        "count=0",
        "add 1=1 3=1 all=1 count=0",
        "init=1 shutdown=1",
    ];
    assert_eq!(lines[33..], expected);
}
