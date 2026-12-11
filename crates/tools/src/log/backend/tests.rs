use super::*;
use std::sync::Arc;

#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Vec<Vec<u8>>>>, Arc<AtomicI32>);
impl LogStream for Shared {
    fn write_text(&mut self, bytes: &[u8]) {
        self.0.lock().unwrap().push(bytes.to_vec());
    }
    fn flush(&mut self) {
        self.1.fetch_add(1, AtomicOrdering::Relaxed);
    }
}

#[test]
fn levels_default_and_groups_case_insensitive() {
    let b = OutputBackEndBase::new();
    assert_eq!(b.get_output_level(None), i32::MAX);
    assert_eq!(b.get_output_level(Some("x")), i32::MAX);
    b.set_output_level(Some("Sim"), 3);
    assert_eq!(b.get_output_level(Some("sim")), 3);
    assert_eq!(b.get_output_level(Some("other")), i32::MAX);
    b.set_output_level(None, 5);
    assert_eq!(b.get_output_level(Some("SIM")), 5, "None clears the group table");
}

#[test]
fn line_format_and_flush_every_message() {
    let sink = Shared::default();
    let be = DefaultOutputBackEnd::new("file", Some(Box::new(sink.clone())), false);
    be.output("Traffic", 0, "jam\n");
    be.output("Traffic", 0, "clear\n");
    let w = sink.0.lock().unwrap();
    assert_eq!(w.as_slice(), &[b"Traffic: jam\n".to_vec(), b"Traffic: clear\n".to_vec()]);
    assert_eq!(sink.1.load(AtomicOrdering::Relaxed), 2);
}

#[test]
fn long_lines_are_written_in_four_pieces() {
    let sink = Shared::default();
    let be = DefaultOutputBackEnd::new("file", Some(Box::new(sink.clone())), false);
    let text = "x".repeat(LOG_LINE_STACK_LIMIT - 4); // "g: " + text = 3966 -> one write
    be.output("g", 0, &text);
    let long = "y".repeat(LOG_LINE_STACK_LIMIT - 2); // 3968 -> four writes
    be.output("g", 0, &long);
    let w = sink.0.lock().unwrap();
    assert_eq!(w.len(), 1 + 4);
    assert_eq!(w[1], b"");
    assert_eq!(w[2], b"g");
    assert_eq!(w[3], b": ");
}

#[test]
fn timestamp_digits() {
    assert_eq!(format_seconds_of_day(0), "00:00:00 ");
    assert_eq!(format_seconds_of_day(13 * 3600 + 5 * 60 + 9), "13:05:09 ");
    assert_eq!(format_seconds_of_day(86400 + 61), "00:01:01 ");
    let p = DefaultOutputBackEnd::timestamp_prefix();
    assert_eq!(p.len(), 9);
    assert_eq!(&p[2..3], ":");
}

/// The 32-bit day arithmetic of the original: exact until the u32 seconds
/// count overflows on 2037-02-06 at 06:28:16, then 23296 s behind.
#[test]
fn timestamp_uses_32_bit_seconds_since_1901() {
    let t = |y, mo, d, h, mi, s| format_seconds_of_day(timestamp_seconds(y, mo, d, h, mi, s));
    assert_eq!(timestamp_seconds(1901, 1, 1, 0, 0, 5), 5);
    assert_eq!(t(2026, 11, 13, 13, 5, 9), "13:05:09 ");
    assert_eq!(t(2037, 2, 6, 6, 28, 15), "06:28:15 ");
    assert_eq!(timestamp_seconds(2037, 2, 6, 6, 28, 16), 0, "2^32 wraps to 0");
    assert_eq!(t(2037, 2, 6, 6, 28, 16), "00:00:00 ");
    assert_eq!(t(2040, 1, 1, 0, 0, 0), "17:31:44 ");
    assert_eq!(timestamp_seconds(2026, 2, 30, 1, 2, 3), 0, "invalid date -> 0");
}

#[test]
fn no_stream_no_output() {
    let be = DefaultOutputBackEnd::new("none", None, true);
    be.output("g", 0, "text"); // must not panic
}

#[test]
fn default_names_count_up() {
    let a = TracingOutputBackEnd::new().name();
    let b = TracingOutputBackEnd::new().name();
    let na: i32 = a.trim_start_matches("BackEnd").parse().unwrap();
    let nb: i32 = b.trim_start_matches("BackEnd").parse().unwrap();
    assert!(nb > na);
}

#[test]
fn dump_format() {
    let b = OutputBackEndBase::new();
    b.set_name("BE");
    b.set_output_level(Some("zeta"), 4);
    b.set_output_level(Some("Alpha"), 0);
    let mut out = Vec::new();
    b.dump_output_levels(&mut out);
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "Backend BE:\n-------------\nAll unspecified groups showing all\nGroup 'Alpha' showing none\nGroup 'zeta' showing >= warnings\n-------------\n"
    );
}
