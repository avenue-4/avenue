//! HTMLLinkHandler: port of the original game module (sheet R3-O0-07).

use av_iface::prelude::ctx;
use std::ffi::c_void;

use framework::string::EngineString;

/// No data members.
#[derive(Default)]
pub struct HTMLLinkHandler;

/// `std::string::find` as libc++ inlines it (memchr of the first byte, then a 6-byte compare).
fn find(s: &[u8], pat: &[u8]) -> Option<usize> {
    s.windows(pat.len()).position(|w| w == pat)
}

impl HTMLLinkHandler {
    /// Copies the URL into a local string.
    /// An "action" URL whose text at offset 6 is followed by '/' at 12 drops the 13-byte prefix and splits at '?' into a temporary. Both strings are dropped straight away, so this has no effect, and the function returns false.
    /// Any other "action" URL falls through to the "advice" search.
    /// An "advice" URL with '/' at 12 drops the prefix and returns the advisor system's `DoLink`; otherwise it returns false.
    pub fn do_url(&self, url: &EngineString, _a3: *mut c_void) -> bool {
        let mut l88: Vec<u8> = url.as_str().as_bytes().to_vec();
        let url_len = l88.len();
        if url_len < 6 {
            return false;
        }
        // url[12] reads the terminator when the size is 12: never '/'.
        let slash_at_12 = |s: &[u8]| s.len() > 12 && s[12] == b'/';
        if let Some(p) = find(&l88, b"action")
            && p == 6
            && slash_at_12(&l88)
        {
            l88.drain(..13);
            // Splitting at '?' into a temporary has no effect: both strings are dropped unread.
            return false;
        }
        if let Some(p) = find(&l88, b"advice")
            && p == 6
            && slash_at_12(&l88)
        {
            l88.drain(..13);
            let s = EngineString::from_str(&String::from_utf8_lossy(&l88));
            let city = ctx().city();
            let advisor = city.get_advisor_system().expect("cISC4AdvisorSystem");
            return advisor.do_link(&s);
        }
        false
    }
}
