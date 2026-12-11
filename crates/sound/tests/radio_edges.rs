//! Edge cases of the disk radio station: playlist expansion with cycles, duplicates, empty and
//! unreadable playlists; selection iterators on empty lists and unknown cycle types; the shuffle
//! invariants (no list or cycle starts with the entry that ended the previous round); date sorting
//! with missing files; exclusion and inclusion modes where no song qualifies.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, SystemTime};

use sound::radio::libc;
use sound::radio::station::{
    DiskRadioStation, PLAYLIST_MODE_EXCLUDE, PLAYLIST_MODE_INCLUDE, SHUFFLE_BY_DATE, expand_play_lists,
    shuffle_play_list,
};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("radio_edges_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn dir_str(d: &Path) -> String {
    format!("{}/", d.display())
}

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(ToString::to_string).collect()
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

/// Runs `f` on its own thread and fails instead of hanging the suite when it does not return.
fn bounded<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(Duration::from_secs(10)).expect("did not return within 10 s")
}

/// Expands `list` against `base` on a bounded thread.
fn expand(base: &str, list: Vec<String>) -> Vec<String> {
    let base = base.to_string();
    bounded(move || {
        let mut list = list;
        expand_play_lists(&base, &mut list);
        list
    })
}

/// A station whose music directory holds `songs` (empty files).
fn music_station(name: &str, songs: &[&str]) -> (std::rc::Rc<DiskRadioStation>, PathBuf) {
    let d = tmp(name);
    for s in songs {
        fs::write(d.join(s), b"").unwrap();
    }
    let st = DiskRadioStation::new();
    st.set_selection_directory(0, &dir_str(&d));
    st.load_all_playlists();
    (st, d)
}

// -- playlist expansion -----------------------------------------------------------------------

/// A playlist that lists itself (a folder playlist generated over `*.*` does) is expanded once:
/// without a guard every expansion queues the same playlist again and loading never returns.
#[test]
fn a_self_referencing_playlist_expands_once() {
    let d = tmp("self");
    let base = dir_str(&d);
    fs::write(d.join("all.m3u"), "song.mp3\nall.m3u\n").unwrap();
    let list = expand(&base, strings(&["intro.mp3", "all.m3u"]));
    assert_eq!(list, vec!["intro.mp3".to_string(), format!("{base}song.mp3")]);
}

/// Two playlists that list each other expand each once along the chain.
#[test]
fn mutually_referencing_playlists_terminate() {
    let d = tmp("mutual");
    let base = dir_str(&d);
    fs::write(d.join("a.m3u"), "x.mp3\nb.PLS\n").unwrap();
    fs::write(
        d.join("b.PLS"),
        "[playlist]\nFile1=y.mp3\nTitle1=Y\nLength1=1\nFile2=a.m3u\nTitle2=A\nLength2=1\nNumberOfEntries=2\n",
    )
    .unwrap();
    let list = expand(&base, strings(&["a.m3u"]));
    assert_eq!(list, vec![format!("{base}x.mp3"), format!("{base}y.mp3")]);
}

/// The guard only stops cycles: a playlist reached twice without a cycle (listed twice, or
/// shared by two nested playlists) still expands every time, as in the original.
#[test]
fn shared_playlists_without_a_cycle_expand_every_time() {
    let d = tmp("diamond");
    let base = dir_str(&d);
    fs::write(d.join("top.m3u"), "l.m3u\nr.m3u\n").unwrap();
    fs::write(d.join("l.m3u"), "c.m3u\n").unwrap();
    fs::write(d.join("r.m3u"), "c.m3u\nr.mp3\n").unwrap();
    fs::write(d.join("c.m3u"), "z.mp3\n").unwrap();
    let list = expand(&base, strings(&["top.m3u", "c.m3u"]));
    // Expansion appends at the end and re-reads the same index after an erase.
    let z = format!("{base}z.mp3");
    assert_eq!(list, vec![z.clone(), format!("{base}r.mp3"), z.clone(), z]);
}

/// Empty playlists, unreadable ones (a directory named like a playlist) and missing ones are
/// removed and contribute nothing; other entries keep their order.
#[test]
fn empty_unreadable_and_missing_playlists_are_removed() {
    let d = tmp("empty");
    let base = dir_str(&d);
    fs::write(d.join("empty.m3u"), b"").unwrap();
    fs::write(d.join("blank.pls"), " \r\n\t\n").unwrap();
    fs::create_dir_all(d.join("folder.m3u")).unwrap();
    let list = expand(&base, strings(&["a.mp3", "empty.m3u", "blank.pls", "folder.m3u", "gone.m3u", "b.xa"]));
    assert_eq!(list, strings(&["a.mp3", "b.xa"]));
}

/// Only the extension counts, case-insensitively; a name that merely contains it stays.
#[test]
fn playlist_detection_is_by_extension_only() {
    let d = tmp("ext");
    let base = dir_str(&d);
    let list = expand(&base, strings(&["m3u", ".m3u.mp3", "x.m3u ", "pls.wav", "Y.Pls"]));
    // "m3u" is shorter than ".m3u" and "x.m3u " ends with a space; "Y.Pls" is a missing playlist.
    assert_eq!(list, strings(&["m3u", ".m3u.mp3", "x.m3u ", "pls.wav"]));
}

// -- selection iterators ------------------------------------------------------------------------

/// Cycle types outside 0..4 are ignored by every selection call.
#[test]
fn unknown_cycle_types_are_ignored() {
    let (st, _d) = music_station("types", &["a.mp3"]);
    for t in [-1, 4, i32::MIN, i32::MAX] {
        st.move_to_next_playlist_item(t);
        assert!(!st.start_playing_next_selection_of_given_type(t), "type {t}");
        assert!(!st.is_cycle_type_present(t));
    }
    for t in 0..4 {
        assert_eq!(st.selection(t).it, None, "type {t}");
    }
}

/// Selecting from an empty list plays nothing and leaves the iterator alone (advancing it would
/// dereference the list head in the original).
#[test]
fn empty_lists_select_nothing() {
    let st = DiskRadioStation::new();
    for (t, slot) in (0..4).zip(0usize..) {
        assert!(st.start_playing_next_selection_of_given_type(t), "type {t}");
        st.move_to_next_playlist_item(t);
        assert_eq!(st.selection(slot).it, None);
    }
    assert!(!st.is_cycle_type_present(0));
    assert!(st.play_next_selection_not_on_exclusion_list());
}

/// The music iterator starts before the first entry and wraps from the last to the first.
#[test]
fn the_music_iterator_wraps_around() {
    let (st, _d) = music_station("wrap", &["a.mp3", "b.wav", "c.xa"]);
    assert_eq!(st.selection(0).items.len(), 3);
    let mut seen = Vec::new();
    for _ in 0..7 {
        assert!(st.start_playing_next_selection_of_given_type(0));
        seen.push(st.selection(0).it.unwrap());
    }
    assert_eq!(seen, vec![0, 1, 2, 0, 1, 2, 0]);
}

/// When no song qualifies nothing plays and every list is reshuffled (keeping its entries) once
/// the walk comes back to where it started. A walk that starts on the first entry never meets its
/// start (wrapping lands on it without the stop check), so it parks on the list end and the next
/// call, starting from the end, does the reshuffle.
#[test]
fn no_qualifying_song_reshuffles() {
    let (st, d) = music_station("excl", &["a.mp3", "b.mp3", "c.mp3", "d.mp3"]);
    let all = sorted(st.selection(0).items);
    // Exclusion mode, every song excluded, fresh iterator (the list end).
    st.set_playlist_mode(PLAYLIST_MODE_EXCLUDE);
    st.set_modifier_list(Some(&all));
    assert!(st.play_next_selection_not_on_exclusion_list());
    assert_eq!(st.selection(0).it, Some(0), "reshuffled");
    assert_eq!(sorted(st.selection(0).items), all);

    // Inclusion mode: the listed songs were deleted after loading. The iterator is on the first
    // entry after the reshuffle.
    st.set_playlist_mode(PLAYLIST_MODE_INCLUDE);
    st.set_modifier_list(Some(&strings(&["a.mp3", "b.mp3"])));
    fs::remove_file(d.join("a.mp3")).unwrap();
    fs::remove_file(d.join("b.mp3")).unwrap();
    let order = st.selection(0).items;
    assert!(st.start_playing_next_selection_of_given_type(0));
    assert_eq!(st.selection(0).it, Some(4), "parked on the list end");
    assert_eq!(st.selection(0).items, order, "not reshuffled yet");
    assert!(st.start_playing_next_selection_of_given_type(0));
    assert_eq!(st.selection(0).it, Some(0), "reshuffled");
    assert_eq!(sorted(st.selection(0).items), all);

    // From a middle entry the walk meets its start and reshuffles at once.
    st.move_to_next_playlist_item(0);
    assert_eq!(st.selection(0).it, Some(1));
    assert!(st.start_playing_next_selection_of_given_type(0));
    assert_eq!(st.selection(0).it, Some(0), "reshuffled");
    assert_eq!(sorted(st.selection(0).items), all);
}

// -- shuffles ---------------------------------------------------------------------------------

/// The cycle keeps the four types, and a non-music type that ended one round never starts the
/// next (two of the same break in a row).
#[test]
fn shuffle_cycle_invariants() {
    libc::rs_default_reset();
    let st = DiskRadioStation::new();
    let mut swaps = 0;
    for _ in 0..300 {
        let before = st.cycle();
        st.shuffle_cycle();
        let after = st.cycle();
        let mut types = after.clone();
        types.sort_unstable();
        assert_eq!(types, vec![0, 1, 2, 3]);
        let last = *before.last().unwrap();
        if last != 0 {
            assert_ne!(after[0], last, "{before:?} → {after:?}");
        }
        if last != 0 && after[3] == last {
            swaps += 1;
        }
    }
    assert!(swaps > 0, "the swap path is exercised");
    libc::rs_default_reset();
}

/// Each reshuffle keeps the entries, rewinds the iterator and never starts with the old last
/// entry; a single entry survives.
#[test]
fn shuffle_playlist_invariants() {
    libc::rs_default_reset();
    let (st, _d) = music_station("shuffle", &["a.mp3", "b.mp3", "c.mp3", "d.mp3", "e.mp3"]);
    let all = sorted(st.selection(0).items);
    for _ in 0..200 {
        let old_last = st.selection(0).items.last().unwrap().clone();
        st.shuffle_playlist(0);
        let s = st.selection(0);
        assert_eq!(sorted(s.items.clone()), all);
        assert_ne!(s.items[0], old_last);
        assert_eq!(s.it, Some(0));
    }
    let (one, _d) = music_station("shuffle_one", &["only.wav"]);
    one.shuffle_playlist(0);
    one.shuffle_playlist(SHUFFLE_BY_DATE);
    assert_eq!(one.selection(0).items, strings(&["only.wav"]));
    assert_eq!(one.selection(0).it, Some(0));
    libc::rs_default_reset();
}

/// By-date sorting puts the newest first; missing files count as time 0 (last) and are kept.
#[test]
fn shuffle_by_date_with_missing_files() {
    let d = tmp("date");
    let base = dir_str(&d);
    let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    for (name, age) in [("old.mp3", 0u64), ("new.mp3", 2_000), ("mid.mp3", 1_000)] {
        let f = fs::File::create(d.join(name)).unwrap();
        f.set_modified(t0 + Duration::from_secs(age)).unwrap();
    }
    let mut list = strings(&["gone.mp3", "old.mp3", "new.mp3", "mid.mp3"]);
    shuffle_play_list(&base, &mut list, SHUFFLE_BY_DATE);
    assert_eq!(list, strings(&["new.mp3", "mid.mp3", "old.mp3", "gone.mp3"]));

    let mut empty: Vec<String> = Vec::new();
    shuffle_play_list(&base, &mut empty, SHUFFLE_BY_DATE);
    shuffle_play_list(&base, &mut empty, 0);
    assert!(empty.is_empty());

    let mut missing = strings(&["x.mp3", "y.mp3", "z.mp3"]);
    shuffle_play_list("/nonexistent-radio-dir/", &mut missing, SHUFFLE_BY_DATE);
    assert_eq!(sorted(missing), strings(&["x.mp3", "y.mp3", "z.mp3"]));
}
