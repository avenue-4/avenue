//! Neutral render-scope guards. While a scope is alive on the current thread, rule-driven live-view
//! decorations are suppressed so thumbnails, saved images and driver read-backs look like the vanilla game.

use std::cell::Cell;

thread_local! {
    static IN_THUMBNAIL: Cell<bool> = const { Cell::new(false) };
    static IN_READBACK: Cell<bool> = const { Cell::new(false) };
}

/// While alive, this thread renders a thumbnail or saved image. Scopes nest.
pub struct ThumbnailScope {
    prev: bool,
}

impl ThumbnailScope {
    /// Opens a thumbnail scope on the current thread.
    pub fn enter() -> Self {
        Self { prev: IN_THUMBNAIL.with(|c| c.replace(true)) }
    }
}

impl Drop for ThumbnailScope {
    fn drop(&mut self) {
        IN_THUMBNAIL.with(|c| c.set(self.prev));
    }
}

/// Whether a [`ThumbnailScope`] is open on this thread.
pub fn in_thumbnail() -> bool {
    IN_THUMBNAIL.with(Cell::get)
}

/// While alive, the driver is reading a frame back on this thread. Scopes nest.
pub struct ReadbackScope {
    prev: bool,
}

impl ReadbackScope {
    /// Opens a read-back scope on the current thread.
    pub fn enter() -> Self {
        Self { prev: IN_READBACK.with(|c| c.replace(true)) }
    }
}

impl Drop for ReadbackScope {
    fn drop(&mut self) {
        IN_READBACK.with(|c| c.set(self.prev));
    }
}

/// Whether a [`ReadbackScope`] is open on this thread.
pub fn in_readback() -> bool {
    IN_READBACK.with(Cell::get)
}

/// Whether the live view may apply rule-driven decorations: not deterministic, not in a thumbnail, not in a read-back.
pub fn live_view_allows_rules() -> bool {
    !crate::clock::deterministic() && !in_thumbnail() && !in_readback()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Behaviour: scopes nest and restore the previous state on drop.
    /// Why: a nested thumbnail must not end the outer one early.
    #[test]
    fn scopes_nest_and_restore() {
        assert!(!in_thumbnail());
        {
            let _outer = ThumbnailScope::enter();
            {
                let _inner = ThumbnailScope::enter();
                assert!(in_thumbnail());
            }
            assert!(in_thumbnail());
        }
        assert!(!in_thumbnail());
        let _r = ReadbackScope::enter();
        assert!(in_readback());
        assert!(!live_view_allows_rules());
    }
}
