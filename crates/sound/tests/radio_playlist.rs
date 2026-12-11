//! Tests playlist parsing and disk radio station playlist expansion against files, using the rules implemented in `src/radio/playlist.rs`.

use std::fs;
use std::path::PathBuf;

use sound::radio::playlist::{PlayList, PlayListEntry, make_absolute_path};
use sound::radio::station::expand_play_lists;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("radio_playlist_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn dir_str(d: &std::path::Path) -> String {
    format!("{}/", d.display())
}

fn e(len: u32, title: &str, path: &str) -> PlayListEntry {
    PlayListEntry::new(len, title, path)
}

#[test]
fn plain_m3u_entries_are_relative_to_the_playlist() {
    let d = tmp("m3u");
    let base = dir_str(&d);
    fs::write(d.join("a.m3u"), "song1.mp3\r\n\r\n  sub/song2.mp3 \t\n\tC:\\Win\\x.mp3\n").unwrap();
    let mut pl = PlayList::new();
    assert!(pl.open(&format!("{base}a.m3u")));
    assert_eq!(pl.directory(), base);
    assert_eq!(
        pl.entries,
        vec![
            e(0, "song1", &format!("{base}song1.mp3")),
            e(0, "song2", &format!("{base}sub/song2.mp3")),
            // Windows spec: replaces the base; the title comes from the
            // '/'-based Splitpath, so it is the whole line minus ".mp3".
            e(0, "C:\\Win\\x", "C:\\Win\\x.mp3"),
        ]
    );
}

#[test]
fn m3u_without_final_newline_stops_after_the_last_entry() {
    // The original repeats the unterminated last line forever.
    let d = tmp("m3u_nonl");
    let base = dir_str(&d);
    fs::write(d.join("b.m3u"), "one.mp3\ntwo.mp3").unwrap();
    let mut pl = PlayList::new();
    assert!(pl.open(&format!("{base}b.m3u")));
    assert_eq!(
        pl.entries.iter().map(|x| x.path.clone()).collect::<Vec<_>>(),
        vec![format!("{base}one.mp3"), format!("{base}two.mp3")]
    );
}

#[test]
fn extended_m3u() {
    let d = tmp("extm3u");
    let base = dir_str(&d);
    fs::write(d.join("c.m3u"), "#EXTM3U\n#EXTINF:123,Artist - Title\nx.mp3\n#EXTINF:-1,Live\n../y.mp3\n").unwrap();
    let mut pl = PlayList::new();
    assert!(pl.open(&format!("{base}c.m3u")));
    // "../y.mp3" has no backslash, so it is one segment starting with two dots: the base loses
    // its last backslash-ended segment and the segment is dropped. A Mac or Linux base has no
    // backslash and is emptied; a Windows base keeps everything up to its last backslash.
    let stripped = base.rfind('\\').map_or(String::new(), |p| base[..=p].to_string());
    assert_eq!(pl.entries, vec![e(123, "Artist - Title", &format!("{base}x.mp3")), e(u32::MAX, "Live", &stripped)]);
    if cfg!(not(windows)) {
        assert_eq!(stripped, "", "no backslash in Mac and Linux paths");
    }
    // A comment line makes the whole parse fail.
    fs::write(d.join("bad.m3u"), "#EXTM3U\n#EXTINF:1,A\na.mp3\n# comment\n").unwrap();
    let mut pl = PlayList::new();
    assert!(!pl.open(&format!("{base}bad.m3u")));
    // An unterminated last path line comes back as a non-#EXTINF line: fail.
    fs::write(d.join("nonl.m3u"), "#EXTM3U\n#EXTINF:1,A\na.mp3").unwrap();
    let mut pl = PlayList::new();
    assert!(!pl.open(&format!("{base}nonl.m3u")));
    // #EXTINF without ',' → length 0 is not parsed from the title text.
    fs::write(d.join("nocomma.m3u"), "#EXTM3U\n#EXTINF:42\nz.mp3\n").unwrap();
    let mut pl = PlayList::new();
    assert!(pl.open(&format!("{base}nocomma.m3u")));
    assert_eq!(pl.entries, vec![e(0, "42", &format!("{base}z.mp3"))]);
}

#[test]
fn pls() {
    let d = tmp("pls");
    let base = dir_str(&d);
    fs::write(
        d.join("p.pls"),
        "[playlist]\nFile1=a.mp3\nTitle1=Song A\nLength1=100\nFile2=b.mp3\nLength2=7\nFile3=c.mp3\nNumberOfEntries=3\nVersion=2\n",
    )
    .unwrap();
    let mut pl = PlayList::new();
    assert!(pl.open(&format!("{base}p.pls")));
    assert_eq!(
        pl.entries,
        vec![
            e(100, "Song A", &format!("{base}a.mp3")),
            // No Title line: the Length line is the look-ahead and the title.
            e(0, "Length2=7", &format!("{base}b.mp3")),
            // No Title/Length: the next line ("NumberOfEntries=3") is the title.
            e(0, "NumberOfEntries=3", &format!("{base}c.mp3")),
        ]
    );
    // NumberOfEntries must match the entries read before it.
    fs::write(d.join("q.pls"), "[playlist]\nNumberOfEntries=1\nFile1=a.mp3\nTitle1=A\nLength1=1\n").unwrap();
    let mut pl = PlayList::new();
    assert!(!pl.open(&format!("{base}q.pls")));
    // Empty PLS body: success with no entries.
    fs::write(d.join("r.pls"), "[playlist]\n").unwrap();
    let mut pl = PlayList::new();
    assert!(pl.open(&format!("{base}r.pls")));
    assert!(pl.entries.is_empty());
}

#[test]
fn nul_bytes_become_spaces_and_missing_files_fail() {
    let d = tmp("nul");
    let base = dir_str(&d);
    fs::write(d.join("n.m3u"), b"a\0b.mp3\n\0").unwrap();
    let mut pl = PlayList::new();
    assert!(pl.open(&format!("{base}n.m3u")));
    assert_eq!(pl.entries, vec![e(0, "a b", &format!("{base}a b.mp3"))]);
    let mut pl = PlayList::new();
    assert!(!pl.open(&format!("{base}missing.m3u")));
}

#[test]
fn make_absolute_path_windows_rules() {
    assert_eq!(make_absolute_path("C:\\M\\R\\", "..\\..\\x.mp3"), "C:\\x.mp3");
    assert_eq!(make_absolute_path("C:\\M\\", "...\\x.mp3"), "x.mp3");
    assert_eq!(make_absolute_path("/m/", ".hidden.mp3"), "/m/");
}

#[test]
fn expand_play_lists_replaces_playlists_by_their_paths() {
    let d = tmp("expand");
    let base = dir_str(&d);
    fs::write(d.join("list.M3U"), "x.mp3\nnested.pls\n").unwrap();
    fs::write(d.join("nested.pls"), "[playlist]\nFile1=y.mp3\nTitle1=Y\nLength1=1\nNumberOfEntries=1\n").unwrap();
    let mut list = vec!["a.mp3".to_string(), "list.M3U".to_string(), "b.wav".to_string(), "gone.pls".to_string()];
    expand_play_lists(&base, &mut list);
    // list.M3U (case-insensitive extension) expands at the end, its nested
    // playlist entry is expanded when reached; gone.pls fails to open and
    // is removed anyway.
    assert_eq!(list, vec!["a.mp3".to_string(), "b.wav".to_string(), format!("{base}x.mp3"), format!("{base}y.mp3")]);
}
