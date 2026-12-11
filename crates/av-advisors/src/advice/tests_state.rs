use super::*;

use av_testkit::{RamSegment, World};

fn le_u16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn le_i32(b: &[u8], at: usize) -> i32 {
    i32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

fn le_u32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

/// Saves the advice into a fresh segment and returns the record bytes.
fn saved(a: &Rc<Advice>) -> Vec<u8> {
    let seg = RamSegment::new();
    assert!(seg.write(a.as_ref(), 1, 2, 3));
    seg.record(1, 2, 3).expect("record")
}

/// Loads `bytes` into the advice through a fresh segment.
fn load(a: &Rc<Advice>, bytes: Vec<u8>) -> bool {
    let seg = RamSegment::new();
    seg.set_record(1, 2, 3, bytes);
    seg.read(a.as_ref(), 1, 2, 3)
}

/// A version 4 record with no effects and no subject.
fn record_v4(fields: [i32; 8], effects: &[u32]) -> Vec<u8> {
    let mut b = 4u16.to_le_bytes().to_vec();
    for f in fields {
        b.extend_from_slice(&f.to_le_bytes());
    }
    b.extend_from_slice(&i32::try_from(effects.len()).unwrap().to_le_bytes());
    for e in effects {
        b.extend_from_slice(&e.to_le_bytes());
    }
    b.extend_from_slice(&0u32.to_le_bytes());
    b
}

/// Behaviour: a new advice starts with flags 16, advisor 0, priority 50, frequency 30, timeout 30, mood 3, GUID 0, index 0. Why: advice tables that leave a field out keep the constructor's value, and flag 16 asks for the first text refresh.
#[test]
fn new_advice_has_the_constructor_defaults() {
    let a = Advice::new();
    assert_eq!(a.flags(), 16);
    assert_eq!(a.advisor_id(), 0);
    assert_eq!(a.priority(), 50);
    assert_eq!(a.frequency_in_days(), 30);
    assert_eq!(a.time_out_in_days(), 30);
    assert_eq!(a.mood(), 3);
    assert_eq!(a.guid(), 0);
    assert_eq!(a.index(), 0);
    assert_eq!(a.event_id(), 0);
    assert_eq!(a.command_id(), 0);
}

/// Behaviour: a new advice has no trigger function, no effects, no subject and no text entries. Why: the constructor leaves the Lua reference at -2 ("none") and the lists empty until Init reads the table.
#[test]
fn new_advice_has_no_trigger_effects_or_subject() {
    let a = Advice::new();
    assert_eq!(a.trigger_ref(), -2);
    assert!(a.effects.borrow().is_empty());
    assert!(a.event_subject.borrow().is_none());
    assert!(a.texts.borrow().is_empty());
    assert!(!a.read_ok());
}

/// Behaviour: each new advice gets a session id one above the previous advice's. Why: the session id is how the advice window tells two advices apart, so it counts up for every advice made.
#[test]
fn session_ids_count_up() {
    let a = Advice::new();
    let b = Advice::new();
    let c = Advice::new();
    assert_eq!(b.session_id(), a.session_id().wrapping_add(1));
    assert_eq!(c.session_id(), b.session_id().wrapping_add(1));
}

/// Behaviour: the title and message text keys of a fresh advice are 0. Why: the placeholder texts are not text-database keys, so the key lookup gives instance 0.
#[test]
fn placeholder_texts_have_key_zero() {
    let a = Advice::new();
    assert_eq!(a.get_text_title_guid(), 0);
    assert_eq!(a.get_text_message_guid(), 0);
}

/// Behaviour: the class id is the advice class and the interface id is the next number. Why: advices are created by class id and requested under the interface id 0x8a09f5f5, which the original answers.
#[test]
fn class_and_interface_ids() {
    let a = Advice::new();
    assert_eq!(CLSID_ADVICE, 0x8a09_f5f4);
    assert_eq!(IID_ADVICE, 0x8a09_f5f5);
    assert_eq!(Serializable::get_gzclsid(a.as_ref()), 0x8a09_f5f4);
}

/// Behaviour: a flag check is true only when every bit of the mask is set. Why: the original compares `flags & mask` with the whole mask.
#[test]
fn check_flags_needs_every_bit() {
    let a = Advice::new();
    a.put_flags(0b1100);
    assert!(a.check_flags(4));
    assert!(a.check_flags(8));
    assert!(a.check_flags(12));
    assert!(!a.check_flags(4 | 1));
    assert!(!a.check_flags(2));
}

/// Behaviour: an empty mask is always set. Why: `(flags & 0) == 0` holds for every flag value in the original.
#[test]
fn check_flags_of_an_empty_mask_is_true() {
    let a = Advice::new();
    assert!(a.check_flags(0));
    a.put_flags(0);
    assert!(a.check_flags(0));
}

/// Behaviour: setting flags adds the bits and keeps the others; clearing removes only the given bits. Why: the original ORs the mask in or ANDs its complement out.
#[test]
fn set_flags_sets_and_clears_bits() {
    let a = Advice::new();
    assert!(a.set_flags(FLAG_ONCE | FLAG_NO_LINK, true));
    assert_eq!(a.flags(), 16 | 4 | 8);
    assert!(a.set_flags(FLAG_ONCE, false));
    assert_eq!(a.flags(), 16 | 8);
    assert!(a.set_flags(FLAG_TEXT_DIRTY, false));
    assert_eq!(a.flags(), 8);
}

/// Behaviour: clearing a bit that is not set changes nothing. Why: `ANDing` out an absent bit leaves the flags as they were.
#[test]
fn clearing_an_unset_flag_is_a_no_op() {
    let a = Advice::new();
    a.set_flags(FLAG_NEWS_ONLY, false);
    assert_eq!(a.flags(), 16);
}

/// Behaviour: clearing the "current" bit marks the text for refresh. Why: when an advice stops being current the original sets flag 16 so the next display rebuilds its text.
#[test]
fn clearing_current_marks_the_text_dirty() {
    let a = Advice::new();
    a.put_flags(FLAG_CURRENT);
    a.set_flags(FLAG_CURRENT, false);
    assert_eq!(a.flags(), FLAG_TEXT_DIRTY);
}

/// Behaviour: clearing "current" when it was not set still marks the text dirty. Why: the original sets flag 16 whenever the mask has bit 2, without looking at the old value.
#[test]
fn clearing_current_when_unset_still_marks_dirty() {
    let a = Advice::new();
    a.put_flags(0);
    a.set_flags(FLAG_CURRENT, false);
    assert!(a.check_flags(FLAG_TEXT_DIRTY));
}

/// Behaviour: a mask with bit 0x200 marks the text dirty, for both set and clear. Why: the original tests bit 9 of the mask after the update and sets flag 16 either way (the text-keys flag changes the text).
#[test]
fn text_keys_flag_marks_the_text_dirty_both_ways() {
    let a = Advice::new();
    a.set_flags(FLAG_TEXT_DIRTY, false);
    a.set_flags(FLAG_TEXT_KEYS, true);
    assert!(a.check_flags(FLAG_TEXT_KEYS | FLAG_TEXT_DIRTY));
    a.set_flags(FLAG_TEXT_DIRTY, false);
    a.set_flags(FLAG_TEXT_KEYS, false);
    assert!(a.check_flags(FLAG_TEXT_DIRTY));
    assert!(!a.check_flags(FLAG_TEXT_KEYS));
}

/// Behaviour: a mask with a different bit leaves a cleared dirty flag alone. Why: only bit 2 (when cleared) and bit 0x200 raise the dirty flag in the original.
#[test]
fn other_flags_do_not_mark_the_text_dirty() {
    let a = Advice::new();
    a.set_flags(FLAG_TEXT_DIRTY, false);
    a.set_flags(FLAG_ONCE | FLAG_PERSIST | FLAG_EVENT | FLAG_NO_TIMEOUT, true);
    assert!(!a.check_flags(FLAG_TEXT_DIRTY));
    a.set_flags(FLAG_ONCE, false);
    assert!(!a.check_flags(FLAG_TEXT_DIRTY));
}

/// Behaviour: making an advice current keeps the dirty flag when it has no text entries to refresh. Why: the refresh of an advice with an empty text list returns at once and does not clear flag 16.
#[test]
fn becoming_current_with_no_texts_keeps_the_dirty_flag() {
    let a = Advice::new();
    a.set_flags(FLAG_CURRENT, true);
    assert!(a.is_current());
    assert!(a.check_flags(FLAG_TEXT_DIRTY));
}

/// Behaviour: an advice with effect triggers can become current and stop being current when no 3D view exists. Why: the effect notification returns when the view is missing, so the flags still change and nothing else happens.
#[test]
fn effects_without_a_view_do_not_block_the_flags() {
    let _w = World::builder().build();
    let a = Advice::new();
    a.effects.borrow_mut().extend([1, 2]);
    a.set_flags(FLAG_CURRENT, true);
    assert!(a.is_current());
    a.set_flags(FLAG_CURRENT, false);
    assert!(!a.is_current());
}

/// Behaviour: the always-trigger flag makes the trigger true without running any script. Why: the original returns true before calling the trigger function when flag 0x400 is set.
#[test]
fn always_trigger_skips_the_script() {
    let a = Advice::new();
    a.set_flags(FLAG_ALWAYS_TRIGGER, true);
    assert!(a.get_trigger());
}

/// Behaviour: initialising with index 0 fails and keeps the advice unchanged. Why: index 0 is no entry of the Lua table, so the original returns false before reading anything.
#[test]
fn init_with_index_zero_fails() {
    let a = Advice::new();
    assert!(!a.init(0));
    assert_eq!(a.index(), 0);
    assert_eq!(a.priority(), 50);
    assert_eq!(a.flags(), 16);
}

/// Behaviour: an advice with no index cannot be cloned. Why: a clone is made by running Init with the same index, and the original returns none when the index is 0.
#[test]
fn clone_without_an_index_gives_nothing() {
    let a = Advice::new();
    assert!(a.clone_advice().is_none());
}

/// Behaviour: replacing the event subject with none keeps it empty and marks the text dirty. Why: the original sets flag 16 first and then compares the old and new subject pointers.
#[test]
fn clearing_a_missing_subject_marks_dirty() {
    let a = Advice::new();
    a.set_flags(FLAG_TEXT_DIRTY, false);
    assert!(a.set_event_subject(None));
    assert!(a.event_subject.borrow().is_none());
    assert!(a.check_flags(FLAG_TEXT_DIRTY));
}

/// Behaviour: a percent sign followed by two hex digits becomes that byte. Why: the link text and advice text store special characters in URL form, and the original decodes them before looking up the text.
#[test]
fn url_decode_replaces_escapes() {
    assert_eq!(g_convert_url_from_encoded_form(b"a%41b"), b"aAb");
    assert_eq!(g_convert_url_from_encoded_form(b"%2f%2F"), b"//");
    assert_eq!(g_convert_url_from_encoded_form(b"%e9"), vec![0xe9]);
}

/// Behaviour: text without a percent sign is copied unchanged, and the empty text stays empty. Why: only a percent sign starts an escape.
#[test]
fn url_decode_keeps_plain_text() {
    assert_eq!(g_convert_url_from_encoded_form(b"plain text"), b"plain text");
    assert!(g_convert_url_from_encoded_form(b"").is_empty());
}

/// Behaviour: an escape at the very end of the text is decoded. Why: the original decodes when two more characters follow the percent sign, and the last two characters count.
#[test]
fn url_decode_handles_an_escape_at_the_end() {
    assert_eq!(g_convert_url_from_encoded_form(b"%41"), b"A");
    assert_eq!(g_convert_url_from_encoded_form(b"x%41"), b"xA");
}

/// Behaviour: a percent sign without two characters after it is kept as it is. Why: the original needs the position plus 2 to be inside the text before it decodes anything.
#[test]
fn url_decode_keeps_a_short_tail() {
    assert_eq!(g_convert_url_from_encoded_form(b"100%"), b"100%");
    assert_eq!(g_convert_url_from_encoded_form(b"%4"), b"%4");
}

/// Behaviour: a percent sign followed by something that is not two hex digits is kept, and the following characters are read normally. Why: the original only decodes when both characters are hex digits.
#[test]
fn url_decode_keeps_invalid_escapes() {
    assert_eq!(g_convert_url_from_encoded_form(b"%zz"), b"%zz");
    assert_eq!(g_convert_url_from_encoded_form(b"%4g"), b"%4g");
    assert_eq!(g_convert_url_from_encoded_form(b"%g4"), b"%g4");
    assert_eq!(g_convert_url_from_encoded_form(b"%%41"), b"%A");
}

/// Behaviour: the decoded bytes are not decoded again. Why: the original walks the text once, so "%2541" gives "%41", not "A".
#[test]
fn url_decode_runs_once() {
    assert_eq!(g_convert_url_from_encoded_form(b"%2541"), b"%41");
}

/// Behaviour: the text version decodes ASCII escapes the same way. Why: the port keeps its strings as UTF-8 and the decoded text is the same for ASCII.
#[test]
fn url_decode_of_a_string() {
    assert_eq!(g_convert_url_from_encoded_form_str("Hello%20World%21"), "Hello World!");
}

/// Behaviour: saving writes version 4, then the nine 32-bit fields, then a null subject. Why: Write stores the version as 16 bits, the index, GUID, flags, advisor, priority, frequency, timeout and mood, the count of effects, the effects, and the subject.
#[test]
fn write_layout_without_effects() {
    let _w = World::builder().build();
    let a = Advice::new();
    a.put_index(11);
    a.put_guid(0x1234);
    a.put_advisor_id(7);
    a.put_priority(60);
    a.put_frequency_in_days(5);
    a.put_time_out_in_days(9);
    a.put_mood(2);
    let b = saved(&a);
    assert_eq!(le_u16(&b, 0), 4);
    let fields: Vec<i32> = (0..9).map(|i| le_i32(&b, 2 + 4 * i)).collect();
    assert_eq!(fields, vec![11, 0x1234, 16, 7, 60, 5, 9, 2, 0]);
    assert_eq!(b.len(), 2 + 36 + 4);
    assert_eq!(le_u32(&b, 38), 0);
}

/// Behaviour: the effects are written after the count, in list order. Why: Write walks the effect list from the front and writes each as an unsigned 32-bit value.
#[test]
fn write_puts_the_effects_in_order() {
    let _w = World::builder().build();
    let a = Advice::new();
    a.effects.borrow_mut().extend([0xdead_beef, 5, 0]);
    let b = saved(&a);
    assert_eq!(le_i32(&b, 34), 3);
    assert_eq!(le_u32(&b, 38), 0xdead_beef);
    assert_eq!(le_u32(&b, 42), 5);
    assert_eq!(le_u32(&b, 46), 0);
    assert_eq!(b.len(), 2 + 36 + 12 + 4);
}

/// Behaviour: the session id is not saved. Why: Write has no session field, so two advices with different session ids save the same bytes.
#[test]
fn write_ignores_the_session_id() {
    let _w = World::builder().build();
    let a = Advice::new();
    let b = Advice::new();
    assert_ne!(a.session_id(), b.session_id());
    assert_eq!(saved(&a), saved(&b));
}

/// Behaviour: loading restores every saved field and marks the text dirty. Why: Read stores the fields in Write's order and then sets flag 16, so the text is rebuilt from the Lua table.
#[test]
fn read_restores_the_fields() {
    let _w = World::builder().build();
    let a = Advice::new();
    let rec = record_v4([11, 0x1234, FLAG_ONCE | FLAG_PERSIST, 7, 60, 5, 9, 2], &[]);
    assert!(load(&a, rec));
    assert_eq!(a.index(), 11);
    assert_eq!(a.guid(), 0x1234);
    assert_eq!(a.flags(), FLAG_ONCE | FLAG_PERSIST | FLAG_TEXT_DIRTY);
    assert_eq!(a.advisor_id(), 7);
    assert_eq!(a.priority(), 60);
    assert_eq!(a.frequency_in_days(), 5);
    assert_eq!(a.time_out_in_days(), 9);
    assert_eq!(a.mood(), 2);
    assert!(a.event_subject.borrow().is_none());
}

/// Behaviour: a good load sets the "loaded" mark that the next Init uses to skip the first refresh. Why: Read keeps the stream result in a field, and Init clears it after using it.
#[test]
fn read_sets_the_loaded_mark() {
    let _w = World::builder().build();
    let a = Advice::new();
    assert!(load(&a, record_v4([1, 2, 0, 0, 50, 30, 30, 3], &[])));
    assert!(a.read_ok());
}

/// Behaviour: loading does not touch the session id. Why: Read has no session field; the advice keeps the id it got when it was made.
#[test]
fn read_keeps_the_session_id() {
    let _w = World::builder().build();
    let a = Advice::new();
    let s = a.session_id();
    assert!(load(&a, record_v4([1, 2, 0, 0, 50, 30, 30, 3], &[])));
    assert_eq!(a.session_id(), s);
}

/// Behaviour: the effects of a version 4 record are read after the count. Why: from version 4 on, Read takes a count and then that many unsigned values.
#[test]
fn read_v4_loads_the_effects() {
    let _w = World::builder().build();
    let a = Advice::new();
    assert!(load(&a, record_v4([1, 2, 0, 0, 50, 30, 30, 3], &[9, 8, 7])));
    assert_eq!(*a.effects.borrow(), vec![9, 8, 7]);
}

/// Behaviour: loaded effects are added after the ones the advice already has. Why: Read appends each value to the end of the existing list and never clears it.
#[test]
fn read_appends_to_existing_effects() {
    let _w = World::builder().build();
    let a = Advice::new();
    a.effects.borrow_mut().push(1);
    assert!(load(&a, record_v4([1, 2, 0, 0, 50, 30, 30, 3], &[2, 3])));
    assert_eq!(*a.effects.borrow(), vec![1, 2, 3]);
}

/// Behaviour: a record older than version 4 has no effects part. Why: Read only reads the effect count when the version is 4 or more; an older record goes straight to the subject.
#[test]
fn read_old_version_has_no_effects() {
    let _w = World::builder().build();
    let a = Advice::new();
    let mut b = 3u16.to_le_bytes().to_vec();
    for f in [4i32, 5, 0, 1, 70, 20, 10, 1] {
        b.extend_from_slice(&f.to_le_bytes());
    }
    b.extend_from_slice(&0u32.to_le_bytes());
    assert!(load(&a, b));
    assert_eq!(a.index(), 4);
    assert_eq!(a.priority(), 70);
    assert_eq!(a.mood(), 1);
    assert!(a.effects.borrow().is_empty());
}

/// Behaviour: a count of 0 adds no effects. Why: the original counts down from the saved value and stops at zero.
#[test]
fn read_with_a_zero_effect_count() {
    let _w = World::builder().build();
    let a = Advice::new();
    a.effects.borrow_mut().push(4);
    assert!(load(&a, record_v4([1, 2, 0, 0, 50, 30, 30, 3], &[])));
    assert_eq!(*a.effects.borrow(), vec![4]);
}

/// Behaviour: an advice saved and loaded into another advice has the same fields and effects, and saving it again gives the same bytes. Why: a saved city keeps its advices exactly as they were.
#[test]
fn save_load_round_trip() {
    let _w = World::builder().build();
    let a = Advice::new();
    a.put_index(21);
    a.put_guid(-5);
    a.put_advisor_id(3);
    a.put_priority(99);
    a.put_frequency_in_days(1);
    a.put_time_out_in_days(2);
    a.put_mood(1);
    a.set_flags(FLAG_PERSIST | FLAG_ONCE, true);
    a.effects.borrow_mut().extend([10, 20]);
    let first = saved(&a);
    let b = Advice::new();
    assert!(load(&b, first.clone()));
    assert_eq!(b.index(), 21);
    assert_eq!(b.guid(), -5);
    assert_eq!(b.advisor_id(), 3);
    assert_eq!(b.priority(), 99);
    assert_eq!(*b.effects.borrow(), vec![10, 20]);
    assert_eq!(saved(&b), first);
}
