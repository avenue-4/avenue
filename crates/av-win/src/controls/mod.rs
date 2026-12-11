//! The control library, with one module per control class.
//! Each module exposes `register()`, which adds its class factories to [`crate::com`].

use framework::cast::*;
pub mod bmp;
pub mod btn;
pub mod combo;
pub mod custom;
pub mod dlg;
pub mod dnd;
pub mod factory;
pub mod file_browser;
pub mod flat_rect;
pub mod folders;
pub mod r#gen;
pub mod gen_dlg;
pub mod graph;
pub mod grid;
pub mod ime;
pub mod line_input;
pub mod list_box;
pub mod msg_box;
pub mod opt_grp;
pub mod outline;
pub mod paint_hash;
pub mod pie_menu;
pub mod scrollbar;
pub mod scrollbar2;
pub mod slider;
pub mod spinner;
pub mod text;
pub mod text_edit;
pub mod text_ticker;
pub mod tooltip;
pub mod tree_view;
pub mod utils;
pub mod value_support;

/// Registers the class factories of every control module, in the `AddCls`
/// order of the WinCOMDirector ctor (`ids::DIRECTOR_CLSIDS`).
pub fn register_all() {
    dnd::register();
    tooltip::register();
    r#gen::register();
    flat_rect::register();
    text::register();
    text_edit::register();
    msg_box::register();
    list_box::register();
    combo::register();
    file_browser::register();
    tree_view::register();
    pie_menu::register();
    btn::register();
    bmp::register();
    slider::register();
    scrollbar::register();
    scrollbar2::register();
    line_input::register();
    opt_grp::register();
    spinner::register();
    outline::register();
    text_ticker::register();
    folders::register();
    grid::register();
    // The graph classes are not COM-registered (empty register).
    graph::register();
    // WinDlg has no class factory (its register only sets up lookups).
    dlg::register();
    // WinGenDlg is not registered with WinCOMDirector either.
    gen_dlg::register();
    // WinCustom is registered by UIScriptCOMDirector, not by
    // WinCOMDirector; it is added here so script windows can be created.
    custom::register();
    // WinIMEProxy, WinIMEComposition, WinIMECandidateList (the
    // last three AddCls of WinCOMDirector before the key accelerator).
    ime::register();
    link();
}

/// The calls the original makes from one class into another through an
/// interface (the casts behind the traits the modules declare for them).
fn link() {
    // The file browser's file and drive lists are grid controls, reached through `WinInterface::grid_ops_face`.
    // Creating a combo box makes a new combo with the requested editability, then sets its font.
    gen_dlg::set_ctor(gen_dlg::Ctor::Combo, |arg| {
        Some(combo::WinCombo::new(arg.trunc::<u8>() != 0) as crate::win::WinRef)
    });
    // WinIMEComposition derives WinTextEdit; WinIMECandidateList
    // derives WinGen and holds a WinGrid.
    ime::candidate_list::set_grid_ctor(Some(|flags| {
        Some(grid::WinGrid::new_with_flags(flags) as std::rc::Rc<dyn ime::candidate_list::WinGridOps>)
    }));
    // Calls one control makes on another (scrollbar updates from grids and text edits, a grid's in-place editor, the dialog's font and text setters, and the edit-text and spinner-value helpers) go through WinInterface slots that each class answers.
    // Adding a line, bar or scatter graph allocates a new control of that kind.
    gen_dlg::set_ctor(gen_dlg::Ctor::LineGraph, |_| Some(graph::line::WinLineGraph::new() as crate::win::WinRef));
    gen_dlg::set_ctor(gen_dlg::Ctor::BarGraph, |_| Some(graph::bar::WinBarGraph::new() as crate::win::WinRef));
    gen_dlg::set_ctor(gen_dlg::Ctor::ScatterGraph, |_| {
        Some(graph::scatter::WinScatterGraph::new() as crate::win::WinRef)
    });
}

impl utils::WinSpinnerSetValue for spinner::WinSpinner {
    fn set_value(&self, value: i32) -> bool {
        spinner::WinSpinnerInterface::set_value(self, value)
    }
}

impl gen_dlg::ControlSetFont for line_input::WinLineInput {
    fn set_font(&self, font: Option<std::rc::Rc<dyn crate::draw::FontInterface>>) {
        line_input::WinLineInputInterface::set_font(self, font);
    }
}

/// Sets the window procedure on a window that answers `WinGenInterface`, reached by querying the interface with id 1401345302 and then calling `SetWinProc`.
/// Returns false when the window is not an `WinGenInterface`.
pub fn set_win_proc(win: &crate::win::WinRef, proc_: Option<std::rc::Rc<dyn crate::win::WinProcInterface>>) -> bool {
    match r#gen::as_win_gen(win.as_win()) {
        Some(g) => g.set_win_proc(proc_),
        None => false,
    }
}

impl gen_dlg::ControlSetFont for list_box::WinListBox {
    fn set_font(&self, font: Option<std::rc::Rc<dyn crate::draw::FontInterface>>) {
        list_box::WinListBoxInterface::set_font(self, font);
    }
}

impl text_edit::WinScrollbarOps for scrollbar::WinScrollbar {
    fn set_value(&self, value: i32) {
        scrollbar::WinScrollbarInterface::set_value(self, value);
    }
    fn get_value(&self) -> i32 {
        scrollbar::WinScrollbarInterface::get_value(self)
    }
    fn set_min_max(&self, min: i32, max: i32) {
        scrollbar::WinScrollbarInterface::set_min_max(self, min, max);
    }
    fn set_line_and_page_count(&self, lines: u32, pages: u32) {
        scrollbar::WinScrollbarInterface::set_line_and_page_count(self, lines, pages);
    }
    fn image_setup(
        &self,
        rect: &framework::math::Rect,
        image: Option<std::rc::Rc<dyn crate::draw::BufferInterface>>,
        flags: i32,
    ) {
        scrollbar::WinScrollbarInterface::image_setup(self, rect, image, flags);
    }
}

impl utils::WinTextEditSetText for text_edit::WinTextEdit {
    fn set_text(&self, text: &str, notify: bool) -> bool {
        text_edit::WinTextEditInterface::set_text_string(self, text, notify)
    }
}

impl gen_dlg::ControlSetFont for text_edit::WinTextEdit {
    fn set_font(&self, font: Option<std::rc::Rc<dyn crate::draw::FontInterface>>) {
        text_edit::WinTextEditInterface::set_font(self, font);
    }
}

impl gen_dlg::TextEditSetTextBytes for text_edit::WinTextEdit {
    fn set_text_bytes(&self, text: &[u8], notify: bool) {
        text_edit::WinTextEditInterface::set_text(self, text, text.len().trunc::<u32>(), notify);
    }
}

impl grid::GridScrollbar for scrollbar::WinScrollbar {
    fn set_value(&self, v: i32) -> bool {
        scrollbar::WinScrollbarInterface::set_value(self, v)
    }
    fn get_value(&self) -> i32 {
        scrollbar::WinScrollbarInterface::get_value(self)
    }
    fn set_min_max(&self, min: i32, max: i32) -> bool {
        scrollbar::WinScrollbarInterface::set_min_max(self, min, max)
    }
    fn set_line_and_page_count(&self, line: u32, page: u32) -> bool {
        scrollbar::WinScrollbarInterface::set_line_and_page_count(self, line, page);
        true
    }
    fn image_setup(
        &self,
        rect: &framework::math::Rect,
        image: Option<std::rc::Rc<dyn crate::draw::BufferInterface>>,
        flags: i32,
    ) -> bool {
        scrollbar::WinScrollbarInterface::image_setup(self, rect, image, flags)
    }
}

impl grid::GridTextEdit for text_edit::WinTextEdit {
    fn get_text(&self) -> String {
        text_edit::WinTextEditInterface::get_text_string(self)
    }
    fn set_text(&self, text: &[u8], len: u32, select_all: bool) -> bool {
        text_edit::WinTextEditInterface::set_text(self, text, len, select_all)
    }
}

impl ime::candidate_list::WinGridOps for grid::WinGrid {
    fn as_igz_win(&self) -> Option<crate::win::WinRef> {
        self.win.this()
    }
    fn set_grid_flag(&self, grid_flags: u32) {
        grid::WinGridInterface::set_grid_flag(self, grid_flags);
    }
    fn clear_grid_flag(&self, grid_flags: u32) {
        grid::WinGridInterface::clear_grid_flag(self, grid_flags);
    }
    fn set_default_font(&self, font: Option<std::rc::Rc<dyn crate::draw::FontInterface>>) {
        grid::WinGridInterface::set_default_font(self, font);
    }
    fn set_default_font_color(&self, color: u32, index: i32) {
        grid::WinGridInterface::set_default_font_color(self, color, index);
    }
    fn set_gutters(&self, l: i32, t: i32, r: i32, b: i32) {
        grid::WinGridInterface::set_gutters(self, l, t, r, b);
    }
    fn set_cell_gutters(&self, l: i32, t: i32, r: i32, b: i32) {
        grid::WinGridInterface::set_cell_gutters(self, l, t, r, b);
    }
    fn act_like_a_listbox(&self, a: i32, b: i32, c: bool) {
        grid::WinGridInterface::act_like_a_listbox(self, a, b, c);
    }
    fn set_selection(&self, column: i32, row: i32) {
        grid::WinGridInterface::set_selection(self, column, row);
    }
    fn get_cell_used_range(&self) -> framework::math::Rect {
        let mut r = framework::math::Rect::default();
        grid::WinGridInterface::get_cell_used_range(self, &mut r);
        r
    }
    fn set_column_width(&self, column: i32, count: i32, width: i32) {
        grid::WinGridInterface::set_column_width(self, column, count, width);
    }
    fn set_default_row_height(&self, height: i32) {
        grid::WinGridInterface::set_default_row_height(self, height);
    }
    fn delete_rows(&self, start: i32, count: i32, flags: i32) {
        grid::WinGridInterface::delete_rows(self, start, count, flags);
    }
    fn make_cell_visible(&self, column: i32, row: i32) {
        grid::WinGridInterface::make_cell_visible(self, column, row);
    }
    fn set_cell_text_value(&self, column: i32, row: i32, text: &[u8], a: i32, b: bool) {
        grid::WinGridInterface::set_cell_text_value(self, column, row, Some(text), text.len().trunc::<u32>(), a, b);
    }
}

impl gen_dlg::ControlSetFont for combo::WinCombo {
    fn set_font(&self, font: Option<std::rc::Rc<dyn crate::draw::FontInterface>>) {
        combo::WinComboInterface::set_font(self, font);
    }
}

impl file_browser::grid::WinGridOps for grid::WinGrid {
    fn refresh(&self) -> bool {
        grid::WinGridInterface::refresh(self)
    }
    fn set_grid_flag(&self, f: u32) {
        grid::WinGridInterface::set_grid_flag(self, f);
    }
    fn clear_grid_flag(&self, f: u32) {
        grid::WinGridInterface::clear_grid_flag(self, f);
    }
    fn set_default_font(&self, font: Option<std::rc::Rc<dyn crate::draw::FontInterface>>) {
        grid::WinGridInterface::set_default_font(self, font);
    }
    fn set_default_font_color(&self, color: u32, index: i32) {
        grid::WinGridInterface::set_default_font_color(self, color, index);
    }
    fn set_gutters(&self, l: i32, t: i32, r: i32, b: i32) {
        grid::WinGridInterface::set_gutters(self, l, t, r, b);
    }
    fn set_outline_use(&self, on: bool, color: u32) {
        grid::WinGridInterface::set_outline_use(self, on, color);
    }
    fn act_like_a_listbox(&self, columns: i32, a: i32, b: bool) {
        grid::WinGridInterface::act_like_a_listbox(self, columns, a, b);
    }
    fn scroll_to_row(&self, row: i32) {
        grid::WinGridInterface::scroll_to_row(self, row);
    }
    fn get_selection(&self) -> (bool, i32, i32) {
        match grid::WinGridInterface::get_selection(self) {
            Some(c) => (true, c.col, c.row),
            None => (false, 0, 0),
        }
    }
    fn set_selection(&self, column: i32, row: i32) {
        grid::WinGridInterface::set_selection(self, column, row);
    }
    fn add_cell_to_selection(&self, column: i32, row: i32, select: bool) {
        grid::WinGridInterface::add_cell_to_selection(self, column, row, select);
    }
    fn clear_selection(&self) {
        grid::WinGridInterface::clear_selection(self);
    }
    fn get_cell_used_range(&self) -> framework::math::Rect {
        let mut r = framework::math::Rect::default();
        grid::WinGridInterface::get_cell_used_range(self, &mut r);
        r
    }
    fn set_background_color(&self, color: u32) {
        grid::WinGridInterface::set_background_color(self, color);
    }
    fn set_grid_colors(&self, a: u32, b: u32) {
        grid::WinGridInterface::set_grid_colors(self, a, b);
    }
    fn set_column_width(&self, column: i32, count: i32, width: i32) {
        grid::WinGridInterface::set_column_width(self, column, count, width);
    }
    fn set_row_height(&self, row: i32, count: i32, height: i32) {
        grid::WinGridInterface::set_row_height(self, row, count, height);
    }
    /// The browser's `CellFormat` is the same 0x28-byte record.
    fn set_cell_format(&self, column: i32, row: i32, f: &file_browser::grid::CellFormat) {
        let g = grid::types::CellFormat {
            font: f.font.clone(),
            colors: [f.colors[0], f.colors[1], f.colors[2], f.colors[3], f.highlight[0], f.highlight[1]],
            wrap: f.byte_0x20,
            h_align: f.alignment.cast_unsigned(),
            v_align: f.byte_0x22,
            border: f.byte_0x23,
            border_color: f.word_0x24,
        };
        grid::WinGridInterface::set_cell_format(self, column, row, &g);
    }
    fn clear_all_cells(&self) {
        grid::WinGridInterface::clear_all_cells(self);
    }
    fn is_cell_visible(&self, column: i32, row: i32) -> bool {
        grid::WinGridInterface::is_cell_visible(self, column, row)
    }
    fn set_first_visible_cell(&self, column: i32, row: i32) {
        grid::WinGridInterface::set_first_visible_cell(self, column, row);
    }
    fn get_cell_text_value(&self, column: i32, row: i32) -> Option<String> {
        grid::WinGridInterface::get_cell_text_value(self, column, row)
    }
    fn set_cell_text_value(&self, column: i32, row: i32, text: &[u8], len: i32, a: i32, b: bool) {
        grid::WinGridInterface::set_cell_text_value(self, column, row, Some(text), len.cast_unsigned(), a, b);
    }
    fn set_cell_bitmap(
        &self,
        column: i32,
        row: i32,
        image: Option<std::rc::Rc<dyn crate::draw::BufferInterface>>,
        a: i32,
    ) {
        grid::WinGridInterface::set_cell_bitmap(self, column, row, image, a);
    }
    fn make_drop_down(&self) {
        grid::WinGridInterface::make_drop_down(self);
    }
}
