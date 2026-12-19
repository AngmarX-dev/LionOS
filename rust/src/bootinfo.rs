//! Bounded structural validation of the Multiboot2 information block.
use core::ptr::read_unaligned;

const MAX_BOOT_INFO_SIZE: u32 = 16 * 1024 * 1024;
const TAG_END: u32 = 0;
const TAG_MODULE: u32 = 3;
const TAG_MEMORY_MAP: u32 = 6;
const TAG_FRAMEBUFFER: u32 = 8;

#[derive(Clone, Copy, Debug)]
pub struct BootInfoSummary {
    pub total_size: u32,
    pub tag_count: u32,
    pub memory_map_entries: u32,
    pub modules: u32,
    pub has_framebuffer: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootInfoError {
    NullPointer,
    MisalignedPointer,
    InvalidTotalSize,
    InvalidReservedField,
    TruncatedTagHeader,
    InvalidTagSize,
    InvalidMemoryMap,
    MissingEndTag,
}

/// Validate tag bounds and known tag minimum sizes before any subsystem consumes them.
/// The bootloader-provided block must remain identity-mapped during this early call.
pub unsafe fn validate(address: u32) -> Result<BootInfoSummary, BootInfoError> {
    if address == 0 { return Err(BootInfoError::NullPointer); }
    if address & 7 != 0 { return Err(BootInfoError::MisalignedPointer); }
    let base = address as *const u8;
    let total_size = read_unaligned(base.cast::<u32>());
    let reserved = read_unaligned(base.add(4).cast::<u32>());
    if total_size < 16 || total_size > MAX_BOOT_INFO_SIZE || total_size & 7 != 0 {
        return Err(BootInfoError::InvalidTotalSize);
    }
    if reserved != 0 { return Err(BootInfoError::InvalidReservedField); }

    let mut offset = 8usize;
    let mut tag_count = 0u32;
    let mut memory_map_entries = 0u32;
    let mut modules = 0u32;
    let mut has_framebuffer = false;
    let limit = total_size as usize;
    let mut end_seen = false;

    while offset < limit {
        if offset.checked_add(8).map_or(true, |end| end > limit) {
            return Err(BootInfoError::TruncatedTagHeader);
        }
        let tag = base.add(offset);
        let kind = read_unaligned(tag.cast::<u32>());
        let size = read_unaligned(tag.add(4).cast::<u32>()) as usize;
        if size < 8 || offset.checked_add(size).map_or(true, |end| end > limit) {
            return Err(BootInfoError::InvalidTagSize);
        }
        tag_count = tag_count.saturating_add(1);

        match kind {
            TAG_END => {
                if size != 8 { return Err(BootInfoError::InvalidTagSize); }
                end_seen = true;
                break;
            }
            TAG_MODULE => {
                if size < 16 { return Err(BootInfoError::InvalidTagSize); }
                modules = modules.saturating_add(1);
            }
            TAG_MEMORY_MAP => {
                if size < 16 { return Err(BootInfoError::InvalidMemoryMap); }
                let entry_size = read_unaligned(tag.add(8).cast::<u32>()) as usize;
                if entry_size < 24 || (size - 16) % entry_size != 0 {
                    return Err(BootInfoError::InvalidMemoryMap);
                }
                memory_map_entries = memory_map_entries.saturating_add(((size - 16) / entry_size) as u32);
            }
            TAG_FRAMEBUFFER => {
                if size < 32 { return Err(BootInfoError::InvalidTagSize); }
                has_framebuffer = true;
            }
            _ => {}
        }

        let next = offset.checked_add(size).and_then(|v| v.checked_add(7))
            .map(|v| v & !7).ok_or(BootInfoError::InvalidTagSize)?;
        if next <= offset { return Err(BootInfoError::InvalidTagSize); }
        offset = next;
    }

    if !end_seen { return Err(BootInfoError::MissingEndTag); }
    Ok(BootInfoSummary { total_size, tag_count, memory_map_entries, modules, has_framebuffer })
}
