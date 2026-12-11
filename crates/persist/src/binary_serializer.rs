use std::io;

use crate::dbpf::TGI;
use crate::record::SerialRecord;
use framework::cast::*;

/// Trait for objects that can be serialized to/from a binary record.
/// Objects read/write their own fields using the provided [`SerialRecord`],
/// then dependent resources are handled by the `read_root`/`write_root` layer.
pub trait PersistSerializable {
    fn serialize_read(&mut self, record: &mut SerialRecord) -> io::Result<()>;
    fn serialize_write(&self, record: &mut SerialRecord) -> io::Result<()>;
}

/// A dependent resource reference stored after the main object data.
/// After the object's fields, the stream holds a count of dependent resources, each stored as a TGI key.
#[derive(Clone, Debug)]
pub struct DependentResource {
    pub key: TGI,
}

/// Reads an object graph from a binary record:
/// 1. Call `resource.serialize_read(record)` to read the object's fields
/// 2. Read the dependent resource count (u32)
/// 3. For each dependent, read its TGI (type, instance, group)
pub fn read_root<T: PersistSerializable>(
    resource: &mut T,
    record: &mut SerialRecord,
) -> io::Result<Vec<DependentResource>> {
    resource.serialize_read(record)?;

    let dep_count = record.get_u32().unwrap_or(0);
    let mut dependents = Vec::with_capacity(dep_count as usize);

    for _ in 0..dep_count {
        let type_id = record.get_u32()?;
        let group_id = record.get_u32()?;
        let instance_id = record.get_u32()?;
        dependents.push(DependentResource { key: TGI { type_id, group_id, instance_id } });
    }

    Ok(dependents)
}

/// Writes an object graph to a binary record:
/// 1. Call `resource.serialize_write(record)` to write the object's fields
/// 2. Write the dependent resource count (u32)
/// 3. For each dependent, write its TGI (type, instance, group)
pub fn write_root<T: PersistSerializable>(
    resource: &T,
    record: &mut SerialRecord,
    dependents: &[DependentResource],
) -> io::Result<()> {
    resource.serialize_write(record)?;

    record.set_u32(dependents.len().trunc::<u32>());
    for dep in dependents {
        record.set_u32(dep.key.type_id);
        record.set_u32(dep.key.group_id);
        record.set_u32(dep.key.instance_id);
    }

    Ok(())
}

/// Typed field reads from a binary stream.
/// Each read method takes a debug name parameter that the binary reader does not use,
/// so it is omitted here for simplicity.
/// The [`PersistSerializer`] and [`SerialRecord`] provide the raw reads; this module adds the
/// `read_root`/`write_root` object-graph layer on top.
#[cfg(test)]
mod tests;
