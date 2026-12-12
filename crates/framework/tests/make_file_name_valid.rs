//! Covers `framework::file::make_file_name_valid`: the dropped bytes and the 256-byte cut on a character boundary, with the expected results.

use framework::file::make_file_name_valid;
use framework::string::EngineString;

fn cases() -> Vec<String> {
    let a = |n: usize| "a".repeat(n);
    vec![
        String::new(),
        "Plain Name.sc4".into(),
        // The five dropped bytes, and the ones kept (':' '<' '>' '\\' and control bytes).
        "a\"b*c/d?e|f:g<h>i\\j\tk\nl".into(),
        "\"*/?|".into(),
        "?".repeat(30),
        // 300 bytes: cut to 256.
        a(300),
        // Exactly 256 after the filter, and 257.
        format!("{}{}", a(256), "?".repeat(10)),
        format!("{}|", a(257)),
        // A 2-, 3- and 4-byte sequence cut by the 256 boundary.
        format!("{}é", a(255)),
        format!("{}€", a(254)),
        format!("{}€", a(255)),
        format!("{}😀", a(253)),
        format!("{}😀b", a(254)),
        // Many multibyte characters: 256 is a whole number of 2-byte ones.
        "é".repeat(300),
        "€".repeat(100),
        // Short strings (under 23 bytes) and one of 23, with a filtered byte.
        format!("{}?", a(22)),
        format!("{}é", a(21)),
    ]
}

fn run(c: &str) -> (bool, String) {
    let src = EngineString::from_str(c);
    let mut dst = EngineString::from_str("junk");
    let r = make_file_name_valid(&src, &mut dst, None);
    (r, dst.as_str().to_string())
}

/// Short inputs: only the five bytes `"` `*` `/` `?` `|` are dropped; `:` `<` `>` `\` and control bytes stay (off Windows, whose names cannot hold them). The destination's old contents are replaced and the result is `true`.
#[test]
fn make_file_name_valid_drops_only_the_five_bytes() {
    assert_eq!(run(""), (true, String::new()));
    assert_eq!(run("Plain Name.sc4"), (true, "Plain Name.sc4".into()));
    // On Windows the name is then made valid there too: `:` `<` `>` `\` and control bytes go as well.
    let kept = if cfg!(windows) { "abcdefghijkl" } else { "abcdef:g<h>i\\j\tk\nl" };
    assert_eq!(run("a\"b*c/d?e|f:g<h>i\\j\tk\nl"), (true, kept.into()));
    assert_eq!(run("\"*/?|"), (true, String::new()));
    assert_eq!(run(&"?".repeat(30)), (true, String::new()));
    // 22 and 23 bytes with a filtered / multibyte tail
    assert_eq!(run(&format!("{}?", "a".repeat(22))), (true, "a".repeat(22)));
    assert_eq!(run(&format!("{}é", "a".repeat(21))), (true, format!("{}é", "a".repeat(21))));
}

/// The result is cut at 256 bytes (counted after the filter) and a multibyte sequence that would
/// cross the boundary is dropped whole: lengths the original printed for each case.
#[test]
fn make_file_name_valid_cuts_at_256_bytes_on_a_character_boundary() {
    let lens: Vec<usize> = cases().iter().map(|c| run(c).1.len()).collect();
    // The third case keeps 6 more bytes off Windows (`:` `<` `>` `\` tab newline), which Windows names cannot hold.
    let third = if cfg!(windows) { 12 } else { 18 };
    assert_eq!(lens, [0, 14, third, 0, 0, 256, 256, 256, 255, 254, 255, 253, 254, 256, 255, 22, 23]);
    // the cut keeps a prefix of the filtered input
    assert_eq!(run(&"a".repeat(300)).1, "a".repeat(256));
    assert_eq!(run(&"é".repeat(300)).1, "é".repeat(128));
    assert_eq!(run(&"€".repeat(100)).1, "€".repeat(85));
}
