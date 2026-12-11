//! `SimRadio`: Radio, the
//! radio system service; DiskRadioStation, a station read from a
//! directory; PlayList (.m3u / extended M3U / .pls); and the pieces of
//! the Mac runtime whose behaviour the radio's output depends on (libc
//! `rand`, libc++ `random_shuffle` / `sort`, the framework directory, path and
//! string helpers).
//!
//! Layout the radio expects under its directory (`<GameData>/Radio/` in
//! the game, see [`director`]):
//!
//! ```text
//! <radio>/Stations/<station>/<callsign>.id      station marker; call sign = file name
//! <radio>/Stations/<station>/<description>.txt  optional; description = file name
//! <radio>/Stations/<station>/Welcome.wav        optional, played once on SetStation
//! <radio>/Stations/<station>/Music/             music (type 0)
//! <radio>/Stations/<station>/DJ/<Language>/     DJ (type 1, option 0)
//! <radio>/Commercials/<Language>/               commercials, shared (type 2, option 1)
//! <radio>/Stations/<station>/Jingle/<Language>/ jingles (type 3, option 2 = never)
//! ```
//!
//! Each list holds the files matching "*.mp3", "*.wav", "*.xa", "*.m3u",
//! "*.pls" (in that order, each in readdir order, case-insensitive), with
//! the playlists replaced by their entries. `<Language>` is the language
//! manager's directory name ("English" for the default language 1).
//!
//! The constants below were read from the binary (addresses given).

pub mod director;
pub mod itunes;
pub mod libc;
pub mod playlist;
#[allow(clippy::module_inception)]
pub mod radio;
pub mod rzfs;
pub mod station;

pub use playlist::{PlayList, PlayListEntry};
pub use radio::{FadeOptions, Radio, RadioSettings};
pub use station::DiskRadioStation;

// ---------------------------------------------------------------------------
// COM / service identifiers
// ---------------------------------------------------------------------------

/// AudioCOMDirector: AddCls(1560009663, `CreateRadio`) (0x5CFBDBBF).
pub const CLSID_RZRADIO: u32 = 1_560_009_663;
/// AudioCOMDirector: AddCls(1560009685, `CreateDiskRadioStation`) (0x5CFBDBD5).
pub const CLSID_RZDISKRADIOSTATION: u32 = 1_560_009_685;
/// The radio system service is identified by the ID `0x1D07B39F`.
pub const SERVICE_RADIO: u32 = crate::ids::SERVICE_RADIO;
/// The radio service priority is `499990` (`0x7A116`).
pub const PRIORITY_RADIO: i32 = crate::ids::PRIORITY_RADIO;
/// The `Radio` interface ID is `0xE0510260`.
pub const IID_IGZRADIO: u32 = crate::ids::IID_IGZRADIO;
/// The `RadioStation` interface ID is `1079400267`.
pub const IID_IGZRADIOSTATION: u32 = 1_079_400_267;
/// StringInterface IID asked from the play-song event (`GetString` 0x89B7DC8).
pub const IID_IGZSTRING_EVENT: u32 = 0x089B_7DC8;

// Radio sound events.

/// Stop the radio sound (`StopPlayback`).
pub const EVT_RADIO_STOP: u32 = 0x0AB1_86E5; // 179406565
/// Next song (PlayNextSong(force)): data1 = force.
pub const EVT_RADIO_PLAY_NEXT: u32 = 0x6AB1_A480; // 1790026880
/// Play the file in the event string (`SendPlayMessage`).
pub const EVT_RADIO_PLAY_SONG: u32 = 0xEAB1_86DF; // -357464353
/// Set the volume to data1 (`SetVolume` / Mute).
pub const EVT_RADIO_SET_VOLUME: u32 = 0x0AB1_A61E; // 179414558
/// Refresh the playing / fading flags (every radio `OnIdle`).
pub const EVT_RADIO_REFRESH: u32 = 0xEAB1_A483; // -357456765
/// Fade to data1 in data2 ms (SetStation(name, fade)).
pub const EVT_RADIO_FADE: u32 = 0x4AB1_86E9; // 1253148393

// Station selection logic.

/// Cycle types.
pub const CYCLE_MUSIC: i32 = 0;
pub const CYCLE_DJ: i32 = 1;
pub const CYCLE_COMMERCIAL: i32 = 2;
pub const CYCLE_JINGLE: i32 = 3;
/// The pause between songs is 4000 ms.
pub const RADIO_GAP_MS: u32 = 4000;
/// Roughly a 75% chance (`rand() % 100 <= 74`) that the station keeps playing music.
pub const P_EXTRA_MUSIC_MAX: u32 = 74;
/// A DJ slot is chosen when `rand() % 100 <= 49`, about 50% of the time.
pub const P_DJ_MAX: u32 = 49;
/// A commercial or jingle slot is chosen when `rand() % 100 <= 9`, about 10% of the time.
pub const P_COMMERCIAL_JINGLE_MAX: u32 = 9;
/// Volume is clamped to a maximum of 1024 in `SetVolume`, and the same limit applies to the initial and saved volume.
pub const MAX_RADIO_VOLUME: i32 = 1024;

// Path and file-name strings used for radio content.

pub const SZ_RADIO_WELCOME_FILE_NAME: &str = "Welcome.wav";
pub const SZ_RADIO_COMMERCIAL_DIRECTORY_NAME: &str = "Commercials/";
pub const SZ_RADIO_STATIONS_DIRECTORY_NAME: &str = "Stations/";
pub const SZ_RADIO_STATIONS_MUSIC_DIRECTORY_NAME: &str = "Music/";
pub const SZ_RADIO_STATIONS_DJ_DIRECTORY_NAME: &str = "DJ/";
pub const SZ_RADIO_STATIONS_JINGLE_DIRECTORY_NAME: &str = "Jingle/";
pub const SZ_CALL_ID_FILTER: &str = "*.id";
pub const SZ_STATION_DESCRIPTION_FILTER: &str = "*.txt";
pub const SZ_SOUND_PLAYLIST_FILTER: &str = "*.m3u,*.pls";
pub const SZ_SOUND_FILE_FILTER: &str = "*.mp3,*.wav,*.xa,*.m3u,*.pls";
/// Appended to the data directory during initialisation to locate the radio music folder.
pub const RADIO_INIT_DIRECTORY_SUFFIX: &str = "Res/Music/Radio/";
/// The base radio directory is `Radio/`, the location the game actually uses.
pub const RADIO_BASE_DIR: &str = "Radio/";
/// The MP3 file extension.
pub const K_MP3_EXTENSION: &str = ".mp3";
