//! WinFileBrowser: the directory and file lists, the drive list, the
//! selection, the filters, the message handling and the interface.

use std::rc::Rc;

use super::fs::{self, file_system};
use super::grid;
use super::sort::pointer_sort;
use super::*;
use framework::cast::*;

/// `std::string::compare` < 0.
fn less(a: &str, b: &str) -> bool {
    a.as_bytes() < b.as_bytes()
}

/// The "a sorts before b" predicate for `std::sort`-style ordering. The parent entry always comes first. Entries whose types differ in the low nibble are ordered by that type: directories come before files when `dir_order` is 0 or 1, and after them otherwise. Directories compare by lowercased name, descending unless `dir_order` is 0 or 2. Files compare by the primary key (0 name, 1 name descending, 2 extension, 3 extension descending), and fall back to the secondary key when the primary values are equal (names for keys 0 and 1, extensions for keys 2 and 3).
pub fn file_browser_sort(a: &FileListEntry, b: &FileListEntry, primary: u32, secondary: u32, dir_order: u32) -> bool {
    if a.kind == entry_type::PARENT {
        return true;
    }
    if b.kind == entry_type::PARENT {
        return false;
    }
    let (ta, tb) = (a.kind & 0xF, b.kind & 0xF);
    if ta != tb {
        return if dir_order <= 1 { ta < tb } else { ta > tb };
    }
    let na = fs::lowered(&a.name);
    let nb = fs::lowered(&b.name);
    let ea = fs::lowered(&fs::get_path_extension(&a.name));
    let eb = fs::lowered(&fs::get_path_extension(&b.name));
    let key = |k: u32| -> Option<bool> {
        match k {
            0 => Some(less(&na, &nb)),
            1 => Some(less(&nb, &na)),
            2 => Some(less(&ea, &eb)),
            3 => Some(less(&eb, &ea)),
            _ => None,
        }
    };
    match a.kind {
        entry_type::DIRECTORY => {
            if (dir_order | 2) == 2 {
                less(&na, &nb)
            } else {
                less(&nb, &na)
            }
        }
        entry_type::FILE | entry_type::FILE_ALT => {
            let names_equal = na == nb;
            let use_secondary = if primary > 1 || !names_equal { (primary | 1) == 3 && ea == eb } else { true };
            let k = if use_secondary { secondary } else { primary };
            key(k).unwrap_or(false)
        }
        _ => false,
    }
}

impl WinFileBrowser {
    /// Fits a string into a width. Does nothing without a font or text. Text that cannot fit at all becomes empty, and text that fits is left alone. Otherwise the text is cut to the space left after the ellipsis, which is the default ellipsis text or "...", right-trimmed, then the ellipsis is appended. If the ellipsis alone does not fit, the result is empty.
    pub fn fit_string_into_width(s: &mut String, width: i32, font: Option<&Rc<dyn FontInterface>>) {
        let Some(font) = font else { return };
        if s.is_empty() {
            return;
        }
        let mut out = 0u32;
        let n = font.calculate_chars_to_fit_in_width(s.as_bytes(), width.cast_unsigned(), &mut out) as usize;
        if n == 0 {
            s.clear();
            return;
        }
        if n == s.len() {
            return;
        }
        let ell = services::wcm()
            .and_then(|m| m.default_text(TEXT_ELLIPSIS))
            .unwrap_or_else(|| text_default::ELLIPSIS.to_string());
        let ew = if ell.is_empty() {
            0
        } else {
            let mut r = Rect::new(0, 0, 0, 0);
            font.text_area(ell.as_bytes(), &mut r);
            r.right.wrapping_sub(r.left)
        };
        if ew < width {
            let mut out = 0u32;
            let n2 =
                font.calculate_chars_to_fit_in_width(s.as_bytes(), width.wrapping_sub(ew).cast_unsigned(), &mut out)
                    as usize;
            let mut b = s.as_bytes().to_vec();
            b.truncate(n2.min(b.len()));
            while matches!(b.last(), Some(b' ' | b'\t')) {
                b.pop();
            }
            b.extend_from_slice(ell.as_bytes());
            *s = String::from_utf8_lossy(&b).into_owned();
        } else {
            s.clear();
        }
    }

    /// The font of the `drive_format` entry, else the default font.
    fn drive_font(&self) -> Option<Rc<dyn FontInterface>> {
        self.drive_format.borrow().font.clone().or_else(|| self.default_font.borrow().clone())
    }

    /// Returns the first row of the name column whose text equals the name, searching the used rows (1024 when the used range ends at -1 or -2). Returns 0 when there is no match or no name column.
    pub fn get_row_of_entry_by_name(&self, name: &str) -> i32 {
        let Some(gw) = self.grid_of(control::FILE_LIST) else { return 0 };
        if !self.layout.borrow()[1].used {
            return 0;
        }
        let Some(g) = ops(&gw) else { return 0 };
        let col = self.layout.borrow()[1].column;
        let used = g.get_cell_used_range();
        let last = used.bottom.cast_unsigned();
        let rows = if last > (-3i32).cast_unsigned() { 1024 } else { used.bottom.wrapping_add(1) };
        for row in 0..rows.max(0) {
            if let Some(t) = g.get_cell_text_value(col, row)
                && t == name
            {
                return row;
            }
        }
        0
    }

    /// Refreshes the path. A current directory that does not exist falls back to the known initial directory. Then the path notification is sent, `update_directory_list` and `update_file_list` run, and the function returns true.
    pub fn update_path(&self) -> bool {
        let cur = self.current_directory.borrow().clone();
        if !file_system().does_directory_exist(&cur) {
            let k = self.known_initial_directory.borrow().clone();
            *self.current_directory.borrow_mut() = k;
        }
        let cur = self.current_directory.borrow().clone();
        self.notify_with(NOTIFY_PATH_CHANGED, WinPayload::FileBrowserPath(Rc::new(cur)));
        self.update_directory_list();
        self.update_file_list();
        true
    }

    /// Rebuilds the drive list. Path entries (depth != 0) are removed, the drive popup column base becomes 2, and the drive row becomes 0. The first drive whose first byte matches the current directory's first byte (compared lowercased) gets the current directory's components appended after it, split with room for 48 and depth 1 for the outermost. Each icon is 1, and the deepest entry is shown in the drive list grid.
    pub fn update_directory_list(&self) -> bool {
        self.drives.borrow_mut().retain(|d| d.depth == 0);
        self.upd(|s| s.drive_column_base = 2);
        self.upd(|s| s.current_drive_row = 0);
        if self.drives.borrow().is_empty() {
            return true;
        }
        let cur = self.current_directory.borrow().clone();
        let mut shown: Option<DriveListEntry> = None;
        let mut i = 0usize;
        while i < self.drives.borrow().len() {
            let d = self.drives.borrow()[i].clone();
            let a = fs::lowered(&String::from_utf8_lossy(&d.name.as_bytes()[..d.name.len().min(1)]));
            let b = fs::lowered(&String::from_utf8_lossy(&cur.as_bytes()[..cur.len().min(1)]));
            if a != b {
                {
                    let v = self.rd(|s| s.current_drive_row) + 1;
                    self.upd(|s| s.current_drive_row = v);
                };
                i += 1;
                continue;
            }
            shown = Some(d.clone());
            let mut parts = Vec::new();
            let mut n = 48;
            fs::split_directory(cur.as_bytes(), &mut parts, &mut n);
            if n >= 2 {
                for ((at, k), depth) in (i + 1..).zip((0..(n - 1).wrap::<usize>()).rev()).zip(1u32..) {
                    let mut p = parts.get(k).cloned().unwrap_or_default();
                    if p.last() == Some(&b'/') {
                        p.pop();
                    }
                    let e = DriveListEntry {
                        name: String::from_utf8_lossy(&p).into_owned(),
                        word_0x28: 5,
                        icon: self.icon(1),
                        depth,
                    };
                    self.drives.borrow_mut().insert(at, e.clone());
                    shown = Some(e);
                    {
                        let v = self.rd(|s| s.drive_column_base) + 1;
                        self.upd(|s| s.drive_column_base = v);
                    };
                    {
                        let v = self.rd(|s| s.current_drive_row) + 1;
                        self.upd(|s| s.current_drive_row = v);
                    };
                }
            }
            break;
        }
        let Some(e) = shown else { return true };
        let Some(gw) = self.grid_of(control::DRIVE_LIST) else { return true };
        let Some(g) = ops(&gw) else { return true };
        g.clear_selection();
        if let Some(ic) = e.icon.clone() {
            g.set_cell_bitmap(0, 0, Some(ic), 1);
        }
        g.set_cell_format(0, 0, &self.icon_format.borrow());
        if let Some(ic) = e.icon.as_ref() {
            g.set_column_width(0, 1, ic.width().cast_signed() + 2);
        }
        let mut t = e.name.clone();
        let w = gw.get_w().wrapping_sub(3).wrapping_sub(self.layout.borrow()[0].width.cast_signed());
        Self::fit_string_into_width(&mut t, w, self.drive_font().as_ref());
        g.set_cell_text_value(1, 0, t.as_bytes(), t.len().trunc::<i32>(), 1, false);
        g.set_cell_format(1, 0, &self.drive_format.borrow());
        true
    }

    /// Whether `name` passes the current filter set (`WildcardMatch` with
    /// the case flag in `case_sensitive`); no sets or an empty set pass everything.
    fn passes_filters(&self, name: &str) -> bool {
        let sets = self.filters.borrow();
        if sets.is_empty() {
            return true;
        }
        let Some(set) = sets.get(self.rd(|s| s.current_filter_set) as usize) else { return true };
        if set.is_empty() {
            return true;
        }
        set.iter().any(|f| fs::wildcard_match(name, &f.pattern, self.rd(|s| s.case_sensitive_filters)))
    }

    /// Rebuilds the file list. The grid's selection and cells are cleared, and the grid is used without a check. Entries are then rebuilt: the parent entry (flag 1, when the directory has a parent), the subdirectories in byte order (flag 4; the parent button is enabled when there is a parent), and the files passing the filters (flag 8). They are sorted. Column widths are set so the name column takes the remaining space, less the scrollbar when the rows overflow. Each entry gets one row (icon, type = the extension without its dot, lowercased, name, each fitted). The row of the default selection (or 0) is selected and shown, then `handle_selection_change` runs for that row.
    pub fn update_file_list(&self) -> bool {
        let cur = self.current_directory.borrow().clone();
        let gw = self.grid_of(control::FILE_LIST);
        if let Some(g) = gw.as_ref().and_then(ops) {
            g.clear_selection();
            g.clear_all_cells();
        }
        self.clear_file_list();
        let filesys = file_system();
        if WinFileBrowserInterface::is_flag_set(self, flag::SHOW_DIRECTORIES) {
            let mut dirs = filesys.read_entries(&cur, true);
            fs::alphabetize(&mut dirs);
            let mut parts = Vec::new();
            let mut n = 2;
            fs::split_directory(cur.as_bytes(), &mut parts, &mut n);
            if n >= 2 && WinFileBrowserInterface::is_flag_set(self, flag::SHOW_PARENT) {
                let name = self.parent_directory_text.borrow().clone();
                self.file_list.borrow_mut().push(FileListEntry {
                    kind: entry_type::PARENT,
                    name,
                    ..Default::default()
                });
            }
            if let Some(b) = self.control(control::PARENT_BUTTON) {
                b.set_flag(crate::flags::ENABLED, n > 1);
            }
            for d in dirs {
                self.file_list.borrow_mut().push(FileListEntry {
                    kind: entry_type::DIRECTORY,
                    name: d,
                    ..Default::default()
                });
            }
        }
        if WinFileBrowserInterface::is_flag_set(self, flag::SHOW_FILES) {
            let files = filesys.read_entries(&cur, false);
            for f in files {
                if !self.passes_filters(&f) {
                    continue;
                }
                let name = fs::file_name_and_extension(&f);
                self.file_list.borrow_mut().push(FileListEntry {
                    kind: entry_type::FILE,
                    name,
                    icon: None,
                    ..Default::default()
                });
            }
        }
        let (p, s) = self.rd(|s| s.file_sort);
        let d = self.rd(|s| s.directory_sort);
        {
            let mut list = self.file_list.borrow_mut();
            pointer_sort(&mut list, &move |a: &FileListEntry, b: &FileListEntry| file_browser_sort(a, b, p, s, d));
        }
        let Some(gw) = gw else { return true };
        let Some(g) = ops(&gw) else { return true };
        let lay = *self.layout.borrow();
        let count = self.file_list.borrow().len();
        let mut name_w = gw.get_w().wrapping_sub(2);
        let rh = self.rd(|s| s.row_height);
        if rh != 0 && count as u64 > u64::from(gw.get_h().cast_unsigned() / rh) {
            name_w = name_w.wrapping_sub(self.rd(|s| s.scrollbar_size).0.cast_signed());
        }
        if lay[0].used {
            name_w = name_w.wrapping_sub(lay[0].width.cast_signed());
        }
        if lay[5].used {
            name_w = name_w.wrapping_sub(lay[5].width.cast_signed());
        }
        if lay[2].used {
            name_w = name_w.wrapping_sub(lay[2].width.cast_signed());
        }
        self.layout.borrow_mut()[1].width = name_w.cast_unsigned();
        if lay[0].used {
            g.set_column_width(lay[0].column, 1, lay[0].width.cast_signed());
        }
        if lay[5].used {
            g.set_column_width(lay[5].column, 1, lay[5].width.cast_signed());
        }
        if lay[1].used {
            g.set_column_width(lay[1].column, 1, name_w);
        }
        if lay[2].used {
            g.set_column_width(lay[2].column, 1, lay[2].width.cast_signed());
        }
        let entries = self.file_list.borrow().clone();
        let default_kind = self.rd(|s| s.default_selection_type);
        let default_name = self.default_selection.borrow().clone();
        let mut found = false;
        let mut sel_row = 0i32;
        let name_font = self.name_format.borrow().font.clone().or_else(|| self.default_font.borrow().clone());
        let type_font = self.type_format.borrow().font.clone().or_else(|| self.default_font.borrow().clone());
        for (row, e) in entries.iter().enumerate() {
            let row = row.trunc::<i32>();
            g.set_cell_format(lay[5].column, row, &self.icon_format.borrow());
            let check_default = |want: u32, found: &mut bool, sel_row: &mut i32| {
                if !*found
                    && default_kind == want
                    && (default_name.is_empty() || fs::lowered(&e.name) == fs::lowered(&default_name))
                {
                    *found = true;
                    *sel_row = row;
                }
            };
            let icon = match e.kind {
                entry_type::DIRECTORY => {
                    check_default(selection_type::DIRECTORY, &mut found, &mut sel_row);
                    self.icon(1)
                }
                entry_type::PARENT => self.icon(0),
                _ => {
                    check_default(selection_type::FILE, &mut found, &mut sel_row);
                    e.icon.clone().or_else(|| self.icon(2))
                }
            };
            if lay[0].used {
                if let Some(ic) = icon {
                    g.set_cell_bitmap(lay[0].column, row, Some(ic), 1);
                }
                g.set_cell_format(lay[0].column, row, &self.icon_format.borrow());
            }
            if lay[2].used {
                if e.kind != entry_type::DIRECTORY && e.kind != entry_type::PARENT {
                    let mut ext = fs::get_path_extension(&e.name);
                    if ext.len() >= 2 && ext.as_bytes()[0] == b'.' {
                        ext.remove(0);
                    }
                    let mut ext = fs::lowered(&ext);
                    Self::fit_string_into_width(
                        &mut ext,
                        (lay[2].width.cast_signed()).wrapping_sub(2),
                        type_font.as_ref(),
                    );
                    g.set_cell_text_value(lay[2].column, row, ext.as_bytes(), -1, 1, false);
                }
                g.set_cell_format(lay[2].column, row, &self.type_format.borrow());
            }
            let mut t = e.name.clone();
            Self::fit_string_into_width(&mut t, name_w.wrapping_sub(2), name_font.as_ref());
            g.set_cell_text_value(lay[1].column, row, t.as_bytes(), -1, 1, false);
            g.set_cell_format(lay[1].column, row, &self.name_format.borrow());
        }
        g.set_row_height(0, count.trunc::<i32>(), rh.cast_signed());
        g.scroll_to_row(0);
        g.add_cell_to_selection(0, sel_row, true);
        g.refresh();
        if !g.is_cell_visible(0, sel_row) {
            g.set_first_visible_cell(0, sel_row);
        }
        if count != 0 {
            self.handle_selection_change(sel_row);
        }
        true
    }

    /// The name of a directory entry with a trailing '/'.
    fn dir_name(e: &FileListEntry) -> String {
        let mut n = e.name.clone();
        if !n.ends_with('/') {
            n.push('/');
        }
        n
    }

    /// The selection a list entry makes (`HandleSelectionChange` and
    /// `HandleSelectionDoubleClick`); None for an unknown type.
    fn select_entry(&self, e: &FileListEntry) -> Option<()> {
        let cur = self.current_directory.borrow().clone();
        let mut s = self.selection.borrow_mut();
        match e.kind {
            entry_type::DIRECTORY | entry_type::PARENT => {
                let n = Self::dir_name(e);
                s.kind =
                    if e.kind == entry_type::DIRECTORY { selection_type::DIRECTORY } else { selection_type::PARENT };
                s.filter = 0;
                s.directory = cur.clone();
                s.file_name = n.clone();
                s.path = cur + &n;
            }
            entry_type::FILE | entry_type::FILE_ALT => {
                s.kind = selection_type::FILE;
                s.filter = e.filter;
                s.directory = cur.clone();
                s.file_name = e.name.clone();
                s.path = cur + &e.name;
            }
            _ => return None,
        }
        Some(())
    }

    /// Handles a selection change to `row`. The entry is indexed without a bound check and becomes the selection. For a file, its name goes into the name field without sending a notification. The row is remembered, and the selection notification is sent.
    pub fn handle_selection_change(&self, row: i32) -> bool {
        let Some(e) = self.file_list.borrow().get(row.wrap::<usize>()).cloned() else { return false };
        if self.select_entry(&e).is_none() {
            return false;
        }
        if matches!(e.kind, entry_type::FILE | entry_type::FILE_ALT)
            && let Some(ew) = self.control(control::FILE_NAME_EDIT)
            && let Some(te) = text_edit::query_text_edit(&*ew)
        {
            let n = self.selection.borrow().file_name.clone();
            te.set_text(n.as_bytes(), n.len().trunc::<u32>(), false);
        }
        self.upd(|s| s.selected_row = row);
        let sel = self.get_selection_internal();
        self.notify_with(NOTIFY_SELECTION_CHANGED, WinPayload::FileBrowserSelection(Rc::new(sel)));
        true
    }

    /// Handles a double-click selection on `row`. The same selection is made, but the name field and the remembered row are not touched. Then the double-click notification is sent.
    pub fn handle_selection_double_click(&self, row: i32) -> bool {
        let Some(e) = self.file_list.borrow().get(row.wrap::<usize>()).cloned() else { return false };
        if self.select_entry(&e).is_none() {
            return false;
        }
        let sel = self.get_selection_internal();
        self.notify_with(NOTIFY_SELECTION_DOUBLE_CLICK, WinPayload::FileBrowserSelection(Rc::new(sel)));
        true
    }

    /// Handles a click in the drive list at `row`. Clicking the current drive row does nothing. Otherwise the current directory is rebuilt from the drive list up to that row: a drive replaces it, and a path entry is appended, each followed by '/'. Then `update_path` runs and the function returns true.
    pub fn handle_drive_list_click(&self, row: i32) -> bool {
        if self.rd(|s| s.current_drive_row) == row {
            return true;
        }
        if row >= 0 {
            let drives = self.drives.borrow().clone();
            let mut k = -1;
            for d in &drives {
                let part = d.name.clone() + "/";
                if d.depth == 0 {
                    *self.current_directory.borrow_mut() = part;
                } else {
                    self.current_directory.borrow_mut().push_str(&part);
                }
                k += 1;
                if k >= row {
                    break;
                }
            }
        }
        self.update_path();
        true
    }

    /// Handles a double-click in the file list at `row`. The parent entry goes up one level. A directory is entered (current path + name + '/'). Returns false when the row is out of range, and true for a handled entry.
    pub fn handle_file_list_double_click(&self, row: i32) -> bool {
        let Some(e) = self.file_list.borrow().get(row.wrap::<usize>()).cloned() else { return false };
        match e.kind {
            entry_type::PARENT => WinFileBrowserInterface::go_to_parent_directory(self),
            entry_type::DIRECTORY => {
                let p = self.current_directory.borrow().clone() + &e.name + "/";
                WinFileBrowserInterface::change_directory(self, &p);
                true
            }
            _ => false,
        }
    }

    /// Opens a new popup grid (ID 0xBAA55D51) under the drive list. The previous popup pointer is not released. The grid gets one row per drive, up to the drive list size visible. Each row has an icon at the entry depth and a fitted name. The rows are added, the grid scrolls to and selects the current drive row, takes focus, and is made a drop-down.
    pub fn pull_drive_list_down(&self) -> bool {
        let Some(pw) = grid::create_grid() else { return false };
        self.set_control(control::DRIVE_POPUP, Some(pw.clone()));
        let count = self.drives.borrow().len().trunc::<u32>();
        let size = self.rd(|s| s.drive_list_size);
        let visible = count.min(size);
        pw.set_id(control::DRIVE_POPUP);
        let base = self.rd(|s| s.drive_column_base);
        let font = self.default_font.borrow().clone();
        let white = self.make_fill_color(255, 255, 255);
        if let Some(g) = ops(&pw) {
            g.act_like_a_listbox(base.wrapping_add(8), 1, false);
            if font.is_some() {
                g.set_default_font(font.clone());
            }
            g.set_grid_colors(GRID_OFF, GRID_OFF);
            g.set_background_color(white);
            g.set_gutters(1, 1, 1, 1);
            g.set_outline_use(self.rd(|s| s.outline_use), 0);
            g.clear_grid_flag(0x800);
            g.clear_grid_flag(2);
            g.set_grid_flag(0x20000);
            g.set_grid_flag(0x80000);
        }
        pw.set_h((self.rd(|s| s.row_height).wrapping_mul(visible).cast_signed()).wrapping_add(2));
        if let Some(dl) = self.control(control::DRIVE_LIST) {
            pw.set_w(dl.get_w());
            pw.win_move_to(dl.get_l(), dl.get_b().wrapping_sub(1));
        }
        let icon_w = self.layout.borrow()[0].width;
        let Some(g) = ops(&pw) else { return true };
        g.set_column_width(0, base, (icon_w.wrapping_mul(9) >> 4).cast_signed());
        g.set_column_width(base, 1, 300);
        let drives = self.drives.borrow().clone();
        for (k, d) in drives.iter().enumerate() {
            let k = k.trunc::<i32>();
            g.set_cell_format(-1, k, &self.drive_format.borrow());
            if let Some(ic) = d.icon.clone() {
                g.set_cell_bitmap(d.depth.cast_signed(), k, Some(ic), 1);
                g.set_cell_format(d.depth.cast_signed(), k, &self.icon_format.borrow());
            }
            let mut w =
                pw.get_w().wrapping_sub((icon_w.wrapping_mul(d.depth.wrapping_add(1))).cast_signed()).wrapping_sub(2);
            if count > size {
                w = w.wrapping_sub(self.rd(|s| s.scrollbar_size).0.cast_signed());
            }
            let mut t = d.name.clone();
            Self::fit_string_into_width(&mut t, w, self.drive_font().as_ref());
            g.set_cell_text_value(d.depth.cast_signed() + 2, k, t.as_bytes(), t.len().trunc::<i32>(), 1, false);
        }
        g.set_row_height(0, count.cast_signed(), self.rd(|s| s.row_height).cast_signed());
        self.child_add(&pw);
        g.scroll_to_row(0);
        g.set_selection(0, self.rd(|s| s.current_drive_row));
        g.refresh();
        if !g.is_cell_visible(0, self.rd(|s| s.current_drive_row)) {
            g.scroll_to_row(1i32.wrapping_sub(visible.cast_signed()).wrapping_add(self.rd(|s| s.current_drive_row)));
        }
        if let Some(m) = self.win.wm() {
            m.set_focus(Some(&pw));
        }
        g.make_drop_down();
        true
    }

    /// Closes the drive popup. It is removed from its parent and released.
    pub fn pull_drive_list_up(&self) -> bool {
        let Some(pw) = self.control(control::DRIVE_POPUP) else { return true };
        self.child_delete(&pw);
        self.set_control(control::DRIVE_POPUP, None);
        true
    }

    /// Dispatches the browser's own message cases first, then passes the message on to the base window handler.
    pub fn handle_message(&self, m: &mut Message) {
        let grid_id = || win::from_handle(m.p1).map(|w| w.get_id());
        match m.msg_type {
            grid::notify::SELECTION_CHANGED => {
                if grid_id() == Some(control::FILE_LIST)
                    && let Some(c) = grid::coordinates(m)
                    && c.row != self.rd(|s| s.selected_row)
                {
                    self.handle_selection_change(c.row);
                }
            }
            MSG_COMMAND => {
                if m.p1 == u64::from(btn::NOTIFY_ACTIVATED) {
                    // `p2 - 0xBAA55D52 <= 7` on the whole 64-bit word.
                    let k = m.p2.wrapping_sub(u64::from(control::DRIVE_BUTTON));
                    if k <= 7 {
                        match control::DRIVE_BUTTON + k.trunc::<u32>() {
                            control::OK_BUTTON | control::CANCEL_BUTTON => forward(self, m),
                            control::DRIVE_BUTTON => {
                                self.pull_drive_list_down();
                            }
                            control::PARENT_BUTTON => {
                                WinFileBrowserInterface::go_to_parent_directory(self);
                            }
                            control::NEW_DIRECTORY_BUTTON => {
                                WinFileBrowserInterface::create_new_directory(self);
                            }
                            _ => {}
                        }
                    }
                } else if m.p1 == u64::from(combo::NOTIFY_COMBO_CHANGED)
                    && m.p2 == u64::from(control::FILE_TYPE_COMBO)
                    && let Some(c) = self.control(control::FILE_TYPE_COMBO)
                    && let Some(cb) = combo::as_combo(&*c)
                {
                    let s = WinComboInterface::get_selection(cb);
                    if self.rd(|s| s.current_filter_set).cast_signed() != s {
                        WinFileBrowserInterface::set_current_filter_set(self, s.cast_unsigned());
                    }
                }
            }
            grid::notify::CLICK => match grid_id() {
                Some(control::DRIVE_POPUP) => {
                    if let Some(h) = grid::hit(m)
                        && h.result == grid::HIT_CELL
                    {
                        self.handle_drive_list_click(h.row);
                    }
                    self.pull_drive_list_up();
                }
                Some(control::DRIVE_LIST) => {
                    // Clears the selection in the drive list grid.
                    if let Some(g) = self.control(control::DRIVE_LIST)
                        && let Some(o) = ops(&g)
                    {
                        o.clear_selection();
                    }
                    self.pull_drive_list_down();
                }
                _ => {}
            },
            grid::notify::DOUBLE_CLICK => {
                if grid_id() == Some(control::FILE_LIST)
                    && let Some(h) = grid::hit(m)
                    && h.result == grid::HIT_CELL
                {
                    self.handle_selection_double_click(h.row);
                    self.handle_file_list_double_click(h.row);
                }
            }
            grid::notify::KEY => {
                if grid_id() == Some(control::DRIVE_POPUP) {
                    match m.p2.trunc::<u32>() {
                        13 => {
                            let row =
                                win::from_handle(m.p1).and_then(|w| ops(&w).map(|g| g.get_selection().2)).unwrap_or(0);
                            self.handle_drive_list_click(row);
                            self.pull_drive_list_up();
                        }
                        27 => {
                            self.pull_drive_list_up();
                        }
                        _ => {}
                    }
                }
            }
            grid::notify::CLICK_OUTSIDE => {
                if grid_id() == Some(control::DRIVE_POPUP) {
                    self.pull_drive_list_up();
                }
            }
            text_edit::notify::CHANGED => {
                let edit = self.control(control::FILE_NAME_EDIT).map(|w| w.win().handle());
                if edit == Some(m.p1) {
                    let sel = self.get_selection_internal();
                    self.notify_with(NOTIFY_SELECTION_CHANGED, WinPayload::FileBrowserSelection(Rc::new(sel)));
                }
            }
            _ => {}
        }
    }

    /// One cell format by field: 0 name, 1 type, 2 drive.
    fn format_cell(&self, which: u32) -> &std::cell::RefCell<CellFormat> {
        match which {
            0 => &self.name_format,
            1 => &self.type_format,
            _ => &self.drive_format,
        }
    }

    fn set_field_font(&self, which: u32, font: Option<Rc<dyn FontInterface>>) -> bool {
        let cell = self.format_cell(which);
        let same = match (&cell.borrow().font, &font) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return true;
        }
        cell.borrow_mut().font = font;
        self.layout_and_invalidate();
        true
    }

    /// `*(this + format + 8 + idx * 4) = color`: indices 0..3 are the
    /// colours, 4 / 5 the highlight colours of the format (others land
    /// past the format in the original; they are ignored here).
    fn set_field_color(&self, which: u32, idx: i32, color: u32) -> bool {
        {
            let mut f = self.format_cell(which).borrow_mut();
            match idx {
                0..=3 => f.colors[idx.wrap::<usize>()] = color,
                4 | 5 => f.highlight[(idx - 4).wrap::<usize>()] = color,
                _ => {}
            }
        }
        self.layout_and_invalidate();
        true
    }

    fn get_field_color(&self, which: u32, idx: i32) -> u32 {
        let f = self.format_cell(which).borrow();
        match idx {
            0..=3 => f.colors[idx.wrap::<usize>()],
            4 | 5 => f.highlight[(idx - 4).wrap::<usize>()],
            _ => 0,
        }
    }

    fn set_field_alignment(&self, which: u32, a: i32) -> bool {
        self.format_cell(which).borrow_mut().alignment = a.trunc::<i8>();
        self.layout_and_invalidate();
        true
    }
}

impl WinFileBrowserInterface for WinFileBrowser {
    fn as_igzwin(&self) -> Option<WinRef> {
        self.me()
    }

    /// For a modal browser, posts an end-modal message (ID 15) carrying the code. Otherwise posts a child-delete message for this browser to the parent. A null parent means the message goes to everyone.
    fn end_dialog(&self, code: u32) -> bool {
        let h = self.win.handle();
        if !is_modal(self) {
            let p = self.win.parent();
            self.post_msg5(p.as_ref(), msg::CHILD_DELETE, h, 0, 0);
            return false;
        }
        if let Some(m) = self.win.wm() {
            m.win_msg_post(msg::END_MODAL, h, u64::from(code));
        }
        false
    }

    fn set_browser_flag(&self, f: u32) {
        let v = self.rd(|s| s.flags);
        if v & f != 0 {
            return;
        }
        WinFileBrowserInterface::set_browser_flags(self, v | f);
    }

    /// Sets the browser flags. A change to flag 2 swaps the buffer flags the same way initialisation does, then repaints. A change to flag 1, 4 or 8 runs `update_path`.
    fn set_browser_flags(&self, f: u32) {
        let old = self.rd(|s| s.flags);
        if old == f {
            return;
        }
        let changed = old ^ f;
        self.upd(|s| s.flags = f);
        if changed & flag::OPAQUE == 0 {
            if changed & 0xD == 0 {
                return;
            }
            self.update_path();
            return;
        }
        if f & flag::OPAQUE == 0 {
            self.set_flag(PRIVATE_BUFFER_TRANSPARENT, true);
            self.set_flag(PRIVATE_BUFFER_ERASE, true);
        } else {
            self.set_flag(PRIVATE_BUFFER_TRANSPARENT, false);
            self.set_flag(PRIVATE_BUFFER_ERASE, false);
            self.set_flag(PRIVATE_BUFFER, true);
        }
        self.invalidate_self_and_parents();
    }

    fn clear_browser_flag(&self, f: u32) {
        let v = self.rd(|s| s.flags);
        if v & f == 0 {
            return;
        }
        WinFileBrowserInterface::set_browser_flags(self, v & !f);
    }

    fn is_flag_set(&self, f: u32) -> bool {
        self.rd(|s| s.flags) & f != 0
    }

    fn get_browser_flags(&self) -> u32 {
        self.rd(|s| s.flags)
    }

    /// Looks up a child window by its ID.
    fn get_child_control(&self, id: u32) -> Option<WinRef> {
        self.get_child_window_from_id(id)
    }

    /// Sets the enabled flag of a child control. Disabling a control that exists removes it from the window and drops it. The drive popup and the file list have no such case, so only their flag changes.
    fn enable_child_control(&self, id: u32, enable: bool) {
        let k = id.wrapping_sub(control::FIRST);
        if k > 12 {
            return;
        }
        {
            let mut e = self.enabled_controls.borrow_mut();
            if e[k as usize] == enable {
                return;
            }
            e[k as usize] = enable;
        }
        if enable || id == control::DRIVE_POPUP || id == control::FILE_LIST {
            return;
        }
        if let Some(w) = self.control(id) {
            self.child_remove(&w);
            self.set_control(id, None);
        }
    }

    /// Sets one of icon slots 0..6. Assigning the buffer already in the slot does nothing.
    fn set_icon_buffer(&self, index: u32, buf: Option<Rc<dyn BufferInterface>>) {
        if index > 6 {
            return;
        }
        let mut icons = self.icons.borrow_mut();
        let same = match (&icons[index as usize], &buf) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            icons[index as usize] = buf;
        }
    }

    /// Sets one of button slots 0..3. The button that uses the slot (0 OK, 1 Cancel, 2 parent, 3 new directory) receives the buffer.
    fn set_button_buffer(&self, index: u32, buf: Option<Rc<dyn BufferInterface>>) {
        if index > 3 {
            return;
        }
        {
            let mut b = self.button_images.borrow_mut();
            let same = match (&b[index as usize], &buf) {
                (Some(a), Some(c)) => Rc::ptr_eq(a, c),
                (None, None) => true,
                _ => false,
            };
            if same {
                return;
            }
            b[index as usize] = buf.clone();
        }
        let id = [control::OK_BUTTON, control::CANCEL_BUTTON, control::PARENT_BUTTON, control::NEW_DIRECTORY_BUTTON]
            [index as usize];
        if let Some(w) = self.control(id)
            && let Some(b) = btn::as_btn(&*w)
        {
            b.set_buffer(buf);
        }
    }

    fn get_default_directory_location(&self) -> String {
        self.current_directory.borrow().clone()
    }

    /// Sets the current directory to `path` when that path exists. Otherwise it falls back to the known initial directory and returns false.
    fn set_default_directory_location(&self, path: &str) -> bool {
        if file_system().does_directory_exist(path) {
            *self.current_directory.borrow_mut() = path.to_string();
            true
        } else {
            let k = self.known_initial_directory.borrow().clone();
            *self.current_directory.borrow_mut() = k;
            false
        }
    }

    fn get_current_directory_location(&self) -> String {
        self.current_directory.borrow().clone()
    }

    /// Sets the current directory location through `set_default_directory_location`, marks the layout as due, and repaints. Returns true.
    fn set_current_directory_location(&self, path: &str) -> bool {
        WinFileBrowserInterface::set_default_directory_location(self, path);
        self.layout_and_invalidate();
        true
    }

    /// Gets the selection. With a name field, its text replaces the file name of a file selection. When the text is not empty, it also makes the selection a file.
    fn get_selection(&self) -> Selection {
        if let Some(ew) = self.control(control::FILE_NAME_EDIT)
            && let Some(te) = text_edit::query_text_edit(&*ew)
        {
            let t = te.get_text_string();
            let mut s = self.selection.borrow_mut();
            if s.kind == selection_type::FILE {
                s.file_name = t;
                s.path = s.directory.clone() + &s.file_name;
            } else if !t.is_empty() {
                s.file_name = t;
                s.path = s.directory.clone() + &s.file_name;
                drop(s);
                let mut r = self.get_selection_internal();
                r.kind = selection_type::FILE;
                return r;
            }
        }
        self.get_selection_internal()
    }

    /// Sets the selection from `path`. The path is split into directory and file. When the directory exists, the selection becomes the file there and the current directory becomes the path's directory. The layout is marked due.
    fn set_selection(&self, path: &str) -> bool {
        let (drive, dir, fname, ext) = fs::splitpath(path.as_bytes());
        let mut d = drive;
        d.extend_from_slice(&dir);
        let d = String::from_utf8_lossy(&d).into_owned();
        if !file_system().does_directory_exist(&d) {
            return false;
        }
        let mut f = fname;
        f.extend_from_slice(&ext);
        {
            let mut s = self.selection.borrow_mut();
            s.directory = d.clone();
            s.file_name = String::from_utf8_lossy(&f).into_owned();
            s.path = s.directory.clone() + &s.file_name;
            s.kind = selection_type::FILE;
        }
        *self.current_directory.borrow_mut() = d;
        self.layout_and_invalidate();
        true
    }

    /// Gets a filter from a filter set. Passing -1 as `set` selects the current set.
    fn get_filter(&self, index: u32, set: u32) -> Option<(String, Option<Rc<dyn BufferInterface>>, u32)> {
        let set = if set == u32::MAX { self.rd(|s| s.current_filter_set) } else { set };
        let sets = self.filters.borrow();
        let f = sets.get(set as usize)?.get(index as usize)?;
        Some((f.pattern.clone(), f.icon.clone(), f.id))
    }

    /// Adds a filter. The filter sets and their descriptions grow to hold `set`, the filter is appended, and the layout is marked due.
    fn add_filter(&self, pattern: &str, icon: Option<Rc<dyn BufferInterface>>, id: u32, set: u32) -> bool {
        let set = if set == u32::MAX { self.rd(|s| s.current_filter_set) } else { set } as usize;
        {
            let mut sets = self.filters.borrow_mut();
            if set >= sets.len() {
                sets.resize(set + 1, Vec::new());
            }
            let mut d = self.filter_descriptions.borrow_mut();
            if set >= d.len() {
                d.resize(set + 1, String::new());
            }
            sets[set].push(FilterListEntry { id, icon, pattern: pattern.to_string() });
        }
        self.layout_and_invalidate();
        true
    }

    /// Stores the description for a filter set. If the combo box exists, the description is also inserted into it at index `set`.
    fn add_filter_set_description(&self, text: &str, set: u32) -> bool {
        let set = if set == u32::MAX { self.rd(|s| s.current_filter_set) } else { set };
        {
            let mut sets = self.filters.borrow_mut();
            if set as usize >= sets.len() {
                sets.resize(set as usize + 1, Vec::new());
            }
            let mut d = self.filter_descriptions.borrow_mut();
            if set as usize >= d.len() {
                d.resize(set as usize + 1, String::new());
            }
            d[set as usize] = text.to_string();
        }
        if let Some(c) = self.control(control::FILE_TYPE_COMBO)
            && let Some(cb) = combo::as_combo(&*c)
        {
            cb.insert_string(text, set.cast_signed());
        }
        true
    }

    /// Removes the first filter with the given ID from the set.
    fn remove_filter_by_id(&self, id: u32, set: u32) -> bool {
        let set = if set == u32::MAX { self.rd(|s| s.current_filter_set) } else { set };
        {
            let mut sets = self.filters.borrow_mut();
            let Some(v) = sets.get_mut(set as usize) else { return false };
            let Some(pos) = v.iter().position(|f| f.id == id) else { return false };
            v.remove(pos);
        }
        self.layout_and_invalidate();
        true
    }

    /// Removes the first filter whose pattern matches exactly (case-sensitive).
    fn remove_filter_by_pattern(&self, pattern: &str, set: u32) -> bool {
        let set = if set == u32::MAX { self.rd(|s| s.current_filter_set) } else { set };
        {
            let mut sets = self.filters.borrow_mut();
            let Some(v) = sets.get_mut(set as usize) else { return false };
            let Some(pos) = v.iter().position(|f| f.pattern == pattern) else { return false };
            v.remove(pos);
        }
        self.layout_and_invalidate();
        true
    }

    fn remove_all_filters(&self) -> bool {
        self.clear_filter_list()
    }

    /// Sets the current filter set. Returns false when `set` is past the last set. Otherwise the combo box shows it without a notification, and the layout is marked due.
    fn set_current_filter_set(&self, set: u32) -> bool {
        if set as usize >= self.filters.borrow().len() {
            return false;
        }
        self.upd(|s| s.current_filter_set = set);
        if let Some(c) = self.control(control::FILE_TYPE_COMBO)
            && let Some(cb) = combo::as_combo(&*c)
        {
            WinComboInterface::set_selection(cb, set.cast_signed(), false);
        }
        self.layout_and_invalidate();
        true
    }

    fn get_default_selection(&self) -> (u32, String) {
        (self.rd(|s| s.default_selection_type), self.default_selection.borrow().clone())
    }

    /// Sets the default selection. The kind is stored, and the text is `a + b`, with the second string appended to the first. The layout is marked due.
    fn set_default_selection(&self, kind: u32, a: &str, b: &str) -> bool {
        self.upd(|s| s.default_selection_type = kind);
        *self.default_selection.borrow_mut() = a.to_string() + b;
        self.layout_and_invalidate();
        true
    }

    fn set_new_directory_name(&self, name: &str) -> bool {
        *self.new_directory_name.borrow_mut() = name.to_string();
        true
    }

    /// Goes to the parent directory. The current directory is split keeping at most two parts. When both parts exist, it changes to the second.
    fn go_to_parent_directory(&self) -> bool {
        let cur = self.current_directory.borrow().clone();
        let mut parts = Vec::new();
        let mut n = 2;
        fs::split_directory(cur.as_bytes(), &mut parts, &mut n);
        if n < 2 {
            return false;
        }
        let p = String::from_utf8_lossy(&parts[1]).into_owned();
        WinFileBrowserInterface::change_directory(self, &p);
        true
    }

    /// Changes to `path` if it is an existing directory, makes it the current directory, and runs `update_path`.
    fn change_directory(&self, path: &str) -> bool {
        if !file_system().does_directory_exist(path) {
            return false;
        }
        *self.current_directory.borrow_mut() = path.to_string();
        self.update_path();
        true
    }

    /// Creates a new directory. It uses the new-directory name, or "name (2)", "name (3)" and so on while the name is taken, up to 256. On success the lists are rebuilt and the new entry is scrolled to.
    fn create_new_directory(&self) -> bool {
        let base_name = self.new_directory_name.borrow().clone();
        let cur = self.current_directory.borrow().clone();
        let filesys = file_system();
        let mut name = base_name.clone();
        let mut path = cur.clone() + &name + "/";
        if filesys.does_directory_exist(&path) {
            let fmt = |n: u32| format!("{base_name} ({n})");
            name = fmt(2);
            path = cur.clone() + &name + "/";
            let mut i = 3u32;
            while filesys.does_directory_exist(&path) && i - 1 < NEW_DIRECTORY_LIMIT {
                name = fmt(i);
                path = cur.clone() + &name + "/";
                i += 1;
            }
        }
        if !filesys.create_directory(&path) {
            return false;
        }
        self.update_directory_list();
        self.update_file_list();
        if let Some(gw) = self.control(control::FILE_LIST) {
            let row = self.get_row_of_entry_by_name(&name);
            if let Some(g) = ops(&gw) {
                g.scroll_to_row(row);
                if !g.is_cell_visible(0, row) {
                    g.set_first_visible_cell(0, row);
                }
            }
        }
        true
    }

    /// Deletes a directory. Only a path that starts at position 0 with the current directory and is longer than it is deleted. The directory is removed with the `true` flag. On success the path is updated.
    fn delete_directory(&self, path: &str) -> bool {
        let cur = self.current_directory.borrow().clone();
        if !cur.is_empty() && path.find(&cur) != Some(0) {
            return false;
        }
        if path.len() == cur.len() {
            return false;
        }
        if !file_system().remove_directory(path, true) {
            return false;
        }
        self.update_path();
        true
    }

    fn get_file_sort(&self) -> (u32, u32) {
        self.rd(|s| s.file_sort)
    }

    fn set_file_sort(&self, primary: u32, secondary: u32) -> bool {
        {
            let v = (primary, secondary);
            self.upd(|s| s.file_sort = v);
        };
        self.layout_and_invalidate();
        true
    }

    fn get_directory_sort(&self) -> u32 {
        self.rd(|s| s.directory_sort)
    }

    fn set_directory_sort(&self, order: u32) -> bool {
        self.upd(|s| s.directory_sort = order);
        self.layout_and_invalidate();
        true
    }

    /// Gets the file list layout. The count is capped at the number of columns. One walk over the layout entries writes field `k` when its column is the next index. The walk has no bound. When the columns are not in field order (the default icon / spacer / name layout puts the name, field 1, in column 2), it reads past the table. There the column words hold the column count (field 6) and the drive column base (field 7, which is 2 after any `update_directory_list`). Those two are read here, and the walk stops after them. Later entries hold cell colours and pointer halves, which are not read here.
    fn get_file_list_layout(&self, out: &mut [u32], count: &mut u32) -> bool {
        if *count > self.rd(|s| s.column_count) {
            *count = self.rd(|s| s.column_count);
        }
        let lay = *self.layout.borrow();
        let mut words: Vec<i32> = lay.iter().map(|f| f.column).collect();
        words.push(self.rd(|s| s.column_count).cast_signed());
        words.push(self.rd(|s| s.drive_column_base));
        let mut v = 0u32;
        for (field, &column) in words.iter().enumerate() {
            if v >= *count {
                break;
            }
            if column == v.cast_signed() {
                if let Some(o) = out.get_mut(v as usize) {
                    *o = field.trunc::<u32>();
                }
                v += 1;
            }
        }
        true
    }

    /// Sets the file list layout. Every field is turned off, then each listed field (up to 5) is turned on at its index. The column count is the length of the list. Without the name field, the default layout is restored (icon 0, name 1, two columns) and the function returns false.
    fn set_file_list_layout(&self, fields: &[u32]) -> bool {
        {
            let mut lay = self.layout.borrow_mut();
            for f in lay.iter_mut() {
                f.used = false;
                f.column = -1;
            }
            for (i, &f) in fields.iter().enumerate() {
                if f <= 5 {
                    lay[f as usize].used = true;
                    lay[f as usize].column = i.trunc::<i32>();
                }
            }
        }
        {
            let v = fields.len().trunc::<u32>();
            self.upd(|s| s.column_count = v);
        };
        self.upd(|s| s.layout_due = true);
        if !fields.is_empty() && self.layout.borrow()[1].used {
            self.invalidate_self_and_parents();
            return true;
        }
        {
            let mut lay = self.layout.borrow_mut();
            lay[0].used = true;
            lay[0].column = 0;
            lay[1].used = true;
            lay[1].column = 1;
        }
        self.upd(|s| s.column_count = 2);
        self.invalidate_self_and_parents();
        false
    }

    /// Gets the three layout fields through the array form, starting from {5, 5, 5}. Any field not written stays 5. While the column count is 0, as before initialisation, all three stay 5.
    fn get_file_list_layout3(&self) -> (u32, u32, u32) {
        let mut v = [field::SPACER; 3];
        let mut n = 3u32;
        WinFileBrowserInterface::get_file_list_layout(self, &mut v, &mut n);
        (v[0], v[1], v[2])
    }

    /// Sets the three layout fields through the array form and returns its result.
    fn set_file_list_layout3(&self, a: u32, b: u32, c: u32) -> bool {
        WinFileBrowserInterface::set_file_list_layout(self, &[a, b, c])
    }

    fn get_name_field_font(&self) -> Option<Rc<dyn FontInterface>> {
        self.name_format.borrow().font.clone()
    }
    fn get_name_field_colors(&self, index: i32) -> u32 {
        self.get_field_color(0, index)
    }
    fn get_name_field_alignment(&self) -> i32 {
        i32::from(self.name_format.borrow().alignment)
    }
    fn set_name_field_font(&self, font: Option<Rc<dyn FontInterface>>) -> bool {
        self.set_field_font(0, font)
    }
    fn set_name_field_colors(&self, index: i32, color: u32) -> bool {
        self.set_field_color(0, index, color)
    }
    fn set_name_field_alignment(&self, a: i32) -> bool {
        self.set_field_alignment(0, a)
    }
    fn get_type_field_font(&self) -> Option<Rc<dyn FontInterface>> {
        self.type_format.borrow().font.clone()
    }
    fn get_type_field_colors(&self, index: i32) -> u32 {
        self.get_field_color(1, index)
    }
    fn get_type_field_alignment(&self) -> i32 {
        i32::from(self.type_format.borrow().alignment)
    }
    fn set_type_field_font(&self, font: Option<Rc<dyn FontInterface>>) -> bool {
        self.set_field_font(1, font)
    }
    fn set_type_field_colors(&self, index: i32, color: u32) -> bool {
        self.set_field_color(1, index, color)
    }
    fn set_type_field_alignment(&self, a: i32) -> bool {
        self.set_field_alignment(1, a)
    }
    fn get_drive_field_font(&self) -> Option<Rc<dyn FontInterface>> {
        self.drive_format.borrow().font.clone()
    }
    fn get_drive_field_colors(&self, index: i32) -> u32 {
        self.get_field_color(2, index)
    }
    fn get_drive_field_alignment(&self) -> i32 {
        i32::from(self.drive_format.borrow().alignment)
    }
    fn set_drive_field_font(&self, font: Option<Rc<dyn FontInterface>>) -> bool {
        self.set_field_font(2, font)
    }
    fn set_drive_field_colors(&self, index: i32, color: u32) -> bool {
        self.set_field_color(2, index, color)
    }
    fn set_drive_field_alignment(&self, a: i32) -> bool {
        self.set_field_alignment(2, a)
    }

    fn get_icon_column_width(&self) -> u32 {
        self.layout.borrow()[0].width
    }
    fn set_icon_column_width(&self, w: u32) -> bool {
        self.layout.borrow_mut()[0].width = w;
        self.layout_and_invalidate();
        true
    }
    fn get_type_column_width(&self) -> u32 {
        self.layout.borrow()[2].width
    }
    fn set_type_column_width(&self, w: u32) -> bool {
        self.layout.borrow_mut()[2].width = w;
        self.layout_and_invalidate();
        true
    }
    fn get_row_height(&self) -> u32 {
        self.rd(|s| s.row_height)
    }
    fn set_row_height(&self, h: u32) -> bool {
        self.upd(|s| s.row_height = h);
        self.layout_and_invalidate();
        true
    }

    /// `GetLineGrid`: on unless the colour is 0x40000000.
    fn get_line_grid(&self) -> (bool, u32) {
        let v = self.rd(|s| s.line_grid);
        (v != GRID_OFF, v)
    }
    fn set_line_grid(&self, on: bool, color: u32) -> bool {
        {
            let v = if on { color } else { GRID_OFF };
            self.upd(|s| s.line_grid = v);
        };
        self.layout_and_invalidate();
        true
    }
    fn get_column_grid(&self) -> (bool, u32) {
        let v = self.rd(|s| s.column_grid);
        (v != GRID_OFF, v)
    }
    fn set_column_grid(&self, on: bool, color: u32) -> bool {
        {
            let v = if on { color } else { GRID_OFF };
            self.upd(|s| s.column_grid = v);
        };
        self.layout_and_invalidate();
        true
    }

    /// `GetHighlightColor`: the name format's highlight colours.
    fn get_highlight_color(&self) -> (u32, u32) {
        let f = self.name_format.borrow();
        (f.highlight[0], f.highlight[1])
    }
    /// `SetHighlightColor`: both colours into all four formats.
    fn set_highlight_color(&self, a: u32, b: u32) -> bool {
        for f in [&self.name_format, &self.type_format, &self.icon_format, &self.drive_format] {
            f.borrow_mut().highlight = [a, b];
        }
        self.layout_and_invalidate();
        true
    }
    fn get_gutters(&self) -> (u32, u32, u32) {
        self.rd(|s| s.gutters)
    }
    fn set_gutters(&self, a: u32, b: u32, c: u32) -> bool {
        {
            let v = (a, b, c);
            self.upd(|s| s.gutters = v);
        };
        self.layout_and_invalidate();
        true
    }
    fn get_default_font(&self) -> Option<Rc<dyn FontInterface>> {
        self.default_font.borrow().clone()
    }
    /// `SetDefaultFont`: stored as is (no `AddRef` in the original).
    fn set_default_font(&self, font: Option<Rc<dyn FontInterface>>) -> bool {
        *self.default_font.borrow_mut() = font;
        self.layout_and_invalidate();
        true
    }
    fn get_parent_directory_text(&self) -> String {
        self.parent_directory_text.borrow().clone()
    }
    fn set_parent_directory_text(&self, t: &str) -> bool {
        *self.parent_directory_text.borrow_mut() = t.to_string();
        self.layout_and_invalidate();
        true
    }
    fn get_outline_use(&self) -> bool {
        self.rd(|s| s.outline_use)
    }
    fn set_outline_use(&self, on: bool) -> bool {
        if self.rd(|s| s.outline_use) == on {
            return true;
        }
        self.upd(|s| s.outline_use = on);
        self.layout_and_invalidate();
        true
    }
    fn get_drive_list_size(&self) -> u32 {
        self.rd(|s| s.drive_list_size)
    }
    fn set_drive_list_size(&self, n: u32) -> bool {
        {
            let v = if n > MIN_DRIVE_LIST_SIZE { n } else { MIN_DRIVE_LIST_SIZE };
            self.upd(|s| s.drive_list_size = v);
        };
        true
    }

    /// `GetBackgroundColor`: `ConvertRGBValueToNative` of the red byte three
    /// times (the original passes `color >> 16` for r, g and b).
    fn get_background_color(&self) -> u32 {
        let r = (self.rd(|s| s.background_color) >> 16).trunc::<u8>();
        gs_native(r, r, r)
    }
    /// `SetBackgroundColor`: `GS()` `ConvertNativeValueToRGB`, stored as
    /// 0xFFRRGGBB; the background shows; repaint.
    fn set_background_color(&self, native: u32) -> bool {
        let (r, g, b) = services::gs().map_or((0, 0, 0), |gs| gs.convert_native_value_to_rgb(native));
        {
            let v = (u32::from(r)) << 16 | (u32::from(g)) << 8 | u32::from(b) | 0xFF00_0000;
            self.upd(|s| s.background_color = v);
        };
        self.upd(|s| s.background_visible = true);
        self.invalidate_self_and_parents();
        true
    }
    fn get_background_image(&self) -> Option<Rc<dyn BufferInterface>> {
        self.background_image.borrow().clone()
    }
    fn set_background_image(&self, img: Option<Rc<dyn BufferInterface>>) -> bool {
        let same = match (&*self.background_image.borrow(), &img) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return true;
        }
        *self.background_image.borrow_mut() = img;
        self.upd(|s| s.background_visible = true);
        self.invalidate_self_and_parents();
        true
    }
    fn get_background_transparent(&self) -> bool {
        !self.rd(|s| s.background_visible)
    }
    /// Sets the background transparency. The background is shown unless transparent. Transparent mode sets the buffer's transparency and erase flags.
    fn set_background_transparent(&self, on: bool) {
        self.upd(|s| s.background_visible = !on);
        if !on {
            return;
        }
        self.set_flag(PRIVATE_BUFFER_TRANSPARENT, true);
        self.set_flag(PRIVATE_BUFFER_ERASE, true);
    }
    /// Refresh: `Paint`.
    fn refresh(&self) -> bool {
        self.on_paint();
        true
    }
}
