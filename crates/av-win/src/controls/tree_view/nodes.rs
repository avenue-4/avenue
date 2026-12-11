//! Construction, initialisation, the node tree, node data, selection and
//! the image list of WinTreeView, and its WinTreeViewInterface interface.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use framework::math::Rect;

use super::span_list::draw_triangle;
use super::*;
use crate::draw::{BufferInterface, FontInterface};
use crate::services;
use crate::win::{self, WinInterface, Window};
use framework::cast::*;

impl WinTreeView {
    /// Constructs the tree view with its default state.
    pub fn construct() -> WinTreeView {
        WinTreeView {
            win: Window::new(),
            st: RefCell::new(WinTreeViewState::new()),
            nodes: RefCell::new(BTreeMap::new()),
            default_font: RefCell::new(None),
            // Initial values: `background_color` starts unset, and the row height and icon width
            // get their starting values.
            buffer: RefCell::new(None),
            hscroll: RefCell::new(None),
            vscroll: RefCell::new(None),
            images: RefCell::new(Vec::new()),
            self_weak: RefCell::new(Weak::new()),
        }
    }

    /// `new WinTreeView()` (`CreateWinTreeView`).
    pub fn new() -> Rc<WinTreeView> {
        let rc = win::finish_new(Self::construct());
        *rc.self_weak.borrow_mut() = Rc::downgrade(&rc);
        rc
    }

    // -- node access -------------------------------------------------------

    /// The map lookup every node function starts with.
    pub(super) fn with_node<R>(&self, id: i32, f: impl FnOnce(&TreeNode) -> R) -> Option<R> {
        self.nodes.borrow().get(&id).map(f)
    }

    pub(super) fn with_node_mut<R>(&self, id: i32, f: impl FnOnce(&mut TreeNode) -> R) -> Option<R> {
        self.nodes.borrow_mut().get_mut(&id).map(f)
    }

    pub(super) fn node_exists(&self, id: i32) -> bool {
        self.nodes.borrow().contains_key(&id)
    }

    /// Sends a message to the notification target through the window's send hook, with the given code, p1, p2 and 0.
    /// The window layer drops a target that is not a valid window.
    pub(super) fn notify(&self, code: u32, p1: u64, p2: u64) -> bool {
        match self.win.notification_target() {
            Some(t) => WinInterface::send_msg5(self, &t, code, p1, p2, 0),
            None => false,
        }
    }

    /// The notifications that carry the window ID: `{GetID(), p2, 0}`.
    pub(super) fn notify_id(&self, code: u32, p2: u64) -> bool {
        match self.win.notification_target() {
            Some(t) => {
                let id = WinInterface::get_id(self);
                WinInterface::send_msg5(self, &t, code, u64::from(id), p2, 0)
            }
            None => false,
        }
    }

    /// The expand/collapse notification for `node` after its state changed:
    /// `{GetID(), node, 0}` with 0x1AF5A13C when expanded, else 0x1AF5A13D.
    pub(super) fn notify_expanded(&self, node: i32, expanded: bool) {
        let code = if expanded { notify::EXPANDED } else { notify::COLLAPSED };
        self.notify_id(code, u64::from(node.cast_unsigned()));
    }

    /// The toggle `OnMouseDownL` (box or double click) and `OnKeyDown`
    /// (Enter) share: flip the expanded flag (collapsing deselects the
    /// subtree and marks the selection list for pruning), recalculate,
    /// `InvalidateSelfAndParents`, then the expand/collapse notification.
    pub(super) fn toggle_expanded(&self, node: i32) {
        let Some(was) = self.with_node_mut(node, |n| {
            let was = n.expanded;
            n.expanded = !was;
            was
        }) else {
            return;
        };
        if was {
            self.update_tree_nodes_on_expand_collapse(Some(node), false, true);
            self.upd(|s| s.selection_dirty = true);
        }
        self.upd(|s| s.needs_recalc = true);
        WinInterface::invalidate_self_and_parents(self);
        let now = self.with_node(node, |n| n.expanded).unwrap_or(false);
        self.notify_expanded(node, now);
    }

    // -- initialisation ----------------------------------------------------

    /// Runs once. Colours still at the 0xDEADBEEF sentinel get defaults: background 0xFFFFFFFF; text MakeFillColor(0,0,0), (255,255,255), (255,255,255) and (0,0,0).
    /// The default font is the system font with ID 1754676300, reference-counted. Also sets up the image list, the root node, and a 1 x 1 offscreen buffer from the graphics service.
    /// The buffer is released again if Init(1, 1, 1) fails.
    pub fn internal_init(&self) {
        if self.rd(|s| s.internal_init_done) {
            return;
        }
        self.upd(|s| s.internal_init_done = true);
        if self.rd(|s| s.background_color) == UNSET_COLOR {
            self.upd(|s| s.background_color = u32::MAX);
        }
        let defaults = [(0u8, 0u8, 0u8), (255, 255, 255), (255, 255, 255), (0, 0, 0)];
        for (i, (r, g, b)) in defaults.iter().enumerate() {
            if self.rd(|s| s.default_text_colors[i]) == UNSET_COLOR {
                let c = WinInterface::make_fill_color(self, *r, *g, *b);
                self.upd(|s| s.default_text_colors[i] = c);
            }
        }
        if self.default_font.borrow().is_none() {
            // The original calls WCM() without a null check.
            let f = services::wcm().and_then(|w| w.system_font(DEFAULT_FONT_ID));
            *self.default_font.borrow_mut() = f;
        }
        self.initialize_image_list();
        if self.rd(|s| s.root).is_none() {
            self.create_root_node();
        }
        if self.buffer.borrow().is_some() {
            return;
        }
        let Some(gs) = services::gs() else { return };
        let Some(b) = gs.create_buffer() else { return };
        *self.buffer.borrow_mut() = Some(b.clone());
        if !b.init(1, 1, 1) {
            *self.buffer.borrow_mut() = None;
        }
    }

    /// One built-in image: a `size x size` buffer from `GS()`, filled
    /// with `fill` inside Lock(0x8001); the triangle images first get the
    /// transparent colour and, after the fill, DrawTriangle((0,0),
    /// (size/2,size), (size,0)) in `triangle`. AddDefaultImage(handle, buf,
    /// {0,0,0,0}) through the vtable whether or not Init succeeded, then the
    /// buffer is released.
    fn make_default_image(
        &self,
        gs: &dyn crate::draw::GraphicSystemInterface,
        handle: u32,
        fill: u32,
        triangle: Option<(u32, u32)>,
    ) -> bool {
        let Some(buf) = gs.create_buffer() else { return false };
        let size = self.rd(|s| s.image_size);
        if buf.init(size, size, 1) {
            if let Some((transparent, _)) = triangle {
                buf.set_transparency(transparent);
            }
            if buf.lock(lock::FILL) {
                buf.fill_all(fill, None);
                buf.unlock(lock::FILL);
            }
            if let Some((_, color)) = triangle {
                let s = u64::from(size).to_f32_lossy();
                draw_triangle(&*buf, 0.0, 0.0, 0.5 * s, s, s, 0.0, color);
            }
        }
        WinTreeViewInterface::add_default_image(self, handle, Some(buf), &Rect::new(0, 0, 0, 0));
        true
    }

    /// Requires the graphics service and the window manager.
    /// Fills in the four built-in images that are missing. Images 0 and 1 are squares in MakeFillColor(0,0,150) and MakeFillColor(220,0,0).
    /// Images 2 and 3 are triangles in the same colours, on DefaultColor(144064364), which is also their transparent colour.
    /// Stops at image 3 if its buffer cannot be created.
    pub fn initialize_image_list(&self) {
        let Some(gs) = services::gs() else { return };
        let Some(wcm) = services::wcm() else { return };
        let (r, g, b) = IMAGE_COLOR_NORMAL;
        let normal = WinInterface::make_fill_color(self, r, g, b);
        let (r, g, b) = IMAGE_COLOR_SELECTED;
        let selected = WinInterface::make_fill_color(self, r, g, b);
        let transparent = wcm.default_color(IMAGE_TRANSPARENT_COLOR_ID);
        let missing = |i: usize| {
            let imgs = self.images.borrow();
            imgs.len() <= i || imgs[i].buffer.is_none()
        };
        if missing(0) {
            self.make_default_image(&*gs, 0, normal, None);
        }
        if missing(1) {
            self.make_default_image(&*gs, 1, selected, None);
        }
        if missing(2) {
            self.make_default_image(&*gs, 2, transparent, Some((transparent, normal)));
        }
        if missing(3) {
            self.make_default_image(&*gs, 3, transparent, Some((transparent, selected)));
        }
    }

    /// Runs once. Assigns the next ID and inserts after -3, marks the root as expanded, uses images 0 to 3, and sets the default font (not reference-counted) and colours.
    pub fn create_root_node(&self) {
        if self.rd(|s| s.root).is_some() {
            return;
        }
        let id = self.rd(|s| s.next_id);
        {
            let v = id.wrapping_add(1);
            self.upd(|s| s.next_id = v);
        };
        let node = TreeNode {
            id,
            insert_after: insert_after::LAST,
            text: String::new(),
            user_data: 0,
            font: self.default_font.borrow().clone(),
            text_colors: [
                self.rd(|s| s.default_text_colors[0]),
                self.rd(|s| s.default_text_colors[1]),
                self.rd(|s| s.default_text_colors[2]),
                self.rd(|s| s.default_text_colors[3]),
            ],
            icons: [0, 1, 2, 3],
            expanded: true,
            is_root: true,
            selected: false,
            listed: false,
            has_box_rect: false,
            has_text_rect: false,
            has_icon_rect: false,
            flagged: false,
            box_rect: Rect::default(),
            text_rect: Rect::default(),
            icon_rect: Rect::default(),
            row: 0,
            parent: None,
            children: Vec::new(),
            child_count: 0,
        };
        {
            let v = Some(id);
            self.upd(|s| s.root = v);
        };
        self.nodes.borrow_mut().insert(id, node);
    }

    /// Empties the selection and rows, then deletes every node. The root pointer is left as it is.
    /// Releases the images, the default font, the buffer and both scrollbars, then performs the base window shutdown.
    pub(super) fn shutdown_impl(&self) -> bool {
        self.part_mut(|s| &mut s.selection).clear();
        self.part_mut(|s| &mut s.rows).clear();
        let nodes = std::mem::take(&mut *self.nodes.borrow_mut());
        drop(nodes);
        let imgs = std::mem::take(&mut *self.images.borrow_mut());
        drop(imgs);
        let f = self.default_font.borrow_mut().take();
        drop(f);
        let b = self.buffer.borrow_mut().take();
        drop(b);
        let h = self.hscroll.borrow_mut().take();
        drop(h);
        let v = self.vscroll.borrow_mut().take();
        drop(v);
        crate::win::base::shutdown(self)
    }

    // -- inspection (not in the original interface) -------------------------

    /// The root node's ID, once initialisation has run.
    pub fn root_id(&self) -> Option<i32> {
        self.rd(|s| s.root)
    }

    /// The rows listed, top to bottom.
    pub fn rows(&self) -> Vec<i32> {
        self.part(|s| &s.rows).clone()
    }

    /// The row index of a listed node and whether it is listed.
    pub fn node_row(&self, id: i32) -> Option<(u32, bool)> {
        self.with_node(id, |n| (n.row, n.listed))
    }

    /// The rects the last paint recorded for a node.
    pub fn node_rects(&self, id: i32) -> Option<NodeRects> {
        self.with_node(id, |n| NodeRects {
            expand_box: n.has_box_rect.then_some(n.box_rect),
            text: n.has_text_rect.then_some(n.text_rect),
            icon: n.has_icon_rect.then_some(n.icon_rect),
        })
    }

    /// The selection list as stored (before any pruning).
    pub fn selection_ids(&self) -> Vec<i32> {
        self.part(|s| &s.selection).clone()
    }

    /// The offscreen buffer.
    pub fn offscreen_buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        self.buffer.borrow().clone()
    }

    /// The scrollbar windows.
    pub fn scrollbars(&self) -> (Option<WinRef>, Option<WinRef>) {
        (self.hscroll.borrow().clone(), self.vscroll.borrow().clone())
    }

    /// `(first row, last row, row count, rows visible, rows per page)`
    pub fn row_metrics(&self) -> (u32, u32, u32, u32, u32) {
        (
            self.rd(|s| s.first_row),
            self.rd(|s| s.last_row),
            self.rd(|s| s.row_count),
            self.rd(|s| s.rows_visible),
            self.rd(|s| s.rows_page),
        )
    }

    /// `(widest image, scrollbar thickness, horizontal scroll)`
    pub fn layout_metrics(&self) -> (u32, u32, i32) {
        (self.rd(|s| s.icon_width), self.rd(|s| s.scrollbar_size), self.rd(|s| s.scroll_x))
    }

    /// `(source, destination)` rects of the blit.
    pub fn blit_rects(&self) -> (Rect, Rect) {
        (self.rd(|s| s.src_rect), self.rd(|s| s.dst_rect))
    }

    /// The flags `(recalculate, prune selection, h scrollbar, v scrollbar,
    /// drop above)`.
    pub fn state_flags(&self) -> (bool, bool, bool, bool, bool) {
        (
            self.rd(|s| s.needs_recalc),
            self.rd(|s| s.selection_dirty),
            self.rd(|s| s.has_hscroll),
            self.rd(|s| s.has_vscroll),
            self.rd(|s| s.drop_above),
        )
    }

    /// The next node ID.
    pub fn next_node_id(&self) -> i32 {
        self.rd(|s| s.next_id)
    }

    /// The number of images in the list.
    pub fn image_count(&self) -> usize {
        self.images.borrow().len()
    }

    /// The raw background colour, packed ARGB.
    pub fn background_color_raw(&self) -> u32 {
        self.rd(|s| s.background_color)
    }

    // -- node operations ---------------------------------------------------

    /// Unlinks the children depth first, so each child's subtree is handled before the child itself.
    /// Deselects through the vtable, and flags every node except the root for removal.
    pub(super) fn flag_node_for_removal_recursively(&self, id: i32) {
        let Some(count) = self.with_node(id, |n| n.child_count) else { return };
        if count != 0 {
            loop {
                let first = self.with_node(id, |n| n.children.first().copied()).flatten();
                let Some(child) = first else { break };
                self.flag_node_for_removal_recursively(child);
                let more = self
                    .with_node_mut(id, |n| {
                        if let Some(p) = n.children.iter().position(|c| *c == child) {
                            n.children.remove(p);
                        }
                        n.child_count -= 1;
                        !n.children.is_empty()
                    })
                    .unwrap_or(false);
                if !more {
                    break;
                }
            }
        }
        let Some((selected, is_root)) = self.with_node(id, |n| (n.selected, n.is_root)) else { return };
        if selected {
            WinTreeViewInterface::remove_selection(self, id);
        }
        if is_root {
            return;
        }
        self.with_node_mut(id, |n| n.flagged = true);
    }

    /// With both flags false, the node is deselected by clearing only its selected flag. The selection vector is pruned later by `update_selection_list`.
    /// Children are visited with `(a, false)`.
    pub(super) fn update_tree_nodes_on_expand_collapse(&self, node: Option<i32>, a: bool, b: bool) {
        let Some(id) = node else { return };
        let Some(children) = self.with_node_mut(id, |n| {
            if !a && !b {
                n.selected = false;
            }
            n.children.clone()
        }) else {
            return;
        };
        for c in children {
            self.update_tree_nodes_on_expand_collapse(Some(c), a, false);
        }
    }

    /// Drops selection entries whose node is no longer selected.
    /// If any entries were dropped, fires the selection-changed notification without repainting.
    pub(super) fn update_selection_list(&self) {
        if self.part(|s| &s.selection).is_empty() {
            return;
        }
        let mut changed = false;
        let mut i = 0;
        loop {
            let id = { self.part(|s| &s.selection).get(i).copied() };
            let Some(id) = id else { break };
            // A node that is gone reads as not selected.
            let selected = self.with_node(id, |n| n.selected).unwrap_or(false);
            if selected {
                i += 1;
            } else {
                self.part_mut(|s| &mut s.selection).remove(i);
                changed = true;
            }
        }
        if !changed {
            return;
        }
        self.notify_id(notify::SELECTION_CHANGED, 0);
    }
}

impl WinTreeViewInterface for WinTreeView {
    fn set_tv_flag(&self, tv_flag: u32, on: bool) {
        let v = self.rd(|s| s.tv_flags);
        let nv = if on {
            if v & tv_flag != 0 {
                return;
            }
            v | tv_flag
        } else {
            if v & tv_flag == 0 {
                return;
            }
            v & !tv_flag
        };
        self.upd(|s| s.tv_flags = nv);
        self.upd(|s| s.needs_recalc = true);
        WinInterface::invalidate_self_and_parents(self);
    }

    fn get_tv_flag(&self, tv_flag: u32) -> bool {
        self.rd(|s| s.tv_flags) & tv_flag != 0
    }

    fn set_gutters(&self, x: u32, y: u32) {
        if self.rd(|s| s.gutter_x) == x && self.rd(|s| s.gutter_y) == y {
            return;
        }
        self.upd(|s| s.gutter_x = x);
        self.upd(|s| s.gutter_y = y);
        self.upd(|s| s.needs_recalc = true);
        WinInterface::invalidate_self_and_parents(self);
    }

    fn get_gutters(&self) -> (u32, u32) {
        (self.rd(|s| s.gutter_x), self.rd(|s| s.gutter_y))
    }

    fn set_icon_gutter(&self, gutter: u32) {
        if self.rd(|s| s.icon_gutter) == gutter {
            return;
        }
        self.upd(|s| s.icon_gutter = gutter);
        self.upd(|s| s.needs_recalc = true);
        WinInterface::invalidate_self_and_parents(self);
    }

    fn get_icon_gutter(&self) -> u32 {
        self.rd(|s| s.icon_gutter)
    }

    fn set_line_properties(&self, color: u32, thickness: u32) {
        self.upd(|s| s.line_color = color);
        self.upd(|s| s.line_thickness = thickness);
    }

    fn get_line_properties(&self) -> (u32, u32) {
        (self.rd(|s| s.line_color), self.rd(|s| s.line_thickness))
    }

    fn set_row_height(&self, height: u32) {
        if self.rd(|s| s.row_height) == height {
            return;
        }
        self.upd(|s| s.row_height = height);
        self.upd(|s| s.needs_recalc = true);
        WinInterface::invalidate_self_and_parents(self);
    }

    fn get_row_height(&self) -> u32 {
        self.rd(|s| s.row_height)
    }

    fn set_min_max_box_size(&self, size: u32) {
        // Takes the unsigned minimum of `size` and `image_size`.
        let max = self.rd(|s| s.image_size);
        let v = if max < size { max } else { size };
        if self.rd(|s| s.box_size) == v {
            return;
        }
        self.upd(|s| s.box_size = v);
        self.upd(|s| s.needs_recalc = true);
        WinInterface::invalidate_self_and_parents(self);
    }

    fn get_min_max_box_size(&self) -> u32 {
        self.rd(|s| s.box_size)
    }

    fn set_background_color(&self, native: u32) {
        // Passes the native colour through to the packed-RGB conversion unchanged.
        let packed = WinInterface::convert_native_to_packed_rgb(self, native);
        if self.rd(|s| s.background_color) == packed {
            return;
        }
        self.upd(|s| s.background_color = packed);
        self.upd(|s| s.needs_recalc = true);
        WinInterface::invalidate_self_and_parents(self);
    }

    fn get_background_color(&self) -> u32 {
        WinInterface::convert_packed_rgb_to_native(self, self.rd(|s| s.background_color))
    }

    fn set_highlight_color(&self, color: u32) {
        if self.rd(|s| s.default_text_colors[3]) == color {
            return;
        }
        self.upd(|s| s.default_text_colors[3] = color);
        if self.part(|s| &s.selection).is_empty() {
            return;
        }
        self.upd(|s| s.needs_recalc = true);
        WinInterface::invalidate_self_and_parents(self);
    }

    fn get_highlight_color(&self) -> u32 {
        self.rd(|s| s.default_text_colors[3])
    }

    fn add_default_image(&self, handle: u32, buffer: Option<Rc<dyn BufferInterface>>, rect: &Rect) -> bool {
        if handle > 3 {
            return false;
        }
        let h = handle as usize;
        {
            let mut imgs = self.images.borrow_mut();
            if imgs.len() <= h {
                imgs.resize(h + 1, IconImage::default());
            }
            // AddRef the new buffer, Release the old one, then store both.
            imgs[h].buffer = buffer.clone();
            imgs[h].rect = *rect;
        }
        if let Some(b) = &buffer {
            let r = self.images.borrow()[h].rect;
            if r.right <= r.left || r.bottom <= r.top {
                let (w, ht) = (b.width(), b.height());
                self.images.borrow_mut()[h].rect = Rect::new(0, 0, w.cast_signed(), ht.cast_signed());
            }
        }
        let r = self.images.borrow()[h].rect;
        let w = r.right.wrapping_sub(r.left).cast_unsigned();
        if w > self.rd(|s| s.icon_width) {
            self.upd(|s| s.icon_width = w);
        }
        let ht = r.bottom.wrapping_sub(r.top).cast_unsigned();
        if ht <= self.rd(|s| s.row_height) {
            return true;
        }
        {
            let v = ht.wrapping_add(2);
            self.upd(|s| s.row_height = v);
        };
        true
    }

    fn add_image(&self, buffer: Option<Rc<dyn BufferInterface>>, rect: &Rect) -> i32 {
        let Some(b) = buffer else { return -1 };
        let mut r = *rect;
        if r.right <= r.left || r.bottom <= r.top {
            let w = b.width();
            let h = b.height();
            r = Rect::new(0, 0, w.cast_signed(), h.cast_signed());
        }
        let w = r.right.wrapping_sub(r.left).cast_unsigned();
        if w > self.rd(|s| s.icon_width) {
            self.upd(|s| s.icon_width = w);
        }
        let h = r.bottom.wrapping_sub(r.top).cast_unsigned();
        if h > self.rd(|s| s.row_height) {
            {
                let v = h.wrapping_add(2);
                self.upd(|s| s.row_height = v);
            };
        }
        let mut imgs = self.images.borrow_mut();
        imgs.push(IconImage { buffer: Some(b), rect: r });
        (imgs.len().trunc::<u32>()).wrapping_sub(1).cast_signed()
    }

    fn get_image(&self, index: i32) -> Option<(Option<Rc<dyn BufferInterface>>, Rect)> {
        let imgs = self.images.borrow();
        // `cmpl %esi, %eax; jbe`: unsigned, so a negative index fails.
        if imgs.len().trunc::<u32>() <= index.cast_unsigned() {
            return None;
        }
        let img = &imgs[index.cast_unsigned() as usize];
        Some((img.buffer.clone(), img.rect))
    }

    fn clear_image_list(&self) {
        let len = self.images.borrow().len().trunc::<u32>();
        if len < 5 {
            return;
        }
        let mut imgs = self.images.borrow_mut();
        for img in imgs.iter_mut().skip(4) {
            img.buffer = None;
        }
        imgs.truncate(4);
    }

    fn insert_node_info(&self, info: &TVNodeInsertInfo) -> i32 {
        if !self.rd(|s| s.internal_init_done) {
            self.internal_init();
        }
        if self.nodes.borrow().is_empty() {
            return -1;
        }
        let parent = info.parent;
        if !self.node_exists(parent) {
            return -1;
        }
        // The node is built (and its ID taken) before the insert-after node
        // is looked up; a failed lookup returns -1 and leaks the node.
        let id = self.rd(|s| s.next_id);
        {
            let v = id.wrapping_add(1);
            self.upd(|s| s.next_id = v);
        };
        let font = match &info.info.font {
            Some(f) => Some(f.clone()),
            None => self.default_font.borrow().clone(),
        };
        // CharHeight(0, 0) is called twice when it grows the row height.
        if let Some(f) = &font {
            let rh = self.rd(|s| s.row_height);
            if rh < f.char_height(&[]).cast_unsigned() {
                {
                    let v = f.char_height(&[]).cast_unsigned();
                    self.upd(|s| s.row_height = v);
                };
            }
        }
        let node = TreeNode {
            id,
            insert_after: info.insert_after,
            text: info.info.text.clone(),
            user_data: info.info.user_data,
            font,
            text_colors: info.info.text_colors,
            icons: info.info.icons,
            expanded: info.info.expanded,
            is_root: false,
            selected: false,
            listed: false,
            has_box_rect: false,
            has_text_rect: false,
            has_icon_rect: false,
            flagged: false,
            box_rect: Rect::default(),
            text_rect: Rect::default(),
            icon_rect: Rect::default(),
            row: 0,
            parent: Some(parent),
            children: Vec::new(),
            child_count: 0,
        };
        let position = {
            let nodes = self.nodes.borrow();
            let children = &nodes[&parent].children;
            match info.insert_after {
                insert_after::FIRST => Some(0),
                insert_after::LAST => None,
                insert_after::SORT => {
                    let new_text = node.text.as_bytes();
                    children.iter().position(|c| nodes.get(c).is_some_and(|n| n.text.as_bytes() >= new_text))
                }
                after => {
                    if !nodes.contains_key(&after) {
                        return -1;
                    }
                    // Inserted in front of the node named by insert-after
                    // (list::insert at the found position), at the end when
                    // it is not a child of the parent.
                    children.iter().position(|c| *c == after)
                }
            }
        };
        {
            let mut nodes = self.nodes.borrow_mut();
            let p = nodes.get_mut(&parent).expect("parent checked above");
            match position {
                Some(i) => p.children.insert(i, id),
                None => p.children.push(id),
            }
            p.child_count += 1;
        }
        self.upd(|s| s.needs_recalc = true);
        WinInterface::invalidate_self_and_parents(self);
        self.nodes.borrow_mut().insert(id, node);
        id
    }

    fn insert_node(&self, parent: i32, insert_after: i32, text: &str, user_data: usize) -> i32 {
        if !self.rd(|s| s.internal_init_done) {
            self.internal_init();
        }
        let mut info = TVNodeInsertInfo { parent, insert_after, info: TVNodeInfo::default() };
        info.info.text = text.to_string();
        info.info.user_data = user_data;
        info.info.expanded = false;
        // Assigns the four built-in icon indices 0, 1, 2 and 3 in one step.
        info.info.icons = [0, 1, 2, 3];
        info.info.font = self.default_font.borrow().clone();
        info.info.text_colors = [
            self.rd(|s| s.default_text_colors[0]),
            self.rd(|s| s.default_text_colors[1]),
            self.rd(|s| s.default_text_colors[2]),
            self.rd(|s| s.default_text_colors[3]),
        ];
        WinTreeViewInterface::insert_node_info(self, &info)
    }

    fn insert_node_with_icons(
        &self,
        parent: i32,
        insert_after: i32,
        text: &str,
        normal: i32,
        selected: i32,
        expanded: i32,
        expanded_selected: i32,
    ) -> i32 {
        if !self.rd(|s| s.internal_init_done) {
            self.internal_init();
        }
        let mut info = TVNodeInsertInfo { parent, insert_after, info: TVNodeInfo::default() };
        info.info.text = text.to_string();
        info.info.user_data = 0;
        info.info.expanded = false;
        info.info.icons = [normal, selected, expanded, expanded_selected];
        info.info.font = self.default_font.borrow().clone();
        info.info.text_colors = [
            self.rd(|s| s.default_text_colors[0]),
            self.rd(|s| s.default_text_colors[1]),
            self.rd(|s| s.default_text_colors[2]),
            self.rd(|s| s.default_text_colors[3]),
        ];
        WinTreeViewInterface::insert_node_info(self, &info)
    }

    fn transfer_node(&self, node: i32, new_parent: i32, insert_after: i32) {
        if self.nodes.borrow().is_empty() {
            return;
        }
        if !self.node_exists(node) || !self.node_exists(new_parent) {
            return;
        }
        let Some(Some(old_parent)) = self.with_node(node, |n| n.parent) else { return };
        {
            let mut nodes = self.nodes.borrow_mut();
            let Some(src_index) = nodes.get(&old_parent).and_then(|p| p.children.iter().position(|c| *c == node))
            else {
                // The original splices from end() here (UB); the node is
                // always in its parent's list, so this does not happen.
                return;
            };
            let dest_len = nodes[&new_parent].children.len();
            let pos = if insert_after == insert_after::LAST {
                dest_len
            } else if insert_after != insert_after::FIRST && insert_after > 0 {
                // The position after the named child; when it is not a child,
                // end()->next, i.e. the front.
                match nodes[&new_parent].children.iter().position(|c| *c == insert_after) {
                    Some(i) => i + 1,
                    None => 0,
                }
            } else {
                0
            };
            if old_parent == new_parent {
                // list::splice within one list: nothing when the position is
                // the node itself or the one after it.
                if pos != src_index && pos != src_index + 1 {
                    let ch = &mut nodes.get_mut(&new_parent).expect("checked").children;
                    let v = ch.remove(src_index);
                    let at = if pos > src_index { pos - 1 } else { pos };
                    ch.insert(at, v);
                }
            } else {
                let v = nodes.get_mut(&old_parent).expect("checked").children.remove(src_index);
                nodes.get_mut(&new_parent).expect("checked").children.insert(pos, v);
            }
            nodes.get_mut(&old_parent).expect("checked").child_count -= 1;
            nodes.get_mut(&new_parent).expect("checked").child_count += 1;
            nodes.get_mut(&node).expect("checked").parent = Some(new_parent);
        }
        self.upd(|s| s.needs_recalc = true);
        WinInterface::invalidate_self_and_parents(self);
    }

    fn remove_node(&self, id: i32) -> bool {
        let Some(parent) = self.with_node(id, |n| n.parent) else { return false };
        if let Some(p) = parent {
            // The node is unlinked from its parent's list by ID.
            self.with_node_mut(p, |pn| {
                if let Some(i) = pn.children.iter().position(|c| *c == id) {
                    pn.children.remove(i);
                    pn.child_count -= 1;
                }
            });
        }
        self.flag_node_for_removal_recursively(id);
        self.nodes.borrow_mut().retain(|_, n| !n.flagged);
        self.upd(|s| s.needs_recalc = true);
        WinInterface::invalidate_self_and_parents(self);
        true
    }

    fn remove_all_nodes(&self) -> bool {
        WinTreeViewInterface::remove_node(self, 0)
    }

    fn node_info(&self, id: i32) -> Option<TVNodeInfo> {
        let (expanded, is_root, selected) = self.with_node(id, |n| (n.expanded, n.is_root, n.selected))?;
        let mut info = TVNodeInfo {
            expanded,
            is_root,
            selected,
            visible: WinTreeViewInterface::get_node_visible(self, id),
            ..TVNodeInfo::default()
        };
        let n = self.nodes.borrow().get(&id).cloned();
        let Some(n) = n else { return Some(info) };
        info.icons = n.icons;
        info.font = n.font.clone();
        info.text = n.text.clone();
        info.user_data = n.user_data;
        info.text_colors = n.text_colors;
        info.children.clear();
        info.children.extend(n.children.iter().copied());
        Some(info)
    }

    fn set_node_info(&self, id: i32, info: &TVNodeInfo) -> bool {
        let Some(expanded) = self.with_node(id, |n| n.expanded) else { return false };
        if info.expanded != expanded {
            self.with_node_mut(id, |n| n.expanded = info.expanded);
            self.notify_expanded(id, info.expanded);
        }
        if info.visible {
            WinTreeViewInterface::set_node_visible(self, id);
        }
        let selected = self.with_node(id, |n| n.selected).unwrap_or(false);
        if info.selected != selected {
            if info.selected {
                WinTreeViewInterface::add_selection(self, id, false);
            } else {
                WinTreeViewInterface::remove_selection(self, id);
            }
        }
        self.with_node_mut(id, |n| n.icons = info.icons);
        WinTreeViewInterface::set_node_font(self, id, info.font.clone());
        self.with_node_mut(id, |n| {
            n.text = info.text.clone();
            n.user_data = info.user_data;
            n.text_colors = info.text_colors;
        });
        self.upd(|s| s.needs_recalc = true);
        WinInterface::invalidate_self_and_parents(self);
        true
    }

    fn get_node_text(&self, id: i32) -> String {
        // The empty string returned for an unknown ID.
        self.with_node(id, |n| n.text.clone()).unwrap_or_default()
    }

    fn set_node_text(&self, id: i32, text: &str) -> bool {
        if self.with_node_mut(id, |n| n.text = text.to_string()).is_none() {
            return false;
        }
        self.upd(|s| s.needs_recalc = true);
        WinInterface::invalidate_self_and_parents(self);
        true
    }

    fn get_node_user_data(&self, id: i32) -> usize {
        self.with_node(id, |n| n.user_data).unwrap_or(0)
    }

    fn set_node_user_data(&self, id: i32, user_data: usize) -> bool {
        self.with_node_mut(id, |n| n.user_data = user_data).is_some()
    }

    fn get_node_icon(&self, id: i32, idx: u32) -> i32 {
        self.with_node(id, |n| if idx <= 3 { n.icons[idx as usize] } else { -1 }).unwrap_or(-1)
    }

    fn set_node_icon(&self, id: i32, idx: u32, image: i32) -> bool {
        if !self.node_exists(id) || idx > 3 {
            return false;
        }
        self.with_node_mut(id, |n| n.icons[idx as usize] = image);
        self.upd(|s| s.needs_recalc = true);
        WinInterface::invalidate_self_and_parents(self);
        true
    }

    fn set_default_font(&self, font: Option<Rc<dyn FontInterface>>) {
        let same = match (&*self.default_font.borrow(), &font) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        *self.default_font.borrow_mut() = font;
    }

    fn get_node_font(&self, id: i32) -> Option<Rc<dyn FontInterface>> {
        self.with_node(id, |n| n.font.clone()).flatten()
    }

    fn set_node_font(&self, id: i32, font: Option<Rc<dyn FontInterface>>) -> bool {
        if !self.node_exists(id) {
            return false;
        }
        let font = match font {
            Some(f) => Some(f),
            None => self.default_font.borrow().clone(),
        };
        let same = self
            .with_node(id, |n| match (&n.font, &font) {
                (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            })
            .unwrap_or(false);
        if same {
            return true;
        }
        self.with_node_mut(id, |n| n.font = font.clone());
        // Queries `CharHeight` on the font actually stored, not the argument. The call is skipped when no font is set.
        if let Some(f) = &font {
            let rh = self.rd(|s| s.row_height);
            if rh < f.char_height(&[]).cast_unsigned() {
                {
                    let v = f.char_height(&[]).cast_unsigned();
                    self.upd(|s| s.row_height = v);
                };
            }
        }
        self.upd(|s| s.needs_recalc = true);
        WinInterface::invalidate_self_and_parents(self);
        true
    }

    fn get_default_node_text_color(&self, idx: u32) -> u32 {
        if idx <= 3 { self.rd(|s| s.default_text_colors[idx as usize]) } else { 0 }
    }

    fn set_default_node_text_color(&self, idx: u32, color: u32) {
        if idx <= 3 {
            self.upd(|s| s.default_text_colors[idx as usize] = color);
        }
    }

    fn get_node_text_color(&self, id: i32, idx: u32) -> u32 {
        self.with_node(id, |n| if idx <= 3 { n.text_colors[idx as usize] } else { 0 }).unwrap_or(0)
    }

    fn set_node_text_color(&self, id: i32, idx: u32, color: u32) -> bool {
        if !self.node_exists(id) || idx > 3 {
            return false;
        }
        self.with_node_mut(id, |n| n.text_colors[idx as usize] = color);
        self.upd(|s| s.needs_recalc = true);
        WinInterface::invalidate_self_and_parents(self);
        true
    }

    fn get_node_expanded(&self, id: i32) -> bool {
        self.with_node(id, |n| n.expanded).unwrap_or(false)
    }

    fn set_node_expanded(&self, id: i32, expanded: bool) -> bool {
        let Some(cur) = self.with_node(id, |n| n.expanded) else { return false };
        if cur == expanded {
            return true;
        }
        self.with_node_mut(id, |n| n.expanded = expanded);
        self.upd(|s| s.needs_recalc = true);
        WinInterface::invalidate_self_and_parents(self);
        let now = self.with_node(id, |n| n.expanded).unwrap_or(false);
        self.notify_expanded(id, now);
        true
    }

    fn get_node_visible(&self, id: i32) -> bool {
        if !self.node_exists(id) {
            return false;
        }
        if self.rd(|s| s.needs_recalc) {
            self.recalculate_all();
        }
        let Some((listed, row)) = self.with_node(id, |n| (n.listed, n.row)) else { return false };
        let first = self.rd(|s| s.first_row);
        listed && row >= first && row < self.rd(|s| s.rows_page).wrapping_add(first)
    }

    fn set_node_visible(&self, id: i32) -> bool {
        if !self.node_exists(id) {
            return false;
        }
        if self.rd(|s| s.needs_recalc) {
            self.recalculate_all();
        }
        let listed = self.with_node(id, |n| n.listed).unwrap_or(false);
        if !listed {
            // Expand every collapsed ancestor (each notifies; no repaint is
            // requested here), then recalculate.
            let mut cur = self.with_node(id, |n| n.parent).flatten();
            while let Some(p) = cur {
                let Some((expanded, next)) = self.with_node(p, |n| (n.expanded, n.parent)) else { break };
                if !expanded {
                    self.with_node_mut(p, |n| n.expanded = true);
                    self.notify_id(notify::EXPANDED, u64::from(p.cast_unsigned()));
                }
                cur = next;
            }
            self.recalculate_all();
            if !self.with_node(id, |n| n.listed).unwrap_or(false) {
                return false;
            }
        }
        let row = self.with_node(id, |n| n.row).unwrap_or(0);
        let first = self.rd(|s| s.first_row);
        let vsb = self.vscroll.borrow().clone();
        if row < first {
            if let Some(sb) = vsb.as_ref().and_then(|w| super::super::scrollbar::as_scrollbar(&**w)) {
                super::super::scrollbar::WinScrollbarInterface::set_value(sb, row.cast_signed());
            }
            return true;
        }
        let page = self.rd(|s| s.rows_page);
        if row < first.wrapping_add(page) {
            return true;
        }
        if let Some(sb) = vsb.as_ref().and_then(|w| super::super::scrollbar::as_scrollbar(&**w)) {
            super::super::scrollbar::WinScrollbarInterface::set_value(
                sb,
                row.wrapping_add(1).wrapping_sub(page).cast_signed(),
            );
        }
        true
    }

    fn get_node_children_count(&self, id: i32) -> i32 {
        self.with_node(id, |n| n.child_count).unwrap_or(0)
    }

    fn get_node_children(&self, id: i32, out: Option<&mut Vec<i32>>) -> bool {
        let Some(out) = out else { return false };
        let Some(children) = self.with_node(id, |n| n.children.clone()) else { return false };
        out.clear();
        out.extend(children);
        true
    }

    fn get_node_selected(&self, id: i32) -> bool {
        self.with_node(id, |n| n.selected).unwrap_or(false)
    }

    fn get_node_parent(&self, id: i32) -> i32 {
        match self.with_node(id, |n| n.parent) {
            Some(Some(p)) => self.with_node(p, |n| n.id).unwrap_or(-1),
            _ => -1,
        }
    }

    fn get_node_insert_after(&self, id: i32) -> i32 {
        self.with_node(id, |n| n.insert_after).unwrap_or(-1)
    }

    fn get_selection_size(&self) -> usize {
        self.part(|s| &s.selection).len()
    }

    fn get_selection_into(&self, out: &mut Vec<i32>) -> bool {
        out.clear();
        let sel = self.part(|s| &s.selection).clone();
        for id in sel {
            out.push(self.with_node(id, |n| n.id).unwrap_or(id));
        }
        true
    }

    fn get_selection(&self) -> i32 {
        let first = self.part(|s| &s.selection).first().copied();
        match first {
            Some(id) => self.with_node(id, |n| n.id).unwrap_or(id),
            None => -1,
        }
    }

    fn add_selection(&self, id: i32, exclusive: bool) -> bool {
        let Some(selected) = self.with_node(id, |n| n.selected) else { return false };
        let count = self.part(|s| &s.selection).len();
        let try_clear = if selected { count > 1 } else { count != 0 };
        let cleared = if !try_clear || (!exclusive && WinTreeViewInterface::get_tv_flag(self, tv_flag::MULTI_SELECT)) {
            false
        } else {
            // erase(begin()) until empty, clearing each node's selected byte.
            loop {
                let first = self.part(|s| &s.selection).first().copied();
                let Some(f) = first else { break };
                self.with_node_mut(f, |n| n.selected = false);
                self.part_mut(|s| &mut s.selection).remove(0);
            }
            true
        };
        if !self.with_node(id, |n| n.selected).unwrap_or(false) {
            WinTreeViewInterface::set_node_visible(self, id);
            self.with_node_mut(id, |n| n.selected = true);
            self.part_mut(|s| &mut s.selection).push(id);
        } else if !cleared {
            return true;
        }
        WinInterface::invalidate_self_and_parents(self);
        self.notify_id(notify::SELECTION_CHANGED, 0);
        true
    }

    fn remove_selection(&self, id: i32) -> bool {
        let mut i = 0;
        loop {
            let entry = self.part(|s| &s.selection).get(i).copied();
            let Some(e) = entry else { return false };
            if self.with_node(e, |n| n.id).unwrap_or(e) == id {
                self.with_node_mut(e, |n| n.selected = false);
                self.part_mut(|s| &mut s.selection).remove(i);
                WinInterface::invalidate_self_and_parents(self);
                self.notify_id(notify::SELECTION_CHANGED, 0);
                return true;
            }
            i += 1;
        }
    }

    fn clear_selection(&self) -> bool {
        let sel = self.part(|s| &s.selection).clone();
        if sel.is_empty() {
            return true;
        }
        for id in &sel {
            self.with_node_mut(*id, |n| n.selected = false);
        }
        self.part_mut(|s| &mut s.selection).clear();
        WinInterface::invalidate_self_and_parents(self);
        self.notify_id(notify::SELECTION_CHANGED, 0);
        true
    }

    fn as_igzwin(&self) -> &dyn WinInterface {
        self
    }
}
