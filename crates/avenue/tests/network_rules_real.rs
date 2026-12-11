//! Real data: the tokenizer is initialised on the file the resource lookup returns, a serial record file over `SimCity_1.dat`, and the tile evaluator loads the road rules (ids 8 and 7) that network-type reload produces.
//! Before the fix the tokenizer downcast the file to a type the resource lookup never returns, so every evaluator came out empty, the network solver solved no cell and placement returned status 2.
//! Skips without the game installed.

use av_iface::prelude::ctx;
use std::rc::Rc;

use av_iface::gz::{PersistDBSegment, PersistResourceKey, PersistResourceManagerInterface};
use av_networks::network_rules::{FileTokenizer, TileEvaluator, read_line};

mod common;

fn game_data() -> Option<std::path::PathBuf> {
    common::game_data_dir().map(|d| d.join("SimCity_1.dat"))
}

/// `SL::spRM` over `SimCity_1.dat` and a framework whose COM has the `ResMan` director's
/// DBSerialRecordAsFile (0x0a32c0da), which `GetResourceAsFile` creates. Keep both alive.
fn install_sp_rm() -> Option<(Rc<dyn PersistResourceManagerInterface>, Rc<av_base::Framework>)> {
    let path = game_data()?;
    let seg = avenue::db_segment::DBSegmentPackedFile::new();
    let seg: Rc<dyn PersistDBSegment> = seg;
    assert!(seg.init());
    seg.set_path(&framework::EngineString::from_str(path.to_str()?));
    assert!(seg.open(true, false), "open SimCity_1.dat");
    let rm = persist::resource_manager::PersistResourceManagerImpl::new();
    let rm: Rc<dyn PersistResourceManagerInterface> = rm;
    assert!(rm.register_db_segment(&seg));
    ctx().set_rm(Some(rm.clone()));
    let fw = av_base::Framework::new();
    fw.com().root_director_mut().add_class_rc(av_lib::utility::CLSID_GZ_DB_SERIAL_RECORD_AS_IGZ_FILE, || {
        av_lib::utility::DBSerialRecordAsFile::new(None) as Rc<dyn framework::Object>
    });
    Some((rm, fw))
}

/// The road's complex (8) and simple (7) evaluator resources (`RELOAD_TABLE`, `network_tool.rs`).
fn road_rules_key(instance: u32) -> PersistResourceKey {
    PersistResourceKey { type_id: 0x0a5b_cf4b, group_id: 0xaa5b_cf57, instance_id: instance }
}

#[test]
fn tokenizer_reads_the_road_rules_through_the_record_file() {
    let Some((_rm, _fw)) = install_sp_rm() else {
        eprintln!("SimCity_1.dat missing: skipped");
        return;
    };
    // Reading lines through the record's file interface (position, length, seek, relative seek, read) gives the same lines as reading the whole bytes.
    let file = av_lib::utility::get_resource_file(&road_rules_key(8), false).expect("cIGZFile");
    let src = framework::ini::FileIniSource(file);
    use framework::ini::IniFileSource;
    let bytes = src.contents();
    assert_ne!(bytes, [] as [u8; 0]);
    let mut tok = FileTokenizer::default();
    assert!(tok.init(&road_rules_key(8)));
    let file = tok.file.clone().expect("Init: the tokenizer holds the record's cIGZFile");
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let want: Vec<&str> = text.split(['\r', '\n']).filter(|l| !l.is_empty()).take(20).collect();
    let mut got = Vec::new();
    while got.len() < want.len() {
        let mut line = framework::EngineString::from_str("");
        assert!(read_line(&*file, &mut line), "ReadLine ended early");
        if !line.as_str().is_empty() {
            got.push(line.as_str().to_string());
        }
    }
    assert_eq!(got, want);

    // AddRulesFromResource: the file starts with a `#` header, so 1 and rules.
    for instance in [8, 7] {
        let mut ev = TileEvaluator::new();
        assert_eq!(ev.add_rules_from_resource(&road_rules_key(instance), false), 1, "instance {instance}");
        let n: usize = ev.rules.values().map(Vec::len).sum();
        assert!(n > 0, "instance {instance}: no rules");
    }
    ctx().set_rm(None);
}
