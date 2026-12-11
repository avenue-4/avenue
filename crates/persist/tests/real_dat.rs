use framework::refpack;

#[test]
#[ignore = "needs the Steam install of SimCity 4 Deluxe"]
fn compress_matches_1_dat() {
    use persist::dbpf::DBPF;
    let path = framework::install_dir::game_data_dir()
        .expect("the Steam SimCity 4 Deluxe GameData folder")
        .join("SimCity_1.dat");
    let mut r = std::io::BufReader::new(std::fs::File::open(path).unwrap());
    let d = DBPF::read(&mut r).unwrap();
    let mut checked = 0;
    for e in d.entries.iter().filter(|e| e.compressed) {
        let raw = d.read_entry_raw(&mut r, e).unwrap();
        let dec = refpack::decompress(&raw[4..]).unwrap();
        let quick = dec.len() >= 250_001;
        assert_eq!(refpack::compress(&dec, quick), &raw[4..]);
        checked += 1;
        if checked == 5000 {
            break;
        }
    }
    assert_eq!(checked, 5000);
}
