//! `SpiralIterator` is a plain struct with no vtable, and its constructor is inlined at call sites. Fields: `cur_x`/`cur_z`, `leg_end_x`/`leg_end_z`, `min_x`/`min_z`.
//! Shared by every domain crate in av_lib (disasters, simulators, the app and the automata), which all walk cells with it.

/// `SpiralIterator`. Fields: `cur_x` and `cur_z`, `leg_end_x` and `leg_end_z`, `min_x` and `min_z`,
/// `max_x` and `max_z`, `mode`, `leg_len` (signed), `state` (0 first, 1 running,
/// 2 done), `axis` (0 walks z, 1 walks x), `blocked_mask` (15 means done), `ring_counter`.
/// Arithmetic wraps like 32-bit registers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpiralIterator {
    pub cur_x: i32,
    pub cur_z: i32,
    pub leg_end_x: i32,
    pub leg_end_z: i32,
    pub min_x: i32,
    pub min_z: i32,
    pub max_x: i32,
    pub max_z: i32,
    pub mode: u8,
    pub leg_len: i32,
    pub state: u8,
    pub axis: u8,
    pub blocked_mask: u8,
    pub ring_counter: i32,
}

impl SpiralIterator {
    pub fn get_next(&mut self, x: &mut i32, z: &mut i32) -> bool {
        match self.state {
            0 => self.state = 1,
            2 => return false,
            _ => {
                if self.axis == 0 {
                    let prev_z = self.cur_z;
                    if self.leg_len > 0 {
                        let next_z = prev_z.wrapping_add(1);
                        self.cur_z = next_z;
                        if prev_z >= self.max_z {
                            self.cur_z = self.leg_end_z;
                            self.do_xz_end();
                        } else if next_z == self.leg_end_z {
                            self.do_xz_end();
                        }
                    } else {
                        let next_z = prev_z.wrapping_sub(1);
                        self.cur_z = next_z;
                        if prev_z > self.min_z {
                            if next_z == self.leg_end_z {
                                self.do_xz_end();
                            }
                        } else {
                            self.cur_z = self.leg_end_z;
                            self.do_xz_end();
                        }
                    }
                } else {
                    let prev_x = self.cur_x;
                    if self.leg_len > 0 {
                        let next_z = prev_x.wrapping_add(1);
                        self.cur_x = next_z;
                        if prev_x < self.max_x {
                            if next_z == self.leg_end_x {
                                self.do_xz_end();
                            }
                        } else {
                            self.cur_x = self.leg_end_x;
                            self.do_xz_end();
                        }
                    } else {
                        let next_z = prev_x.wrapping_sub(1);
                        self.cur_x = next_z;
                        if prev_x <= self.min_x {
                            self.cur_x = self.leg_end_x;
                            self.do_xz_end();
                        } else if next_z == self.leg_end_x {
                            self.do_xz_end();
                        }
                    }
                }
            }
        }
        if self.blocked_mask == 15 {
            self.state = 2;
            return false;
        }
        *x = self.cur_x;
        *z = self.cur_z;
        true
    }

    pub fn do_xz_end(&mut self) -> bool {
        let mut mask = self.blocked_mask;
        let mut axis_val = self.axis;
        loop {
            if mask == 15 {
                return false;
            }
            let mut len = self.leg_len;
            if axis_val == 0 {
                let cur_z_val = self.cur_z;
                if len > 0 {
                    if cur_z_val <= self.max_z {
                        self.axis = 1;
                        if self.mode == 1 {
                            len = len.wrapping_neg();
                            self.leg_len = len;
                        }
                        let new_len_val = (if len > 0 { 1i32 } else { -1 }).wrapping_add(len);
                        self.leg_len = new_len_val;
                        let cur_x_val = self.cur_x;
                        let bound = self.max_x;
                        self.leg_end_x = new_len_val.wrapping_add(cur_x_val);
                        self.leg_end_z = cur_z_val;
                        if cur_x_val > bound {
                            self.cur_x = bound;
                        }
                        return true;
                    }
                    mask |= 4;
                } else {
                    if cur_z_val >= self.min_z {
                        self.axis = 1;
                        if self.mode == 1 {
                            len = len.wrapping_neg();
                            self.leg_len = len;
                        }
                        let next_len_z = (if len > 0 { 1i32 } else { -1 }).wrapping_add(len);
                        self.leg_len = next_len_z;
                        let cur_x_pos = self.cur_x;
                        let bound = self.min_x;
                        self.leg_end_x = next_len_z.wrapping_add(cur_x_pos);
                        self.leg_end_z = cur_z_val;
                        if cur_x_pos < bound {
                            self.cur_x = bound;
                        }
                        return true;
                    }
                    mask |= 8;
                }
                self.blocked_mask = mask;
                self.axis = 1;
                if self.mode == 1 {
                    len = len.wrapping_neg();
                    self.leg_len = len;
                }
                let step = if len <= 0 { -1i32 } else { 1 };
                let new_len = len.wrapping_add(step);
                self.leg_len = new_len;
                let new_end_x = self.cur_x.wrapping_add(new_len);
                self.leg_end_x = new_end_x;
                self.leg_end_z = cur_z_val;
                self.cur_x = new_end_x;
                axis_val = 1;
            } else {
                let end_z = self.cur_x;
                if len > 0 {
                    if end_z <= self.max_x {
                        match self.mode {
                            0 => {
                                self.axis = 0;
                                self.leg_end_x = end_z;
                                len = len.wrapping_neg();
                                self.leg_len = len;
                            }
                            1 => {
                                self.ring_counter = self.ring_counter.wrapping_add(1);
                                self.axis = 0;
                                self.leg_end_x = end_z;
                            }
                            _ => {
                                self.axis = 0;
                                self.leg_end_x = end_z;
                            }
                        }
                        let edge_x = self.cur_z;
                        let edge_z = self.min_z;
                        self.leg_end_z = len.wrapping_add(edge_x);
                        if edge_x < edge_z {
                            self.cur_z = edge_z;
                        }
                        return true;
                    }
                    mask |= 1;
                    self.blocked_mask = mask;
                    match self.mode {
                        0 => {
                            self.axis = 0;
                            self.leg_end_x = end_z;
                            self.leg_len = len.wrapping_neg();
                        }
                        1 => {
                            self.ring_counter = self.ring_counter.wrapping_add(1);
                            self.axis = 0;
                            self.leg_end_x = end_z;
                        }
                        _ => {
                            self.axis = 0;
                            self.leg_end_x = end_z;
                        }
                    }
                } else {
                    if end_z >= self.min_x {
                        if self.mode == 0 {
                            if len < 0 {
                                self.ring_counter = self.ring_counter.wrapping_add(1);
                            }
                            self.axis = 0;
                            self.leg_end_x = end_z;
                            len = len.wrapping_neg();
                            self.leg_len = len;
                        } else {
                            self.axis = 0;
                            self.leg_end_x = end_z;
                        }
                        let sign = self.cur_z;
                        let edge_z = self.max_z;
                        self.leg_end_z = len.wrapping_add(sign);
                        if sign > edge_z {
                            self.cur_z = edge_z;
                        }
                        return true;
                    }
                    mask |= 2;
                    self.blocked_mask = mask;
                    if self.mode == 0 {
                        if len < 0 {
                            self.ring_counter = self.ring_counter.wrapping_add(1);
                        }
                        self.axis = 0;
                        self.leg_end_x = end_z;
                        self.leg_len = len.wrapping_neg();
                    } else {
                        self.axis = 0;
                        self.leg_end_x = end_z;
                    }
                }
                let leg = self.leg_len.wrapping_add(self.cur_z);
                self.leg_end_z = leg;
                self.cur_z = leg;
                axis_val = 0;
            }
        }
    }
}
