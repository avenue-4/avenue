//! The DBPF writer. The writer is [`avenue_dbpf::dbpf_writer::DBPFWriter`], which takes every time stamp as a
//! parameter; this wrapper keeps the engine's API and stamps the files with the platform clock
//! (`framework::clock`, fixed in deterministic mode).

use std::io::{self, Read, Seek, Write};

use framework::cast::*;

use crate::dbpf::{DBPF, TGI};

/// Writes records into a DBPF file, reusing the space of replaced and deleted ones. The creation and modification
/// times come from the platform clock.
pub struct DBPFWriter(avenue_dbpf::dbpf_writer::DBPFWriter);

/// `time(0)` through the platform clock.
fn now() -> u32 {
    framework::clock::c_time().trunc::<u32>()
}

impl Default for DBPFWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl DBPFWriter {
    /// A writer for an empty file, created now.
    pub fn new() -> Self {
        Self(avenue_dbpf::dbpf_writer::DBPFWriter::new(now()))
    }

    /// A writer that continues the file `dbpf` was read from, keeping its header (creation time included), index
    /// and holes. See [`avenue_dbpf::dbpf_writer::DBPFWriter::from_dbpf`] for the files it refuses.
    pub fn from_dbpf<R: Read + Seek>(dbpf: &DBPF, reader: &mut R) -> io::Result<Self> {
        avenue_dbpf::dbpf_writer::DBPFWriter::from_dbpf(dbpf, reader).map(Self)
    }

    pub fn enable_compression_all(&mut self, enable: bool) {
        self.0.enable_compression_all(enable);
    }

    pub fn enable_compression_by_type(&mut self, type_id: u32, enable: bool) {
        self.0.enable_compression_by_type(type_id, enable);
    }

    pub fn enable_compression_by_group(&mut self, group_id: u32, enable: bool) {
        self.0.enable_compression_by_group(group_id, enable);
    }

    pub fn set_hole_use_flags(&mut self, flags: u32) {
        self.0.set_hole_use_flags(flags);
    }

    pub fn set_user_version(&mut self, major: u32, minor: u32) {
        self.0.set_user_version(major, minor);
    }

    pub fn write_record<W: Write + Seek>(&mut self, writer: &mut W, tgi: TGI, record_data: &[u8]) -> io::Result<()> {
        self.0.write_record(writer, tgi, record_data)
    }

    pub fn delete_record(&mut self, tgi: &TGI) -> bool {
        self.0.delete_record(tgi)
    }

    /// Writes the directory, index, holes and header, stamped as modified now.
    pub fn flush<W: Write + Seek>(&mut self, writer: &mut W) -> io::Result<()> {
        self.0.flush(writer, now())
    }

    pub fn entry_count(&self) -> usize {
        self.0.entry_count()
    }

    pub fn has_record(&self, tgi: &TGI) -> bool {
        self.0.has_record(tgi)
    }

    pub fn free_space_total(&self) -> u32 {
        self.0.free_space_total()
    }

    pub fn hole_count(&self) -> usize {
        self.0.hole_count()
    }
}

#[cfg(test)]
mod tests;
