//! The process C locale stays "C". The C code linked into the game (Lua number parsing and printing among it)
//! reads and writes decimals with the locale's decimal point, so a user locale with a decimal comma breaks it.

use std::ffi::CStr;
use std::process::Command;

/// Set in the child process that runs the checks.
const CHILD: &str = "AVENUE_LOCALE_INVARIANCE_CHILD";

fn locale_name(category: libc::c_int) -> String {
    // SAFETY: a null locale only queries the current one.
    let name = unsafe { libc::setlocale(category, std::ptr::null()) };
    // SAFETY: setlocale returns a NUL-terminated string for a valid category; it is copied at once.
    unsafe { CStr::from_ptr(name) }.to_string_lossy().into_owned()
}

/// The checks run in a fresh process: the locale is process global and the code page is cached, and the user
/// locale (taken from `LC_ALL` on Unix, from the regional settings on Windows) must have a decimal comma.
#[test]
fn system_code_page_query_keeps_the_c_locale() {
    if std::env::var_os(CHILD).is_none() {
        let test = format!("{}::system_code_page_query_keeps_the_c_locale", module_path!().split_once("::").unwrap().1);
        let out = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &test, "--nocapture"])
            .env(CHILD, "1")
            .env("LC_ALL", "pt_BR.UTF-8")
            .env("LANG", "pt_BR.UTF-8")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && stdout.contains("1 passed"),
            "{stdout}{}",
            String::from_utf8_lossy(&out.stderr)
        );
        return;
    }
    assert_eq!(framework::xglobal::get_current_system_code_page(), 0);
    assert_eq!(locale_name(libc::LC_NUMERIC), "C");
    assert_eq!(locale_name(libc::LC_ALL), "C");
    // SAFETY: a NUL-terminated string and no end pointer.
    let half = unsafe { libc::strtod(c"0.5".as_ptr(), std::ptr::null_mut()) };
    assert_eq!(half.to_bits(), 0.5_f64.to_bits());
}
