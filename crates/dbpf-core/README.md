# avenue-dbpf

DBPF archives and `RefPack` (QFS) compression for [Avenue 4](https://avenue4.dev) and its mods: the package format
of the `.dat`, `.sc4lot`, `.sc4desc`, `.sc4model` and `.sc4` files of SimCity 4.

- `dbpf`: a strict reader. The header must be at offset 0; index counts, offsets and record ranges that do not fit
  the file are refused before anything is allocated.
- `dbpf_writer`: a writer that keeps the game's on-disk layout, reuses the space of replaced and deleted records and
  compresses records by type, by group or all of them. Reopening a file refuses inconsistent index or hole-table
  metadata and records that overlap each other, the header or the tables, and drops hole entries that would hand
  out live bytes. A failed write or flush leaves the writer refusing every later one.
- `refpack`: the `RefPack` coder, with a strict decoder that reports every malformed stream and a tolerant one that
  decodes what the game accepts.

The crate has no dependencies, uses no `unsafe` and no operating-system services, and builds for
`wasm32-unknown-unknown`. It reads no clock: the caller gives every time stamp.

```toml
[dependencies]
avenue-dbpf = "0.0.1"
```

```rust
use std::io::Cursor;

use avenue_dbpf::dbpf::{DBPF, TGI};
use avenue_dbpf::dbpf_writer::DBPFWriter;

let key = TGI { type_id: 1, group_id: 2, instance_id: 3 };
let mut file = Cursor::new(Vec::new());
let mut writer = DBPFWriter::new(1_000_000_000);
writer.write_record(&mut file, key, b"hello").unwrap();
writer.flush(&mut file, 1_000_000_000).unwrap();

file.set_position(0);
let archive = DBPF::read(&mut file).unwrap();
let entry = archive.get_entry(&key).unwrap().clone();
assert_eq!(archive.read_entry(&mut file, &entry).unwrap(), b"hello");
```

While the crate is on `0.0.x`, a caret requirement such as `"0.0.1"` matches that exact version only.

The crate lives in the Avenue engine repository (`crates/dbpf-core`) and is published from there.

## License

GPL-3.0-or-later, the same as the engine. See [LICENSE](LICENSE).
