//! A validated path written in the game's compressed route format, byte for byte as the search writes its own
//! (`PathFinderState::get_compressed_route`): the root's type and cell, then runs of 2-bit directions of one type
//! flushed as `type | 0x40`, a count and the packed bytes on a type change or at 255 steps, and any step that is not
//! to a neighbour as `type`, with `0x80` when the cell left has record flag 4, followed by the new cell.

use super::super::snapshot::NetworkMirror;
use super::validate::{ValidPath, on_map};

/// Writes `path` into `out` (cleared first) and the travel types it uses into `types`.
pub(crate) fn encode_compressed(path: &ValidPath, mirror: &NetworkMirror, out: &mut Vec<u8>, types: &mut u32) {
    out.clear();
    *types = 0;
    let Some((root, rest)) = path.nodes.split_first() else { return };
    let flush = |out: &mut Vec<u8>, ty: u8, run: u8, buf: &[u8; 64]| {
        out.push(ty | 0x40);
        out.push(run);
        let k = usize::from(run >> 2) + 1 - usize::from((run & 3) < 1);
        out.extend_from_slice(&buf[..k]);
    };
    out.push(root.travel);
    *types |= 1u32 << (root.travel & 31);
    push_cell(out, root.x, root.z);
    let mut buf = [0u8; 64];
    let mut run: u8 = 0;
    let mut ty = root.travel;
    let mut prev = *root;
    for &cur in rest {
        let dir = match (cur.x - prev.x, cur.z - prev.z) {
            (0, 1) => Some(3u8),
            (0, -1) => Some(1),
            (1, 0) => Some(2),
            (-1, 0) => Some(0),
            _ => None,
        };
        if let Some(dir) = dir {
            if run == 255 || cur.travel != ty {
                if run != 0 {
                    flush(out, ty, run, &buf);
                }
                ty = cur.travel;
                *types |= 1u32 << (ty & 31);
                run = 0;
            }
            let sh = (run << 1) & 6;
            if sh == 0 {
                buf[usize::from(run >> 2)] = dir;
            } else {
                buf[usize::from(run >> 2)] |= dir << sh;
            }
            run += 1;
        } else {
            if run != 0 {
                flush(out, ty, run, &buf);
                run = 0;
            }
            let flag = if on_map(mirror, prev.x, prev.z) {
                let key = (prev.x << mirror.cell_shift | prev.z) as usize;
                (mirror.cells[key].flags << 5) & 0x80
            } else {
                0x80
            };
            out.push(flag | cur.travel);
            push_cell(out, cur.x, cur.z);
            ty = cur.travel;
            *types |= 1u32 << (ty & 31);
        }
        prev = cur;
    }
    if run != 0 {
        flush(out, ty, run, &buf);
    }
}

/// A map cell as its two low bytes (a validated path never leaves the map).
fn push_cell(out: &mut Vec<u8>, x: i32, z: i32) {
    out.push(x as u8);
    out.push(z as u8);
}
