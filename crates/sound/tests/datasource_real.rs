//! SndSegmentDataSourceCreator on every sound record of Sound.dat: the
//! probe order XA → `UTalk` → WAV, the formats, and the WAV pass-through.

use framework::cast::*;
use sound::gzsound::datasource::creator::SndSegmentDataSourceCreator;
use sound::gzsound::datasource::wav::SndSegmentWavDataSource;
use sound::gzsound::datasource::xa::SndSegmentDataSourceXA;
use sound::interfaces::*;
use sound::{ids, resources, testdata};

fn setup() -> Option<persist::DBPF> {
    let path = testdata::game_file("Sound.dat").or_else(|| testdata::skip("Sound.dat"))?;
    resources::reset();
    resources::add_dat_file(&path).unwrap();
    let mut r = std::io::BufReader::new(std::fs::File::open(&path).unwrap());
    Some(persist::DBPF::read(&mut r).unwrap())
}

#[test]
fn probe_order_and_formats_on_every_record() {
    let Some(dbpf) = setup() else { return };
    let creator = SndSegmentDataSourceCreator::new();
    let mut groups: Vec<u32> =
        dbpf.entries.iter().filter(|e| e.tgi.type_id == ids::TYPE_SOUND).map(|e| e.tgi.group_id).collect();
    groups.sort_unstable();
    groups.dedup();
    for g in &groups {
        creator.add_snd_data_source_def(*g, &format!("0x{g:08x}"));
    }
    let (mut xa, mut wav, mut none) = (0, 0, 0);
    for e in dbpf.entries.iter().filter(|e| e.tgi.type_id == ids::TYPE_SOUND) {
        let key = e.tgi;
        let raw = resources::read_record(&key).unwrap();
        // Only one group per instance id in the shipped data, so the
        // creator's first-group search lands on this record.
        let ds = creator.create_snd_data_source(key.instance_id, 0, None);
        match &raw[..4] {
            [b'X', b'A', _, _] => {
                let ds = ds.expect("XA source");
                assert!(ds.open());
                let f = ds.get_wave_format();
                assert_eq!(f.format_tag, 1);
                assert_eq!(f.bits_per_sample, 16);
                assert_eq!(ds.get_data_size(), u32::from_le_bytes(raw[4..8].try_into().unwrap()));
                ds.close();
                xa += 1;
            }
            b"RIFF" => {
                let ds = ds.expect("WAV source");
                assert!(ds.open());
                let size = ds.get_data_size() as usize;
                let mut buf = vec![0u8; size];
                assert_eq!(ds.read_part(&mut buf), size.trunc::<i32>());
                // Pass-through: the bytes after the 'data' chunk header.
                let at = raw.windows(4).position(|w| w == b"data").unwrap() + 8;
                assert_eq!(&buf[..], &raw[at..at + size]);
                ds.close();
                wav += 1;
            }
            _ => {
                assert!(ds.is_none(), "{key:08x?} ({:?}) must not decode", &raw[..4]);
                none += 1;
            }
        }
    }
    eprintln!("{xa} XA, {wav} WAV, {none} not sound (scores, .hit)");
    assert_eq!((xa, wav, none), (1587, 21, 72));
}

#[test]
fn explicit_types_reject_other_formats() {
    let Some(dbpf) = setup() else { return };
    let first = |magic: &[u8]| {
        dbpf.entries
            .iter()
            .filter(|e| e.tgi.type_id == ids::TYPE_SOUND)
            .find(|e| resources::read_record(&e.tgi).is_some_and(|d| d.starts_with(magic)))
            .map(|e| e.tgi)
            .unwrap()
    };
    let wav_key = first(b"RIFF");
    let xa_key = first(b"XA");
    let xa = SndSegmentDataSourceXA::new(ids::TYPE_SOUND, wav_key.group_id, wav_key.instance_id);
    assert!(!xa.data_is_valid());
    assert_eq!(xa.error_code(), 3, "bad header");
    let wav = SndSegmentWavDataSource::new(ids::TYPE_SOUND, xa_key.group_id, xa_key.instance_id);
    assert!(!wav.data_is_valid());
}
