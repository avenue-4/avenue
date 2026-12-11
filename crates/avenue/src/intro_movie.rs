//! The intro movie sequence, run before anything else in the game, with `fullscreen` taken from
//! the "fullscreen-mode" preference (default true).
//! It creates its own window: windowed at 1280x720, centered, with the game's title; full screen as a
//! borderless window at desktop size with the menu bar hidden. It plays the movies of `MOVIE_LIST`
//! from the bundle's `Contents/GameData/Video/` folder, in order, through an AV player layer on the
//! window's content view, with video gravity from `MOVIE_SCALE_MODE`. Then it destroys the window.
//! The game's own window is created later.
//! Each turn it pumps events and handles every queued one. A quit event ends the whole sequence, and
//! the process is then killed. A key press or mouse button press skips the current movie, but only
//! when its index is 2 or 3, so the EA and Maxis logos cannot be skipped. A movie not yet started gets
//! `Play`, which does nothing until the presentation size is known, so it is retried every turn. A
//! started movie that has stopped (rate > 0 is false) is closed and the next one opens. After index 3
//! the sequence ends.
//! If opening a movie fails, the sequence ends without trying the rest. A movie whose file is not
//! installed is passed over when a later one is (installs differ in their movie files).
//! A static skip flag that nothing sets would make every movie end at once; it is not ported and is
//! always false.
//! The "intro-movie" preference does not gate this sequence. A false preference only adds
//! `-intro:off` to the game's command line, a switch that no code in the Mac build reads. The in-game
//! intro video screen is never created there.
//! Differences from the original:
//! Owner decision: the Mac splash movie (index 2) is not played. The sequence goes from the Maxis
//! logo straight to SC4Intro.mov. The indices stay the same, so `SC4Intro` (index 3) is still
//! skippable and the logos are not.
//! The switches that turn the whole sequence off are: `-intro:off` (or `disabled`) on the command line (the port has
//! no preference store, so this stands in for a false "intro-movie" preference), `AVENUE_NO_INTRO=1`,
//! and automated runs (`AVENUE_BACKGROUND` or `AVENUE_SECONDS` set), unless `AVENUE_INTRO=1` forces
//! the intro on.
//! There is no separate window. The movies play on the game's window, created at the game's size
//! before the first movie. The game then attaches to that same window, so nothing closes, reopens or
//! resizes between the intro and the game (see `IntroRun`).
//! Playback is platform plumbing. This module holds only the sequence logic, driven one turn per
//! frame instead of blocking.

/// The movies, in order, under `GameData/Video/`.
pub const MOVIE_LIST: [&str; 4] = ["EA_logo.mov", "MaxisLogo.mp4", "Aspyr.mov", "SC4Intro.mov"];

/// The index of `Aspyr.mov` in [`MOVIE_LIST`]: not played (the owner's divergence, see above).
pub const ASPYR_INDEX: usize = 2;

/// The player's scale mode, which sets the video gravity of the playback layer: 0 `ResizeAspect`, 1 Resize, 2 `ResizeAspectFill`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScaleMode {
    Aspect = 0,
    Stretch = 1,
    AspectFill = 2,
}

/// The scale mode for each movie in the list, by index: {1, 0, 2, 0}.
pub const MOVIE_SCALE_MODE: [ScaleMode; 4] =
    [ScaleMode::Stretch, ScaleMode::Aspect, ScaleMode::AspectFill, ScaleMode::Aspect];

/// The SDL events the loop looks at (everything else is ignored).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntroEvent {
    /// `SDL_QUIT` (0x100).
    Quit,
    /// `SDL_KEYDOWN` (0x300), any key.
    KeyDown,
    /// `SDL_MOUSEBUTTONDOWN` (0x401), any button.
    MouseButtonDown,
}

/// What the sequence needs from the movie player.
pub trait MoviePlayer {
    /// Opens the given movie file, with the scale mode set first.
    fn open(&mut self, path: &std::path::Path, mode: ScaleMode) -> bool;
    /// Whether a player has been opened (an AV player exists).
    fn is_open(&self) -> bool;
    /// Starts playback once the presentation size is known (then [`MoviePlayer::started`] is true). Before that it does nothing.
    fn play(&mut self);
    /// The "playing started" flag, set by Play and cleared by Open and Close.
    fn started(&self) -> bool;
    /// Whether playback is running (rate > 0).
    fn is_playing(&self) -> bool;
    /// Closes the movie.
    fn close(&mut self);
}

/// The result of one turn of the sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntroStep {
    /// Keep pumping.
    Running,
    /// Done; `quit` is the `SDL_QUIT` flag `NCT_NewIntroMovieSequence` returns (then `main` kills
    /// the process).
    Finished { quit: bool },
}

/// `NCT_NewIntroMovieSequence`'s loop state: the movie index (`-0x46c`), the done flag
/// (`-0x478`), the quit flag (`-0x480`), and whether the current movie is open.
pub struct IntroSequence {
    video_dir: std::path::PathBuf,
    index: usize,
    done: bool,
    quit: bool,
    opened: bool,
}

impl IntroSequence {
    pub fn new(video_dir: impl Into<std::path::PathBuf>) -> Self {
        let video_dir = video_dir.into();
        // Linux file systems tell cases apart: take the folder as it is spelled on disk.
        let video_dir = match (video_dir.is_dir(), video_dir.parent(), video_dir.file_name().and_then(|n| n.to_str())) {
            (false, Some(parent), Some(name)) => find_ignoring_case(parent, name).unwrap_or(video_dir),
            _ => video_dir,
        };
        IntroSequence { video_dir, index: 0, done: false, quit: false, opened: false }
    }

    /// The installed file of movie `index`: its listed name or the same name as `.mov` / `.mp4`,
    /// in any case.
    fn movie_file(&self, index: usize) -> Option<std::path::PathBuf> {
        let name = MOVIE_LIST[index];
        let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
        [name.to_string(), format!("{stem}.mov"), format!("{stem}.mp4")]
            .iter()
            .find_map(|n| find_ignoring_case(&self.video_dir, n))
    }

    /// The index of the movie playing (or about to open).
    pub fn index(&self) -> usize {
        self.index
    }

    /// After a movie is closed (skipped or ended), moves to the next index. The sequence is done after index 3.
    fn advance(&mut self) {
        if self.index > 2 {
            self.done = true;
        }
        self.index += 1;
        self.opened = false;
    }

    /// One pass of the original's inner loop: open the movie if it is not open yet, then the
    /// queued events, then Play / end-of-movie. `events` are what `SDL_PeepEvents` returns this turn.
    pub fn step(&mut self, player: &mut dyn MoviePlayer, events: &[IntroEvent]) -> IntroStep {
        if self.done {
            return IntroStep::Finished { quit: self.quit };
        }
        if !self.opened {
            // Unlike the original game, Aspyr.mov is not played, by the owner's decision.
            if self.index == ASPYR_INDEX {
                self.index += 1;
            }
            let file = self.movie_file(self.index);
            if file.is_none() && (self.index + 1..MOVIE_LIST.len()).any(|i| self.movie_file(i).is_some()) {
                self.advance();
                return IntroStep::Running;
            }
            let path = file.unwrap_or_else(|| self.video_dir.join(MOVIE_LIST[self.index]));
            if !player.open(&path, MOVIE_SCALE_MODE[self.index]) {
                // The sequence ends.
                self.done = true;
                return IntroStep::Finished { quit: self.quit };
            }
            if !player.is_open() {
                // The same movie is opened again on the next pass.
                return IntroStep::Running;
            }
            self.opened = true;
        }
        let mut skipped = false;
        for ev in events {
            match ev {
                IntroEvent::Quit => self.quit = true,
                IntroEvent::KeyDown | IntroEvent::MouseButtonDown => {
                    // The original keeps reading the queue after a skip; a second skip in the same
                    // turn finds the player closed (IsOpen false) and does nothing.
                    if (self.index | 1) == 3 && !skipped && player.is_open() {
                        player.close();
                        skipped = true;
                    }
                }
            }
        }
        if self.quit {
            // Closes the player, sets index to 4, and marks the sequence done.
            player.close();
            self.index = 4;
            self.done = true;
            self.opened = false;
            return IntroStep::Finished { quit: true };
        }
        if skipped {
            self.advance();
        } else if !player.started() {
            player.play();
        } else if !player.is_playing() {
            player.close();
            self.advance();
        }
        if self.done { IntroStep::Finished { quit: self.quit } } else { IntroStep::Running }
    }
}

/// The entry `name` of `dir`, compared without regard to ASCII case (the exact name first).
fn find_ignoring_case(dir: &std::path::Path, name: &str) -> Option<std::path::PathBuf> {
    let exact = dir.join(name);
    if exact.exists() {
        return Some(exact);
    }
    std::fs::read_dir(dir).ok()?.flatten().find(|e| e.file_name().eq_ignore_ascii_case(name)).map(|e| e.path())
}

/// This exists only in Avenue: whether the boot plays the intro, from the environment and the
/// command line (see the differences from the original listed in this module).
pub fn intro_enabled(env: impl Fn(&str) -> Option<String>, args: &[String]) -> bool {
    if env("AVENUE_NO_INTRO").is_some() {
        return false;
    }
    // `AVENUE_INTRO=1` forces it in an automated run (to check the playback itself).
    if env("AVENUE_INTRO").is_none() && ["AVENUE_BACKGROUND", "AVENUE_SECONDS"].iter().any(|k| env(k).is_some()) {
        return false;
    }
    let switch = crate::app::pre_init::switch_value(args, "intro");
    switch.and_then(|v| crate::app::prefs::on_off(v.to_ascii_lowercase().as_bytes())) != Some(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    /// A player whose movies last `frames` Play turns after they start.
    #[derive(Default)]
    struct FakePlayer {
        log: Vec<String>,
        open: bool,
        started: bool,
        left: u32,
        fail: Option<&'static str>,
        /// Turns before Play starts (the presentation size not known yet).
        warmup: u32,
        wait: u32,
    }

    impl MoviePlayer for FakePlayer {
        fn open(&mut self, path: &Path, mode: ScaleMode) -> bool {
            let name = path.file_name().unwrap().to_str().unwrap().to_string();
            self.log.push(format!("open {name} {mode:?}"));
            if self.fail == Some(MOVIE_LIST.iter().find(|m| **m == name).unwrap()) {
                return false;
            }
            self.open = true;
            self.started = false;
            self.left = 3;
            self.wait = self.warmup;
            true
        }
        fn is_open(&self) -> bool {
            self.open
        }
        fn play(&mut self) {
            if self.wait > 0 {
                self.wait -= 1;
                return;
            }
            self.started = true;
        }
        fn started(&self) -> bool {
            self.started
        }
        fn is_playing(&self) -> bool {
            self.left > 0
        }
        fn close(&mut self) {
            self.log.push("close".into());
            self.open = false;
            self.started = false;
        }
    }

    fn run(p: &mut FakePlayer, events: impl Fn(usize, usize) -> Vec<IntroEvent>) -> (bool, usize) {
        let mut s = IntroSequence::new(PathBuf::from("/v"));
        for turn in 0..1000 {
            if p.started {
                p.left = p.left.saturating_sub(1);
            }
            if let IntroStep::Finished { quit } = s.step(p, &events(turn, s.index())) {
                return (quit, turn);
            }
        }
        panic!("the sequence never ended");
    }

    /// sMovieList's order and sMovieScaleMode's gravities, minus Aspyr.mov (the owner's
    /// divergence): EA (Resize), Maxis (Aspect), `SC4Intro` (Aspect); each closed when it stops.
    #[test]
    fn plays_ea_maxis_intro_in_order_without_aspyr() {
        let mut p = FakePlayer::default();
        let (quit, _) = run(&mut p, |_, _| vec![]);
        assert!(!quit);
        assert_eq!(
            p.log,
            [
                "open EA_logo.mov Stretch",
                "close",
                "open MaxisLogo.mp4 Aspect",
                "close",
                "open SC4Intro.mov Aspect",
                "close"
            ]
        );
    }

    /// `(index | 1) == 3`: keys and clicks do nothing on the EA and Maxis logos.
    #[test]
    fn logos_cannot_be_skipped() {
        let mut p = FakePlayer::default();
        let mut s = IntroSequence::new("/v");
        s.step(&mut p, &[]); // EA opens, Play
        assert_eq!(s.step(&mut p, &[IntroEvent::KeyDown, IntroEvent::MouseButtonDown]), IntroStep::Running);
        assert_eq!(s.index(), 0);
        assert!(p.is_open());
    }

    /// Any key or mouse button skips SC4Intro.mov (index 3), which ends the sequence.
    #[test]
    fn key_or_click_skips_intro() {
        for ev in [IntroEvent::KeyDown, IntroEvent::MouseButtonDown] {
            let mut p = FakePlayer::default();
            let (quit, _) = run(&mut p, |_, i| if i == 3 { vec![ev] } else { vec![] });
            assert!(!quit);
            assert_eq!(p.log.last().unwrap(), "close");
            assert_eq!(p.log.iter().filter(|l| l.starts_with("open")).count(), 3);
        }
    }

    /// `SDL_QUIT` during any movie: Close, done, and the quit flag returned (main kills the process).
    #[test]
    fn quit_ends_everything() {
        let mut p = FakePlayer::default();
        let (quit, _) = run(&mut p, |turn, _| if turn == 1 { vec![IntroEvent::Quit] } else { vec![] });
        assert!(quit);
        assert_eq!(p.log, ["open EA_logo.mov Stretch", "close"]);
    }

    /// If opening fails, the sequence ends without trying the next movies.
    #[test]
    fn open_failure_ends_sequence() {
        let mut p = FakePlayer { fail: Some("MaxisLogo.mp4"), ..Default::default() };
        let (quit, _) = run(&mut p, |_, _| vec![]);
        assert!(!quit);
        assert_eq!(p.log, ["open EA_logo.mov Stretch", "close", "open MaxisLogo.mp4 Aspect"]);
    }

    /// Play does nothing until the item is ready; the loop keeps calling it and the movie is not
    /// taken as ended meanwhile.
    #[test]
    fn play_is_retried_until_the_movie_starts() {
        let mut p = FakePlayer { warmup: 5, ..Default::default() };
        let (quit, turns) = run(&mut p, |_, _| vec![]);
        assert!(!quit);
        assert_eq!(p.log.len(), 6);
        assert!(turns >= 3 * 5);
    }

    #[test]
    fn missing_movies_are_passed_over_and_other_spellings_found() {
        let root = std::env::temp_dir().join(format!("avenue-intro-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("video")).unwrap();
        std::fs::write(root.join("video/sc4intro.mp4"), b"").unwrap();
        let mut s = IntroSequence::new(root.join("Video"));
        struct Log(Vec<String>);
        impl MoviePlayer for Log {
            fn open(&mut self, path: &Path, _: ScaleMode) -> bool {
                self.0.push(path.file_name().unwrap().to_string_lossy().to_ascii_lowercase());
                path.is_file()
            }
            fn is_open(&self) -> bool {
                true
            }
            fn play(&mut self) {}
            fn started(&self) -> bool {
                false
            }
            fn is_playing(&self) -> bool {
                false
            }
            fn close(&mut self) {}
        }
        let mut p = Log(Vec::new());
        for _ in 0..4 {
            assert_eq!(s.step(&mut p, &[]), IntroStep::Running);
        }
        assert_eq!(s.index(), 3);
        assert_eq!(p.0.len(), 1);
        assert!(p.0[0].starts_with("sc4intro."), "{:?}", p.0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn switches_turn_the_intro_off() {
        let none = |_: &str| None;
        assert!(intro_enabled(none, &["sc4".into(), "-w".into()]));
        assert!(!intro_enabled(none, &["sc4".into(), "-Intro:off".into()]));
        for k in ["AVENUE_NO_INTRO", "AVENUE_BACKGROUND", "AVENUE_SECONDS"] {
            assert!(!intro_enabled(|n: &str| (n == k).then(|| "1".to_string()), &[]));
        }
        let forced = |n: &str| matches!(n, "AVENUE_INTRO" | "AVENUE_SECONDS").then(|| "1".to_string());
        assert!(intro_enabled(forced, &[]));
    }

    /// The `intro` switch is read like every other `name:value` switch: any prefix, quoted
    /// values, and the usual on/off words.
    #[test]
    fn intro_switch_spellings() {
        let enabled = |a: &str| intro_enabled(|_| None, &["sc4".into(), a.into()]);
        for off in ["-intro:off", "/intro:off", "\\intro:off", "-intro:disabled", "-intro:\"off\"", "-INTRO:Off"] {
            assert!(!enabled(off), "{off}");
        }
        for on in ["-intro:on", "-intro:enabled", "-intro:maybe", "-intro"] {
            assert!(enabled(on), "{on}");
        }
    }
}
