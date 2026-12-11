//! The score text format and the cells it describes.
//! Score format (`parse_score`). Lines are split on CR, which is kept at the end of each line and is white space for `sscanf`:
//! ```text
//! version 7
//! #  vol pri min max rows cols tempo BPB SelX SelY QuanX QuanY DifX DifY   <- skipped
//!    714  0   2   4   11   3   218   2   2    16   2     0     0    0     <- header
//! #  vol rand? LR FB rand? fin fout dly rand? loop loop? quant prob pitchL pitchH fast? groupID stereo? filename exclusion cells  <- skipped
//!    1024 0 512 512 0 0 0 0 0 8 0 0 13 5 8 0 1 0 am_x_bec82bdc.xa (0,5) (1,5)  <- one line per cell, row-major
//! ```
//! - The text must begin with `version` (case-sensitive). The version number is the rest of that line, parsed as an unsigned integer. Version 7 reads 18 ints per cell (including `stereo?`); versions 5 and 6 read 17 (no stereo, so stereo is false). Any other version parses nothing and the score keeps its defaults.
//! - Header: 14 tab-separated ints, read in the order vol, pri, min, max, rows, cols, tempo, BPB, `SelX`, `SelY`, `QuanX`, `QuanY`, `DifX`, `DifY` into the [`ScoreHeader`] fields of the same name.
//! - Cell: 18 tab-separated ints, then the file name. In order: vol, vol rand?, LR (pan X), FB (pan Z), pan rand?, fade in, fade out, delay, delay rand?, loop length, loop? (whether the sample is looped), quantize, probability, pitch low, pitch high, fast timer?, group id, stereo?.
//! - Exclusion cells: after the ints, `(x,y)` pairs. The line is cut at `(` and `)` and each part is parsed as `%d,%d`; x is the column and y the row of the excluded cell.
//! - A cell named `NONE` (any case) is deleted, so its grid slot stays empty.
//!   Quirk: a malformed cell line (one shipped score has 11 version-7 lines with only 17 ints) stores the ints it got and keeps the cell's constructor defaults for the rest. Its file name stays empty, so the cell is kept rather than treated as NONE. The boolean and exclusion temporaries keep the values of the previous cell, because they are shared across the whole parse.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::com::Object;
use crate::rzutil;

use super::IID_IFRESHCELL;
use super::scan::{self, Conv};
use super::tables;
use framework::cast::*;

/// Size of the cell grid of a score (and of the cell player grid of a
/// player): 64 x 64 slots, row stride 64.
pub const GRID: usize = 64;

/// Flat slot of (row, col) as the original indexes it, or None when it lies
/// outside the 4096 slots (the original would read/write past the array).
pub fn grid_index(row: i64, col: i64) -> Option<usize> {
    let i = row.wrapping_mul(GRID.wrap::<i64>()).wrapping_add(col);
    (0..(GRID * GRID).wrap::<i64>()).contains(&i).then_some(i.wrap::<usize>())
}

/// IntPoint of an exclusion cell: x = column, y = row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CellPoint {
    pub x: i32,
    pub y: i32,
}

// ---------------------------------------------------------------------------
// cFreshCell
// ---------------------------------------------------------------------------

/// Plain-data state of a [`FreshCell`]. Fields change at run time: Start stores
/// the sound id, `ProbOfCellStarting` clamps the probability, `AutoPan` may set
/// pan-is-random.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CellState {
    pub(crate) snd_id: u32,
    pub(crate) filename: Vec<u8>,
    pub(crate) use_fast_timer: bool,
    pub(crate) volume: i32,
    pub(crate) pan_x: i32,
    pub(crate) pan_z: i32,
    pub(crate) vol_is_random: bool,
    pub(crate) pan_is_random: bool,
    pub(crate) fade_in_time: i32,
    pub(crate) fade_out_time: i32,
    pub(crate) start_delay: i32,
    pub(crate) probability: i32,
    pub(crate) delay_is_random: bool,
    pub(crate) loop_length: i32,
    pub(crate) quantize: i32,
    pub(crate) sample_looped: bool,
    pub(crate) rand_pitch_shift_low: i32,
    pub(crate) rand_pitch_shift_high: i32,
    pub(crate) group_id: u32,
    pub(crate) stereo_sample: bool,
    pub(crate) exclusions: Vec<CellPoint>,
}

impl Default for CellState {
    fn default() -> Self {
        CellState {
            snd_id: 0,
            filename: Vec::new(),
            use_fast_timer: false,
            volume: 1024,
            pan_x: 512,
            pan_z: 512,
            vol_is_random: false,
            pan_is_random: false,
            fade_in_time: 0,
            fade_out_time: 0,
            start_delay: 0,
            probability: 0,
            delay_is_random: false,
            loop_length: 8,
            quantize: 0,
            sample_looped: true,
            rand_pitch_shift_low: 0,
            rand_pitch_shift_high: 0,
            group_id: 0,
            stereo_sample: false,
            exclusions: Vec::new(),
        }
    }
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<CellState>();
};

/// cFreshCell: a score cell; its state sits behind one `RefCell` (never borrowed across calls out).
pub struct FreshCell {
    st: RefCell<CellState>,
}

impl FreshCell {
    /// Creates a new cell with default values, shared behind an `Rc`.
    pub fn new() -> Rc<Self> {
        Rc::new(FreshCell { st: RefCell::new(CellState::default()) })
    }

    pub fn me(self: &Rc<Self>) -> Rc<FreshCell> {
        Rc::clone(self)
    }

    // Getters (vtable f18..fb0).
    pub fn get_snd_id(&self) -> u32 {
        self.st.borrow().snd_id
    }
    /// `GetFilename`: the EngineString (bytes).
    pub fn get_filename(&self) -> Vec<u8> {
        self.st.borrow().filename.clone()
    }
    /// The file name for display (lossy UTF-8).
    pub fn filename_lossy(&self) -> String {
        String::from_utf8_lossy(&self.st.borrow().filename).into_owned()
    }
    pub fn get_use_fast_timer(&self) -> bool {
        self.st.borrow().use_fast_timer
    }
    pub fn get_volume(&self) -> i32 {
        self.st.borrow().volume
    }
    pub fn get_pan_x(&self) -> i32 {
        self.st.borrow().pan_x
    }
    pub fn get_pan_z(&self) -> i32 {
        self.st.borrow().pan_z
    }
    pub fn get_vol_is_random(&self) -> bool {
        self.st.borrow().vol_is_random
    }
    pub fn get_pan_is_random(&self) -> bool {
        self.st.borrow().pan_is_random
    }
    pub fn get_fade_in_time(&self) -> i32 {
        self.st.borrow().fade_in_time
    }
    pub fn get_fade_out_time(&self) -> i32 {
        self.st.borrow().fade_out_time
    }
    pub fn get_start_delay(&self) -> i32 {
        self.st.borrow().start_delay
    }
    pub fn get_probability(&self) -> i32 {
        self.st.borrow().probability
    }
    pub fn get_delay_is_random(&self) -> bool {
        self.st.borrow().delay_is_random
    }
    pub fn get_loop_length(&self) -> i32 {
        self.st.borrow().loop_length
    }
    pub fn get_quantize(&self) -> i32 {
        self.st.borrow().quantize
    }
    pub fn get_sample_looped(&self) -> bool {
        self.st.borrow().sample_looped
    }
    pub fn get_rand_pitch_shift_low(&self) -> i32 {
        self.st.borrow().rand_pitch_shift_low
    }
    pub fn get_rand_pitch_shift_high(&self) -> i32 {
        self.st.borrow().rand_pitch_shift_high
    }
    pub fn get_group_id(&self) -> u32 {
        self.st.borrow().group_id
    }
    pub fn get_stereo_sample(&self) -> bool {
        self.st.borrow().stereo_sample
    }
    /// The exclusion cells, as a list in file order.
    pub fn exclusions(&self) -> Vec<CellPoint> {
        self.st.borrow().exclusions.clone()
    }

    // Setters (vtable fb8..f150), all return true.
    pub fn set_snd_id(&self, v: u32) -> bool {
        self.st.borrow_mut().snd_id = v;
        true
    }
    pub fn set_filename(&self, v: &[u8]) -> bool {
        self.st.borrow_mut().filename = v.to_vec();
        true
    }
    pub fn set_use_fast_timer(&self, v: bool) -> bool {
        self.st.borrow_mut().use_fast_timer = v;
        true
    }
    pub fn set_volume(&self, v: i32) -> bool {
        self.st.borrow_mut().volume = v;
        true
    }
    pub fn set_pan_x(&self, v: i32) -> bool {
        self.st.borrow_mut().pan_x = v;
        true
    }
    pub fn set_pan_z(&self, v: i32) -> bool {
        self.st.borrow_mut().pan_z = v;
        true
    }
    pub fn set_vol_is_random(&self, v: bool) -> bool {
        self.st.borrow_mut().vol_is_random = v;
        true
    }
    pub fn set_pan_is_random(&self, v: bool) -> bool {
        self.st.borrow_mut().pan_is_random = v;
        true
    }
    pub fn set_fade_in_time(&self, v: i32) -> bool {
        self.st.borrow_mut().fade_in_time = v;
        true
    }
    pub fn set_fade_out_time(&self, v: i32) -> bool {
        self.st.borrow_mut().fade_out_time = v;
        true
    }
    pub fn set_start_delay(&self, v: i32) -> bool {
        self.st.borrow_mut().start_delay = v;
        true
    }
    pub fn set_probability(&self, v: i32) -> bool {
        self.st.borrow_mut().probability = v;
        true
    }
    pub fn set_delay_is_random(&self, v: bool) -> bool {
        self.st.borrow_mut().delay_is_random = v;
        true
    }
    pub fn set_loop_length(&self, v: i32) -> bool {
        self.st.borrow_mut().loop_length = v;
        true
    }
    pub fn set_quantize(&self, v: i32) -> bool {
        self.st.borrow_mut().quantize = v;
        true
    }
    pub fn set_sample_looped(&self, v: bool) -> bool {
        self.st.borrow_mut().sample_looped = v;
        true
    }
    pub fn set_rand_pitch_shift_low(&self, v: i32) -> bool {
        self.st.borrow_mut().rand_pitch_shift_low = v;
        true
    }
    pub fn set_rand_pitch_shift_high(&self, v: i32) -> bool {
        self.st.borrow_mut().rand_pitch_shift_high = v;
        true
    }
    pub fn set_group_id(&self, v: u32) -> bool {
        self.st.borrow_mut().group_id = v;
        true
    }
    pub fn set_stereo_sample(&self, v: bool) -> bool {
        self.st.borrow_mut().stereo_sample = v;
        true
    }
    /// Appends an exclusion cell (`push_back` on the list).
    pub fn add_exclusion(&self, p: CellPoint) {
        self.st.borrow_mut().exclusions.push(p);
    }
}

impl Object for FreshCell {
    // Registered class: answers the base interface and the cell interface.
    framework::interfaces! { FreshCell {
        dyn Object,
        id IID_IFRESHCELL => |s| s.clone() as framework::DynObj,
    } }
}

crate::concrete_face!(FreshCell = IID_IFRESHCELL);

// ---------------------------------------------------------------------------
// cFreshScore
// ---------------------------------------------------------------------------

/// The header fields of a score, named after the comment line in the shipped scores.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScoreHeader {
    /// The "vol" setting (1024): the player's master volume after Init, and a
    /// second volume factor in every cell volume.
    pub volume: i32,
    /// The "pri" setting (0): when non-zero, SetXPos/SetYPos snap the position to
    /// the selection grid and the beat engine may retire cells
    /// (`GetCellToSubtract`). 0 in every shipped score.
    pub pri: i32,
    /// The "min" setting (0): base of `GetMinCellsPlaying`.
    pub min_cells: i32,
    /// The "max" setting (4): base of `GetMaxCellsPlaying`.
    pub max_cells: i32,
    /// The `DifX` setting (0)
    pub dif_x: i32,
    /// The `DifY` setting (0)
    pub dif_y: i32,
    /// The `SelY` setting (2): row half-size of the selection area.
    pub sel_y: i32,
    /// The `SelX` setting (2): column half-size of the selection area.
    pub sel_x: i32,
    /// The "rows" setting (4)
    pub rows: i32,
    /// The "cols" setting (4)
    pub cols: i32,
    /// The "tempo" setting (120), beats per minute.
    pub tempo: i32,
    /// The "BPB" setting (8), beats per bar.
    pub beats_per_bar: i32,
    /// The `QuanX` setting (1): parsed, never read.
    pub quan_x: i32,
    /// The `QuanY` setting (1): parsed, never read.
    pub quan_y: i32,
    /// (0): the initial horizontal position, passed to `SetXPos` by Play; never parsed.
    pub start_x: i32,
    /// (0): the initial vertical position, passed to `SetYPos` by Play; never parsed.
    pub start_y: i32,
}

impl Default for ScoreHeader {
    fn default() -> Self {
        // Default header values, the initial state of a fresh score.
        ScoreHeader {
            volume: 1024,
            pri: 0,
            min_cells: 0,
            max_cells: 4,
            dif_x: 0,
            dif_y: 0,
            sel_y: 2,
            sel_x: 2,
            rows: 4,
            cols: 4,
            tempo: 120,
            beats_per_bar: 8,
            quan_x: 1,
            quan_y: 1,
            start_x: 0,
            start_y: 0,
        }
    }
}

/// cFreshScore (32848 bytes): header + 64x64 cell pointers.
pub struct FreshScore {
    header: Cell<ScoreHeader>,
    cells: RefCell<Vec<Option<Rc<FreshCell>>>>,
}

/// The `sscanf` temporaries of `ParseScore` that live in stack slots shared by
/// every cell of one parse (see the module header).
struct CellTemps {
    vol_rand: i32,
    pan_rand: i32,
    delay_rand: i32,
    looped: i32,
    fast: i32,
    stereo: i32,
    /// The `%d,%d` targets of the exclusion cells (-0x228 / -0x224).
    ex_x: i32,
    ex_y: i32,
}

impl FreshScore {
    /// `cFreshScore::cFreshScore` / `cFreshScore::Create`.
    pub fn new() -> Rc<Self> {
        Rc::new(FreshScore { header: Cell::new(ScoreHeader::default()), cells: RefCell::new(vec![None; GRID * GRID]) })
    }

    /// The header fields.
    pub fn header(&self) -> ScoreHeader {
        self.header.get()
    }

    /// Replaces the header (tests / tools; the original fills it only in
    /// `ParseScore`).
    pub fn set_header(&self, h: ScoreHeader) {
        self.header.set(h);
    }

    /// `cFreshScore::GetCell(row`, col, unused) (vtable f18): slot
    /// `row * 64 + col` of the flat grid (None outside the 4096 slots).
    pub fn get_cell(&self, row: u32, col: u32, _u: u32) -> Option<Rc<FreshCell>> {
        let i = grid_index(i64::from(row), i64::from(col))?;
        self.cells.borrow()[i].clone()
    }

    /// Stores a cell (tests / tools).
    pub fn set_cell(&self, row: u32, col: u32, cell: Option<Rc<FreshCell>>) {
        if let Some(i) = grid_index(i64::from(row), i64::from(col)) {
            self.cells.borrow_mut()[i] = cell;
        }
    }

    /// Loads a score from a byte buffer (a record or file). Returns false when the buffer is empty. Otherwise the text up to the first NUL is parsed, and the result is true whatever the parse found.
    pub fn load_score_data(&self, bytes: &[u8]) -> bool {
        if bytes.is_empty() {
            return false;
        }
        self.parse_score(scan::from_char(bytes));
        true
    }

    /// Loads a score from the file at `path`. Returns false if the file cannot be opened for reading or is empty.
    pub fn load_score_file(&self, path: &str) -> bool {
        match std::fs::read(path) {
            Ok(d) => self.load_score_data(&d),
            Err(_) => false,
        }
    }

    /// Parses score text into this score. Always returns true.
    pub fn parse_score(&self, text: &[u8]) -> bool {
        let mut s = text.to_vec();
        if !scan::begins_with(&s, b"version") {
            return true;
        }
        let _ = scan::split_token(&mut s, b"version");
        let line = scan::split_token(&mut s, b"\n");
        let version = rzutil::convert_to_uint32(&String::from_utf8_lossy(&line));
        if version == 7 {
            self.parse_body(&mut s, true);
        } else if version.wrapping_sub(5) <= 1 {
            self.parse_body(&mut s, false);
        }
        true
    }

    /// Both branches of `ParseScore` after the version line; `v7` selects the
    /// 18-int cell format.
    fn parse_body(&self, s: &mut Vec<u8>, wide_format: bool) {
        // Comment line, header line, sscanf, cell comment line.
        let _ = scan::split_token(s, b"\n");
        let line = scan::split_token(s, b"\n");
        let mut h = self.header.get();
        scan::sscanf(
            &line,
            b"\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\n",
            &mut [
                Conv::Int(&mut h.volume),
                Conv::Int(&mut h.pri),
                Conv::Int(&mut h.min_cells),
                Conv::Int(&mut h.max_cells),
                Conv::Int(&mut h.rows),
                Conv::Int(&mut h.cols),
                Conv::Int(&mut h.tempo),
                Conv::Int(&mut h.beats_per_bar),
                Conv::Int(&mut h.sel_x),
                Conv::Int(&mut h.sel_y),
                Conv::Int(&mut h.quan_x),
                Conv::Int(&mut h.quan_y),
                Conv::Int(&mut h.dif_x),
                Conv::Int(&mut h.dif_y),
            ],
        );
        // With no columns the cell loop below never reaches a slot past the grid, so a huge row
        // count would survive it and every rows x cols loop (this one, and the player's on each
        // beat) would spin through up to 2^31 empty rows. Rows past the grid are dropped, as the
        // overflow check below does when columns exist.
        if h.cols <= 0 && h.rows > GRID.trunc::<i32>() {
            h.rows = GRID.trunc::<i32>();
        }
        self.header.set(h);
        let _ = scan::split_token(s, b"\n");

        // Uninitialised stack in the original for the first cell; 0 here.
        let mut t =
            CellTemps { vol_rand: 0, pan_rand: 0, delay_rand: 0, looped: 0, fast: 0, stereo: 0, ex_x: 0, ex_y: 0 };
        // The loops re-read rows/cols from the score each time.
        let mut row = 0i64;
        'grid: while row < i64::from(self.header.get().rows) {
            let mut col = 0i64;
            while col < i64::from(self.header.get().cols) {
                // A cell past the 64x64 array (row*64 + col >= 4096) would write out of bounds, corrupting memory or crashing on huge headers. Here parsing stops at that cell and the header shrinks to what was stored: the rows before it, or one row of 4096 when row 0 overflows. This keeps every rows x cols loop of the player inside the grid.
                let Some(i) = grid_index(row, col) else {
                    let mut h = self.header.get();
                    if row == 0 {
                        h.rows = 1;
                        h.cols = (GRID * GRID).trunc::<i32>();
                    } else {
                        h.rows = row.trunc::<i32>();
                    }
                    self.header.set(h);
                    break 'grid;
                };
                let cell = self.parse_cell(s, wide_format, &mut t);
                self.cells.borrow_mut()[i] = cell;
                col += 1;
            }
            row += 1;
        }
    }

    /// One cell line: returns None for a NONE cell.
    fn parse_cell(&self, s: &mut Vec<u8>, wide_format: bool, t: &mut CellTemps) -> Option<Rc<FreshCell>> {
        let cell = FreshCell::new();
        let mut line = scan::split_token(s, b"\n");
        // memset of the 256-byte %s buffer.
        let mut name: Vec<u8> = Vec::new();
        let (mut vol, mut pan_x, mut pan_z) = (cell.st.borrow().volume, cell.st.borrow().pan_x, cell.st.borrow().pan_z);
        let (mut fin, mut fout, mut dly) =
            (cell.st.borrow().fade_in_time, cell.st.borrow().fade_out_time, cell.st.borrow().start_delay);
        let (mut loop_len, mut quant, mut prob) =
            (cell.st.borrow().loop_length, cell.st.borrow().quantize, cell.st.borrow().probability);
        let (mut plo, mut phi) = (cell.st.borrow().rand_pitch_shift_low, cell.st.borrow().rand_pitch_shift_high);
        let mut group = cell.st.borrow().group_id.cast_signed();
        if wide_format {
            scan::sscanf(
                &line,
                b"\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%s",
                &mut [
                    Conv::Int(&mut vol),
                    Conv::Int(&mut t.vol_rand),
                    Conv::Int(&mut pan_x),
                    Conv::Int(&mut pan_z),
                    Conv::Int(&mut t.pan_rand),
                    Conv::Int(&mut fin),
                    Conv::Int(&mut fout),
                    Conv::Int(&mut dly),
                    Conv::Int(&mut t.delay_rand),
                    Conv::Int(&mut loop_len),
                    Conv::Int(&mut t.looped),
                    Conv::Int(&mut quant),
                    Conv::Int(&mut prob),
                    Conv::Int(&mut plo),
                    Conv::Int(&mut phi),
                    Conv::Int(&mut t.fast),
                    Conv::Int(&mut group),
                    Conv::Int(&mut t.stereo),
                    Conv::Str(&mut name),
                ],
            );
        } else {
            scan::sscanf(
                &line,
                b"\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%s",
                &mut [
                    Conv::Int(&mut vol),
                    Conv::Int(&mut t.vol_rand),
                    Conv::Int(&mut pan_x),
                    Conv::Int(&mut pan_z),
                    Conv::Int(&mut t.pan_rand),
                    Conv::Int(&mut fin),
                    Conv::Int(&mut fout),
                    Conv::Int(&mut dly),
                    Conv::Int(&mut t.delay_rand),
                    Conv::Int(&mut loop_len),
                    Conv::Int(&mut t.looped),
                    Conv::Int(&mut quant),
                    Conv::Int(&mut prob),
                    Conv::Int(&mut plo),
                    Conv::Int(&mut phi),
                    Conv::Int(&mut t.fast),
                    Conv::Int(&mut group),
                    Conv::Str(&mut name),
                ],
            );
        }
        cell.st.borrow_mut().volume = vol;
        cell.st.borrow_mut().pan_x = pan_x;
        cell.st.borrow_mut().pan_z = pan_z;
        cell.st.borrow_mut().fade_in_time = fin;
        cell.st.borrow_mut().fade_out_time = fout;
        cell.st.borrow_mut().start_delay = dly;
        cell.st.borrow_mut().loop_length = loop_len;
        cell.st.borrow_mut().quantize = quant;
        cell.st.borrow_mut().probability = prob;
        cell.st.borrow_mut().rand_pitch_shift_low = plo;
        cell.st.borrow_mut().rand_pitch_shift_high = phi;
        cell.st.borrow_mut().group_id = group.cast_unsigned();
        // `setne` into the bool fields, in the order of the binary.
        cell.st.borrow_mut().pan_is_random = t.pan_rand != 0;
        cell.st.borrow_mut().vol_is_random = t.vol_rand != 0;
        cell.st.borrow_mut().delay_is_random = t.delay_rand != 0;
        cell.st.borrow_mut().sample_looped = t.looped != 0;
        cell.st.borrow_mut().use_fast_timer = t.fast != 0;
        cell.st.borrow_mut().stereo_sample = wide_format && t.stereo != 0;

        // Exclusion cells: SplitToken("(") then, while that token is not
        // empty, SplitToken(")") -> "%d,%d" -> push_back, SplitToken("(").
        let mut tok = scan::split_token(&mut line, b"(");
        while !tok.is_empty() {
            let inner = scan::split_token(&mut line, b")");
            scan::sscanf(&inner, b"%d,%d", &mut [Conv::Int(&mut t.ex_x), Conv::Int(&mut t.ex_y)]);
            cell.add_exclusion(CellPoint { x: t.ex_x, y: t.ex_y });
            tok = scan::split_token(&mut line, b"(");
        }

        // File name (strlen of the %s buffer), then the NONE test on an
        // upper-cased copy (the cell keeps the original case).
        let name = scan::from_char(&name).to_vec();
        cell.set_filename(&name);
        // The "NONE" EngineString is built over the %d,%d slots (stale values
        // for the next cell's failed pairs): the halves of its vtable
        // pointer, a fixed value since the executable is not PIE.
        t.ex_x = tables::STRING_VTABLE_LO;
        t.ex_y = tables::STRING_VTABLE_HI;
        if name.eq_ignore_ascii_case(b"NONE") { None } else { Some(cell) }
    }

    /// Number of non-empty slots inside rows x cols (diagnostics).
    pub fn num_cells(&self) -> usize {
        let h = self.header.get();
        let mut n = 0;
        for r in 0..h.rows.max(0).cast_unsigned() {
            for c in 0..h.cols.max(0).cast_unsigned() {
                n += usize::from(self.get_cell(r, c, 0).is_some());
            }
        }
        n
    }
}

impl Object for FreshScore {
    // Registered class: answers only the base interface.
    framework::interfaces! { FreshScore {
        dyn Object,
    } }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn cell_state_is_send_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<CellState>();
    }

    #[test]
    fn cell_defaults_and_setters() {
        let c = FreshCell::new();
        assert_eq!((c.get_volume(), c.get_pan_x(), c.get_loop_length()), (1024, 512, 8));
        assert!(c.get_sample_looped() && !c.get_stereo_sample());
        c.set_probability(7);
        c.add_exclusion(CellPoint { x: 1, y: 2 });
        c.set_filename(b"a.xa");
        assert_eq!(c.get_probability(), 7);
        assert_eq!(c.exclusions(), vec![CellPoint { x: 1, y: 2 }]);
        assert_eq!(c.filename_lossy(), "a.xa");
    }
}
