//! Edits the file in place: the replaced line and its CR/LF are swapped for "Key = Value\n".
//! Everything else keeps its case, order and line endings.
use super::*;

fn ini(raw: &[u8]) -> IniFile {
    let mut i = IniFile::new();
    i.raw = Some(raw.to_vec());
    i.reparse();
    i
}

#[test]
fn replaces_in_place_and_keeps_the_rest() {
    let mut i = ini(
        b"[Regional Settings]\r\nName=Old\r\nTerrain type=0\r\nWater Min=60\r\nWater Max=100\r\n[Other]\r\nKey=V\r\n",
    );
    i.write_entry("Regional Settings", "Name", "Shutdown Town");
    i.write_number("Regional Settings", "Terrain type", 1);
    i.write_number("Regional Settings", "Water Min", 77);
    i.write_number("Regional Settings", "Water Max", 200);
    assert_eq!(
        i.raw.as_deref().unwrap(),
        b"[Regional Settings]\r\nName = Shutdown Town\nTerrain type = 1\nWater Min = 77\nWater Max = 200\n[Other]\r\nKey=V\r\n"
    );
    assert_eq!(i.read_entry("Regional Settings", "Name"), Some("Shutdown Town"));
}

#[test]
fn inserts_before_the_next_section_appends_and_adds_sections() {
    let mut i = ini(b"[A]\n; c\nx=1\n\n[B]\ny=2");
    i.write_entry("a", "z", "3");
    assert_eq!(i.raw.as_deref().unwrap(), b"[A]\n; c\nx=1\n\nz = 3\n[B]\ny=2");
    i.write_entry("B", "w", "4");
    assert_eq!(i.raw.as_deref().unwrap(), b"[A]\n; c\nx=1\n\nz = 3\n[B]\ny=2w = 4\n");
    i.write_entry("New", "k", "v");
    assert_eq!(i.raw.as_deref().unwrap(), b"[A]\n; c\nx=1\n\nz = 3\n[B]\ny=2w = 4\n\n[New]\nk = v\n");
    assert!(!i.write_entry("", "k", "v"));
    assert!(!i.write_entry("A", "", "v"));
    let mut e = ini(b"");
    e.write_entry("S", "k", "v");
    assert_eq!(e.raw.as_deref().unwrap(), b"\n\n[S]\nk = v\n");
    let mut n = IniFile::new();
    n.write_entry("S", "k", "v");
    assert_eq!(n.raw.as_deref().unwrap(), b"[S]\nk = v\n");
}
