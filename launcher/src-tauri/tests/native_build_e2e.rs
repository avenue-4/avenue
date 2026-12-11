//! The native builder end to end, with the real Rust toolchain of this machine: a signed source package is checked,
//! unpacked, checked against the policy, built offline, cached and indexed; a broken one fails cleanly; a slow one is
//! cancelled with every process it started.
//!
//! Run with `--test-threads=1`: the cancel test looks for its build script's child in the process list.

#[path = "support/pack.rs"]
mod pack;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use avenue_launcher_lib::native_build::index::{read_index, write_index_for};
use avenue_launcher_lib::native_build::toolchain::{SystemProbe, Toolchain, detect};
use avenue_launcher_lib::native_build::verify::KeyRing;
use avenue_launcher_lib::native_build::{BuildEvent, BuildRequest, FailReason, NativeBuilds, Progress};

/// The longest a fixture build may take on a slow machine.
const BUILD_WAIT: Duration = Duration::from_secs(600);

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("avenue-nb-e2e-{name}-{}", uuid::Uuid::new_v4().simple()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn toolchain() -> Toolchain {
    let tc = detect(&scratch("data"), &SystemProbe::default()).expect("a Rust toolchain is needed for this test");
    assert!(tc.ready(), "the system linker is missing: {:?}", tc.linker);
    tc
}

/// Every event, in order.
#[derive(Clone, Default)]
struct Events(Arc<Mutex<Vec<BuildEvent>>>);

impl Events {
    fn sink(&self) -> Arc<dyn Fn(BuildEvent) + Send + Sync> {
        let events = self.0.clone();
        Arc::new(move |e| events.lock().unwrap().push(e))
    }

    fn of(&self, build_id: u64) -> Vec<Progress> {
        self.0.lock().unwrap().iter().filter(|e| e.build_id == build_id).map(|e| e.progress.clone()).collect()
    }
}

fn request(packed: &pack::Packed, target: &str) -> BuildRequest {
    BuildRequest {
        package: packed.package.clone(),
        listing: packed.listing.clone(),
        api_line: "1.0".into(),
        native_abi: 1,
        target: target.into(),
    }
}

/// Every file under `dir`.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    walkdir::WalkDir::new(dir)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| !e.file_type().is_dir())
        .map(|e| e.into_path())
        .collect()
}

fn is_empty_dir(dir: &Path) -> bool {
    fs::read_dir(dir).unwrap().next().is_none()
}

/// Calls the library's `avenue_native_abi` export.
#[cfg(unix)]
fn native_abi_of(library: &Path) -> u32 {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let path = CString::new(library.as_os_str().as_bytes()).unwrap();
    // SAFETY: the library is the fixture built by this test; its export takes nothing and returns a u32.
    unsafe {
        let handle = libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        assert!(!handle.is_null(), "dlopen failed");
        let symbol = libc::dlsym(handle, c"avenue_native_abi".as_ptr());
        assert!(!symbol.is_null(), "avenue_native_abi is not exported");
        let f: extern "C" fn() -> u32 = std::mem::transmute(symbol);
        f()
    }
}

#[cfg(windows)]
fn native_abi_of(library: &Path) -> u32 {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    let wide: Vec<u16> = library.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: the library is the fixture built by this test; its export takes nothing and returns a u32.
    unsafe {
        let module = LoadLibraryW(wide.as_ptr());
        assert!(!module.is_null(), "LoadLibraryW failed");
        let symbol = GetProcAddress(module, c"avenue_native_abi".as_ptr().cast()).expect("not exported");
        let f: extern "C" fn() -> u32 = std::mem::transmute(symbol);
        f()
    }
}

#[test]
fn builds_the_example_native_mod_from_scratch_then_hits_the_cache() {
    assert!(!KeyRing::baked().is_empty(), "the test signing key is compiled in");
    let tc = toolchain();
    let root = scratch("hello");
    let packed = pack::pack_source(&pack::fixture("native_hello"), &root.join("downloads"));
    let builds = Arc::new(NativeBuilds::new(&root.join("NativeBuilds"), KeyRing::baked()).unwrap());
    let events = Events::default();

    let ticket = builds.start_build(request(&packed, &tc.host), Some(tc.clone()), events.sink()).unwrap();
    assert!(!ticket.cached);
    let end = builds.wait(ticket.build_id, BUILD_WAIT).expect("the build ended");
    let Progress::Done { library, cached: false } = end.clone() else {
        panic!("{end:?}\n{}", builds.read_log(ticket.build_id).unwrap_or_default())
    };
    let phases: Vec<&str> = events
        .of(ticket.build_id)
        .iter()
        .map(|p| match p {
            Progress::Verifying => "verifying",
            Progress::Extracting => "extracting",
            Progress::Resolving => "resolving",
            Progress::Compiling { .. } => "compiling",
            Progress::Linking => "linking",
            Progress::Promoting => "promoting",
            Progress::Done { .. } => "done",
            Progress::Failed { .. } => "failed",
            Progress::Cancelled => "cancelled",
        })
        .collect();
    let mut deduped = phases.clone();
    deduped.dedup();
    assert_eq!(deduped, ["verifying", "extracting", "resolving", "compiling", "linking", "promoting", "done"]);
    assert!(
        events
            .of(ticket.build_id)
            .iter()
            .any(|p| matches!(p, Progress::Compiling { done, total, unit } if done == total && unit == "hello_native"))
    );

    // The library is in the cache, recorded with its hash, and it is a real library exporting the native ABI.
    let library = PathBuf::from(library);
    assert!(library.starts_with(builds.cache().cache_dir()), "{}", library.display());
    let entries = builds.cache().entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].library, library);
    assert_eq!(entries[0].record.mod_id, "hello_native");
    assert_eq!(entries[0].record.key.source_sha256, packed.listing.sha256);
    assert_eq!(entries[0].record.toolchain, tc.version_line);
    assert_eq!(native_abi_of(&library), 1);
    assert!(is_empty_dir(&builds.cache().staging_dir()), "staging is cleaned up");
    assert!(builds.read_log(ticket.build_id).unwrap().contains("saved"));

    // Second run: the cache answers, cargo does not run again.
    assert_eq!(builds.spawn_count(), 1);
    let again = builds.start_build(request(&packed, &tc.host), Some(tc.clone()), events.sink()).unwrap();
    assert!(again.cached);
    assert_eq!(
        builds.wait(again.build_id, Duration::from_secs(1)),
        Some(Progress::Done { library: library.to_string_lossy().into_owned(), cached: true })
    );
    assert_eq!(
        events.of(again.build_id),
        [Progress::Verifying, Progress::Done { library: library.to_string_lossy().into_owned(), cached: true }]
    );
    assert_eq!(builds.spawn_count(), 1);
    // Also from a fresh launcher, and without any toolchain.
    let fresh = Arc::new(NativeBuilds::new(&root.join("NativeBuilds"), KeyRing::baked()).unwrap());
    assert!(fresh.start_build(request(&packed, &tc.host), None, events.sink()).unwrap().cached);
    assert_eq!(fresh.spawn_count(), 0);

    // The game's index lists the library.
    let mods = root.join("Mods");
    let enabled = [("hello_native".to_owned(), "0.1.0".to_owned())];
    let index_path = write_index_for(&mods, &builds.cache().entries(), &enabled).unwrap();
    assert_eq!(index_path, mods.join("native_index_v1.toml"));
    let (index, dropped) = read_index(&mods).unwrap();
    assert!(dropped.is_empty(), "{dropped:?}");
    assert_eq!(index.builds.len(), 1);
    let entry = &index.builds[0];
    assert_eq!((entry.id.as_str(), entry.version.as_str()), ("hello_native", "0.1.0"));
    assert_eq!(Path::new(&entry.dylib_path), library);
    assert_eq!(entry.dylib_sha256, entries[0].record.library_sha256);
    assert_eq!(entry.source_sha256, packed.listing.sha256);
    assert_eq!((entry.native_abi, entry.api_line.as_str(), entry.target_triple.as_str()), (1, "1.0", tc.host.as_str()));
}

#[test]
fn a_tampered_package_is_refused_before_building() {
    let tc = toolchain();
    let root = scratch("tampered");
    let packed = pack::pack_source(&pack::fixture("native_hello"), &root.join("downloads"));
    let mut bytes = fs::read(&packed.package).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    fs::write(&packed.package, bytes).unwrap();
    let builds = Arc::new(NativeBuilds::new(&root.join("NativeBuilds"), KeyRing::baked()).unwrap());
    let err = builds.start_build(request(&packed, &tc.host), Some(tc), Events::default().sink()).unwrap_err();
    assert_eq!(err.reason, FailReason::Signature);
    assert_eq!(builds.spawn_count(), 0);
}

#[test]
fn a_compile_error_reports_cleanly_and_leaves_the_cache_clean() {
    let tc = toolchain();
    let root = scratch("broken");
    let packed = pack::pack_source(&pack::fixture("native_broken"), &root.join("downloads"));
    let builds = Arc::new(NativeBuilds::new(&root.join("NativeBuilds"), KeyRing::baked()).unwrap());
    let events = Events::default();

    let ticket = builds.start_build(request(&packed, &tc.host), Some(tc), events.sink()).unwrap();
    let end = builds.wait(ticket.build_id, BUILD_WAIT).expect("the build ended");
    let Progress::Failed { reason: FailReason::Compile, log_tail } = &end else {
        panic!("{end:?}\n{}", builds.read_log(ticket.build_id).unwrap_or_default())
    };
    assert!(log_tail.contains("error[E0308]"), "{log_tail}");
    assert_eq!(events.of(ticket.build_id).last(), Some(&end));
    let log = builds.read_log(ticket.build_id).unwrap();
    assert!(log.contains("error[E0308]: mismatched types"), "{log}");
    assert!(log.contains("cargo exited with"), "{log}");

    assert!(files_under(&builds.cache().cache_dir()).is_empty(), "the cache is untouched");
    assert!(is_empty_dir(&builds.cache().staging_dir()), "staging is cleaned up");
    assert!(builds.cache().entries().is_empty());
}

/// The pids of processes whose command line is exactly `sleep 7391`, the slow fixture's build script child.
#[cfg(unix)]
fn marker_processes() -> Vec<String> {
    let out = std::process::Command::new("ps").args(["-axo", "pid=,command="]).output().unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let (pid, command) = l.trim().split_once(' ')?;
            (command.trim() == "sleep 7391").then(|| pid.to_owned())
        })
        .collect()
}

#[test]
fn cancelling_a_build_leaves_no_staging_and_no_process() {
    let tc = toolchain();
    let root = scratch("slow");
    let packed = pack::pack_source(&pack::fixture("native_slow"), &root.join("downloads"));
    let builds = Arc::new(NativeBuilds::new(&root.join("NativeBuilds"), KeyRing::baked()).unwrap());
    let events = Events::default();
    #[cfg(unix)]
    assert!(marker_processes().is_empty(), "a marker process is left from an earlier run");

    let ticket = builds.start_build(request(&packed, &tc.host), Some(tc), events.sink()).unwrap();
    // Wait until the build script is running (on Unix: until its child is).
    let deadline = Instant::now() + BUILD_WAIT;
    loop {
        assert_eq!(builds.wait(ticket.build_id, Duration::from_millis(100)), None, "the build ended by itself");
        #[cfg(unix)]
        let running = !marker_processes().is_empty();
        #[cfg(not(unix))]
        let running = events.of(ticket.build_id).iter().any(|p| matches!(p, Progress::Compiling { .. })) && {
            std::thread::sleep(Duration::from_secs(3));
            true
        };
        if running {
            break;
        }
        assert!(Instant::now() < deadline, "the build script never started");
    }

    let asked = Instant::now();
    assert!(builds.cancel_build(ticket.build_id));
    let end = builds.wait(ticket.build_id, Duration::from_secs(10));
    assert_eq!(end, Some(Progress::Cancelled), "{}", builds.read_log(ticket.build_id).unwrap_or_default());
    assert!(asked.elapsed() < Duration::from_secs(10), "{:?}", asked.elapsed());
    assert_eq!(events.of(ticket.build_id).last(), Some(&Progress::Cancelled));
    assert!(!builds.cancel_build(ticket.build_id), "a finished build cannot be cancelled again");

    #[cfg(unix)]
    {
        let gone = Instant::now() + Duration::from_secs(5);
        while !marker_processes().is_empty() && Instant::now() < gone {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(marker_processes(), Vec::<String>::new(), "the build script's child outlived the build");
    }
    assert!(is_empty_dir(&builds.cache().staging_dir()), "staging is cleaned up");
    assert!(files_under(&builds.cache().cache_dir()).is_empty(), "the cache is untouched");
}

#[test]
fn a_build_over_its_time_limit_fails_with_timeout() {
    let tc = toolchain();
    let root = scratch("timeout");
    let packed = pack::pack_source(&pack::fixture("native_slow"), &root.join("downloads"));
    let builds = Arc::new(
        NativeBuilds::new(&root.join("NativeBuilds"), KeyRing::baked()).unwrap().with_timeout(Duration::from_secs(5)),
    );
    #[cfg(unix)]
    assert!(marker_processes().is_empty(), "a marker process is left from an earlier run");
    let ticket = builds.start_build(request(&packed, &tc.host), Some(tc), Events::default().sink()).unwrap();
    let end = builds.wait(ticket.build_id, Duration::from_secs(60)).expect("the build ended");
    assert!(matches!(end, Progress::Failed { reason: FailReason::Timeout, .. }), "{end:?}");
    #[cfg(unix)]
    {
        let gone = Instant::now() + Duration::from_secs(5);
        while !marker_processes().is_empty() && Instant::now() < gone {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(marker_processes().is_empty(), "the build script's child outlived the build");
    }
    assert!(is_empty_dir(&builds.cache().staging_dir()));
    assert!(files_under(&builds.cache().cache_dir()).is_empty());
}
