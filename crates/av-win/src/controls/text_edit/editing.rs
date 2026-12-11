//! WinTextEdit text and state: `SetText` / `InsertText` / `RemoveChar` /
//! `RemoveText` / `FindText`, the bad-character filters, `InsertTextHighLevel`,
//! the undo records and Undo / Redo, the insertion position and selection,
//! `SetFlags` and the window-flag override, colours, fonts, the background
//! image, sounds, and Init / Shutdown.

use std::rc::Rc;

use super::string_helpers;
use super::util;
use super::*;
use framework::cast::*;

/// The text bytes of `text[start..start + len]`, clamped to the text.
fn slice(text: &[u8], start: usize, len: usize) -> &[u8] {
    let s = start.min(text.len());
    let e = s.saturating_add(len).min(text.len());
    &text[s..e]
}

/// libc++ `basic_string::find(const char*, pos, n)`.
fn str_find(text: &[u8], pat: &[u8], pos: usize) -> Option<usize> {
    if pos > text.len() {
        return None;
    }
    if pat.is_empty() {
        return Some(pos);
    }
    if pat.len() > text.len() - pos {
        return None;
    }
    (pos..=text.len() - pat.len()).find(|&i| &text[i..i + pat.len()] == pat)
}

/// libc++ `basic_string::rfind(const char*, pos, n)`: the last occurrence
/// that starts at or before `pos`.
fn str_rfind(text: &[u8], pat: &[u8], pos: usize) -> Option<usize> {
    let sz = text.len();
    let mut p = pos.min(sz);
    if pat.len() < sz - p {
        p += pat.len();
    } else {
        p = sz;
    }
    if pat.is_empty() {
        return Some(p);
    }
    if pat.len() > p {
        return None;
    }
    (0..=p - pat.len()).rev().find(|&i| &text[i..i + pat.len()] == pat)
}

impl WinTextEditData {
    /// `SetFlags`' adjustments: password mode forces single line (and
    /// clears wrap and the horizontal scrollbar), single line clears wrap
    /// and the horizontal scrollbar, wrap clears the horizontal scrollbar.
    pub fn adjusted_flags(v: u32) -> u32 {
        let a = if v & flag::PASSWORD_MODE != 0 { (v & !0x206) | flag::SINGLE_LINE } else { v };
        let b = if a & flag::SINGLE_LINE != 0 { a & !(flag::WRAPPED | flag::HSCROLLBAR) } else { a };
        if b & flag::WRAPPED != 0 { b & !flag::HSCROLLBAR } else { b }
    }

    // -----------------------------------------------------------------
    // Window overrides: Init, Shutdown, SetFlag, ShowWindow, captions,
    // fill colours
    // -----------------------------------------------------------------

    /// Runs once: returns immediately if `GetFlag(0x4000)` is already set.
    /// Performs base window initialisation first.
    /// Sets the font via `SetFont`: the style's font if present, otherwise system font 1754676300.
    /// Reserves room for 16 lines and the visible width.
    /// Creates the edit cursor when editable, and starts the caret timer when visible with `CARET_VISIBLE` and EDITABLE.
    /// Sets the code page, creates the clipboard manager, then calls `RecalculateAll`.
    pub fn init(&self, this: &dyn WinTextEditInterface) -> bool {
        if util::is_initialized(this) {
            return true;
        }
        base::init(this.as_win());
        if self.font.borrow().is_none()
            && let Some(wcm) = services::wcm()
        {
            let style = self.rd(|s| s.font_style);
            let id = if style != 0 { style.cast_signed() } else { FONT_DEFAULT };
            let f = wcm.system_font(id).or_else(|| wcm.system_font(FONT_DEFAULT));
            this.set_font(f);
        }
        self.lines.borrow_mut().reserve(16);
        {
            let v = self.calculate_visible_width(this);
            self.upd(|s| s.visible_width = v);
        };
        if self.rd(|s| s.flags) & flag::EDITABLE != 0 {
            util::set_edit_cursor(this, true);
        }
        if this.is_visible()
            && self.rd(|s| s.flags) & (flag::EDITABLE | flag::CARET_VISIBLE) == flag::EDITABLE | flag::CARET_VISIBLE
            && !self.caret_timer.is_running()
        {
            self.caret_timer.start_periodic(self.rd(|s| s.caret_period) >> 1, util::keep_alive(this));
        }
        {
            let v = string_helpers::get_current_framework_code_page();
            self.upd(|s| s.code_page = v);
        };
        if self.clipboard.borrow().is_none() {
            *self.clipboard.borrow_mut() = clipboard_manager_service();
        }
        self.recalculate_all(this);
        true
    }

    /// Shuts down without checking the init guard: releases the font, timers, scrollbars, scroll images and clipboard, then runs base window shutdown.
    pub fn shutdown(&self, this: &dyn WinTextEditInterface) -> bool {
        let font = self.font.borrow_mut().take();
        drop(font);
        if self.caret_timer.is_running() {
            self.caret_timer.stop();
        }
        if self.scroll_timer.is_running() {
            self.scroll_timer.stop();
        }
        let vs = self.v_scrollbar.borrow_mut().take();
        drop(vs);
        let hs = self.h_scrollbar.borrow_mut().take();
        drop(hs);
        let vi = self.v_scroll_image.borrow_mut().take();
        drop(vi);
        let hi = self.h_scroll_image.borrow_mut().take();
        drop(hi);
        let cb = self.clipboard.borrow_mut().take();
        drop(cb);
        base::shutdown(this.as_win())
    }

    /// Calls `Shutdown` directly, then destroys the two callback timers and the timer (which stops them) and releases the font.
    /// Derived classes call this from their own `Drop`.
    pub fn destroy(&self, this: &dyn WinTextEditInterface) {
        self.shutdown(this);
        self.scroll_timer.stop();
        self.caret_timer.stop();
        self.scroll_timer.set_callback_function(None);
        self.caret_timer.set_callback_function(None);
        let font = self.font.borrow_mut().take();
        drop(font);
    }

    /// Sets a window flag. Showing (mask bit 1) starts the caret timer when EDITABLE and `CARET_VISIBLE` are set; hiding stops it.
    /// Then applies the flag in the base window.
    pub fn set_window_flag(&self, this: &dyn WinTextEditInterface, mask: u32, on: bool) -> u32 {
        if mask == crate::flags::VISIBLE {
            if on {
                if self.rd(|s| s.flags) & (flag::EDITABLE | flag::CARET_VISIBLE) == flag::EDITABLE | flag::CARET_VISIBLE
                    && !self.caret_timer.is_running()
                {
                    self.caret_timer.start_periodic(self.rd(|s| s.caret_period) >> 1, util::keep_alive(this));
                }
            } else if self.caret_timer.is_running() {
                self.caret_timer.stop();
            }
        }
        base::set_flag(this.as_win(), mask, on)
    }

    /// Refreshes scrollbars and window position, then shows the window via the base implementation.
    pub fn show_window(&self, this: &dyn WinTextEditInterface) -> bool {
        self.update_scroll_bars_and_window_position(this);
        base::show_window(this.as_win())
    }

    /// Returns the text.
    pub fn get_caption(&self) -> String {
        String::from_utf8_lossy(&self.text.borrow()).into_owned()
    }

    /// Sets the caption, calling `set_text_string(caption, false)` on the edit control.
    pub fn set_caption(&self, this: &dyn WinTextEditInterface, caption: &str) {
        this.set_text_string(caption, false);
    }

    /// Sets the fill colour from a native colour value: the base window's version runs first,
    /// then `InvalidateSelfAndParents` when opaque.
    pub fn set_fill_color_native(&self, this: &dyn WinTextEditInterface, native: u32) {
        base::set_fill_color_native(this.as_win(), native);
        if self.rd(|s| s.flags) & flag::OPAQUE != 0 {
            this.invalidate_self_and_parents();
        }
    }

    /// Sets the fill colour from an `Color`: the base window's version runs first
    /// (its result is returned), then `InvalidateSelfAndParents` when opaque.
    pub fn set_fill_color(&self, this: &dyn WinTextEditInterface, c: Color) -> bool {
        let r = WinInterface::set_fill_color(this.win(), c);
        if self.rd(|s| s.flags) & flag::OPAQUE != 0 {
            this.invalidate_self_and_parents();
        }
        r
    }

    // -----------------------------------------------------------------
    // Flags
    // -----------------------------------------------------------------

    /// SetFlags(flags): nothing when unchanged; else the adjusted word is
    /// stored and, once initialised, the bits that changed (compared with
    /// the requested word) restart or stop the caret timer (0x41) and
    /// recalculate, invalidate and set the cursor (0xB).
    pub fn set_edit_flags(&self, this: &dyn WinTextEditInterface, v: u32) {
        let old = self.rd(|s| s.flags);
        if old == v {
            return;
        }
        {
            let v = Self::adjusted_flags(v);
            self.upd(|s| s.flags = v);
        };
        if !util::is_initialized(this) {
            return;
        }
        let diff = old ^ v;
        if diff & (flag::EDITABLE | flag::CARET_VISIBLE) != 0 {
            if this.is_visible()
                && self.rd(|s| s.flags) & (flag::EDITABLE | flag::CARET_VISIBLE) == flag::EDITABLE | flag::CARET_VISIBLE
            {
                if !self.caret_timer.is_running() {
                    self.caret_timer.start_periodic(self.rd(|s| s.caret_period) >> 1, util::keep_alive(this));
                }
            } else if self.caret_timer.is_running() {
                self.caret_timer.stop();
            }
        }
        if diff & (flag::EDITABLE | flag::WRAPPED | flag::VSCROLLBAR) != 0 {
            self.recalculate_all(this);
            this.invalidate_self_and_parents();
            util::set_edit_cursor(this, v & flag::EDITABLE != 0);
        }
    }

    /// SetCaretPeriod(ms): clamped to 250..=10000; once initialised with
    /// `CARET_VISIBLE`, ClearFlag(0x40) and SetFlag(0x40) through the vtable
    /// restart the timer with the new period.
    pub fn set_caret_period(&self, this: &dyn WinTextEditInterface, ms: u32) -> bool {
        let p = ms.clamp(CARET_PERIOD_MIN, CARET_PERIOD_MAX);
        self.upd(|s| s.caret_period = p);
        if util::is_initialized(this) && self.rd(|s| s.flags) & flag::CARET_VISIBLE != 0 {
            this.clear_edit_flag(flag::CARET_VISIBLE);
            this.set_edit_flag(flag::CARET_VISIBLE);
        }
        true
    }

    /// SetInsertMode(insert): `insert` clears OVERWRITE, `false` sets it.
    pub fn set_insert_mode(&self, insert: bool) -> bool {
        let f = self.rd(|s| s.flags);
        {
            let v = if insert { f & !flag::OVERWRITE } else { f | flag::OVERWRITE };
            self.upd(|s| s.flags = v);
        };
        true
    }

    // -----------------------------------------------------------------
    // Colours
    // -----------------------------------------------------------------

    /// SetFontColor(native): colour 0 = ConvertNativeToPackedRGB(native).
    pub fn set_font_color(&self, this: &dyn WinTextEditInterface, native: u32) -> bool {
        let packed = this.convert_native_to_packed_rgb(native);
        self.store_color(color_idx::TEXT, packed);
        true
    }

    /// SetFontColor(index, native): SetColor(index,
    /// ConvertNativeToPackedRGB(native)) through the vtable.
    pub fn set_font_color_idx(&self, this: &dyn WinTextEditInterface, idx: u32, native: u32) -> bool {
        let packed = this.convert_native_to_packed_rgb(native);
        this.set_color(idx, packed)
    }

    /// GetFontColor(index): `GetColor` through the vtable (into 0xFF000000),
    /// then `ConvertPackedRGBToNative`.
    pub fn get_font_color(&self, this: &dyn WinTextEditInterface, idx: u32) -> Option<u32> {
        let c = this.get_color(idx)?;
        Some(this.convert_packed_rgb_to_native(c))
    }

    fn store_color(&self, idx: u32, c: u32) -> bool {
        let mut a = self.rd(|s| s.colors);
        match a.get_mut(idx as usize) {
            Some(slot) => {
                *slot = c;
                self.upd(|s| s.colors = a);
                true
            }
            // The original writes past the nine colours (into the line
            // height, maximum text, ...); indices past 8 are ignored here.
            None => false,
        }
    }

    /// SetColor(index, colour): stores the packed colour (no bounds check
    /// in the original).
    pub fn set_color(&self, idx: u32, color: Color) -> bool {
        self.store_color(idx, color)
    }

    /// GetColor(index): the packed colour (None past the nine colours,
    /// where the original reads the following fields).
    pub fn get_color(&self, idx: u32) -> Option<Color> {
        self.rd(|s| s.colors).get(idx as usize).copied()
    }

    /// ClearFontColor(index): 0xFF000000 for 0 and 2 (text), 0xFFFFFFFF
    /// for 4 (highlighted text), 0x40000000 for every other index.
    pub fn clear_font_color(&self, idx: u32) -> bool {
        let v = if idx | 2 == 2 {
            COLOR_UNSET
        } else if idx == color_idx::HIGHLIGHT_TEXT {
            COLOR_CLEAR_HIGHLIGHT_TEXT
        } else {
            COLOR_CLEAR_BACKGROUND
        };
        self.store_color(idx, v);
        true
    }

    /// SetCaretColor(native): colour 6 = ConvertNativeToPackedRGB(native).
    pub fn set_caret_color(&self, this: &dyn WinTextEditInterface, native: u32) {
        let packed = this.convert_native_to_packed_rgb(native);
        self.store_color(color_idx::CARET, packed);
    }

    /// `GetCaretColor`: ConvertPackedRGBToNative(colour 6); always true.
    pub fn get_caret_color(&self, this: &dyn WinTextEditInterface) -> Option<u32> {
        Some(this.convert_packed_rgb_to_native(self.color(color_idx::CARET)))
    }

    /// `GetHighlightFillColor`: ConvertPackedRGBToNative(colour 7).
    pub fn get_highlight_fill_color(&self, this: &dyn WinTextEditInterface) -> u32 {
        this.convert_packed_rgb_to_native(self.color(color_idx::HIGHLIGHT_FILL))
    }

    /// Sets colour 7, the highlight fill colour, to the native value after converting it with
    /// `convert_packed_rgb_to_native`.
    /// The original game has a bug here: the native value is converted as if it were packed.
    pub fn set_highlight_fill_color(&self, this: &dyn WinTextEditInterface, native: u32) {
        let v = this.convert_packed_rgb_to_native(native);
        self.store_color(color_idx::HIGHLIGHT_FILL, v);
    }

    /// SetOutlineUse(on, native): the OUTLINE bit written directly (no
    /// `SetFlags`) and colour 8 = ConvertNativeToPackedRGB(native).
    pub fn set_outline_use(&self, this: &dyn WinTextEditInterface, on: bool, native: u32) {
        let f = self.rd(|s| s.flags);
        {
            let v = if on { f | flag::OUTLINE } else { f & !flag::OUTLINE };
            self.upd(|s| s.flags = v);
        };
        let packed = this.convert_native_to_packed_rgb(native);
        self.store_color(color_idx::OUTLINE, packed);
    }

    /// `GetOutlineUse`: (OUTLINE bit, ConvertPackedRGBToNative(colour 8)).
    pub fn get_outline_use(&self, this: &dyn WinTextEditInterface) -> (bool, u32) {
        (self.rd(|s| s.flags) & flag::OUTLINE != 0, this.convert_packed_rgb_to_native(self.color(color_idx::OUTLINE)))
    }

    // -----------------------------------------------------------------
    // Font, background image, sounds
    // -----------------------------------------------------------------

    /// `GetFont`
    pub fn get_font(&self) -> Option<Rc<dyn FontInterface>> {
        self.font_ref()
    }

    /// SetFont(font): when it changes, replaces it and (once initialised)
    /// `RecalculateAll` and `InvalidateSelfAndParents`.
    pub fn set_font(&self, this: &dyn WinTextEditInterface, font: Option<Rc<dyn FontInterface>>) {
        let same = match (&*self.font.borrow(), &font) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let old = std::mem::replace(&mut *self.font.borrow_mut(), font);
        drop(old);
        if util::is_initialized(this) {
            self.recalculate_all(this);
            this.invalidate_self_and_parents();
        }
    }

    /// SetFontStyle(style): stored; once initialised `SetFont(WCM()`->
    /// SystemFont(style, else 1754676300)) through the vtable when the
    /// control manager has one. Always true.
    pub fn set_font_style(&self, this: &dyn WinTextEditInterface, style: u32) -> bool {
        self.upd(|s| s.font_style = style);
        if util::is_initialized(this) {
            // WCM() is used without a check in the original.
            if let Some(wcm) = services::wcm() {
                let id = if style != 0 { style.cast_signed() } else { FONT_DEFAULT };
                if let Some(f) = wcm.system_font(id) {
                    this.set_font(Some(f));
                }
            }
        }
        true
    }

    /// `GetFontStyle`: None for style 0.
    pub fn get_font_style(&self) -> Option<u32> {
        let s = self.rd(|s| s.font_style);
        (s != 0).then_some(s)
    }

    /// `GetBackgroundImage`: (image, drawn as a 3x3 edge).
    pub fn get_background_image(&self) -> (Option<Rc<dyn BufferInterface>>, bool) {
        (self.background_image.borrow().clone(), self.rd(|s| s.background_edge))
    }

    /// SetBackgroundImage(image, edge): `InvalidateSelfAndParents` when the
    /// edge mode or the image changed.
    pub fn set_background_image(
        &self,
        this: &dyn WinTextEditInterface,
        image: Option<Rc<dyn BufferInterface>>,
        edge: bool,
    ) {
        let same = match (&*self.background_image.borrow(), &image) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        let changed = !same;
        if changed {
            let old = std::mem::replace(&mut *self.background_image.borrow_mut(), image);
            drop(old);
        }
        if self.rd(|s| s.background_edge) != edge {
            self.upd(|s| s.background_edge = edge);
            this.invalidate_self_and_parents();
        } else if changed {
            this.invalidate_self_and_parents();
        }
    }

    /// SetSoundID(slot, id): false for slots above 3. The original stores
    /// negative slots before the array; they are ignored here.
    pub fn set_sound_id(&self, slot: i32, id: u32) -> bool {
        if slot > 3 {
            return false;
        }
        if slot >= 0 {
            let mut s = self.rd(|s| s.sound_ids);
            s[slot.wrap::<usize>()] = id;
            {
                let v = s;
                self.upd(|s| s.sound_ids = v);
            };
        }
        true
    }

    /// PlaySoundA(slot): with a sound ID and `SS()`, EventCreate(5,
    /// 1532115876, id, 0, 0, 0) and `DoEvent`; the `DoEvent` result.
    pub fn play_sound(&self, slot: i32) -> bool {
        // The original indexes the array with the sign-extended slot; slots
        // outside 0..=3 read the neighbouring fields there and are ignored
        // here.
        let Some(id) = usize::try_from(slot).ok().and_then(|i| self.rd(|s| s.sound_ids).get(i).copied()) else {
            return false;
        };
        if id == 0 {
            return false;
        }
        let Some(ss) = services::ss() else { return false };
        match ss.event_create(SND_EVENT_CLASS, IID_SND_EVENT, id, 0, 0, 0) {
            Some(ev) => ss.do_event(&ev),
            None => false,
        }
    }

    // -----------------------------------------------------------------
    // Text
    // -----------------------------------------------------------------

    /// GetText(char*, unsigned int& len): at most `len` bytes (no
    /// terminator); `len` becomes the text length when that is shorter.
    /// Returns the bytes copied (`std::string::copy`).
    pub fn get_text_into(&self, buf: &mut [u8], len: &mut u32) -> u32 {
        let text = self.text.borrow();
        if (text.len() as u64) < u64::from(*len) {
            *len = text.len().trunc::<u32>();
        }
        let n = (*len as usize).min(buf.len()).min(text.len());
        buf[..n].copy_from_slice(&text[..n]);
        n.trunc::<u32>()
    }

    /// RemoveBadCharacters(char*, unsigned int&) and its EngineString
    /// overload: single-line mode drops every '\n' character (walking by
    /// `GetCharLength`); the kept characters are written back with `strncpy`
    /// (so a NUL among them zeroes the rest) and the string is cut to their
    /// length. Returns the bytes removed.
    pub(super) fn remove_bad_characters(&self, s: &mut Vec<u8>) -> u32 {
        if self.rd(|s| s.flags) & flag::SINGLE_LINE == 0 {
            return 0;
        }
        let total = s.len().trunc::<u32>();
        if total == 0 {
            return 0;
        }
        let cp = self.rd(|s| s.code_page);
        let mut kept: Vec<u8> = Vec::new();
        let mut removed: u32 = 0;
        let mut i: u32 = 0;
        loop {
            let at = i as usize;
            let n = string_helpers::get_char_length(s.get(at..).unwrap_or(&[]), total.wrapping_sub(i), cp);
            if s.get(at).copied() == Some(b'\n') {
                removed = removed.wrapping_add(n);
            } else {
                kept.extend_from_slice(slice(s, at, n as usize));
            }
            i = i.wrapping_add(n);
            if total <= i {
                break;
            }
        }
        if removed != 0 {
            // strncpy(buf, kept, total): stops at the first NUL of `kept`
            // and pads with NULs; then the string is resized to kept.len().
            let nul = kept.iter().position(|&c| c == 0).unwrap_or(kept.len());
            let mut out = kept[..nul].to_vec();
            out.resize(kept.len(), 0);
            *s = out;
        }
        removed
    }

    /// FixBadCharacterComposition(str, reference, index): drops the
    /// characters of `str` that cannot follow the character before them
    /// (`UTF16GetThaiCharLevel` == 0, starting with the character before
    /// `index` in `reference`), and everything from an undecodable
    /// character on. A character up to 0x7E leaves the remaining length
    /// unchanged in `GetUTF16Character`, so the rest of the string is kept
    /// once one is reached (as in the original). Returns the bytes removed.
    pub(super) fn fix_bad_character_composition(&self, s: &mut Vec<u8>, reference: &[u8], index: u32) -> u32 {
        let cp = self.rd(|s| s.code_page);
        let mut prev_len = index;
        let mut prev =
            u32::from(string_helpers::get_previous_utf16_character(reference, index as usize, &mut prev_len, cp));
        let mut i: u32 = 0;
        let mut removed: u32 = 0;
        while (s.len() as u64) > u64::from(i) {
            let mut rem = (s.len().trunc::<u32>()).wrapping_sub(i);
            let ch = u32::from(string_helpers::get_utf16_character(&s[i as usize..], &mut rem, cp));
            if rem == 0 {
                let r = (s.len().trunc::<u32>()).wrapping_sub(i);
                removed = removed.wrapping_add(r);
                s.truncate(i as usize);
            } else if string_helpers::utf16_get_thai_char_level(ch, prev, 0) != 0 {
                i = i.wrapping_add(rem);
                prev = ch;
            } else {
                removed = removed.wrapping_add(rem);
                let e = (i as usize).saturating_add(rem as usize).min(s.len());
                s.drain(i as usize..e);
            }
        }
        removed
    }

    /// SetText(text, len, notify): `len` 0 means up to the first NUL. The
    /// text is replaced by the filtered input (PlaySound(0) when filtering
    /// changed it), cut to the maximum (code pages 8 and 100 at a character
    /// boundary measured on the original input; PlaySound(1)); the line
    /// table, scrollbar ranges, a zeroed position and the scrollbars are
    /// updated (an empty text only runs `RecalculateAll`); undo and redo are
    /// cleared; `notify` sends [`notify::CHANGED`].
    pub fn set_text(&self, this: &dyn WinTextEditInterface, text: &[u8], len: u32, notify_change: bool) -> bool {
        let l0 = if len == 0 { text.iter().position(|&c| c == 0).unwrap_or(text.len()).trunc::<u32>() } else { len };
        self.text.borrow_mut().clear();
        let mut tmp = slice(text, 0, l0 as usize).to_vec();
        let empty: Vec<u8> = Vec::new();
        let n =
            self.remove_bad_characters(&mut tmp).wrapping_add(self.fix_bad_character_composition(&mut tmp, &empty, 0));
        if n != 0 {
            this.play_sound(sound::BAD_CHARACTERS);
        }
        let l = tmp.len().trunc::<u32>();
        if l == 0 {
            self.recalculate_all(this);
            this.invalidate_self_and_parents();
        } else {
            let max = self.rd(|s| s.max_text);
            let mut keep = l;
            if max < l {
                let cp = self.rd(|s| s.code_page);
                if cp == 100 || cp == CP_UTF8_PAGE {
                    if max == 0 {
                        keep = 0;
                    } else {
                        let mut k: u32 = 0;
                        loop {
                            let at = k as usize;
                            k = k.wrapping_add(string_helpers::get_char_length(
                                text.get(at..).unwrap_or(&[]),
                                l.wrapping_sub(k),
                                cp,
                            ));
                            if k >= self.rd(|s| s.max_text) {
                                break;
                            }
                        }
                        keep = k;
                    }
                } else {
                    keep = max;
                }
                this.play_sound(sound::EDIT_FAILED);
            }
            // The original copies `keep` bytes from the filtered string even
            // when the boundary walk overshoots it; clamped here.
            *self.text.borrow_mut() = slice(&tmp, 0, keep as usize).to_vec();
            self.calculate_all_line_lengths(this, 0);
            self.set_scroll_bar_values(this, true);
            self.set_pos(InsertionPosition::default());
            self.test_for_possible_scroll_bar_addition_or_removal(this);
            this.invalidate_self_and_parents();
        }
        self.undo.borrow_mut().clear();
        self.redo.borrow_mut().clear();
        if notify_change {
            util::notify(this, notify::CHANGED, 0, 0);
        }
        true
    }

    /// InsertText(text, len, index): the filtered input (PlaySound(0) when
    /// filtering changed it) inserted at `index` (clamped to the length),
    /// cut to the maximum (PlaySound(1)); the insertion position advances
    /// by its glyph count (`IncrementInsertionPosition` through the vtable).
    /// A visible window (Window flag 1) rebuilds the line table from the
    /// line before the insertion and updates the view. Returns the bytes
    /// inserted.
    pub fn insert_text(&self, this: &dyn WinTextEditInterface, text: &[u8], len: u32, index: u32) -> u32 {
        let old_len = self.text_len();
        let idx = if (u64::from(old_len)) < u64::from(index) { old_len } else { index };
        let mut tmp = slice(text, 0, len as usize).to_vec();
        let reference = self.text();
        let n = self
            .remove_bad_characters(&mut tmp)
            .wrapping_add(self.fix_bad_character_composition(&mut tmp, &reference, idx));
        if n != 0 {
            this.play_sound(sound::BAD_CHARACTERS);
        }
        let mut l = tmp.len().trunc::<u32>();
        if l == 0 {
            return 0;
        }
        let cur = self.text_len();
        let max = self.rd(|s| s.max_text);
        if (u64::from(l)) + (u64::from(cur)) > u64::from(max) {
            let cp = self.rd(|s| s.code_page);
            let k = if cp == 100 || cp == CP_UTF8_PAGE {
                let mut k: u32 = 0;
                while (u64::from(self.text_len())) + (u64::from(k)) < u64::from(self.rd(|s| s.max_text)) {
                    let at = k as usize;
                    k = k.wrapping_add(string_helpers::get_char_length(text.get(at..).unwrap_or(&[]), l, cp));
                }
                k
            } else {
                max.wrapping_sub(cur)
            };
            this.play_sound(sound::EDIT_FAILED);
            // The boundary walk can overshoot the filtered string, which the
            // original then reads past; clamped here.
            l = k.min(tmp.len().trunc::<u32>());
        }
        if self.lines.borrow().is_empty() {
            self.add_first_line_length();
        }
        {
            let mut t = self.text.borrow_mut();
            let at = (idx as usize).min(t.len());
            let ins = &tmp[..l as usize];
            t.splice(at..at, ins.iter().copied());
        }
        let glyphs = string_helpers::get_glyph_count_from_string(&tmp, l, self.rd(|s| s.code_page));
        this.increment_insertion_position(glyphs.cast_signed());
        if this.get_flag(crate::flags::VISIBLE) {
            let wrapped = self.rd(|s| s.flags) & flag::WRAPPED != 0;
            let recalc = wrapped || (u64::from(self.text_len())) > u64::from(idx) || tmp[..l as usize].contains(&b'\n');
            if recalc {
                let (line, _) = this.get_line_and_column_from_index(idx);
                self.calculate_all_line_lengths(this, line.wrapping_sub(1));
                let (line, col) = this.get_line_and_column_from_index(self.rd(|s| s.index));
                self.upd(|s| s.line = line);
                self.upd(|s| s.column = col);
                self.set_scroll_bar_values(this, true);
            }
            self.update_scroll_bars_and_window_position(this);
        }
        l
    }

    /// The first-visible-line correction `RemoveChar` and `RemoveText` share:
    /// when lines went away below the view, it moves up by the lines that
    /// are now empty below the last one.
    fn pull_view_up_after_removal(&self, this: &dyn WinTextEditInterface) {
        let fvl = self.rd(|s| s.first_visible_line);
        if fvl > 0 {
            let lc = self.line_count().trunc::<i32>();
            let mut d = fvl.wrapping_sub(lc).wrapping_add(self.rd(|s| s.visible_lines));
            if d > 0 {
                if fvl <= d {
                    d = fvl;
                }
                self.upd(|s| s.first_visible_line = fvl - d);
                self.set_scroll_bar_values(this, false);
            }
        }
    }

    /// RemoveChar(index, byChar, removed): removes one character (a whole
    /// composed character unless `byChar`) at `index` (the last character
    /// when past the end), optionally into `removed`; `byChar` also steps
    /// the insertion position back (IncrementInsertionPosition(-1) through
    /// the vtable). The position moves to `index`, the line table is
    /// rebuilt from the line before, the view and scrollbars follow. Always
    /// true in the original; an empty text (where the original's
    /// `string::erase` throws) returns false here without changes.
    pub fn remove_char(
        &self,
        this: &dyn WinTextEditInterface,
        index: u32,
        by_char: bool,
        removed: Option<&mut Vec<u8>>,
    ) -> bool {
        let len = self.text_len();
        if len == 0 {
            return false;
        }
        let idx = if (u64::from(len)) <= u64::from(index) { len - 1 } else { index };
        let cp = self.rd(|s| s.code_page);
        let n = {
            let t = self.text.borrow();
            let rest = &t[idx as usize..];
            if by_char {
                string_helpers::get_char_length(rest, len - idx, cp)
            } else {
                string_helpers::get_composed_char_length(rest, len - idx, cp)
            }
        };
        {
            let mut t = self.text.borrow_mut();
            let s = idx as usize;
            let e = s.saturating_add(n as usize).min(t.len());
            let bytes: Vec<u8> = t.drain(s..e).collect();
            if let Some(out) = removed {
                *out = bytes;
            }
        }
        if by_char {
            this.increment_insertion_position(-1);
        }
        self.upd(|s| s.index = idx);
        let (line, col) = this.get_line_and_column_from_index(idx);
        self.upd(|s| s.line = line);
        self.upd(|s| s.column = col);
        self.calculate_all_line_lengths(this, line.wrapping_sub(1));
        self.set_scroll_bar_values(this, true);
        let (line, col) = this.get_line_and_column_from_index(self.rd(|s| s.index));
        self.upd(|s| s.line = line);
        self.upd(|s| s.column = col);
        self.pull_view_up_after_removal(this);
        self.put_insertion_position_in_view(this);
        self.test_for_possible_scroll_bar_addition_or_removal(this);
        if self.line_count() as u64 <= i64::from(self.rd(|s| s.visible_lines)).cast_unsigned() {
            self.upd(|s| s.first_visible_line = 0);
            self.set_scroll_bar_values(this, false);
        }
        this.invalidate_self_and_parents();
        true
    }

    /// RemoveText(index, count, removed): 0 when `index` is past the end;
    /// the count is cut to the end (32-bit sum); the bytes go into
    /// `removed`; the position moves to `index`; the line table, view and
    /// scrollbars follow. Returns the bytes removed.
    pub fn remove_text(
        &self,
        this: &dyn WinTextEditInterface,
        index: u32,
        count: u32,
        removed: Option<&mut Vec<u8>>,
    ) -> u32 {
        let len = self.text_len();
        if (u64::from(len)) <= u64::from(index) {
            return 0;
        }
        let mut n = count;
        if (u64::from(len)) < u64::from(index.wrapping_add(count)) {
            n = len - index;
        }
        {
            let mut t = self.text.borrow_mut();
            let s = index as usize;
            let e = s.saturating_add(n as usize).min(t.len());
            let bytes: Vec<u8> = t.drain(s..e).collect();
            if let Some(out) = removed {
                *out = bytes;
            }
        }
        self.upd(|s| s.index = index);
        let (line, col) = this.get_line_and_column_from_index(index);
        self.upd(|s| s.line = line);
        self.upd(|s| s.column = col);
        self.calculate_all_line_lengths(this, line.wrapping_sub(1));
        self.set_scroll_bar_values(this, true);
        self.pull_view_up_after_removal(this);
        self.put_insertion_position_in_view(this);
        self.test_for_possible_scroll_bar_addition_or_removal(this);
        this.invalidate_self_and_parents();
        n
    }

    /// FindText(text, len, start, forward): `std::string` find / rfind of
    /// `text[..len]` from `start`; 0xFFFFFFFF when not found.
    pub fn find_text(&self, text: &[u8], len: u32, start: u32, forward: bool) -> u32 {
        let pat = slice(text, 0, len as usize);
        let t = self.text.borrow();
        let r = if forward { str_find(&t, pat, start as usize) } else { str_rfind(&t, pat, start as usize) };
        match r {
            Some(i) if (u64::from(i.trunc::<u32>())) < t.len() as u64 => i.trunc::<u32>(),
            _ => u32::MAX,
        }
    }

    // -----------------------------------------------------------------
    // Undo
    // -----------------------------------------------------------------

    /// AddUndoRecordForTextInsertion(position, index, text, length,
    /// removedText, removedLength): with `ALLOW_UNDO`; a full list drops its
    /// oldest quarter first; the record holds the insertion and the text it
    /// replaced; the redo list is cleared. (The inserted text pointer is
    /// not used; `InsertTextHighLevel` does not even set it.)
    pub(super) fn add_undo_record_for_text_insertion(
        &self,
        pos: InsertionPosition,
        index: u32,
        length: u32,
        removed: &[u8],
    ) -> bool {
        if self.rd(|s| s.flags) & flag::ALLOW_UNDO == 0 {
            return false;
        }
        {
            let mut u = self.undo.borrow_mut();
            if u.len() as u64 >= u64::from(self.rd(|s| s.max_undo_levels)) {
                let q = u.len() >> 2;
                u.drain(..q);
            }
            let has_removed = !removed.is_empty();
            u.push(UndoRedoAction {
                inserted: true,
                insert_index: index,
                insert_len: length,
                removed: has_removed,
                remove_index: if has_removed { index } else { 0 },
                text: if has_removed { removed.to_vec() } else { Vec::new() },
                pos,
            });
        }
        self.redo.borrow_mut().clear();
        true
    }

    /// AddUndoRecordForTextTextDeletion(position, index, text, length):
    /// with `ALLOW_UNDO`, a removal record (no size check) and the redo list
    /// cleared.
    pub(super) fn add_undo_record_for_text_text_deletion(
        &self,
        pos: InsertionPosition,
        index: u32,
        removed: &[u8],
    ) -> bool {
        if self.rd(|s| s.flags) & flag::ALLOW_UNDO == 0 {
            return false;
        }
        self.undo.borrow_mut().push(UndoRedoAction {
            inserted: false,
            insert_index: 0,
            insert_len: 0,
            removed: true,
            remove_index: index,
            text: removed.to_vec(),
            pos,
        });
        self.redo.borrow_mut().clear();
        true
    }

    /// Undo / Redo: the last record of `from` is reverted; its inverse
    /// (with the current position) goes onto `to`. Neither list is cleared.
    fn apply_undo_record(&self, this: &dyn WinTextEditInterface, redo: bool) -> bool {
        if self.rd(|s| s.flags) & flag::ALLOW_UNDO == 0 {
            return false;
        }
        let (from, to) = if redo { (&self.redo, &self.undo) } else { (&self.undo, &self.redo) };
        let Some(rec) = from.borrow().last().cloned() else { return false };
        let mut inverse = UndoRedoAction { pos: self.pos(), ..Default::default() };
        if rec.removed {
            inverse.inserted = true;
            inverse.insert_index = rec.remove_index;
            inverse.insert_len = rec.text.len().trunc::<u32>();
        }
        if rec.inserted {
            inverse.removed = true;
            inverse.remove_index = rec.insert_index;
            let t = self.text.borrow();
            inverse.text = slice(&t, rec.insert_index as usize, rec.insert_len as usize).to_vec();
        }
        to.borrow_mut().push(inverse);
        {
            let mut t = self.text.borrow_mut();
            if rec.inserted {
                let s = (rec.insert_index as usize).min(t.len());
                let e = s.saturating_add(rec.insert_len as usize).min(t.len());
                t.drain(s..e);
            }
            if rec.removed {
                // `string::insert` past the end throws in the original.
                let at = (rec.remove_index as usize).min(t.len());
                t.splice(at..at, rec.text.iter().copied());
            }
        }
        self.set_pos(rec.pos);
        from.borrow_mut().pop();
        self.recalculate_all(this);
        self.put_insertion_position_in_view(this);
        this.invalidate_self_and_parents();
        true
    }

    /// Undo
    pub fn undo(&self, this: &dyn WinTextEditInterface) -> bool {
        self.apply_undo_record(this, false)
    }

    /// Redo
    pub fn redo(&self, this: &dyn WinTextEditInterface) -> bool {
        self.apply_undo_record(this, true)
    }

    /// InsertTextHighLevel(text): what typing and pasting do. In
    /// single-line mode a leading '\n' only collapses the selection. The
    /// selection is removed (`RemoveText`, `SetInsertionIndex` through the
    /// vtable); overwrite mode removes the next character when nothing was
    /// removed; the text is inserted (`InsertText` through the vtable) and an
    /// undo record added (PlaySound(1) when nothing went in); the selection
    /// collapses, the remembered x resets, the caret is scrolled into view,
    /// `NOTIFY_ON_CHANGE` sends [`notify::CHANGED`].
    pub fn insert_text_high_level(&self, this: &dyn WinTextEditInterface, s: &[u8]) -> bool {
        let mut flags = self.rd(|s| s.flags);
        if flags & flag::SINGLE_LINE != 0 && s.first().copied().unwrap_or(0) == b'\n' {
            let i = self.rd(|s| s.index);
            self.upd(|s| s.sel_end = i);
            self.upd(|s| s.sel_start = i);
            this.invalidate_self_and_parents();
            return true;
        }
        let mut removed: Vec<u8> = Vec::new();
        let pos = self.pos();
        let start;
        if self.rd(|s| s.sel_start) == self.rd(|s| s.sel_end) {
            start = self.rd(|s| s.index);
        } else {
            let (a, b) = (self.rd(|s| s.sel_start), self.rd(|s| s.sel_end));
            let lo = a.min(b);
            let hi = a.max(b);
            start = lo;
            this.remove_text(lo, hi.wrapping_sub(lo), Some(&mut removed));
            this.set_insertion_index(lo);
            let i = self.rd(|s| s.index);
            // The flag word is read again after the removal.
            flags = self.rd(|s| s.flags);
            self.upd(|s| s.sel_end = i);
            self.upd(|s| s.sel_start = i);
        }
        if flags & flag::OVERWRITE != 0
            && removed.is_empty()
            && (u64::from(self.text_len())) > u64::from(self.rd(|s| s.index))
        {
            this.remove_char(self.rd(|s| s.index), false, Some(&mut removed));
        }
        let n = this.insert_text(s, s.len().trunc::<u32>(), self.rd(|s| s.index));
        if n != 0 {
            self.add_undo_record_for_text_insertion(pos, start, n, &removed);
        } else {
            this.play_sound(sound::EDIT_FAILED);
        }
        let i = self.rd(|s| s.index);
        self.upd(|s| s.sel_end = i);
        self.upd(|s| s.sel_start = i);
        self.upd(|s| s.remembered_x = -1);
        self.put_insertion_position_in_view(this);
        if self.rd(|s| s.flags) & flag::NOTIFY_ON_CHANGE != 0 {
            util::notify(this, notify::CHANGED, 0, 0);
        }
        true
    }

    // -----------------------------------------------------------------
    // Insertion position and selection
    // -----------------------------------------------------------------

    /// SetInsertionIndex(index): the text length for -1 or past the end;
    /// line and column through the vtable; `InvalidateSelfAndParents`.
    pub fn set_insertion_index(&self, this: &dyn WinTextEditInterface, index: u32) -> bool {
        let len = self.text_len();
        let i = if index == u32::MAX || (u64::from(len)) < u64::from(index) { len } else { index };
        self.upd(|s| s.index = i);
        let (line, col) = this.get_line_and_column_from_index(i);
        self.upd(|s| s.line = line);
        self.upd(|s| s.column = col);
        this.invalidate_self_and_parents();
        true
    }

    /// SetInsertionLineAndColumn(line, column): clamped to the last line
    /// and the line's character count; the index through the vtable. All 0
    /// without lines. No repaint.
    pub fn set_insertion_line_and_column(&self, this: &dyn WinTextEditInterface, line: u32, column: u32) -> bool {
        let count = self.line_count() as u64;
        if count == 0 {
            self.upd(|s| s.index = 0);
            self.upd(|s| s.line = 0);
            self.upd(|s| s.column = 0);
            return true;
        }
        let l = if count > u64::from(line) { line } else { (count.trunc::<u32>()).wrapping_sub(1) };
        let n = this.get_character_count_of_line(l);
        let c = if n < column { n } else { column };
        self.upd(|s| s.line = l);
        self.upd(|s| s.column = c);
        let (_, idx) = this.get_index_from_line_and_column(l, c);
        self.upd(|s| s.index = idx);
        true
    }

    /// The clamp and the line/column update the Increment* functions end
    /// with: negative indices become 0, indices past the end the length;
    /// `GetLineAndColumnFromIndex` through the vtable.
    fn finish_increment(&self, this: &dyn WinTextEditInterface, v: u32) {
        let mut v = v;
        if (v.cast_signed()) < 0 {
            v = 0;
            self.upd(|s| s.index = v);
        } else if (u64::from(self.text_len())) < u64::from(v) {
            v = self.text_len();
            self.upd(|s| s.index = v);
        }
        let (line, col) = this.get_line_and_column_from_index(v);
        self.upd(|s| s.line = line);
        self.upd(|s| s.column = col);
    }

    /// IncrementInsertionPosition(characters): code pages 8 and 100 step
    /// character by character (`GetCharLength` / `GetPreviousCharLength`); other
    /// code pages add the count.
    pub fn increment_insertion_position(&self, this: &dyn WinTextEditInterface, n: i32) {
        let cp = self.rd(|s| s.code_page);
        if cp == 100 || cp == CP_UTF8_PAGE {
            if n > 0 {
                for _ in 0..n {
                    let i = self.rd(|s| s.index);
                    let t = self.text();
                    let l = string_helpers::get_char_length(
                        t.get(i as usize..).unwrap_or(&[]),
                        (t.len().trunc::<u32>()).wrapping_sub(i),
                        cp,
                    );
                    {
                        let v = l.wrapping_add(self.rd(|s| s.index));
                        self.upd(|s| s.index = v);
                    };
                }
            } else if n < 0 {
                for _ in 0..n.unsigned_abs() {
                    let i = self.rd(|s| s.index);
                    let t = self.text();
                    let l = string_helpers::get_previous_char_length(&t, i as usize, i, cp);
                    {
                        let v = self.rd(|s| s.index).wrapping_sub(l);
                        self.upd(|s| s.index = v);
                    };
                }
            }
        } else {
            {
                let v = self.rd(|s| s.index).wrapping_add(n.cast_unsigned());
                self.upd(|s| s.index = v);
            };
        }
        self.finish_increment(this, self.rd(|s| s.index));
    }

    /// IncrementInsertionPositionByComposedCharacter(characters) (main
    /// vtable only): code page 8 and code pages from 100 step by composed
    /// characters; others add the count.
    pub fn increment_insertion_position_by_composed_character(&self, this: &dyn WinTextEditInterface, n: i32) {
        let cp = self.rd(|s| s.code_page);
        if cp != CP_UTF8_PAGE && cp < 100 {
            {
                let v = self.rd(|s| s.index).wrapping_add(n.cast_unsigned());
                self.upd(|s| s.index = v);
            };
        } else if n > 0 {
            for _ in 0..n {
                let i = self.rd(|s| s.index);
                let t = self.text();
                let l = string_helpers::get_composed_char_length(
                    t.get(i as usize..).unwrap_or(&[]),
                    (t.len().trunc::<u32>()).wrapping_sub(i),
                    cp,
                );
                {
                    let v = self.rd(|s| s.index).wrapping_add(l);
                    self.upd(|s| s.index = v);
                };
            }
        } else if n < 0 {
            for _ in 0..n.unsigned_abs() {
                let i = self.rd(|s| s.index);
                let t = self.text();
                let l = string_helpers::get_previous_composed_char_length(&t, i as usize, i, cp);
                {
                    let v = self.rd(|s| s.index).wrapping_sub(l);
                    self.upd(|s| s.index = v);
                };
            }
        }
        self.finish_increment(this, self.rd(|s| s.index));
    }

    /// IncrementInsertionPositionByWord(words): forward, to the character
    /// after the next space or newline that is followed by a non-blank (the
    /// end when there is none); backward, to the start of the previous word
    /// (0 when there is none).
    // Both signs run their own long scan; a `match` on the ordering would not read better.
    #[allow(clippy::comparison_chain)]
    pub fn increment_insertion_position_by_word(&self, this: &dyn WinTextEditInterface, n: i32) {
        let t = self.text();
        if t.is_empty() {
            return;
        }
        let at = |i: i64| -> u8 { if i < 0 { 0 } else { t.get(i.wrap::<usize>()).copied().unwrap_or(0) } };
        let blank = |c: u8| c == b' ' || c == b'\n';
        let len = t.len().trunc::<u32>();
        let mut v: u32;
        if n > 0 {
            v = self.rd(|s| s.index);
            let mut k = 0;
            loop {
                let last = len.wrapping_sub(1).cast_signed();
                if (v.cast_signed()) >= last {
                    v = len;
                    self.upd(|s| s.index = v);
                    break;
                }
                let mut i = i64::from(v.cast_signed());
                let end = i64::from(last);
                let mut found = None;
                while i < end {
                    let c = at(i);
                    if blank(c) {
                        i += 1;
                        if !blank(at(i)) {
                            found = Some(i);
                            break;
                        }
                    } else {
                        i += 1;
                    }
                }
                if let Some(i) = found {
                    v = i.trunc::<u32>();
                    self.upd(|s| s.index = v);
                    k += 1;
                    if k >= n {
                        break;
                    }
                } else {
                    v = len;
                    self.upd(|s| s.index = v);
                    break;
                }
            }
        } else if n < 0 {
            v = self.rd(|s| s.index);
            let mut k = 0;
            loop {
                let first = (v.cast_signed()).wrapping_sub(1);
                if first <= 0 {
                    v = 0;
                    self.upd(|s| s.index = 0);
                    break;
                }
                let mut rcx = i64::from(first);
                let mut rbx = i64::from((v.cast_signed()).wrapping_sub(2));
                let mut found = None;
                loop {
                    if blank(at(rbx)) && !blank(at(rcx)) {
                        found = Some(rcx);
                        break;
                    }
                    rcx -= 1;
                    rbx -= 1;
                    if (rcx.trunc::<i32>()) <= 0 {
                        break;
                    }
                }
                if let Some(i) = found {
                    v = i.trunc::<u32>();
                    self.upd(|s| s.index = v);
                    k -= 1;
                    if k <= n {
                        break;
                    }
                } else {
                    v = 0;
                    self.upd(|s| s.index = 0);
                    break;
                }
            }
        } else {
            return;
        }
        self.finish_increment(this, v);
    }

    /// SetSelection(anchor, end): both clamped to the length; the insertion
    /// index moves to the end; `InvalidateSelfAndParents`.
    pub fn set_selection(&self, this: &dyn WinTextEditInterface, start: u32, end: u32) -> bool {
        let len = self.text_len();
        let a = if (u64::from(len)) < u64::from(start) { len } else { start };
        let b = if (u64::from(len)) < u64::from(end) { len } else { end };
        self.upd(|s| s.sel_start = a);
        self.upd(|s| s.sel_end = b);
        self.upd(|s| s.index = b);
        let (line, col) = this.get_line_and_column_from_index(b);
        self.upd(|s| s.line = line);
        self.upd(|s| s.column = col);
        this.invalidate_self_and_parents();
        true
    }

    /// `SelectCurrentWord`: selects the word around the insertion index (on
    /// a blank, the word ending just before it); false for an empty text.
    pub(super) fn select_current_word(&self, this: &dyn WinTextEditInterface) -> bool {
        let t = self.text();
        if t.is_empty() {
            return false;
        }
        let at = |i: u32| t.get(i as usize).copied().unwrap_or(0);
        let blank = |c: u8| c == b'\n' || c == b' ';
        let idx = self.rd(|s| s.index);
        let mut s;
        if blank(at(idx)) {
            if idx == 0 {
                self.put_insertion_position_in_view(this);
                return true;
            }
            let p = idx - 1;
            if blank(at(p)) {
                self.put_insertion_position_in_view(this);
                return true;
            }
            self.upd(|s| s.index = p);
            self.upd(|s| s.sel_end = p);
            self.upd(|s| s.sel_start = p);
            s = p;
        } else {
            s = self.rd(|s| s.sel_start);
        }
        while s != 0 {
            let k = s - 1;
            if blank(at(k)) {
                break;
            }
            self.upd(|s| s.sel_start = k);
            s = k;
        }
        let mut e = self.rd(|s| s.sel_end);
        while (t.len() as u64) > u64::from(e) {
            if blank(at(e)) {
                break;
            }
            e = e.wrapping_add(1);
            self.upd(|s| s.sel_end = e);
            self.upd(|s| s.index = e);
        }
        self.fix_insertion_position_if_broken(this);
        self.put_insertion_position_in_view(this);
        true
    }

    /// `MoveInsertionPositionToBeforeReturnIfNecessary`: a caret right after
    /// a '\n' (not at column 0) moves before it.
    pub(super) fn move_insertion_position_to_before_return_if_necessary(&self) {
        let i = self.rd(|s| s.index);
        let c = self.rd(|s| s.column);
        if i == 0 || c == 0 {
            return;
        }
        let prev = self.text.borrow().get((i - 1) as usize).copied().unwrap_or(0);
        if prev == b'\n' {
            self.upd(|s| s.column = c - 1);
            self.upd(|s| s.index = i - 1);
        }
    }
}

/// Code page 8 (UTF-8) as the edit compares it.
const CP_UTF8_PAGE: i32 = string_helpers::CP_UTF8;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn libcxx_find_and_rfind() {
        let t = b"abcabc";
        assert_eq!(str_find(t, b"bc", 0), Some(1));
        assert_eq!(str_find(t, b"bc", 2), Some(4));
        assert_eq!(str_find(t, b"zz", 0), None);
        assert_eq!(str_find(t, b"", 3), Some(3));
        assert_eq!(str_find(t, b"a", 7), None);
        assert_eq!(str_rfind(t, b"bc", 6), Some(4));
        assert_eq!(str_rfind(t, b"bc", 3), Some(1));
        assert_eq!(str_rfind(t, b"bc", 4), Some(4));
        assert_eq!(str_rfind(t, b"", 2), Some(2));
    }

    #[test]
    fn flag_adjustments() {
        assert_eq!(WinTextEditData::adjusted_flags(DIRECTOR_CTOR_FLAGS), DEFAULT_FLAGS);
        assert_eq!(
            WinTextEditData::adjusted_flags(flag::PASSWORD_MODE | flag::WRAPPED | flag::HSCROLLBAR),
            flag::PASSWORD_MODE | flag::SINGLE_LINE
        );
        assert_eq!(WinTextEditData::adjusted_flags(flag::SINGLE_LINE | flag::WRAPPED), flag::SINGLE_LINE);
        assert_eq!(WinTextEditData::adjusted_flags(flag::HSCROLLBAR), flag::HSCROLLBAR);
    }
}
