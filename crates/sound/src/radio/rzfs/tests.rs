use super::*;

#[test]
fn fnmatch_casefold_rules() {
    assert!(fnmatch_casefold("*.mp3", "SC4m01.MP3"));
    assert!(fnmatch_casefold("*.id", "kmay.id"));
    assert!(!fnmatch_casefold("*.id", "kmay.idx"));
    assert!(fnmatch_casefold("*", ".DS_Store"));
    // No alternation: the comma list is a single literal pattern.
    assert!(!fnmatch_casefold("*.mp3,*.wav,*.xa,*.m3u,*.pls", "a.mp3"));
    assert!(fnmatch_casefold("*.mp3,*.wav,*.xa,*.m3u,*.pls", "a.mp3,b.wav,c.xa,d.m3u,e.pls"));
    assert!(fnmatch_casefold("a?c", "ABC"));
    assert!(fnmatch_casefold("[a-c]x", "Bx"));
    assert!(!fnmatch_casefold("[!a-c]x", "bx"));
}

#[test]
fn splitpath_rules() {
    assert_eq!(splitpath("/a/b/kmay.id"), ("/a/b/".into(), "kmay".into(), ".id".into()));
    assert_eq!(splitpath("kmay.id"), (String::new(), "kmay".into(), ".id".into()));
    assert_eq!(splitpath("/a.b/c"), ("/a.b/".into(), "c".into(), String::new()));
    assert_eq!(splitpath("/x/.hidden"), ("/x/".into(), String::new(), ".hidden".into()));
    assert_eq!(get_path_name("dir/song.mp3", false), "song");
    assert_eq!(get_path_name("dir/song.mp3", true), "song.mp3");
    assert_eq!(get_path_directory("/p/q/list.m3u"), "/p/q/");
}

#[test]
fn string_helpers() {
    let mut s = "*.mp3,*.wav".to_string();
    let mut tok = String::new();
    assert!(split_token_delimited(&mut s, ',', &mut tok));
    assert_eq!((tok.as_str(), s.as_str()), ("*.mp3", "*.wav"));
    assert!(!split_token_delimited(&mut s, ',', &mut tok));
    assert_eq!((tok.as_str(), s.as_str()), ("*.wav", ""));
    let mut l = "#EXTINF:123,Title".to_string();
    assert_eq!(split_token(&mut l, ":"), "#EXTINF");
    assert_eq!(split_token(&mut l, ","), "123");
    assert_eq!(l, "Title");
    assert_eq!(split_token(&mut l, ","), "");
    assert_eq!(l, "Title");
    let mut t = " \t a b \t".to_string();
    trim(&mut t);
    assert_eq!(t, "a b");
    let mut t = " \t ".to_string();
    trim(&mut t);
    assert_eq!(t, "");
    let mut r = "x\r".to_string();
    trim(&mut r);
    assert_eq!(r, "x\r");
    assert_eq!(right("abc.M3U", 4), ".M3U");
    assert!(is_equal_nocase(".M3U", ".m3u"));
}

#[test]
fn call_sign_bytes_keep_leftovers() {
    let mut s = LibcxxStringBytes::new_short(b"????");
    s.assign(b"ab");
    assert_eq!(s.first4(), [b'a', b'b', 0, b'?']);
    s.assign(b"kmay");
    assert_eq!(s.first4(), *b"kmay");
}
