//! A radio station read from a directory. The radio creates one per `Stations/<name>/` directory holding a `*.id` file and fills its directories; `set_station` then reads the call sign, loads the four selection lists and shuffles them; `on_idle` picks what to play after each song.
//! Fields: `on_air` (always 1) and `welcome_played`; `cycle`, a shuffled sequence of `0,1,2,3`, with `cycle_index`; `extra_music_count`; the gap timer flag; a millisecond timer started at construction; the radio and its sound interface; the call sign (initially `????`), description and station directory; four selections (music, DJ, commercials, jingles), each with a directory, a list of entries and an iterator that starts as null; the modifier (exclusion/inclusion) list; playlist mode; and shuffle strategy.
//! Cycle types: 0 music, 1 DJ, 2 commercial, 3 jingle. The mapping comes from the directories the radio writes and the options `is_cycle_type_present` checks: DJ uses option 0, commercials option 1, jingles option 2. The radio never stores option 2, so jingles never play.
//! Behaviour kept as it is:
//! The first song after `set_station` is the shuffled list's second entry (`shuffle_playlist` leaves the iterator at the beginning and every selection advances it before playing); the first entry closes the round.
//! `is_playing` is a flag refreshed once per radio `on_idle`. The `on_idle` calls made from the radio's turn-on and add-station paths see a stale value, e.g. the gap timer arms while the welcome file starts, which shortens the first gap.
//! `is_playing` is asked twice in a row when arming the timer. `rand()` is drawn before `is_cycle_type_present` for DJ, commercial and jingle slots (draws are consumed even for absent types), and after it for music.
//! DJ, commercial and jingle paths are always `dir + entry`, so absolute paths from playlists never play there; music entries are tried as given first.
//! The description is the `*.txt` file's name, not its content.
//! The list iterators are modelled as indices: `0..len` are nodes, and `len` is the end sentinel (whose next is the first node).
//! Undefined-behaviour cases, guarded here:
//! Every call through the radio pointer is a no-op when the station was never added (it would otherwise crash).
//! Advancing an iterator of an empty list would dereference a null or freed node. This is reachable only through the radio's next-song event, which calls `start_playing_next_selection_of_given_type(0)` without checking; here nothing is played. A stale iterator (its list reloaded and left empty or shorter) is treated as the end sentinel.
//! `expand_play_lists` re-tests the remaining extension against the freed node after an erase (use after free). With `*.m3u,*.pls` a name cannot end with both, so that check never fires and is skipped here.
//! A playlist that lists itself, directly or through other playlists, would make `expand_play_lists` queue it again on every expansion and never return; it is dropped unexpanded when it is already among the playlists its entry came from. Playlists reached twice without a cycle still expand every time.

use std::cell::{Ref, RefCell, RefMut};
use std::path::PathBuf;
use std::rc::{Rc, Weak};

use crate::clock::Timer;
use crate::com::Object;
use crate::interfaces::SndInterface;
use crate::radio::libc;
use crate::radio::playlist::PlayList;
use crate::radio::radio::Radio;
use crate::radio::rzfs::{self, DirectoryListing, LibcxxStringBytes};
use crate::radio::{
    CYCLE_COMMERCIAL, CYCLE_DJ, CYCLE_JINGLE, CYCLE_MUSIC, IID_IGZRADIOSTATION, RADIO_GAP_MS, SZ_CALL_ID_FILTER,
    SZ_RADIO_WELCOME_FILE_NAME, SZ_SOUND_FILE_FILTER, SZ_SOUND_PLAYLIST_FILTER, SZ_STATION_DESCRIPTION_FILTER,
};
use framework::cast::*;

/// Shuffle strategy that sorts by modification time, newest first; every other value shuffles randomly.
pub const SHUFFLE_BY_DATE: i32 = 1;

/// Playlist mode: 0 plays everything, 1 skips the modifier list (exclusion), and any other value plays only its entries (inclusion; the game uses 1 and 2).
pub const PLAYLIST_MODE_ALL: i32 = 0;
pub const PLAYLIST_MODE_EXCLUDE: i32 = 1;
pub const PLAYLIST_MODE_INCLUDE: i32 = 2;

/// One of the four selection lists: its directory, the file list and the
/// iterator (`None` = null iterator, `Some(len)` = end sentinel).
#[derive(Clone, Debug, Default)]
pub struct Selection {
    pub dir: String,
    pub items: Vec<String>,
    pub it: Option<usize>,
}

impl Selection {
    /// `it = it->next; if (it == &list) it = list.begin()`; None when the
    /// list is empty (undefined in the original).
    fn advance(&mut self) -> Option<usize> {
        let len = self.items.len();
        if len == 0 {
            return None;
        }
        let mut next = match self.it {
            Some(i) if i < len => i + 1,
            _ => 0,
        };
        if next == len {
            next = 0;
        }
        self.it = Some(next);
        Some(next)
    }

    /// The `__next_` of a position (sentinel → first node).
    fn next_of(&self, pos: usize) -> usize {
        let len = self.items.len();
        if pos >= len { if len == 0 { len } else { 0 } } else { pos + 1 }
    }
}

/// Plain-data state of [`DiskRadioStation`] (no `Rc` handles).
pub(crate) struct StationState {
    pub(crate) on_the_air: bool,
    pub(crate) welcome_played: bool,
    pub(crate) cycle: Vec<i32>,
    pub(crate) cycle_index: i32,
    pub(crate) extra_music_count: i32,
    pub(crate) waiting: bool,
    pub(crate) timer: Timer,
    pub(crate) call_sign: LibcxxStringBytes,
    pub(crate) description: String,
    pub(crate) station_dir: String,
    /// music, DJ, commercials, jingles.
    pub(crate) selections: [Selection; 4],
    pub(crate) modifier_list: Vec<String>,
    pub(crate) playlist_mode: i32,
    pub(crate) shuffle_strategy: i32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<StationState>();
};

/// DiskRadioStation.
pub struct DiskRadioStation {
    /// Plain-data state; never borrowed across calls out (radio, sound, file-system
    /// callbacks run with the borrow released).
    st: RefCell<StationState>,
    radio: RefCell<Weak<Radio>>,
    radio_sound: RefCell<Option<Rc<dyn SndInterface>>>,
}

impl DiskRadioStation {
    /// Creates a disk-backed radio station and shuffles its cycle sequence with the process-wide random engine.
    pub fn new() -> Rc<Self> {
        let mut cycle = vec![CYCLE_MUSIC, CYCLE_DJ, CYCLE_COMMERCIAL, CYCLE_JINGLE];
        libc::random_shuffle(&mut cycle);
        let mut timer = Timer::new();
        timer.start();
        Rc::new(DiskRadioStation {
            st: RefCell::new(StationState {
                on_the_air: true,
                welcome_played: false,
                cycle,
                cycle_index: 0,
                extra_music_count: 0,
                waiting: false,
                timer,
                call_sign: LibcxxStringBytes::new_short(b"????"),
                description: String::new(),
                station_dir: String::new(),
                selections: Default::default(),
                modifier_list: Vec::new(),
                playlist_mode: PLAYLIST_MODE_ALL,
                shuffle_strategy: 0,
            }),
            radio: RefCell::new(Weak::new()),
            radio_sound: RefCell::new(None),
        })
    }

    /// Read access to one selection list.
    fn sel(&self, i: usize) -> Ref<'_, Selection> {
        Ref::map(self.st.borrow(), |s| &s.selections[i])
    }

    /// Write access to one selection list.
    fn sel_mut(&self, i: usize) -> RefMut<'_, Selection> {
        RefMut::map(self.st.borrow_mut(), |s| &mut s.selections[i])
    }

    pub fn me(self: &Rc<Self>) -> Rc<DiskRadioStation> {
        Rc::clone(self)
    }

    fn radio(&self) -> Option<Rc<Radio>> {
        self.radio.borrow().upgrade()
    }

    // -- RadioStation (vtable order) -------------------------------------

    /// f18 Init.
    pub fn init(&self) -> bool {
        true
    }

    /// f20 Shutdown.
    pub fn shutdown(&self) -> bool {
        true
    }

    /// Selection logic: picks what to play next.
    pub fn on_idle(&self) -> bool {
        if !self.is_on_the_air() {
            return true;
        }
        let Some(radio) = self.radio() else { return true };
        if radio.get_volume() == 0 {
            return true;
        }
        if radio.is_playing() {
            return true;
        }
        if !self.st.borrow().waiting {
            // Asks `is_playing` a second time here.
            if radio.is_playing() {
                return true;
            }
            self.st.borrow_mut().waiting = true;
            self.st.borrow_mut().timer.restart();
            return true;
        }
        if self.st.borrow().timer.elapsed_ms() < RADIO_GAP_MS {
            return true;
        }
        let idx = self.st.borrow().cycle_index;
        let cur = self.cycle_at(idx);
        if cur == CYCLE_MUSIC && self.is_cycle_type_present(CYCLE_MUSIC) {
            let r = libc::rand();
            if ((r % 100).cast_unsigned()) <= 74 {
                self.st.borrow_mut().extra_music_count += 1;
                self.st.borrow_mut().waiting = false;
                self.start_playing_next_selection_of_given_type(CYCLE_MUSIC);
                return true;
            }
        }
        let idx = idx.wrapping_add(1);
        self.st.borrow_mut().cycle_index = idx;
        if idx == self.st.borrow().cycle.len().trunc::<i32>() {
            self.shuffle_cycle();
            self.st.borrow_mut().cycle_index = 0;
        }
        let t = self.cycle_at(self.st.borrow().cycle_index);
        let threshold = match t {
            CYCLE_MUSIC => None,
            CYCLE_DJ => Some(49),
            CYCLE_COMMERCIAL | CYCLE_JINGLE => Some(9),
            _ => return true,
        };
        if let Some(th) = threshold {
            let r = libc::rand();
            if ((r % 100).cast_unsigned()) > th {
                return true;
            }
        }
        if !self.is_cycle_type_present(t) {
            return true;
        }
        self.st.borrow_mut().waiting = false;
        self.start_playing_next_selection_of_given_type(t);
        true
    }

    fn cycle_at(&self, idx: i32) -> i32 {
        // The original reads f10[idx] unchecked; the index is always valid.
        self.st.borrow().cycle.get(idx.wrap::<usize>()).copied().unwrap_or(-1)
    }

    /// f30 SetRadio(Radio*): keeps the radio and its sound.
    pub fn set_radio(&self, radio: &Rc<Radio>) -> bool {
        *self.radio.borrow_mut() = Rc::downgrade(radio);
        let snd = radio.get_radio_sound();
        *self.radio_sound.borrow_mut() = snd;
        true
    }

    /// Sets up the station: reads the call sign, loads the four selection lists and shuffles them.
    pub fn set_station(&self) -> bool {
        self.read_call_sign_from_disk();
        self.load_all_playlists();
        let strategy = self.st.borrow().shuffle_strategy;
        self.shuffle_playlist(strategy);
        if self.st.borrow().welcome_played {
            return false;
        }
        self.play_welcome()
    }

    /// f40 `UnsetStation`: empty.
    pub fn unset_station(&self) {}

    /// f48 GetStationCallSign(char*): the first four bytes of the call sign
    /// string's data (no terminator written).
    pub fn get_station_call_sign(&self) -> [u8; 4] {
        self.st.borrow().call_sign.first4()
    }

    /// f50 `GetStationDescription`: the description, or the call sign when it
    /// is empty.
    pub fn get_station_description(&self) -> String {
        let st = self.st.borrow();
        if st.description.is_empty() { st.call_sign.as_str_lossy() } else { st.description.clone() }
    }

    /// f58 `IsOnTheAir`.
    pub fn is_on_the_air(&self) -> bool {
        self.st.borrow().on_the_air
    }

    /// f60 `SetPlaylistMode`.
    pub fn set_playlist_mode(&self, mode: i32) {
        self.st.borrow_mut().playlist_mode = mode;
    }

    /// f68 `SetShuffleStrategy`.
    pub fn set_shuffle_strategy(&self, s: i32) {
        self.st.borrow_mut().shuffle_strategy = s;
    }

    /// Replaces the modifier list; `None` or an empty list clears it.
    pub fn set_modifier_list(&self, list: Option<&[String]>) {
        let mut st = self.st.borrow_mut();
        let m = &mut st.modifier_list;
        m.clear();
        if let Some(l) = list {
            m.extend(l.iter().cloned());
        }
    }

    /// Loads all playlists.
    pub fn load_all_playlists(&self) {
        let mut dir = DirectoryListing::new("", false, false, false);
        let mut filters = SZ_SOUND_FILE_FILTER.to_string();
        for i in 0..4 {
            self.sel_mut(i).items.clear();
        }
        let mut token = String::new();
        loop {
            let more = rzfs::split_token_delimited(&mut filters, ',', &mut token);
            for i in 0..4 {
                let mut s = self.sel_mut(i);
                dir.change_directory(&s.dir.clone(), false);
                dir.set_new_directory_entry_filter(&token, false);
                dir.read_directory_file_entries_into_string_list(&mut s.items);
            }
            if !more {
                break;
            }
        }
        for i in 0..4 {
            let mut s = self.sel_mut(i);
            let d = s.dir.clone();
            expand_play_lists(&d, &mut s.items);
        }
    }

    /// Shuffles (or sorts) each non-empty list, swaps the first and last entries when the new first one was the last before, and resets the iterator to the beginning.
    pub fn shuffle_playlist(&self, strategy: i32) {
        for i in 0..4 {
            let mut s = self.sel_mut(i);
            if s.items.is_empty() {
                continue;
            }
            let old_last = s.items.last().cloned().unwrap_or_default();
            let dir = s.dir.clone();
            shuffle_play_list(&dir, &mut s.items, strategy);
            let n = s.items.len();
            if s.items[0] == old_last {
                s.items.swap(0, n - 1);
            }
            s.it = Some(0);
        }
    }

    /// Shuffles the cycle with `random_shuffle`. If the old last type is not music and has become the first, swaps first and last.
    pub fn shuffle_cycle(&self) {
        let mut st = self.st.borrow_mut();
        let c = &mut st.cycle;
        let Some(&last) = c.last() else { return };
        libc::random_shuffle(c);
        if last == 0 || c[0] != last {
            return;
        }
        let n = c.len();
        c[0] = c[n - 1];
        c[n - 1] = last;
    }

    /// Reports whether the given cycle type is present.
    pub fn is_cycle_type_present(&self, t: i32) -> bool {
        let option = match t {
            CYCLE_MUSIC => return !self.sel(0).items.is_empty(),
            CYCLE_DJ => 0,
            CYCLE_COMMERCIAL => 1,
            CYCLE_JINGLE => 2,
            _ => return false,
        };
        let Some(radio) = self.radio() else { return false };
        if !radio.get_option(option) {
            return false;
        }
        !self.sel(t.wrap::<usize>()).items.is_empty()
    }

    /// fb0 MoveToNextPlaylistItem(type).
    pub fn move_to_next_playlist_item(&self, t: i32) {
        if (0..4).contains(&t) {
            self.sel_mut(t.wrap::<usize>()).advance();
        }
    }

    /// The first `*.id` entry of the station directory names the call sign, and the first `*.txt` entry gives the description (file names without extension, not contents).
    pub fn read_call_sign_from_disk(&self) -> bool {
        let mut dir = DirectoryListing::new("", false, false, false);
        let sdir = self.st.borrow().station_dir.clone();
        dir.change_directory(&sdir, true);
        dir.set_new_directory_entry_filter(SZ_CALL_ID_FILTER, true);
        if dir.get_directory_entry_count() != 0
            && let Some(e) = dir.get_nth_entry(0)
        {
            let name = rzfs::get_path_name(e, false);
            self.st.borrow_mut().call_sign.assign(name.as_bytes());
        }
        dir.set_new_directory_entry_filter(SZ_STATION_DESCRIPTION_FILTER, true);
        if dir.get_directory_entry_count() != 0
            && let Some(e) = dir.get_nth_entry(0)
        {
            self.st.borrow_mut().description = rzfs::get_path_name(e, false);
        }
        !self.st.borrow().call_sign.is_empty()
    }

    /// Starts playing the next selection of the given cycle type.
    pub fn start_playing_next_selection_of_given_type(&self, t: i32) -> bool {
        match t {
            CYCLE_MUSIC => {
                let mode = self.st.borrow().playlist_mode;
                let plain = mode == PLAYLIST_MODE_ALL
                    || (mode == PLAYLIST_MODE_EXCLUDE && self.st.borrow().modifier_list.is_empty());
                if !plain {
                    return self.play_next_selection_not_on_exclusion_list();
                }
                let path = {
                    let mut s = self.sel_mut(0);
                    let Some(i) = s.advance() else { return true };
                    let item = s.items[i].clone();
                    if rzfs::file_exists(&item) { item } else { format!("{}{}", s.dir, item) }
                };
                if let Some(r) = self.radio() {
                    r.play_song(&path);
                }
                true
            }
            CYCLE_DJ | CYCLE_COMMERCIAL | CYCLE_JINGLE => {
                let path = {
                    let mut s = self.sel_mut(t.wrap::<usize>());
                    let Some(i) = s.advance() else { return true };
                    format!("{}{}", s.dir, s.items[i])
                };
                if let Some(r) = self.radio() {
                    r.play_song(&path);
                }
                true
            }
            _ => false,
        }
    }

    /// Plays `<station dir>Welcome.wav`, once.
    pub fn play_welcome(&self) -> bool {
        let path = format!("{}{}", self.st.borrow().station_dir, SZ_RADIO_WELCOME_FILE_NAME);
        let ok = rzfs::file_exists(&path);
        if ok {
            if let Some(r) = self.radio() {
                r.play_song(&path);
            }
            self.st.borrow_mut().waiting = false;
            self.st.borrow_mut().welcome_played = true;
        }
        ok
    }

    /// Walks the music list from the entry after the iterator (wrapping once) for the first entry whose presence in the modifier list matches the mode (absent for mode 1, present otherwise) and whose file exists, then plays it. When none qualifies, reshuffles every list (`shuffle_playlist`) and plays nothing.
    pub fn play_next_selection_not_on_exclusion_list(&self) -> bool {
        let (len, start) = {
            let s = self.sel(0);
            if s.items.is_empty() {
                return true;
            }
            let len = s.items.len();
            (len, s.it.filter(|&i| i <= len).unwrap_or(len))
        };
        let mode = self.st.borrow().playlist_mode;
        let mut cur = self.sel(0).next_of(start);
        self.sel_mut(0).it = Some(cur);
        let mut wrapped = false;
        if start != cur {
            loop {
                if cur == len {
                    if wrapped {
                        if cur != start {
                            return true;
                        }
                        break;
                    }
                    cur = 0;
                    self.sel_mut(0).it = Some(0);
                    wrapped = true;
                }
                let cand = self.sel(0).items[cur].clone();
                let listed = self.st.borrow().modifier_list.contains(&cand);
                let eligible = if mode == PLAYLIST_MODE_EXCLUDE { !listed } else { listed };
                if eligible && self.does_file_exist(&cand) {
                    let path = if rzfs::file_exists(&cand) { cand } else { format!("{}{}", self.sel(0).dir, cand) };
                    if let Some(r) = self.radio() {
                        r.play_song(&path);
                    }
                    return true;
                }
                cur = self.sel(0).next_of(cur);
                self.sel_mut(0).it = Some(cur);
                if cur == start {
                    break;
                }
            }
        }
        let strategy = self.st.borrow().shuffle_strategy;
        self.shuffle_playlist(strategy);
        true
    }

    /// Checks whether the file exists as given, otherwise in the music directory.
    pub fn does_file_exist(&self, name: &str) -> bool {
        if rzfs::file_exists(name) {
            return true;
        }
        let p = format!("{}{}", self.sel(0).dir, name);
        rzfs::file_exists(&p)
    }

    // Fields written by the radio when it creates the station.

    /// The directory the stations are kept in.
    pub fn set_station_directory(&self, dir: &str) {
        self.st.borrow_mut().station_dir = dir.to_string();
    }

    pub fn station_directory(&self) -> String {
        self.st.borrow().station_dir.clone()
    }

    /// The directory of a selection list (0 music, 1 DJ,
    /// 2 commercials, 3 jingles).
    pub fn set_selection_directory(&self, t: usize, dir: &str) {
        self.sel_mut(t).dir = dir.to_string();
    }

    pub fn append_selection_directory(&self, t: usize, s: &str) {
        self.sel_mut(t).dir.push_str(s);
    }

    // -- inspection (tests, diagnostics) ---------------------------------------

    pub fn selection(&self, t: usize) -> Selection {
        self.sel(t).clone()
    }

    pub fn call_sign_string(&self) -> String {
        self.st.borrow().call_sign.as_str_lossy()
    }

    pub fn description(&self) -> String {
        self.st.borrow().description.clone()
    }

    pub fn cycle(&self) -> Vec<i32> {
        self.st.borrow().cycle.clone()
    }

    pub fn cycle_index(&self) -> i32 {
        self.st.borrow().cycle_index
    }

    pub fn extra_music_count(&self) -> i32 {
        self.st.borrow().extra_music_count
    }

    /// Whether the gap timer is armed.
    pub fn is_waiting(&self) -> bool {
        self.st.borrow().waiting
    }

    /// The radio's event handler sets this directly before asking for the next song.
    pub fn set_waiting(&self, b: bool) {
        self.st.borrow_mut().waiting = b;
    }

    pub fn playlist_mode(&self) -> i32 {
        self.st.borrow().playlist_mode
    }

    pub fn shuffle_strategy(&self) -> i32 {
        self.st.borrow().shuffle_strategy
    }

    pub fn modifier_list(&self) -> Vec<String> {
        self.st.borrow().modifier_list.clone()
    }

    pub fn welcome_played(&self) -> bool {
        self.st.borrow().welcome_played
    }

    pub fn radio_sound(&self) -> Option<Rc<dyn SndInterface>> {
        self.radio_sound.borrow().clone()
    }
}

/// Copies the list to a vector, then sorts it by modification time (strategy 1: newest first, comparing the times of `dir + entry`) or shuffles it randomly, and rebuilds the list.
pub fn shuffle_play_list(dir: &str, list: &mut Vec<String>, strategy: i32) {
    if list.is_empty() {
        return;
    }
    if strategy == SHUFFLE_BY_DATE {
        // FileTimeSort stats both files on every comparison; with an
        // unchanging file system the keys are constant.
        let mut v: Vec<(String, i32)> =
            list.iter().map(|n| (n.clone(), rzfs::get_mtime(&format!("{dir}{n}")))).collect();
        libc::libcxx_sort(&mut v, |a, b| a.1 > b.1);
        *list = v.into_iter().map(|x| x.0).collect();
    } else {
        libc::random_shuffle(list);
    }
}

/// Every entry ending (case-insensitively) with `.m3u` or `.pls` is opened as a playlist (as given when that file exists, else `dir + entry`). Its entries' paths are appended to the end of the list, so nested playlists expand too, and the playlist entry is removed whether or not it opened.
/// A playlist already among the playlists its entry was expanded from (a cycle) is removed without being opened again.
pub fn expand_play_lists(dir: &str, list: &mut Vec<String>) {
    // For each entry, the playlists it was expanded from (none for the entries given).
    let mut sources: Vec<Rc<Vec<PathBuf>>> = vec![Rc::default(); list.len()];
    let mut idx = 0;
    while idx < list.len() {
        let value = list[idx].clone();
        let mut filters = SZ_SOUND_PLAYLIST_FILTER.to_string();
        let mut token = String::new();
        let mut erased = false;
        loop {
            let more = rzfs::split_token_delimited(&mut filters, ',', &mut token);
            rzfs::erase(&mut token, 0, 1);
            let ext = rzfs::right(&value, token.len());
            if !erased && rzfs::is_equal_nocase(ext, &token) {
                let path = if rzfs::file_exists(&value) { value.clone() } else { format!("{dir}{value}") };
                // The same file however it is spelled (relative parts, links); a missing one keeps
                // its spelling and fails to open anyway.
                let identity = std::fs::canonicalize(&path).unwrap_or_else(|_| PathBuf::from(&path));
                let mut pl = PlayList::new();
                if !sources[idx].contains(&identity) && pl.open(&path) {
                    let mut chain = Vec::clone(&sources[idx]);
                    chain.push(identity);
                    let chain = Rc::new(chain);
                    for e in &pl.entries {
                        list.push(e.path.clone());
                        sources.push(Rc::clone(&chain));
                    }
                }
                list.remove(idx);
                sources.remove(idx);
                erased = true;
            }
            if !more {
                break;
            }
        }
        if !erased {
            idx += 1;
        }
    }
}

crate::concrete_face!(DiskRadioStation = IID_IGZRADIOSTATION);

impl Object for DiskRadioStation {
    // Answers queries for interface 1 and the radio station interface (IID 1079400267).
    framework::interfaces! { DiskRadioStation {
        dyn Object,
        id IID_IGZRADIOSTATION => |s| s.clone() as framework::DynObj,
    } }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn station_state_is_send_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<StationState>();
    }

    #[test]
    fn defaults_and_selection_dirs() {
        let st = DiskRadioStation::new();
        assert!(st.is_on_the_air() && !st.is_waiting() && !st.welcome_played());
        assert_eq!(st.get_station_description(), "????");
        let mut c = st.cycle();
        c.sort_unstable();
        assert_eq!(c, vec![0, 1, 2, 3]);
        st.set_selection_directory(1, "dj/");
        st.append_selection_directory(1, "x/");
        assert_eq!(st.selection(1).dir, "dj/x/");
        assert!(!st.is_cycle_type_present(CYCLE_MUSIC));
        st.set_waiting(true);
        assert!(st.is_waiting());
    }
}
