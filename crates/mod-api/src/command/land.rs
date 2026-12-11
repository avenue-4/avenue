//! The command groups that act on the ground: lots and occupants, terrain heights and data view overlays.

use crate::query::OccupantKinds;
use crate::types::{CellRect, CellXZ, Edge, LotConfigId, ObjRef, Tgi};
use crate::wire::{wire_enum, wire_struct, wire_tag};
use crate::world::{NetworkKind, ZoneKind};

use super::MAX_STYLES;

/// The most vertices per side of one [`TerrainCommand::SetAltitudes`].
pub const MAX_ALTITUDE_SIDE: u16 = 128;
/// The most grid overlays one mod may have at once.
pub const MAX_GRID_OVERLAYS: usize = 16;
/// The biggest side of a [`GridOverlay`], in overlay cells.
const MAX_OVERLAY_SIDE: u16 = 256;
/// The most colours of a [`GridOverlay`] palette; the value 255 means "no colour".
const MAX_PALETTE: usize = 255;

/// A change to lots and what stands on them. Each goes through the game's own tools, so it costs money and is
/// refused exactly as the player's action would be.
///
/// A placement carries a `request` number the mod chooses; `Query::PlacedObjects` of that number then answers the
/// objects it made, so the mod can undo them.
#[derive(Clone, PartialEq, Debug)]
pub enum LotCommand {
    /// Changes the zone of the lot on a cell and sets or clears its historical mark (a historical lot is not
    /// redeveloped). `zone` is a [`crate::ZoneKind::index`]; `ZoneKind::Plopped` is the zone of a building the
    /// player placed directly. Needs `sim-write`; the host drops a value that names no zone and a cell that is
    /// outside the city or has no lot.
    SetZone {
        cell_x: i32,
        cell_z: i32,
        zone: u8,
        historical: bool,
    },
    /// Paints a zone on a list of cells of any shape, through the game's own zoning code (it charges the zoning
    /// cost and skips the cells the zoning tool would skip). With `auto_streets` the game lays its streets inside
    /// a large block, as an ordinary zoning drag does; without it the cells are only zoned. `ZoneKind::None`
    /// removes the zone. Needs `sim-write`; the host drops a zone that is not [`crate::ZoneKind::is_placeable`], an
    /// empty list, one over [`crate::world::MAX_ZONE_CELLS`] and one with a cell outside the city.
    PlaceZoneCells {
        zone: ZoneKind,
        cells: Vec<CellXZ>,
        auto_streets: bool,
    },
    /// A prop at a point in world metres.
    PlaceProp {
        request: u32,
        prop: Tgi,
        position: [f32; 3],
        rotation: u8,
    },
    /// A tree or other flora on the ground at (x, z) in world metres.
    PlaceFlora {
        request: u32,
        flora: Tgi,
        position: [f32; 2],
    },
    PlopLot {
        request: u32,
        lot: LotConfigId,
        cell: CellXZ,
        facing: Edge,
    },
    /// Demolishes the chosen kinds of occupants in a rectangle.
    Bulldoze {
        rect: CellRect,
        kinds: OccupantKinds,
    },
    RemoveOccupant {
        object: ObjRef,
    },
    /// Marks the lot on a cell as historical (not redeveloped) or clears the mark.
    SetHistorical {
        cell: CellXZ,
        historical: bool,
    },
    /// The building styles new growth picks from; at most [`MAX_STYLES`].
    SetActiveStyles {
        styles: Vec<u32>,
        one_at_a_time: bool,
    },
}

/// A network laid the way the player's drag lays it.
#[derive(Clone, PartialEq, Debug)]
pub enum NetworkCommand {
    /// Lays a network from one cell to another: a straight run along an axis or a diagonal, built by the game's
    /// own network tool (so it costs what the drag costs, joins what it meets and is refused where the tool refuses
    /// it). The host drops a kind that is not [`NetworkKind::is_draggable`] and an end outside the city.
    Drag { kind: NetworkKind, from: CellXZ, to: CellXZ },
}

/// The shape of a terrain brush stroke.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum TerrainBrush {
    Raise,
    Lower,
    Level,
    Smooth,
}

/// A change to the terrain's heights.
#[derive(Clone, PartialEq, Debug)]
pub enum TerrainCommand {
    /// Sets the heights (metres) of a `width × height` block of terrain vertices from the vertex `origin`, row by
    /// row. Each side is `1..=MAX_ALTITUDE_SIDE`.
    SetAltitudes {
        origin: CellXZ,
        width: u16,
        height: u16,
        heights: Vec<f32>,
    },
    Flatten {
        rect: CellRect,
        height: f32,
    },
    /// `strength` is in `0..=1`.
    Smooth {
        rect: CellRect,
        strength: f32,
    },
    /// One stroke of a round brush at (x, z) in world metres.
    ApplyBrush {
        brush: TerrainBrush,
        center: [f32; 2],
        radius: f32,
        strength: f32,
    },
}

/// A data view painted on the ground: one palette index per overlay cell.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct GridOverlay {
    /// The city cell of the overlay's first value.
    pub origin: CellXZ,
    pub width: u16,
    pub height: u16,
    /// City cells per side of one overlay cell: 1, 2, 4 or 8.
    pub cell_span: u8,
    /// `width × height` palette indices, row by row; 255 leaves the cell clear.
    pub values: Vec<u8>,
    /// RGBA colours.
    pub palette: Vec<[u8; 4]>,
    pub opacity: u8,
    /// Overlays of one mod are painted from the lowest `order` up.
    pub order: i32,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum OverlayCommand {
    /// Adds or replaces (same `id`) an overlay; at most [`MAX_GRID_OVERLAYS`] per mod.
    SetGridOverlay {
        id: u32,
        overlay: Box<GridOverlay>,
    },
    ClearGridOverlay {
        id: u32,
    },
    ClearGridOverlays,
}

wire_enum!(LotCommand {
    0 => PlaceProp { request, prop, position, rotation },
    1 => PlaceFlora { request, flora, position },
    2 => PlopLot { request, lot, cell, facing },
    3 => Bulldoze { rect, kinds },
    4 => RemoveOccupant { object },
    5 => SetHistorical { cell, historical },
    6 => SetActiveStyles { styles, one_at_a_time },
    7 => SetZone { cell_x, cell_z, zone, historical },
    8 => PlaceZoneCells { zone, cells, auto_streets },
});
wire_enum!(NetworkCommand { 0 => Drag { kind, from, to } });
wire_tag!(TerrainBrush { Raise = 0, Lower = 1, Level = 2, Smooth = 3 });
wire_enum!(TerrainCommand {
    0 => SetAltitudes { origin, width, height, heights },
    1 => Flatten { rect, height },
    2 => Smooth { rect, strength },
    3 => ApplyBrush { brush, center, radius, strength },
});
wire_struct!(GridOverlay { origin, width, height, cell_span, values, palette, opacity, order });
wire_enum!(OverlayCommand {
    0 => SetGridOverlay { id, overlay },
    1 => ClearGridOverlay { id },
    2 => ClearGridOverlays,
});

fn finite(values: &[f32]) -> Result<(), String> {
    if values.iter().all(|v| v.is_finite()) { Ok(()) } else { Err("a value is not a number".to_owned()) }
}

fn upright(rect: CellRect) -> Result<(), String> {
    if rect.x1 >= rect.x0 && rect.z1 >= rect.z0 { Ok(()) } else { Err("the rectangle is turned around".to_owned()) }
}

fn unit(strength: f32) -> Result<(), String> {
    if (0.0..=1.0).contains(&strength) { Ok(()) } else { Err(format!("the strength {strength} is not in 0..=1")) }
}

impl LotCommand {
    /// Whether the host takes the command, as far as the command alone can say.
    ///
    /// # Errors
    /// Why it is refused.
    pub fn check(&self) -> Result<(), String> {
        match self {
            LotCommand::PlaceProp { position, .. } => finite(position),
            LotCommand::PlaceFlora { position, .. } => finite(position),
            LotCommand::Bulldoze { rect, kinds } => {
                if kinds.is_empty() {
                    return Err("it names no kind of occupant".to_owned());
                }
                upright(*rect)
            }
            LotCommand::SetActiveStyles { styles, .. } => {
                if styles.len() <= MAX_STYLES {
                    Ok(())
                } else {
                    Err(format!("over {MAX_STYLES} styles"))
                }
            }
            LotCommand::PlaceZoneCells { zone, cells, .. } => {
                if !zone.is_placeable() {
                    return Err(format!("the zone {zone:?} cannot be placed"));
                }
                if cells.is_empty() || cells.len() > crate::world::MAX_ZONE_CELLS {
                    return Err(format!("a zone needs 1..={} cells", crate::world::MAX_ZONE_CELLS));
                }
                Ok(())
            }
            LotCommand::PlopLot { .. }
            | LotCommand::RemoveOccupant { .. }
            | LotCommand::SetHistorical { .. }
            | LotCommand::SetZone { .. } => Ok(()),
        }
    }
}

impl NetworkCommand {
    /// Whether the host takes the command, as far as the command alone can say.
    ///
    /// # Errors
    /// Why it is refused.
    pub fn check(&self) -> Result<(), String> {
        let NetworkCommand::Drag { kind, .. } = self;
        if kind.is_draggable() { Ok(()) } else { Err(format!("the network {kind:?} cannot be dragged")) }
    }
}

impl TerrainCommand {
    /// Whether the host takes the command.
    ///
    /// # Errors
    /// Why it is refused.
    pub fn check(&self) -> Result<(), String> {
        match self {
            TerrainCommand::SetAltitudes { width, height, heights, .. } => {
                let side = 1..=MAX_ALTITUDE_SIDE;
                if !side.contains(width) || !side.contains(height) {
                    return Err(format!("each side must be 1..={MAX_ALTITUDE_SIDE} vertices"));
                }
                if heights.len() != usize::from(*width) * usize::from(*height) {
                    return Err("the heights do not match the sides".to_owned());
                }
                finite(heights)
            }
            TerrainCommand::Flatten { rect, height } => {
                finite(&[*height])?;
                upright(*rect)
            }
            TerrainCommand::Smooth { rect, strength } => {
                unit(*strength)?;
                upright(*rect)
            }
            TerrainCommand::ApplyBrush { center, radius, strength, .. } => {
                finite(center)?;
                finite(&[*radius])?;
                if *radius <= 0.0 {
                    return Err("the radius is not positive".to_owned());
                }
                unit(*strength)
            }
        }
    }
}

impl GridOverlay {
    /// Whether the host takes the overlay.
    ///
    /// # Errors
    /// Why it is refused.
    pub fn check(&self) -> Result<(), String> {
        let side = 1..=MAX_OVERLAY_SIDE;
        if !side.contains(&self.width) || !side.contains(&self.height) {
            return Err(format!("each side must be 1..={MAX_OVERLAY_SIDE}"));
        }
        if !matches!(self.cell_span, 1 | 2 | 4 | 8) {
            return Err(format!("the cell span {} is not 1, 2, 4 or 8", self.cell_span));
        }
        if self.values.len() != usize::from(self.width) * usize::from(self.height) {
            return Err("the values do not match the sides".to_owned());
        }
        if self.palette.len() > MAX_PALETTE {
            return Err(format!("over {MAX_PALETTE} colours"));
        }
        if self.values.iter().any(|v| *v != u8::MAX && usize::from(*v) >= self.palette.len()) {
            return Err("a value names no colour of the palette".to_owned());
        }
        Ok(())
    }
}
