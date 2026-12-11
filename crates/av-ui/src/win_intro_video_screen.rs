//! The intro video screen.

use av_iface::msg::{self, MessageId};
use std::cell::RefCell;
use std::rc::{Rc, Weak};

use av_win::Message;
use av_win::win::{WinInterface, WinRef, Window};

/// Type of the message that `resume_movie` posts to the screen itself.
pub const MSG_INTRO_MOVIE_RESUMED: u32 = <msg::IntroMovieResumed as MessageId>::ID;

/// Interface to the movie player window, which is implemented by the platform player outside this screen's module. The trait covers the two calls this screen makes.
pub trait MadCowPlayerWin {
    /// Suspends movie playback.
    fn suspend_movie(&self);
    /// Resumes movie playback. Returns non-zero if the movie resumed.
    fn resume_movie(&self) -> i32;
}

/// The intro video screen window. Its base is the generic window, and it holds the video player.
pub struct WinIntroVideoScreen {
    pub base: Window,
    pub me: Weak<Self>,
    pub player: RefCell<Option<Rc<dyn MadCowPlayerWin>>>,
}

impl WinIntroVideoScreen {
    pub fn new() -> Rc<Self> {
        let rc = Rc::new_cyclic(|me| Self { base: Window::new(), me: me.clone(), player: RefCell::new(None) });
        let w: WinRef = rc.clone();
        Window::attach(&w);
        rc
    }

    /// Forwards the suspend request to the player, if there is one.
    pub fn suspend_movie(&self) {
        if let Some(p) = self.player.borrow().clone() {
            p.suspend_movie();
        }
    }

    /// If the player resumed, posts a message to this screen with its three data fields zeroed. Messages for a window are queued through the window manager (`PostMessageToTarget`) and delivered within the same tick, rather than through a general message-server post.
    pub fn resume_movie(&self) {
        let Some(p) = self.player.borrow().clone() else { return };
        if p.resume_movie() == 0 {
            return;
        }
        let Some(me) = self.me.upgrade() else { return };
        let target: WinRef = me;
        if let Some(wm) = self.base.wm() {
            wm.post_message_to_target(Some(&target), Message::new(MSG_INTRO_MOVIE_RESUMED, 0, 0, 0));
        }
    }
}

impl WinInterface for WinIntroVideoScreen {
    av_win::impl_win_plumbing!(base);
}
