use super::*;

fn tmp(name: &str) -> String {
    let d = std::env::temp_dir().join(format!("sc4www_{}_{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    format!("{}/", d.display())
}

#[test]
fn constructor_defaults_and_refcount() {
    let c = NetworkFileCache::new();
    assert!(!c.is_initialized());
    assert_eq!(c.get_cache_ini_file_name(), "FileCache.ini");
    assert_eq!(
        (c.ram_cache_size.get(), c.file_cache_size.get(), c.default_expiration_time.get()),
        (3_000_000, 500_000, 432_000)
    );
    assert_eq!(c.add_ref(), 1);
    assert_eq!(c.add_ref(), 2);
    assert_eq!(c.release(), 1);
    // from 1 the object would be deleted: 0 comes back
    assert_eq!(c.release(), 0);
    c.set_ram_cache_size(1);
    c.set_file_cache_size(2);
    c.set_default_expiration_time(3);
    assert_eq!((c.ram_cache_size.get(), c.file_cache_size.get(), c.default_expiration_time.get()), (1, 2, 3));
}

#[test]
fn set_cache_directory_appends_slash_creates_and_rejects_empty() {
    let base = tmp("setdir");
    let c = NetworkFileCache::new();
    assert!(!c.set_cache_directory(""));
    assert_eq!(c.get_cache_directory(), "");
    let no_slash = base.trim_end_matches('/').to_string();
    assert!(c.set_cache_directory(&no_slash));
    assert_eq!(c.get_cache_directory(), base);
    assert!(Path::new(&base).is_dir());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn ini_round_trip_and_unused_file_removal() {
    let dir = tmp("ini");
    let c = NetworkFileCache::new();
    c.set_time_for_test(Some(1000));
    assert!(c.set_cache_directory(&dir));
    std::fs::write(format!("{dir}a.cache"), b"A").unwrap();
    std::fs::write(format!("{dir}stale.cache"), b"S").unwrap();
    std::fs::write(format!("{dir}keep.txt"), b"K").unwrap();
    c.insert_entry(
        "http://h/x,y.htm",
        NetworkFileCacheInfo {
            file_name: "a.cache".into(),
            size: 1,
            ini_value_6c: 2,
            ini_value_70: 3,
            time_created: 10,
            time_accessed: 20,
            expires: 5000,
            ..Default::default()
        },
    );
    c.insert_entry("http://h/nofile", NetworkFileCacheInfo { expires: 9, ..Default::default() });
    assert!(c.update_cache_ini_file());
    let text = std::fs::read_to_string(format!("{dir}FileCache.ini")).unwrap();
    assert!(text.contains("CacheEntry00000 = http://h/x,y.htm,a.cache,1,2,3,10,20,5000"), "{text}");
    assert!(!text.contains("CacheEntry00001"));
    // a second cache reads it back (the URL has a comma) and drops the unreferenced file
    let d = NetworkFileCache::new();
    d.set_time_for_test(Some(1000));
    d.set_cache_directory(&dir);
    assert!(d.read_cache_ini_file());
    let e = d.entries();
    assert_eq!(e.len(), 1);
    assert_eq!(e[0].0, "http://h/x,y.htm");
    assert_eq!(e[0].1.file_name, "a.cache");
    assert_eq!((e[0].1.size, e[0].1.ini_value_6c, e[0].1.ini_value_70, e[0].1.expires), (1, 2, 3, 5000));
    assert!(d.remove_unused_cached_files());
    assert!(Path::new(&format!("{dir}a.cache")).exists());
    assert!(!Path::new(&format!("{dir}stale.cache")).exists());
    assert!(Path::new(&format!("{dir}keep.txt")).exists());
    d.clear_cache_map();
    assert!(d.entries().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ini_callback_filters() {
    let dir = tmp("cb");
    let c = NetworkFileCache::new();
    c.set_time_for_test(Some(1000));
    c.set_cache_directory(&dir);
    std::fs::write(format!("{dir}f.cache"), b"F").unwrap();
    assert!(!c.ini_file_callback("k", ""));
    // fewer than seven commas: ignored
    assert!(c.ini_file_callback("k", "u,f.cache,1,2,3"));
    // too big
    assert!(c.ini_file_callback("k", "u1,f.cache,4000001,0,0,1,1,5000"));
    // expired
    assert!(c.ini_file_callback("k", "u2,f.cache,1,0,0,1,1,1000"));
    // file missing
    assert!(c.ini_file_callback("k", "u3,nope.cache,1,0,0,1,1,5000"));
    assert!(c.entries().is_empty());
    // good; the times are clamped to now
    assert!(c.ini_file_callback("k", "u4,f.cache,4000000,7,8,2000,3000,5000"));
    let e = c.entries();
    assert_eq!(e.len(), 1);
    assert_eq!((e[0].1.time_created, e[0].1.time_accessed), (1000, 1000));
    assert_eq!(e[0].1.size, 4_000_000);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn is_cached_data_present_expires_and_removes() {
    let dir = tmp("present");
    let c = NetworkFileCache::new();
    c.set_time_for_test(Some(100));
    c.set_cache_directory(&dir);
    std::fs::write(format!("{dir}x.cache"), b"x").unwrap();
    c.insert_entry("fresh", NetworkFileCacheInfo { file_name: "x.cache".into(), expires: 101, ..Default::default() });
    c.insert_entry(
        "old",
        NetworkFileCacheInfo { file_name: "x.cache".into(), expires: 100, data: Some(vec![1]), ..Default::default() },
    );
    assert!(!c.is_cached_data_present("missing"));
    assert!(c.is_cached_data_present("fresh"));
    assert!(Path::new(&format!("{dir}x.cache")).exists());
    assert!(!c.is_cached_data_present("old"));
    assert!(!Path::new(&format!("{dir}x.cache")).exists());
    assert_eq!(c.entries().len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn remove_cached_file_and_ini_rename() {
    let dir = tmp("rm");
    let c = NetworkFileCache::new();
    c.set_cache_directory(&dir);
    assert!(!c.remove_cached_file(""));
    std::fs::write(format!("{dir}g.cache"), b"g").unwrap();
    assert!(c.remove_cached_file("g.cache"));
    assert!(!Path::new(&format!("{dir}g.cache")).exists());
    std::fs::write(format!("{dir}FileCache.ini"), b"[Cache Entries]\n").unwrap();
    assert!(c.set_cache_ini_file_name("Other.ini"));
    assert_eq!(c.get_cache_ini_file_name(), "Other.ini");
    assert!(!Path::new(&format!("{dir}FileCache.ini")).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn new_cache_file_names_are_exclusive_and_keep_a_short_extension() {
    let dir = tmp("name");
    let c = NetworkFileCache::new();
    c.set_time_for_test(Some(5000));
    c.set_cache_directory(&dir);
    let a = c.get_new_cache_file_name("http://h/p/page.htm").unwrap();
    assert_eq!(a, "5000.htm.cache");
    // same second: the time goes down by one
    let b = c.get_new_cache_file_name("http://h/p/page.htm").unwrap();
    assert_eq!(b, "4999.htm.cache");
    // an extension longer than 8 characters (with the dot) is dropped
    let d = c.get_new_cache_file_name("http://h/p/page.verylongext").unwrap();
    assert_eq!(d, "5000.cache");
    assert!(c.write_data_to_file(&a, b"hello"));
    assert_eq!(std::fs::read(format!("{dir}{a}")).unwrap(), b"hello");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn update_writes_files_for_entries_held_only_in_ram() {
    let dir = tmp("ram");
    let c = NetworkFileCache::new();
    c.set_time_for_test(Some(7000));
    c.set_cache_directory(&dir);
    c.insert_entry(
        "http://h/a.html",
        NetworkFileCacheInfo { data: Some(b"<p>".to_vec()), size: 3, expires: 9000, ..Default::default() },
    );
    c.update_cache_ini_file();
    let e = c.entries();
    assert_eq!(e[0].1.file_name, "7000.html.cache");
    assert_eq!(std::fs::read(format!("{dir}7000.html.cache")).unwrap(), b"<p>");
    assert!(Path::new(&format!("{dir}FileCache.ini")).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn init_and_shutdown_cycle() {
    let dir = tmp("init");
    let c = NetworkFileCache::new();
    c.set_time_for_test(Some(1));
    c.set_cache_directory(&dir);
    std::fs::write(format!("{dir}orphan.cache"), b"o").unwrap();
    assert!(c.init());
    assert!(c.is_initialized());
    assert!(!Path::new(&format!("{dir}orphan.cache")).exists());
    assert!(c.init());
    c.insert_entry("u", NetworkFileCacheInfo { file_name: "z.cache".into(), expires: 99, ..Default::default() });
    assert!(c.shutdown());
    assert!(!c.is_initialized());
    assert!(c.entries().is_empty());
    assert!(c.shutdown());
    let text = std::fs::read_to_string(format!("{dir}FileCache.ini")).unwrap();
    assert!(text.contains("CacheEntry00000 = u,z.cache"));
    let _ = std::fs::remove_dir_all(&dir);
}
