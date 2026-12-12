//! The default `Log` back end turns messages into `tracing` events.
//! Kept in its own test binary: `tracing` caches per-callsite interest
//! globally, which races with other tests that log without a subscriber.

use tools::gzlog;
use tools::log::LogService;

mod capture {
    use std::sync::{Arc, Mutex};
    use tracing::field::{Field, Visit};
    use tracing::span::{Attributes, Id, Record};
    use tracing::{Event, Metadata, Subscriber};

    /// One captured event: target, level, group, message.
    pub type CapturedEvent = (String, String, String, String);

    #[derive(Clone, Default)]
    pub struct Capture(pub Arc<Mutex<Vec<CapturedEvent>>>);

    struct V {
        group: String,
        message: String,
    }
    impl Visit for V {
        fn record_str(&mut self, f: &Field, v: &str) {
            if f.name() == "group" {
                self.group = v.to_string();
            }
        }
        fn record_debug(&mut self, f: &Field, v: &dyn std::fmt::Debug) {
            match f.name() {
                "message" => self.message = format!("{v:?}"),
                "group" => self.group = format!("{v:?}"),
                _ => {}
            }
        }
    }

    impl Subscriber for Capture {
        fn enabled(&self, _: &Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, _: &Attributes<'_>) -> Id {
            Id::from_u64(1)
        }
        fn record(&self, _: &Id, _: &Record<'_>) {}
        fn record_follows_from(&self, _: &Id, _: &Id) {}
        fn event(&self, e: &Event<'_>) {
            let mut v = V { group: String::new(), message: String::new() };
            e.record(&mut v);
            let m = e.metadata();
            self.0.lock().unwrap().push((m.target().to_string(), m.level().to_string(), v.group, v.message));
        }
        fn enter(&self, _: &Id) {}
        fn exit(&self, _: &Id) {}
    }
}

#[test]
fn default_back_end_emits_tracing_events() {
    let cap = capture::Capture::default();
    let events = cap.0.clone();
    tracing::subscriber::with_default(cap, || {
        // The other tests of this binary log through the same callsites on their own threads, with no subscriber. A
        // callsite first reached there while this subscriber was being registered can cache "nobody listens" and drop
        // this thread's event too; computing every callsite's interest again with this subscriber live rules that out.
        tracing::callsite::rebuild_interest_cache();
        let svc = LogService::new();
        svc.init_service();
        svc.set_output_level(None, None, svc.log_level_from_string(Some("all")));
        gzlog!(svc, "Sim", "tick {}\n", 7);
        gzlog!(svc, "Sim", level = 3, "warning\n");
        gzlog!(svc, "Sim", level = 7, "debug\n");
    });
    let ev = events.lock().unwrap();
    assert_eq!(ev.len(), 3);
    assert_eq!(ev[0], ("gzlog".into(), "ERROR".into(), "Sim".into(), "tick 7".into()));
    assert_eq!(ev[1].1, "WARN");
    assert_eq!(ev[2].1, "DEBUG");
}
