//! Flat shapes a mod paints on the city's ground. They are drawn only: they change nothing in the simulation.
//!
//! A mod describes a shape as triangles on the map plane; the host lays them on the terrain. Shapes are queued with
//! [`crate::GroundCommand::SetShape`] and removed with [`crate::GroundCommand::ClearShape`] or
//! [`crate::GroundCommand::ClearShapes`].

/// The most shapes one mod may have at a time.
pub const MAX_GROUND_SHAPES: usize = 8192;
/// The most vertices of one shape.
pub const MAX_SHAPE_VERTICES: usize = 16_384;
/// The most vertices of all the shapes of one mod together.
pub const MAX_MOD_VERTICES: usize = 1 << 20;
/// The most indices of one shape. The vertex cap alone does not bound the work of a shape: a few vertices can be
/// named by any number of triangles.
pub const MAX_SHAPE_INDICES: usize = MAX_SHAPE_VERTICES * 6;
/// The most indices of all the shapes of one mod together.
pub const MAX_MOD_INDICES: usize = MAX_MOD_VERTICES * 6;

/// A corner of a shape: a place on the map, in world metres (x east, z south; 16 m per cell), and its colour.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct GroundVertex {
    pub x: f32,
    pub z: f32,
    /// Red, green, blue and alpha; the alpha is how much of the ground the paint covers.
    pub rgba: [u8; 4],
}

/// How a texture repeats over the ground.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct UvMap {
    /// The side of one repeat of the texture, in metres.
    pub scale_m: f32,
    /// The rotation of the texture, in turns (1.0 is a full circle).
    pub turns: f32,
    /// The shift of the texture, in repeats.
    pub offset: [f32; 2],
}

impl Default for UvMap {
    /// One repeat per cell, not rotated and not shifted.
    fn default() -> Self {
        UvMap { scale_m: 16.0, turns: 0.0, offset: [0.0, 0.0] }
    }
}

/// A set of triangles on the ground that share a draw order and a texture.
#[derive(Clone, PartialEq, Debug)]
pub struct GroundShape {
    /// The draw order among the mod's shapes: a higher value is drawn on top.
    pub order: i32,
    /// The type, group and instance of a ground texture among the game's resources; `None` paints the vertex
    /// colours alone.
    pub texture: Option<(u32, u32, u32)>,
    /// How the texture repeats; its scale is not used without a texture.
    pub uv: UvMap,
    pub vertices: Vec<GroundVertex>,
    /// A triangle list: every three indices into `vertices` are a triangle.
    pub indices: Vec<u16>,
}

impl GroundShape {
    /// Whether the shape can be drawn. The host drops a shape that fails.
    ///
    /// The per-mod limits ([`MAX_GROUND_SHAPES`], [`MAX_MOD_VERTICES`], [`MAX_MOD_INDICES`]) are not checked here:
    /// one shape does not know about the others.
    ///
    /// # Errors
    /// What is wrong, in words for the log: too many vertices or indices, a coordinate or texture value that is not finite, a
    /// textured shape whose scale is not positive, indices that do not make whole triangles, or an index past the
    /// last vertex.
    pub fn check(&self) -> Result<(), String> {
        let count = self.vertices.len();
        if count > MAX_SHAPE_VERTICES {
            return Err(format!("{count} vertices are more than the {MAX_SHAPE_VERTICES} a shape may have"));
        }
        let indices = self.indices.len();
        if indices > MAX_SHAPE_INDICES {
            return Err(format!("{indices} indices are more than the {MAX_SHAPE_INDICES} a shape may have"));
        }
        if let Some(at) = self.vertices.iter().position(|v| !(v.x.is_finite() && v.z.is_finite())) {
            return Err(format!("vertex {at} has a coordinate that is not finite"));
        }
        let UvMap { scale_m, turns, offset } = self.uv;
        if ![scale_m, turns, offset[0], offset[1]].iter().all(|value| value.is_finite()) {
            return Err("the texture mapping has a value that is not finite".to_owned());
        }
        if self.texture.is_some() && scale_m <= 0.0 {
            return Err(format!("a textured shape needs a positive scale, not {scale_m}"));
        }
        if !self.indices.len().is_multiple_of(3) {
            return Err(format!("{} indices do not make whole triangles", self.indices.len()));
        }
        if let Some(index) = self.indices.iter().find(|index| usize::from(**index) >= count) {
            return Err(format!("index {index} is past the last of {count} vertices"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vertex(x: f32, z: f32) -> GroundVertex {
        GroundVertex { x, z, rgba: [255, 255, 255, 255] }
    }

    fn triangle() -> GroundShape {
        GroundShape {
            order: 0,
            texture: None,
            uv: UvMap::default(),
            vertices: vec![vertex(0.0, 0.0), vertex(16.0, 0.0), vertex(0.0, 16.0)],
            indices: vec![0, 1, 2],
        }
    }

    fn refusal(shape: &GroundShape) -> String {
        shape.check().expect_err("the shape is refused")
    }

    #[test]
    fn the_default_mapping_is_one_repeat_per_cell() {
        assert_eq!(UvMap::default(), UvMap { scale_m: 16.0, turns: 0.0, offset: [0.0, 0.0] });
    }

    #[test]
    fn a_valid_shape_passes() {
        assert_eq!(triangle().check(), Ok(()));
        let textured = GroundShape { texture: Some((1, 2, 3)), ..triangle() };
        assert_eq!(textured.check(), Ok(()));
        let empty = GroundShape { vertices: Vec::new(), indices: Vec::new(), ..triangle() };
        assert_eq!(empty.check(), Ok(()));
    }

    #[test]
    fn a_nan_coordinate_is_refused() {
        let mut shape = triangle();
        shape.vertices[1].x = f32::NAN;
        assert!(refusal(&shape).contains("vertex 1"));
        let mut shape = triangle();
        shape.vertices[2].z = f32::NEG_INFINITY;
        assert!(refusal(&shape).contains("vertex 2"));
    }

    #[test]
    fn an_infinite_mapping_value_is_refused_with_or_without_a_texture() {
        let good = UvMap::default();
        for uv in [
            UvMap { scale_m: f32::INFINITY, ..good },
            UvMap { turns: f32::NAN, ..good },
            UvMap { offset: [f32::INFINITY, 0.0], ..good },
            UvMap { offset: [0.0, f32::NEG_INFINITY], ..good },
        ] {
            for texture in [None, Some((1, 2, 3))] {
                assert!(refusal(&GroundShape { texture, uv, ..triangle() }).contains("not finite"));
            }
        }
    }

    #[test]
    fn only_a_textured_shape_needs_a_positive_scale() {
        for scale_m in [0.0, -4.0] {
            let uv = UvMap { scale_m, ..UvMap::default() };
            assert_eq!(GroundShape { uv, ..triangle() }.check(), Ok(()));
            assert!(refusal(&GroundShape { uv, texture: Some((1, 2, 3)), ..triangle() }).contains("positive scale"));
        }
    }

    #[test]
    fn an_index_past_the_last_vertex_is_refused() {
        let shape = GroundShape { indices: vec![0, 1, 3], ..triangle() };
        assert!(refusal(&shape).contains("index 3"));
    }

    #[test]
    fn indices_that_are_not_whole_triangles_are_refused() {
        let shape = GroundShape { indices: vec![0, 1, 2, 0], ..triangle() };
        assert!(refusal(&shape).contains("whole triangles"));
    }

    #[test]
    fn the_vertex_cap_is_the_last_count_allowed() {
        let full = GroundShape { vertices: vec![vertex(0.0, 0.0); MAX_SHAPE_VERTICES], ..triangle() };
        assert_eq!(full.check(), Ok(()));
        let over = GroundShape { vertices: vec![vertex(0.0, 0.0); MAX_SHAPE_VERTICES + 1], ..triangle() };
        assert!(refusal(&over).contains("more than"));
    }

    #[test]
    fn the_index_cap_is_the_last_count_allowed() {
        assert_eq!(MAX_SHAPE_INDICES, 98_304);
        let full = GroundShape { indices: vec![0; MAX_SHAPE_INDICES], ..triangle() };
        assert_eq!(full.check(), Ok(()));
        let over = GroundShape { indices: vec![0; MAX_SHAPE_INDICES + 3], ..triangle() };
        assert!(refusal(&over).contains("indices are more than"));
    }
}
