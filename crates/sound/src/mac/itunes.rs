//! Controls the iTunes application through Scripting Bridge: starts a playlist once, stops playback, and reads `playerState`, where 'kPSS' means stopped and 'kPSp' means paused.
//! There is no iTunes to control in this build. `PlayPlaylist` does nothing, and the player always reports not playing, which is also what happens when the application cannot be reached (`IsPlaying` returns false).

#[derive(Debug, Default)]
pub struct ITunesPlayer;

impl ITunesPlayer {
    /// PlayPlaylist(name, shuffle, repeat).
    pub fn play_playlist(&mut self, _name: &str, _shuffle: bool, _repeat: bool) {}
    pub fn stop(&mut self) {}
    pub fn is_playing(&self) -> bool {
        false
    }
}
