//! The update and registry addresses a release build is made with: `https://` only, never a placeholder host.
//! `build.rs` refuses a release build that would ship one (this file is also compiled into it).

/// The build-time variables that name where a release fetches its updates and its mods.
pub const RELEASE_URL_VARS: [&str; 3] =
    ["AVENUE_LAUNCHER_UPDATE_URL", "AVENUE_ENGINE_MANIFEST_URL", "AVENUE_REGISTRY_URL"];

/// Why `url`, the value of the build variable `var`, cannot ship in a release build; `None` when it can.
pub fn release_url_problem(var: &str, url: &str) -> Option<String> {
    let url = url.trim();
    let rest = match url.get(..8) {
        Some(scheme) if scheme.eq_ignore_ascii_case("https://") => &url[8..],
        _ => return Some(format!("{var} must be an https:// address in a release build, not {url:?}")),
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    let host = host.split(':').next().unwrap_or_default().trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return Some(format!("{var} has no host: {url:?}"));
    }
    if host == "invalid" || host.ends_with(".invalid") {
        return Some(format!("{var} names the placeholder host {host:?}, which never resolves: {url:?}"));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Behaviour: a release build refuses an update or registry address that is plain `http://`, has no host, or
    /// names a reserved `.invalid` placeholder host; `https://` addresses (with the updater's `{{target}}` fields)
    /// pass. Why: a release made with such an address never reaches its updates, and plain HTTP lets anyone on the
    /// network answer in their place.
    #[test]
    fn a_release_refuses_plain_http_and_placeholder_hosts() {
        for ok in [
            "https://avenue4.dev/engine/manifest.json",
            "https://updates.avenue4.dev/launcher/{{target}}/{{arch}}/{{current_version}}",
            "HTTPS://Avenue4.dev/m.json",
            "https://127.0.0.1:8443/m.json",
        ] {
            assert_eq!(release_url_problem("AVENUE_ENGINE_MANIFEST_URL", ok), None, "{ok}");
        }
        for bad in [
            "http://avenue4.dev/m.json",
            "ftp://avenue4.dev/m.json",
            "avenue4.dev/m.json",
            "https://updates.avenue.invalid/latest.json",
            "https://INVALID/x",
            "https://user@mods.example.invalid:443/",
            "https://avenue.invalid./x",
            "https://",
            "",
        ] {
            let problem = release_url_problem("AVENUE_LAUNCHER_UPDATE_URL", bad);
            assert!(problem.as_deref().is_some_and(|p| p.contains("AVENUE_LAUNCHER_UPDATE_URL")), "{bad}: {problem:?}");
        }
        assert!(RELEASE_URL_VARS.contains(&"AVENUE_LAUNCHER_UPDATE_URL"));
        assert!(RELEASE_URL_VARS.contains(&"AVENUE_ENGINE_MANIFEST_URL"));
    }
}
