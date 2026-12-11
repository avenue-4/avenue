//! Counts read from a save are bounded: a corrupt count yields an empty result instead of a huge allocation or loop.
use super::*;
use av_testkit::RamSegment;

fn stream(bytes: Vec<u8>) -> Rc<dyn IStream> {
    let seg = RamSegment::new();
    seg.set_record(1, 2, 3, bytes);
    let key = PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 };
    let dseg: Rc<dyn DBSegmentInterface> = seg;
    dseg.open_i_stream(&key).unwrap().as_istream().unwrap()
}

/// Behaviour: a response curve with a point count beyond any real save reads as an empty curve. Why: the count sizes the point list and comes straight from the save.
#[test]
fn response_curve_with_corrupt_count_reads_empty() {
    let s = stream(u32::MAX.to_le_bytes().to_vec());
    let mut c = ResponseCurve::default();
    read_response_curve(&*s, &mut c);
    assert!(c.data.is_empty());
}

/// Behaviour: a response curve cut short reads as an empty curve. Why: a stream error ends the read instead of keeping zeroed points.
#[test]
fn truncated_response_curve_reads_empty() {
    let s = stream(5u32.to_le_bytes().to_vec());
    let mut c = ResponseCurve::default();
    read_response_curve(&*s, &mut c);
    assert!(c.data.is_empty());
}
