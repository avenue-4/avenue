//! Behaviour of the string detokenizer: `#token#` expansion, `##` escapes, token trimming, the lookup order (value map,
//! method map, unknown-token fallbacks), HTML clean mode, case-insensitive keys and the default game tokens.

use std::cell::Cell;
use std::ffi::c_void;

use av_iface::{EngineString, StringDetokenizer_Method, StringDetokenizerInterface};
use av_lib::string_detokenizer::{
    CaseInsensitiveKey, StringDetokenizer, StringDetokenizerDefault, case_insensitive_string_compare,
};

fn rz(s: &str) -> EngineString {
    EngineString::from_str(s)
}

/// Detokenizes `input` and returns the output text and the "every token converted" flag.
fn run(d: &dyn StringDetokenizerInterface, input: &str) -> (String, bool) {
    let mut out = rz("stale output");
    let ok = d.detokenize(&rz(input), &mut out);
    (out.as_str().to_string(), ok)
}

fn with_values(pairs: &[(&str, &str)]) -> StringDetokenizer {
    let d = StringDetokenizer::new();
    for (k, v) in pairs {
        d.set_token_replacement_value(&rz(k), &rz(v));
    }
    d
}

// --- Plain text and single tokens ---------------------------------------------------------------

/// Text without any `#` is copied unchanged and counts as fully converted.
#[test]
fn text_without_hash_is_copied_verbatim() {
    let d = StringDetokenizer::new();
    assert_eq!(run(&d, "Hello, Mayor!"), ("Hello, Mayor!".to_string(), true));
}

/// The empty string has no token: the output is empty and the result is true.
#[test]
fn empty_input_gives_empty_output() {
    let d = StringDetokenizer::new();
    assert_eq!(run(&d, ""), (String::new(), true));
}

/// A known token is replaced by its value; the surrounding text is kept on both sides.
#[test]
fn known_token_is_replaced_in_place() {
    let d = with_values(&[("City", "Springfield")]);
    assert_eq!(run(&d, "Welcome to #City#!"), ("Welcome to Springfield!".to_string(), true));
}

/// Tokens at the very start and the very end of the text are expanded too.
#[test]
fn tokens_at_both_ends_are_expanded() {
    let d = with_values(&[("A", "first"), ("B", "last")]);
    assert_eq!(run(&d, "#A# middle #B#"), ("first middle last".to_string(), true));
}

/// Several tokens are expanded left to right, each with its own value, including a repeated token.
#[test]
fn several_tokens_expand_in_order() {
    let d = with_values(&[("x", "1"), ("y", "2"), ("z", "3")]);
    assert_eq!(run(&d, "#x#-#y#-#z#-#x#"), ("1-2-3-1".to_string(), true));
}

/// A token whose value is empty disappears from the text.
#[test]
fn token_with_empty_value_vanishes() {
    let d = with_values(&[("gone", "")]);
    assert_eq!(run(&d, "a#gone#b"), ("ab".to_string(), true));
}

/// The token lookup ignores ASCII case: the key `CITY` serves `#city#` and `#CiTy#`.
#[test]
fn token_lookup_is_ascii_case_insensitive() {
    let d = with_values(&[("CITY", "Rome")]);
    assert_eq!(run(&d, "#city#/#CiTy#"), ("Rome/Rome".to_string(), true));
}

/// Spaces and tabs around the token name are trimmed before the lookup.
#[test]
fn token_name_is_trimmed_of_spaces_and_tabs() {
    let d = with_values(&[("City", "Oslo")]);
    assert_eq!(run(&d, "[#  City\t #]"), ("[Oslo]".to_string(), true));
}

/// Only spaces and tabs are trimmed: a newline stays part of the name, so the lookup misses and the raw token text is
/// emitted.
#[test]
fn token_trim_keeps_newlines() {
    let d = with_values(&[("City", "Oslo")]);
    assert_eq!(run(&d, "#City\n#"), ("City\n".to_string(), false));
}

/// A blank token trims to the empty name; without a value for it the token vanishes and the result is false.
#[test]
fn blank_token_is_unknown() {
    let d = StringDetokenizer::new();
    assert_eq!(run(&d, "x#   #y"), ("xy".to_string(), false));
}

/// A missing token is emitted as its bare name (hashes stripped) and makes the whole result false.
#[test]
fn missing_token_emits_its_name_and_fails() {
    let d = with_values(&[("Known", "k")]);
    assert_eq!(run(&d, "#Known# and #Unknown#"), ("k and Unknown".to_string(), false));
}

/// An unpaired `#` and the text after it are kept as they are; nothing failed to convert.
#[test]
fn unpaired_hash_is_kept_literally() {
    let d = StringDetokenizer::new();
    assert_eq!(run(&d, "Price #5"), ("Price #5".to_string(), true));
    assert_eq!(run(&d, "#"), ("#".to_string(), true));
}

/// A trailing unpaired `#` after a complete token is kept after the expansion.
#[test]
fn trailing_unpaired_hash_after_token() {
    let d = with_values(&[("T", "v")]);
    assert_eq!(run(&d, "#T# then #rest"), ("v then #rest".to_string(), true));
}

/// A value that itself contains `#` or `##` is inserted as is: values are not re-scanned or un-escaped.
#[test]
fn values_are_not_rescanned() {
    let d = with_values(&[("T", "a##b#c")]);
    assert_eq!(run(&d, "<#T#>"), ("<a##b#c>".to_string(), true));
}

// --- `##` escapes ------------------------------------------------------------------------------

/// `##` alone is a literal `#`.
#[test]
fn double_hash_alone_is_a_literal_hash() {
    let d = StringDetokenizer::new();
    assert_eq!(run(&d, "##"), ("#".to_string(), true));
}

/// `##` in plain text becomes a single literal `#`.
#[test]
fn double_hash_in_text_is_a_literal_hash() {
    let d = StringDetokenizer::new();
    assert_eq!(run(&d, "100## sure"), ("100# sure".to_string(), true));
}

/// An escape after the first token start is handled: `##` between and after tokens is a literal `#`.
#[test]
fn escapes_between_and_after_tokens() {
    let d = with_values(&[("A", "1"), ("B", "2"), ("T", "v")]);
    assert_eq!(run(&d, "#A# 50## #B#"), ("1 50# 2".to_string(), true));
    assert_eq!(run(&d, "#T# costs 5##"), ("v costs 5#".to_string(), true));
}

/// Two tokens written back to back (`#A##B#`) are not two tokens: the inner `##` is an escape, so the single token
/// `A#B` is looked up, misses, and is emitted as its name with the escape restored.
#[test]
fn back_to_back_tokens_collapse_into_one_escaped_name() {
    let d = with_values(&[("A", "1"), ("B", "2")]);
    assert_eq!(run(&d, "#A##B#"), ("A#B".to_string(), false));
}

/// The first token start is found before the escapes are collapsed, so an escape before any real token is taken as
/// the token start: in `a##b#x#` the text `b` is read as a token and the escaped `#` is lost.
#[test]
fn escape_before_first_token_is_read_as_token_start() {
    let d = StringDetokenizer::new();
    assert_eq!(run(&d, "a##b#x#"), ("abx#".to_string(), false));
    let d = with_values(&[("b", "B")]);
    assert_eq!(run(&d, "a##b#x#"), ("aBx#".to_string(), true));
}

/// `###` is an escape followed by a lone `#`; the escape is taken as an empty token start, so the output is empty and
/// the empty token counts as unconverted.
#[test]
fn triple_hash_is_an_empty_unknown_token() {
    let d = StringDetokenizer::new();
    assert_eq!(run(&d, "###"), (String::new(), false));
}

// --- Unicode ----------------------------------------------------------------------------------

/// Multi-byte UTF-8 text around and inside values passes through untouched.
#[test]
fn unicode_text_and_values_pass_through() {
    let d = with_values(&[("Cidade", "São Paulo"), ("emoji", "🏙️")]);
    assert_eq!(run(&d, "Olá #Cidade#, ação #emoji#!"), ("Olá São Paulo, ação 🏙️!".to_string(), true));
}

/// Case folding is ASCII only: a non-ASCII key matches only its exact bytes.
#[test]
fn unicode_keys_fold_only_ascii_case() {
    let d = with_values(&[("été", "summer")]);
    assert_eq!(run(&d, "#été#"), ("summer".to_string(), true));
    assert_eq!(run(&d, "#ÉTÉ#"), ("ÉTÉ".to_string(), false));
    assert_eq!(run(&d, "#éTé#"), ("summer".to_string(), true));
}

// --- Value map --------------------------------------------------------------------------------

/// Setting a value for a key that differs only in case replaces the value but keeps the first spelling of the key.
#[test]
fn resetting_a_value_keeps_the_original_key_spelling() {
    let d = with_values(&[("Mayor", "Ann"), ("MAYOR", "Bob")]);
    let map = d.token_values.borrow();
    assert_eq!(map.len(), 1);
    let (k, v) = map.iter().next().unwrap();
    assert_eq!((k.0.as_str(), v.as_str()), ("Mayor", "Bob"));
}

/// Shutdown and init do not clear the maps: both only report success.
#[test]
fn init_and_shutdown_return_true_and_keep_tokens() {
    let d = with_values(&[("k", "v")]);
    assert!(d.init());
    assert!(d.shutdown());
    assert_eq!(run(&d, "#k#"), ("v".to_string(), true));
}

/// `detokenize` and `perform_detokenize` give the same result.
#[test]
fn detokenize_forwards_to_perform_detokenize() {
    let d = with_values(&[("a", "A")]);
    let (mut o1, mut o2) = (EngineString::new(), EngineString::new());
    let r1 = d.detokenize(&rz("x#a#y#b#"), &mut o1);
    let r2 = d.perform_detokenize(&rz("x#a#y#b#"), &mut o2);
    assert_eq!((o1.as_str(), r1), (o2.as_str(), r2));
    assert_eq!((o1.as_str(), r1), ("xAyb", false));
}

// --- Replacement methods ----------------------------------------------------------------------

/// Writes the token in upper case and counts the call in the `Cell<u32>` behind the client data.
fn upper_method(token: &EngineString, out: &mut EngineString, data: *mut c_void) -> bool {
    // SAFETY: every test passes a pointer to a live `Cell<u32>`.
    let calls = unsafe { &*(data as *const Cell<u32>) };
    calls.set(calls.get() + 1);
    *out = EngineString::from_str(&token.as_str().to_uppercase());
    true
}

/// Writes garbage and refuses the token, counting the call.
fn refusing_method(_token: &EngineString, out: &mut EngineString, data: *mut c_void) -> bool {
    // SAFETY: every test passes a pointer to a live `Cell<u32>`.
    let calls = unsafe { &*(data as *const Cell<u32>) };
    calls.set(calls.get() + 1);
    *out = EngineString::from_str("garbage");
    false
}

/// Answers any token with `<token>`, counting the call.
fn bracket_method(token: &EngineString, out: &mut EngineString, data: *mut c_void) -> bool {
    // SAFETY: every test passes a pointer to a live `Cell<u32>`.
    let calls = unsafe { &*(data as *const Cell<u32>) };
    calls.set(calls.get() + 1);
    *out = EngineString::from_str(&format!("<{}>", token.as_str()));
    true
}

/// Writes the address of its client data, so a test can tell which registration answered.
fn data_tag_method(_token: &EngineString, out: &mut EngineString, data: *mut c_void) -> bool {
    *out = EngineString::from_str(&format!("{}", data as usize));
    true
}

/// The address the unknown-token set orders a method by.
fn addr(m: StringDetokenizer_Method) -> usize {
    m as usize
}

fn ptr(c: &Cell<u32>) -> *mut c_void {
    std::ptr::from_ref(c) as *mut c_void
}

/// A registered method converts its token (receiving the trimmed name) and the client data reaches it.
#[test]
fn method_converts_its_token_with_client_data() {
    let calls = Cell::new(0);
    let d = StringDetokenizer::new();
    d.set_token_replacement_method(&rz("shout"), upper_method, ptr(&calls));
    assert_eq!(run(&d, "say #  Shout # now"), ("say SHOUT now".to_string(), true));
    assert_eq!(calls.get(), 1);
}

/// The value map is consulted first: a token with both a value and a method uses the value and never calls the
/// method.
#[test]
fn value_map_wins_over_method_map() {
    let calls = Cell::new(0);
    let d = StringDetokenizer::new();
    d.set_token_replacement_method(&rz("t"), upper_method, ptr(&calls));
    d.set_token_replacement_value(&rz("T"), &rz("value"));
    assert_eq!(run(&d, "#t#"), ("value".to_string(), true));
    assert_eq!(calls.get(), 0);
}

/// Setting a method again for the same key (any case) replaces the previous method and client data.
#[test]
fn setting_a_method_twice_replaces_it() {
    let (a, b) = (Cell::new(0), Cell::new(0));
    let d = StringDetokenizer::new();
    d.set_token_replacement_method(&rz("k"), refusing_method, ptr(&a));
    d.set_token_replacement_method(&rz("K"), upper_method, ptr(&b));
    assert_eq!(d.token_methods.borrow().len(), 1);
    assert_eq!(run(&d, "#k#"), ("K".to_string(), true));
    assert_eq!((a.get(), b.get()), (0, 1));
}

/// A method that refuses its token and no fallback: whatever the method wrote is replaced by the token text and the
/// result is false.
#[test]
fn refused_token_without_fallback_emits_token_text() {
    let calls = Cell::new(0);
    let d = StringDetokenizer::new();
    d.set_token_replacement_method(&rz("no"), refusing_method, ptr(&calls));
    assert_eq!(run(&d, "[#no#]"), ("[no]".to_string(), false));
    assert_eq!(calls.get(), 1);
}

/// A refused token falls through to the unknown-token methods; the first one that accepts provides the text.
#[test]
fn refused_token_falls_back_to_unknown_methods() {
    let (refuse, fallback) = (Cell::new(0), Cell::new(0));
    let d = StringDetokenizer::new();
    d.set_token_replacement_method(&rz("no"), refusing_method, ptr(&refuse));
    d.add_unknown_token_replacement_method(bracket_method, ptr(&fallback), true);
    assert_eq!(run(&d, "#no#+#other#"), ("<no>+<other>".to_string(), true));
    assert_eq!((refuse.get(), fallback.get()), (1, 2));
}

/// Unknown-token methods are tried in set order until one accepts; after an acceptance the rest are not called.
#[test]
fn unknown_methods_stop_at_the_first_acceptance() {
    let (r, u, b) = (Cell::new(0), Cell::new(0), Cell::new(0));
    let d = StringDetokenizer::new();
    d.add_unknown_token_replacement_method(refusing_method, ptr(&r), true);
    d.add_unknown_token_replacement_method(upper_method, ptr(&u), true);
    d.add_unknown_token_replacement_method(bracket_method, ptr(&b), true);
    assert_eq!(d.unknown_token_methods.borrow().len(), 3);
    let (out, ok) = run(&d, "#abc#");
    assert!(ok);
    // The set is ordered by method address: whichever accepting method sorts first answers, and exactly one accepting
    // method ran.
    let order: Vec<usize> = d.unknown_token_methods.borrow().keys().copied().collect();
    let first_accepting =
        order.iter().copied().find(|&k| k == addr(upper_method) || k == addr(bracket_method)).unwrap();
    if first_accepting == addr(upper_method) {
        assert_eq!(out, "ABC");
        assert_eq!((u.get(), b.get()), (1, 0));
    } else {
        assert_eq!(out, "<abc>");
        assert_eq!((u.get(), b.get()), (0, 1));
    }
    // The refusing method ran only if it sorts before the accepting one.
    let refusing_first = order.iter().position(|&k| k == addr(refusing_method)).unwrap()
        < order.iter().position(|&k| k == first_accepting).unwrap();
    assert_eq!(r.get(), u32::from(refusing_first));
}

/// Adding an unknown-token method that is already present keeps the first client data.
#[test]
fn re_adding_an_unknown_method_keeps_the_first_client_data() {
    let (first, second) = (Cell::new(0), Cell::new(0));
    let d = StringDetokenizer::new();
    d.add_unknown_token_replacement_method(data_tag_method, ptr(&first), true);
    d.add_unknown_token_replacement_method(data_tag_method, ptr(&second), true);
    assert_eq!(d.unknown_token_methods.borrow().len(), 1);
    assert_eq!(run(&d, "#x#").0, format!("{}", ptr(&first) as usize));
}

/// Removing an unknown-token method (`add == false`) erases it by method pointer, whatever the client data.
#[test]
fn removing_an_unknown_method_erases_it() {
    let calls = Cell::new(0);
    let d = StringDetokenizer::new();
    d.add_unknown_token_replacement_method(bracket_method, ptr(&calls), true);
    d.add_unknown_token_replacement_method(bracket_method, std::ptr::null_mut(), false);
    assert!(d.unknown_token_methods.borrow().is_empty());
    assert_eq!(run(&d, "#x#"), ("x".to_string(), false));
    assert_eq!(calls.get(), 0);
    // Removing a method that was never added is harmless.
    d.add_unknown_token_replacement_method(upper_method, std::ptr::null_mut(), false);
    assert!(d.unknown_token_methods.borrow().is_empty());
}

// --- HTML clean mode --------------------------------------------------------------------------

/// The flag starts off and reads back what was set.
#[test]
fn html_clean_mode_round_trips() {
    let d = StringDetokenizer::new();
    assert!(!d.get_html_clean_mode());
    d.set_html_clean_mode(true);
    assert!(d.get_html_clean_mode());
    d.set_html_clean_mode(false);
    assert!(!d.get_html_clean_mode());
}

/// In clean mode `&`, `<`, `>` and `"` in token output are escaped as entities; literal text outside tokens is not.
#[test]
fn html_clean_mode_escapes_token_output_only() {
    let d = with_values(&[("T", "<b>\"Fish & Chips\"</b>")]);
    d.set_html_clean_mode(true);
    assert_eq!(run(&d, "<p>#T#</p>"), ("<p>&lt;b&gt;&quot;Fish &amp; Chips&quot;&lt;/b&gt;</p>".to_string(), true));
    d.set_html_clean_mode(false);
    assert_eq!(run(&d, "#T#"), ("<b>\"Fish & Chips\"</b>".to_string(), true));
}

/// Clean mode also escapes the raw token text emitted for an unknown token.
#[test]
fn html_clean_mode_escapes_unknown_token_text() {
    let d = StringDetokenizer::new();
    d.set_html_clean_mode(true);
    assert_eq!(run(&d, "#<x>#"), ("&lt;x&gt;".to_string(), false));
}

/// `make_html_clean` escapes each special character, leaves the rest (including non-ASCII) and stops at the first
/// NUL.
#[test]
fn make_html_clean_escapes_and_stops_at_nul() {
    let mut s = rz("a&b<c>d\"e'f ç");
    StringDetokenizer::make_html_clean(&mut s);
    assert_eq!(s.as_str(), "a&amp;b&lt;c&gt;d&quot;e'f ç");
    let mut s = rz("keep\0<dropped>");
    StringDetokenizer::make_html_clean(&mut s);
    assert_eq!(s.as_str(), "keep");
    let mut s = rz("");
    StringDetokenizer::make_html_clean(&mut s);
    assert_eq!(s.as_str(), "");
}

// --- Key ordering -----------------------------------------------------------------------------

/// The comparator ignores ASCII case, sorts a prefix before the longer string, and is a strict ordering (never both
/// ways).
#[test]
fn case_insensitive_compare_orders_keys() {
    let lt = |a: &str, b: &str| case_insensitive_string_compare(&rz(a), &rz(b));
    assert!(lt("abc", "ABD"));
    assert!(!lt("ABD", "abc"));
    assert!(lt("ab", "ABC"));
    assert!(!lt("ABC", "ab"));
    assert!(!lt("Same", "sAME"));
    assert!(!lt("sAME", "Same"));
    assert!(lt("", "a"));
    assert!(!lt("", ""));
    // Letters are folded to lower case before comparing: `Z` (0x5a) would sort before `_` (0x5f) byte-wise, but folded
    // to `z` (0x7a) it sorts after it.
    assert!(lt("_", "a"));
    assert!(!lt("Z", "_"));
    assert!(lt("_", "Z"));
}

/// The key wrapper's `Ord` agrees with the comparator and treats keys that differ only in case as equal.
#[test]
fn case_insensitive_key_equality_and_order() {
    use std::cmp::Ordering;
    let k = |s: &str| CaseInsensitiveKey(rz(s));
    assert_eq!(k("Region").cmp(&k("REGION")), Ordering::Equal);
    assert!(k("Region") == k("region"));
    assert_eq!(k("City").cmp(&k("mayor")), Ordering::Less);
    assert_eq!(k("year").cmp(&k("Population")), Ordering::Greater);
    assert_eq!(k("pop").partial_cmp(&k("Population")), Some(Ordering::Less));
}

/// The comparison follows C string rules: bytes after an embedded NUL are not compared, so such keys are equal.
#[test]
fn keys_differing_only_after_a_nul_compare_equal() {
    let d = with_values(&[("a\0x", "first"), ("a\0y", "second")]);
    assert_eq!(d.token_values.borrow().len(), 1);
    assert_eq!(d.token_values.borrow().values().next().unwrap().as_str(), "second");
}

// --- Default detokenizer ----------------------------------------------------------------------

/// Init registers the five game tokens, in the method map, with their canonical spelling.
#[test]
fn default_init_registers_the_game_tokens() {
    let d = StringDetokenizerDefault::new().into_rc();
    assert!(d.init());
    let keys: Vec<String> = d.base.token_methods.borrow().keys().map(|k| k.0.as_str().to_string()).collect();
    assert_eq!(keys, ["City", "Mayor", "Population", "Region", "Year"]);
    assert_eq!(d.city.borrow().as_str(), "City");
    assert_eq!(d.region.borrow().as_str(), "Region");
    assert!(d.base.token_values.borrow().is_empty());
}

/// Without a city, simulator or residential simulator, the default tokens refuse and the token text is emitted.
#[test]
fn default_tokens_without_services_echo_their_names() {
    let d = StringDetokenizerDefault::new().into_rc();
    d.init();
    assert_eq!(run(&*d, "#City#|#mayor#|#YEAR#|#Population#"), ("City|mayor|YEAR|Population".to_string(), false));
}

/// A value set on the default detokenizer goes to its base and wins over the built-in method.
#[test]
fn default_value_overrides_builtin_token() {
    let d = StringDetokenizerDefault::new().into_rc();
    d.init();
    d.set_token_replacement_value(&rz("city"), &rz("Paris"));
    assert_eq!(run(&*d, "#City#, #Unknown#"), ("Paris, Unknown".to_string(), false));
    d.set_html_clean_mode(true);
    assert!(d.base.get_html_clean_mode());
}

/// The default replacement function refuses tokens that are not one of the five.
#[test]
fn default_replacement_function_refuses_other_tokens() {
    let d = StringDetokenizerDefault::new().into_rc();
    d.init();
    let mut out = rz("untouched");
    assert!(!d.default_replacement_function(&rz("Weather"), &mut out));
    assert_eq!(out.as_str(), "untouched");
}

/// Both detokenizers answer the detokenizer interface when held in their `Rc`.
#[test]
fn detokenizers_answer_their_interface() {
    use av_iface::prelude::RoleLookup;
    let d = StringDetokenizer::new().into_rc();
    assert!(d.role::<dyn StringDetokenizerInterface>().is_some());
    let dd = StringDetokenizerDefault::new().into_rc();
    assert!(dd.role::<dyn StringDetokenizerInterface>().is_some());
}
