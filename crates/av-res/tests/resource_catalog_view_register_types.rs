//! Check R2-O2-03: `registerTypesFromIni` is exercised on the same cases as the reference, plus `registerTypes` run against a temporary Ingred.ini.

use std::fmt::Write as _;

use av_res::exemplar_resource_view::ExemplarResourceView;
use av_res::resource_catalog_view::*;

/// The saved view is an `SCExemplarResourceView`: the two fields that the driver prints.
fn view_fields(v: &ExemplarResourceView) -> (u32, u32) {
    (v.resource_type.get(), v.cohort_resource_group.get())
}

fn dump(o: &mut String, view: &ResourceCatalogView) {
    for a in view.types.borrow().iter() {
        let _ = write!(o, "  type={:08x} group={:08x} name=\"{}\"", a.type_id, a.group, a.name);
        match &a.view {
            Some(v) => {
                let (t, g) = view_fields(v);
                let _ = writeln!(o, " view type={t:08x} cohort={g:08x}");
            }
            None => o.push_str(" view=null\n"),
        }
    }
}

/// `registerTypes` reads the `ExemplarCategories` section of the ini and passes each entry to `registerTypesFromIni`. If the section is absent (`SectionExists` returns false), it does nothing.
/// Entries are processed in file order: `EnumEntries` yields them in the order of the lines.
#[test]
fn register_types_reads_section() {
    let dir = std::env::temp_dir().join(format!("sc4res_o2_03_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Ingred.ini");
    std::fs::write(&path, "[Other]\nX=0x9\n[ExemplarCategories]\nProps=0x1234,0x5678\nBuildings=0x1\n").unwrap();
    let view = ResourceCatalogView::new();
    view.register_types_from_path(path.to_str().unwrap());
    let mut o = String::new();
    dump(&mut o, &view);
    assert_eq!(
        o,
        "  type=6534284a group=00001234 name=\"Props\" view type=6534284a cohort=00005678\n\
         \x20 type=05342861 group=00005678 name=\"Props Cohort\" view type=05342861 cohort=00005678\n\
         \x20 type=6534284a group=00000001 name=\"Buildings\" view type=6534284a cohort=00000000\n"
    );
    std::fs::write(&path, "[Other]\nX=0x9\n").unwrap();
    let view = ResourceCatalogView::new();
    view.register_types_from_path(path.to_str().unwrap());
    assert!(view.types.borrow().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}
