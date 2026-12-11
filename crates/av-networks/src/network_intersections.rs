//! `IntRule` is a plain value type with no vtable and a fixed size of 0x198 bytes. The tool keeps these in a map keyed by `u32` and fills them while reading intersection entries. The default value has every scalar zero and both internal maps empty, with a max load factor of 1.0. Transpose, rotate, auto-complete and test are implemented elsewhere and use `transpose_map`, `rotate_map` and `rotate_point` below.

use av_iface::prelude::ctx;
use av_iface::types::{GridPoint, GridRect};
use framework::cast::*;
use framework::libcxx::UnorderedMap;

/// A piece record, 16 bytes. Vector assignment copies the first six bytes and then the two floats at offsets 8 and 12. The reader fills a u32 at the start, one byte each at offsets 4 and 5, and the two floats; bytes 6 and 7 are padding.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct IntPiece {
    pub piece_id: u32,
    pub rotation: u8,
    pub flipped: u8,
    /// x offset (Translate adds the cell delta as f32).
    pub offset_x: f32,
    /// The other offset (Translate adds the y delta).
    pub offset_y: f32,
}

/// The cell and the check-type character found there, copied in `ParseCellsFromASCIIArt`.
/// The rest of the struct is padding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IntCheckCell {
    pub x: i32,
    pub y: i32,
    /// The character, key of `IntRule::check_types`.
    pub check_type: u8,
}

/// One network slot of a check type. A cell is rejected when `mask & (cell_edges ^ value)` is nonzero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CheckEdges {
    pub value: u32,
    pub mask: u32,
}

/// A check type: 24 bytes, 4-byte aligned, copied as a 24-byte block when entries are read. The parser starts with both network types at -1, the footprint flag set to 1, and the bytes before and after that flag at 0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CheckType {
    /// Network type of each of the two slots, with -1 meaning none. The value is an index into `K_FLAG_FOR_NETWORK_TYPE_INT`. The origin lookup returns slot 0, sign-extended.
    pub network_type: [i8; 2],
    /// The edge constraint of each slot. Two bytes of padding come before it.
    pub edges: [CheckEdges; 2],
    pub skip_extra_flags_check: u8,
    /// Nonzero when the cell is part of the rule's footprint. The check step clears it.
    pub in_footprint: u8,
    pub skip_test: u8,
}

/// A tile definition: 8 bytes, 4-byte aligned, copied as a 12-byte block when read. Bytes 6 and 7 are padding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TileDef {
    /// `(x << 8) + (y << 4)` of the cell inside the tile map.
    pub cell_offset: i32,
    pub rotation_4: u8,
    /// 1, or 0 when a check cell sits on the same cell.
    pub no_check_cell: u8,
}

/// The rule's full state. Dropping a rule releases its tile-definition map, vectors, string and check-type map; the order is not observable.
#[derive(Default)]
pub struct IntRule {
    /// Rule id (`CopyFrom` keeps it). Four bytes of padding follow.
    pub id: u32,
    /// A list of `IntPiece`.
    pub pieces: Vec<IntPiece>,
    /// A point, read from the " %d , %d" format in `ReadIntersectionEntries`.
    pub point_20: GridPoint<i32>,
    /// Footprint bounds (min x, min y, max x, max y), relative to the origin.
    pub bounds: GridRect<i32>,
    /// A list of points: the `+` cells.
    pub network_cells: Vec<GridPoint<i32>>,
    /// A list of points (only operator= touches it here).
    pub cells_50: Vec<GridPoint<i32>>,
    /// A point (Test reads it).
    pub complex_origin: GridPoint<i32>,
    /// Set to 1 together with `complex_origin` by `ReadIntersectionEntries`. The seven bytes after
    /// it are padding.
    pub has_complex_origin: u8,
    /// A list of points: every footprint cell (`+` and footprint check cells).
    pub footprint: Vec<GridPoint<i32>>,
    /// A list of `IntCheckCell`.
    pub check_cells: Vec<IntCheckCell>,
    /// A map from unsigned char to `CheckType` (`max_load_factor` is 1.0, never changed by anyone).
    pub check_types: UnorderedMap<u8, CheckType>,
    /// Read as an unsigned integer in `ReadIntersectionEntries`.
    pub value_d0: u32,
    /// Read as an unsigned integer in `ReadIntersectionEntries`. The eight bytes after it are
    /// unused: nobody reads or writes them, operator= included.
    pub value_d4: u32,
    /// A string, stored as bytes. The eight bytes after it are unused: nobody reads or writes them,
    /// operator= included.
    pub name_bytes: Vec<u8>,
    /// A point (Translate moves it).
    pub point_100: GridPoint<i32>,
    /// A list of bytes: the constraint map (row-major, `constraint_width` wide).
    pub constraints: Vec<u8>,
    /// Width of the constraint map.
    pub constraint_width: i32,
    /// A point: `^` column and `<` row of the constraint art (-1 without them).
    pub constraint_origin: GridPoint<i32>,
    /// The rule's cost, read from the `Costs` field of the entries. It is added into a solution's total cost. Copied on assignment.
    pub cost: u32,
    /// A list of bytes: the tile map (`TileDef` key per cell, 0 = none).
    pub tile_map: Vec<u8>,
    /// Width of the tile map (compared unsigned in `GetTileInfo`).
    pub tile_map_width: i32,
    /// Base piece id, read from the `AutoTileBase` entry. When a highway intersection is inserted, this value is added to the tile's id. Copied on assignment.
    pub auto_tile_base: u32,
    pub value_150: u32,
    /// A map from unsigned char to `TileDef` (`max_load_factor` is 1.0).
    pub tile_defs: UnorderedMap<u8, TileDef>,
    /// Network flags (`|= kFlagForNetworkType[type]` per check type).
    pub network_flags: u32,
    /// One-way direction (0..7).
    pub one_way_direction: u8,
    /// 1 when `one_way_direction` was given.
    pub has_one_way_direction: u8,
    /// Previous rule of the rotation ring (`CopyFrom` stores the rule id).
    pub ring_prev: u32,
    /// Next rule in the rotation ring, read from the ordering entries.
    pub ring_next: u32,
    /// Link to the matching rule of the previous ring (`CopyFrom` stores the rule id).
    pub prev_ring_link: u32,
    /// Back-link from the previous rule in the ring, read from the ordering entries.
    pub prev_ring_back_link: u32,
}

/// Tests whether a byte is an ASCII letter or digit, matching C-locale `isalnum`. Bytes 128 and above are never alphanumeric, as with negative chars in the C locale.
fn is_alnum(c: u8) -> bool {
    c < 0x80 && c.is_ascii_alphanumeric()
}

/// Transposes a row-major byte map of the given width and swaps the origin. The height is the map length divided by the width, truncated to int. When `swap_dirs` is set, direction values 1 and 2 (`-` and `|`) trade places. A non-positive width leaves an all-zero map.
pub fn transpose_map(map: &mut Vec<u8>, width: &mut i32, origin: &mut GridPoint<i32>, swap_dirs: bool) {
    std::mem::swap(&mut origin.x, &mut origin.y);
    if *width == 0 {
        return;
    }
    let len = map.len();
    let mut out = vec![0u8; len];
    let w = *width;
    let h = (len as u64 / (i64::from(w).cast_unsigned())).trunc::<i32>();
    for x in 0..w {
        for y in 0..h {
            let src = (u64::from(x.cast_unsigned()))
                .wrapping_add((i64::from(y).cast_unsigned()).wrapping_mul(i64::from(w).cast_unsigned()));
            let mut v = map[src.wrap::<usize>()];
            if swap_dirs {
                v = match v {
                    2 => 1,
                    1 => 2,
                    other => other,
                };
            }
            let dst = (i64::from(y).cast_unsigned())
                .wrapping_add((u64::from(x.cast_unsigned())).wrapping_mul(i64::from(h).cast_unsigned()));
            out[dst.wrap::<usize>()] = v;
        }
    }
    *width = h;
    *map = out;
}

/// Rotates a point by a quarter-turn count. 1 maps (x, y) to (-y, x); 2 maps to (-x, -y); 3 maps to (y, -x). Any other value leaves the point unchanged.
pub fn rotate_point(p: &mut GridPoint<i32>, rotation: i32) {
    let (x, y) = (p.x, p.y);
    match rotation {
        1 => {
            p.x = y.wrapping_neg();
            p.y = x;
        }
        2 => {
            p.x = x.wrapping_neg();
            p.y = y.wrapping_neg();
        }
        3 => {
            p.x = y;
            p.y = x.wrapping_neg();
        }
        _ => {}
    }
}

/// Rotates a map. A width of 0 does nothing. The size is truncated to 32 bits and the height is the size divided by the width. Bit 1 of `rotation` turns the map 180 degrees by reversing it and mirroring the origin. Bit 0 then turns it 90 degrees into a new vector. With `swap_dirs`, values 1..6 map through the pairs 1<->2, 3<->4 and 5<->6.
pub fn rotate_map(map: &mut Vec<u8>, width: &mut i32, origin: &mut GridPoint<i32>, rotation: i32, swap_dirs: bool) {
    let w = *width;
    if w == 0 {
        return;
    }
    let len = (map.len().trunc::<u32>()).cast_signed();
    let h = len.wrapping_div(w);
    if rotation & 2 != 0 {
        origin.x = w.wrapping_sub(1).wrapping_sub(origin.x);
        origin.y = h.wrapping_sub(1).wrapping_sub(origin.y);
        if len >= 2 {
            map[..len.wrap::<usize>()].reverse();
        }
    }
    if rotation & 1 == 0 {
        return;
    }
    let mut out = vec![0u8; i64::from(len).wrap::<usize>()];
    let last = h.wrapping_sub(1);
    if w > 0 {
        let mut col = w.wrapping_mul(last);
        for x in 0..w {
            let mut src = col;
            for k in 0..h {
                let mut v = map[i64::from(src).wrap::<usize>()];
                if swap_dirs {
                    let d = v.wrapping_sub(1);
                    if d <= 5 {
                        v = (0x50603040102u64 >> (u64::from(d) * 8)).trunc::<u8>();
                    }
                }
                let dst = (x.wrap::<u64>()).wrapping_mul(i64::from(h).cast_unsigned()).wrapping_add(k.wrap::<u64>());
                out[dst.wrap::<usize>()] = v;
                src = src.wrapping_sub(w);
            }
            col = col.wrapping_add(1);
        }
    }
    *width = h;
    let ox = origin.x;
    origin.x = last.wrapping_sub(origin.y);
    origin.y = ox;
    *map = out;
}

impl IntRule {
    /// Looks up the tile definition at (x, y) in footprint coordinates. Column and index are compared as unsigned 32-bit values, so negative coordinates are out of range. Returns none when the key has no entry.
    pub fn get_tile_info(&self, x: i32, y: i32) -> Option<&TileDef> {
        let col = x.wrapping_sub(self.bounds.x1).cast_unsigned();
        let w = self.tile_map_width.cast_unsigned();
        if col >= w {
            return None;
        }
        let idx = (y.wrapping_sub(self.bounds.y1).cast_unsigned()).wrapping_mul(w).wrapping_add(col);
        let key = *self.tile_map.get(idx as usize)?;
        self.tile_defs.get(&key)
    }

    /// Copies all fields from another rule. Both maps are cleared, keeping their bucket count. The max load factor is copied (1.0 on both sides). Then the source's elements are inserted in its iteration order, skipping keys already present. Self-assignment cannot happen because of the borrow rules.
    pub fn assign(&mut self, other: &IntRule) {
        self.id = other.id;
        self.pieces.clone_from(&other.pieces);
        self.point_20 = other.point_20;
        self.bounds = other.bounds;
        self.network_cells.clone_from(&other.network_cells);
        self.cells_50.clone_from(&other.cells_50);
        self.complex_origin = other.complex_origin;
        self.has_complex_origin = other.has_complex_origin;
        self.footprint.clone_from(&other.footprint);
        self.check_cells.clone_from(&other.check_cells);
        self.check_types.clear();
        for (k, v) in &other.check_types {
            self.check_types.insert(*k, *v);
        }
        self.value_d0 = other.value_d0;
        self.value_d4 = other.value_d4;
        self.name_bytes.clone_from(&other.name_bytes);
        self.point_100 = other.point_100;
        self.constraints.clone_from(&other.constraints);
        self.constraint_width = other.constraint_width;
        self.constraint_origin = other.constraint_origin;
        self.cost = other.cost;
        self.tile_map.clone_from(&other.tile_map);
        self.tile_map_width = other.tile_map_width;
        self.auto_tile_base = other.auto_tile_base;
        self.value_150 = other.value_150;
        self.tile_defs.clear();
        for (k, v) in &other.tile_defs {
            self.tile_defs.insert(*k, *v);
        }
        self.network_flags = other.network_flags;
        self.one_way_direction = other.one_way_direction;
        self.has_one_way_direction = other.has_one_way_direction;
        // Copies the ring link fields as pairs.
        self.prev_ring_link = other.prev_ring_link;
        self.prev_ring_back_link = other.prev_ring_back_link;
        self.ring_prev = other.ring_prev;
        self.ring_next = other.ring_next;
    }

    /// Translates the rule by (dx, dy). Moves the `+` cells, the footprint and the check cells, but not the list at offset 0x50. The piece float offsets change by dx and dy as floats. The stored point, the bounds and the tile-map origin move by (dx, dy), and the constraint origin moves by (-dx, -dy). Integer sums wrap.
    pub fn translate(&mut self, dx: i32, dy: i32) {
        for p in &mut self.network_cells {
            p.x = p.x.wrapping_add(dx);
            p.y = p.y.wrapping_add(dy);
        }
        for p in &mut self.footprint {
            p.x = p.x.wrapping_add(dx);
            p.y = p.y.wrapping_add(dy);
        }
        for c in &mut self.check_cells {
            c.x = c.x.wrapping_add(dx);
            c.y = c.y.wrapping_add(dy);
        }
        let fx = dx.to_f32_lossy();
        let fy = dy.to_f32_lossy();
        for piece in &mut self.pieces {
            piece.offset_x += fx;
            piece.offset_y += fy;
        }
        self.point_100.x = self.point_100.x.wrapping_add(dx);
        self.point_100.y = self.point_100.y.wrapping_add(dy);
        self.constraint_origin.x = self.constraint_origin.x.wrapping_sub(dx);
        self.constraint_origin.y = self.constraint_origin.y.wrapping_sub(dy);
        self.bounds.x1 = self.bounds.x1.wrapping_add(dx);
        self.bounds.y1 = self.bounds.y1.wrapping_add(dy);
        self.bounds.x2 = self.bounds.x2.wrapping_add(dx);
        self.bounds.y2 = self.bounds.y2.wrapping_add(dy);
    }

    /// Transposes the rule by swapping x and y. This applies to the `+` cells, footprint and check cells, but not to the lists at offsets 0x50, 0x20 or 0x68. Each used check-type slot swaps edge bytes 0<->1 and 2<->3. Within each byte, directions 1 and 3 trade places while 2 and other values stay. The mask is byte-swapped and then rotated by 16 bits. Pieces swap their two floats and flip their direction flag. If the flag is now set, 1 is added to their direction, otherwise 3, modulo 4. Tile-definition directions are transformed with `((v >> 7 & 0x82) + v - 127) & ((v & 0x80) + 131)`. The stored point is swapped. The constraint map is transposed with direction swap, using the constraint origin. The tile map is transposed without direction swap around (-x1, -y1). The bounds swap x and y, and the rotation counter becomes (6 - it) & 7. Each map node is changed independently, so the iteration order is not observable.
    pub fn transpose(&mut self) {
        for p in &mut self.network_cells {
            std::mem::swap(&mut p.x, &mut p.y);
        }
        for p in &mut self.footprint {
            std::mem::swap(&mut p.x, &mut p.y);
        }
        for c in &mut self.check_cells {
            std::mem::swap(&mut c.x, &mut c.y);
        }
        let flip = |b: u32| if b.wrapping_sub(1) < 3 { 4u32.wrapping_sub(b) } else { b };
        for (_, ct) in self.check_types.iter_mut() {
            for k in 0..2 {
                if ct.network_type[k] < 0 {
                    continue;
                }
                let v = ct.edges[k].value;
                let (b0, b1, b2, b3) = (v & 0xff, (v >> 8) & 0xff, (v >> 16) & 0xff, v >> 24);
                ct.edges[k].value =
                    (flip(b2) << 24).wrapping_add((flip(b3) << 16).wrapping_add(flip(b0) << 8).wrapping_add(flip(b1)));
                let m = ct.edges[k].mask.swap_bytes();
                ct.edges[k].mask = m.rotate_left(16);
            }
        }
        for piece in &mut self.pieces {
            std::mem::swap(&mut piece.offset_x, &mut piece.offset_y);
            let now_set = piece.flipped == 0;
            piece.flipped = u8::from(now_set);
            let add: u8 = if now_set { 1 } else { 3 };
            piece.rotation = add.wrapping_add(piece.rotation) & 3;
        }
        for (_, td) in self.tile_defs.iter_mut() {
            let v = td.rotation_4;
            let a = (((v.cast_signed() >> 7).cast_unsigned()) & 0x82).wrapping_add(v);
            let mask = (v & 0x80).wrapping_add(131);
            td.rotation_4 = a.wrapping_sub(127) & mask;
        }
        std::mem::swap(&mut self.point_100.x, &mut self.point_100.y);
        transpose_map(&mut self.constraints, &mut self.constraint_width, &mut self.constraint_origin, true);
        let mut origin = GridPoint { x: self.bounds.x1.wrapping_neg(), y: self.bounds.y1.wrapping_neg() };
        transpose_map(&mut self.tile_map, &mut self.tile_map_width, &mut origin, false);
        std::mem::swap(&mut self.bounds.x1, &mut self.bounds.y1);
        std::mem::swap(&mut self.bounds.x2, &mut self.bounds.y2);
        self.one_way_direction = 6u8.wrapping_sub(self.one_way_direction) & 7;
    }

    /// Rotates the rule by `r` quarter turns. Nothing happens when `r & 3` is 0. Otherwise the `+` cells, footprint, check cells and stored point rotate as points. Check-type values and masks rotate left by 8 * (r & 3) bits for each used slot. Pieces add `r` to their direction modulo 4, or subtract it when their flag is set, and rotate their float offsets like points; negation flips the sign bit. Tile definitions add `r` to their direction modulo 4, or subtract it while keeping bit 7 when that bit is set. The constraint map turns with direction swap. The tile map turns without it around (-x1, -y1). Then bit 1 of `r` negates and swaps the bounds corners. Bit 0 sets (x1, y1, x2, y2) to (-y2, x1, -x1, x2). This odd mapping is reproduced exactly, so the new x2 is the negated old x1. The rotation counter increases by 2 * (r & 3), modulo 8.
    pub fn rotate(&mut self, r: i32) {
        let q = r & 3;
        if q == 0 {
            return;
        }
        for p in &mut self.network_cells {
            rotate_point(p, q);
        }
        for p in &mut self.footprint {
            rotate_point(p, q);
        }
        for c in &mut self.check_cells {
            let mut p = GridPoint { x: c.x, y: c.y };
            rotate_point(&mut p, q);
            c.x = p.x;
            c.y = p.y;
        }
        let bits = (q * 8).cast_unsigned();
        for (_, ct) in self.check_types.iter_mut() {
            for k in 0..2 {
                if ct.network_type[k] < 0 {
                    continue;
                }
                ct.edges[k].value = ct.edges[k].value.rotate_left(bits);
                ct.edges[k].mask = ct.edges[k].mask.rotate_left(bits);
            }
        }
        for piece in &mut self.pieces {
            let d = if piece.flipped == 0 { r } else { r.wrapping_neg() };
            piece.rotation = (d.wrapping_add(i32::from(piece.rotation)) & 3).trunc::<u8>();
            let (x, y) = (piece.offset_x, piece.offset_y);
            match q {
                1 => {
                    piece.offset_x = -y;
                    piece.offset_y = x;
                }
                3 => {
                    piece.offset_x = y;
                    piece.offset_y = -x;
                }
                2 => {
                    piece.offset_x = -x;
                    piece.offset_y = -y;
                }
                _ => {}
            }
        }
        for (_, td) in self.tile_defs.iter_mut() {
            let v = td.rotation_4;
            td.rotation_4 = if (v.cast_signed()) < 0 {
                (v.wrapping_sub(r.trunc::<u8>()) & 3) | 0x80
            } else {
                v.wrapping_add(r.trunc::<u8>()) & 3
            };
        }
        rotate_point(&mut self.point_100, q);
        rotate_map(&mut self.constraints, &mut self.constraint_width, &mut self.constraint_origin, q, true);
        let mut origin = GridPoint { x: self.bounds.x1.wrapping_neg(), y: self.bounds.y1.wrapping_neg() };
        rotate_map(&mut self.tile_map, &mut self.tile_map_width, &mut origin, q, false);
        let b = &mut self.bounds;
        if r & 2 != 0 {
            let (x1, y1, x2, y2) = (b.x1, b.y1, b.x2, b.y2);
            b.x1 = x2.wrapping_neg();
            b.y1 = y2.wrapping_neg();
            b.x2 = x1.wrapping_neg();
            b.y2 = y1.wrapping_neg();
        }
        if r & 1 != 0 {
            let (x1, x2, y2) = (b.x1, b.x2, b.y2);
            b.y1 = x1;
            b.x1 = y2.wrapping_neg();
            b.y2 = x2;
            b.x2 = x1.wrapping_neg();
        }
        self.one_way_direction = ((q << 1).trunc::<u8>()).wrapping_add(self.one_way_direction) & 7;
    }

    /// Widens the footprint bounds to (x, y) (the min/max cmovs of `ParseCellsFromASCIIArt`).
    fn grow_bounds(&mut self, x: i32, y: i32) {
        let b = &mut self.bounds;
        b.x1 = b.x1.min(x);
        b.x2 = b.x2.max(x);
        b.y1 = b.y1.min(y);
        b.y2 = b.y2.max(y);
    }

    /// Parses the cell art, one string per line. Bounds start at (1000, 1000, -1000, -1000). For each character at column x and line y: a space and `.` are ignored. `^` sets the origin column and `<` sets the origin row. `+` adds a `+` cell and a footprint cell and widens the bounds. An ASCII letter or digit with a check-type entry adds a check cell. If that type is in the footprint, it also widens the bounds and adds a footprint cell. Afterwards everything is shifted by the origin, which defaults to -1 when absent, including for an empty list. The tile map is resized to (x2+1-x1) * (y2+1-y1) and zeroed. Then each footprint cell, in order, gets key `(u8)(x + (y << 4) + 1)` with tile definition `{(x << 8) + (y << 4), 0, 1}`. Its direction flag is cleared when a check cell sits on that cell.
    pub fn parse_cells_from_ascii_art<S: AsRef<[u8]>>(&mut self, lines: &[S]) {
        self.bounds = GridRect { x1: 1000, y1: 1000, x2: -1000, y2: -1000 };
        let mut origin_x = -1i32;
        let mut origin_y = -1i32;
        let mut y = 0i32;
        for line in lines {
            for (col, &c) in line.as_ref().iter().enumerate() {
                let x = col.trunc::<i32>();
                match c {
                    b' ' | b'.' => {}
                    b'^' => origin_x = x,
                    b'+' => {
                        self.network_cells.push(GridPoint { x, y });
                        self.footprint.push(GridPoint { x, y });
                        self.grow_bounds(x, y);
                    }
                    b'<' => origin_y = y,
                    _ => {
                        if !is_alnum(c) {
                            continue;
                        }
                        let Some(ct) = self.check_types.get(&c) else { continue };
                        let in_footprint = ct.in_footprint != 0;
                        self.check_cells.push(IntCheckCell { x, y, check_type: c });
                        if in_footprint {
                            self.grow_bounds(x, y);
                            self.footprint.push(GridPoint { x, y });
                        }
                    }
                }
            }
            y = y.wrapping_add(1);
        }
        let b = &mut self.bounds;
        b.x1 = b.x1.wrapping_sub(origin_x);
        b.y1 = b.y1.wrapping_sub(origin_y);
        b.x2 = b.x2.wrapping_sub(origin_x);
        b.y2 = b.y2.wrapping_sub(origin_y);
        for p in &mut self.footprint {
            p.x = p.x.wrapping_sub(origin_x);
            p.y = p.y.wrapping_sub(origin_y);
        }
        for p in &mut self.network_cells {
            p.x = p.x.wrapping_sub(origin_x);
            p.y = p.y.wrapping_sub(origin_y);
        }
        for c in &mut self.check_cells {
            c.x = c.x.wrapping_sub(origin_x);
            c.y = c.y.wrapping_sub(origin_y);
        }
        let b = self.bounds;
        let w = b.x2.wrapping_add(1).wrapping_sub(b.x1);
        let h = b.y2.wrapping_add(1).wrapping_sub(b.y1);
        let n = h.wrapping_mul(w);
        // `__append` / shrink against the int product sign-extended (a negative one would throw).
        self.tile_map.resize(i64::from(n).wrap::<usize>(), 0);
        self.tile_map_width = w;
        self.tile_map.fill(0);
        for i in 0..self.footprint.len() {
            let p = self.footprint[i];
            let x = p.x.wrapping_sub(b.x1);
            let y = p.y.wrapping_sub(b.y1);
            let y16 = y << 4;
            let key = x.wrapping_add(y16).wrapping_add(1).trunc::<u8>();
            let idx = y.wrapping_mul(self.tile_map_width).wrapping_add(x);
            // A cell left in the footprint by an earlier art of the same rule (the lists are never cleared) can
            // fall outside this map; the game's write for it lands outside the map's buffer, so the map keeps only
            // the in-range writes.
            if let Some(slot) = usize::try_from(idx).ok().and_then(|i| self.tile_map.get_mut(i)) {
                *slot = key;
            }
            let on_check = self.check_cells.iter().any(|c| c.x == p.x && c.y == p.y);
            let td = self.tile_defs.get_or_insert_with(key, TileDef::default);
            td.rotation_4 = 0;
            td.no_check_cell = 1;
            td.cell_offset = (x << 8).wrapping_add(y16);
            if on_check {
                td.no_check_cell = 0;
            }
        }
    }

    /// Parses the constraint art. The origin defaults to (-1, -1). The width is the length of the longest line, and the map is sized to lines * width and zeroed. Each character is stored at row * width + column: `-` is 1, `|` is 2, `/` is 3, backslash is 4, `F` is 5, `R` is 6, `#` is 7 and `X` is 8. `^` sets the origin column and `<` sets the origin row.
    pub fn parse_constraints_from_ascii_art<S: AsRef<[u8]>>(&mut self, lines: &[S]) {
        let rows = lines.len().trunc::<i32>();
        self.constraint_origin = GridPoint { x: -1, y: -1 };
        let mut width = 0i32;
        for line in lines {
            let len = line.as_ref().len().trunc::<i32>();
            if width < len {
                width = len;
            }
        }
        let n = rows.wrapping_mul(width);
        self.constraints.resize(i64::from(n).wrap::<usize>(), 0);
        self.constraint_width = width;
        self.constraints.fill(0);
        let mut row_start = 0usize;
        for (row, line) in lines.iter().enumerate() {
            for (col, &c) in line.as_ref().iter().enumerate() {
                let v = match c {
                    b'F' => 5,
                    b'|' => 2,
                    b'-' => 1,
                    b'X' => 8,
                    b'/' => 3,
                    b'\\' => 4,
                    b'#' => 7,
                    b'R' => 6,
                    b'<' => {
                        self.constraint_origin.y = row.trunc::<i32>();
                        continue;
                    }
                    b'^' => {
                        self.constraint_origin.x = col.trunc::<i32>();
                        continue;
                    }
                    _ => continue,
                };
                self.constraints[row_start + col] = v;
            }
            row_start = row_start.wrapping_add(i64::from(width).wrap::<usize>());
        }
    }

    /// Checks that the rule's bounds placed at (x, y) fit a width-by-height area. The lower corner must not be negative. The upper corner, offset by (x, y), must be less than width and height, compared as unsigned values.
    pub fn is_within_bounds(&self, x: i32, y: i32, width: u32, height: u32) -> bool {
        if (self.bounds.x1.wrapping_add(x) | self.bounds.y1.wrapping_add(y)) < 0
            || x.wrapping_add(self.bounds.x2).cast_unsigned() >= width
        {
            return false;
        }
        (y.wrapping_add(self.bounds.y2).cast_unsigned()) < height
    }

    /// Returns the network type of slot 0 at the origin cell, sign-extended. Returns 2 when there is no check cell there. The lookup assumes an entry exists whenever the cell is recorded, which the parser guarantees. A missing entry panics here.
    pub fn get_type_at_origin(&self) -> i32 {
        for c in &self.check_cells {
            if c.x == 0 && c.y == 0 {
                let ct =
                    self.check_types.get(&c.check_type).expect("cIntRule::GetTypeAtOrigin: check type without entry");
                return i32::from(ct.network_type[0]);
            }
        }
        2
    }
}

/// One-way edge byte for each direction 0..7. `test` compares it against the cell's edge byte.
pub const K_ONE_WAY_DIRECTION_MASKS: [u8; 8] = [0x22, 0xaa, 0x88, 0x99, 0x11, 0x55, 0x44, 0x66];
/// Flag bit for each network type index: powers of two from 1 up to 4096.
pub const K_FLAG_FOR_NETWORK_TYPE_INT: [u32; 13] = [1, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 2048, 4096];
/// Occupant filter flags used by `test` when checking network cells.
pub const INT_RULE_TEST_FILTER_FLAGS: u32 = 0x1f4f;

/// The fields of a NetworkCellInfo that Test reads.
struct TestCell {
    flags: u32,
    occupant: Option<std::rc::Rc<dyn av_iface::NetworkOccupantInterface>>,
    edges: [u32; 13],
    one_way_edges: u8,
    byte_5a: u8,
    byte_5b: u8,
}

impl IntRule {
    /// Tests whether the rule fits at offset (dx, dy). Returns 0 if it fits, 1 if it does not, and 2 on a conflict. Each check cell whose check type has no flag 0x16 reads the tool's cell at (x + dx, y + dy). A missing cell gives 2. For a footprint check type with an occupant that has network flag `0x10_0000`, or with cell flag 0x5a, the cell must have its complex-piece origin set, otherwise the result is 1. With an occupant, its complex-piece origin must equal the rule's origin offset by (dx, dy), otherwise 1. Then cell flag 0x5b without 0x5a gives 1. For each slot 0 and 1 with a type: type 10 keeps the edge value. The cell's flags must include the type's flag, otherwise 1. A nonzero `mask & (edges[type] ^ value)` gives 2, and the flags are collected. Without the 0x14 flag, cell flags outside the collected set (masked with 0x1fff) give 1. With flag 0x400 and no footprint flag, the one-way byte of the kept value, computed as `((v & 0x3030303) + 0x3030303 & 0x4040404) * 0xc30c30 >> 24`, is compared against `cell_flag_58 ^ K_ONE_WAY_DIRECTION_MASKS[rotation]`. A nonzero result gives 2. Then, if the tool has network cells, a water cell or an occupant matching the occupant filter gives 1. Otherwise the result is the inverse of the demolition-region check on the placement cells.
    pub fn test(&self, dx: i32, dy: i32, tool: &crate::network_tool::NetworkTool) -> i32 {
        use av_iface::*;
        use std::rc::Rc;
        let mask = K_ONE_WAY_DIRECTION_MASKS[self.one_way_direction as usize];
        for cc in &self.check_cells {
            let ct = *self
                .check_types
                .get(&cc.check_type)
                .expect("cIntRule::CheckType (find without end test in the original)");
            if ct.skip_test != 0 {
                continue;
            }
            let id =
                (cc.x.wrapping_add(dx).cast_unsigned()).wrapping_add((cc.y.wrapping_add(dy).cast_unsigned()) << 16);
            let Some(cell) = tool.get_cell_info(id, |c| TestCell {
                flags: c.words_00[2],
                occupant: c.occupant.clone(),
                edges: std::array::from_fn(|i| c.neighborhoods[i].0.cast_unsigned()),
                one_way_edges: c.byte_58,
                byte_5a: c.bytes_59[1],
                byte_5b: c.bytes_59[2],
            }) else {
                return 2;
            };
            if ct.in_footprint != 0 {
                let with_occ = cell.occupant.as_ref().is_some_and(|o| o.has_network_flag(0x10_0000));
                if with_occ || cell.byte_5a != 0 {
                    if self.has_complex_origin == 0 {
                        return 1;
                    }
                    if with_occ {
                        let (mut ox, mut oz) = (0i32, 0i32);
                        cell.occupant.as_ref().unwrap().get_complex_piece_origin(&mut ox, &mut oz);
                        if ox != self.complex_origin.x.wrapping_add(dx) || oz != self.complex_origin.y.wrapping_add(dy)
                        {
                            return 1;
                        }
                    }
                }
                if cell.byte_5b != 0 && cell.byte_5a == 0 {
                    return 1;
                }
            }
            let mut found = 0u32;
            let mut kept = 0u32;
            for i in 0..2 {
                let t = ct.network_type[i];
                if t < 0 {
                    continue;
                }
                if t == 10 {
                    kept = ct.edges[i].value;
                }
                let f = K_FLAG_FOR_NETWORK_TYPE_INT[t.wrap::<usize>()];
                if cell.flags & f == 0 {
                    return 1;
                }
                if ct.edges[i].mask & (cell.edges[t.wrap::<usize>()] ^ ct.edges[i].value) != 0 {
                    return 2;
                }
                found |= f;
            }
            if ct.skip_extra_flags_check == 0 && (!found & cell.flags) & 0x1fff != 0 {
                return 1;
            }
            if found & 0x400 != 0 && ct.in_footprint == 0 {
                let oneway =
                    ((kept & 0x0303_0303).wrapping_add(0x0303_0303) & 0x0404_0404).wrapping_mul(0x00c3_0c30) >> 24;
                if oneway & u32::from(cell.one_way_edges ^ mask) != 0 {
                    return 2;
                }
            }
        }
        if self.network_cells.is_empty() {
            return 0;
        }
        let terrain = ctx().terrain();
        let mgr = ctx().occupant_manager();
        let filter: Rc<dyn OccupantFilterInterface> =
            crate::network_placement_utils::NetworkORFilter::with_flags(INT_RULE_TEST_FILTER_FLAGS);
        let mut cells: Vec<GridPoint<i32>> = Vec::new();
        for p in &self.network_cells {
            let x = p.x.wrapping_add(dx);
            let z = p.y.wrapping_add(dy);
            if terrain.cell_has_water(x.cast_unsigned(), z.cast_unsigned()) {
                return 1;
            }
            let mut occ = None;
            if mgr.get_first_occupant_by_standard_city_cell_filter(&mut occ, x, z, Some(&filter)) {
                return 1;
            }
            cells.push(GridPoint { x, y: z });
        }
        let mut region = None;
        let mut cost = 0i64;
        let mut set = std::collections::BTreeSet::new();
        let tool_filter = tool.occupant_filter.borrow().clone();
        let ok = crate::network_placement_utils::compute_demolition_region_for_placement_cells(
            &cells,
            &mut region,
            &mut cost,
            &mut set,
            tool_filter.as_ref(),
        );
        i32::from(!ok)
    }
}

impl IntRule {
    /// Fills in missing edges around the rule at (x, z). For each check cell and each of its two slots with a type t >= 0, the tool cell at (x + cx, z + cy) is looked up. The slot differs when there is no cell, or when `(value ^ cell_edge[t]) & mask_k` is nonzero. For one-way type 10, d is the cell's one-way byte, or 0 without a cell. k is derived from the value's low bits as `(((value & 0x03030303) + 0x03030303) & 0x04040404) * 0xc30c30 >> 24`. The hit is `(d ^ mask) & k`, where mask is `K_ONE_WAY_DIRECTION_MASKS[rotation]`. Unless the check type's footprint flag is set, a hit that overlaps `d | (d >> 1) & 0x55 | (d << 1) & 0xaa` skips the slot. Then, if differs or hit is nonzero (other types check only differs), edges are added to the tile at (x + cx, z + cy) with value, type t, `k & mask` and k, where k is 0 for other types. Returns true.
    pub fn do_auto_complete(&self, x: i32, z: i32, tool: &crate::network_tool::NetworkTool) -> bool {
        let mask = K_ONE_WAY_DIRECTION_MASKS[self.one_way_direction as usize];
        for cell in &self.check_cells {
            let ct = *self
                .check_types
                .get(&cell.check_type)
                .expect("cIntRule check type (the original reads node+0x14 of null)");
            for k in 0..2 {
                let t = ct.network_type[k];
                if t < 0 {
                    continue;
                }
                let (cx, cz) = (cell.x.wrapping_add(x), cell.y.wrapping_add(z));
                let id = ((cz.cast_unsigned()) << 16).wrapping_add(cx.cast_unsigned());
                let e = ct.edges[k];
                let info = tool.get_cell_info(id, |c| {
                    // u32 at `0x20 + 4t`: the 13 neighborhoods of that base, then the one after
                    // them.
                    let n = match t {
                        0..=12 => c.neighborhoods[t.wrap::<usize>()].0,
                        13 => c.neighborhood_54.0,
                        _ => panic!("cell+0x20[{t}] is past the neighborhoods"),
                    };
                    (n.cast_unsigned(), c.byte_58)
                });
                let differs = match info {
                    None => true,
                    Some((n, _)) => (e.value ^ n) & e.mask != 0,
                };
                let (mut kbits, mut hit) = (0u32, 0u32);
                if t == 10 {
                    let d = info.map_or(0, |(_, b)| b);
                    kbits = (((e.value & 0x0303_0303).wrapping_add(0x0303_0303)) & 0x0404_0404)
                        .wrapping_mul(0x00c3_0c30)
                        >> 24;
                    hit = (u32::from(d ^ mask)) & kbits;
                    if ct.in_footprint == 0 {
                        let spread = (((d >> 1) & 0x55) | d) | (d.wrapping_add(d) & 0xaa);
                        if u32::from(spread) & hit != 0 {
                            continue;
                        }
                    }
                }
                if differs || hit != 0 {
                    tool.add_edges_to_tile(
                        cx,
                        cz,
                        e.value,
                        i32::from(t).cast_unsigned(),
                        kbits.trunc::<u8>() & mask,
                        kbits.trunc::<u8>(),
                    );
                }
            }
        }
        true
    }
}

#[cfg(test)]
#[path = "network_intersections/tests_reparse.rs"]
mod tests_reparse;
