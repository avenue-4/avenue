//! Reports the video memory the Graphics Rules read as `videoMemory`, as (total, free).
//! It must never answer below 16. Answering (0, 0) made a first run with no preferences force software rendering, which set the vehicle and pedestrian maximums to 0 so none were ever spawned.
//! The PCI lookup is platform plumbing (`IOKit` and Core Foundation, in [`crate::os::pci_display_info`]) below the game's interfaces. The selection rules and defaults are kept as the game expects them.

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PciDisplayInfo {
    pub device_id: u32,
    pub vendor_id: u32,
    pub revision_id: u32,
    pub subsystem_id: u32,
    pub vram_mb: u32,
    pub model: Vec<u8>,
}

/// The vendor-id `GetPCIDisplayInfo` puts last (Intel, `cmpl $0x8086`): an `IOAccelerator` whose
/// parent has another vendor wins.
pub const VENDOR_INTEL: u32 = 0x8086;
/// The VRAM size reported before the "VRAM,totalMB" property is read: 512 MB.
pub const DEFAULT_VRAM_MB: u32 = 512;
/// `MacDisplay::GetVideoMemoryInfo`'s answer when `GetPCIDisplayInfo` fails: 16 MB, both values.
pub const FALLBACK_VIDEO_MEMORY_MB: u32 = 16;

/// Vendor id reported as the display adapter's PCI vendor when the game runs translated on Apple silicon (0x1002). The game's config log on an M1 Max shows `Vendor: 1002, Device: 6810`, with video and texture memory both at the 512 MB default (no "VRAM,totalMB" entry was set).
pub const ROSETTA_PCI_VENDOR_ID: u32 = 0x1002;
pub const ROSETTA_PCI_DEVICE_ID: u32 = 0x6810;

/// PCI display info as reported on Apple silicon under translation: the vendor and device ids from the config log and the 512 MB default VRAM. Revision id, subsystem id and model do not appear in the log and nothing here reads them (the wgpu driver has no device identifier), so they are 0 and empty.
pub fn rosetta_pci_display_info() -> PciDisplayInfo {
    PciDisplayInfo {
        vendor_id: ROSETTA_PCI_VENDOR_ID,
        device_id: ROSETTA_PCI_DEVICE_ID,
        vram_mb: DEFAULT_VRAM_MB,
        ..PciDisplayInfo::default()
    }
}

/// The value of one registry property, as `GetPCIDisplayInfo` reads it.
#[derive(Clone, Debug, PartialEq)]
pub enum RegValue {
    /// `CFData`: the bytes.
    Data(Vec<u8>),
    /// `CFNumber` (`CFNumberGetValue` kCFNumberIntType).
    Number(i32),
    /// Any other type.
    Other,
}

/// One `IOAccelerator`'s `IOService` parent: the properties `GetPCIDisplayInfo` reads.
pub trait AcceleratorParent {
    fn property(&self, key: &str) -> Option<RegValue>;
}

fn data_u32(v: Option<RegValue>) -> u32 {
    // The original reads the first 4 bytes of the data with no length check.
    // Unlike the original game, a missing or short value reads 0 instead of crashing. The original
    // runs on hardware where every accelerator parent has them.
    match v {
        Some(RegValue::Data(b)) if b.len() >= 4 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        _ => 0,
    }
}

/// Chooses the PCI display info from the accelerator parents in iteration order. Parents with a vendor-id are candidates. The last non-Intel candidate wins, otherwise the last Intel one, otherwise none (reported as kIOReturnBadArgument, -536870212).
/// From the winner it reads vendor-id, device-id, revision-id and subsystem-id (the first u32 of each `CFData`), "VRAM,totalMB" (default 512 when absent; the first u32 of a `CFData` or the int of a `CFNumber`), and the "model" bytes.
pub fn select_pci_display_info(parents: &[&dyn AcceleratorParent]) -> Option<PciDisplayInfo> {
    let (mut other, mut intel) = (None, None);
    for p in parents {
        if let Some(v) = p.property("vendor-id") {
            if data_u32(Some(v)) == VENDOR_INTEL {
                intel = Some(*p);
            } else {
                other = Some(*p);
            }
        }
    }
    let p = other.or(intel)?;
    let mut info = PciDisplayInfo {
        vendor_id: data_u32(p.property("vendor-id")),
        device_id: data_u32(p.property("device-id")),
        revision_id: data_u32(p.property("revision-id")),
        subsystem_id: data_u32(p.property("subsystem-id")),
        vram_mb: DEFAULT_VRAM_MB,
        model: Vec::new(),
    };
    match p.property("VRAM,totalMB") {
        Some(RegValue::Data(b)) if b.len() >= 4 => info.vram_mb = u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        Some(RegValue::Number(n)) => info.vram_mb = n.cast_unsigned(),
        _ => {}
    }
    if let Some(RegValue::Data(b)) = p.property("model") {
        info.model = b;
    }
    Some(info)
}

/// Returns (total, free) video memory. Starts at (16, 16); if PCI display info is available, both values become its VRAM.
pub fn video_memory_info_from(pci: Option<&PciDisplayInfo>) -> (u32, u32) {
    match pci {
        Some(p) => (p.vram_mb, p.vram_mb),
        None => (FALLBACK_VIDEO_MEMORY_MB, FALLBACK_VIDEO_MEMORY_MB),
    }
}

/// `MacDisplay::GetVideoMemoryInfo` on this machine. `GetPCIDisplayInfo` keeps its answer for the
/// display it was asked about (`sPCIInfoForDisplay`); here the first answer is kept.
pub fn video_memory_info() -> (u32, u32) {
    static PCI: std::sync::OnceLock<Option<PciDisplayInfo>> = std::sync::OnceLock::new();
    video_memory_info_from(PCI.get_or_init(crate::os::pci_display_info).as_ref())
}

#[cfg(test)]
mod tests;
