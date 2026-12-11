//! The monochrome rasterizer of `FreeType` 2.0.4 (src/raster/ftraster.c, the
//! `raster1` renderer), as compiled into the game.
//!
//! Build parameters read from the binary: `Long` is 64-bit here (imulq /
//! idivq in _`Line_Up`, 8-byte pool slots), the render pool is the library's
//! 32768 bytes (_`FT_New_Library`), so 4096 Longs; a profile header takes
//! `AlignProfileSize` = 8 Longs (_`End_Profile` adds 0x40); dropout control is
//! always mode 2 (_`Render_Glyph` stores 2) and the anti-aliased (5 levels)
//! mode is not compiled in. The pool is modelled slot by slot because its
//! size decides when a band overflows and has to be split: profile headers
//! occupy 8 slots, scanline crossings one slot each, y-turns are stored
//! from the end. `SMulDiv` is `FT_MulDiv` on 32-bit arguments (`FT_Long`), the
//! other arithmetic of the profile builder is 64-bit.
//!
//! `FT_F26Dot6` is an unsigned 32-bit type in this build: a profile's X
//! (TProfile.X) is stored as u32 by Update, `InsNew` and Sort compare it
//! unsigned (`jb`), `Draw_Sweep` orders a span's ends with cmovb/cmova, and
//! the sweep functions receive and process their ends as u32 (32-bit
//! CEILING/FLOOR, unsigned compares, logical TRUNC). A crossing left of
//! the first pixel centre (negative after SCALED) therefore counts as a
//! huge coordinate: such spans run to the right edge of the bitmap and
//! a square exactly covering pixel (0,0) renders nothing. This is what
//! the game draws, so it is kept.

use super::calc::mul_div;
use super::outline::{Outline, flags, tag};
use framework::cast::*;

/// The target of the monochrome renderer: 1 bit per pixel, MSB first,
/// rows from the top (positive pitch).
pub struct MonoTarget<'a> {
    pub rows: i32,
    pub width: i32,
    pub pitch: i32,
    pub buffer: &'a mut [u8],
}

const POOL_LONGS: usize = 32768 / 8;
const ALIGN_PROFILE: usize = 8;
const MAX_BEZIER: usize = 32;
const PIXEL_BITS: i32 = 6;
const NIL: usize = usize::MAX;

/// `Raster_Err`_* of this build (module base 0x800, as _`Line_Up` stores
/// 0x862 for an overflow).
const ERR_OVERFLOW: i32 = 0x862;
const ERR_NEG_HEIGHT: i32 = 0x863;
const ERR_INVALID: i32 = 0x814;

const SUCCESS: bool = false;
const FAILURE: bool = true;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Unknown,
    Ascending,
    Descending,
}

#[derive(Clone, Copy)]
struct Profile {
    /// TProfile.X: `FT_F26Dot6`, unsigned 32-bit in this build.
    x: u32,
    link: usize,
    /// Pool index of the profile's current crossing.
    offset: isize,
    flow: i32,
    height: i64,
    start: i64,
    count_l: u32,
    next: usize,
}

impl Default for Profile {
    fn default() -> Self {
        Profile { x: 0, link: NIL, offset: 0, flow: 0, height: 0, start: 0, count_l: 0, next: NIL }
    }
}

#[derive(Clone, Copy, Default)]
struct TPoint {
    x: i64,
    y: i64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sweep {
    Vertical,
    Horizontal,
}

/// A list head or the `link` field of a profile (the `PProfile*` the C
/// list functions walk).
#[derive(Clone, Copy)]
enum Slot {
    Head(usize),
    Link(usize),
}

struct Raster<'a> {
    precision_bits: i32,
    precision: i64,
    precision_half: i64,
    precision_shift: i32,
    precision_step: i64,
    precision_jitter: i64,
    scale_shift: i32,
    pool: Vec<i64>,
    /// Profile headers, indexed by their pool position.
    profiles: Vec<Profile>,
    size_buff: usize,
    max_buff: usize,
    top: usize,
    error: i32,
    num_turns: usize,
    arcs: [TPoint; 3 * MAX_BEZIER + 1],
    arc: isize,
    b_width: u16,
    last_x: i64,
    last_y: i64,
    min_y: i64,
    max_y: i64,
    num_profs: u16,
    fresh: bool,
    joint: bool,
    c_profile: usize,
    f_profile: usize,
    g_profile: usize,
    state: State,
    outline: &'a Outline,
    target: MonoTarget<'a>,
    trace_ofs: i64,
    trace_incr: i16,
    sweep: Sweep,
    drop_out_control: u8,
    second_pass: bool,
    band_stack: [(i16, i16); 16],
    band_top: i32,
    /// The three lists of `Draw_Sweep`: wait, `draw_left`, `draw_right`.
    heads: [usize; 3],
}

impl Raster<'_> {
    fn floor(&self, x: i64) -> i64 {
        x & -self.precision
    }
    fn ceiling(&self, x: i64) -> i64 {
        (x + self.precision - 1) & -self.precision
    }
    fn trunc(&self, x: i64) -> i64 {
        x >> self.precision_bits
    }
    fn frac(&self, x: i64) -> i64 {
        x & (self.precision - 1)
    }
    /// SCALED on an `FT_Pos` (32-bit) coordinate.
    fn scaled(&self, x: i32) -> i64 {
        i64::from((x.wrapping_shl(self.scale_shift.cast_unsigned())).wrapping_sub(self.precision_half.trunc::<i32>()))
    }

    fn set_high_precision(&mut self, high: bool) {
        if high {
            self.precision_bits = 10;
            self.precision_step = 128;
            self.precision_jitter = 24;
        } else {
            self.precision_bits = 6;
            self.precision_step = 32;
            self.precision_jitter = 2;
        }
        self.precision = 1 << self.precision_bits;
        self.precision_half = self.precision / 2;
        self.precision_shift = self.precision_bits - PIXEL_BITS;
    }

    fn new_profile(&mut self, a_state: State) -> bool {
        if self.f_profile == NIL {
            self.c_profile = self.top;
            self.f_profile = self.c_profile;
            self.top += ALIGN_PROFILE;
        }
        if self.top >= self.max_buff {
            self.error = ERR_OVERFLOW;
            return FAILURE;
        }
        let top = self.top.cast_signed();
        let p = &mut self.profiles[self.c_profile];
        match a_state {
            State::Ascending => p.flow = 1,
            State::Descending => p.flow = -1,
            State::Unknown => {
                self.error = ERR_INVALID;
                return FAILURE;
            }
        }
        p.start = 0;
        p.height = 0;
        p.offset = top;
        p.link = NIL;
        p.next = NIL;
        if self.g_profile == NIL {
            self.g_profile = self.c_profile;
        }
        self.state = a_state;
        self.fresh = true;
        self.joint = false;
        SUCCESS
    }

    fn end_profile(&mut self) -> bool {
        let h = self.top.wrap::<i64>() - self.profiles[self.c_profile].offset as i64;
        if h < 0 {
            self.error = ERR_NEG_HEIGHT;
            return FAILURE;
        }
        if h > 0 {
            let old = self.c_profile;
            self.profiles[old].height = h;
            self.c_profile = self.top;
            self.top += ALIGN_PROFILE;
            let top = self.top.cast_signed();
            self.profiles[self.c_profile].height = 0;
            self.profiles[self.c_profile].offset = top;
            self.profiles[old].next = self.c_profile;
            self.num_profs = self.num_profs.wrapping_add(1);
        }
        if self.top >= self.max_buff {
            self.error = ERR_OVERFLOW;
            return FAILURE;
        }
        self.joint = false;
        SUCCESS
    }

    fn turn(&self, k: usize) -> i64 {
        self.pool[self.size_buff - k]
    }

    fn insert_y_turn(&mut self, mut y: i64) -> bool {
        // y_turns[n] = sizeBuff[n - numTurns]
        let base = self.size_buff - self.num_turns;
        let mut n = self.num_turns.cast_signed() - 1;
        while n >= 0 && y < self.pool[base + n.cast_unsigned()] {
            n -= 1;
        }
        if n >= 0 && y > self.pool[base + n.cast_unsigned()] {
            while n >= 0 {
                let y2 = self.pool[base + n.cast_unsigned()];
                self.pool[base + n.cast_unsigned()] = y;
                y = y2;
                n -= 1;
            }
        }
        if n < 0 {
            if self.max_buff <= self.top {
                self.error = ERR_OVERFLOW;
                return FAILURE;
            }
            self.max_buff -= 1;
            self.num_turns += 1;
            let at = self.size_buff - self.num_turns;
            self.pool[at] = y;
        }
        SUCCESS
    }

    fn finalize_profile_table(&mut self) -> bool {
        let mut n = self.num_profs;
        if n > 1 {
            let mut p = self.f_profile;
            while n > 0 {
                let pr = self.profiles[p];
                let link = if n > 1 { (pr.offset as i64 + pr.height).wrap::<usize>() } else { NIL };
                self.profiles[p].link = link;
                let (bottom, top);
                if pr.flow == -1 {
                    bottom = (pr.start - pr.height + 1).trunc::<i32>();
                    top = pr.start.trunc::<i32>();
                    self.profiles[p].start = i64::from(bottom);
                    self.profiles[p].offset += (pr.height - 1).wrap::<isize>();
                } else {
                    bottom = pr.start.trunc::<i32>();
                    top = (pr.start + pr.height - 1).trunc::<i32>();
                }
                if self.insert_y_turn(i64::from(bottom)) || self.insert_y_turn(i64::from(top) + 1) {
                    return FAILURE;
                }
                p = link;
                n -= 1;
            }
        } else {
            self.f_profile = NIL;
        }
        SUCCESS
    }

    fn split_conic(base: &mut [TPoint]) {
        base[4].x = base[2].x;
        let b = base[1].x;
        let a = i64::midpoint(base[2].x, b);
        base[3].x = a;
        let b = i64::midpoint(base[0].x, b);
        base[1].x = b;
        base[2].x = i64::midpoint(a, b);
        base[4].y = base[2].y;
        let b = base[1].y;
        let a = i64::midpoint(base[2].y, b);
        base[3].y = a;
        let b = i64::midpoint(base[0].y, b);
        base[1].y = b;
        base[2].y = i64::midpoint(a, b);
    }

    fn split_cubic(base: &mut [TPoint]) {
        base[6].x = base[3].x;
        let c = base[1].x;
        let d = base[2].x;
        let a = (base[0].x + c + 1) >> 1;
        base[1].x = a;
        let b = (base[3].x + d + 1) >> 1;
        base[5].x = b;
        let c = (c + d + 1) >> 1;
        let a = (a + c + 1) >> 1;
        base[2].x = a;
        let b = (b + c + 1) >> 1;
        base[4].x = b;
        base[3].x = (a + b + 1) >> 1;
        base[6].y = base[3].y;
        let c = base[1].y;
        let d = base[2].y;
        let a = (base[0].y + c + 1) >> 1;
        base[1].y = a;
        let b = (base[3].y + d + 1) >> 1;
        base[5].y = b;
        let c = (c + d + 1) >> 1;
        let a = (a + c + 1) >> 1;
        base[2].y = a;
        let b = (b + c + 1) >> 1;
        base[4].y = b;
        base[3].y = (a + b + 1) >> 1;
    }

    #[allow(clippy::too_many_arguments)]
    fn line_up(&mut self, mut x1: i64, y1: i64, x2: i64, y2: i64, miny: i64, maxy: i64) -> bool {
        let mut dx = x2 - x1;
        let dy = y2 - y1;
        if dy <= 0 || y2 < miny || y1 > maxy {
            return SUCCESS;
        }
        let (mut e1, f1);
        if y1 < miny {
            x1 += i64::from(mul_div(dx.trunc::<i32>(), (miny - y1).trunc::<i32>(), dy.trunc::<i32>()));
            e1 = self.trunc(miny).trunc::<i32>();
            f1 = 0;
        } else {
            e1 = self.trunc(y1).trunc::<i32>();
            f1 = self.frac(y1).trunc::<i32>();
        }
        let (e2, f2);
        if y2 > maxy {
            e2 = self.trunc(maxy).trunc::<i32>();
            f2 = 0;
        } else {
            e2 = self.trunc(y2).trunc::<i32>();
            f2 = self.frac(y2).trunc::<i32>();
        }
        if f1 > 0 {
            if e1 == e2 {
                return SUCCESS;
            }
            x1 += dx * (self.precision - i64::from(f1)) / dy;
            e1 += 1;
        } else if self.joint {
            self.top -= 1;
            self.joint = false;
        }
        self.joint = f2 == 0;
        if self.fresh {
            self.profiles[self.c_profile].start = i64::from(e1);
            self.fresh = false;
        }
        let mut size = e2 - e1 + 1;
        if self.top.wrap::<i64>() + i64::from(size) >= self.max_buff.wrap::<i64>() {
            self.error = ERR_OVERFLOW;
            return FAILURE;
        }
        let (ix, rx);
        if dx > 0 {
            ix = (self.precision * dx) / dy;
            rx = (self.precision * dx) % dy;
            dx = 1;
        } else {
            ix = -((self.precision * -dx) / dy);
            rx = (self.precision * -dx) % dy;
            dx = -1;
        }
        let mut ax = -dy;
        let mut top = self.top;
        while size > 0 {
            self.pool[top] = x1;
            top += 1;
            x1 += ix;
            ax += rx;
            if ax >= 0 {
                ax -= dy;
                x1 += dx;
            }
            size -= 1;
        }
        self.top = top;
        SUCCESS
    }

    #[allow(clippy::too_many_arguments)]
    fn line_down(&mut self, x1: i64, y1: i64, x2: i64, y2: i64, miny: i64, maxy: i64) -> bool {
        let fresh = self.fresh;
        let result = self.line_up(x1, -y1, x2, -y2, -maxy, -miny);
        if fresh && !self.fresh {
            let p = &mut self.profiles[self.c_profile];
            p.start = -p.start;
        }
        result
    }

    fn bezier_up(&mut self, degree: usize, cubic: bool, miny: i64, maxy: i64) -> bool {
        let mut arc = self.arc;
        let d = degree.cast_signed();
        let mut y1 = self.arcs[(arc + d).cast_unsigned()].y;
        let mut y2 = self.arcs[arc.cast_unsigned()].y;
        let mut top = self.top;
        'fin: {
            if y2 < miny || y1 > maxy {
                break 'fin;
            }
            let mut e2 = self.floor(y2);
            if e2 > maxy {
                e2 = maxy;
            }
            let mut e0 = miny;
            let mut e;
            if y1 < miny {
                e = miny;
            } else {
                e = self.ceiling(y1);
                let f1 = self.frac(y1).trunc::<i16>();
                e0 = e;
                if f1 == 0 {
                    if self.joint {
                        top -= 1;
                        self.joint = false;
                    }
                    self.pool[top] = self.arcs[(arc + d).cast_unsigned()].x;
                    top += 1;
                    e += self.precision;
                }
            }
            if self.fresh {
                self.profiles[self.c_profile].start = self.trunc(e0);
                self.fresh = false;
            }
            if e2 < e {
                break 'fin;
            }
            if top.wrap::<i64>() + self.trunc(e2 - e) + 1 >= self.max_buff.wrap::<i64>() {
                self.top = top;
                self.error = ERR_OVERFLOW;
                return FAILURE;
            }
            let start_arc = arc;
            while arc >= start_arc && e <= e2 {
                self.joint = false;
                y2 = self.arcs[arc.cast_unsigned()].y;
                if y2 > e {
                    y1 = self.arcs[(arc + d).cast_unsigned()].y;
                    if y2 - y1 >= self.precision_step {
                        let base = &mut self.arcs[arc.cast_unsigned()..];
                        if cubic {
                            Self::split_cubic(base);
                        } else {
                            Self::split_conic(base);
                        }
                        arc += d;
                    } else {
                        let a0 = self.arcs[arc.cast_unsigned()];
                        let ad = self.arcs[(arc + d).cast_unsigned()];
                        self.pool[top] = ad.x + (a0.x - ad.x) * (e - y1) / (y2 - y1);
                        top += 1;
                        arc -= d;
                        e += self.precision;
                    }
                } else {
                    if y2 == e {
                        self.joint = true;
                        self.pool[top] = self.arcs[arc.cast_unsigned()].x;
                        top += 1;
                        e += self.precision;
                    }
                    arc -= d;
                }
            }
        }
        self.top = top;
        self.arc -= d;
        SUCCESS
    }

    fn bezier_down(&mut self, degree: usize, cubic: bool, miny: i64, maxy: i64) -> bool {
        let a = self.arc.cast_unsigned();
        self.arcs[a].y = -self.arcs[a].y;
        self.arcs[a + 1].y = -self.arcs[a + 1].y;
        self.arcs[a + 2].y = -self.arcs[a + 2].y;
        if degree > 2 {
            self.arcs[a + 3].y = -self.arcs[a + 3].y;
        }
        let fresh = self.fresh;
        let result = self.bezier_up(degree, cubic, -maxy, -miny);
        if fresh && !self.fresh {
            let p = &mut self.profiles[self.c_profile];
            p.start = -p.start;
        }
        self.arcs[a].y = -self.arcs[a].y;
        result
    }

    fn line_to(&mut self, x: i64, y: i64) -> bool {
        match self.state {
            State::Unknown => {
                if y > self.last_y {
                    if self.new_profile(State::Ascending) {
                        return FAILURE;
                    }
                } else if y < self.last_y && self.new_profile(State::Descending) {
                    return FAILURE;
                }
            }
            State::Ascending => {
                if y < self.last_y && (self.end_profile() || self.new_profile(State::Descending)) {
                    return FAILURE;
                }
            }
            State::Descending => {
                if y > self.last_y && (self.end_profile() || self.new_profile(State::Ascending)) {
                    return FAILURE;
                }
            }
        }
        match self.state {
            State::Ascending => {
                if self.line_up(self.last_x, self.last_y, x, y, self.min_y, self.max_y) {
                    return FAILURE;
                }
            }
            State::Descending => {
                if self.line_down(self.last_x, self.last_y, x, y, self.min_y, self.max_y) {
                    return FAILURE;
                }
            }
            State::Unknown => {}
        }
        self.last_x = x;
        self.last_y = y;
        SUCCESS
    }

    fn conic_to(&mut self, cx: i64, cy: i64, x: i64, y: i64) -> bool {
        self.arc = 0;
        self.arcs[2] = TPoint { x: self.last_x, y: self.last_y };
        self.arcs[1] = TPoint { x: cx, y: cy };
        self.arcs[0] = TPoint { x, y };
        let (mut x3, mut y3);
        loop {
            let a = self.arc.cast_unsigned();
            let y1 = self.arcs[a + 2].y;
            let y2 = self.arcs[a + 1].y;
            y3 = self.arcs[a].y;
            x3 = self.arcs[a].x;
            let (ymin, ymax) = if y1 <= y3 { (y1, y3) } else { (y3, y1) };
            if y2 < ymin || y2 > ymax {
                Self::split_conic(&mut self.arcs[a..]);
                self.arc += 2;
            } else if y1 == y3 {
                self.arc -= 2;
            } else {
                let state_bez = if y1 < y3 { State::Ascending } else { State::Descending };
                if self.state != state_bez {
                    if self.state != State::Unknown && self.end_profile() {
                        return FAILURE;
                    }
                    if self.new_profile(state_bez) {
                        return FAILURE;
                    }
                }
                let r = if state_bez == State::Ascending {
                    self.bezier_up(2, false, self.min_y, self.max_y)
                } else {
                    self.bezier_down(2, false, self.min_y, self.max_y)
                };
                if r {
                    return FAILURE;
                }
            }
            if self.arc < 0 {
                break;
            }
        }
        self.last_x = x3;
        self.last_y = y3;
        SUCCESS
    }

    #[allow(clippy::too_many_arguments)]
    fn cubic_to(&mut self, cx1: i64, cy1: i64, cx2: i64, cy2: i64, x: i64, y: i64) -> bool {
        self.arc = 0;
        self.arcs[3] = TPoint { x: self.last_x, y: self.last_y };
        self.arcs[2] = TPoint { x: cx1, y: cy1 };
        self.arcs[1] = TPoint { x: cx2, y: cy2 };
        self.arcs[0] = TPoint { x, y };
        let (mut x4, mut y4);
        loop {
            let a = self.arc.cast_unsigned();
            let y1 = self.arcs[a + 3].y;
            let y2 = self.arcs[a + 2].y;
            let y3 = self.arcs[a + 1].y;
            y4 = self.arcs[a].y;
            x4 = self.arcs[a].x;
            let (ymin1, ymax1) = if y1 <= y4 { (y1, y4) } else { (y4, y1) };
            let (ymin2, ymax2) = if y2 <= y3 { (y2, y3) } else { (y3, y2) };
            if ymin2 < ymin1 || ymax2 > ymax1 {
                Self::split_cubic(&mut self.arcs[a..]);
                self.arc += 3;
            } else if y1 == y4 {
                self.arc -= 3;
            } else {
                let state_bez = if y1 <= y4 { State::Ascending } else { State::Descending };
                if self.state != state_bez {
                    if self.state != State::Unknown && self.end_profile() {
                        return FAILURE;
                    }
                    if self.new_profile(state_bez) {
                        return FAILURE;
                    }
                }
                let r = if state_bez == State::Ascending {
                    self.bezier_up(3, true, self.min_y, self.max_y)
                } else {
                    self.bezier_down(3, true, self.min_y, self.max_y)
                };
                if r {
                    return FAILURE;
                }
            }
            if self.arc < 0 {
                break;
            }
        }
        self.last_x = x4;
        self.last_y = y4;
        SUCCESS
    }

    /// `Decompose_Curve`: the contour from `first` to `last` (inclusive),
    /// with x and y exchanged for the horizontal (dropout) pass.
    fn decompose_curve(&mut self, first: usize, last: usize, flipped: bool) -> bool {
        let o = self.outline;
        let pts = &o.points;
        let tags = &o.tags;
        let sc = |r: &Self, x: i32, y: i32| -> (i64, i64) {
            let (a, b) = (r.scaled(x), r.scaled(y));
            if flipped { (b, a) } else { (a, b) }
        };
        let mut limit = last.cast_signed();
        let (mut sx, mut sy) = sc(self, pts[first].x, pts[first].y);
        let (lx, ly) = sc(self, pts[last].x, pts[last].y);
        let mut point = first.cast_signed();
        let t0 = tag::curve(tags[first]);
        if t0 == tag::CUBIC {
            self.error = ERR_INVALID;
            return FAILURE;
        }
        if t0 == tag::CONIC {
            if tag::curve(tags[last]) == tag::ON {
                sx = lx;
                sy = ly;
                limit -= 1;
            } else {
                // FT_Vector (32-bit) midpoints.
                sx = i64::from(i32::midpoint(sx.trunc::<i32>(), lx.trunc::<i32>()));
                sy = i64::from(i32::midpoint(sy.trunc::<i32>(), ly.trunc::<i32>()));
            }
            point -= 1;
        }
        self.last_x = sx;
        self.last_y = sy;
        while point < limit {
            point += 1;
            match tag::curve(tags[point.cast_unsigned()]) {
                tag::ON => {
                    let (x, y) = sc(self, pts[point.cast_unsigned()].x, pts[point.cast_unsigned()].y);
                    if self.line_to(x, y) {
                        return FAILURE;
                    }
                }
                tag::CONIC => {
                    let (mut cx, mut cy) = sc(self, pts[point.cast_unsigned()].x, pts[point.cast_unsigned()].y);
                    loop {
                        if point < limit {
                            point += 1;
                            let t = tag::curve(tags[point.cast_unsigned()]);
                            let (x, y) = sc(self, pts[point.cast_unsigned()].x, pts[point.cast_unsigned()].y);
                            if t == tag::ON {
                                if self.conic_to(cx, cy, x, y) {
                                    return FAILURE;
                                }
                                break;
                            }
                            if t != tag::CONIC {
                                self.error = ERR_INVALID;
                                return FAILURE;
                            }
                            let mx = i64::from(i32::midpoint(cx.trunc::<i32>(), x.trunc::<i32>()));
                            let my = i64::from(i32::midpoint(cy.trunc::<i32>(), y.trunc::<i32>()));
                            if self.conic_to(cx, cy, mx, my) {
                                return FAILURE;
                            }
                            cx = x;
                            cy = y;
                            continue;
                        }
                        return self.conic_to(cx, cy, sx, sy);
                    }
                }
                _ => {
                    if point + 1 > limit || tag::curve(tags[point.cast_unsigned() + 1]) != tag::CUBIC {
                        self.error = ERR_INVALID;
                        return FAILURE;
                    }
                    point += 2;
                    let p = point.cast_unsigned();
                    let (x1, y1) = sc(self, pts[p - 2].x, pts[p - 2].y);
                    let (x2, y2) = sc(self, pts[p - 1].x, pts[p - 1].y);
                    if point <= limit {
                        let (x3, y3) = sc(self, pts[p].x, pts[p].y);
                        if self.cubic_to(x1, y1, x2, y2, x3, y3) {
                            return FAILURE;
                        }
                        continue;
                    }
                    return self.cubic_to(x1, y1, x2, y2, sx, sy);
                }
            }
        }
        self.line_to(sx, sy)
    }

    fn convert_glyph(&mut self, flipped: bool) -> bool {
        self.f_profile = NIL;
        self.joint = false;
        self.fresh = false;
        self.max_buff = self.size_buff - ALIGN_PROFILE;
        self.num_turns = 0;
        self.c_profile = self.top;
        let top = self.top.cast_signed();
        self.profiles[self.c_profile].offset = top;
        self.num_profs = 0;
        let mut start = 0usize;
        let contours = &self.outline.contours;
        for i in 0..contours.len() {
            let last = self.outline.contours[i].cast_unsigned() as usize;
            self.state = State::Unknown;
            self.g_profile = NIL;
            if self.decompose_curve(start.trunc::<u16>() as usize, last, flipped) {
                return FAILURE;
            }
            start = i32::from(self.outline.contours[i]).wrap::<usize>() + 1;
            if self.frac(self.last_y) == 0
                && self.last_y >= self.min_y
                && self.last_y <= self.max_y
                && self.g_profile != NIL
                && self.profiles[self.g_profile].flow == self.profiles[self.c_profile].flow
            {
                self.top -= 1;
            }
            let last_profile = self.c_profile;
            if self.end_profile() {
                return FAILURE;
            }
            if self.g_profile != NIL {
                self.profiles[last_profile].next = self.g_profile;
            }
        }
        if self.finalize_profile_table() {
            return FAILURE;
        }
        if self.top < self.max_buff { SUCCESS } else { FAILURE }
    }

    // --- profile lists -------------------------------------------------

    fn slot_get(&self, s: Slot) -> usize {
        match s {
            Slot::Head(h) => self.heads[h],
            Slot::Link(p) => self.profiles[p].link,
        }
    }

    fn slot_set(&mut self, s: Slot, v: usize) {
        match s {
            Slot::Head(h) => self.heads[h] = v,
            Slot::Link(p) => self.profiles[p].link = v,
        }
    }

    fn ins_new(&mut self, list: usize, profile: usize) {
        let mut old = Slot::Head(list);
        let mut current = self.slot_get(old);
        let x = self.profiles[profile].x;
        while current != NIL {
            if x < self.profiles[current].x {
                break;
            }
            old = Slot::Link(current);
            current = self.slot_get(old);
        }
        self.profiles[profile].link = current;
        self.slot_set(old, profile);
    }

    fn del_old(&mut self, list: usize, profile: usize) {
        let mut old = Slot::Head(list);
        let mut current = self.slot_get(old);
        while current != NIL {
            if current == profile {
                let l = self.profiles[current].link;
                self.slot_set(old, l);
                return;
            }
            old = Slot::Link(current);
            current = self.slot_get(old);
        }
    }

    fn update(&mut self, first: usize) {
        let mut current = first;
        while current != NIL {
            let p = &mut self.profiles[current];
            p.x = self.pool[p.offset.cast_unsigned()].trunc::<u32>();
            p.offset += p.flow as isize;
            p.height -= 1;
            current = p.link;
        }
    }

    fn sort(&mut self, list: usize) {
        self.update(self.heads[list]);
        let mut old = Slot::Head(list);
        let mut current = self.slot_get(old);
        if current == NIL {
            return;
        }
        let mut next = self.profiles[current].link;
        while next != NIL {
            if self.profiles[current].x <= self.profiles[next].x {
                old = Slot::Link(current);
                current = self.slot_get(old);
                if current == NIL {
                    return;
                }
            } else {
                self.slot_set(old, next);
                self.profiles[current].link = self.profiles[next].link;
                self.profiles[next].link = current;
                old = Slot::Head(list);
                current = self.slot_get(old);
            }
            next = self.profiles[current].link;
        }
    }

    // --- sweeps ----------------------------------------------------------

    fn sweep_init(&mut self, min: i16) {
        if self.sweep == Sweep::Vertical {
            let pitch = i64::from(self.target.pitch);
            self.trace_incr = (-pitch).trunc::<i16>();
            self.trace_ofs = -i64::from(min) * pitch;
            if pitch > 0 {
                self.trace_ofs += (i64::from(self.target.rows) - 1) * pitch;
            }
        }
    }

    fn sweep_step(&mut self) {
        if self.sweep == Sweep::Vertical {
            self.trace_ofs += i64::from(self.trace_incr);
        }
    }

    fn ceil32(&self, x: u32) -> u32 {
        x.wrapping_add(self.precision.trunc::<u32>()).wrapping_sub(1) & (self.precision.trunc::<u32>()).wrapping_neg()
    }
    fn floor32(&self, x: u32) -> u32 {
        x & (self.precision.trunc::<u32>()).wrapping_neg()
    }
    fn trunc32(&self, x: u32) -> i64 {
        i64::from(x >> self.precision_bits)
    }

    /// The byte of the horizontal pass's column `y` in bitmap row `e1`.
    fn h_at(&self, y: i16, e1: i64) -> usize {
        let rows = i64::from(self.target.rows);
        let pitch = i64::from(self.target.pitch);
        let mut at = i64::from(i32::from(y) >> 3) - e1 * pitch;
        if pitch > 0 {
            at += (rows - 1) * pitch;
        }
        at.wrap::<usize>()
    }

    /// `Vertical_Sweep_Span` / `Horizontal_Sweep_Span` (`FT_F26Dot6` ends).
    fn sweep_span(&mut self, y: i16, x1: u32, x2: u32) {
        match self.sweep {
            Sweep::Vertical => {
                let e1 = self.trunc32(self.ceil32(x1));
                let mut e2 = if x2.wrapping_sub(x1).wrapping_sub(self.precision.trunc::<u32>())
                    <= self.precision_jitter.trunc::<u32>()
                {
                    e1
                } else {
                    self.trunc32(self.floor32(x2))
                };
                let bw = i64::from(self.b_width);
                if e2 >= 0 && e1 < bw {
                    if e2 >= bw {
                        e2 = bw - 1;
                    }
                    let c1 = i64::from((e1 >> 3).trunc::<i16>());
                    let mut c2 = i64::from((e2 >> 3).trunc::<i16>());
                    let f1 = (0xFFu32 >> (e1 & 7)).trunc::<u8>();
                    let f2 = (!(0x7Fu32 >> (e2 & 7))).trunc::<u8>();
                    let mut t = (self.trace_ofs + c1).wrap::<usize>();
                    let buf = &mut self.target.buffer;
                    c2 -= c1;
                    if c2 > 0 {
                        buf[t] |= f1;
                        c2 -= 1;
                        while c2 > 0 {
                            t += 1;
                            buf[t] = 0xFF;
                            c2 -= 1;
                        }
                        buf[t + 1] |= f2;
                    } else {
                        buf[t] |= f1 & f2;
                    }
                }
            }
            Sweep::Horizontal => {
                if x2.wrapping_sub(x1) < self.precision.trunc::<u32>() {
                    let e1 = self.ceil32(x1);
                    let e2 = self.floor32(x2);
                    if e1 == e2 {
                        let f1 = (0x80u32 >> (y & 7)).trunc::<u8>();
                        let e1 = self.trunc32(e1);
                        if e1 < i64::from(self.target.rows) {
                            let at = self.h_at(y, e1);
                            self.target.buffer[at] |= f1;
                        }
                    }
                }
            }
        }
    }

    /// `Vertical_Sweep_Drop` / `Horizontal_Sweep_Drop` (`FT_F26Dot6` ends).
    fn sweep_drop(&mut self, y: i16, x1: u32, x2: u32, left: usize, right: usize) {
        let mut e1 = self.ceil32(x1);
        let e2 = self.floor32(x2);
        if e1 > e2 {
            if i64::from(e1) != i64::from(e2) + self.precision {
                return;
            }
            match self.drop_out_control {
                1 => e1 = e2,
                4 => e1 = self.ceil32(x1.wrapping_add(x2).wrapping_add(1) >> 1),
                2 | 5 => {
                    let l = self.profiles[left];
                    if l.next == right && l.height <= 0 {
                        return;
                    }
                    if self.profiles[right].next == left && l.start == i64::from(y) {
                        return;
                    }
                    let t = self.trunc32(e1);
                    let set = match self.sweep {
                        Sweep::Vertical => {
                            let c1 = i64::from((t >> 3).trunc::<i16>());
                            t < i64::from(self.b_width)
                                && self.target.buffer[(self.trace_ofs + c1).wrap::<usize>()]
                                    & (0x80u32 >> (t & 7)).trunc::<u8>()
                                    != 0
                        }
                        Sweep::Horizontal => {
                            let f1 = (0x80u32 >> (y & 7)).trunc::<u8>();
                            t < i64::from(self.target.rows) && self.target.buffer[self.h_at(y, t)] & f1 != 0
                        }
                    };
                    if set {
                        return;
                    }
                    if self.drop_out_control == 2 {
                        e1 = e2;
                    } else {
                        e1 = self.ceil32(x1.wrapping_add(x2).wrapping_add(1) >> 1);
                    }
                }
                _ => return,
            }
        }
        let e1 = self.trunc32(e1);
        match self.sweep {
            Sweep::Vertical => {
                if e1 < i64::from(self.b_width) {
                    let c1 = i64::from((e1 >> 3).trunc::<i16>());
                    let at = (self.trace_ofs + c1).wrap::<usize>();
                    self.target.buffer[at] |= (0x80u32 >> (e1 & 7)).trunc::<u8>();
                }
            }
            Sweep::Horizontal => {
                let f1 = (0x80u32 >> (y & 7)).trunc::<u8>();
                if e1 < i64::from(self.target.rows) {
                    let at = self.h_at(y, e1);
                    self.target.buffer[at] |= f1;
                }
            }
        }
    }

    fn draw_sweep(&mut self) -> bool {
        const WAIT: usize = 0;
        const LEFT: usize = 1;
        const RIGHT: usize = 2;
        self.heads = [NIL; 3];
        let mut p = self.f_profile;
        let mut max_y = self.trunc(self.min_y).trunc::<i16>();
        let mut min_y = self.trunc(self.max_y).trunc::<i16>();
        while p != NIL {
            let q = self.profiles[p].link;
            let bottom = self.profiles[p].start.trunc::<i16>();
            let top = (self.profiles[p].start + self.profiles[p].height - 1).trunc::<i16>();
            if min_y > bottom {
                min_y = bottom;
            }
            if max_y < top {
                max_y = top;
            }
            self.profiles[p].x = 0;
            self.ins_new(WAIT, p);
            p = q;
        }
        if self.num_turns == 0 {
            self.error = ERR_INVALID;
            return FAILURE;
        }
        self.sweep_init(min_y);
        let mut p = self.heads[WAIT];
        while p != NIL {
            self.profiles[p].count_l = u32::from((self.profiles[p].start - i64::from(min_y)).trunc::<u16>());
            p = self.profiles[p].link;
        }
        let mut y = min_y;
        let mut y_height: i16 = 0;
        if self.num_turns > 0 && self.turn(self.num_turns) == i64::from(min_y) {
            self.num_turns -= 1;
        }
        while self.num_turns > 0 {
            let mut p = self.heads[WAIT];
            while p != NIL {
                let q = self.profiles[p].link;
                let c = self.profiles[p].count_l.wrapping_sub(i32::from(y_height).cast_unsigned());
                self.profiles[p].count_l = c;
                if c == 0 {
                    self.del_old(WAIT, p);
                    match self.profiles[p].flow {
                        1 => self.ins_new(LEFT, p),
                        -1 => self.ins_new(RIGHT, p),
                        _ => {}
                    }
                }
                p = q;
            }
            self.sort(LEFT);
            self.sort(RIGHT);
            let y_change = self.turn(self.num_turns).trunc::<i16>();
            self.num_turns -= 1;
            y_height = y_change.wrapping_sub(y);
            while y < y_change {
                let mut dropouts = 0;
                let mut pl = self.heads[LEFT];
                let mut pr = self.heads[RIGHT];
                while pl != NIL {
                    // Unsigned order of the two ends, then FLOOR/CEILING in
                    // 64-bit on the zero-extended values.
                    let (a, b) = (self.profiles[pl].x, self.profiles[pr].x);
                    let (x1, x2) = if a > b { (b, a) } else { (a, b) };
                    let mut skip = false;
                    if i64::from(x2) - i64::from(x1) <= self.precision {
                        let e1 = self.floor(i64::from(x1));
                        let e2 = self.ceiling(i64::from(x2));
                        if self.drop_out_control != 0 && (e1 > e2 || e2 == e1 + self.precision) {
                            self.profiles[pl].x = x1;
                            self.profiles[pr].x = x2;
                            self.profiles[pl].count_l = 1;
                            dropouts += 1;
                            skip = true;
                        }
                    }
                    if !skip {
                        self.sweep_span(y, x1, x2);
                    }
                    pl = self.profiles[pl].link;
                    pr = self.profiles[pr].link;
                }
                if dropouts > 0 {
                    // Scan_DropOuts
                    let mut pl = self.heads[LEFT];
                    let mut pr = self.heads[RIGHT];
                    while pl != NIL {
                        if self.profiles[pl].count_l != 0 {
                            self.profiles[pl].count_l = 0;
                            let (xl, xr) = (self.profiles[pl].x, self.profiles[pr].x);
                            self.sweep_drop(y, xl, xr, pl, pr);
                        }
                        pl = self.profiles[pl].link;
                        pr = self.profiles[pr].link;
                    }
                }
                self.sweep_step();
                y += 1;
                if y < y_change {
                    self.sort(LEFT);
                    self.sort(RIGHT);
                }
            }
            for list in [LEFT, RIGHT] {
                let mut p = self.heads[list];
                while p != NIL {
                    let q = self.profiles[p].link;
                    if self.profiles[p].height == 0 {
                        self.del_old(list, p);
                    }
                    p = q;
                }
            }
        }
        while y <= max_y {
            self.sweep_step();
            y += 1;
        }
        SUCCESS
    }

    /// `Render_Single_Pass`: 0, FAILURE (1) or a raster error.
    fn render_single_pass(&mut self, flipped: bool) -> i32 {
        while self.band_top >= 0 {
            let (y_min, y_max) = self.band_stack[self.band_top.wrap::<usize>()];
            self.max_y = i64::from(y_max) * self.precision;
            self.min_y = i64::from(y_min) * self.precision;
            self.top = 0;
            self.error = 0;
            if self.convert_glyph(flipped) {
                if self.error != ERR_OVERFLOW {
                    return 1;
                }
                self.error = 0;
                let i = y_min;
                let j = y_max;
                let k = i32::midpoint(i32::from(i), i32::from(j)).trunc::<i16>();
                if self.band_top >= 7 || k < i {
                    self.band_top = 0;
                    self.error = ERR_INVALID;
                    return self.error;
                }
                self.band_stack[self.band_top.wrap::<usize>() + 1] = (k, j);
                self.band_stack[self.band_top.wrap::<usize>()].1 = k - 1;
                self.band_top += 1;
            } else {
                if self.f_profile != NIL && self.draw_sweep() {
                    return self.error;
                }
                self.band_top -= 1;
            }
        }
        0
    }

    /// `Render_Glyph`.
    fn render_glyph(&mut self) -> i32 {
        self.set_high_precision(self.outline.flags & flags::HIGH_PRECISION != 0);
        self.scale_shift = self.precision_shift;
        self.drop_out_control = 2;
        self.second_pass = self.outline.flags & flags::SINGLE_PASS == 0;
        self.sweep = Sweep::Vertical;
        self.band_top = 0;
        self.band_stack[0] = (0, (self.target.rows - 1).trunc::<i16>());
        self.b_width = self.target.width.trunc::<u16>();
        let e = self.render_single_pass(false);
        if e != 0 {
            return e;
        }
        if self.second_pass && self.drop_out_control != 0 {
            self.sweep = Sweep::Horizontal;
            self.band_top = 0;
            self.band_stack[0] = (0, (self.target.width - 1).trunc::<i16>());
            let e = self.render_single_pass(true);
            if e != 0 {
                return e;
            }
        }
        0
    }
}

/// `ft_black_render` without `ft_raster_flag_aa` (the raster1 renderer):
/// 0 on success or the raster error.
pub fn render(outline: &Outline, target: MonoTarget<'_>) -> i32 {
    if outline.points.is_empty() || outline.contours.is_empty() {
        return 0;
    }
    let last = i32::from(*outline.contours.last().unwrap());
    if outline.points.len().trunc::<i32>() != last + 1 {
        return ERR_INVALID;
    }
    if target.buffer.is_empty() {
        return ERR_INVALID;
    }
    let mut ras = Raster {
        precision_bits: 0,
        precision: 0,
        precision_half: 0,
        precision_shift: 0,
        precision_step: 0,
        precision_jitter: 0,
        scale_shift: 0,
        pool: vec![0; POOL_LONGS],
        profiles: vec![Profile::default(); POOL_LONGS],
        size_buff: POOL_LONGS,
        max_buff: 0,
        top: 0,
        error: 0,
        num_turns: 0,
        arcs: [TPoint::default(); 3 * MAX_BEZIER + 1],
        arc: 0,
        b_width: 0,
        last_x: 0,
        last_y: 0,
        min_y: 0,
        max_y: 0,
        num_profs: 0,
        fresh: false,
        joint: false,
        c_profile: 0,
        f_profile: NIL,
        g_profile: NIL,
        state: State::Unknown,
        outline,
        target,
        trace_ofs: 0,
        trace_incr: 0,
        sweep: Sweep::Vertical,
        drop_out_control: 2,
        second_pass: false,
        band_stack: [(0, 0); 16],
        band_top: 0,
        heads: [NIL; 3],
    };
    ras.render_glyph()
}
