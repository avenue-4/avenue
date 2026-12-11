//! Survey: which DBPF `TypeIDs` hold UI scripts (`<LEGACY`) and Lua source.
use std::collections::BTreeMap;
use std::io::BufReader;

fn main() {
    let root = std::env::args().nth(1).expect("path to Sim City 4 Deluxe Edition.app/Contents/GameData");
    let mut files = Vec::new();
    for e in walk(std::path::Path::new(&root)) {
        if e.extension().is_some_and(|x| x.eq_ignore_ascii_case("dat")) {
            files.push(e);
        }
    }
    let mut ui: BTreeMap<u32, usize> = BTreeMap::new();
    let mut lua: BTreeMap<u32, usize> = BTreeMap::new();
    let mut luac: BTreeMap<u32, usize> = BTreeMap::new();
    for f in &files {
        let mut r = BufReader::new(std::fs::File::open(f).unwrap());
        let Ok(d) = persist::DBPF::read(&mut r) else { continue };
        for e in &d.entries {
            let Ok(b) = d.read_entry(&mut r, e) else { continue };
            let head = &b[..b.len().min(4096)];
            let s = String::from_utf8_lossy(head);
            if s.contains("<LEGACY") || s.contains("<legacy") {
                *ui.entry(e.tgi.type_id).or_default() += 1;
            } else if b.starts_with(b"\x1bLua") {
                *luac.entry(e.tgi.type_id).or_default() += 1;
            } else if s.contains("function ") && (s.contains("end") || s.contains("--")) && !s.contains('\0') {
                *lua.entry(e.tgi.type_id).or_default() += 1;
            }
        }
        eprintln!("{}", f.display());
    }
    println!("UI: {ui:X?}\nLua text: {lua:X?}\nLua bytecode: {luac:X?}");
}

fn walk(p: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut v = Vec::new();
    if let Ok(rd) = std::fs::read_dir(p) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() { v.extend(walk(&p)) } else { v.push(p) }
        }
    }
    v
}
