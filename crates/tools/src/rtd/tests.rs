use super::*;

#[derive(Default)]
struct Recorder(Mutex<Vec<(&'static str, u32)>>);
impl RtdMessageServer for Recorder {
    fn post_message(&self, m: u32) {
        self.0.lock().unwrap().push(("post", m));
    }
    fn send_message(&self, m: u32) {
        self.0.lock().unwrap().push(("send", m));
    }
}

#[test]
fn show_hide_post_messages() {
    let rtd = RealtimeDebugDisplay::new();
    let rec = Arc::new(Recorder::default());
    rtd.set_message_server(Some(rec.clone()));
    assert!(!rtd.is_visible());
    rtd.show();
    assert!(rtd.is_visible());
    rtd.hide();
    assert!(!rtd.is_visible());
    assert_eq!(*rec.0.lock().unwrap(), vec![("post", MSG_RTD_SHOW), ("post", MSG_RTD_HIDE)]);
}

#[test]
fn add_posts_remove_sends_relayout() {
    let rtd = RealtimeDebugDisplay::new();
    let rec = Arc::new(Recorder::default());
    rtd.set_message_server(Some(rec.clone()));
    let line = text_source("fps 30");
    let vals = value_source(&[1.0, 2.0]);
    assert!(rtd.add_line(line.clone()));
    assert!(rtd.add_bar_graph(vals.clone(), 2));
    assert!(!rtd.remove_strip_meter(&vals), "kind must match");
    assert!(rtd.remove_bar_graph(&vals));
    assert!(rtd.remove_line(&line));
    assert!(!rtd.remove_line(&line));
    assert_eq!(
        *rec.0.lock().unwrap(),
        vec![
            ("post", MSG_RTD_RELAYOUT),
            ("post", MSG_RTD_RELAYOUT),
            ("send", MSG_RTD_RELAYOUT),
            ("send", MSG_RTD_RELAYOUT)
        ]
    );
}

#[test]
fn identity_not_equality() {
    let rtd = RealtimeDebugDisplay::new();
    rtd.add_line(text_source("a"));
    assert!(!rtd.remove_line(&text_source("a")));
}

#[test]
fn labeled_strip_meter_quirk() {
    let rtd = RealtimeDebugDisplay::new();
    let v = value_source(&[1.0]);
    rtd.add_strip_meter_labeled(v.clone(), 1, &["x"]);
    assert_eq!(rtd.entries()[0].kind(), RTD_KIND_TEXT);
    assert!(!rtd.remove_strip_meter(&v));
    let strip_source = value_source(&[1.0]);
    rtd.add_strip_meter(strip_source.clone(), 1);
    assert_eq!(rtd.entries()[1].kind(), RTD_KIND_STRIP_METER);
    assert!(rtd.remove_strip_meter(&strip_source));
}

#[test]
fn text_dirty_rule() {
    let s = text_source("a");
    let e = RtdEntry::text(s.clone());
    assert!(e.is_dirty());
    assert!(!e.is_dirty());
    *s.write().unwrap() = "b".into();
    assert!(e.is_dirty());
    assert_eq!(e.cached_text(), "b");
}

/// FromChar(ToChar()) copies up to the first NUL, so the cache never
/// matches and the line stays dirty, painting only the part before it.
#[test]
fn text_with_nul_is_always_dirty() {
    let s = text_source("ab\0cd");
    let e = RtdEntry::text(s.clone());
    assert!(e.is_dirty());
    assert_eq!(e.cached_text(), "ab");
    assert!(e.is_dirty());
    assert!(e.is_dirty());
    assert_eq!(e.cached_text(), "ab");
}

#[test]
fn value_dirty_rule_is_strictly_more_than_one() {
    let v = value_source(&[10.0, 20.0]);
    let e = RtdEntry::values(1, v.clone(), 2, vec![]);
    assert!(e.is_dirty(), "first check is dirty");
    assert_eq!(e.snapshot(), vec![10.0, 20.0]);
    assert!(!e.is_dirty());
    v.write().unwrap()[1] = 21.0; // exactly 1.0 apart
    assert!(!e.is_dirty());
    v.write().unwrap()[1] = 21.5;
    assert!(e.is_dirty());
    v.write().unwrap()[0] = f32::NAN;
    assert!(!e.is_dirty(), "NaN compares false both ways");
    let empty = RtdEntry::values(1, value_source(&[]), 0, vec![]);
    assert!(!empty.is_dirty());
}

#[test]
fn shutdown_clears() {
    let rtd = RealtimeDebugDisplay::new();
    rtd.add_line(text_source("a"));
    rtd.shutdown_service();
    assert!(rtd.entries().is_empty());
}
