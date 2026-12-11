use super::*;
use crate::dbpf::TGI;
use crate::record::SerialRecord;

struct TestResource {
    version: u32,
    x: f32,
    y: f32,
    name: String,
}

impl TestResource {
    fn new() -> Self {
        Self { version: 0, x: 0.0, y: 0.0, name: String::new() }
    }
}

impl PersistSerializable for TestResource {
    fn serialize_read(&mut self, record: &mut SerialRecord) -> io::Result<()> {
        self.version = record.get_u32()?;
        self.x = record.get_f32()?;
        self.y = record.get_f32()?;
        self.name = record.get_string()?;
        Ok(())
    }

    fn serialize_write(&self, record: &mut SerialRecord) -> io::Result<()> {
        record.set_u32(self.version);
        record.set_f32(self.x);
        record.set_f32(self.y);
        record.set_string(&self.name);
        Ok(())
    }
}

#[test]
fn test_round_trip_no_dependents() {
    // 1.2345 changes if a write rounds it to 3 decimals; the save format keeps every bit.
    let original = TestResource { version: 3, x: 1.2345, y: -2.7, name: "test_obj".into() };

    let mut write_record = SerialRecord::new_writer();
    write_root(&original, &mut write_record, &[]).unwrap();

    let data = write_record.into_data();
    let mut read_record = SerialRecord::from_data(data);
    let mut loaded = TestResource::new();
    let deps = read_root(&mut loaded, &mut read_record).unwrap();

    assert_eq!(loaded.version, 3);
    assert_eq!(loaded.x.to_bits(), 1.2345f32.to_bits());
    assert_eq!(loaded.y.to_bits(), (-2.7f32).to_bits());
    assert_eq!(loaded.name, "test_obj");
    assert!(deps.is_empty());
}

#[test]
fn test_round_trip_with_dependents() {
    let resource = TestResource { version: 1, x: 0.0, y: 0.0, name: "parent".into() };

    let deps = vec![
        DependentResource { key: TGI { type_id: 0x100, group_id: 0x200, instance_id: 0x300 } },
        DependentResource { key: TGI { type_id: 0x400, group_id: 0x500, instance_id: 0x600 } },
    ];

    let mut write_record = SerialRecord::new_writer();
    write_root(&resource, &mut write_record, &deps).unwrap();

    let data = write_record.into_data();
    let mut read_record = SerialRecord::from_data(data);
    let mut loaded = TestResource::new();
    let loaded_deps = read_root(&mut loaded, &mut read_record).unwrap();

    assert_eq!(loaded.name, "parent");
    assert_eq!(loaded_deps.len(), 2);
    assert_eq!(loaded_deps[0].key.type_id, 0x100);
    assert_eq!(loaded_deps[1].key.type_id, 0x400);
}
