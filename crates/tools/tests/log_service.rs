//! `Log::cService` behaviour: levels per group, options, back ends,
//! threads, re-entrancy, tracing output.

use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tools::gzlog;
use tools::log::{LogService, LogStream, OutputBackEnd, OutputBackEndBase};

#[derive(Clone, Default)]
struct Sink(Arc<Mutex<Vec<u8>>>);
impl Write for Sink {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl Sink {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

fn service_with_sink() -> (LogService, Sink) {
    let svc = LogService::new();
    svc.init_service();
    let sink = Sink::default();
    svc.add_output_stream("file", Box::new(sink.clone()) as Box<dyn LogStream>, false);
    (svc, sink)
}

#[test]
fn nothing_before_init() {
    let svc = LogService::new();
    let sink = Sink::default();
    svc.add_output_stream("file", Box::new(sink.clone()), false);
    gzlog!(svc, "G", "x\n");
    assert_eq!(sink.text(), "");
    assert_eq!(svc.group_list(), [] as [std::string::String; 0]);
}

#[test]
fn group_levels_filter_messages() {
    let (svc, sink) = service_with_sink();
    // logLevel "warnings" = 4: levels 0..=3 pass.
    svc.set_output_level(None, Some("Traffic"), svc.log_level_from_string(Some("warnings")));
    gzlog!(svc, "Traffic", level = 3, "warn {}\n", 1);
    gzlog!(svc, "Traffic", level = 4, "too verbose\n");
    gzlog!(svc, "traffic", level = 5, "case-insensitive group\n");
    gzlog!(svc, "Other", level = 100, "default is INT_MAX\n");
    gzlog!(svc, "Other", "plain output is level 0\n");
    assert_eq!(sink.text(), "Traffic: warn 1\nOther: default is INT_MAX\nOther: plain output is level 0\n");
    // Levels use cLessString (case-insensitive) but the group set f98 is a
    // set<ibasic_string> compared with memcmp: "Traffic" and "traffic" are two
    // entries, in byte order.
    assert_eq!(svc.group_list(), vec!["Other".to_string(), "Traffic".to_string(), "traffic".to_string()]);
}

/// `vsnprintf` output is used as a C string: text after a NUL is lost.
#[test]
fn text_ends_at_first_nul() {
    let (svc, sink) = service_with_sink();
    gzlog!(svc, "G", "a{}b\n", '\0');
    assert_eq!(sink.text(), "G: a");
}

#[test]
fn none_and_all_have_opposite_meaning_in_the_two_scales() {
    let (svc, sink) = service_with_sink();
    svc.set_output_level(None, Some("A"), svc.log_level_from_string(Some("none"))); // 0
    svc.set_output_level(None, Some("B"), svc.filter_level_from_string(Some("none"))); // INT_MAX
    gzlog!(svc, "A", "hidden\n");
    gzlog!(svc, "B", "shown\n");
    assert_eq!(sink.text(), "B: shown\n");
}

#[test]
fn default_level_reset_clears_groups() {
    let (svc, sink) = service_with_sink();
    svc.set_output_level(None, Some("A"), 0);
    svc.set_output_level(None, None, 2);
    gzlog!(svc, "A", level = 1, "A back to default\n");
    gzlog!(svc, "B", level = 2, "B filtered\n");
    assert_eq!(sink.text(), "A: A back to default\n");
}

#[test]
fn per_back_end_levels() {
    let (svc, sink) = service_with_sink();
    let sink2 = Sink::default();
    svc.add_output_stream("second", Box::new(sink2.clone()), false);
    // GetOutputBackEnd first checks the exact name in the (memcmp) name set.
    svc.set_output_level(Some("SECOND"), Some("G"), 0);
    assert!(svc.get_output_back_end("SECOND").is_none());
    assert_eq!(svc.get_output_back_end("second").unwrap().get_output_level(Some("g")), i32::MAX);
    svc.set_output_level(Some("second"), Some("G"), 0);
    gzlog!(svc, "G", "m\n");
    assert_eq!(sink.text(), "G: m\n");
    assert_eq!(sink2.text(), "");
    assert_eq!(svc.get_output_back_end("second").unwrap().get_output_level(Some("g")), 0);
}

#[test]
fn back_end_names_are_unique_case_sensitive_and_survive_remove_all() {
    let (svc, _sink) = service_with_sink();
    let be: Arc<dyn OutputBackEnd> = Arc::new(Named::default());
    assert!(!svc.add_output_back_end("file", be.clone()), "exact name taken");
    assert!(svc.add_output_back_end("mine", be.clone()));
    assert_eq!(be.name(), "mine");
    assert!(!svc.remove_output_back_end("MINE"), "the name set is case-sensitive");
    assert!(svc.remove_output_back_end("mine"));
    assert!(!svc.remove_output_back_end("mine"));
    svc.remove_all_output_back_ends();
    assert!(svc.back_ends().is_empty());
    assert!(!svc.add_output_back_end("file", be), "names stay reserved after RemoveAll");
}

/// "FILE" is a new name next to "file"; removing it drops the first back end
/// whose name matches with strcasecmp (the older "file" one) and the exact
/// name "FILE" from the set, as `RemoveOutputBackEnd` does.
#[test]
fn names_differing_in_case_are_distinct() {
    let (svc, sink) = service_with_sink();
    let upper: Arc<dyn OutputBackEnd> = Arc::new(Named::default());
    assert!(svc.add_output_back_end("FILE", upper.clone()));
    assert_eq!(svc.output_back_end_list(), vec!["FILE".to_string(), "file".to_string()]);
    assert_eq!(svc.get_output_back_end("FILE").unwrap().name(), "file", "first strcasecmp match");
    assert!(svc.remove_output_back_end("FILE"));
    assert_eq!(svc.output_back_end_list(), vec!["file".to_string()]);
    let left = svc.back_ends();
    assert_eq!(left.len(), 2, "default back end + the one named FILE");
    assert!(left.iter().any(|b| b.name() == "FILE"));
    gzlog!(svc, "G", "gone\n");
    assert_eq!(sink.text(), "", "the stream back end was the one removed");
}

/// The framework calls `SystemServiceInterface::init`; the original Init reads the
/// command line itself, so the options must apply on that path too.
#[test]
fn system_service_init_reads_the_option_source() {
    use framework::system_service::SystemServiceInterface;
    let mut svc = LogService::new();
    let cmd = framework::cmdline::CmdLine::new(vec!["sc4".into(), "-filterLevel:Sim=errors".into()]);
    svc.set_option_source(Some(Box::new(cmd)));
    assert!(SystemServiceInterface::init(&mut svc));
    assert_eq!(svc.back_ends()[0].get_output_level(Some("sim")), 1);
}

#[test]
fn new_back_end_inherits_service_levels() {
    let (svc, _sink) = service_with_sink();
    svc.set_output_level(None, None, 5);
    svc.set_output_level(None, Some("G"), 2);
    let be: Arc<dyn OutputBackEnd> = Arc::new(Named::default());
    svc.add_output_back_end("late", be.clone());
    assert_eq!(be.get_output_level(None), 5);
    assert_eq!(be.get_output_level(Some("g")), 2);
}

#[test]
fn options_filter_and_log_level() {
    let svc = LogService::new();
    let opts = |name: &str| match name {
        "filterLevel" => Some("debug:Sim=warnings".to_string()),
        "logLevel" => Some("Traffic=errors".to_string()),
        _ => None,
    };
    svc.init_with_options(Some(&opts));
    let be = svc.back_ends()[0].clone(); // default (tracing) back end
    assert_eq!(be.get_output_level(Some("Sim")), 3);
    assert_eq!(be.get_output_level(Some("anything")), 7, "bare token sets the default");
    // A bare level token later in the list would wipe the group table (SetOutputLevel(null, null, n)).
    svc.set_output_level(None, None, 7);
    assert_eq!(be.get_output_level(Some("Sim")), 7);
    svc.set_output_level(None, Some("Sim"), 3);
    svc.set_output_level(None, Some("Traffic"), 2);
    assert_eq!(be.get_output_level(Some("Traffic")), 2);
    let mut dump = Vec::new();
    svc.dump_output_levels(&mut dump);
    let dump = String::from_utf8(dump).unwrap();
    assert!(dump.starts_with(
        "All Backends:\n-------------\nAll unspecified groups showing >= infoPlus\nGroup 'Sim' showing >= errorsPlus\nGroup 'Traffic' showing >= errors\n-------------\nBackend BackEnd"
    ), "{dump}");
}

#[test]
fn options_from_command_line() {
    let svc = LogService::new();
    let cmd = framework::cmdline::CmdLine::new(vec!["sc4".into(), "-logLevel:none".into()]);
    svc.init_with_options(Some(&cmd));
    assert_eq!(svc.back_ends()[0].get_output_level(Some("x")), 0);
}

#[test]
fn other_threads_wait_for_tick() {
    let (svc, sink) = service_with_sink();
    let svc = Arc::new(svc);
    let s2 = svc.clone();
    std::thread::spawn(move || gzlog!(s2, "Worker", "from thread\n")).join().unwrap();
    assert_eq!(sink.text(), "");
    assert_eq!(svc.pending_count(), 1);
    svc.tick();
    assert_eq!(sink.text(), "Worker: from thread\n");
}

#[test]
fn long_messages_are_cut_at_1024_bytes() {
    let (svc, sink) = service_with_sink();
    gzlog!(svc, "G", "{}", "z".repeat(3000));
    assert_eq!(sink.text().len(), "G: ".len() + 1024);
}

#[test]
fn shutdown_drops_back_ends() {
    let (svc, sink) = service_with_sink();
    svc.shutdown_service();
    gzlog!(svc, "G", "x\n");
    assert_eq!(sink.text(), "");
    assert!(svc.back_ends().is_empty());
    assert_eq!(svc.output_back_end_list(), [] as [std::string::String; 0]);
}

// ------------------------------------------------------------- re-entrancy --

#[derive(Default)]
struct Named(OutputBackEndBase);
impl OutputBackEnd for Named {
    framework::delegate! { to self.0;
        fn set_output_level(&self, g: Option<&str>, l: i32);
        fn get_output_level(&self, g: Option<&str>) -> i32;
        fn dump_output_levels(&self, out: &mut dyn Write);
    }
    fn output(&self, _g: &str, _l: i32, _t: &str) {}
    framework::delegate! { to self.0;
        fn set_name(&self, n: &str);
        fn name(&self) -> String;
    }
}

/// Back end that records everything and, for group "Echo", logs `n` more
/// messages from inside `output` (on the main thread).
struct Echo {
    base: OutputBackEndBase,
    svc: Mutex<Option<Arc<LogService>>>,
    seen: Mutex<Vec<String>>,
    extra: usize,
    calls: AtomicUsize,
}
impl OutputBackEnd for Echo {
    framework::delegate! { to self.base;
        fn set_output_level(&self, g: Option<&str>, l: i32);
        fn get_output_level(&self, g: Option<&str>) -> i32;
        fn dump_output_levels(&self, out: &mut dyn Write);
    }
    fn output(&self, g: &str, _l: i32, t: &str) {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.seen.lock().unwrap().push(format!("{g}:{t}"));
        if g == "Echo" {
            let svc = self.svc.lock().unwrap().clone().unwrap();
            for i in 0..self.extra {
                svc.output_low_level("Inner", 0, &format!("i{i}"));
            }
        }
    }
    framework::delegate! { to self.base;
        fn set_name(&self, n: &str);
        fn name(&self) -> String;
    }
}

fn echo_service(extra: usize) -> (Arc<LogService>, Arc<Echo>) {
    let svc = Arc::new(LogService::new());
    svc.init_service();
    svc.remove_all_output_back_ends();
    let echo = Arc::new(Echo {
        base: OutputBackEndBase::new(),
        svc: Mutex::new(Some(svc.clone())),
        seen: Mutex::new(vec![]),
        extra,
        calls: AtomicUsize::new(0),
    });
    svc.add_output_back_end("echo", echo.clone());
    (svc, echo)
}

/// Original quirk: a message logged while a back end is writing is queued and
/// then delivered twice (once at depth 2, again at depth 3 because it is
/// still at the head of the queue).
#[test]
fn reentrant_message_is_delivered_twice() {
    let (svc, echo) = echo_service(1);
    svc.output_low_level("Echo", 0, "outer");
    assert_eq!(*echo.seen.lock().unwrap(), vec!["Echo:outer", "Inner:i0", "Inner:i0"]);
    *echo.svc.lock().unwrap() = None;
}

/// Original quirk: with two queued messages, only the first survives (twice);
/// the second hits the depth limit of 4 and is dropped.
#[test]
fn reentrant_second_message_is_dropped() {
    let (svc, echo) = echo_service(2);
    svc.output_low_level("Echo", 0, "outer");
    assert_eq!(*echo.seen.lock().unwrap(), vec!["Echo:outer", "Inner:i0", "Inner:i0"]);
    *echo.svc.lock().unwrap() = None;
}

/// Records every message it gets.
#[derive(Default)]
struct Recorder {
    base: OutputBackEndBase,
    seen: Mutex<Vec<String>>,
}
impl OutputBackEnd for Recorder {
    framework::delegate! { to self.base;
        fn set_output_level(&self, g: Option<&str>, l: i32);
        fn get_output_level(&self, g: Option<&str>) -> i32;
        fn dump_output_levels(&self, out: &mut dyn Write);
    }
    fn output(&self, g: &str, _l: i32, t: &str) {
        self.seen.lock().unwrap().push(format!("{g}:{t}"));
    }
    framework::delegate! { to self.base;
        fn set_name(&self, n: &str);
        fn name(&self) -> String;
    }
}

/// Runs `action` on the service the first time it outputs.
struct Hook {
    base: OutputBackEndBase,
    svc: Mutex<Option<Arc<LogService>>>,
    action: Box<dyn Fn(&LogService) + Send + Sync>,
}
impl OutputBackEnd for Hook {
    framework::delegate! { to self.base;
        fn set_output_level(&self, g: Option<&str>, l: i32);
        fn get_output_level(&self, g: Option<&str>) -> i32;
        fn dump_output_levels(&self, out: &mut dyn Write);
    }
    fn output(&self, _g: &str, _l: i32, _t: &str) {
        if let Some(svc) = self.svc.lock().unwrap().take() {
            (self.action)(&svc);
        }
    }
    framework::delegate! { to self.base;
        fn set_name(&self, n: &str);
        fn name(&self) -> String;
    }
}

fn hook_service(action: impl Fn(&LogService) + Send + Sync + 'static) -> Arc<LogService> {
    let svc = Arc::new(LogService::new());
    svc.init_service();
    svc.remove_all_output_back_ends();
    let hook =
        Arc::new(Hook { base: OutputBackEndBase::new(), svc: Mutex::new(Some(svc.clone())), action: Box::new(action) });
    svc.add_output_back_end("hook", hook);
    svc
}

/// `OutputLowLevel` walks the live list: a back end added while the message is
/// being dispatched gets that same message.
#[test]
fn back_end_added_during_dispatch_gets_the_message() {
    let late = Arc::new(Recorder::default());
    let l2 = late.clone();
    let svc = hook_service(move |s| {
        s.add_output_back_end("late", l2.clone());
    });
    svc.output_low_level("G", 0, "m");
    assert_eq!(*late.seen.lock().unwrap(), vec!["G:m"]);
}

/// ...and one removed further down the list does not.
#[test]
fn back_end_removed_during_dispatch_is_skipped() {
    let svc = hook_service(|s| {
        s.remove_output_back_end("victim");
    });
    let victim = Arc::new(Recorder::default());
    let after = Arc::new(Recorder::default());
    svc.add_output_back_end("victim", victim.clone());
    svc.add_output_back_end("after", after.clone());
    svc.output_low_level("G", 0, "m");
    assert!(victim.seen.lock().unwrap().is_empty());
    assert_eq!(*after.seen.lock().unwrap(), vec!["G:m"]);
}

#[test]
fn without_subscriber_default_output_is_discarded() {
    // Same as the game's null debug stream: must simply not panic or print.
    let svc = LogService::new();
    svc.init_service();
    gzlog!(svc, "Sim", "nobody listens\n");
    assert_eq!(svc.back_ends().len(), 1);
}
