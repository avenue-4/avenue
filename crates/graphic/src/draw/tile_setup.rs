//! Splits an image into textures. The buffer cache creates one with `Init(size, 16, 256, 1)`.
//! The image, rounded up to the alignment, is first covered by a grid of `max_tile` × `max_tile` tiles. The remainder (a strip on the right and one along the bottom) is then packed into smaller tiles. Each new tile is sized from the area still to be placed, doubling from `min_tile`. Leftover regions are placed greedily into the free space of the current tile, largest area first, so one tile can hold several [`SubTile`] pieces of the image.
//! Fields: a deque of tiles, then `min_tile`, `max_tile`, `alignment`, and the largest number of sub-tiles allowed in one tile. All arithmetic uses unsigned 32-bit values.

/// SubTile: the piece of the image at (`src_x`, `src_y`) placed at
/// (`tile_x`, `tile_y`) in a tile texture, `width` × `height` pixels.
use framework::cast::*;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SubTile {
    pub src_x: u32,
    pub src_y: u32,
    pub tile_x: u32,
    pub tile_y: u32,
    pub width: u32,
    pub height: u32,
}

/// Tile (32 bytes): the pieces it holds and the texture size.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tile {
    pub sub_tiles: Vec<SubTile>,
    pub width: u32,
    pub height: u32,
}

/// The IntRect elements of the work lists of Init (left, top, right,
/// bottom), compared and subtracted as unsigned values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Area {
    left: u32,
    top: u32,
    right: u32,
    bottom: u32,
}

impl Area {
    fn width(&self) -> u32 {
        self.right.wrapping_sub(self.left)
    }
    fn height(&self) -> u32 {
        self.bottom.wrapping_sub(self.top)
    }
}

/// (anonymous `namespace)::MergeRectangle(std::list`<IntRect>&, const
/// IntRect&, bool): extends the first rectangle of the list that `r`
/// continues exactly (same top and bottom and touching on the left or
/// right, else same left and right and touching above or below);
/// otherwise `r` goes to the front. Lists here are front-first vectors.
fn merge_rectangle(list: &mut Vec<Area>, r: Area) {
    for n in list.iter_mut() {
        if r.top == n.top && r.bottom == n.bottom {
            if r.left == n.right {
                n.right = r.right;
                return;
            }
            if r.right == n.left {
                n.left = r.left;
                return;
            }
        }
        if r.left == n.left && r.right == n.right {
            if r.top == n.bottom {
                n.bottom = r.bottom;
                return;
            }
            if r.bottom == n.top {
                n.top = r.top;
                return;
            }
        }
    }
    list.insert(0, r);
}

/// TileSetup.
#[derive(Clone, Debug, Default)]
pub struct TileSetup {
    tiles: Vec<Tile>,
    min_tile: u32,
    max_tile: u32,
    alignment: u32,
    max_fragments: u32,
}

impl TileSetup {
    pub fn new() -> Self {
        Self::default()
    }

    /// Init(const Size&, unsigned minTile, unsigned maxTile, unsigned
    /// alignment). As in the original, an alignment or max tile of 0
    /// divides by zero, and a min tile of 0 never stops growing.
    pub fn init(&mut self, width: u32, height: u32, min_tile: u32, max_tile: u32, alignment: u32) {
        self.min_tile = min_tile;
        self.max_tile = max_tile;
        self.alignment = alignment;
        self.tiles.clear();

        let w = width.wrapping_add(alignment).wrapping_sub(1);
        let h = alignment.wrapping_add(height).wrapping_sub(1);
        let aligned_w = w.wrapping_sub(w % alignment);
        let aligned_h = h.wrapping_sub(h % alignment);
        let max = self.max_tile;
        let nx = aligned_w / max;
        let ny = aligned_h / max;

        // The three std::lists of the original: free parts of the current
        // tile, regions being placed, and regions for the next round.
        let mut free: Vec<Area> = Vec::new();
        let mut regions: Vec<Area> = Vec::new();
        let mut pending: Vec<Area> = Vec::new();

        // Full tiles; the last row and column are clipped to the image.
        if max <= aligned_h {
            for y in 0..ny {
                if max > aligned_w {
                    continue;
                }
                for x in 0..nx {
                    let m = self.max_tile;
                    let mut sub = SubTile {
                        src_x: m.wrapping_mul(x),
                        src_y: m.wrapping_mul(y),
                        tile_x: 0,
                        tile_y: 0,
                        width: m,
                        height: m,
                    };
                    let over = sub.src_x.wrapping_add(m).wrapping_sub(width).cast_signed();
                    if over > 0 {
                        sub.width = m.wrapping_sub(over.cast_unsigned());
                    }
                    let over = sub.src_y.wrapping_add(m).wrapping_sub(height).cast_signed();
                    if over > 0 {
                        sub.height = m.wrapping_sub(over.cast_unsigned());
                    }
                    self.tiles.push(Tile { sub_tiles: vec![sub], width: m, height: m });
                }
            }
        }
        let max = self.max_tile;
        let full_w = max.wrapping_mul(nx);
        let full_h = max.wrapping_mul(ny);
        if full_w < width && full_h != 0 {
            pending.push(Area { left: full_w, top: 0, right: aligned_w, bottom: full_h });
        }
        if full_h < height {
            pending.push(Area { left: 0, top: full_h, right: aligned_w, bottom: aligned_h });
        }
        self.max_fragments = 1;
        if pending.is_empty() {
            return;
        }

        let mut remaining =
            aligned_h.wrapping_mul(aligned_w).wrapping_sub(max.wrapping_mul(max).wrapping_mul(ny.wrapping_mul(nx)));
        let mut current = 0usize;
        loop {
            std::mem::swap(&mut regions, &mut pending);
            loop {
                if free.is_empty() {
                    // A new tile, sized from what is left to place.
                    let mut tw = self.min_tile;
                    let mut area = tw.wrapping_mul(tw);
                    let mut th = tw;
                    let max_area = self.max_tile.wrapping_mul(self.max_tile);
                    if area < remaining && area < max_area {
                        loop {
                            tw = tw.wrapping_mul(2);
                            if area.wrapping_mul(2) >= remaining {
                                break;
                            }
                            th = th.wrapping_mul(2);
                            area = area.wrapping_mul(4);
                            if area >= remaining || area >= max_area {
                                break;
                            }
                        }
                    }
                    self.tiles.push(Tile { sub_tiles: Vec::new(), width: tw, height: th });
                    current = self.tiles.len() - 1;
                    free.insert(0, Area { left: 0, top: 0, right: tw, bottom: th });
                }

                // The free part where the first region covers the most.
                let region = regions[0];
                let (rw, rh) = (region.width(), region.height());
                let mut best: Option<usize> = None;
                let (mut bw, mut bh, mut best_area) = (0u32, 0u32, 0u32);
                for (i, f) in free.iter().enumerate() {
                    let (fw, fh) = (f.width(), f.height());
                    let w = if rw < fw { rw } else { fw };
                    let h = if rh < fh { rh } else { fh };
                    let a = w.wrapping_mul(h);
                    if a > best_area {
                        best = Some(i);
                        bw = w;
                        bh = h;
                        best_area = a;
                    }
                }
                // The original dereferences a null node here; it cannot
                // happen with non-empty images.
                let Some(bi) = best else { return };
                let b = free[bi];

                let mut sub = SubTile {
                    src_x: region.left,
                    src_y: region.top,
                    tile_x: b.left,
                    tile_y: b.top,
                    width: bw,
                    height: bh,
                };
                let over = bw.wrapping_add(region.left).wrapping_sub(width).cast_signed();
                if over > 0 {
                    sub.width = bw.wrapping_sub(over.cast_unsigned());
                }
                let over = bh.wrapping_add(region.top).wrapping_sub(height).cast_signed();
                if over > 0 {
                    sub.height = bh.wrapping_sub(over.cast_unsigned());
                }
                let tile = &mut self.tiles[current];
                tile.sub_tiles.push(sub);
                let n = tile.sub_tiles.len().trunc::<u32>();
                if self.max_fragments < n {
                    self.max_fragments = n;
                }

                // What is left of the free part: below, then on the right.
                free.remove(bi);
                if b.height() != bh {
                    merge_rectangle(
                        &mut free,
                        Area { left: b.left, top: b.top.wrapping_add(bh), right: b.right, bottom: b.bottom },
                    );
                }
                if b.width() != bw {
                    merge_rectangle(
                        &mut free,
                        Area {
                            left: b.left.wrapping_add(bw),
                            top: b.top,
                            right: b.right,
                            bottom: b.top.wrapping_add(bh),
                        },
                    );
                }

                // What is left of the region: below stays in this round,
                // the right part waits for the next one.
                regions.remove(0);
                if bh != rh {
                    merge_rectangle(
                        &mut regions,
                        Area {
                            left: region.left,
                            top: region.top.wrapping_add(bh),
                            right: region.right,
                            bottom: region.bottom,
                        },
                    );
                }
                if bw != rw {
                    merge_rectangle(
                        &mut pending,
                        Area {
                            left: region.left.wrapping_add(bw),
                            top: region.top,
                            right: region.right,
                            bottom: region.top.wrapping_add(bh),
                        },
                    );
                }
                remaining = remaining.wrapping_sub(best_area);
                if regions.is_empty() {
                    break;
                }
            }
            if pending.is_empty() {
                break;
            }
        }
    }

    /// GetTile(int).
    pub fn get_tile(&self, index: i32) -> &Tile {
        &self.tiles[index.wrap::<usize>()]
    }

    /// `GetTileCount`.
    pub fn get_tile_count(&self) -> u32 {
        self.tiles.len().trunc::<u32>()
    }

    /// `GetMaxFragmentsPerTile`.
    pub fn get_max_fragments_per_tile(&self) -> u32 {
        self.max_fragments
    }

    pub fn tiles(&self) -> &[Tile] {
        &self.tiles
    }
}
