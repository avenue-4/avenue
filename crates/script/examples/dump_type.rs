//! Dump entries of one `TypeID` from one .dat: `dump_type <dat> <type hex> [max]`.
use std::io::BufReader;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let t = u32::from_str_radix(a[2].trim_start_matches("0x"), 16).unwrap();
    let max: usize = a.get(3).map_or(3, |s| s.parse().unwrap());
    let mut r = BufReader::new(std::fs::File::open(&a[1]).unwrap());
    let d = persist::DBPF::read(&mut r).unwrap();
    let es: Vec<_> = d.entries.iter().filter(|e| e.tgi.type_id == t).collect();
    let mut groups = std::collections::BTreeMap::<u32, usize>::new();
    for e in &es {
        *groups.entry(e.tgi.group_id).or_default() += 1;
    }
    println!("{} entries, groups {:X?}", es.len(), groups);
    for e in es.iter().take(max) {
        let b = d.read_entry(&mut r, e).unwrap();
        println!(
            "--- {:08X} {:08X} {:08X} ({} bytes)\n{}",
            e.tgi.type_id,
            e.tgi.group_id,
            e.tgi.instance_id,
            b.len(),
            String::from_utf8_lossy(&b[..b.len().min(1500)])
        );
    }
}
