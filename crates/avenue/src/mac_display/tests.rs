use super::*;
use std::collections::HashMap;

struct P(HashMap<&'static str, RegValue>);
impl AcceleratorParent for P {
    fn property(&self, key: &str) -> Option<RegValue> {
        self.0.get(key).cloned()
    }
}
fn d(v: u32) -> RegValue {
    RegValue::Data(v.to_le_bytes().to_vec())
}
fn parent(vendor: Option<u32>, vram: Option<RegValue>) -> P {
    let mut m = HashMap::new();
    if let Some(v) = vendor {
        m.insert("vendor-id", d(v));
        m.insert("device-id", d(0x1234));
        m.insert("revision-id", d(2));
        m.insert("subsystem-id", d(7));
        m.insert("model", RegValue::Data(b"GPU\0".to_vec()));
    }
    if let Some(v) = vram {
        m.insert("VRAM,totalMB", v);
    }
    P(m)
}

/// 16 MB when `GetPCIDisplayInfo` fails, otherwise its VRAM for both total and free.
/// 16 is above the Graphics Rules' `atMost videoMemory 15` threshold, so this never recommends the software driver for its own answer.
#[test]
fn video_memory_falls_back_to_16() {
    assert_eq!(video_memory_info_from(None), (16, 16));
    let p = PciDisplayInfo { vram_mb: 2048, ..Default::default() };
    assert_eq!(video_memory_info_from(Some(&p)), (2048, 2048));
}

/// `GetPCIDisplayInfo`: no parent with a vendor-id fails; a non-Intel vendor wins over Intel
/// whatever the order; the last of each kind is kept.
#[test]
fn selection_prefers_the_last_non_intel_vendor() {
    let none = parent(None, None);
    assert_eq!(select_pci_display_info(&[&none]), None);
    let intel = parent(Some(VENDOR_INTEL), Some(d(64)));
    let amd = parent(Some(0x1002), Some(d(1024)));
    let apple = parent(Some(0x106b), None);
    let r = select_pci_display_info(&[&amd, &intel]).unwrap();
    assert_eq!((r.vendor_id, r.vram_mb), (0x1002, 1024));
    let r = select_pci_display_info(&[&intel, &amd, &apple]).unwrap();
    assert_eq!(r.vendor_id, 0x106b);
    let r = select_pci_display_info(&[&none, &intel]).unwrap();
    assert_eq!((r.vendor_id, r.device_id, r.revision_id, r.subsystem_id), (VENDOR_INTEL, 0x1234, 2, 7));
    assert_eq!(r.model, b"GPU\0");
}

/// The default VRAM size is 512 MB before the "VRAM,totalMB" value is read.
/// A `CFData` value gives its first u32, a `CFNumber` gives its integer, and any other type leaves the
/// default of 512.
#[test]
fn vram_default_and_types() {
    let a = parent(Some(0x106b), None);
    assert_eq!(select_pci_display_info(&[&a]).unwrap().vram_mb, DEFAULT_VRAM_MB);
    let b = parent(Some(0x106b), Some(RegValue::Number(3072)));
    assert_eq!(select_pci_display_info(&[&b]).unwrap().vram_mb, 3072);
    let c = parent(Some(0x106b), Some(RegValue::Other));
    assert_eq!(select_pci_display_info(&[&c]).unwrap().vram_mb, DEFAULT_VRAM_MB);
}

/// On this machine the answer is never below the 16 MB floor. On Apple silicon it should match the 512 MB reference value for this Mac (`videoMemory = 512`), not the 16 MB the native walk yields, since that walk finds no vendor id on the AGX accelerator's parent.
#[test]
fn this_machine_reports_at_least_16() {
    let (total, free) = video_memory_info();
    assert!(total >= 16 && free >= 16, "{total} {free}");
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    assert_eq!(
        (total, free),
        (512, 512),
        "the original's config log under translation on Apple silicon: videoMemory = 512"
    );
}

/// Reference values for this Mac: `cardVersion = Vendor: 1002, Device: 6810`, with `videoMemory = 512` and `textureMemory = 512` in the config log. That means `GetPCIDisplayInfo` succeeded on a 0x1002 parent without a "VRAM,totalMB" entry, leaving the VRAM value at 512, and `GetVideoMemoryInfo` reports that VRAM as both total and free.
#[test]
fn rosetta_answer_is_the_originals_config_log() {
    let p = rosetta_pci_display_info();
    assert_eq!((p.vendor_id, p.device_id), (0x1002, 0x6810));
    assert_eq!(video_memory_info_from(Some(&p)), (512, 512));
    // The walk itself gives the same VRAM for such a parent.
    let a = parent(Some(0x1002), None);
    assert_eq!(select_pci_display_info(&[&a]).unwrap().vram_mb, p.vram_mb);
}
