//! Real data: the resource-as-file lookup runs on the persistent resource manager and its record-as-file and segment-packed-file layers, and the network manager's constructor reads the network rules of `SimCity_1.dat` (key 0/0x8a5971c5/0x8a5993b9). Skipped without the game installed.

use av_iface::prelude::ctx;
use std::rc::Rc;

use av_iface::gz::{PersistDBSegment, PersistResourceKey, PersistResourceManagerInterface};

mod common;

fn game_data() -> Option<std::path::PathBuf> {
    common::game_data_dir().map(|d| d.join("SimCity_1.dat"))
}

/// `SL::spRM`: the persist PersistResourceManagerImpl with the `SimCity_1.dat` segment.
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

#[test]
fn resource_as_file_and_network_manager_read_the_rules() {
    let Some((_rm, _fw)) = install_sp_rm() else {
        eprintln!("SimCity_1.dat ausente: pulado");
        return;
    };
    // The key that the network manager's reload requests (`NETWORK_RULES_RES_KEY`).
    let key = PersistResourceKey { type_id: 0, group_id: 0x8a59_71c5, instance_id: 0x8a59_93b9 };
    let file = av_lib::utility::get_resource_file(&key, false).expect("cIGZFile");
    let src = framework::ini::FileIniSource(file);
    use framework::ini::IniFileSource;
    assert!(src.is_open() && src.exists());
    let bytes = src.contents();
    let text = String::from_utf8_lossy(&bytes);
    // The four sections that reload enumerates.
    for s in [
        av_networks::network_manager::SECTION_TEXTURE_REMAPPING,
        av_networks::network_manager::SECTION_SHADOW_REMAPPING,
    ] {
        assert!(text.to_ascii_lowercase().contains(&s.to_ascii_lowercase()), "section {s}");
    }
    assert!(src.close());
    assert!(!src.is_open());

    // A key that does not exist: false and `*out` null.
    let none = PersistResourceKey { type_id: 0, group_id: 0x8a59_71c5, instance_id: 0x0bad_0bad };
    assert!(av_lib::utility::get_resource_file(&none, false).is_none());

    // The director's factory: the constructor reads the remapping tables.
    let m = av_networks::network_manager::NetworkManager::new();
    assert!(!m.texture_remaps.borrow().is_empty(), "TextureRemapping empty");
    ctx().set_rm(None);
}

/// The typed resource-as-file lookup on real data: the network rules ini {0, 0x8a5971c5, 0x8a5993b9} of `SimCity_1.dat` comes out as a `dyn FileInterface`, and the ini reader built from it reads non-empty rules.
#[test]
fn typed_resource_as_file_reads_the_network_rules() {
    let Some((_rm, _fw)) = install_sp_rm() else {
        eprintln!("SimCity_1.dat missing: skipped");
        return;
    };
    let key = PersistResourceKey { type_id: 0, group_id: 0x8a59_71c5, instance_id: 0x8a59_93b9 };
    let file = av_lib::utility::get_resource_file(&key, false).expect("cIGZFile");
    assert!(file.is_open() && file.exists());
    assert!(file.length() > 0);
    let mut first = [0u8; 16];
    assert_eq!(file.seek_to_position(0), 0);
    assert!(file.read(&mut first));
    assert_eq!(file.position(), 16);
    assert_eq!(file.seek_to_relative_position(-6), 10);
    let ini = framework::ini::IniFile::from_gz_file(&file);
    let mut remaps = 0;
    assert!(ini.enum_entries(av_networks::network_manager::SECTION_TEXTURE_REMAPPING, |_, _| remaps += 1));
    assert!(remaps > 0, "Texture remapping is empty");
    assert_ne!(ini.section_names(), [] as [&str; 0]);
    // a key that does not exist: None (`*out` null).
    let none = PersistResourceKey { type_id: 0, group_id: 0x8a59_71c5, instance_id: 0x0bad_0bad };
    assert!(av_lib::utility::get_resource_file(&none, false).is_none());
    // The file tokenizer's init gets the same `FileInterface`: tokens come out (before the typed path, its downcast never matched and every rule file read as empty).
    let mut tok = av_networks::network_rules::FileTokenizer::default();
    assert!(tok.init(&key));
    assert!(tok.file.is_some());
    assert!(tok.get_token().is_some_and(|t| !t.is_empty()));
    ctx().set_rm(None);
}
