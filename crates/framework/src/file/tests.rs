use super::*;
use std::io::SeekFrom;

#[test]
fn test_create_write_read() {
    let test_path = std::env::temp_dir().join("sc4_rust_test_rzfile.bin");
    let test_path = test_path.to_str().unwrap();
    let _ = fs::remove_file(test_path);

    {
        let mut f = DiskFile::with_path(test_path);
        f.open(AccessMode::Write, CreateDisposition::CreateAlways, 0).unwrap();
        assert!(f.is_open());
        let written = f.write(b"Hello SC4").unwrap();
        assert_eq!(written, 9);
        f.close();
    }

    {
        let mut f = DiskFile::with_path(test_path);
        f.open(AccessMode::Read, CreateDisposition::OpenExisting, 0).unwrap();
        let len = f.length().unwrap();
        assert_eq!(len, 9);
        let mut buf = vec![0u8; 9];
        let read = f.read(&mut buf).unwrap();
        assert_eq!(read, 9);
        assert_eq!(&buf, b"Hello SC4");
        f.close();
    }

    fs::remove_file(test_path).unwrap();
}

#[test]
fn test_seek() {
    let test_path = std::env::temp_dir().join("sc4_rust_test_rzfile_seek.bin");
    let test_path = test_path.to_str().unwrap();
    let _ = fs::remove_file(test_path);

    let mut f = DiskFile::with_path(test_path);
    f.open(AccessMode::ReadWrite, CreateDisposition::CreateAlways, 0).unwrap();
    f.write(b"0123456789").unwrap();

    f.seek(SeekFrom::Start(5)).unwrap();
    assert_eq!(f.position(), 5);

    let mut buf = [0u8; 3];
    f.read(&mut buf).unwrap();
    assert_eq!(&buf, b"567");

    f.close();
    fs::remove_file(test_path).unwrap();
}

#[test]
fn test_not_open_error() {
    let mut f = DiskFile::new();
    assert!(!f.is_open());
    assert!(f.read(&mut [0u8; 1]).is_err());
}

/// Behaviour: the path helpers split at '/' everywhere and at '\' on Windows only: the name, the
/// extension and the directory (which keeps the separators it had) of a Windows path.
/// Why: the Windows game's file calls and `_splitpath` take both separators, while on the Mac a
/// '\' is an ordinary byte of a file name.
#[test]
fn path_helpers_split_at_a_backslash_only_on_windows() {
    use crate::string::EngineString;
    let path = EngineString::from_str("C:\\Users\\a\\Temp/dir\\Hello.World.lua");
    let (mut name, mut dir, mut ext) = (EngineString::new(), EngineString::new(), EngineString::new());
    assert!(get_path_name(&path, &mut name, false));
    assert!(get_path_directory(&path, &mut dir));
    assert!(get_path_extension(&path, &mut ext));
    assert_eq!(ext.as_str(), ".lua");
    if cfg!(windows) {
        assert_eq!(name.as_str(), "Hello.World");
        assert_eq!(dir.as_str(), "C:\\Users\\a\\Temp/dir\\");
    } else {
        assert_eq!(name.as_str(), "dir\\Hello.World");
        assert_eq!(dir.as_str(), "C:\\Users\\a\\Temp/");
    }
    assert_eq!(adjust_path_separators_for_platform("a\\b/c"), if cfg!(windows) { "a\\b/c" } else { "a/b/c" });
    assert_eq!(file_name_start(b"a/b\\c"), if cfg!(windows) { 4 } else { 2 });
}

/// Behaviour: on every platform a non-ASCII name passes `MakeFileNameValid` whole: the name goes
/// to the code page the file calls take and back unchanged.
/// Why: on Windows the C runtime's locale names an ANSI code page (1252) the converter has no
/// table for, so the round trip emptied every name with a byte >= 0x80; the port's Windows file
/// calls take UTF-8 names.
#[test]
fn make_file_name_valid_keeps_a_non_ascii_name() {
    use crate::string::EngineString;
    let mut out = EngineString::new();
    assert!(make_file_name_valid(&EngineString::from_str("Región €.sc4"), &mut out, None));
    assert_eq!(out.as_str(), "Región €.sc4");
}

/// Behaviour: with a temporary folder set for the process, `MakeTempPathName` creates its first
/// name ("RZ_", the time, the extension) in that folder even while the system's temporary folder
/// holds the same name; with the folder cleared it uses the system's folder again.
/// Why: `DiskFile::MakeTempPathName` names the file from `time(0)` in `GetTempDirectory` (the
/// system's temporary folder) and tries earlier times while a name is taken. The deterministic
/// mode fixes `time()`, so every deterministic game on the machine tried the same names, and one
/// taken by another game made the game allocate differently while it read a region's thumbnails
/// (B0574). The test kernel gives each game a folder of its own (port-only plumbing).
#[test]
fn a_set_temp_folder_takes_the_games_temp_names() {
    use crate::string::EngineString;
    let now = 1_000_000_000;
    let ext = EngineString::from_str(&format!(".b0574-{}", std::process::id()));
    let system = crate::os::temp_folder();
    // Another game holds the first name in the system's folder.
    let mut held = EngineString::new();
    assert!(make_temp_path_name_at(now, &mut held, Some(&ext)));
    let expected = format!("{}RZ_{now}{}", String::from_utf8_lossy(&system), ext.as_str());
    assert_eq!(held.as_str(), expected, "the system's folder");

    let own = std::env::temp_dir().join(format!("framework-own-temp-{}", std::process::id()));
    fs::create_dir_all(&own).unwrap();
    crate::os::set_temp_folder(Some(own.to_string_lossy().as_bytes()));
    let mut name = EngineString::new();
    let made = make_temp_path_name_at(now, &mut name, Some(&ext));
    crate::os::set_temp_folder(None);
    let back = crate::os::temp_folder();
    let _ = fs::remove_file(held.as_str());
    let _ = fs::remove_dir_all(&own);

    assert!(made);
    assert_eq!(name.as_str(), format!("{}/RZ_{now}{}", own.display(), ext.as_str()));
    assert_eq!(back, system, "None gives the system's folder back");
}

#[test]
fn windows_file_names_lose_ntfs_hazards() {
    assert_eq!(make_file_name_valid_for_windows("Foo: Bar"), "Foo Bar");
    assert_eq!(make_file_name_valid_for_windows("a<b>c\\d"), "abcd");
    assert_eq!(make_file_name_valid_for_windows("a\u{1}b\tc"), "abc");
    assert_eq!(make_file_name_valid_for_windows("city..."), "city");
    assert_eq!(make_file_name_valid_for_windows("city . "), "city");
    assert_eq!(make_file_name_valid_for_windows("Región €.sc4"), "Región €.sc4");
}

#[test]
fn windows_reserved_device_names_are_neutralised() {
    assert_eq!(make_file_name_valid_for_windows("CON"), "_CON");
    assert_eq!(make_file_name_valid_for_windows("nul.sc4"), "_nul.sc4");
    assert_eq!(make_file_name_valid_for_windows("COM1"), "_COM1");
    assert_eq!(make_file_name_valid_for_windows("lpt9.txt"), "_lpt9.txt");
    assert_eq!(make_file_name_valid_for_windows("Aux."), "_Aux");
    assert_eq!(make_file_name_valid_for_windows("COM0"), "COM0");
    assert_eq!(make_file_name_valid_for_windows("CONSOLE"), "CONSOLE");
    assert_eq!(make_file_name_valid_for_windows("COM10"), "COM10");
}
