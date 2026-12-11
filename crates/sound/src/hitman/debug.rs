//! Source file and line maps for .hit data, read from a "<dir><name>.HDB" text file next to the .hit (with a "SOURCEFILE %s  {line,offset}" header and "{%d,%d}" entries). Debug only; no .HDB files ship with the game.
//! Quirk: the line lookup compares each file's name with itself, so the requested name is ignored and the first file containing the line wins. Symbol-file loading parses the file but keeps none of the results.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::com::Object;
use crate::ids;

use super::data_block::CodePtr;
use framework::cast::*;

/// cSourceFileDebugInfo.
pub struct SourceFileDebugInfo {
    pub name: String,
    /// f28 / f30: the data block and its size.
    pub data: Rc<[u8]>,
    pub size: i32,
    /// f38: (line, offset) pairs.
    pub lines: Vec<(i32, i32)>,
}

impl SourceFileDebugInfo {
    /// `LineNumFromOffset`: the line of the first entry at which an offset
    /// `<= off` and an offset `>= off` have both been seen; 0 otherwise.
    pub fn line_num_from_offset(&self, off: i32) -> i32 {
        let (mut le, mut ge) = (false, false);
        for &(line, o) in &self.lines {
            ge |= o >= off;
            le |= o <= off;
            if le && ge {
                return line;
            }
        }
        0
    }
}

pub struct HitDebugInfo {
    service_id: Cell<u32>,
    files: RefCell<Vec<SourceFileDebugInfo>>,
    /// f48: index of the last file added.
    current: Cell<Option<usize>>,
}

impl HitDebugInfo {
    /// `CreatecHitDebugInfo`.
    pub fn new() -> Rc<Self> {
        Rc::new(HitDebugInfo {
            service_id: Cell::new(ids::SERVICE_HITDEBUGINFO),
            files: RefCell::new(Vec::new()),
            current: Cell::new(None),
        })
    }

    pub fn get_service_id(&self) -> u32 {
        self.service_id.get()
    }
    /// `GetServicePriority`: 499998.
    pub fn get_service_priority(&self) -> i32 {
        499998
    }
    pub fn init(&self) -> bool {
        true
    }
    pub fn shutdown(&self) -> bool {
        true
    }

    /// Inserts the new source file at the front of the list and makes it the current file. Lookups walk from the front, so the most recently added file is searched first.
    pub fn add_source_file(&self, name: &str, source: Rc<[u8]>, size: i32) {
        let mut f = self.files.borrow_mut();
        f.insert(0, SourceFileDebugInfo { name: name.to_string(), data: source, size, lines: Vec::new() });
        self.current.set(Some(0));
    }

    /// AddSourceLine(line, offset) to the current file (NULL dereference in
    /// the original without one; ignored here).
    pub fn add_source_line(&self, line: i32, offset: i32) {
        if let Some(i) = self.current.get() {
            self.files.borrow_mut()[i].lines.push((line, offset));
        }
    }

    pub fn get_data_address_from_filename_and_line_num(&self, _name: &str, line: i32) -> Option<CodePtr> {
        for f in self.files.borrow().iter() {
            if let Some(&(_, off)) = f.lines.iter().find(|(l, _)| *l == line)
                && off != 0
            {
                return Some(CodePtr::new(f.data.clone(), off.wrap::<usize>()));
            }
        }
        None
    }

    pub fn get_filename_and_line_num_from_data_address(&self, addr: &CodePtr) -> Option<(String, i32)> {
        let a = addr.address();
        for f in self.files.borrow().iter() {
            let base = f.data.as_ptr() as usize;
            if base <= a && a < base + f.size.wrap::<usize>() {
                let line = f.line_num_from_offset((a - base).trunc::<i32>());
                if line != 0 {
                    return Some((f.name.clone(), line));
                }
            }
        }
        None
    }

    /// `GetDataAddressFromEntryPoint`: `HitMan`'s block data + offset (non-NULL).
    pub fn get_data_address_from_entry_point(&self, id: u32) -> Option<CodePtr> {
        let hm = super::hm()?;
        let (b, o) = hm.get_track_data_block_and_offset(id)?;
        Some(CodePtr::new(b.data_start_address(), o as usize))
    }

    /// `GetHitFilenameFromEntryPoint`: the block's file name.
    pub fn get_hit_filename_from_entry_point(&self, id: u32) -> Option<String> {
        let hm = super::hm()?;
        let (b, _) = hm.get_track_data_block_and_offset(id)?;
        Some(b.get_filename())
    }

    /// LoadDebugInfo(name, data, size): opens "<dir><file name>.HDB" (the
    /// name's drive/directory, its file name, ".HDB"); false when absent.
    /// No .HDB ships with the game. Simplified (documented): the original
    /// reads with fgets(1024) and only tests the leading 'S' before its
    /// sscanf, so a malformed SOURCEFILE line reuses the previous name; the
    /// file must be UTF-8 here.
    pub fn load_debug_info(&self, name: &str, sound_data: &Rc<[u8]>) -> bool {
        let (dir, file) = match name.rfind(['/', '\\']) {
            Some(i) => (&name[..=i], &name[i + 1..]),
            None => ("", name),
        };
        let stem = match file.rfind('.') {
            Some(i) => &file[..i],
            None => file,
        };
        let path = format!("{dir}{stem}.HDB");
        let Ok(text) = std::fs::read_to_string(&path) else { return false };
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("SOURCEFILE ") {
                let src = rest.split_whitespace().next().unwrap_or("");
                self.add_source_file(&format!("{dir}{src}"), sound_data.clone(), sound_data.len().trunc::<i32>());
            } else if let Some(rest) = line.strip_prefix('{') {
                let mut it = rest.trim_end_matches('}').split(',');
                let l = it.next().and_then(|x| x.trim().parse::<i32>().ok()).unwrap_or(0);
                let o = it.next().and_then(|x| x.trim().trim_end_matches('}').parse::<i32>().ok()).unwrap_or(0);
                self.add_source_line(l, o);
            }
        }
        true
    }

    /// `LoadSymbolFile`: true when the file opens (fopen in the original;
    /// existence here); nothing is kept.
    pub fn load_symbol_file(&self, path: &str) -> bool {
        std::fs::metadata(path).is_ok()
    }

    pub fn files(&self) -> usize {
        self.files.borrow().len()
    }
}

crate::concrete_face!(HitDebugInfo = ids::IID_IHITDEBUGINFO);

impl Object for HitDebugInfo {
    framework::interfaces! { HitDebugInfo {
        id ids::IID_IGZSYSTEMSERVICE => |s| s.clone() as framework::DynObj,
        dyn Object,
        id ids::IID_IHITDEBUGINFO => |s| s.clone() as framework::DynObj,
    } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_source_file_is_searched_first() {
        let d = HitDebugInfo::new();
        let a: Rc<[u8]> = Rc::from(vec![0u8; 16]);
        let b: Rc<[u8]> = Rc::from(vec![0u8; 16]);
        d.add_source_file("old.hit", a.clone(), 16);
        d.add_source_line(7, 4);
        d.add_source_file("new.hit", b.clone(), 16);
        d.add_source_line(7, 8);
        let p = d.get_data_address_from_filename_and_line_num("ignored", 7).unwrap();
        assert_eq!(p.address(), b.as_ptr() as usize + 8);
    }
}
