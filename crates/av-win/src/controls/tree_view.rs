//! A tree of text nodes with optional images, connector lines and +/- expand boxes, single or multiple selection, keyboard navigation, scrollbars and drag and drop of the selected nodes.
//! The view keeps every node by ID, the rows currently listed, the selection, the root node, the default font, default text colours (index 3 is the highlight colour) and a next-node ID counter.
//! Layout metrics: row height, widest image, expand box size, icon gutter, gutters, scrollbar thickness, horizontal scroll, the first and last visible row, the row count, how many rows fit (rounded up and down), line colour and thickness, the packed ARGB background colour, and the 11 built-in images.
//! Flags record whether initialisation is done, a recalculation is needed, the selection must be pruned, each scrollbar is wanted, and whether the drop marker sits above the target (insert above).
//! Also holds the offscreen buffer, the blit source and destination rectangles, the two scrollbars, an empty string returned for unknown node IDs, and the list of icon images.
//! Each node stores its ID, the insert-after value it was inserted with, its text, user data, font, four text colours (indices 0 to 3, index 3 the highlight), four images (normal, selected, expanded, expanded selected), and flags for expanded, root, selected, listed as a row, rectangles valid and pending removal.
//! Each node also keeps its box, text and image rectangles from the last paint, its row, parent, child list and child count.
//! Notifications are sent to the notification target as `SendMsg(notificationTarget, code, p1, p2, 0)`, with the code as the message type; see [`notify`]. The drag query is the one exception: it is a direct call to the target's message handler, and the target writes its answer through a pointer (here an `Rc<Cell<bool>>` in [`Message::obj`], see [`drag_query_answer`]).
//! The scrollbars are child controls created through the control manager (IDs 391559879 horizontal, 391559878 vertical). Their value notifications (type 3, value-changed code -2005855325, the scrollbar ID) reach the tree view's message handler, which takes the scroll position from them.
//! The drag window follows the cursor during a drag. The tree view draws the selected rows into a buffer, runs the drag window modally, then reads the drop target from its own selection. The tree view does not use the shared drag-and-drop manager.
//! The built-in images are drawn with the triangle routine in [`span_list`].

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use framework::math::Rect;

use crate::com::{self, WinObject};
use crate::draw::{BufferInterface, FontInterface};
use crate::ids;
use crate::message::Message;
use crate::win::{WinInterface, WinRef, Window};

mod drag;
mod input;
mod layout;
mod nodes;
mod paint;
mod script;
pub mod span_list;

pub use input::last_area_clicked;
pub use script::{ROOT_NAME, ScriptMap, interpret_properties, params, props, script_map, script_map_of};

// ---------------------------------------------------------------------------
// Identifiers and constants
// ---------------------------------------------------------------------------

/// WinCOMDirector ctor: AddCls(988330721, `CreateWinTreeView`).
pub const CLSID_GZWIN_TREE_VIEW: u32 = ids::CLSID_GZWIN_TREE_VIEW;
/// Answers the tree view interface ID (988330706) with this object; other IIDs are handled by the base window's query.
pub const IID_IGZWINTREEVIEW: u32 = ids::IID_IGZWINTREEVIEW;

/// Flag bits for the tree view's flags field.
pub mod tv_flag {
    /// 2: the root node is a row of its own (`FindTreeInfo` lists it,
    /// `DrawNode` draws it); without it the root's children are the top rows.
    pub const SHOW_ROOT: u32 = 0x2;
    /// 4: the image column: `DrawItem` draws node images and the expand box
    /// is centred in a column as wide as the widest image.
    pub const ICONS: u32 = 0x4;
    /// 8: connector lines and +/- boxes (`DrawNode` draws the boxes only with
    /// this flag, so without it there is nothing to click to expand).
    pub const LINES: u32 = 0x8;
    /// 16: ctrl+click adds to / removes from the selection, and
    /// AddSelection(id, false) keeps the other selected nodes.
    pub const MULTI_SELECT: u32 = 0x10;
    /// 32: `Paint` fills the window and the buffer with the background.
    pub const BACKGROUND: u32 = 0x20;
}

/// WinTreeView ctor: `movl $0x2c, 0x200` (ICONS | LINES | BACKGROUND).
pub const DEFAULT_TV_FLAGS: u32 = 44;

/// Values of a `TVNodeInsertInfo`'s insert-after other than a node ID.
pub mod insert_after {
    /// -2: in front of the parent's children (`InsertNode`: `push_front`;
    /// `TransferNode`: before the first child).
    pub const FIRST: i32 = -2;
    /// -3: after the last child.
    pub const LAST: i32 = -3;
    /// -4: before the first child whose text is not less than the new
    /// node's (`std::string` order: memcmp, then length).
    pub const SORT: i32 = -4;
}

/// Which of a node's four images to use.
pub mod icon_idx {
    pub const NORMAL: u32 = 0;
    pub const SELECTED: u32 = 1;
    pub const EXPANDED: u32 = 2;
    pub const EXPANDED_SELECTED: u32 = 3;
}

/// Indices of a node's four text colours.
pub mod text_color_idx {
    /// Text of an unselected node.
    pub const NORMAL: u32 = 0;
    /// Background colour passed with it.
    pub const NORMAL_BACKGROUND: u32 = 1;
    /// Text of a selected node.
    pub const SELECTED: u32 = 2;
    /// Background colour passed with it; default index 3 is also the
    /// highlight colour (Get/SetHighlightColor).
    pub const SELECTED_BACKGROUND: u32 = 3;
}

/// Notifications sent to the notification target as `SendMsg(notificationTarget, code, p1, p2, 0)`, where the code is the message type. Parameters are zero-extended 32-bit values.
pub mod notify {
    /// 0x1AF5A13A `{GetID(), 0, 0}`: the selection changed (`AddSelection`,
    /// `RemoveSelection`, `ClearSelection`, `UpdateSelectionList`).
    pub const SELECTION_CHANGED: u32 = 0x1AF5_A13A;
    /// 0x1AF5A13B `{GetID(), node, 0}`: a node was double-clicked (image or
    /// text) or Enter was pressed on it (once per selected node).
    pub const ACTIVATED: u32 = 0x1AF5_A13B;
    /// 0x1AF5A13C `{GetID(), node, 0}`: a node was expanded.
    pub const EXPANDED: u32 = 0x1AF5_A13C;
    /// 0x1AF5A13D `{GetID(), node, 0}`: a node was collapsed.
    pub const COLLAPSED: u32 = 0x1AF5_A13D;
    /// 0x1AF5A13E `{node, 0, 0}`: right click on a node's image or text.
    pub const RIGHT_CLICK: u32 = 0x1AF5_A13E;
    /// 0x1AF5A13F `{node, 0, 0}`: sent after every left button press on a
    /// node and after a right click on its image or text.
    pub const CLICKED: u32 = 0x1AF5_A13F;
    /// 0x1AF5A140 `{GetID(), &allow, 0}`: asks the target (through its
    /// `DoMessage`, directly) whether the selection may be dragged; the
    /// target sets `allow` and returns true to allow it.
    pub const BEGIN_DRAG: u32 = 0x1AF5_A140;
    /// 0x1AF5A141 `{GetID(), new parent, insert after}`: the dragged nodes
    /// were dropped (the tree view moves nothing itself).
    pub const DROP: u32 = 0x1AF5_A141;
}

/// `CreateHorizontalScrollbar` / `DoMessage`: the horizontal scrollbar's ID
/// (0x1756BAC7).
pub const HSCROLLBAR_ID: u32 = 391_559_879;
/// `CreateVerticalScrollbar` / `DoMessage`: the vertical scrollbar's ID
/// (0x1756BAC6).
pub const VSCROLLBAR_ID: u32 = 391_559_878;
/// `CreateHorizontalScrollbar`: CreateScrollbar(id, 1, 0, 0, 0).
pub const HSCROLLBAR_DIRECTION: i32 = 1;
/// `CreateVerticalScrollbar`: CreateScrollbar(id, 2, 0, 0, 0).
pub const VSCROLLBAR_DIRECTION: i32 = 2;
/// Create*Scrollbar: the thickness when the scrollbar has no image
/// (`movl $0x10, 0x1fc`, then `SetH` / SetW(16)).
pub const DEFAULT_SCROLLBAR_SIZE: u32 = 16;
/// The scrollbar notification the message handler listens for: type 3, p1 0x887113A3, p2 the scrollbar ID.
pub const SCROLLBAR_NOTIFY: u32 = super::slider::NOTIFY_VALUE_CHANGED;

/// `InternalInit`: `WCM()->SystemFont(0x68963C4C)` is the default font.
pub const DEFAULT_FONT_ID: i32 = 1_754_676_300;
/// `InitializeImageList`: WCM DefaultColor(144064364) fills images 2 and 3
/// and is their transparent colour.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
pub const IMAGE_TRANSPARENT_COLOR_ID: i32 = ids::SYSTEM_COLOR_PRIVATE_BUFFER_TRANSPARENT as i32;
/// ctor: `movl $0xb, 0x1d0`: the built-in images are 11 x 11 (and
/// `SetMinMaxBoxSize` clamps to it).
pub const DEFAULT_IMAGE_SIZE: u32 = 11;
/// `InitializeImageList`: MakeFillColor(0, 0, 150) (images 0 and 2).
pub const IMAGE_COLOR_NORMAL: (u8, u8, u8) = (0, 0, 150);
/// `InitializeImageList`: MakeFillColor(220, 0, 0) (images 1 and 3).
pub const IMAGE_COLOR_SELECTED: (u8, u8, u8) = (220, 0, 0);

/// ctor: the colours start as 0xDEADBEEF; `InternalInit` replaces what is
/// still that value.
pub const UNSET_COLOR: u32 = 0xDEAD_BEEF;
/// ctor: row height.
pub const DEFAULT_ROW_HEIGHT: u32 = 16;
/// ctor: expand box size.
pub const DEFAULT_BOX_SIZE: u32 = 9;
/// ctor: icon gutter and both gutters.
pub const DEFAULT_GUTTER: u32 = 3;
/// ctor: line thickness is 1; the line colour starts at 0.
pub const DEFAULT_LINE_THICKNESS: u32 = 1;

/// Buffer lock flags the tree view uses (Lock/Unlock).
pub mod lock {
    /// Fills (backgrounds, highlight, the built-in images, the drag image).
    pub const FILL: u32 = 0x8001;
    /// `DrawLine` (connectors, the - and + of the box).
    pub const LINE: u32 = 0x8004;
    /// `DrawRectangleOutline` (the box).
    pub const RECT: u32 = 0x8008;
    /// Blt (node images).
    pub const BLT: u32 = 0x8010;
}

// ---------------------------------------------------------------------------
// Node data
// ---------------------------------------------------------------------------

/// A node in the tree view.
#[derive(Clone)]
pub(crate) struct TreeNode {
    id: i32,
    /// The value passed as the position in the `InsertNode` call.
    insert_after: i32,
    /// A string.
    text: String,
    user_data: usize,
    /// A font, not reference counted.
    font: Option<Rc<dyn FontInterface>>,
    /// Text colours by text colour index (idx 0, idx 1,
    /// idx 2, idx 3).
    text_colors: [u32; 4],
    /// Image indices by icon index (-1 = none).
    icons: [i32; 4],
    expanded: bool,
    is_root: bool,
    selected: bool,
    /// Whether the last `FindTreeInfo` listed the node as a row.
    listed: bool,
    /// The rects below are valid (`DrawNode` clears them).
    has_box_rect: bool,
    has_text_rect: bool,
    has_icon_rect: bool,
    /// `RemoveNode` deletes it
    flagged: bool,
    /// The expand box, text, and image rects, in buffer coordinates.
    box_rect: Rect,
    text_rect: Rect,
    icon_rect: Rect,
    /// Index of the row, set by `FindTreeInfo`.
    row: u32,
    /// Node ID of the parent (none for the root).
    parent: Option<i32>,
    /// A list of child nodes.
    children: Vec<i32>,
    /// Number of children, kept next to the list.
    child_count: i32,
}

/// The rects `DrawNode` / `DrawItem` recorded for a node during the last paint
/// in the offscreen buffer's coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NodeRects {
    pub expand_box: Option<Rect>,
    pub text: Option<Rect>,
    pub icon: Option<Rect>,
}

/// Node information used when creating a node.
/// Its defaults: user data 0, images -1, no font, text colours for indices 0, 2, 1 and 3 of 0, -1, -1 and 0, flags `0x1_0001` (expanded, visible), an empty child list and an empty text string.
#[derive(Clone)]
pub struct TVNodeInfo {
    /// A string.
    pub text: String,
    pub user_data: usize,
    /// Image indices, by icon index.
    pub icons: [i32; 4],
    pub font: Option<Rc<dyn FontInterface>>,
    /// Text colours, by text colour index.
    pub text_colors: [u32; 4],
    pub expanded: bool,
    /// Filled in by `GetNodeInfo` only.
    pub is_root: bool,
    /// `GetNodeInfo` answers `GetNodeVisible`; `SetNodeInfo` calls
    /// `SetNodeVisible` when set.
    pub visible: bool,
    pub selected: bool,
    /// A list of ints (`GetNodeInfo` only).
    pub children: Vec<i32>,
}

impl Default for TVNodeInfo {
    /// Default values for a new node's information.
    fn default() -> Self {
        TVNodeInfo {
            text: String::new(),
            user_data: 0,
            icons: [-1; 4],
            font: None,
            // Text colours for indices 0, 2, 1 and 3 are 0, -1, -1 and 0.
            text_colors: [0, u32::MAX, u32::MAX, 0],
            expanded: true,
            is_root: false,
            visible: true,
            selected: false,
            children: Vec::new(),
        }
    }
}

/// Insert request: `{int parent, int insertAfter, TV_NodeInfo}`. `InsertNode` reads the parent, the insert-after value, the text, user data, images, font, colours and the expanded flag.
#[derive(Clone)]
pub struct TVNodeInsertInfo {
    pub parent: i32,
    /// A node ID or one of [`insert_after`]
    pub insert_after: i32,
    pub info: TVNodeInfo,
}

/// An icon image: a buffer with its rectangle.
#[derive(Clone, Default)]
pub(crate) struct IconImage {
    buffer: Option<Rc<dyn BufferInterface>>,
    rect: Rect,
}

// ---------------------------------------------------------------------------
// WinTreeView
// ---------------------------------------------------------------------------

/// The WinTreeView data.
pub struct WinTreeView {
    st: RefCell<WinTreeViewState>,
    pub win: Window,
    /// A map from node ID to node.
    nodes: RefCell<BTreeMap<i32, TreeNode>>,
    /// Reference counted.
    default_font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// The rows are drawn into it, then blitted.
    buffer: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// The horizontal and vertical scrollbar windows.
    hscroll: RefCell<Option<WinRef>>,
    vscroll: RefCell<Option<WinRef>>,
    /// A list of `IconImage`.
    images: RefCell<Vec<IconImage>>,
    /// The concrete `this` (the original passes `this` as WinTreeView*
    /// to the drag window).
    self_weak: RefCell<Weak<WinTreeView>>,
}

/// Plain-data state of [`WinTreeView`]: scalar and collection fields kept in one `Send + Sync` value behind a single `RefCell`.
struct WinTreeViewState {
    /// Next node ID (incremented each time one is taken).
    next_id: i32,
    /// Indexed by text colour index; [3] is the highlight colour.
    default_text_colors: [u32; 4],
    /// A list of `TreeNode`s: the rows, top to bottom.
    rows: Vec<i32>,
    /// A list of `TreeNode`s: the selection, in selection order.
    selection: Vec<i32>,
    root: Option<i32>,
    image_size: u32,
    internal_init_done: bool,
    needs_recalc: bool,
    selection_dirty: bool,
    has_hscroll: bool,
    has_vscroll: bool,
    /// Whether the drop goes above the highlighted node.
    drop_above: bool,
    /// Packed ARGB (`SetBackgroundColor` stores the colour converted to packed RGB).
    background_color: u32,
    row_height: u32,
    /// Width of the widest image added.
    icon_width: u32,
    box_size: u32,
    icon_gutter: u32,
    /// The horizontal and vertical gutters.
    gutter_x: u32,
    gutter_y: u32,
    /// Horizontal scroll (the horizontal scrollbar's value).
    scroll_x: i32,
    scrollbar_size: u32,
    tv_flags: u32,
    first_row: u32,
    last_row: u32,
    row_count: u32,
    /// Rows that fit, partial ones included.
    rows_visible: u32,
    /// Whole rows that fit (the page).
    rows_page: u32,
    line_color: u32,
    line_thickness: u32,
    /// The part of the buffer blitted, before the scroll offset.
    src_rect: Rect,
    /// Where it goes in the area drawn to.
    dst_rect: Rect,
}

impl WinTreeViewState {
    /// Values a freshly constructed `WinTreeView` starts with.
    fn new() -> Self {
        Self {
            next_id: 0,
            default_text_colors: [UNSET_COLOR; 4],
            rows: Vec::new(),
            selection: Vec::new(),
            root: None,
            image_size: DEFAULT_IMAGE_SIZE,
            internal_init_done: false,
            needs_recalc: false,
            selection_dirty: false,
            has_hscroll: false,
            has_vscroll: false,
            drop_above: false,
            background_color: UNSET_COLOR,
            row_height: DEFAULT_ROW_HEIGHT,
            icon_width: 0,
            box_size: DEFAULT_BOX_SIZE,
            icon_gutter: DEFAULT_GUTTER,
            gutter_x: DEFAULT_GUTTER,
            gutter_y: DEFAULT_GUTTER,
            scroll_x: 0,
            scrollbar_size: 0,
            tv_flags: DEFAULT_TV_FLAGS,
            first_row: 0,
            last_row: 0,
            row_count: 0,
            rows_visible: 0,
            rows_page: 0,
            line_color: 0,
            line_thickness: DEFAULT_LINE_THICKNESS,
            src_rect: Rect::new(0, 0, 0, 0),
            dst_rect: Rect::new(0, 0, 0, 0),
        }
    }
}

impl WinTreeView {
    /// Reads plain state through a short-lived shared borrow.
    fn rd<R>(&self, f: impl FnOnce(&WinTreeViewState) -> R) -> R {
        f(&self.st.borrow())
    }

    /// Updates plain state through a short-lived exclusive borrow.
    fn upd<R>(&self, f: impl FnOnce(&mut WinTreeViewState) -> R) -> R {
        f(&mut self.st.borrow_mut())
    }

    /// Borrows one collection of the state.
    fn part<T>(&self, f: impl FnOnce(&WinTreeViewState) -> &T) -> std::cell::Ref<'_, T> {
        std::cell::Ref::map(self.st.borrow(), f)
    }

    /// Mutably borrows one collection of the state.
    fn part_mut<T>(&self, f: impl FnOnce(&mut WinTreeViewState) -> &mut T) -> std::cell::RefMut<'_, T> {
        std::cell::RefMut::map(self.st.borrow_mut(), f)
    }
}

/// `WinTreeViewInterface`, in the order of the original's method table.
/// The interface lookup, reference counting and release are the COM plumbing
/// ([`WinInterface::query_interface`], `Rc`).
pub trait WinTreeViewInterface {
    /// Sets or clears the given flag: no-op when unchanged; else "recalculate"
    /// and `InvalidateSelfAndParents`.
    fn set_tv_flag(&self, tv_flag: u32, on: bool);
    /// Returns whether the given flag is set: `(flags & flag) != 0`.
    fn get_tv_flag(&self, tv_flag: u32) -> bool;
    fn set_gutters(&self, x: u32, y: u32);
    fn get_gutters(&self) -> (u32, u32);
    fn set_icon_gutter(&self, gutter: u32);
    fn get_icon_gutter(&self) -> u32;
    /// Sets the line color and thickness: stored only.
    fn set_line_properties(&self, color: u32, thickness: u32);
    fn get_line_properties(&self) -> (u32, u32);
    fn set_row_height(&self, height: u32);
    fn get_row_height(&self) -> u32;
    /// Sets the min/max box size, clamped to the built-in image size (11).
    fn set_min_max_box_size(&self, size: u32);
    fn get_min_max_box_size(&self) -> u32;
    /// Sets the background color; the native value is stored as packed RGB.
    fn set_background_color(&self, native: u32);
    /// Returns the background color, converted back from packed RGB to native.
    fn get_background_color(&self) -> u32;
    /// Sets the highlight color, the default text colour 3; repaints only
    /// when something is selected.
    fn set_highlight_color(&self, color: u32);
    fn get_highlight_color(&self) -> u32;
    /// Adds a default image for handle 0..3, with a buffer and a rect.
    fn add_default_image(&self, handle: u32, buffer: Option<Rc<dyn BufferInterface>>, rect: &Rect) -> bool;
    /// Adds an image: the new image index, -1
    /// without a buffer.
    fn add_image(&self, buffer: Option<Rc<dyn BufferInterface>>, rect: &Rect) -> i32;
    /// Returns the image's buffer, without taking an extra reference, and its rect.
    fn get_image(&self, index: i32) -> Option<(Option<Rc<dyn BufferInterface>>, Rect)>;
    /// Drops the images after the four built-in ones.
    fn clear_image_list(&self);
    /// Inserts a node from the given insert info: the new node's ID or -1.
    fn insert_node_info(&self, info: &TVNodeInsertInfo) -> i32;
    /// Inserts a node with the given parent, insert-after node, text and user data:
    /// images 0..3, the default font and colours, collapsed.
    fn insert_node(&self, parent: i32, insert_after: i32, text: &str, user_data: usize) -> i32;
    /// Inserts a node with the given parent, insert-after node and text, and four images:
    /// the four images given, no user data.
    #[allow(clippy::too_many_arguments)]
    fn insert_node_with_icons(
        &self,
        parent: i32,
        insert_after: i32,
        text: &str,
        normal: i32,
        selected: i32,
        expanded: i32,
        expanded_selected: i32,
    ) -> i32;
    fn transfer_node(&self, node: i32, new_parent: i32, insert_after: i32);
    /// Removes the node and its subtree (the root only loses
    /// its children).
    fn remove_node(&self, node: i32) -> bool;
    /// Removes all nodes by calling `remove_node(0)`.
    fn remove_all_nodes(&self) -> bool;
    fn node_info(&self, node: i32) -> Option<TVNodeInfo>;
    fn set_node_info(&self, node: i32, info: &TVNodeInfo) -> bool;
    /// Returns the node's text, the empty string for an unknown ID.
    fn get_node_text(&self, node: i32) -> String;
    fn set_node_text(&self, node: i32, text: &str) -> bool;
    fn get_node_user_data(&self, node: i32) -> usize;
    fn set_node_user_data(&self, node: i32, user_data: usize) -> bool;
    /// Returns -1 when unknown.
    fn get_node_icon(&self, node: i32, idx: u32) -> i32;
    fn set_node_icon(&self, node: i32, idx: u32, image: i32) -> bool;
    fn set_default_font(&self, font: Option<Rc<dyn FontInterface>>);
    fn get_node_font(&self, node: i32) -> Option<Rc<dyn FontInterface>>;
    /// A null font means the default font.
    fn set_node_font(&self, node: i32, font: Option<Rc<dyn FontInterface>>) -> bool;
    fn get_default_node_text_color(&self, idx: u32) -> u32;
    fn set_default_node_text_color(&self, idx: u32, color: u32);
    fn get_node_text_color(&self, node: i32, idx: u32) -> u32;
    fn set_node_text_color(&self, node: i32, idx: u32, color: u32) -> bool;
    fn get_node_expanded(&self, node: i32) -> bool;
    fn set_node_expanded(&self, node: i32, expanded: bool) -> bool;
    /// Whether the node is a row on screen.
    fn get_node_visible(&self, node: i32) -> bool;
    /// Expands the ancestors and scrolls the
    /// node into view.
    fn set_node_visible(&self, node: i32) -> bool;
    fn get_node_children_count(&self, node: i32) -> i32;
    /// Writes the child IDs from index 0
    /// (false for a null array or an unknown node).
    fn get_node_children(&self, node: i32, out: Option<&mut Vec<i32>>) -> bool;
    fn get_node_selected(&self, node: i32) -> bool;
    /// -1 for the root or an unknown node.
    fn get_node_parent(&self, node: i32) -> i32;
    /// The insert-after value the node was
    /// inserted with (-1 when unknown).
    fn get_node_insert_after(&self, node: i32) -> i32;
    fn get_selection_size(&self) -> usize;
    /// The selected IDs from index 0; true.
    fn get_selection_into(&self, out: &mut Vec<i32>) -> bool;
    /// The first selected ID, -1 without selection.
    fn get_selection(&self) -> i32;
    /// Exclusive (or without the
    /// multi-select flag) clears the other selected nodes first.
    fn add_selection(&self, node: i32, exclusive: bool) -> bool;
    fn remove_selection(&self, node: i32) -> bool;
    fn clear_selection(&self) -> bool;
    fn as_igzwin(&self) -> &dyn WinInterface;
}
framework::interface_id!(dyn WinTreeViewInterface = IID_IGZWINTREEVIEW);

/// The concrete [`WinTreeView`] behind a window, when the window is one.
pub fn as_tree_view(w: &dyn WinInterface) -> Option<&WinTreeView> {
    crate::win_class_as!(w, TreeView)
}

/// The answer slot of a [`notify::BEGIN_DRAG`] query (the `bool*` in p2 of
/// the original): set it to true and return true from `DoMessage` to allow
/// the drag.
pub fn drag_query_answer(m: &Message) -> Option<Rc<Cell<bool>>> {
    if m.msg_type != notify::BEGIN_DRAG {
        return None;
    }
    m.drag_answer()
}

/// Creates a new tree view.
// Registered as a class factory, whose signature returns an `Option`.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn create_tree_view() -> Option<WinObject> {
    Some(WinObject::Win(WinTreeView::new()))
}

/// Registers the class ID 988330721 with [`create_tree_view`], and maps the interface ID 988330706 to the properties interpreter in the vocabulary table.
pub fn register() {
    com::add_cls(CLSID_GZWIN_TREE_VIEW, create_tree_view);
    crate::script_props::register_interpreter(IID_IGZWINTREEVIEW, interpret_properties);
}

// ---------------------------------------------------------------------------
// WinTreeViewDrag
// ---------------------------------------------------------------------------

/// WinTreeViewDrag (0x170 bytes): a bare Window that shows the dragged
/// rows next to the cursor while the drag runs modal.
pub struct WinTreeViewDrag {
    pub win: Window,
    /// The tree view that started the drag.
    tree_view: Weak<WinTreeView>,
    /// A list of `TreeNode`s, the tree view's copy of the selection.
    dragged: Rc<Vec<i32>>,
    /// A buffer with the dragged rows.
    buffer: Option<Rc<dyn BufferInterface>>,
    /// The cursor position into the image, always (0, 0).
    offset: (i32, i32),
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn state_is_send_sync() {
        assert_send_sync::<WinTreeViewState>();
    }

    #[test]
    fn default_state_matches_constructor() {
        let s = WinTreeViewState::new();
        assert_eq!(s.next_id, 0);
        assert_eq!(s.default_text_colors, [UNSET_COLOR; 4]);
        assert_eq!(s.internal_init_done, false);
        assert_eq!(s.needs_recalc, false);
        assert_eq!(s.selection_dirty, false);
        assert_eq!(s.has_hscroll, false);
        assert_eq!(s.has_vscroll, false);
        assert_eq!(s.drop_above, false);
        assert_eq!(s.icon_width, 0);
        assert_eq!(s.scroll_x, 0);
        assert_eq!(s.scrollbar_size, 0);
        assert_eq!(s.first_row, 0);
        assert_eq!(s.last_row, 0);
        assert_eq!(s.row_count, 0);
        assert_eq!(s.rows_visible, 0);
        assert_eq!(s.rows_page, 0);
        assert_eq!(s.line_color, 0);
    }

    #[test]
    fn accessors_round_trip_without_double_borrow() {
        let cell = RefCell::new(WinTreeViewState::new());
        {
            let v = cell.borrow().next_id.clone();
            cell.borrow_mut().next_id = v;
        }
        {
            let v = cell.borrow().rows.clone();
            cell.borrow_mut().rows = v;
        }
        {
            let v = cell.borrow().selection.clone();
            cell.borrow_mut().selection = v;
        }
        {
            let v = cell.borrow().root.clone();
            cell.borrow_mut().root = v;
        }
        {
            let v = cell.borrow().image_size.clone();
            cell.borrow_mut().image_size = v;
        }
        {
            let v = cell.borrow().internal_init_done.clone();
            cell.borrow_mut().internal_init_done = v;
        }
        {
            let v = cell.borrow().needs_recalc.clone();
            cell.borrow_mut().needs_recalc = v;
        }
        {
            let v = cell.borrow().selection_dirty.clone();
            cell.borrow_mut().selection_dirty = v;
        }
        {
            let v = cell.borrow().has_hscroll.clone();
            cell.borrow_mut().has_hscroll = v;
        }
        {
            let v = cell.borrow().has_vscroll.clone();
            cell.borrow_mut().has_vscroll = v;
        }
        {
            let v = cell.borrow().drop_above.clone();
            cell.borrow_mut().drop_above = v;
        }
        {
            let v = cell.borrow().background_color.clone();
            cell.borrow_mut().background_color = v;
        }
        {
            let v = cell.borrow().row_height.clone();
            cell.borrow_mut().row_height = v;
        }
        {
            let v = cell.borrow().icon_width.clone();
            cell.borrow_mut().icon_width = v;
        }
        {
            let v = cell.borrow().box_size.clone();
            cell.borrow_mut().box_size = v;
        }
        {
            let v = cell.borrow().icon_gutter.clone();
            cell.borrow_mut().icon_gutter = v;
        }
        {
            let v = cell.borrow().gutter_x.clone();
            cell.borrow_mut().gutter_x = v;
        }
        {
            let v = cell.borrow().gutter_y.clone();
            cell.borrow_mut().gutter_y = v;
        }
        {
            let v = cell.borrow().scroll_x.clone();
            cell.borrow_mut().scroll_x = v;
        }
        {
            let v = cell.borrow().scrollbar_size.clone();
            cell.borrow_mut().scrollbar_size = v;
        }
        {
            let v = cell.borrow().tv_flags.clone();
            cell.borrow_mut().tv_flags = v;
        }
        {
            let v = cell.borrow().first_row.clone();
            cell.borrow_mut().first_row = v;
        }
        {
            let v = cell.borrow().last_row.clone();
            cell.borrow_mut().last_row = v;
        }
        {
            let v = cell.borrow().row_count.clone();
            cell.borrow_mut().row_count = v;
        }
        {
            let v = cell.borrow().rows_visible.clone();
            cell.borrow_mut().rows_visible = v;
        }
        {
            let v = cell.borrow().rows_page.clone();
            cell.borrow_mut().rows_page = v;
        }
        {
            let v = cell.borrow().line_color.clone();
            cell.borrow_mut().line_color = v;
        }
        {
            let v = cell.borrow().line_thickness.clone();
            cell.borrow_mut().line_thickness = v;
        }
        {
            let v = cell.borrow().src_rect.clone();
            cell.borrow_mut().src_rect = v;
        }
        {
            let v = cell.borrow().dst_rect.clone();
            cell.borrow_mut().dst_rect = v;
        }
        let _shared = (cell.borrow(), cell.borrow());
    }
}
