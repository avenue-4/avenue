//! macOS: what the Mac build calls, unchanged in behaviour. Core Graphics, `IOKit` and
//! Core Foundation through the objc2 crates; sysctl and passwd through libc.

use crate::mac_display::{AcceleratorParent, PciDisplayInfo, RegValue};
use crate::mac_display_modes::CgMode;
use framework::cast::*;
use objc2_core_foundation::{CFData, CFDictionary, CFNumber, CFNumberType, CFRetained, CFString};

/// Enumerates the display modes of the main display via `CGDisplayCopyAllDisplayModes`, recording each mode's width, height, pixel width and pixel height.
/// The depth comes from `CGDisplayModeCopyPixelEncoding`: 32 for `IO32BitDirectPixels`, 16 for `IO16BitDirectPixels`, otherwise 0. The display bounds' size is also read via `CGDisplayBounds`.
#[allow(deprecated)]
pub fn main_display_modes() -> Option<(Vec<CgMode>, (f64, f64))> {
    use objc2_core_graphics::{CGDisplayBounds, CGDisplayCopyAllDisplayModes, CGDisplayMode, CGMainDisplayID};
    /// The two `CFStrings` that the pixel encoding is compared against.
    const IO32: &str = "--------RRRRRRRRGGGGGGGGBBBBBBBB";
    const IO16: &str = "-RRRRRGGGGGBBBBB";
    let id = CGMainDisplayID();
    let b = CGDisplayBounds(id);
    // SAFETY: a null options dictionary is allowed.
    let a = unsafe { CGDisplayCopyAllDisplayModes(id, None) }?;
    let mut out = Vec::new();
    for i in 0..a.count() {
        // SAFETY: i < count, so the index is in range.
        let raw = unsafe { a.value_at_index(i) };
        // SAFETY: the array holds CGDisplayModes, retained by `a`, which outlives `m`.
        let m = unsafe { &*raw.cast::<CGDisplayMode>() };
        let depth = match CGDisplayMode::pixel_encoding(Some(m)).map(|e| e.to_string()) {
            Some(s) if s == IO32 => 32,
            Some(s) if s == IO16 => 16,
            _ => 0,
        };
        out.push(CgMode {
            width: CGDisplayMode::width(Some(m)).trunc::<i32>(),
            height: CGDisplayMode::height(Some(m)).trunc::<i32>(),
            pixel_width: CGDisplayMode::pixel_width(Some(m)).trunc::<i32>(),
            pixel_height: CGDisplayMode::pixel_height(Some(m)).trunc::<i32>(),
            depth,
        });
    }
    Some((out, (b.size.width, b.size.height)))
}

/// One `IOAccelerator`'s `IOService` parent (an `io_registry_entry_t`, released on drop).
struct Parent(u32);

impl Drop for Parent {
    fn drop(&mut self) {
        objc2_io_kit::IOObjectRelease(self.0);
    }
}

impl AcceleratorParent for Parent {
    /// IORegistryEntryCreateCFProperty(entry, key, NULL, 0): a `CFData`'s bytes, a `CFNumber`'s
    /// value as kCFNumberIntType (as the original passes it), any other type.
    fn property(&self, key: &str) -> Option<RegValue> {
        let ks = CFString::from_str(key);
        // SAFETY: a registry entry this value owns; a null allocator is the default one.
        let v = unsafe { objc2_io_kit::IORegistryEntryCreateCFProperty(self.0, Some(&ks), None, 0) }?;
        Some(if let Some(d) = v.downcast_ref::<CFData>() {
            let (p, n) = (d.byte_ptr(), d.length().max(0).cast_unsigned());
            // SAFETY: the CFData's bytes, alive while `v` is.
            RegValue::Data(if p.is_null() { Vec::new() } else { unsafe { std::slice::from_raw_parts(p, n) }.to_vec() })
        } else if let Some(num) = v.downcast_ref::<CFNumber>() {
            let mut n: i32 = 0;
            // SAFETY: kCFNumberIntType writes an int.
            unsafe { num.value(CFNumberType::IntType, (&raw mut n).cast()) };
            RegValue::Number(n)
        } else {
            RegValue::Other
        })
    }
}

/// Walks the `IOKit` registry for `IOAccelerator` matches and reads each match's `IOService`
/// parent (`IORegistryEntryGetParentEntry`), then selects among their properties.
/// Unlike the original game, on Apple silicon a process running under Apple's translation layer
/// gets an accelerator parent with vendor 0x1002, device 0x6810 and no "VRAM,totalMB" key
/// ([`crate::mac_display::rosetta_pci_display_info`], from a config log captured on this Mac:
/// videoMemory 512).
/// The native arm64 registry has no vendor-id on that parent (`AGXAccelerator` under "sgx"), so
/// the walk would fail and `GetVideoMemoryInfo` would report 16 MB.
/// The Graphics Rules' "Lotsa vidmem" (`atLeast videoMemory 100`) would then miss, and
/// texBindMaxFree would stay 4 instead of 8.
/// This code returns the translated answer instead, as [`hw_cpu_frequency_max`] does.
pub fn pci_display_info() -> Option<PciDisplayInfo> {
    if cfg!(target_arch = "aarch64") {
        return Some(crate::mac_display::rosetta_pci_display_info());
    }
    // SAFETY: a NUL-terminated class name.
    let matching = unsafe { objc2_io_kit::IOServiceMatching(c"IOAccelerator".as_ptr()) }?;
    let matching: CFRetained<CFDictionary> = CFRetained::from(&*matching);
    let mut parents = Vec::new();
    let mut it: u32 = 0;
    // SAFETY: main port 0 is kIOMainPortDefault; the call consumes the dictionary.
    if unsafe { objc2_io_kit::IOServiceGetMatchingServices(0, Some(matching), &raw mut it) } != 0 {
        return None;
    }
    loop {
        let s = objc2_io_kit::IOIteratorNext(it);
        if s == 0 {
            break;
        }
        let mut p: u32 = 0;
        // SAFETY: a service from the iterator; the plane is a NUL-terminated name.
        if unsafe { objc2_io_kit::IORegistryEntryGetParentEntry(s, c"IOService".as_ptr() as *mut _, &raw mut p) } == 0 {
            parents.push(Parent(p));
        }
        objc2_io_kit::IOObjectRelease(s);
    }
    objc2_io_kit::IOObjectRelease(it);
    let refs: Vec<&dyn AcceleratorParent> = parents.iter().map(|p| p as &dyn AcceleratorParent).collect();
    crate::mac_display::select_pci_display_info(&refs)
}

/// Shows the alert with CoreFoundation's `CFUserNotificationDisplayAlert`: an empty header, the text as the message, the stop level for an error and the note level for information, and no parent window.
/// Text that is not UTF-8 (`CFStringCreateWithBytes` answers NULL) shows an empty message.
pub fn show_alert(text: &[u8], error: bool) {
    use objc2_core_foundation::{
        CFUserNotification, kCFUserNotificationNoteAlertLevel, kCFUserNotificationStopAlertLevel,
    };
    let level = if error { kCFUserNotificationStopAlertLevel } else { kCFUserNotificationNoteAlertLevel };
    let header = CFString::from_str("");
    let msg = std::str::from_utf8(text).ok().map(CFString::from_str);
    let mut response = 0;
    // SAFETY: null URLs and button titles are the defaults; `response` is a valid pointer.
    unsafe {
        CFUserNotification::display_alert(
            0.0,
            level,
            None,
            None,
            None,
            Some(&header),
            msg.as_deref(),
            None,
            None,
            None,
            &raw mut response,
        );
    }
}

/// `hw.cpufrequency_max`, as read under translation.
/// Unlike the original game, on Apple silicon translated processes receive
/// [`crate::platform::ROSETTA_HW_CPUFREQUENCY_MAX`], while the native arm64 kernel has no such key
/// and reports 0. This returns the translated value so the Graphics Rules (cpuSpeed >= 2400:
/// `CityDetail` High) pick the same setting they would under translation.
pub fn hw_cpu_frequency_max() -> u64 {
    if cfg!(target_arch = "aarch64") {
        return crate::platform::ROSETTA_HW_CPUFREQUENCY_MAX;
    }
    let mut v: u64 = 0;
    let mut len: usize = 8;
    // SAFETY: v is 8 bytes and len says so.
    unsafe {
        libc::sysctlbyname(c"hw.cpufrequency_max".as_ptr(), (&raw mut v).cast(), &raw mut len, std::ptr::null_mut(), 0)
    };
    v
}

/// Returns the user's full name from the passwd entry (the GECOS field, up to the first ','), falling back to the login name, as the Graphics Rules' system info reads it.
pub fn config_user_name() -> String {
    // SAFETY: getuid has no preconditions.
    let uid = unsafe { libc::getuid() };
    // SAFETY: getpwuid takes no pointer and returns a static record or null; it is read at once below.
    let pw = unsafe { libc::getpwuid(uid) };
    if pw.is_null() {
        return String::new();
    }
    // SAFETY: `pw` is non-null, so it points at the static passwd record.
    let gecos = unsafe { (*pw).pw_gecos };
    // SAFETY: `gecos` is non-null in the first test, so it is a NUL-terminated C string of the record.
    let gecos_set = !gecos.is_null() && unsafe { *gecos } != 0;
    // SAFETY: `pw` is still the live static record.
    let p = if gecos_set { gecos } else { unsafe { (*pw).pw_name } };
    if p.is_null() {
        return String::new();
    }
    // SAFETY: `p` is a non-null NUL-terminated string of the static record, copied before the next passwd call.
    let s = unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy();
    s.split(',').next().unwrap_or("").to_string()
}

/// The soft open-file limit [`raise_open_file_limit`] asks for: `OPEN_MAX` (10240), the most
/// `setrlimit(RLIMIT_NOFILE)` accepts on macOS whatever the hard limit says.
const OPEN_FILE_LIMIT: libc::rlim_t = 10240;

/// `getrlimit`/`setrlimit(RLIMIT_NOFILE)`: the soft limit up to min(hard, 10240). None when the
/// soft limit is already there or a call fails (the limit stays as it was).
pub fn raise_open_file_limit() -> Option<u64> {
    let mut lim = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: `lim` is a valid rlimit the call fills.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut lim) } != 0 {
        return None;
    }
    let want = lim.rlim_max.min(OPEN_FILE_LIMIT);
    if lim.rlim_cur >= want {
        return None;
    }
    let new = libc::rlimit { rlim_cur: want, rlim_max: lim.rlim_max };
    // SAFETY: `new` is a valid rlimit that only raises the soft limit up to the hard one.
    if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raw const new) } != 0 {
        return None;
    }
    Some(want)
}

/// The size in points of the first screen's visible frame (the main display without the menu bar
/// and the Dock), or None when there is no screen or the frame is empty.
pub fn usable_bounds() -> Option<(i32, i32)> {
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2_foundation::NSRect;
    let class = AnyClass::get(c"NSScreen")?;
    // SAFETY: +[NSScreen screens] returns an NSArray (or nil).
    let screens: Option<Retained<AnyObject>> = unsafe { msg_send![class, screens] };
    let screens = screens?;
    // SAFETY: -[NSArray firstObject] returns an object or nil.
    let main: Option<Retained<AnyObject>> = unsafe { msg_send![&*screens, firstObject] };
    let main = main?;
    // SAFETY: -[NSScreen visibleFrame] returns an NSRect.
    let r: NSRect = unsafe { msg_send![&*main, visibleFrame] };
    (r.size.width > 0.0 && r.size.height > 0.0)
        .then(|| (r.size.width.trunc_sat::<i32>(), r.size.height.trunc_sat::<i32>()))
}

#[cfg(test)]
mod tests {
    /// The soft limit ends at least at min(hard, 10240), above macOS's default 256.
    #[test]
    fn raise_open_file_limit_raises_the_soft_limit() {
        let _ = super::raise_open_file_limit();
        let mut lim = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        // SAFETY: `lim` is a valid rlimit the call fills.
        assert_eq!(unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut lim) }, 0);
        assert!(lim.rlim_cur >= lim.rlim_max.min(super::OPEN_FILE_LIMIT));
        assert!(lim.rlim_cur > 256 || lim.rlim_max <= 256);
        // A second call has nothing left to do.
        assert_eq!(super::raise_open_file_limit(), None);
    }
}
