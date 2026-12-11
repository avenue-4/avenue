//! When iTunes mode is on, music is started if the game is ready to hear it and nothing is playing, and the function returns early. Otherwise any playing iTunes track is stopped.
//! iTunes mode is read from a preferences byte, and the ready-to-hear-music flag is a game flag, so both are state the game sets here.
//! iTunes control used Scripting Bridge, which is no longer available, so these calls go to the Mac backend stub ([`crate::mac::itunes::ITunesPlayer`]). The stub never plays and always reports not playing.
//! Every call is logged so tests can check the sequence.

use std::cell::RefCell;

use crate::mac::itunes::ITunesPlayer;

/// One call the radio made into iTunesPlayer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ITunesCall {
    IsPlaying,
    Stop,
    PlayPlaylist { shuffle: bool, repeat: bool },
}

#[derive(Default)]
struct State {
    using_itunes: bool,
    ready_to_hear_music: bool,
    player: ITunesPlayer,
    log: Vec<ITunesCall>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// `UsingITunes()` (preference, default off).
pub fn using_itunes() -> bool {
    STATE.with(|s| s.borrow().using_itunes)
}

pub fn set_using_itunes(b: bool) {
    STATE.with(|s| s.borrow_mut().using_itunes = b);
}

/// sReadyToHearMusic.
pub fn ready_to_hear_music() -> bool {
    STATE.with(|s| s.borrow().ready_to_hear_music)
}

pub fn set_ready_to_hear_music(b: bool) {
    STATE.with(|s| s.borrow_mut().ready_to_hear_music = b);
}

/// `iTunesPlayer::IsPlaying()`.
pub fn is_playing() -> bool {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.log.push(ITunesCall::IsPlaying);
        s.player.is_playing()
    })
}

/// `iTunesPlayer::Stop()`.
pub fn stop() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.log.push(ITunesCall::Stop);
        s.player.stop();
    });
}

/// `iTunesPlayer::PlayPlaylist(name`, shuffle, repeat) (the radio passes NULL).
pub fn play_playlist(name: Option<&str>, shuffle: bool, repeat: bool) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.log.push(ITunesCall::PlayPlaylist { shuffle, repeat });
        s.player.play_playlist(name.unwrap_or(""), shuffle, repeat);
    });
}

/// Takes the call log.
pub fn take_log() -> Vec<ITunesCall> {
    STATE.with(|s| std::mem::take(&mut s.borrow_mut().log))
}

/// Back to the defaults (tests).
pub fn reset() {
    STATE.with(|s| *s.borrow_mut() = State::default());
}
