//! DBPF archives (the package format of the `.dat`, `.sc4lot`, `.sc4desc`, `.sc4model` and `.sc4` files of
//! `SimCity` 4) and `RefPack` (QFS) compression, without operating-system services, so the code also builds for
//! `wasm32-unknown-unknown`. Everything works on `Read`, `Write` and `Seek` streams, and time stamps are
//! parameters.
//!
//! - [`dbpf`]: the strict reader (header at offset 0, bounded index, directory of compressed records).
//! - [`dbpf_writer`]: the writer that reuses the space of replaced and deleted records.
//! - [`refpack`]: the `RefPack` coder, with a strict and a game-tolerant decoder.
//!
//! ```
//! use std::io::Cursor;
//!
//! use avenue_dbpf::dbpf::{DBPF, TGI};
//! use avenue_dbpf::dbpf_writer::DBPFWriter;
//!
//! let key = TGI { type_id: 1, group_id: 2, instance_id: 3 };
//! let mut file = Cursor::new(Vec::new());
//! let mut writer = DBPFWriter::new(1_000_000_000);
//! writer.write_record(&mut file, key, b"hello").unwrap();
//! writer.flush(&mut file, 1_000_000_000).unwrap();
//!
//! file.set_position(0);
//! let archive = DBPF::read(&mut file).unwrap();
//! let entry = archive.get_entry(&key).unwrap().clone();
//! assert_eq!(archive.read_entry(&mut file, &entry).unwrap(), b"hello");
//! ```
#![forbid(unsafe_code)]

mod cast;
mod collections;
pub mod dbpf;
pub mod dbpf_writer;
pub mod refpack;
