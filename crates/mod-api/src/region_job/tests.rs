use super::*;
use crate::command::{Command, RegionCommand};
use crate::types::JobKind;
use crate::wire::{from_bytes, to_bytes};

fn input() -> RegionJobInput {
    let cell = RegionNetworkCell { x: 1, z: 2, network: 3, edges: 4 };
    RegionJobInput {
        payload: vec![7],
        snapshot: RegionSnapshot {
            files: vec![RegionFile { path: "a".into(), bytes: vec![1, 2] }],
            cities: vec![CityNetworkCells { file: "c".into(), cells: vec![cell] }],
        },
    }
}

/// Behaviour: the input a host packs for a region job has the layout the contract pins, and reads back the same.
#[test]
fn region_job_input_golden_bytes() {
    #[rustfmt::skip]
    let golden: &[u8] = &[
        1, 0, 0, 0, 7, // payload
        1, 0, 0, 0, 1, 0, 0, 0, b'a', 2, 0, 0, 0, 1, 2, // files
        1, 0, 0, 0, 1, 0, 0, 0, b'c', 1, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 3, 4, // cities
    ];
    assert_eq!(to_bytes(&input()), golden);
    assert_eq!(from_bytes::<RegionJobInput>(golden), Ok(input()));
}

/// Behaviour: both outcomes a region job hands back have the pinned layout; an unknown outcome tag does not decode.
#[test]
fn region_job_output_golden_bytes() {
    let published = RegionJobOutput::Published {
        report: "ok".into(),
        files: vec![RegionFile { path: "b".into(), bytes: vec![9] }],
    };
    let golden: &[u8] = &[0, 2, 0, 0, 0, b'o', b'k', 1, 0, 0, 0, 1, 0, 0, 0, b'b', 1, 0, 0, 0, 9];
    assert_eq!(to_bytes(&published), golden);
    assert_eq!(from_bytes::<RegionJobOutput>(golden), Ok(published));
    let failed = RegionJobOutput::Failed { message: "no".into() };
    assert_eq!(to_bytes(&failed), [1, 2, 0, 0, 0, b'n', b'o']);
    assert_eq!(from_bytes::<RegionJobOutput>(&[2]), Err(crate::wire::WireError::BadTag(2)));
}

/// Behaviour: the command that starts a region job is variant 2 of the region group, after the existing two, and
/// keeps their tags.
#[test]
fn spawn_region_job_command_golden_bytes() {
    let command = Command::Region(RegionCommand::SpawnRegionJob {
        kind: JobKind(1),
        source: "R".into(),
        out: "S".into(),
        payload: vec![5],
    });
    let golden: &[u8] = &[13, 2, 1, 0, 0, 0, 1, 0, 0, 0, b'R', 1, 0, 0, 0, b'S', 1, 0, 0, 0, 5];
    assert_eq!(to_bytes(&command), golden);
    assert_eq!(from_bytes::<Command>(golden), Ok(command));
    assert_eq!(to_bytes(&Command::Region(RegionCommand::RefreshThumbnail)), [13, 1]);
}

/// Behaviour: a region job names bare folders of the regions folder and carries a bounded payload; anything that
/// could leave the regions folder, an empty target or an oversized payload is refused before the host acts.
#[test]
fn a_spawn_request_names_bare_folders_and_a_bounded_payload() {
    let spawn = |source: &str, out: &str, payload: usize| {
        Command::Region(RegionCommand::SpawnRegionJob {
            kind: JobKind(1),
            source: source.into(),
            out: out.into(),
            payload: vec![0; payload],
        })
        .check()
    };
    assert_eq!(spawn("Timbuktu", "Timbuktu Giant", REGION_JOB_PAYLOAD_BYTES), Ok(()));
    for (source, out) in [
        ("", "x"),
        ("x", ""),
        ("..", "x"),
        ("x", "."),
        ("a/b", "x"),
        ("x", "a\\b"),
        ("x", "C:"),
        ("x", ".hidden"),
        ("x\0", "y"),
    ] {
        assert!(spawn(source, out, 0).is_err(), "{source:?} -> {out:?} must be refused");
    }
    assert!(spawn("x", &"y".repeat(REGION_FOLDER_NAME_BYTES + 1), 0).is_err());
    assert!(spawn("x", "y", REGION_JOB_PAYLOAD_BYTES + 1).is_err());
}

/// Behaviour: the files a job hands back must stay inside the target folder: relative, `/` separated, no `.` or `..`,
/// no duplicate and no file that is also a folder of another; at most `REGION_JOB_FILES` of them.
#[test]
fn handed_back_files_stay_inside_the_target() {
    let files = |paths: &[&str]| -> Vec<RegionFile> {
        paths.iter().map(|p| RegionFile { path: (*p).to_owned(), bytes: vec![] }).collect()
    };
    assert_eq!(check_files(&files(&["region.ini", "City - a.sc4", "sub/b.png"])), Ok(()));
    for bad in [
        &["../evil"][..],
        &["/abs"],
        &["a/../../b"],
        &["a//b"],
        &["./a"],
        &["a\\b"],
        &["C:/x"],
        &[""],
        &["a", "a"],
        &["a", "a/b"],
        &["a", "a b", "a/b"],
    ] {
        assert!(check_files(&files(bad)).is_err(), "{bad:?} must be refused");
    }
    let many: Vec<String> = (0..=REGION_JOB_FILES).map(|n| format!("f{n}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    assert!(check_files(&files(&many)).is_err());
}
