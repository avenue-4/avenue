//! UndergroundOccupant as Train's `SetPath` sees it.

/// Interface ID for [`UndergroundZipperPiece`]. This exists only in Avenue; the concrete class lives in av_networks, above av_automata.
/// av_automata cannot name the underground occupant class, so the path-setting step asks for this interface instead. Only `UndergroundOccupantCom` answers it; the query fails for any other network occupant.
pub const IID_PORT_UNDERGROUND_ZIPPER_PIECE: u32 = 0xffff_0d88;

/// Vtable slot 118 on the underground occupant: `GetZipperPieceType(bool&)`.
pub trait UndergroundZipperPiece {
    /// Neither the pipe nor the subway occupant overrides this method, so the base implementation applies.
    fn get_zipper_piece_type(&self, out: &mut bool) -> i32;
}

framework::interface_id!(dyn UndergroundZipperPiece = IID_PORT_UNDERGROUND_ZIPPER_PIECE);
