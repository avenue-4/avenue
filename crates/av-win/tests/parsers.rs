//! The text parsers of the window layer on small inputs: delimited text, key-accelerator lines,
//! the window key equivalent and the HTML colour/length attributes. The expected values were
//! recorded from the original running the same inputs (addresses on each test).

use std::cell::RefCell;

use av_win::controls::grid::script::parse_delimited_text_ret;
use av_win::html_doc::shared::{Length, set_color, set_length, string_left_equals, string_left_equals_n};
use av_win::key_accelerator::{WinKeyAcceleratorInterface, WinKeyAcceleratorRes};
use av_win::message::Message;
use av_win::win::{WinInterface, Window};

/// Splits `text` on `delim` into tokens, returning `(ok, tokens)`.
fn parse(text: &str, delim: u8, max: u32) -> (bool, Vec<String>) {
    let (toks, ok) = parse_delimited_text_ret(text.as_bytes(), delim, max);
    (ok, toks.iter().map(|t| String::from_utf8_lossy(t).into_owned()).collect())
}

/// Delimited-text parsing: blanks around tokens are trimmed, quotes group words and are dropped, a lone quote runs to the end, `max` stops the split with a false result, and with a comma delimiter empty fields count while spaces stay inside a token.
/// Why: the grid script and the cheat/console commands split their arguments with it.
#[test]
fn delimited_text_splits_like_the_original() {
    let s = |v: &[&str]| v.iter().map(ToString::to_string).collect::<Vec<_>>();
    assert_eq!(parse("", b' ', 512), (true, s(&[])));
    assert_eq!(parse("a", b' ', 0), (false, s(&[])), "max 0 takes nothing");
    assert_eq!(parse("a b c", b' ', 512), (true, s(&["a", "b", "c"])));
    assert_eq!(parse("a b c", b' ', 2), (false, s(&["a", "b"])));
    assert_eq!(parse("a b c", b',', 512), (true, s(&["a b c"])));
    assert_eq!(parse("  a  b  ", b',', 512), (true, s(&["a  b  "])), "leading blanks only");
    assert_eq!(parse("\"a b\" c", b' ', 512), (true, s(&["a b", "c"])));
    assert_eq!(parse("\"a\" \"\" \"", b' ', 512), (true, s(&["a", "", ""])));
    assert_eq!(parse("x \"y", b' ', 512), (true, s(&["x", "\"y"])), "an unclosed quote is kept");
    assert_eq!(parse("a,b , c,,d", b',', 512), (true, s(&["a", "b", "c", "", "d"])));
    assert_eq!(parse("a,b , c,,d", b' ', 512), (true, s(&["a,b", ",", "c,,d"])));
    assert_eq!(parse(" a , \"b c\" ,d ", b',', 512), (true, s(&["a", "b c", "d "])));
    assert_eq!(parse("SetRegion \"My Region\" 3 0x10", b' ', 512), (true, s(&["SetRegion", "My Region", "3", "0x10"])));
    assert_eq!(parse("a \"b\"c\" d", b' ', 512), (true, s(&["a", "\"b\"c\" d"])));
    assert_eq!(parse("trail ", b',', 512), (true, s(&["trail "])));
    assert_eq!(parse("a, ", b',', 512), (true, s(&["a"])));
    assert_eq!(parse(",", b',', 512), (true, s(&[""])));
    assert_eq!(parse("  ,a", b',', 512), (true, s(&["", "a"])));
    assert_eq!(parse("  ,a", b',', 1), (false, s(&[""])));
    assert_eq!(parse("a  \t b", b' ', 512), (true, s(&["a", "b"])));
}

/// What `RegisterResources` hands to the accelerator: `key msg p1 p2 p3` per line.
struct Recorder(RefCell<Vec<String>>);
impl WinKeyAcceleratorInterface for Recorder {
    fn init(&self) -> bool {
        unreachable!()
    }
    fn shutdown(&self) -> bool {
        unreachable!()
    }
    fn register_accelerator(&self, key: u32, m: &Message) -> bool {
        self.0.borrow_mut().push(format!("{key:x} {:x} {:x} {:x} {:x}", m.msg_type, m.p1, m.p2, m.p3));
        true
    }
    fn unregister_accelerator(&self, _: u32) -> bool {
        unreachable!()
    }
    fn is_accelerator_present(&self, _: u32, _: bool, _: bool) -> bool {
        unreachable!()
    }
    fn test_for_accelerator(&self, _: u32, _: u32, _: bool) -> Option<Message> {
        unreachable!()
    }
    fn get_keys_for_accelerator(&self, _: u32, _: &mut Vec<u32>, _: u32) -> u32 {
        unreachable!()
    }
    fn process_accelerator(&self, _: &Message) -> bool {
        unreachable!()
    }
}

/// Reads one accelerator resource text and then registers its resources. Returns `None` when reading fails.
fn accelerators(text: &str) -> Option<Vec<String>> {
    let res = WinKeyAcceleratorRes::new();
    let bytes = text.as_bytes();
    let mut pos = 0;
    let ok = res.serial_read(&mut |b: &mut u8| {
        let Some(&c) = bytes.get(pos) else { return false };
        *b = c;
        pos += 1;
        true
    });
    let rec = Recorder(RefCell::new(Vec::new()));
    res.register_resources(&rec);
    ok.then(|| rec.0.into_inner())
}

/// Parses the key-config resources line by line: letters are upper case, numbers above 9 and `0x` values are virtual-key codes, named keys, F-keys, numpad keys and punctuation map to their VK codes, modifiers set the high bits, unknown words are skipped, comments and lines without `=` give nothing, and up to four message words follow the `=`.
/// Why: every keyboard shortcut of the game comes from these resources.
#[test]
fn key_accelerator_lines_parse_like_the_original() {
    let one = |line: &str| accelerators(&format!("{line}\r\n")).expect("SerialRead");
    let cases: &[(&str, &[&str])] = &[
        ("a = 0x1", &["41 1 0 0 0"]),
        ("7 = 0x3", &["37 3 0 0 0"]),
        ("123 = 0x4", &["7b 4 0 0 0"]),
        ("0X41 = 0x6", &["41 6 0 0 0"]),
        ("x0x41 = 0x7", &[]),
        ("F1 = 0x8", &["70 8 0 0 0"]),
        ("f12 = 0x9", &["7b 9 0 0 0"]),
        ("F = 0xa", &["46 a 0 0 0"]),
        ("Fx = 0xb", &[]),
        ("Numpad5 = 0xe", &["65 e 0 0 0"]),
        ("Numpad/ = 0x13", &["6f 13 0 0 0"]),
        ("Numpad = 0x14", &[]),
        ("numpad12 = 0x17", &["6c 17 0 0 0"]),
        ("~ = 0x19", &["c0 19 0 0 0"]),
        ("\\ = 0x21", &["dc 21 0 0 0"]),
        ("semicolon = 0x24", &["ba 24 0 0 0"]),
        ("\" = 0x26", &["de 26 0 0 0"]),
        ("x? = 0x2d", &[]),
        ("=   = 0x2f", &["bb 2f 0 0 0"]),
        ("== = 0x30", &[]),
        ("Control Shift = 0x34", &["10011 34 0 0 0"]),
        ("Control Shift Alt R = 0x36", &["70052 36 0 0 0"]),
        ("Left up = 0x37", &["10000025 37 0 0 0"]),
        ("Left up down = 0x3b", &["28 3b 0 0 0"]),
        ("R = 0x3e 0x1 0x2 0x3 0x4", &["52 3e 1 2 3"]),
        ("T = junk 0x3f x0x2 0x5", &["54 3f 5 0 0"]),
        ("U = 0x40 \"0x9 comment\" 0x8", &["55 40 0 0 0"]),
        ("W=0x42", &["57 42 0 0 0"]),
        ("   X\t=\t0x43", &["58 0 0 0 0"]),
        ("// comment = 0x46", &[]),
        ("x // y = 0x47", &["59 47 0 0 0"]),
        ("; c = 0x48", &[]),
        ("0x49 no eq", &[]),
        ("K = 0x4c = 0x4d", &["4b 4c 4d 0 0"]),
        ("Escape = 0x4e", &["1b 4e 0 0 0"]),
        ("Backspace = 0x4f", &["8 4f 0 0 0"]),
        ("foo = 0x52", &[]),
        ("Control foo = 0x53", &["11 53 0 0 0"]),
        ("Shift 0x10 = 0x54", &["10010 54 0 0 0"]),
        ("\t Control\tB = 0x57", &[]),
        ("Alt  ?  = 0x58", &["400bf 58 0 0 0"]),
        ("A B = 0x59", &["42 59 0 0 0"]),
    ];
    for (line, want) in cases {
        assert_eq!(one(line), *want, "{line:?}");
    }
    // Several lines, blank ones and a last line without a newline.
    assert_eq!(accelerators("\n\n\r\nH = 0x5b\n\nJ = 0x5c").unwrap(), ["48 5b 0 0 0", "4a 5c 0 0 0"]);
    assert_eq!(accelerators("").unwrap(), Vec::<String>::new());
}

/// The key equivalent of a window: the constructor zeroes it, `MakeKeyEquivalent` packs the modifiers above the key (13, 2 -> 0x2000D), `GetKeyEquivalent` reads back what `SetKeyEquivalent` stored, and `CheckKeyEquivalent` compares the packed value.
/// Why: dialog buttons answer Return/Escape through it.
#[test]
fn window_key_equivalent_round_trips() {
    let w = Window::new();
    assert_eq!(w.get_key_equivalent(), 0);
    let key = w.make_key_equivalent(13, 2);
    assert_eq!(key, 0x0002_000D);
    w.set_key_equivalent(key);
    assert_eq!(w.get_key_equivalent(), key);
    assert!(w.check_key_equivalent(13, 2));
    assert!(!w.check_key_equivalent(13, 0));
}

/// HTML colour setting: the 16 HTML names in any case, six hex digits with or without one '#', opaque alpha; anything else leaves the colour unchanged.
/// Why: the game's HTML pages (news, help) colour their text with these attributes.
#[test]
fn html_colors_parse_like_the_original() {
    let cases = [
        ("black", 0xff00_0000),
        ("fuchsia", 0xffff_00ff),
        ("aqua", 0xff00_ffff),
        ("BLACK", 0xff00_0000),
        ("Red", 0xffff_0000),
        ("#FF00ff", 0xffff_00ff),
        ("00ff00", 0xff00_ff00),
        ("3F4967", 0xff3f_4967),
        ("ABCDEF", 0xffab_cdef),
        ("##3f4967", 0x1234_5678),
        ("#12345", 0x1234_5678),
        ("#1234567", 0x1234_5678),
        ("#gg0000", 0x1234_5678),
        ("0x1234", 0x1234_5678),
        ("grey", 0x1234_5678),
        ("#", 0x1234_5678),
        ("", 0x1234_5678),
    ];
    for (text, want) in cases {
        let mut c = 0x1234_5678u32;
        set_color(text.as_bytes(), &mut c);
        assert_eq!(c, want, "{text:?}");
    }
}

/// Length setting: a trailing '%' sets the percent flag, the number is hex when it has hex letters (or `0x`), and it wraps in 32 bits. Prefix comparison is case-sensitive.
/// Why: table and image sizes of the game's HTML pages go through it.
#[test]
fn html_lengths_parse_like_the_original() {
    let cases: [(&str, (i32, u32)); 10] = [
        ("100%", (1, 100)),
        ("50", (0, 50)),
        ("0x1F", (0, 31)),
        ("1f", (0, 31)),
        ("12ab", (0, 4779)),
        ("012", (0, 12)),
        ("-5", (0, 4_294_967_291)),
        ("99999999999", (0, 1_215_752_191)),
        ("7%%", (1, 7)),
        ("#38", (0, 0)),
    ];
    for (text, (percent, value)) in cases {
        let mut l = Length { percent: 7, value: 7 };
        set_length(text.as_bytes(), &mut l);
        assert_eq!((l.percent, l.value), (percent, value), "{text:?}");
    }
    assert!(string_left_equals_n(b"#x41", 2, b"#x"));
    assert!(!string_left_equals_n(b"#X41", 2, b"#x"));
    assert!(string_left_equals(b"#ab", b'#'));
    assert!(!string_left_equals(b"x", b'#'));
}
