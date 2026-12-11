//! Registration and creation of the radio. The radio has no COM director of its own: the game layer registers the classes, creates the service and configures it through its audio event handler. This file mirrors the registration, the creation and the radio calls of the handler's init, the station-setting routine and the song-list message 174136116.
//! Not mirrored (game layer, to be driven by the application): messages -1436219295 (SetOnDemandState(data1 != 0)), -1436219296 (SetVolume(data2); TurnOn(data1 == 1) and PlayNextSong(false) when the on/off state changes), -1436476562 (PlaySong(string)), 1128837393 (TurnOn(data1 != 0), gated on a preferences flag), the handler's shutdown (TurnOn(false)), and the preferences dialog (`GetCurrentSong` / `IsSongEnabled`, then message 711007057 = `StopPlayback`).
//! Registers the radio class (CLSID 1560009663, providing the radio interface) and the disk radio station class (CLSID 1560009685).
//! After the sound INI group {0, 0x8A5971C5, 0xEA8A1115} is enumerated, the radio class object is obtained, Init is called, and on success the radio is added as a system service.
//! Init sets the radio directory to the data directory plus "Radio/", turns the radio off and sets volume to 0. After the preferences are loaded it enables on-demand state, applies the music on/off setting and the music volume. Shutdown turns the radio off. The stations actually used are therefore those under GameData/Radio/Stations/ (set up by the first TurnOn(true)), not Res/Music/Radio/.
//! Setting the radio station (message 708499027 with "kmay" for mayor mode or "krgn" for region mode): reads the current station index, turns on-demand off, and switches to the named station, fading over fadeMs when requested, unless that station is already current.
//! Message 174136116 (audio preferences' song lists) sets the modifier list of the "kmay"/"krgn" station and playlist mode 1 or 2. Message 711007057 calls `StopPlayback`.

use std::rc::Rc;

use crate::com::{self, Object};
use crate::radio::radio::{FadeOptions, Radio};
use crate::radio::station::DiskRadioStation;
use crate::radio::{CLSID_RZDISKRADIOSTATION, CLSID_RZRADIO, RADIO_BASE_DIR, SERVICE_RADIO};

/// AudioCOMDirector's `AddCls` calls for the radio.
pub fn add_classes() {
    com::register_class(CLSID_RZRADIO, || Radio::new() as Rc<dyn Object>);
    com::register_class(CLSID_RZDISKRADIOSTATION, || DiskRadioStation::new() as Rc<dyn Object>);
}

/// The radio part of post-app-init: create the radio service (CLSID 1560009663, system service interface), call Init, then register it as a system service. The two framework services its Init needs are passed in: `data_directory` is the file system's data directory (None = no file system service), and language is the language manager's current language.
pub fn post_app_init(data_directory: Option<&str>, language: u32) -> Option<Rc<Radio>> {
    if !com::has_class(CLSID_RZRADIO) {
        return None;
    }
    let radio = Radio::new();
    radio.set_data_directory(data_directory);
    radio.set_language(language);
    if !radio.init() {
        return None;
    }
    com::add_service(SERVICE_RADIO, radio.clone());
    Some(radio)
}

/// The radio service (GetSystemService(487043999, Radio)).
pub fn radio_service() -> Option<Rc<Radio>> {
    com::get_service(SERVICE_RADIO)
}

/// The radio calls of the event handler's init, in order. The first three only happen when there is a file-system service (`data_directory`).
pub fn audio_event_handler_init(radio: &Rc<Radio>, data_directory: Option<&str>, music_on: bool, music_volume: i32) {
    if let Some(dir) = data_directory {
        radio.set_radio_directory(&format!("{dir}{RADIO_BASE_DIR}"));
        radio.turn_on(false);
        radio.set_volume(0);
    }
    // (UpdateExclusionList(0/1) post message 174136116, see
    // sc4_apply_modifier_list.)
    radio.set_on_demand_state(true);
    radio.turn_on(music_on);
    radio.set_volume(music_volume);
}

/// `AudioEventHandler::`_SetRadioStation(name, fadeMs, fade).
pub fn set_radio_station(radio: &Rc<Radio>, name: &str, fade_ms: u32, fade: bool) -> bool {
    let mut cur = 0u32;
    radio.get_current_station(&mut cur);
    radio.set_on_demand_state(false);
    if let Some(a) = radio.get_station(cur)
        && let Some(b) = radio.get_station_by_name(name)
        && Rc::ptr_eq(&a, &b)
    {
        return true;
    }
    let f = fade.then_some(FadeOptions { target_volume: 0, duration_ms: fade_ms.cast_signed() });
    radio.set_station_by_name(name, f);
    false
}

/// Song-list message 174136116 (audio preferences).
pub fn apply_modifier_list(radio: &Radio, name: &str, list: &[String], mode: i32) {
    if let Some(st) = radio.get_station_by_name(name) {
        st.set_modifier_list(Some(list));
        st.set_playlist_mode(mode);
    }
}
