//! This exists only in Avenue: the window takes text input from the operating system (its input methods, dead keys
//! and composition) only while a text box has the keyboard, either one of the game's own text edits or a field of
//! the HTML HUD.
//!
//! On macOS the window's text input context is also what shows the system's input-source and Caps Lock badge
//! beside the "insertion point": a game window that always took text input shows that badge over the city whenever
//! Caps Lock is pressed. The game thread says whether a text box has the keyboard ([`poll_classic_focus`],
//! [`set_hud_focus`]); the window's thread reads [`wanted`] and turns the window's switch through an
//! [`ImeFocusGate`], only when it changes. Nothing here touches the simulation.

use std::sync::atomic::{AtomicBool, Ordering};

/// A text edit of the game's own UI has the keyboard.
static CLASSIC: AtomicBool = AtomicBool::new(false);
/// A field of the HTML HUD has the keyboard.
static HUD: AtomicBool = AtomicBool::new(false);

/// Whether a text edit of the game's own UI has the keyboard (the game thread, every frame).
pub fn set_classic_focus(on: bool) {
    CLASSIC.store(on, Ordering::Release);
}

/// Whether a field of the HTML HUD has the keyboard (the game thread, every frame).
pub fn set_hud_focus(on: bool) {
    HUD.store(on, Ordering::Release);
}

/// Whether some text box has the keyboard, so the window should take text input.
#[must_use]
pub fn wanted() -> bool {
    CLASSIC.load(Ordering::Acquire) || HUD.load(Ordering::Acquire)
}

/// Reads which window has the keyboard in the game's own UI and notes whether it is a text edit. The game thread
/// calls it once a frame; without a window manager nothing has the keyboard.
pub fn poll_classic_focus() {
    let focus = av_win::services::wm().and_then(|wm| wm.get_focus());
    set_classic_focus(focus.is_some_and(|focus| av_win::controls::text_edit::as_text_edit(&*focus).is_some()));
}

/// The window's text input switch, turned only when the wish changes: a window is made with text input off, and
/// every pass of the window's loop gives the gate what [`wanted`] says.
#[derive(Debug, Default)]
pub struct ImeFocusGate {
    allowed: bool,
}

impl ImeFocusGate {
    /// The gate of a window made with text input off.
    #[must_use]
    pub const fn new() -> ImeFocusGate {
        ImeFocusGate { allowed: false }
    }

    /// Whether the window takes text input now.
    #[must_use]
    pub const fn allowed(&self) -> bool {
        self.allowed
    }

    /// `Some(on)` when the window's text input has to be turned on or off for `text_focus`, `None` when it stays
    /// as it is.
    pub fn update(&mut self, text_focus: bool) -> Option<bool> {
        (text_focus != self.allowed).then(|| {
            self.allowed = text_focus;
            text_focus
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Avenue-only. A new window takes no text input; the switch turns once when a text box takes the keyboard and
    /// once when it lets it go, never on every frame in between.
    #[test]
    fn the_gate_turns_only_on_a_change() {
        let mut gate = ImeFocusGate::new();
        assert!(!gate.allowed());
        assert_eq!(gate.update(false), None, "a new window is already off");
        assert_eq!(gate.update(true), Some(true));
        assert!(gate.allowed());
        assert_eq!(gate.update(true), None);
        assert_eq!(gate.update(true), None);
        assert_eq!(gate.update(false), Some(false));
        assert!(!gate.allowed());
        assert_eq!(gate.update(false), None);
        assert_eq!(ImeFocusGate::default().allowed(), ImeFocusGate::new().allowed());
    }

    /// Avenue-only. Either kind of text box asks for text input: a text edit of the game's own UI or a field of the
    /// HTML HUD; with neither the window takes none.
    #[test]
    fn either_text_box_asks_for_text_input() {
        let mut gate = ImeFocusGate::new();
        set_classic_focus(false);
        set_hud_focus(false);
        assert!(!wanted());
        set_hud_focus(true);
        assert_eq!(gate.update(wanted()), Some(true), "a HUD field");
        set_hud_focus(false);
        set_classic_focus(true);
        assert_eq!(gate.update(wanted()), None, "a game text edit took over: text input stays on");
        set_classic_focus(false);
        assert_eq!(gate.update(wanted()), Some(false), "nothing has the keyboard");
        // Without a window manager (this test's thread) no game text edit has the keyboard.
        set_classic_focus(true);
        poll_classic_focus();
        assert!(!wanted());
    }
}
