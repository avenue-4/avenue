//! The HTML HUD as a test sees it: elements found by CSS selector, clicks and hovers made with the same synthetic
//! mouse the classic UI gets, and the log of what the HUD asked of the game.
//!
//! The game must be booted with the HUD over it ([`Game::boot_with_ui`], or a test declared with
//! `e2e_hud_test!`). Every click goes through the platform input path: the pointer moves to the centre of the
//! element, then presses and releases, so a click lands exactly where a player's does and nothing in the HUD is
//! called directly.

use av_test::ui::{self, Btn, Op};
use avenue::ui_bridge::{self, CallRecord};
use avenue_ui::QueryNode;

use crate::game::Game;

/// The HUD of a booted game.
pub struct Hud<'g> {
    g: &'g Game,
}

impl Game {
    /// The game's HTML HUD.
    #[must_use]
    pub fn hud(&self) -> Hud<'_> {
        Hud { g: self }
    }
}

impl Hud<'_> {
    /// Whether the HUD is in use in this run (an opted-in test, or a live run that named a theme).
    #[must_use]
    pub fn enabled(&self) -> bool {
        ui_bridge::enabled()
    }

    /// Whether the HUD is up over the current screen.
    #[must_use]
    pub fn is_up(&self) -> bool {
        ui_bridge::status().is_some()
    }

    /// Frames until the HUD is up over the current screen.
    pub fn wait_up(&self, max_frames: u32) -> Result<(), String> {
        self.g.wait_until("the HTML HUD to be up", max_frames, |_| ui_bridge::status().is_some())
    }

    /// The elements matching a CSS selector, rectangles in the screen's logical pixels.
    pub fn query(&self, selector: &str) -> Result<Vec<QueryNode>, String> {
        ui_bridge::query(selector).map_err(|e| self.g.explain(&format!("hud query {selector:?}: {e}")))
    }

    /// How many elements match.
    pub fn count(&self, selector: &str) -> Result<usize, String> {
        Ok(self.query(selector)?.len())
    }

    /// The text of the elements matching the selector, one per element.
    pub fn texts(&self, selector: &str) -> Result<Vec<String>, String> {
        Ok(self.query(selector)?.into_iter().map(|n| n.text).collect())
    }

    /// Frames until something matches the selector.
    pub fn wait_for(&self, selector: &str, max_frames: u32) -> Result<(), String> {
        self.g.wait_until(&format!("the HUD element {selector:?}"), max_frames, |_| {
            ui_bridge::query(selector).is_ok_and(|nodes| nodes.iter().any(visible))
        })
    }

    /// The centre of the first visible element that matches.
    pub fn centre(&self, selector: &str) -> Result<(i32, i32), String> {
        let nodes = self.query(selector)?;
        let Some(node) = nodes.iter().find(|n| visible(n)) else {
            let seen = ui_bridge::query("button, .key, .k, .tag").unwrap_or_default();
            let seen: Vec<String> =
                seen.iter().map(|n| format!("{}.{}[{}]", n.tag, n.class, n.actions.join(","))).collect();
            return self.g.err(format!(
                "no visible HUD element matches {selector:?} ({} hidden); HUD controls: {seen:?}",
                nodes.len()
            ));
        };
        let (x, y) = node.rect.center();
        Ok((x.round() as i32, y.round() as i32))
    }

    /// Moves the pointer onto the element and runs `frames` frames, as a player resting on it.
    pub fn hover(&self, selector: &str, frames: u32) -> Result<(), String> {
        let (x, y) = self.centre(selector)?;
        self.g.note(format!("hud hover {selector} at {x},{y} for {frames} frames"));
        ui::schedule([(0, Op::Move(x, y))])?;
        self.g.settle(frames)
    }

    /// Clicks the element with the synthetic mouse (move, press, release at its centre) and lets the game react.
    pub fn click(&self, selector: &str) -> Result<(), String> {
        let (x, y) = self.centre(selector)?;
        self.g.note(format!("hud click {selector} at {x},{y}"));
        ui::schedule(ui::click_ops(x, y, Btn::Left))?;
        self.g.settle(4)
    }

    /// Clicks the first element the selector matches whose centre no other part of the HUD covers (a tag under the
    /// region's key row is not clickable) and that lies at least `min_y` pixels down the screen.
    pub fn click_clear(&self, selector: &str, min_y: f32) -> Result<(), String> {
        let nodes = self.query(selector)?;
        let Some(node) = nodes.iter().find(|n| visible(n) && n.rect.center().1 >= min_y) else {
            return self.g.err(format!("no visible HUD element matches {selector:?} below y={min_y}"));
        };
        let (x, y) = node.rect.center();
        let (x, y) = (x.round() as i32, y.round() as i32);
        self.g.note(format!("hud click {selector} at {x},{y}"));
        ui::schedule(ui::click_ops(x, y, Btn::Left))?;
        self.g.settle(4)
    }

    /// Clicks the element where the click starts a city load (Play): the load's dialog closers follow the click and
    /// the frames run until the city view is up, as `Game::enter_city_by_click` does.
    pub fn click_to_enter_city(&self, selector: &str) -> Result<(), String> {
        let (x, y) = self.centre(selector)?;
        self.g.note(format!("hud click {selector} at {x},{y} to load a city"));
        self.g.with_load_popups(false, |g| {
            let mut ops = ui::click_ops(x, y, Btn::Left);
            ops.extend(Game::load_dialog_closers().ops());
            ui::schedule(ops)?;
            g.wait_until("the city view after the HUD's click", 600, |g| g.in_city())
        })?;
        self.g.pause();
        self.g.frames(5);
        Ok(())
    }

    /// The calls the HUD made to the game so far, oldest first.
    #[must_use]
    pub fn recent_calls(&self) -> Vec<CallRecord> {
        ui_bridge::recent_calls()
    }

    /// Forgets the calls so far.
    pub fn clear_calls(&self) {
        ui_bridge::clear_calls();
    }

    /// An error naming every call the game had no wiring for since the log was last cleared.
    pub fn assert_all_wired(&self) -> Result<(), String> {
        let unwired: Vec<String> = self
            .recent_calls()
            .into_iter()
            .filter(|c| !c.wired)
            .map(|c| format!("{} over the {}", c.name, c.scene))
            .collect();
        if unwired.is_empty() { Ok(()) } else { self.g.err(format!("the HUD called what is not wired: {unwired:?}")) }
    }
}

/// Whether the element has an area on the screen.
fn visible(node: &QueryNode) -> bool {
    node.rect.width > 0.0 && node.rect.height > 0.0
}
