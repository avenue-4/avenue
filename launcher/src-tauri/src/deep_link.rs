//! `avenue://install/<slug>[/<version>]` links: the website's "Install with launcher" button.
//!
//! The operating system hands the links to the launcher: the macOS bundle declares the scheme (`Info.plist`, merged
//! into the app's) and passes links to the running app (`RunEvent::Opened`); on Windows the installer registers it
//! (`windows/installer-hooks.nsh`) and the launcher registers itself at start ([`register_this_program`], for the MSI
//! and a moved program); Windows and Linux pass the link as an argument ([`from_args`]).
//!
//! A link only names a mod. It is parsed strictly here, and everything that matters (the audited version and its
//! SHA-256) is fetched from the registry by the launcher, never taken from the link; the player always confirms
//! before anything is downloaded (`DiscoverView`).

use serde::Serialize;

/// The scheme the launcher answers to.
pub const SCHEME: &str = "avenue";

/// The longest link read: `avenue://install/`, a 64-character slug and a 100-character version fit with room to
/// spare. Anything longer is refused before it is read.
pub const MAX_LINK_BYTES: usize = 256;

/// The event that tells the window an install link reached the running launcher and waits in
/// `take_pending_install_link`. macOS hands links to the running app; elsewhere a link starts a second launcher,
/// which hands it to the running one (`instance::hand_over`) and exits.
pub const INSTALL_LINK_EVENT: &str = "avenue://install-link";

/// A parsed install link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstallLink {
    pub slug: String,
    /// The version the link names; `None` for the registry's current one.
    pub version: Option<String>,
}

/// A registry slug: lowercase letters, digits, `-`, `_` and `.`, starting with a letter or digit.
fn valid_slug(slug: &str) -> bool {
    crate::mods::valid_id(slug)
}

/// Parses `avenue://install/<slug>` and `avenue://install/<slug>/<version>`; anything else (another action, a query,
/// a fragment, extra segments, a bad slug, a version that is not semver or longer than the registry's download path
/// takes, a link over [`MAX_LINK_BYTES`]) is refused.
pub fn parse_install_link(url: &str) -> Result<InstallLink, String> {
    if url.len() > MAX_LINK_BYTES {
        return Err(format!("the link is longer than {MAX_LINK_BYTES} bytes"));
    }
    let url = url.trim();
    let rest = url
        .strip_prefix(SCHEME)
        .and_then(|r| r.strip_prefix("://"))
        .ok_or_else(|| format!("not an {SCHEME}:// link"))?;
    if rest.contains(['?', '#', '\\', '%']) || rest.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("the link has characters an install link never has".into());
    }
    let mut parts = rest.trim_end_matches('/').split('/');
    if parts.next() != Some("install") {
        return Err("only install links are supported".into());
    }
    let (Some(slug), version, None) = (parts.next(), parts.next(), parts.next()) else {
        return Err("expected avenue://install/<slug>/<version>".into());
    };
    if !valid_slug(slug) {
        return Err(format!("invalid mod name {slug:?}"));
    }
    if let Some(version) = version {
        if version.len() > crate::registry::MAX_SEGMENT_LEN {
            return Err(format!("the version is longer than {} characters", crate::registry::MAX_SEGMENT_LEN));
        }
        semver::Version::parse(version).map_err(|e| format!("invalid version {version:?}: {e}"))?;
    }
    Ok(InstallLink { slug: slug.to_owned(), version: version.map(str::to_owned) })
}

/// The first install link among the process arguments (Windows and Linux hand the URL to the program).
pub fn from_args(args: impl IntoIterator<Item = String>) -> Option<Result<InstallLink, String>> {
    from_urls(args.into_iter().skip(1))
}

/// The first `avenue://` link among `urls` (the ones macOS hands to the running app), parsed.
pub fn from_urls(urls: impl IntoIterator<Item = String>) -> Option<Result<InstallLink, String>> {
    urls.into_iter().find(|a| a.starts_with(&format!("{SCHEME}://"))).map(|a| parse_install_link(&a))
}

/// The `reg` commands that register the scheme for the program at `exe` under the user's classes: the same keys the
/// Windows installer writes, with the link as the program's one argument.
pub fn registration_commands(exe: &std::path::Path) -> Vec<Vec<String>> {
    let key = format!(r"HKCU\Software\Classes\{SCHEME}");
    let exe = exe.display();
    let set = |key: String, name: Option<&str>, data: String| {
        let mut c = vec!["add".to_owned(), key];
        match name {
            Some(n) => c.extend(["/v".to_owned(), n.to_owned()]),
            None => c.push("/ve".to_owned()),
        }
        c.extend(["/d".to_owned(), data, "/f".to_owned()]);
        c
    };
    vec![
        set(key.clone(), None, "URL:Avenue".to_owned()),
        set(key.clone(), Some("URL Protocol"), String::new()),
        set(format!(r"{key}\DefaultIcon"), None, format!("\"{exe}\",0")),
        set(format!(r"{key}\shell\open\command"), None, format!("\"{exe}\" \"%1\"")),
    ]
}

/// Registers the scheme for the launcher that runs (Windows): links then open this program, wherever it was
/// installed or moved. Failures are ignored; the installer's registration stays.
#[cfg(windows)]
pub fn register_this_program() {
    use std::os::windows::process::CommandExt;
    /// `CREATE_NO_WINDOW`.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let Ok(exe) = std::env::current_exe() else { return };
    for args in registration_commands(&exe) {
        let _ = std::process::Command::new("reg")
            .args(&args)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_well_formed_link_is_parsed() {
        let l = parse_install_link("avenue://install/visual_clarity/1.2.3").unwrap();
        assert_eq!((l.slug.as_str(), l.version.as_deref()), ("visual_clarity", Some("1.2.3")));
        assert!(
            parse_install_link("avenue://install/a/1.0.0-beta.1/").is_ok(),
            "a trailing slash and a pre-release are fine"
        );
    }

    #[test]
    fn anything_else_is_refused() {
        for bad in [
            "https://install/a/1.0.0",
            "avenue://run/a/1.0.0",
            "avenue://install",
            "avenue://install/",
            "avenue://install/a/1.0.0/extra",
            "avenue://install/../1.0.0",
            "avenue://install/A_B/1.0.0",
            "avenue://install/a/1.0.0?sha256=00",
            "avenue://install/a/1.0.0#x",
            "avenue://install/a%2Fb/1.0.0",
            "avenue://install/a/one",
            "avenue://install//1.0.0",
            "avenue://install/a b/1.0.0",
            "",
        ] {
            assert!(parse_install_link(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_link_is_found_among_the_arguments() {
        let args = ["avenue-launcher".to_owned(), "avenue://install/a/1.0.0".to_owned()];
        assert_eq!(from_args(args).unwrap().unwrap().slug, "a");
        assert!(from_args(["avenue-launcher".to_owned()]).is_none());
    }

    /// Behaviour: the program's own path (the first argument) is never taken for a link, even when it looks like
    /// one; a link that climbs out of `install/` is an error, not a mod; `AVENUE://` and other spellings in
    /// capitals are not launcher links and are left alone; the first link wins and nothing after it is read.
    /// Why: the link is the one input a web page controls. Browsers and the operating system hand the scheme over in
    /// lowercase (URL parsing lowercases it), so another spelling never comes from a real click.
    #[test]
    fn hostile_arguments_are_refused_or_left_alone() {
        let exe = || r"C:\Program Files\Avenue 4 Launcher\Avenue 4 Launcher.exe".to_owned();
        assert_eq!(from_args(["avenue://install/a/1.0.0".to_owned()]), None, "argv[0] is the program");
        assert_eq!(from_args(["avenue://install/a/1.0.0".to_owned(), "--minimized".to_owned()]), None);
        assert_eq!(
            from_args([exe(), "avenue://install/../../etc/1.0.0".to_owned()]),
            Some(Err("expected avenue://install/<slug>/<version>".into()))
        );
        assert_eq!(parse_install_link("avenue://install/../1.0.0"), Err(r#"invalid mod name "..""#.into()));
        for upper in ["AVENUE://install/a/1.0.0", "Avenue://install/a/1.0.0"] {
            assert_eq!(parse_install_link(upper), Err("not an avenue:// link".into()), "{upper}");
            assert_eq!(from_args([exe(), upper.to_owned()]), None, "{upper}");
        }
        let args = [exe(), "--minimized".into(), "avenue://install/b/2.0.0".into(), "avenue://install/../x".into()];
        assert_eq!(from_args(args), Some(Ok(InstallLink { slug: "b".into(), version: Some("2.0.0".into()) })));
    }

    /// Behaviour: a version of up to 100 characters (the registry's download path limit) is read; a longer one is
    /// refused, and so is any link longer than [`MAX_LINK_BYTES`], with a message that does not repeat the link.
    /// Why: the link is the one input a web page controls. A 101-character pre-release passed the link check and
    /// then went to the registry as a lookup the launcher's own download refuses, and a megabyte-long link was
    /// copied whole into the error the window shows.
    #[test]
    fn an_oversized_link_or_version_is_refused_without_echoing_it() {
        let at_limit = format!("1.0.0-{}", "a".repeat(94));
        assert_eq!(at_limit.len(), 100);
        let l = parse_install_link(&format!("avenue://install/{}/{at_limit}", "s".repeat(64))).unwrap();
        assert_eq!(l.version.as_deref(), Some(at_limit.as_str()), "the longest slug and version still read");
        let over = format!("{at_limit}a");
        assert!(semver::Version::parse(&over).is_ok(), "semver alone accepts it");
        assert_eq!(
            parse_install_link(&format!("avenue://install/a/{over}")),
            Err("the version is longer than 100 characters".into())
        );
        for huge in [
            format!("avenue://install/{}", "A".repeat(1 << 20)),
            format!("avenue://install/a/1.0.0-{}", "b".repeat(1 << 20)),
            format!("avenue://install/a/1.0.0{}", "/".repeat(1 << 20)),
        ] {
            let err = parse_install_link(&huge).unwrap_err();
            assert_eq!(err, format!("the link is longer than {MAX_LINK_BYTES} bytes"));
        }
    }

    /// Behaviour: `avenue://install/<slug>` (no version) names the mod alone; the launcher then offers the
    /// registry's current audited version, like the versioned link does.
    /// Why: a "latest" button on the website must not go stale the day a new version is published.
    #[test]
    fn a_link_without_a_version_names_the_mod_alone() {
        let l = parse_install_link("avenue://install/visual_clarity").unwrap();
        assert_eq!((l.slug.as_str(), l.version), ("visual_clarity", None));
        assert!(parse_install_link("avenue://install/nam/").is_ok(), "a trailing slash (Windows adds one)");
        let args = ["avenue-launcher".to_owned(), "avenue://install/nam".to_owned()];
        assert_eq!(from_args(args).unwrap().unwrap().slug, "nam");
    }

    /// Behaviour: on Windows the launcher registers `avenue://` for itself under the user's classes at start (the keys
    /// the installer writes), pointing at the program that runs, with the link as its one argument.
    /// Why: the MSI and a launcher moved by hand have no installer hook; the registration follows the program.
    #[test]
    fn windows_registers_the_scheme_for_the_running_launcher() {
        let exe = std::path::Path::new(r"C:\Program Files\Avenue 4 Launcher\Avenue 4 Launcher.exe");
        let cmds = registration_commands(exe);
        let key = r"HKCU\Software\Classes\avenue";
        let args = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert!(cmds.contains(&args(&["add", key, "/ve", "/d", "URL:Avenue", "/f"])), "{cmds:?}");
        assert!(cmds.contains(&args(&["add", key, "/v", "URL Protocol", "/d", "", "/f"])), "{cmds:?}");
        let open = cmds.iter().find(|c| c[1] == format!(r"{key}\shell\open\command")).expect("the open command");
        assert_eq!(open[open.len() - 2], r#""C:\Program Files\Avenue 4 Launcher\Avenue 4 Launcher.exe" "%1""#);
    }

    /// Behaviour: the operating system hands `avenue://` links to the launcher: the macOS bundle declares the scheme
    /// (`CFBundleURLTypes` in the Info.plist merged into the app's), and the Windows installer registers it under
    /// `Software\Classes\avenue` (opening the launcher with the link as its argument) and removes it on uninstall.
    /// Why: without the registration the website's "Install with launcher" button opens nothing.
    #[test]
    fn the_bundles_register_the_avenue_scheme() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let conf: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("tauri.conf.json")).unwrap()).unwrap();
        let plist = conf["bundle"]["macOS"]["infoPlist"].as_str().expect("bundle > macOS > infoPlist");
        let plist = std::fs::read_to_string(dir.join(plist)).unwrap();
        assert!(plist.contains("<key>CFBundleURLTypes</key>") && plist.contains("<key>CFBundleURLSchemes</key>"));
        assert!(plist.contains(&format!("<string>{SCHEME}</string>")), "{plist}");
        let hooks = conf["bundle"]["windows"]["nsis"]["installerHooks"].as_str().expect("NSIS installer hooks");
        let nsh = std::fs::read_to_string(dir.join(hooks)).unwrap();
        let key = format!("Software\\Classes\\{SCHEME}");
        assert!(nsh.contains("!macro NSIS_HOOK_POSTINSTALL") && nsh.contains(&key), "{nsh}");
        assert!(nsh.contains("\"URL Protocol\"") && nsh.contains("$\\\"%1$\\\""), "the link is the argument: {nsh}");
        assert!(
            nsh.contains("!macro NSIS_HOOK_POSTUNINSTALL") && nsh.contains(&format!("DeleteRegKey SHCTX \"{key}\""))
        );
    }

    /// Behaviour: the event that tells the window an install link is waiting is defined once, on every platform,
    /// and is the name the window listens to (`EVENTS.installLink` of `src/api.ts`).
    /// Why: only macOS sends it (links reach the running app there), so a name kept next to that macOS-only code
    /// was dead code in the Windows and Linux builds (a compiler warning on Windows); a name the window does not
    /// listen to would drop every link opened while the launcher runs.
    #[test]
    fn the_install_link_event_is_the_one_the_window_listens_to() {
        let api = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/api.ts"))
            .expect("src/api.ts");
        assert!(api.contains(&format!("installLink: \"{INSTALL_LINK_EVENT}\",")), "src/api.ts EVENTS: {api}");
        assert!(INSTALL_LINK_EVENT.starts_with(&format!("{SCHEME}://")));
    }
}
