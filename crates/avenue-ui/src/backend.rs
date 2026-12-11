//! The seam between the UI layer and whatever draws it.
//!
//! A backend owns a document, a layout and a painter. It is given tree patches, stylesheets and fonts; it gives
//! back pixels, hit-test answers and the places the game must draw into. Nothing above this trait knows which
//! engine is behind it.

use crate::call::UiAction;
use crate::theme::{FontAsset, StyleSheet, ThemeAsset};
use crate::tree::TreePatch;

/// A size in physical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

/// A rectangle in logical pixels (physical pixels divided by the scale), origin at the top left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    #[must_use]
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.width && y < self.y + self.height
    }

    #[must_use]
    pub fn center(&self) -> (f32, f32) {
        (self.x + self.width / 2.0, self.y + self.height / 2.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerButton {
    Primary,
    Secondary,
    Middle,
}

/// One input event, positions in logical pixels. The same events on every platform: the host turns whatever
/// the OS gives it into these.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum UiInput {
    PointerMove {
        x: f32,
        y: f32,
    },
    PointerDown {
        x: f32,
        y: f32,
        button: PointerButton,
    },
    PointerUp {
        x: f32,
        y: f32,
        button: PointerButton,
    },
    /// The pointer left the window.
    PointerLeave,
    Wheel {
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
    },
    /// A trackpad or touch pinch; `scale` is the factor of this step.
    Pinch {
        x: f32,
        y: f32,
        scale: f32,
    },
    /// A two-finger rotation.
    Rotate {
        x: f32,
        y: f32,
        radians: f32,
    },
    /// A two-finger pan: the content under the fingers moves by (`dx`, `dy`) logical pixels.
    Pan {
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
    },
    /// A typed character. Only a focused text field takes it; otherwise it is the game's.
    Char(char),
    /// An editing key. Only a focused text field takes it; otherwise it is the game's.
    Key(UiKey),
}

/// The keys that edit a text field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiKey {
    /// Deletes the selection, or the character before the caret.
    Backspace,
    /// Deletes the selection, or the character after the caret.
    Delete,
    /// Moves the caret one character back.
    Left,
    /// Moves the caret one character forward.
    Right,
    /// Moves the caret to the start.
    Home,
    /// Moves the caret to the end.
    End,
    /// Selects the whole text (Command or Control with A).
    SelectAll,
    /// Clears the field and leaves it.
    Escape,
    /// Leaves the field, keeping its text.
    Enter,
}

impl UiInput {
    /// Where the event happened, when it has a position.
    #[must_use]
    pub fn position(&self) -> Option<(f32, f32)> {
        match *self {
            UiInput::PointerMove { x, y }
            | UiInput::PointerDown { x, y, .. }
            | UiInput::PointerUp { x, y, .. }
            | UiInput::Wheel { x, y, .. }
            | UiInput::Pinch { x, y, .. }
            | UiInput::Rotate { x, y, .. }
            | UiInput::Pan { x, y, .. } => Some((x, y)),
            UiInput::PointerLeave | UiInput::Char(_) | UiInput::Key(_) => None,
        }
    }
}

/// Who an input event belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disposition {
    /// The UI took it: the city must not see it.
    Consumed,
    /// Nothing of the UI is there: it is the city's.
    PassToGame,
}

/// What an input event did.
#[derive(Clone, Debug, PartialEq)]
pub struct InputResult {
    pub disposition: Disposition,
    /// The actions of the element that was clicked.
    pub actions: Vec<UiAction>,
}

impl InputResult {
    #[must_use]
    pub fn pass() -> InputResult {
        InputResult { disposition: Disposition::PassToGame, actions: Vec::new() }
    }

    #[must_use]
    pub fn consumed() -> InputResult {
        InputResult { disposition: Disposition::Consumed, actions: Vec::new() }
    }
}

/// The picture of the UI: RGBA, 8 bits, premultiplied alpha, transparent where the city shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UiLayer {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    /// The area the last paint changed, in physical pixels (`x, y, width, height`): what has to be uploaded.
    pub damage: Option<[u32; 4]>,
}

/// A named place of the layout: an `<av-view>` the game draws into, or an element with a backdrop effect.
#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    pub name: String,
    pub rect: Rect,
}

/// An element as the QA tools see it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QueryNode {
    pub tag: String,
    pub id: String,
    pub class: String,
    pub text: String,
    pub rect: Rect,
    /// The element's actions, one per event, as `event=json`.
    pub actions: Vec<String>,
}

/// The tooltip of the control under the pointer: its `title` text, and where the control is.
#[derive(Clone, Debug, PartialEq)]
pub struct HoverTip {
    pub text: String,
    pub rect: Rect,
}

/// A UI engine.
pub trait UiBackend {
    /// The engine's name, for reports.
    fn name(&self) -> &'static str;
    /// Replaces the fonts. No font of the system is ever used: only these.
    fn set_fonts(&mut self, fonts: &[FontAsset]);
    /// Replaces the stylesheets, given in cascade order.
    fn set_styles(&mut self, sheets: &[StyleSheet]);
    /// Replaces the theme's pictures, which its stylesheets name by path (`url(tex/grain.png)`). Engines that draw
    /// no pictures ignore them.
    fn set_assets(&mut self, _assets: &[ThemeAsset]) {}
    /// Applies the changes of a render to the document.
    fn apply(&mut self, patch: &TreePatch);
    /// Sets the size of the picture and how many physical pixels a logical one takes.
    fn resize(&mut self, size: Size, scale: f32);
    /// Routes an input event: hit-tests it, updates hover and pressed states, collects the actions of a click.
    fn input(&mut self, input: &UiInput) -> InputResult;
    /// Who an event at this point would belong to, without changing any hover or pressed state: what a host's
    /// window system asks before it decides which window gets the event.
    fn hit_test(&mut self, x: f32, y: f32) -> Disposition;
    /// Advances animations by `dt` seconds. True while something is still moving.
    fn tick(&mut self, dt: f32) -> bool;
    /// Whether the picture is out of date.
    fn needs_paint(&self) -> bool;
    /// Lays out and paints into `layer` when the picture is out of date. True when `layer` changed.
    fn paint(&mut self, layer: &mut UiLayer) -> bool;
    /// Where each `<av-view>` ended up.
    fn view_regions(&mut self) -> Vec<Region>;
    /// The elements whose computed style asks for a backdrop effect (`backdrop-filter`), with the effect's text:
    /// the host's compositor blurs the city there.
    fn backdrop_regions(&mut self) -> Vec<Region>;
    /// The elements matching a CSS selector.
    fn query(&mut self, selector: &str) -> Vec<QueryNode>;
    /// The `data-anchor` name and the box of the nearest element, at or above the one at this point, that has one:
    /// what a menu opened by a click there stands level with. Engines without a layout have none.
    fn anchor_at(&mut self, _x: f32, _y: f32) -> Option<(String, Rect)> {
        None
    }
    /// Which character of a text field a press at this point puts the caret before: for the element with `data-field`
    /// at the point, counted in characters of its `data-text` element. None outside a field.
    fn caret_at(&mut self, _x: f32, _y: f32) -> Option<usize> {
        None
    }
    /// Lights or darkens the `data-caret` element (it gets `data-off`), and scrolls its `data-text` line so that it is
    /// in sight. True when the picture changed.
    fn show_caret(&mut self, _on: bool) -> bool {
        false
    }
    /// The tooltip of the hovered control: the `title` of the nearest element, at or above the one under the
    /// pointer, that has one. Engines that track no hover have none.
    fn hover_tip(&mut self) -> Option<HoverTip> {
        None
    }
}
