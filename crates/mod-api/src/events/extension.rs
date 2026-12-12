//! The events of the hooks API 1.1 adds after `EdgeTable` (62..=72), and the answers of their replacement and
//! gather hooks. The batch hooks (terrain diagonals, bridge abutments, tile subsets, slopes) carry every item of one
//! solve in flat lists, so a mod is called once per solve rather than once per item.

use crate::types::{CellXZ, Date};
use crate::wire::{wire_struct, wire_tag};

/// The most bytes of RUL2 text in one [`NetworkRulesEvent`].
pub const NETWORK_RULES_CHUNK_BYTES: usize = 1 << 20;

/// The game recalculates the budget (hook 62): monthly, and after the player or a mod edits a department.
#[derive(Clone, PartialEq, Debug)]
pub struct BudgetRecalculatingEvent {
    pub date: Date,
    /// The department that was edited; `None` for the monthly pass.
    pub department: Option<u32>,
}

/// The heights of one terrain chunk, to pick each cell's diagonal (hook 63). Render only.
///
/// The answer is a bitset of `width × height` bits, cells row by row from the north-west corner, bit `i % 8` of
/// byte `i / 8`: 1 splits the cell from north-east to south-west, 0 keeps the game's split.
#[derive(Clone, PartialEq, Debug)]
pub struct TerrainChunkEvent {
    /// The chunk's position, in chunks.
    pub chunk_x: u32,
    pub chunk_z: u32,
    /// The chunk's size, in cells.
    pub width: u32,
    pub height: u32,
    /// `(width + 1) × (height + 1)` vertex heights, row by row, in metres.
    pub heights: Vec<f32>,
}

impl TerrainChunkEvent {
    /// The bytes of a full answer: one bit per cell.
    #[must_use]
    pub fn answer_bytes(&self) -> usize {
        usize::try_from(u64::from(self.width) * u64::from(self.height)).map_or(usize::MAX, |cells| cells.div_ceil(8))
    }
}

/// What the game knows of one step of a bridge being dragged.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct BridgeStep {
    /// The deck's altitude, in metres.
    pub alt: f32,
    pub ground: f32,
    pub water: f32,
    /// Something stands in the deck's way.
    pub obstructs: bool,
}

/// The steps of a bridge drag, near abutment first (hook 64). The answer is the index of the step the far abutment
/// goes on.
#[derive(Clone, PartialEq, Debug)]
pub struct BridgeSpanEvent {
    pub steps: Vec<BridgeStep>,
}

/// One line of network rule (RUL2) text, with the order of the file it came from.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Rul2Line {
    /// The file's position in load order.
    pub file: u32,
    pub text: String,
}

/// A chunk of the network rules the game loaded (hook 65), at most [`NETWORK_RULES_CHUNK_BYTES`] of text; chunks
/// come in order, numbered from 0.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct NetworkRulesEvent {
    pub chunk: u32,
    /// The last chunk.
    pub last: bool,
    pub lines: Vec<Rul2Line>,
}

/// A tile the network tool solved for a drag.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TileCandidate {
    pub x: i32,
    pub z: i32,
    /// The networks on the cell, one bit per network type.
    pub network_mask: u32,
    pub rot_flip: u8,
    pub piece_id: u32,
}

/// The tiles of one drag solve (hook 66). Each subscriber answers edits by index; the game applies every
/// subscriber's edits in load order.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TileSubsetsEvent {
    pub candidates: Vec<TileCandidate>,
}

/// A change to one candidate of a [`TileSubsetsEvent`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TileEdit {
    /// The candidate's index.
    pub index: u32,
    pub piece_id: u32,
    pub rot_flip: u8,
}

/// A cell of a drag whose slope may need a constraint.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct SlopeCell {
    pub x: i32,
    pub z: i32,
    pub network_type: u32,
    /// The terrain height, in metres.
    pub height: f32,
}

/// The cells of one drag solve (hook 67). Each subscriber answers height operations; the game applies every
/// subscriber's in load order, with its own terraforming.
#[derive(Clone, PartialEq, Debug)]
pub struct SlopeCellsEvent {
    pub cells: Vec<SlopeCell>,
}

/// How a [`HeightOp`] moves a cell.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum HeightOpKind {
    /// To exactly the target.
    Exact,
    /// Up to the target, if below it.
    AtLeast,
    /// Down to the target, if above it.
    AtMost,
}

/// A height the game gives one cell.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct HeightOp {
    pub x: i32,
    pub z: i32,
    /// In metres.
    pub target_height: f32,
    pub kind: HeightOpKind,
}

/// A puzzle piece about to be placed (hook 68).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PuzzlePieceEvent {
    pub piece_id: u32,
    pub cursor: CellXZ,
    pub rot_flip: u8,
    /// The network tool's word of each neighbour cell: north, north-east, east, south-east, south, south-west,
    /// west, north-west.
    pub neighbours: [u64; 8],
}

/// Where a puzzle piece goes instead.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PiecePlacement {
    pub cell: CellXZ,
    pub rot_flip: u8,
    pub piece_id: u32,
}

/// The player pressed one of the mod's region buttons (hook 69).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RegionButtonEvent {
    pub id: String,
}

/// The player answered one of the mod's questions (hook 70).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ConfirmAnsweredEvent {
    pub id: String,
    pub yes: bool,
}

/// `avenue --mod-run <id> [args…]` (hook 71). The answer is the exit code.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CliCommandEvent {
    pub args: Vec<String>,
}

/// A byte decision (hook 72): the site's id and the bytes to decide on. A site the guest does not know answers
/// nothing.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DecideBytesEvent {
    pub site: u16,
    pub input: Vec<u8>,
}

wire_struct!(BudgetRecalculatingEvent { date, department });
wire_struct!(TerrainChunkEvent { chunk_x, chunk_z, width, height, heights });
wire_struct!(BridgeStep { alt, ground, water, obstructs });
wire_struct!(BridgeSpanEvent { steps });
wire_struct!(Rul2Line { file, text });
wire_struct!(NetworkRulesEvent { chunk, last, lines });
wire_struct!(TileCandidate { x, z, network_mask, rot_flip, piece_id });
wire_struct!(TileSubsetsEvent { candidates });
wire_struct!(TileEdit { index, piece_id, rot_flip });
wire_struct!(SlopeCell { x, z, network_type, height });
wire_struct!(SlopeCellsEvent { cells });
wire_tag!(HeightOpKind { Exact = 0, AtLeast = 1, AtMost = 2 });
wire_struct!(HeightOp { x, z, target_height, kind });
wire_struct!(PuzzlePieceEvent { piece_id, cursor, rot_flip, neighbours });
wire_struct!(PiecePlacement { cell, rot_flip, piece_id });
wire_struct!(RegionButtonEvent { id });
wire_struct!(ConfirmAnsweredEvent { id, yes });
wire_struct!(CliCommandEvent { args });
wire_struct!(DecideBytesEvent { site, input });

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{Wire, from_bytes, to_bytes};
    use std::fmt::Debug;
    use std::fmt::Write as _;

    fn hex<T: Wire + PartialEq + Debug>(event: &T) -> String {
        let bytes = to_bytes(event);
        assert_eq!(from_bytes::<T>(&bytes).as_ref(), Ok(event));
        bytes.iter().fold(String::new(), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
    }

    /// Behaviour: one instance of every event hooks 62..=72 hand a guest encodes to exactly these bytes.
    /// Why: these layouts are frozen for 1.x the moment they ship, like the 1.0 events: an older guest's decoder
    /// refuses trailing bytes, so a field added later would silently turn the hook off for every such guest.
    #[test]
    fn extension_event_layouts_are_pinned() {
        let date = Date { day_number: 1, day: 2, month: 3, year: 4 };
        let cell = CellXZ { x: 5, z: -6 };
        let pinned = [
            (
                hex(&BudgetRecalculatingEvent { date, department: Some(7) }),
                "01000000".to_owned() + "02" + "03" + "04000000" + "01" + "07000000",
            ),
            (
                hex(&TerrainChunkEvent { chunk_x: 1, chunk_z: 2, width: 1, height: 1, heights: vec![0.0; 4] }),
                "0100000002000000010000000100000004000000".to_owned() + &"00".repeat(16),
            ),
            (
                hex(&BridgeSpanEvent {
                    steps: vec![BridgeStep { alt: 1.0, ground: 0.0, water: 0.5, obstructs: true }],
                }),
                "01000000".to_owned() + "0000803f" + "00000000" + "0000003f" + "01",
            ),
            (
                hex(&NetworkRulesEvent { chunk: 2, last: true, lines: vec![Rul2Line { file: 3, text: "a".into() }] }),
                "02000000".to_owned() + "01" + "01000000" + "03000000" + "01000000" + "61",
            ),
            (
                hex(&TileSubsetsEvent {
                    candidates: vec![TileCandidate { x: 1, z: -1, network_mask: 2, rot_flip: 3, piece_id: 4 }],
                }),
                "01000000".to_owned() + "01000000" + "ffffffff" + "02000000" + "03" + "04000000",
            ),
            (
                hex(&SlopeCellsEvent { cells: vec![SlopeCell { x: 1, z: 2, network_type: 3, height: 1.0 }] }),
                "01000000".to_owned() + "01000000" + "02000000" + "03000000" + "0000803f",
            ),
            (
                hex(&PuzzlePieceEvent { piece_id: 9, cursor: cell, rot_flip: 1, neighbours: [0; 8] }),
                "09000000".to_owned() + "05000000" + "faffffff" + "01" + &"00".repeat(64),
            ),
            (hex(&RegionButtonEvent { id: "go".into() }), "02000000676f".to_owned()),
            (hex(&ConfirmAnsweredEvent { id: "go".into(), yes: false }), "02000000676f00".to_owned()),
            (hex(&CliCommandEvent { args: vec!["x".into()] }), "010000000100000078".to_owned()),
            (hex(&DecideBytesEvent { site: 11, input: vec![1, 2] }), "0b00020000000102".to_owned()),
        ];
        for (got, want) in pinned {
            assert_eq!(got, want);
        }
        let answers = [
            (hex(&TileEdit { index: 1, piece_id: 2, rot_flip: 3 }), "010000000200000003"),
            (
                hex(&HeightOp { x: 1, z: 2, target_height: 1.0, kind: HeightOpKind::AtMost }),
                "01000000020000000000803f02",
            ),
            (hex(&PiecePlacement { cell, rot_flip: 1, piece_id: 2 }), "05000000faffffff0102000000"),
        ];
        for (got, want) in answers {
            assert_eq!(got, want);
        }
        assert_eq!(from_bytes::<HeightOpKind>(&[3]), Err(crate::wire::WireError::BadTag(3)));
    }

    /// Behaviour: a chunk's answer has one bit per cell, rounded up to whole bytes.
    #[test]
    fn a_chunk_answer_has_one_bit_per_cell() {
        let chunk = |width, height| TerrainChunkEvent { chunk_x: 0, chunk_z: 0, width, height, heights: Vec::new() };
        assert_eq!(chunk(64, 64).answer_bytes(), 512);
        assert_eq!(chunk(3, 3).answer_bytes(), 2);
        assert_eq!(chunk(0, 5).answer_bytes(), 0);
    }
}
