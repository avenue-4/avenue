use super::*;

#[test]
fn empty_box_is_inverted() {
    let b = BoundingBox::EMPTY;
    assert!(b.min[0] > b.max[0]);
    assert_eq!(b.min, [1.0; 3]);
    assert_eq!(b.max, [0.0; 3]);
}

#[test]
fn vertex_position_reads_first_12_bytes_at_stride() {
    let mut data = Vec::new();
    for v in [[1.0f32, 2.0, 3.0, 9.0, 9.0], [4.0, 5.0, 6.0, 9.0, 9.0]] {
        for f in v {
            data.extend_from_slice(&f.to_le_bytes());
        }
    }
    let va = VertexArray { format: 2, stride: 20, count: 2, data, bbox: BoundingBox::EMPTY };
    assert_eq!(va.position(0), [1.0, 2.0, 3.0]);
    assert_eq!(va.position(1), [4.0, 5.0, 6.0]);
}

/// Dropping the mesh releases its three arrays.
#[test]
fn model_data_holds_shared_arrays() {
    let idx = Arc::new(IndexArray { indices: vec![0, 1, 2] });
    let prims = Arc::new(PrimitiveArray { prims: vec![PrimitiveData { prim_type: 0, first: 0, count: 3 }] });
    let mut d = ModelData::default();
    assert!(d.meshes.is_empty() && d.materials.is_empty());
    d.meshes.push(ModelMesh { vertices: None, indices: Some(idx.clone()), prims: Some(prims.clone()) });
    d.materials.push(Material::default());
    assert_eq!(Arc::strong_count(&idx), 2);
    let e = d.clone();
    assert_eq!(e, d);
    assert_eq!(Arc::strong_count(&prims), 3);
    drop(d);
    drop(e);
    assert_eq!(Arc::strong_count(&idx), 1);
    assert_eq!(Arc::strong_count(&prims), 1);
}
