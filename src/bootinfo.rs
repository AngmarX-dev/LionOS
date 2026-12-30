//! Bounded structural validation of the Multiboot2 information block.
use core::ptr::{read_unaligned, write_unaligned};

const MAX_BOOT_INFO_SIZE: u32 = 16 * 1024 * 1024;

/// Validate the declared block size and ensure the complete block remains
/// representable in the 32-bit physical address space.
pub(crate) const fn boot_info_range_valid(address: u32, total_size: u32) -> bool {
    address != 0
        && address & 7 == 0
        && total_size >= 16
        && total_size <= MAX_BOOT_INFO_SIZE
        && total_size & 7 == 0
        && address as u64 + total_size as u64 <= 0x1_0000_0000
}

const _: [(); 1] = [(); boot_info_range_valid(0x0010_0000, 16) as usize];
const _: [(); 0] = [(); boot_info_range_valid(0, 16) as usize];
const _: [(); 0] = [(); boot_info_range_valid(0x0010_0001, 16) as usize];
const _: [(); 1] = [(); boot_info_range_valid(0xFFFF_FFF0, 16) as usize];
const _: [(); 0] = [(); boot_info_range_valid(0xFFFF_FFF8, 16) as usize];
const _: [(); 1] = [(); boot_info_range_valid(0x0000_1000, 16) as usize];
const _: [(); 0] = [(); boot_info_range_valid(0x0000_1000, 0) as usize];
const _: [(); 0] = [(); boot_info_range_valid(0x0000_1000, 17) as usize];
const _: [(); 0] = [(); boot_info_range_valid(0x0000_1000, MAX_BOOT_INFO_SIZE + 8) as usize];

const TAG_END: u32 = 0;
const TAG_MODULE: u32 = 3;
const TAG_MEMORY_MAP: u32 = 6;
const TAG_FRAMEBUFFER: u32 = 8;

/// Return the next 8-byte-aligned tag offset, or zero when the tag or its
/// required padding would extend beyond the declared information block.
/// Offsets are always nonzero for tags because the block header is 8 bytes.
pub(crate) const fn aligned_tag_end(offset: usize, size: usize, limit: usize) -> usize {
    // Every Multiboot2 tag begins on an 8-byte boundary. Reject a corrupt
    // cursor instead of rounding it forward and potentially skipping bytes.
    if offset < 8 || offset & 7 != 0 || size < 8 {
        return 0;
    }
    let end = match offset.checked_add(size) {
        Some(value) if value <= limit => value,
        _ => return 0,
    };
    let padded = match end.checked_add(7) {
        Some(value) => value & !7,
        None => return 0,
    };
    if padded <= offset || padded > limit {
        0
    } else {
        padded
    }
}

const _: [(); 0] = [(); aligned_tag_end(0, 8, 16)];
const _: [(); 24] = [(); aligned_tag_end(8, 9, 24)];
const _: [(); 16] = [(); aligned_tag_end(8, 8, 16)];
const _: [(); 0] = [(); aligned_tag_end(8, 9, 17)];
const _: [(); 0] = [(); aligned_tag_end(8, 8, 15)];
const _: [(); 0] = [(); aligned_tag_end(9, 8, 24)];
const _: [(); 0] = [(); aligned_tag_end(usize::MAX - 3, 8, usize::MAX)];

/// Add parser counters without silently saturating and losing exact metadata.
/// The boot-info size bound makes overflow unreachable for valid blocks, but
/// malformed future extensions must still fail closed if that bound changes.
const fn checked_count_add(current: u32, additional: u32) -> Option<u32> {
    current.checked_add(additional)
}

const _: [(); 1] = [(); match checked_count_add(u32::MAX - 1, 1) {
    Some(u32::MAX) => 1,
    _ => 0,
}];
const _: [(); 1] = [(); match checked_count_add(u32::MAX, 1) {
    None => 1,
    _ => 0,
}];

/// Multiboot2 version-zero memory-map tags have fixed header length 16 bytes.
pub(crate) const fn memory_map_layout_valid(size: usize, entry_size: usize, entry_version: u32) -> bool {
    size >= 16 && entry_size >= 24 && entry_version == 0
        && (size - 16) % entry_size == 0
}

/// Runtime cross-check of the complete small Multiboot2 memory-map layout
/// domain. The independent predicate does not call the production helper.
fn memory_map_layout_domain_is_exhaustive() -> bool {
    let versions = [0u32, 1, u32::MAX];
    let mut size = 0usize;
    while size <= 512 {
        let mut entry_size = 0usize;
        while entry_size <= 64 {
            let mut version_index = 0usize;
            while version_index < versions.len() {
                let version = versions[version_index];
                let expected = size >= 16
                    && entry_size >= 24
                    && version == 0
                    && (size - 16) % entry_size == 0;
                if memory_map_layout_valid(size, entry_size, version) != expected {
                    return false;
                }
                version_index += 1;
            }
            entry_size += 1;
        }
        size += 1;
    }
    memory_map_layout_valid(usize::MAX, 24, 0) == ((usize::MAX - 16) % 24 == 0)
        && !memory_map_layout_valid(usize::MAX, usize::MAX, 0)
        // A 16-byte tag contains only the fixed header and is a valid empty map,
        // even when the advertised entry stride is very large.
        && memory_map_layout_valid(16, usize::MAX, 0)
        // The same stride must not make an undersized tag valid.
        && !memory_map_layout_valid(15, usize::MAX, 0)
}

/// Validate a version-zero memory-map descriptor without interpreting
/// unknown region types as usable RAM. Only type 1 is released by the frame
/// allocator; every other nonzero type remains reserved for forward compatibility.
pub(crate) const fn memory_map_entry_valid(base: u64, length: u64, region_type: u32, reserved: u32) -> bool {
    reserved == 0 && region_type != 0
        && length != 0 && base.checked_add(length).is_some()
}

const _: [(); 1] = [(); memory_map_entry_valid(0x1000, 0x2000, 1, 0) as usize];
const _: [(); 1] = [(); memory_map_entry_valid(0x1000, 0x2000, 2, 0) as usize];
const _: [(); 1] = [(); memory_map_entry_valid(0x1000, 0x2000, 3, 0) as usize];
const _: [(); 1] = [(); memory_map_entry_valid(0x1000, 0x2000, 4, 0) as usize];
const _: [(); 1] = [(); memory_map_entry_valid(0x1000, 0x2000, 5, 0) as usize];
const _: [(); 0] = [(); memory_map_entry_valid(0x1000, 0x2000, 0, 0) as usize];
// Future nonzero types are structurally valid but remain reserved by the allocator.
const _: [(); 1] = [(); memory_map_entry_valid(0x1000, 0x2000, 6, 0) as usize];
const _: [(); 1] = [(); memory_map_entry_valid(0x1000, 0x2000, u32::MAX, 0) as usize];
const _: [(); 0] = [(); memory_map_entry_valid(0x1000, 0x2000, 1, 1) as usize];
const _: [(); 0] = [(); memory_map_entry_valid(u64::MAX - 0xFFF, 0x2000, 1, 0) as usize];
const _: [(); 0] = [(); memory_map_entry_valid(0x1000, 0, 1, 0) as usize];
const _: [(); 0] = [(); memory_map_entry_valid(0, 0, 1, 0) as usize];
const _: [(); 1] = [(); memory_map_entry_valid(0, 0x1000, 1, 0) as usize];
// Accept ranges whose exclusive end is exactly representable, but reject
// the first range that would overflow the u64 physical-address domain.
const _: [(); 1] = [(); memory_map_entry_valid(u64::MAX - 1, 1, 1, 0) as usize];
const _: [(); 1] = [(); memory_map_entry_valid(0, u64::MAX, 1, 0) as usize];
const _: [(); 0] = [(); memory_map_entry_valid(u64::MAX, 1, 1, 0) as usize];

/// Cross-check descriptor validity and ordering over representative boundary domains.
/// The expected predicates are expressed independently from the production helpers.
fn memory_map_entry_domain_is_exhaustive() -> bool {
    let bases = [0u64, 1, 0x1000, u64::MAX - 1, u64::MAX];
    let lengths = [0u64, 1, 2, 0x1000, u64::MAX];
    let types = [0u32, 1, 2, u32::MAX];
    let reserved_values = [0u32, 1, u32::MAX];
    let mut bi = 0usize;
    while bi < bases.len() {
        let mut li = 0usize;
        while li < lengths.len() {
            let mut ti = 0usize;
            while ti < types.len() {
                let mut ri = 0usize;
                while ri < reserved_values.len() {
                    let base = bases[bi];
                    let length = lengths[li];
                    let region_type = types[ti];
                    let reserved = reserved_values[ri];
                    let expected = reserved == 0 && region_type != 0 && length != 0
                        && base <= u64::MAX - length;
                    if memory_map_entry_valid(base, length, region_type, reserved) != expected {
                        return false;
                    }
                    ri += 1;
                }
                ti += 1;
            }
            li += 1;
        }
        bi += 1;
    }

    let previous_ends = [None, Some(0), Some(1), Some(u64::MAX - 1), Some(u64::MAX)];
    let next_bases = [0u64, 1, 2, u64::MAX - 1, u64::MAX];
    let mut pi = 0usize;
    while pi < previous_ends.len() {
        let mut ni = 0usize;
        while ni < next_bases.len() {
            let expected = match previous_ends[pi] {
                Some(end) => next_bases[ni] >= end,
                None => true,
            };
            if memory_map_entry_follows(previous_ends[pi], next_bases[ni]) != expected {
                return false;
            }
            ni += 1;
        }
        pi += 1;
    }
    true
}

/// Multiboot2 memory-map entries must be ordered and must not overlap.
/// Compare against the previous exclusive end to avoid addition overflow in
/// the ordering check (entry validity has already checked that addition).
pub(crate) const fn memory_map_entry_follows(previous_end: Option<u64>, base: u64) -> bool {
    match previous_end { Some(end) => base >= end, None => true }
}
const _: [(); 1] = [(); memory_map_entry_follows(None, 0) as usize];
const _: [(); 1] = [(); memory_map_entry_follows(Some(0x2000), 0x2000) as usize];
const _: [(); 1] = [(); memory_map_entry_follows(Some(0x2000), 0x3000) as usize];
const _: [(); 0] = [(); memory_map_entry_follows(Some(0x2001), 0x2000) as usize];

/// ACPI tables may reside in firmware-reserved, ACPI-reclaimable or ACPI-NVS
/// memory. Never treat usable RAM, bad memory, or an unmapped hole as firmware.
pub(crate) const fn acpi_firmware_region_contains(
    base: u64, length: u64, region_type: u32, address: u64, request_length: usize,
) -> bool {
    if region_type != 2 && region_type != 3 && region_type != 4 { return false; }
    if length == 0 || request_length == 0 { return false; }
    let region_end = match base.checked_add(length) { Some(end) => end, None => return false };
    let request_end = match address.checked_add(request_length as u64) { Some(end) => end, None => return false };
    address >= base && request_end <= region_end
}
const _: [(); 1] = [(); acpi_firmware_region_contains(0x1000, 0x1000, 2, 0x1100, 0x100) as usize];
const _: [(); 1] = [(); acpi_firmware_region_contains(0x1000, 0x1000, 3, 0x1F00, 0x100) as usize];
const _: [(); 1] = [(); acpi_firmware_region_contains(0x1000, 0x1000, 4, 0x1000, 0x1000) as usize];
const _: [(); 0] = [(); acpi_firmware_region_contains(0x1000, 0x1000, 1, 0x1100, 0x100) as usize];
const _: [(); 0] = [(); acpi_firmware_region_contains(0x1000, 0x1000, 5, 0x1100, 0x100) as usize];
const _: [(); 0] = [(); acpi_firmware_region_contains(0x1000, 0x1000, 2, 0x0FFF, 0x100) as usize];
const _: [(); 0] = [(); acpi_firmware_region_contains(0x1000, 0x1000, 2, 0x1FFF, 2) as usize];
const _: [(); 0] = [(); acpi_firmware_region_contains(u64::MAX - 7, 16, 2, u64::MAX - 7, 8) as usize];

/// Whether two non-empty physical ranges intersect. Overflow is treated as
/// invalid rather than allowing a wrapped range to bypass the overlap check.
pub(crate) const fn acpi_memory_ranges_overlap(
    first_base: u64, first_length: u64, second_base: u64, second_length: u64,
) -> bool {
    if first_length == 0 || second_length == 0 { return false; }
    let first_end = match first_base.checked_add(first_length) { Some(end) => end, None => return true };
    let second_end = match second_base.checked_add(second_length) { Some(end) => end, None => return true };
    first_base < second_end && second_base < first_end
}
const _: [(); 1] = [(); acpi_memory_ranges_overlap(0x1000, 0x1000, 0x1800, 0x1000) as usize];
const _: [(); 1] = [(); acpi_memory_ranges_overlap(0x1000, 0x1000, 0x0FFF, 2) as usize];
const _: [(); 0] = [(); acpi_memory_ranges_overlap(0x1000, 0x1000, 0x2000, 0x1000) as usize];
const _: [(); 0] = [(); acpi_memory_ranges_overlap(0x1000, 0, 0x1000, 1) as usize];
const _: [(); 1] = [(); acpi_memory_ranges_overlap(u64::MAX - 1, 4, 0, 1) as usize];

/// Exercise half-open ACPI memory-range overlap boundaries, including overflow.
/// Overflowing non-empty ranges conservatively overlap; empty ranges never do.
fn acpi_memory_range_overlap_domain_is_exhaustive() -> bool {
    let cases = [
        (0x1000, 0x1000, 0x1800, 0x1000, true),  // partial overlap
        (0x1000, 0x1000, 0x1000, 0x1000, true),  // identical
        (0x1000, 0x1000, 0x1100, 0x0100, true),  // contained
        (0x1000, 0x1000, 0x2000, 0x1000, false), // adjacent
        (0x1000, 0x1000, 0x0800, 0x0800, false), // adjacent from below
        (u64::MAX - 1, 4, 0x1000, 1, true),      // first end overflows
        (0x1000, 1, u64::MAX - 1, 4, true),      // second end overflows
        (u64::MAX - 1, 4, u64::MAX - 2, 8, true),// both ends overflow
        (u64::MAX, 0, u64::MAX - 1, 4, false),   // empty first range
        (u64::MAX - 1, 4, u64::MAX, 0, false),   // empty second range
        (0, 0, 0, 0, false),                     // both empty
        (0, 1, 1, 1, false),                     // zero-width contact
    ];
    let mut index = 0usize;
    while index < cases.len() {
        let (first_base, first_length, second_base, second_length, expected) = cases[index];
        if acpi_memory_ranges_overlap(
            first_base, first_length, second_base, second_length,
        ) != expected {
            return false;
        }
        index += 1;
    }
    true
}



pub(crate) const fn module_command_line_terminated(command_line: &[u8]) -> bool {
    let mut index = 0usize;
    while index < command_line.len() {
        if command_line[index] == 0 { return true; }
        index += 1;
    }
    false
}

/// A Multiboot2 module must describe a non-empty, forward physical range.
pub(crate) const fn module_range_valid(start: u32, end: u32) -> bool {
    end > start
}

/// Validate the payload size required by each Multiboot2 framebuffer type.
/// Indexed-color tags carry a u16 palette count followed by three bytes per
/// color; RGB tags carry six channel position/mask bytes; text tags have no
/// type-specific payload.
pub(crate) const fn framebuffer_tag_layout_valid(
    framebuffer_type: u8,
    size: usize,
    palette_colors: u16,
) -> bool {
    match framebuffer_type {
        0 => {
            if size < 34 {
                false
            } else {
                (palette_colors as usize) * 3 <= size - 34
            }
        }
        1 => size >= 38,
        2 => size >= 32,
        _ => false,
    }
}

const _: [(); 1] = [(); memory_map_layout_valid(40, 24, 0) as usize];
const _: [(); 0] = [(); memory_map_layout_valid(40, 24, 1) as usize];
const _: [(); 0] = [(); memory_map_layout_valid(39, 24, 0) as usize];
// Empty maps are structurally valid, but payloads must contain whole
// entries. Firmware may extend the version-zero entry beyond its 24-byte
// required prefix; a larger stride is valid when the tag size matches it.
const _: [(); 1] = [(); memory_map_layout_valid(16, 24, 0) as usize];
const _: [(); 1] = [(); memory_map_layout_valid(48, 32, 0) as usize];
const _: [(); 0] = [(); memory_map_layout_valid(47, 32, 0) as usize];
const _: [(); 0] = [(); memory_map_layout_valid(48, 32, 1) as usize];
const _: [(); 0] = [(); memory_map_layout_valid(48, 23, 0) as usize];
const _: [(); 0] = [(); memory_map_layout_valid(15, 24, 0) as usize];
const _: [(); 1] = [(); module_command_line_terminated(&[0]) as usize];
const _: [(); 0] = [(); module_command_line_terminated(&[b'm', b'o', b'd']) as usize];
const _: [(); 1] = [(); module_range_valid(0x0010_0000, 0x0010_1000) as usize];
const _: [(); 0] = [(); module_range_valid(0x0010_0000, 0x0010_0000) as usize];
const _: [(); 0] = [(); module_range_valid(0x0010_1000, 0x0010_0000) as usize];
const _: [(); 1] = [(); framebuffer_tag_layout_valid(0, 34, 0) as usize];
const _: [(); 1] = [(); framebuffer_tag_layout_valid(0, 40, 2) as usize];
const _: [(); 0] = [(); framebuffer_tag_layout_valid(0, 39, 2) as usize];
const _: [(); 1] = [(); framebuffer_tag_layout_valid(1, 38, 0) as usize];
const _: [(); 0] = [(); framebuffer_tag_layout_valid(1, 37, 0) as usize];
const _: [(); 1] = [(); framebuffer_tag_layout_valid(2, 32, 0) as usize];
const _: [(); 0] = [(); framebuffer_tag_layout_valid(2, 31, 0) as usize];
const _: [(); 0] = [(); framebuffer_tag_layout_valid(3, 64, 0) as usize];
// The indexed palette length is a u16 count followed by exactly three bytes
// per color. Pin the largest representable count and its one-byte-short case.
const _: [(); 1] = [(); framebuffer_tag_layout_valid(0, 34 + (u16::MAX as usize) * 3, u16::MAX) as usize];
const _: [(); 0] = [(); framebuffer_tag_layout_valid(0, 33 + (u16::MAX as usize) * 3, u16::MAX) as usize];
// A zero-color palette still requires the complete fixed indexed header.
const _: [(); 1] = [(); framebuffer_tag_layout_valid(0, 34, 0) as usize];
const _: [(); 0] = [(); framebuffer_tag_layout_valid(0, 33, 0) as usize];

const TAG_ACPI_OLD: u32 = 14;
const TAG_ACPI_NEW: u32 = 15;

/// Firmware root-table pointer advertised by a Multiboot2 ACPI tag.
/// This validates the RSDP only; it does not dereference firmware table addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AcpiRsdpInfo {
    pub revision: u8,
    pub rsdt_address: u32,
    pub xsdt_address: Option<u64>,
    pub length: u32,
}

fn checksum_is_zero(bytes: &[u8]) -> bool {
    bytes.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)) == 0
}

/// ACPI reserves RSDP revision 1; revision 0 is ACPI 1.0 and revision 2+ uses the extended layout.
const fn acpi_rsdp_revision_valid(revision: u8) -> bool {
    revision != 1
}

const _: [(); 1] = [(); acpi_rsdp_revision_valid(0) as usize];
const _: [(); 0] = [(); acpi_rsdp_revision_valid(1) as usize];
const _: [(); 1] = [(); acpi_rsdp_revision_valid(2) as usize];
const _: [(); 1] = [(); acpi_rsdp_revision_valid(u8::MAX) as usize];

fn acpi_rsdp_revision_domain_is_exhaustive() -> bool {
    let mut revision = 0u16;
    while revision <= u8::MAX as u16 {
        let value = revision as u8;
        if acpi_rsdp_revision_valid(value) != (value != 1) {
            return false;
        }
        revision += 1;
    }
    true
}

/// Validate an ACPI Root System Description Pointer supplied by the bootloader.
/// Revision 0 uses the 20-byte ACPI 1.0 checksum; Revision 1 is reserved.
/// Revision 2+ also validates the declared extended length, XSDT address and full checksum.
fn parse_acpi_rsdp_checked(bytes: &[u8]) -> Result<AcpiRsdpInfo, BootInfoError> {
    if bytes.len() < 20 {
        return Err(BootInfoError::InvalidAcpiRsdpLength);
    }
    if &bytes[..8] != b"RSD PTR " {
        return Err(BootInfoError::InvalidAcpiRsdpSignature);
    }
    if !checksum_is_zero(&bytes[..20]) {
        return Err(BootInfoError::InvalidAcpiRsdpChecksum);
    }
    let revision = bytes[15];
    if !acpi_rsdp_revision_valid(revision) {
        return Err(BootInfoError::InvalidAcpiRsdp);
    }
    let rsdt_address = u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    if revision < 2 {
        // The RSDT field is a physical address, not an inline pointer that
        // this parser dereferences. ACPI defines no alignment constraint for
        // this RSDP field, so validate presence here and defer table checks
        // until a bounded ACPI table reader exists.
        if rsdt_address == 0 {
            return Err(BootInfoError::InvalidAcpiRsdpRootPointer);
        }
        return Ok(AcpiRsdpInfo { revision, rsdt_address, xsdt_address: None, length: 20 });
    }
    if bytes.len() < 36 {
        return Err(BootInfoError::InvalidAcpiRsdpLength);
    }
    let length = u32::from_le_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    if length < 36 || length as usize > bytes.len() {
        return Err(BootInfoError::InvalidAcpiRsdpLength);
    }
    if !checksum_is_zero(&bytes[..length as usize]) {
        return Err(BootInfoError::InvalidAcpiRsdpChecksum);
    }
    // ACPI 2.0+ reserves bytes 33..36 of the RSDP. Keep the parser
    // conservative: a nonzero reserved field is malformed, even when the
    // checksum has been recomputed to match the modified structure.
    if bytes[33..36].iter().any(|byte| *byte != 0) {
        return Err(BootInfoError::InvalidAcpiRsdp);
    }
    let xsdt_address = u64::from_le_bytes([
        bytes[24], bytes[25], bytes[26], bytes[27],
        bytes[28], bytes[29], bytes[30], bytes[31],
    ]);
    // RSDT/XSDT addresses are physical-address fields. Their alignment
    // must not be inferred from the integer field width; the RSDP parser
    // only verifies that at least one root-table address is present.
    if rsdt_address == 0 && xsdt_address == 0 {
        return Err(BootInfoError::InvalidAcpiRsdpRootPointer);
    }
    Ok(AcpiRsdpInfo { revision, rsdt_address, xsdt_address: Some(xsdt_address), length })
}


/// Metadata decoded from the fixed ACPI System Description Table header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AcpiSdtInfo {
    pub signature: [u8; 4],
    pub revision: u8,
    pub length: u32,
    pub oem_id: [u8; 6],
    pub oem_table_id: [u8; 8],
}

/// Validate a complete ACPI SDT in a caller-bounded byte slice.
/// This routine never follows physical addresses or maps firmware memory.
pub fn parse_acpi_sdt(bytes: &[u8]) -> Option<AcpiSdtInfo> {
    const SDT_HEADER_LENGTH: usize = 36;
    if bytes.len() < SDT_HEADER_LENGTH {
        return None;
    }
    let length = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    let length_usize = length as usize;
    if length_usize < SDT_HEADER_LENGTH || length_usize > bytes.len() {
        return None;
    }
    if !checksum_is_zero(&bytes[..length_usize]) {
        return None;
    }
    Some(AcpiSdtInfo {
        signature: [bytes[0], bytes[1], bytes[2], bytes[3]],
        revision: bytes[8],
        length,
        oem_id: [bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]],
        oem_table_id: [bytes[16], bytes[17], bytes[18], bytes[19], bytes[20], bytes[21], bytes[22], bytes[23]],
    })
}

/// Validated metadata for an ACPI System Description Table root (RSDT/XSDT).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AcpiRootTableInfo {
    pub signature: [u8; 4],
    pub revision: u8,
    pub length: u32,
    pub entry_count: u32,
    pub entry_width: u8,
}

/// ACPI 6.5 defines Revision 1 for both RSDT and XSDT root tables.
/// Keep this stricter root-table rule separate from generic SDT revisions.
const fn acpi_root_table_revision_valid(signature: [u8; 4], revision: u8) -> bool {
    let is_rsdt = signature[0] == b'R' && signature[1] == b'S'
        && signature[2] == b'D' && signature[3] == b'T';
    let is_xsdt = signature[0] == b'X' && signature[1] == b'S'
        && signature[2] == b'D' && signature[3] == b'T';
    revision == 1 && (is_rsdt || is_xsdt)
}

/// Check every revision byte for both root signatures against the ACPI rule.
fn acpi_root_table_revision_domain_is_exact() -> bool {
    let mut revision = 0u16;
    while revision <= u8::MAX as u16 {
        let expected = revision == 1;
        let value = revision as u8;
        if acpi_root_table_revision_valid(*b"RSDT", value) != expected
            || acpi_root_table_revision_valid(*b"XSDT", value) != expected
        {
            return false;
        }
        revision += 1;
    }
    !acpi_root_table_revision_valid(*b"FACP", 1)
        && !acpi_root_table_revision_valid(*b"APIC", 1)
}

/// Decode one ACPI root-table entry, accepting only the specified 32- or 64-bit widths.
/// Zero is never a usable SDT physical address.
fn acpi_root_entry_target(bytes: &[u8]) -> Option<u64> {
    let address = match bytes.len() {
        4 => u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as u64,
        8 => u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3],
            bytes[4], bytes[5], bytes[6], bytes[7],
        ]),
        _ => return None,
    };
    if address == 0 { None } else { Some(address) }
}

/// Track the unique MADT candidate in one ACPI root table.
/// Non-APIC entries leave the state unchanged; a second APIC is rejected.
fn acpi_root_madt_signature_accept(seen: &mut bool, signature: &[u8; 4]) -> bool {
    if signature != b"APIC" {
        return true;
    }
    if *seen {
        return false;
    }
    *seen = true;
    true
}

/// Verify unique-MADT tracking and ensure unrelated tables do not consume the slot.
fn acpi_root_madt_signature_contract_valid() -> bool {
    let mut seen = false;
    let other = *b"SSDT";
    let madt = *b"APIC";
    acpi_root_madt_signature_accept(&mut seen, &other)
        && !seen
        && acpi_root_madt_signature_accept(&mut seen, &madt)
        && seen
        && acpi_root_madt_signature_accept(&mut seen, &other)
        && seen
        && !acpi_root_madt_signature_accept(&mut seen, &madt)
        && seen
}

/// Check the exact-width and nonzero-address contract for root-table entries.
fn acpi_root_entry_target_contract_valid() -> bool {
    let mut length = 0usize;
    while length <= 9 {
        let bytes = [0x34u8, 0x12, 0, 0, 0x78, 0x56, 0x34, 0x12, 0];
        let valid_width = length == 4 || length == 8;
        let decoded = acpi_root_entry_target(&bytes[..length]);
        if decoded.is_some() != valid_width { return false; }
        length += 1;
    }
    let zero32 = [0u8; 4];
    let zero64 = [0u8; 8];
    let value32 = [0x78, 0x56, 0x34, 0x12];
    let value64 = [0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01];
    acpi_root_entry_target(&zero32).is_none()
        && acpi_root_entry_target(&zero64).is_none()
        && acpi_root_entry_target(&value32) == Some(0x1234_5678)
        && acpi_root_entry_target(&value64) == Some(0x0102_0304_0506_0708)
}

/// Parse and validate an RSDT/XSDT and all of its non-null physical entries.
/// The generic SDT header, declared length and checksum are validated first.
pub fn parse_acpi_root_table(bytes: &[u8]) -> Option<AcpiRootTableInfo> {
    let header = parse_acpi_sdt(bytes)?;
    let entry_width = match &header.signature {
        b"RSDT" => 4usize,
        b"XSDT" => 8usize,
        _ => return None,
    };
    if !acpi_root_table_revision_valid(header.signature, header.revision) {
        return None;
    }
    let length_usize = header.length as usize;
    let entries_length = length_usize.checked_sub(36)?;
    if entries_length % entry_width != 0 {
        return None;
    }
    let entry_count = entries_length / entry_width;
    // Do not impose guessed alignment or address-width limits; mapping policy
    // belongs to the architecture-specific physical-memory layer.
    for index in 0..entry_count {
        let offset = 36usize.checked_add(index.checked_mul(entry_width)?)?;
        if acpi_root_entry_target(&bytes[offset..offset + entry_width]).is_none() {
            return None;
        }
    }
    Some(AcpiRootTableInfo {
        signature: header.signature,
        revision: header.revision,
        length: header.length,
        entry_count: entry_count as u32,
        entry_width: entry_width as u8,
    })
}

/// Return one root-table physical address after revalidating the bounded table.
pub fn acpi_root_table_entry(bytes: &[u8], index: u32) -> Option<u64> {
    let info = parse_acpi_root_table(bytes)?;
    if index >= info.entry_count {
        return None;
    }
    // Keep every offset operation checked even though the validated table
    // length and index bound currently make overflow unreachable on i686.
    // This prevents a future format-width change from turning indexing into
    // wrapping arithmetic or allowing a read beyond the caller-bounded slice.
    let width = info.entry_width as usize;
    let entry_offset = (index as usize).checked_mul(width)?;
    let offset = 36usize.checked_add(entry_offset)?;
    let end = offset.checked_add(width)?;
    if end > bytes.len() || end > info.length as usize {
        return None;
    }
    acpi_root_entry_target(&bytes[offset..end])
}



/// Cross-check framebuffer tag layout rules over a bounded size/palette domain.
/// The expected expression is independent of the production match implementation.
fn framebuffer_tag_layout_domain_is_exhaustive() -> bool {
    let mut size = 0usize;
    while size <= 544 {
        let mut palette = 0u16;
        while palette <= 180 {
            let mut framebuffer_type = 0u8;
            while framebuffer_type <= 3 {
                let expected = match framebuffer_type {
                    0 => size >= 34 && (palette as usize) * 3 <= size - 34,
                    1 => size >= 38,
                    2 => size >= 32,
                    _ => false,
                };
                if framebuffer_tag_layout_valid(framebuffer_type, size, palette) != expected {
                    return false;
                }
                framebuffer_type += 1;
            }
            palette += 1;
        }
        size += 1;
    }
    framebuffer_tag_layout_valid(0, 34 + (u16::MAX as usize) * 3, u16::MAX)
        && !framebuffer_tag_layout_valid(0, 33 + (u16::MAX as usize) * 3, u16::MAX)
        && framebuffer_tag_layout_valid(0, usize::MAX, u16::MAX)
        && framebuffer_tag_layout_valid(1, usize::MAX, 0)
        && framebuffer_tag_layout_valid(2, usize::MAX, 0)
        && !framebuffer_tag_layout_valid(u8::MAX, usize::MAX, u16::MAX)
}

/// Local APIC MMIO bases are page-granular physical addresses.
pub(crate) const fn apic_mmio_address_valid(address: u64) -> bool {
    address != 0 && address & 0xFFF == 0
}

/// Exhaustively compare the page-alignment predicate across all low 12-bit offsets.
/// The independent oracle requires a nonzero address with an exactly zero offset.
fn apic_mmio_alignment_domain_is_exhaustive() -> bool {
    let mut offset = 0u16;
    while offset <= 0x0FFF {
        let address = 0xFEE0_0000u64 | offset as u64;
        if apic_mmio_address_valid(address) != (offset == 0) {
            return false;
        }
        offset += 1;
    }
    apic_mmio_address_valid(0x0000_0000_FFFF_F000)
        && apic_mmio_address_valid(0xFFFF_FFFF_FFFF_F000)
        && !apic_mmio_address_valid(0)
}

/// MADT fixed-header Flags currently defines only PCAT_COMPAT (bit 0).
/// All higher bits are reserved and must be zero.
pub const fn acpi_madt_fixed_flags_valid(flags: u32) -> bool {
    flags & !1 == 0
}

/// Exhaustively check the 16-bit fixed-header flag domain and each reserved
/// upper bit against the MADT rule that only PCAT_COMPAT (bit 0) is defined.
fn acpi_madt_fixed_flags_domain_is_exhaustive() -> bool {
    let mut raw = 0u32;
    while raw <= u16::MAX as u32 {
        if acpi_madt_fixed_flags_valid(raw) != (raw & !1 == 0) {
            return false;
        }
        raw += 1;
    }
    let mut bit = 16u32;
    while bit < 32 {
        if acpi_madt_fixed_flags_valid(1u32 << bit) {
            return false;
        }
        bit += 1;
    }
    true
}
const _: [(); 1] = [(); acpi_madt_fixed_flags_valid(0) as usize];
const _: [(); 1] = [(); acpi_madt_fixed_flags_valid(1) as usize];
const _: [(); 0] = [(); acpi_madt_fixed_flags_valid(2) as usize];
const _: [(); 0] = [(); acpi_madt_fixed_flags_valid(u32::MAX) as usize];
const _: [(); 1] = [(); apic_mmio_address_valid(0xFEE0_0000) as usize];
const _: [(); 0] = [(); apic_mmio_address_valid(0) as usize];
const _: [(); 0] = [(); apic_mmio_address_valid(0xFEE0_0001) as usize];
const _: [(); 0] = [(); apic_mmio_address_valid(u64::MAX & !0xFFF | 1) as usize];

const MAX_PHYSICAL_ACPI_TABLE_BYTES: usize = 64 * 1024;

/// A validated Multiboot memory-map view used to authorize firmware reads.
#[derive(Clone, Copy)]
struct AcpiPhysicalMemory { boot_info: u32, total_size: u32 }

impl AcpiPhysicalMemory {
    unsafe fn range_is_firmware(&self, address: u64, length: usize) -> bool {
        unsafe { acpi_physical_range_is_firmware(self.boot_info, self.total_size, address, length) }
    }
    unsafe fn copy(&self, address: u64, destination: &mut [u8]) -> bool {
        if !unsafe { self.range_is_firmware(address, destination.len()) } { return false; }
        unsafe { crate::paging::copy_physical_range(address, destination) }
    }
}

/// Locate a complete byte range in one type-2, type-3 or type-4 Multiboot region.
/// The caller has already run validate; tag and entry bounds are rechecked here
/// because this is the authorization gate immediately preceding physical reads.
unsafe fn acpi_physical_range_is_firmware(
    boot_info: u32, total_size: u32, address: u64, length: usize,
) -> bool {
    if !boot_info_range_valid(boot_info, total_size) || length == 0
        || address.checked_add(length as u64).is_none() { return false; }
    let base = boot_info as *const u8;
    // This authorization gate may run after the initial boot-info parse.
    // Recheck the live block header so a stale size argument or corrupted
    // reserved word cannot authorize reads using an obsolete snapshot.
    if unsafe { read_unaligned(base.cast::<u32>()) } != total_size
        || unsafe { read_unaligned(base.add(4).cast::<u32>()) } != 0
    { return false; }
    let limit = total_size as usize;
    let mut offset = 8usize;
    let mut authorized = false;
    let mut memory_map_seen = false;
    let mut end_seen = false;
    while offset.checked_add(8).map_or(false, |end| end <= limit) {
        let tag = unsafe { base.add(offset) };
        let kind = unsafe { read_unaligned(tag.cast::<u32>()) };
        let size = unsafe { read_unaligned(tag.add(4).cast::<u32>()) } as usize;
        if size < 8 || offset.checked_add(size).map_or(true, |end| end > limit) { return false; }
        if kind == TAG_MEMORY_MAP {
            if memory_map_seen || size < 16 { return false; }
            memory_map_seen = true;
            let entry_size = unsafe { read_unaligned(tag.add(8).cast::<u32>()) } as usize;
            let entry_version = unsafe { read_unaligned(tag.add(12).cast::<u32>()) };
            if !memory_map_layout_valid(size, entry_size, entry_version) { return false; }
            let mut entry_offset = 16usize;
            let mut previous_end = None;
            while entry_offset < size {
                let entry = unsafe { tag.add(entry_offset) };
                let region_base = unsafe { read_unaligned(entry.cast::<u64>()) };
                let region_length = unsafe { read_unaligned(entry.add(8).cast::<u64>()) };
                let region_type = unsafe { read_unaligned(entry.add(16).cast::<u32>()) };
                let reserved = unsafe { read_unaligned(entry.add(20).cast::<u32>()) };
                if !memory_map_entry_valid(region_base, region_length, region_type, reserved)
                    || !memory_map_entry_follows(previous_end, region_base)
                { return false; }
                previous_end = region_base.checked_add(region_length);
                let overlaps = acpi_memory_ranges_overlap(
                    region_base, region_length, address, length as u64,
                );
                // A permitted firmware descriptor cannot override any
                // overlapping usable, bad, or otherwise unauthorized region.
                if overlaps && region_type != 2 && region_type != 3 && region_type != 4 {
                    return false;
                }
                authorized |= acpi_firmware_region_contains(
                    region_base, region_length, region_type, address, length,
                );
                entry_offset += entry_size;
            }
        }
        if kind == TAG_END {
            // This authorization gate is intentionally self-contained: the
            // boot-info block may have changed since the initial validation.
            // Never authorize firmware reads from a truncated or non-terminal
            // tag stream, even if an earlier memory-map tag looked valid.
            if size != 8 || offset.checked_add(8) != Some(limit) {
                return false;
            }
            end_seen = true;
            break;
        }
        offset = aligned_tag_end(offset, size, limit);
        if offset == 0 { return false; }
    }
    memory_map_seen && end_seen && authorized
}

/// Read a bounded ACPI SDT header only after firmware-region authorization.
unsafe fn read_physical_acpi_header(
    memory: &AcpiPhysicalMemory, address: u64,
) -> Option<([u8; 36], usize)> {
    let mut header = [0u8; 36];
    if address == 0 || !unsafe { memory.copy(address, &mut header) } { return None; }
    let length = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
    if length < header.len() || length > MAX_PHYSICAL_ACPI_TABLE_BYTES
        || !unsafe { memory.range_is_firmware(address, length) } { return None; }
    Some((header, length))
}

/// Validate an SDT checksum without allocating a buffer proportional to its length.
unsafe fn physical_acpi_checksum(
    memory: &AcpiPhysicalMemory, address: u64, length: usize,
) -> Option<bool> {
    if length < 36 || length > MAX_PHYSICAL_ACPI_TABLE_BYTES
        || !unsafe { memory.range_is_firmware(address, length) } { return None; }
    let mut chunk = [0u8; 256];
    let mut offset = 0usize;
    let mut sum = 0u8;
    while offset < length {
        let count = core::cmp::min(chunk.len(), length - offset);
        let current = address.checked_add(offset as u64)?;
        if !unsafe { memory.copy(current, &mut chunk[..count]) } { return None; }
        for byte in &chunk[..count] { sum = sum.wrapping_add(*byte); }
        offset = offset.checked_add(count)?;
    }
    Some(sum == 0)
}

/// An RSDP pointer field must resolve to the root-table format it names.
const fn acpi_root_pointer_signature_valid(expected: [u8; 4], actual: [u8; 4]) -> bool {
    expected[0] == actual[0]
        && expected[1] == actual[1]
        && expected[2] == actual[2]
        && expected[3] == actual[3]
        && ((expected[0] == b'R' && expected[1] == b'S'
            && expected[2] == b'D' && expected[3] == b'T')
            || (expected[0] == b'X' && expected[1] == b'S'
                && expected[2] == b'D' && expected[3] == b'T'))
}

/// Exhaust the expected/actual RSDT/XSDT pairing and reject unrelated signatures.
fn acpi_root_pointer_signature_domain_is_exact() -> bool {
    let signatures = [*b"RSDT", *b"XSDT", *b"FACP", *b"APIC"];
    let mut expected_index = 0usize;
    while expected_index < signatures.len() {
        let mut actual_index = 0usize;
        while actual_index < signatures.len() {
            let expected = signatures[expected_index];
            let actual = signatures[actual_index];
            let should_match = expected_index < 2 && expected_index == actual_index;
            if acpi_root_pointer_signature_valid(expected, actual) != should_match {
                return false;
            }
            actual_index += 1;
        }
        expected_index += 1;
    }
    true
}

/// Validate the root-table format named by the RSDP field, including checksum and entries.
unsafe fn read_physical_acpi_root(
    memory: &AcpiPhysicalMemory, address: u64, expected_signature: [u8; 4],
) -> Option<AcpiRootTableInfo> {
    let (header, length) = unsafe { read_physical_acpi_header(memory, address)? };
    let signature = [header[0], header[1], header[2], header[3]];
    if !acpi_root_pointer_signature_valid(expected_signature, signature) {
        return None;
    }
    let entry_width = match &signature {
        b"RSDT" => 4usize,
        b"XSDT" => 8usize,
        _ => return None,
    };
    if !acpi_root_table_revision_valid(signature, header[8]) {
        return None;
    }
    let entries_length = length.checked_sub(36)?;
    if entries_length % entry_width != 0
        || !unsafe { physical_acpi_checksum(memory, address, length)? }
    {
        return None;
    }
    let entry_count = entries_length / entry_width;
    let mut index = 0usize;
    while index < entry_count {
        let offset = 36usize.checked_add(index.checked_mul(entry_width)?)?;
        let entry_address = address.checked_add(offset as u64)?;
        let mut bytes = [0u8; 8];
        if !unsafe {
            memory.copy(entry_address, &mut bytes[..entry_width])
        } {
            return None;
        }
        if acpi_root_entry_target(&bytes[..entry_width]).is_none() {
            return None;
        }
        index = index.checked_add(1)?;
    }
    Some(AcpiRootTableInfo {
        signature,
        revision: header[8],
        length: length as u32,
        entry_count: entry_count as u32,
        entry_width: entry_width as u8,
    })
}

/// Read one root-table entry after the complete root table has been validated.
unsafe fn read_physical_acpi_root_entry(
    memory: &AcpiPhysicalMemory,
    address: u64,
    info: AcpiRootTableInfo,
    index: u32,
) -> Option<u64> {
    if index >= info.entry_count {
        return None;
    }
    let width = info.entry_width as usize;
    let offset = 36usize.checked_add((index as usize).checked_mul(width)?)?;
    let source = address.checked_add(offset as u64)?;
    let mut bytes = [0u8; 8];
    if !unsafe {
        memory.copy(source, &mut bytes[..width])
    } {
        return None;
    }
    acpi_root_entry_target(&bytes[..width])
}

/// Validate and decode a MADT directly from physical firmware memory.
///
/// The table checksum is streamed in fixed-size chunks. Variable-length records
/// are then read one at a time, so even a large MADT does not consume a large
/// kernel-stack buffer. No APIC MMIO registers are accessed or enabled.
unsafe fn read_physical_acpi_madt(memory: &AcpiPhysicalMemory, address: u64) -> Option<AcpiMadtInfo> {
    let (header, length) = unsafe { read_physical_acpi_header(memory, address)? };
    if header[..4] != *b"APIC" || length < 44
        || !unsafe { physical_acpi_checksum(memory, address, length)? }
    {
        return None;
    }
    // The common SDT header is 36 bytes; the MADT-specific fixed
    // payload (Local APIC address and flags) occupies the next 8 bytes.
    // Read it separately rather than indexing beyond the 36-byte header.
    let fixed_address = address.checked_add(36)?;
    let mut fixed = [0u8; 8];
    if !unsafe {
        memory.copy(fixed_address, &mut fixed)
    } {
        return None;
    }
    let mut local_apic_address = u32::from_le_bytes([
        fixed[0], fixed[1], fixed[2], fixed[3],
    ]) as u64;
    let flags = u32::from_le_bytes([
        fixed[4], fixed[5], fixed[6], fixed[7],
    ]);
    if !acpi_madt_fixed_flags_valid(flags) {
        return None;
    }

    if unsafe { physical_madt_processor_identities_unique(memory, address, length) } != Some(true) {
        return None;
    }

    let mut offset = 44usize;
    let mut entry_count = 0u32;
    let mut io_apic_count = 0u32;
    let mut first_io_apic = None;
    let mut address_override_seen = false;
    while offset < length {
        let remaining = length.checked_sub(offset)?;
        if remaining < 2 {
            return None;
        }
        let record_address = address.checked_add(offset as u64)?;
        let mut prefix = [0u8; 2];
        if !unsafe {
            memory.copy(record_address, &mut prefix)
        } {
            return None;
        }
        let record_length = prefix[1] as usize;
        if record_length < acpi_madt_minimum_length(prefix[0])
            || record_length > remaining
        {
            return None;
        }
        // Validate the same record semantics as the in-memory parser. A
        // Local SAPIC carries a variable-length UID string, so copy its full
        // (u8-bounded) record rather than only its fixed prefix.
        if prefix[0] == 7 {
            let mut record = [0u8; u8::MAX as usize];
            if !unsafe {
                memory.copy(record_address, &mut record[..record_length])
            } || !acpi_madt_record_flags_valid(prefix[0], &record[..record_length]) {
                return None;
            }
        } else if let Some(prefix_length) =
            acpi_madt_physical_record_prefix_length(prefix[0], record_length)
        {
            let mut record = [0u8; 16];
            if !unsafe {
                memory.copy(record_address, &mut record[..prefix_length])
            } || !acpi_madt_record_flags_valid(prefix[0], &record[..prefix_length]) {
                return None;
            }
            if prefix[0] == 1 {
                let descriptor = AcpiMadtEntry {
                    entry_type: prefix[0],
                    record: &record[..prefix_length],
                }.io_apic_info()?;
                if !acpi_madt_io_apic_metadata_add(
                    &mut io_apic_count,
                    &mut first_io_apic,
                    descriptor,
                ) {
                    return None;
                }
            }
        }
        if prefix[0] == 5 {
            if address_override_seen {
                return None;
            }
            address_override_seen = true;
            let mut record = [0u8; 12];
            if !unsafe {
                memory.copy(record_address, &mut record)
            } {
                return None;
            }
            let override_address = u64::from_le_bytes([
                record[4], record[5], record[6], record[7],
                record[8], record[9], record[10], record[11],
            ]);
            if !apic_mmio_address_valid(override_address) {
                return None;
            }
            local_apic_address = override_address;
        }
        entry_count = entry_count.checked_add(1)?;
        offset = offset.checked_add(record_length)?;
    }
    if unsafe { physical_madt_routing_unique(memory, address, length) } != Some(true)
        || !apic_mmio_address_valid(local_apic_address)
    {
        return None;
    }
    Some(AcpiMadtInfo { local_apic_address, flags, entry_count, io_apic_count, first_io_apic })
}

/// Check processor UID/hardware-ID uniqueness while streaming a physical MADT.
///
/// Uses only a pair of fixed 17-byte processor-prefix buffers; firmware table
/// size does not affect kernel-stack usage. The bounded 64 KiB table limit
/// makes the quadratic scan predictable and avoids allocating during early boot.
unsafe fn physical_madt_processor_identities_unique(
    memory: &AcpiPhysicalMemory, address: u64, length: usize,
) -> Option<bool> {
    let mut first_offset = 44usize;
    while first_offset < length {
        let first_address = address.checked_add(first_offset as u64)?;
        let mut first_prefix = [0u8; 2];
        if !unsafe { memory.copy(first_address, &mut first_prefix) } {
            return None;
        }
        let first_length = first_prefix[1] as usize;
        let first_minimum = acpi_madt_minimum_length(first_prefix[0]);
        if first_length < first_minimum || first_length > length.checked_sub(first_offset)? {
            return None;
        }
        if matches!(first_prefix[0], 0 | 7 | 9) {
            let mut first_record = [0u8; 17];
            if !unsafe { memory.copy(first_address, &mut first_record[..first_minimum]) } {
                return None;
            }
            let first = AcpiMadtEntry {
                entry_type: first_prefix[0],
                record: &first_record[..first_minimum],
            }.processor_info()?;
            if !acpi_madt_processor_flags_valid(first.flags) {
                return None;
            }
            let mut second_offset = first_offset.checked_add(first_length)?;
            while second_offset < length {
                let second_address = address.checked_add(second_offset as u64)?;
                let mut second_prefix = [0u8; 2];
                if !unsafe { memory.copy(second_address, &mut second_prefix) } {
                    return None;
                }
                let second_length = second_prefix[1] as usize;
                let second_minimum = acpi_madt_minimum_length(second_prefix[0]);
                if second_length < second_minimum || second_length > length.checked_sub(second_offset)? {
                    return None;
                }
                if matches!(second_prefix[0], 0 | 7 | 9) {
                    let mut second_record = [0u8; 17];
                    if !unsafe { memory.copy(second_address, &mut second_record[..second_minimum]) } {
                        return None;
                    }
                    let second = AcpiMadtEntry {
                        entry_type: second_prefix[0],
                        record: &second_record[..second_minimum],
                    }.processor_info()?;
                    if !acpi_madt_processor_flags_valid(second.flags) {
                        return None;
                    }
                    if acpi_madt_processor_identities_conflict(first, second) {
                        return Some(false);
                    }
                }
                second_offset = second_offset.checked_add(second_length)?;
            }
        }
        first_offset = first_offset.checked_add(first_length)?;
    }
    Some(true)
}

/// Check I/O APIC and interrupt-source-override uniqueness while streaming
/// a physical MADT. Only fixed-size stack buffers are used during early boot.
unsafe fn physical_madt_routing_unique(
    memory: &AcpiPhysicalMemory, address: u64, length: usize,
) -> Option<bool> {
    let mut first_offset = 44usize;
    while first_offset < length {
        let first_address = address.checked_add(first_offset as u64)?;
        let mut first_prefix = [0u8; 2];
        if !unsafe { memory.copy(first_address, &mut first_prefix) } { return None; }
        let first_length = first_prefix[1] as usize;
        if first_length < acpi_madt_minimum_length(first_prefix[0])
            || first_length > length.checked_sub(first_offset)? { return None; }
        if first_prefix[0] == 1 || first_prefix[0] == 2 {
            let prefix_length = core::cmp::min(first_length, 12);
            let mut first_record = [0u8; 12];
            if !unsafe { memory.copy(first_address, &mut first_record[..prefix_length]) }
                || !acpi_madt_record_flags_valid(first_prefix[0], &first_record[..prefix_length]) {
                return None;
            }
            let first_entry = AcpiMadtEntry { entry_type: first_prefix[0], record: &first_record[..prefix_length] };
            let first_io = first_entry.io_apic_info();
            let first_override = first_entry.interrupt_source_override();
            let mut second_offset = first_offset.checked_add(first_length)?;
            while second_offset < length {
                let second_address = address.checked_add(second_offset as u64)?;
                let mut second_prefix = [0u8; 2];
                if !unsafe { memory.copy(second_address, &mut second_prefix) } { return None; }
                let second_length = second_prefix[1] as usize;
                if second_length < acpi_madt_minimum_length(second_prefix[0])
                    || second_length > length.checked_sub(second_offset)? { return None; }
                if second_prefix[0] == 1 || second_prefix[0] == 2 {
                    let prefix_length = core::cmp::min(second_length, 12);
                    let mut second_record = [0u8; 12];
                    if !unsafe { memory.copy(second_address, &mut second_record[..prefix_length]) }
                        || !acpi_madt_record_flags_valid(second_prefix[0], &second_record[..prefix_length]) {
                        return None;
                    }
                    let second_entry = AcpiMadtEntry { entry_type: second_prefix[0], record: &second_record[..prefix_length] };
                    if let (Some(a), Some(b)) = (first_io, second_entry.io_apic_info()) {
                        if a.id == b.id || a.physical_address == b.physical_address || a.global_system_interrupt_base == b.global_system_interrupt_base { return Some(false); }
                    }
                    if let (Some(a), Some(b)) = (first_override, second_entry.interrupt_source_override()) {
                        if a.bus == b.bus && a.source == b.source { return Some(false); }
                    }
                }
                second_offset = second_offset.checked_add(second_length)?;
            }
        }
        first_offset = first_offset.checked_add(first_length)?;
    }
    Some(true)
}

/// Discover and validate the firmware MADT using a bootloader-validated RSDP.
///
/// XSDT is preferred; if it is unavailable or malformed, the legacy RSDT is
/// attempted. Root-table checksums and entry bounds are validated before any
/// child table is inspected. Physical pointers remain metadata only: this
/// routine never activates the local APIC or programs interrupt routing.
///
/// # Safety
/// The RSDP must come from a successfully validated Multiboot ACPI tag, and the
/// firmware must provide readable ACPI table memory at its advertised pointers.
pub unsafe fn discover_acpi_madt(
    rsdp: AcpiRsdpInfo, boot_info: u32, total_size: u32,
) -> Option<AcpiMadtInfo> {
    let memory = AcpiPhysicalMemory { boot_info, total_size };
    let roots = [
        rsdp.xsdt_address.map(|address| (address, *b"XSDT")),
        if rsdp.rsdt_address != 0 {
            Some((rsdp.rsdt_address as u64, *b"RSDT"))
        } else {
            None
        },
    ];
    for (root_address, expected_signature) in roots.into_iter().flatten() {
        let Some(root_info) = (unsafe {
            read_physical_acpi_root(&memory, root_address, expected_signature)
        }) else {
            continue;
        };
        // A root table must identify at most one MADT. Returning the first
        // valid APIC table would make firmware record order silently choose
        // the interrupt topology when duplicate MADT pointers are present.
        let mut madt_seen = false;
        let mut selected_madt = None;
        let mut root_valid = true;
        for index in 0..root_info.entry_count {
            // Every root entry must resolve to a nonzero, readable table
            // address. Skipping a malformed pointer could silently accept a
            // partial topology from the remaining entries.
            let Some(table_address) = (unsafe {
                read_physical_acpi_root_entry(&memory, root_address, root_info, index)
            }) else {
                root_valid = false;
                break;
            };
            let mut signature = [0u8; 4];
            if !unsafe {
                memory.copy(table_address, &mut signature)
            } {
                root_valid = false;
                break;
            }
            if !acpi_root_madt_signature_accept(&mut madt_seen, &signature) {
                // A duplicate MADT invalidates this root table, but does not
                // prevent trying the independently validated legacy RSDT.
                root_valid = false;
                break;
            }
            if signature != *b"APIC" {
                continue;
            }
            selected_madt = unsafe { read_physical_acpi_madt(&memory, table_address) };
        }
        // A malformed XSDT can still fall back to a separately valid RSDT,
        // but no MADT discovered through a partially scanned root is trusted.
        if !root_valid {
            continue;
        }
        if let Some(madt) = selected_madt {
            return Some(madt);
        }
    }
    None
}

/// One structurally validated record from an ACPI Multiple APIC Description Table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AcpiMadtEntry<'a> {
    /// ACPI MADT record type.
    pub entry_type: u8,
    /// Complete record, including its type and length bytes.
    pub record: &'a [u8],
}

/// Decoded processor identity from MADT type 0 (Local APIC), type 7 (Local SAPIC), or type 9 (x2APIC).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AcpiMadtProcessorInfo {
    /// ACPI Processor UID used by firmware tables.
    pub processor_uid: u32,
    /// Local APIC ID or x2APIC ID, normalized to u32.
    pub apic_id: u32,
    /// MADT processor flags.
    pub flags: u32,
    /// True when the identity came from an x2APIC record.
    pub is_x2apic: bool,
    /// True when the identity came from a Local SAPIC record.
    pub is_sapic: bool,
}

impl AcpiMadtProcessorInfo {
    /// Whether firmware marks this processor as enabled for use.
    pub const fn is_enabled(self) -> bool {
        self.flags & 1 != 0
    }

    /// Whether firmware marks this processor as online-capable.
    pub const fn is_online_capable(self) -> bool {
        self.flags & 2 != 0
    }
}

impl AcpiMadtEntry<'_> {
    /// Decode a processor record, returning None for every non-processor type.
    /// The iterator guarantees the fixed record prefix is present.
    pub fn processor_info(&self) -> Option<AcpiMadtProcessorInfo> {
        if self.record.len() < acpi_madt_minimum_length(self.entry_type) {
            return None;
        }
        match self.entry_type {
            0 => Some(AcpiMadtProcessorInfo {
                processor_uid: self.record[2] as u32,
                apic_id: self.record[3] as u32,
                flags: u32::from_le_bytes([
                    self.record[4], self.record[5], self.record[6], self.record[7],
                ]),
                is_x2apic: false,
                is_sapic: false,
            }),
            7 => Some(AcpiMadtProcessorInfo {
                // Type 7's numeric ACPI Processor UID is the u32 at bytes 12..16;
                // byte 2 is the legacy ACPI Processor ID, a separate field.
                processor_uid: u32::from_le_bytes([
                    self.record[12], self.record[13], self.record[14], self.record[15],
                ]),
                // Local SAPIC identity is the (SAPIC ID, SAPIC EID) pair.
                apic_id: ((self.record[3] as u32) << 8) | self.record[4] as u32,
                flags: u32::from_le_bytes([
                    self.record[8], self.record[9], self.record[10], self.record[11],
                ]),
                is_x2apic: false,
                is_sapic: true,
            }),
            9 => Some(AcpiMadtProcessorInfo {
                processor_uid: u32::from_le_bytes([
                    self.record[12], self.record[13], self.record[14], self.record[15],
                ]),
                apic_id: u32::from_le_bytes([
                    self.record[4], self.record[5], self.record[6], self.record[7],
                ]),
                flags: u32::from_le_bytes([
                    self.record[8], self.record[9], self.record[10], self.record[11],
                ]),
                is_x2apic: true,
                is_sapic: false,
            }),
            _ => None,
        }
    }

    /// Decode MADT type 1: an I/O APIC's firmware-provided MMIO address and GSI base.
    /// This is metadata only; it does not map or access the controller.
    pub fn io_apic_info(&self) -> Option<AcpiMadtIoApicInfo> {
        if self.entry_type != 1 || self.record.len() < 12 || self.record[3] != 0 {
            return None;
        }
        let address = u32::from_le_bytes([
            self.record[4], self.record[5], self.record[6], self.record[7],
        ]) as u64;
        if !apic_mmio_address_valid(address) {
            return None;
        }
        Some(AcpiMadtIoApicInfo {
            id: self.record[2],
            physical_address: address,
            global_system_interrupt_base: u32::from_le_bytes([
                self.record[8], self.record[9], self.record[10], self.record[11],
            ]),
        })
    }

    /// Decode MADT type 2: bus/source routing to a global system interrupt.
    pub fn interrupt_source_override(&self) -> Option<AcpiMadtInterruptSourceOverride> {
        if self.entry_type != 2 || self.record.len() < 10 {
            return None;
        }
        Some(AcpiMadtInterruptSourceOverride {
            bus: self.record[2],
            source: self.record[3],
            global_system_interrupt: u32::from_le_bytes([
                self.record[4], self.record[5], self.record[6], self.record[7],
            ]),
            flags: u16::from_le_bytes([self.record[8], self.record[9]]),
        })
    }

    /// Decode MADT type 3: a system-wide NMI source.
    pub fn nmi_source_info(&self) -> Option<AcpiMadtNmiSourceInfo> {
        if self.entry_type != 3 || self.record.len() < 8 {
            return None;
        }
        Some(AcpiMadtNmiSourceInfo {
            flags: u16::from_le_bytes([self.record[2], self.record[3]]),
            global_system_interrupt: u32::from_le_bytes([
                self.record[4], self.record[5], self.record[6], self.record[7],
            ]),
        })
    }

    /// Decode MADT type 4 or 10: a processor-local NMI routing record.
    pub fn local_nmi_info(&self) -> Option<AcpiMadtLocalNmiInfo> {
        if self.record.len() < acpi_madt_minimum_length(self.entry_type) {
            return None;
        }
        match self.entry_type {
            4 => Some(AcpiMadtLocalNmiInfo {
                processor_uid: self.record[2] as u32,
                flags: u16::from_le_bytes([self.record[3], self.record[4]]),
                lint: self.record[5],
                is_x2apic: false,
            }),
            10 => Some(AcpiMadtLocalNmiInfo {
                processor_uid: u32::from_le_bytes([
                    self.record[4], self.record[5], self.record[6], self.record[7],
                ]),
                flags: u16::from_le_bytes([self.record[2], self.record[3]]),
                lint: self.record[8],
                is_x2apic: true,
            }),
            _ => None,
        }
    }
}

/// Decoded I/O APIC descriptor (MADT record type 1).
/// The address remains physical metadata until a separately validated MMIO mapping exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AcpiMadtIoApicInfo {
    pub id: u8,
    pub physical_address: u64,
    pub global_system_interrupt_base: u32,
}

/// Decoded MADT interrupt-source override (record type 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AcpiMadtInterruptSourceOverride {
    pub bus: u8,
    pub source: u8,
    pub global_system_interrupt: u32,
    pub flags: u16,
}

/// Decoded MADT system-wide NMI source (record type 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AcpiMadtNmiSourceInfo {
    pub flags: u16,
    pub global_system_interrupt: u32,
}

/// Decoded processor-local NMI routing (record type 4 or 10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AcpiMadtLocalNmiInfo {
    pub processor_uid: u32,
    pub flags: u16,
    pub lint: u8,
    pub is_x2apic: bool,
}

/// Iterator over the already-validated variable-length MADT record area.
#[derive(Clone, Copy)]
pub struct AcpiMadtEntries<'a> {
    bytes: &'a [u8],
    offset: usize,
    end: usize,
}

/// ACPI polarity/trigger fields use 00 for conforming, 01 for active-high/edge,
/// and 11 for active-low/level. Encoding 10 and all upper reserved bits are invalid.
pub const fn acpi_madt_interrupt_flags_valid(flags: u16) -> bool {
    flags & !0x000F == 0
        && flags & 0x0003 != 0x0002
        && (flags >> 2) & 0x0003 != 0x0002
}

const _: [(); 1] = [(); acpi_madt_interrupt_flags_valid(0x0000) as usize];
const _: [(); 1] = [(); acpi_madt_interrupt_flags_valid(0x0005) as usize];
const _: [(); 1] = [(); acpi_madt_interrupt_flags_valid(0x000F) as usize];
const _: [(); 0] = [(); acpi_madt_interrupt_flags_valid(0x0002) as usize];
const _: [(); 0] = [(); acpi_madt_interrupt_flags_valid(0x0008) as usize];
const _: [(); 0] = [(); acpi_madt_interrupt_flags_valid(0x0010) as usize];

/// MADT Interrupt Source Overrides are defined only for ISA bus 0 and
/// its sixteen bus-relative IRQ sources (0 through 15).
const fn acpi_madt_interrupt_source_override_identity_valid(bus: u8, source: u8) -> bool {
    bus == 0 && source <= 15
}
const _: [(); 1] = [(); acpi_madt_interrupt_source_override_identity_valid(0, 0) as usize];
const _: [(); 1] = [(); acpi_madt_interrupt_source_override_identity_valid(0, 15) as usize];
const _: [(); 0] = [(); acpi_madt_interrupt_source_override_identity_valid(1, 0) as usize];
const _: [(); 0] = [(); acpi_madt_interrupt_source_override_identity_valid(0, 16) as usize];

/// Exhaustively verify the complete bus/source byte pair against the
/// independent ACPI rule: bus zero and ISA IRQs 0 through 15 only.
/// Platform Interrupt Source records define three interrupt kinds and a
/// one-bit CPEI override field; every other platform-flag bit is reserved.
const fn acpi_madt_platform_interrupt_flags_valid(flags: u32) -> bool {
    flags & !1 == 0
}

const fn acpi_madt_platform_interrupt_type_valid(interrupt_type: u8) -> bool {
    interrupt_type >= 1 && interrupt_type <= 3
}

const _: [(); 1] = [(); acpi_madt_platform_interrupt_flags_valid(0) as usize];
const _: [(); 1] = [(); acpi_madt_platform_interrupt_flags_valid(1) as usize];
const _: [(); 0] = [(); acpi_madt_platform_interrupt_flags_valid(2) as usize];
const _: [(); 1] = [(); acpi_madt_platform_interrupt_type_valid(1) as usize];
const _: [(); 1] = [(); acpi_madt_platform_interrupt_type_valid(3) as usize];
const _: [(); 0] = [(); acpi_madt_platform_interrupt_type_valid(0) as usize];
const _: [(); 0] = [(); acpi_madt_platform_interrupt_type_valid(4) as usize];

/// Exhaustively check all defined and reserved Platform Interrupt Source fields.
fn acpi_madt_platform_interrupt_source_domain_is_exhaustive() -> bool {
    let mut flags = 0u32;
    while flags <= u16::MAX as u32 {
        if acpi_madt_platform_interrupt_flags_valid(flags) != (flags & !1 == 0) {
            return false;
        }
        flags += 1;
    }
    let mut bit = 16u32;
    while bit < 32 {
        if acpi_madt_platform_interrupt_flags_valid(1u32 << bit) {
            return false;
        }
        bit += 1;
    }
    let mut interrupt_type = 0u16;
    while interrupt_type <= u8::MAX as u16 {
        let value = interrupt_type as u8;
        if acpi_madt_platform_interrupt_type_valid(value) != (value >= 1 && value <= 3) {
            return false;
        }
        interrupt_type += 1;
    }
    true
}

fn acpi_madt_interrupt_source_override_domain_is_exhaustive() -> bool {
    let mut raw = 0u32;
    while raw <= u16::MAX as u32 {
        let bus = (raw >> 8) as u8;
        let source = raw as u8;
        let expected = bus == 0 && source <= 15;
        if acpi_madt_interrupt_source_override_identity_valid(bus, source) != expected {
            return false;
        }
        raw += 1;
    }
    true
}

/// Processor Local APIC, Local SAPIC and x2APIC flags define Enabled and
/// Online Capable; the latter is reserved whenever Enabled is set.
const fn acpi_madt_processor_flags_valid(flags: u32) -> bool {
    flags & !3 == 0 && flags & 3 != 3
}
const _: [(); 1] = [(); acpi_madt_processor_flags_valid(0) as usize];
const _: [(); 1] = [(); acpi_madt_processor_flags_valid(1) as usize];
const _: [(); 1] = [(); acpi_madt_processor_flags_valid(2) as usize];
const _: [(); 0] = [(); acpi_madt_processor_flags_valid(3) as usize];
const _: [(); 0] = [(); acpi_madt_processor_flags_valid(4) as usize];
const _: [(); 0] = [(); acpi_madt_processor_flags_valid(u32::MAX) as usize];

/// Exhaustively check the processor-flag word: Enabled and Online Capable
/// are independently legal, but their simultaneous setting and all other
/// reserved bits must be rejected.
fn acpi_madt_processor_flags_domain_is_exhaustive() -> bool {
    let mut raw = 0u32;
    while raw <= u16::MAX as u32 {
        let expected = raw & !3 == 0 && raw & 3 != 3;
        if acpi_madt_processor_flags_valid(raw) != expected {
            return false;
        }
        raw += 1;
    }
    let mut bit = 16u32;
    while bit < 32 {
        if acpi_madt_processor_flags_valid(1u32 << bit) {
            return false;
        }
        bit += 1;
    }
    true
}

fn acpi_madt_record_flags_valid(entry_type: u8, record: &[u8]) -> bool {
    if entry_type == 0 || entry_type == 9 {
        // Processor Local x2APIC reserves bytes 2..4; ACPI requires zero.
        if entry_type == 9 && (record.len() < 16 || record[2] != 0 || record[3] != 0) {
            return false;
        }
        let (low, high) = if entry_type == 0 { (4, 7) } else { (8, 11) };
        if record.len() <= high { return false; }
        let flags = u32::from_le_bytes([
            record[low], record[low + 1], record[low + 2], record[high],
        ]);
        return acpi_madt_processor_flags_valid(flags);
    }
    if entry_type == 1 {
        if record.len() < 12 || record[3] != 0 {
            return false;
        }
        let address = u32::from_le_bytes([record[4], record[5], record[6], record[7]]) as u64;
        return apic_mmio_address_valid(address);
    }
    if entry_type == 5 {
        if record.len() < 12 || record[2] != 0 || record[3] != 0 {
            return false;
        }
        let address = u64::from_le_bytes([
            record[4], record[5], record[6], record[7],
            record[8], record[9], record[10], record[11],
        ]);
        return apic_mmio_address_valid(address);
    }
    if entry_type == 6 {
        if record.len() < 16 || record[3] != 0 {
            return false;
        }
        let address = u64::from_le_bytes([
            record[8], record[9], record[10], record[11],
            record[12], record[13], record[14], record[15],
        ]);
        return apic_mmio_address_valid(address);
    }
    if entry_type == 7 {
        // Local SAPIC: bytes 5..8 are reserved; the 32-bit flags at
        // bytes 8..12 use the Local APIC Enabled/Online Capable encoding.
        if record.len() < 17
            || record[5..8].iter().any(|byte| *byte != 0)
            || !acpi_madt_sapic_uid_string_valid(record)
        {
            return false;
        }
        let flags = u32::from_le_bytes([
            record[8], record[9], record[10], record[11],
        ]);
        return acpi_madt_processor_flags_valid(flags);
    }
    if entry_type == 8 {
        // Platform Interrupt Source: MPS INTI flags at 2..4, interrupt
        // kind at 4, and a one-bit CPEI override field at 12..16.
        if record.len() < 16 {
            return false;
        }
        let inti_flags = u16::from_le_bytes([record[2], record[3]]);
        let interrupt_type = record[4];
        let platform_flags = u32::from_le_bytes([
            record[12], record[13], record[14], record[15],
        ]);
        return acpi_madt_interrupt_flags_valid(inti_flags)
            && acpi_madt_platform_interrupt_type_valid(interrupt_type)
            && acpi_madt_platform_interrupt_flags_valid(platform_flags);
    }
    if entry_type == 2 {
        if record.len() < 10
            || !acpi_madt_interrupt_source_override_identity_valid(record[2], record[3])
        {
            return false;
        }
        let flags = u16::from_le_bytes([record[8], record[9]]);
        return acpi_madt_interrupt_flags_valid(flags);
    }
    let (low, high) = match entry_type {
        3 => (2, 3),  // NMI Source
        4 => (3, 4),  // Local APIC NMI
        10 => (2, 3), // Local x2APIC NMI
        _ => return true,
    };
    if record.len() <= high {
        return false;
    }
    // Local APIC NMI records may target only LINT0 or LINT1.
    // Other values are reserved by the MADT format.
    if entry_type == 10
        && (record.len() < 12 || record[9..12].iter().any(|byte| *byte != 0))
    {
        return false;
    }
    if (entry_type == 4 && record[5] > 1)
        || (entry_type == 10 && record[8] > 1)
    {
        return false;
    }
    let flags = u16::from_le_bytes([record[low], record[high]]);
    acpi_madt_interrupt_flags_valid(flags)
}

/// Validate the variable-length, NUL-terminated ASCII UID string in a
/// Local SAPIC record. The fixed 16-byte prefix is followed by the string;
/// the final record byte must be its terminator.
fn acpi_madt_sapic_uid_string_valid(record: &[u8]) -> bool {
    record.len() >= 17
        && record.last() == Some(&0)
        && record[16..record.len() - 1]
            .iter()
            .all(|byte| *byte != 0 && byte.is_ascii())
}

/// Exhaust the complete byte domain and every possible one-byte record
/// length. Empty strings remain accepted; embedded NULs, non-ASCII bytes,
/// missing terminators, and truncated fixed prefixes are rejected.
fn acpi_madt_sapic_uid_string_domain_is_exact() -> u32 {
    let mut record = [0u8; u8::MAX as usize];
    record[0] = 7;
    record[1] = 18;
    record[17] = 0;

    // Return a distinct subcode for each assertion so the serial boot failure
    // identifies the exact byte/length case instead of collapsing all cases
    // into the same stage code.
    let mut byte = 0u16;
    while byte <= u8::MAX as u16 {
        record[16] = byte as u8;
        let expected = byte != 0 && byte <= 0x7F;
        if acpi_madt_sapic_uid_string_valid(&record[..18]) != expected {
            return 0x0100 + byte as u32;
        }
        byte += 1;
    }

    if acpi_madt_sapic_uid_string_valid(&record[..16]) {
        return 0x0200;
    }

    let mut length = 17usize;
    while length <= u8::MAX as usize {
        record[16..length - 1].fill(b'A');
        record[length - 1] = 0;
        if !acpi_madt_sapic_uid_string_valid(&record[..length]) {
            return 0x1000 + length as u32;
        }

        // Exercise embedded NUL and non-ASCII rejection at the first,
        // middle, and final content positions for every non-empty string.
        if length > 17 {
            let positions = [16usize, 16 + (length - 17) / 2, length - 2];
            for position in positions {
                record[position] = 0;
                if acpi_madt_sapic_uid_string_valid(&record[..length]) {
                    return 0x2000 + length as u32;
                }
                record[position] = 0x80;
                if acpi_madt_sapic_uid_string_valid(&record[..length]) {
                    return 0x3000 + length as u32;
                }
                record[position] = b'A';
            }
        }

        record[length - 1] = b'X';
        if acpi_madt_sapic_uid_string_valid(&record[..length]) {
            return 0x4000 + length as u32;
        }
        length += 1;
    }
    0
}
/// Return the number of bytes the streaming MADT reader must copy for a
/// record's semantic validation. Type 7 has a variable-length UID string;
/// Types 6, 8 and 9 require their full 16-byte fixed records.
fn acpi_madt_physical_record_prefix_length(entry_type: u8, record_length: usize) -> Option<usize> {
    match entry_type {
        7 => Some(record_length),
        6 | 8 | 9 => Some(16),
        0 => Some(core::cmp::min(record_length, 8)),
        1 | 2 | 3 | 4 | 5 | 10 => Some(core::cmp::min(record_length, 12)),
        _ => None,
    }
}

/// Exhaustively verify the streaming reader's copy length for every entry
/// type and every possible one-byte record length.
fn acpi_madt_physical_prefix_domain_is_exhaustive() -> bool {
    let mut entry_type = 0u16;
    while entry_type <= u8::MAX as u16 {
        let mut length = 0u16;
        while length <= u8::MAX as u16 {
            let expected = match entry_type as u8 {
                0 => Some(core::cmp::min(length as usize, 8)),
                7 => Some(length as usize),
                6 | 8 | 9 => Some(16),
                1 | 2 | 3 | 4 | 5 | 10 => Some(core::cmp::min(length as usize, 12)),
                _ => None,
            };
            if acpi_madt_physical_record_prefix_length(entry_type as u8, length as usize)
                != expected
            {
                return false;
            }
            length += 1;
        }
        entry_type += 1;
    }
    true
}

fn acpi_madt_minimum_length(entry_type: u8) -> usize {
    match entry_type {
        0 => 8,  // Processor Local APIC
        1 => 12, // I/O APIC
        2 => 10, // Interrupt Source Override
        3 => 8,  // NMI Source
        4 => 6,  // Local APIC NMI
        5 => 12, // Local APIC Address Override
        6 => 16, // I/O SAPIC
        7 => 17, // Local SAPIC fixed fields plus NUL-terminated UID string
        8 => 16, // Platform Interrupt Sources
        9 => 16, // Processor Local x2APIC
        10 => 12, // Local x2APIC NMI
        _ => 2,  // Unknown records remain safely skippable.
    }
}

/// Exhaustively verify every MADT record type and every u8 length against an
/// independent ACPI record-size oracle. Unknown types retain the 2-byte header
/// minimum so forward-compatible records can be skipped without overruns.
fn acpi_madt_record_length_domain_is_exhaustive() -> bool {
    let mut entry_type = 0u16;
    while entry_type <= u8::MAX as u16 {
        let expected = match entry_type {
            0 => 8usize,
            1 => 12,
            2 => 10,
            3 => 8,
            4 => 6,
            5 => 12,
            6 => 16,
            7 => 17,
            8 => 16,
            9 => 16,
            10 => 12,
            _ => 2,
        };
        let mut length = 0u16;
        while length <= u8::MAX as u16 {
            if (acpi_madt_minimum_length(entry_type as u8) <= length as usize)
                != (expected <= length as usize)
            {
                return false;
            }
            length += 1;
        }
        entry_type += 1;
    }
    true
}

/// Exhaustively cross-check all 65,536 ACPI interrupt flag words. The oracle
/// decodes polarity, trigger mode and reserved bits independently.
fn acpi_madt_interrupt_flags_domain_is_exhaustive() -> bool {
    let mut raw = 0u32;
    while raw <= u16::MAX as u32 {
        let flags = raw as u16;
        let polarity = flags & 0b11;
        let trigger = (flags >> 2) & 0b11;
        let reserved = flags & !0x000F;
        let expected = reserved == 0 && polarity != 0b10 && trigger != 0b10;
        if acpi_madt_interrupt_flags_valid(flags) != expected {
            return false;
        }
        raw += 1;
    }
    true
}


impl<'a> AcpiMadtEntries<'a> {
    /// Validate the complete MADT record stream before exposing an iterator.
    /// Unknown record types are retained, but all records need a bounded,
    /// nonzero length and known record types must meet their fixed prefix size.
    pub fn new(bytes: &'a [u8]) -> Option<Self> {
        let header = parse_acpi_sdt(bytes)?;
        if header.signature != *b"APIC" || header.length < 44 {
            return None;
        }
        let end = header.length as usize;
        let mut offset = 44usize;
        while offset < end {
            let remaining = end.checked_sub(offset)?;
            if remaining < 2 {
                return None;
            }
            let entry_type = bytes[offset];
            let entry_length = bytes[offset + 1] as usize;
            if entry_length < acpi_madt_minimum_length(entry_type)
                || entry_length > remaining
                || !acpi_madt_record_flags_valid(
                    entry_type,
                    &bytes[offset..offset + entry_length],
                )
            {
                return None;
            }
            offset = offset.checked_add(entry_length)?;
        }
        if offset != end {
            return None;
        }
        Some(Self { bytes, offset: 44, end })
    }
}

impl<'a> Iterator for AcpiMadtEntries<'a> {
    type Item = AcpiMadtEntry<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.offset == self.end {
            return None;
        }
        let length = self.bytes[self.offset + 1] as usize;
        let next = self.offset + length;
        let record = &self.bytes[self.offset..next];
        self.offset = next;
        Some(AcpiMadtEntry { entry_type: record[0], record })
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let maximum = (self.end - self.offset) / 2;
        (0, Some(maximum))
    }
}

/// Fixed MADT header data plus its validated number of variable records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AcpiMadtInfo {
    /// Physical address of the local APIC MMIO page.
    pub local_apic_address: u64,
    /// ACPI MADT flags from the fixed header.
    pub flags: u32,
    /// Number of structurally valid variable-length records.
    pub entry_count: u32,
    /// Number of validated MADT type-1 I/O APIC descriptors.
    pub io_apic_count: u32,
    /// First validated I/O APIC descriptor, if one is present.
    ///
    /// The complete descriptor stream is validated, but this compact snapshot
    /// retains only its first entry; it does not imply that every controller
    /// has been probed or initialized.
    pub first_io_apic: Option<AcpiMadtIoApicInfo>,
}

/// Add one already-validated I/O APIC descriptor to the compact MADT snapshot.
fn acpi_madt_io_apic_metadata_add(
    count: &mut u32,
    first: &mut Option<AcpiMadtIoApicInfo>,
    descriptor: AcpiMadtIoApicInfo,
) -> bool {
    let Some(next_count) = count.checked_add(1) else {
        return false;
    };
    if first.is_none() {
        *first = Some(descriptor);
    }
    *count = next_count;
    true
}

/// Validate a MADT and account for its local-APIC address override, if present.
/// No APIC register or firmware physical address is dereferenced here.
pub fn parse_acpi_madt(bytes: &[u8]) -> Option<AcpiMadtInfo> {
    // Validate the SDT checksum and complete record stream once. The iterator
    // is Copy so the identity checks and final metadata pass share these
    // immutable, already-validated bounds without repeating whole-table scans.
    let entries = AcpiMadtEntries::new(bytes)?;
    if acpi_madt_processor_topology_validated(entries)? != true
        || acpi_madt_routing_unique_validated(entries)? != true
    {
        return None;
    }
    let mut local_apic_address = u32::from_le_bytes([
        bytes[36], bytes[37], bytes[38], bytes[39],
    ]) as u64;
    let flags = u32::from_le_bytes([bytes[40], bytes[41], bytes[42], bytes[43]]);
    if !acpi_madt_fixed_flags_valid(flags) {
        return None;
    }
    let mut entry_count = 0u32;
    let mut io_apic_count = 0u32;
    let mut first_io_apic = None;
    let mut address_override_seen = false;
    for entry in entries {
        entry_count = entry_count.checked_add(1)?;
        if let Some(descriptor) = entry.io_apic_info() {
            if !acpi_madt_io_apic_metadata_add(
                &mut io_apic_count,
                &mut first_io_apic,
                descriptor,
            ) {
                return None;
            }
        }
        if entry.entry_type == 5 {
            if address_override_seen {
                return None;
            }
            address_override_seen = true;
            let address = u64::from_le_bytes([
                entry.record[4], entry.record[5], entry.record[6], entry.record[7],
                entry.record[8], entry.record[9], entry.record[10], entry.record[11],
            ]);
            if !apic_mmio_address_valid(address) {
                return None;
            }
            local_apic_address = address;
        }
    }
    if !apic_mmio_address_valid(local_apic_address) {
        return None;
    }
    Some(AcpiMadtInfo { local_apic_address, flags, entry_count, io_apic_count, first_io_apic })
}

/// Reject ambiguous I/O APIC identities and duplicate interrupt-source overrides.
///
/// I/O APIC IDs and MMIO bases identify physical controllers; each must be
/// unique. An interrupt-source override is keyed by its bus/source pair, so
/// duplicate keys would make interrupt routing dependent on record order.
pub fn acpi_madt_routing_unique(bytes: &[u8]) -> Option<bool> {
    acpi_madt_routing_unique_validated(AcpiMadtEntries::new(bytes)?)
}

/// Compare routing identities using a previously validated MADT stream.
fn acpi_madt_routing_unique_validated(entries: AcpiMadtEntries<'_>) -> Option<bool> {
    // The complete table is validated once by AcpiMadtEntries::new. Start each
    // comparison after the current record without revalidating the table.
    let bytes = entries.bytes;
    let end = entries.end;
    for first in entries {
        let first_io = first.io_apic_info();
        let first_override = first.interrupt_source_override();
        if first_io.is_none() && first_override.is_none() { continue; }
        let first_offset = (first.record.as_ptr() as usize)
            .checked_sub(bytes.as_ptr() as usize)?;
        let second_offset = first_offset.checked_add(first.record.len())?;
        if second_offset > end {
            return None;
        }
        let second_entries = AcpiMadtEntries {
            bytes,
            offset: second_offset,
            end,
        };
        for second in second_entries {
            if let (Some(a), Some(b)) = (first_io, second.io_apic_info()) {
                if a.id == b.id || a.physical_address == b.physical_address || a.global_system_interrupt_base == b.global_system_interrupt_base { return Some(false); }
            }
            if let (Some(a), Some(b)) = (first_override, second.interrupt_source_override()) {
                if a.bus == b.bus && a.source == b.source { return Some(false); }
            }
        }
    }
    Some(true)
}

/// Processor UIDs are global firmware identities. Hardware IDs are compared
/// only within their own namespace: Local SAPIC IDs are not APIC/x2APIC IDs.
const fn acpi_madt_processor_identities_conflict(
    first: AcpiMadtProcessorInfo,
    second: AcpiMadtProcessorInfo,
) -> bool {
    first.processor_uid == second.processor_uid
        || (first.is_sapic == second.is_sapic && first.apic_id == second.apic_id)
}

/// Validate processor identities across Local APIC, Local SAPIC and x2APIC MADT records.
///
/// The check is allocation-free and deliberately includes disabled and
/// online-capable records: firmware identity collisions are structural errors,
/// not something to resolve later based on the current enabled state.
/// Returns None for a malformed MADT and Some(false) for duplicate identities.
pub fn acpi_madt_processor_topology_valid(bytes: &[u8]) -> Option<bool> {
    acpi_madt_processor_topology_validated(AcpiMadtEntries::new(bytes)?)
}

/// Compare processor identities using a previously validated MADT stream.
fn acpi_madt_processor_topology_validated(entries: AcpiMadtEntries<'_>) -> Option<bool> {
    // The complete table is validated once by AcpiMadtEntries::new. Rewind
    // each inner scan directly after the current record without revalidation.
    let bytes = entries.bytes;
    let end = entries.end;
    for first in entries {
        let first_cpu = match first.processor_info() {
            Some(cpu) => cpu,
            None => continue,
        };
        let first_offset = (first.record.as_ptr() as usize)
            .checked_sub(bytes.as_ptr() as usize)?;
        let second_offset = first_offset.checked_add(first.record.len())?;
        if second_offset > end {
            return None;
        }
        let second_entries = AcpiMadtEntries {
            bytes,
            offset: second_offset,
            end,
        };
        for second in second_entries {
            if let Some(second_cpu) = second.processor_info() {
                if acpi_madt_processor_identities_conflict(first_cpu, second_cpu) {
                    return Some(false);
                }
            }
        }
    }
    Some(true)
}

/// Validate an ACPI RSDP, retaining the compact Option API for fixture callers.
pub fn parse_acpi_rsdp(bytes: &[u8]) -> Option<AcpiRsdpInfo> {
    parse_acpi_rsdp_checked(bytes).ok()
}

#[derive(Clone, Copy, Debug)]
pub struct BootInfoSummary {
    pub total_size: u32,
    pub tag_count: u32,
    pub memory_map_entries: u32,
    pub modules: u32,
    pub has_framebuffer: bool,
    pub acpi_rsdp: Option<AcpiRsdpInfo>,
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
    InvalidModuleRange,
    MissingEndTag,
    InvalidAcpiRsdp,
    InvalidAcpiRsdpSignature,
    InvalidAcpiRsdpChecksum,
    InvalidAcpiRsdpLength,
    InvalidAcpiRsdpRootPointer,
}

/// Validate tag bounds and known tag minimum sizes before any subsystem consumes them.
/// The bootloader-provided block must remain identity-mapped during this early call.

/// Run bounded parser checks against aligned synthetic Multiboot2 blocks.
///
/// The fixtures live on the current kernel stack, so this also exercises the
/// same 32-bit pointer conversion and unaligned field reads used at boot.
pub fn self_test_failure_code() -> u32 {
    let sapic_uid_failure = acpi_madt_sapic_uid_string_domain_is_exact();
    if sapic_uid_failure != 0 { return 0x0001_0000 | sapic_uid_failure; }
    if !acpi_madt_physical_prefix_domain_is_exhaustive() { return 119; }
    if !memory_map_layout_domain_is_exhaustive() { return 99; }
    if !acpi_rsdp_revision_domain_is_exhaustive() { return 114; }
    if !acpi_root_table_revision_domain_is_exact() { return 112; }
    if !acpi_root_pointer_signature_domain_is_exact() { return 113; }
    if !acpi_memory_range_overlap_domain_is_exhaustive() { return 110; }
    if !memory_map_entry_domain_is_exhaustive() { return 100; }
    if !framebuffer_tag_layout_domain_is_exhaustive() { return 101; }
    if !acpi_madt_record_length_domain_is_exhaustive() { return 102; }
    if !acpi_madt_fixed_flags_domain_is_exhaustive() { return 107; }
    if !acpi_madt_processor_flags_domain_is_exhaustive() { return 108; }
    if !apic_mmio_alignment_domain_is_exhaustive() { return 106; }
    if !acpi_madt_interrupt_flags_domain_is_exhaustive() { return 103; }
    if !acpi_madt_interrupt_source_override_domain_is_exhaustive() { return 109; }
    if !acpi_madt_platform_interrupt_source_domain_is_exhaustive() { return 123; }
    if !acpi_root_entry_target_contract_valid() { return 104; }
    if !acpi_root_madt_signature_contract_valid() { return 105; }
    // ACPI 1.0 and 2.0+ RSDP fixtures validate both checksum domains and
    // reject malformed extended lengths before any firmware address is used.
    let mut legacy_rsdp = [0u8; 20];
    legacy_rsdp[..8].copy_from_slice(b"RSD PTR ");
    legacy_rsdp[15] = 0;
    legacy_rsdp[16..20].copy_from_slice(&0x1000u32.to_le_bytes());
    legacy_rsdp[8] = 0u8.wrapping_sub(legacy_rsdp.iter().fold(0u8, |s, b| s.wrapping_add(*b)));
    if !matches!(parse_acpi_rsdp(&legacy_rsdp), Some(info) if info.revision == 0 && info.rsdt_address == 0x1000 && info.xsdt_address.is_none() && info.length == 20) { return 23; }
    // Revision 1 is reserved by ACPI and must not enter the legacy RSDP path.
    let mut reserved_revision_rsdp = legacy_rsdp;
    reserved_revision_rsdp[15] = 1;
    reserved_revision_rsdp[8] = 0;
    reserved_revision_rsdp[8] = 0u8.wrapping_sub(reserved_revision_rsdp.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    if !matches!(parse_acpi_rsdp_checked(&reserved_revision_rsdp), Err(BootInfoError::InvalidAcpiRsdp)) { return 115; }
    let mut extended_rsdp = [0u8; 36];
    extended_rsdp[..8].copy_from_slice(b"RSD PTR ");
    extended_rsdp[15] = 2;
    extended_rsdp[16..20].copy_from_slice(&0x1000u32.to_le_bytes());
    extended_rsdp[20..24].copy_from_slice(&36u32.to_le_bytes());
    extended_rsdp[24..32].copy_from_slice(&0x2000u64.to_le_bytes());
    extended_rsdp[8] = 0u8.wrapping_sub(extended_rsdp[..20].iter().fold(0u8, |s, b| s.wrapping_add(*b)));
    extended_rsdp[32] = 0u8.wrapping_sub(extended_rsdp.iter().fold(0u8, |s, b| s.wrapping_add(*b)));
    if !matches!(parse_acpi_rsdp(&extended_rsdp), Some(info) if info.revision == 2 && info.rsdt_address == 0x1000 && info.xsdt_address == Some(0x2000) && info.length == 36) { return 24; }
    // Future extended revisions retain the revision-2+ length/checksum layout.
    let mut future_revision_rsdp = extended_rsdp;
    future_revision_rsdp[15] = 3;
    future_revision_rsdp[8] = 0;
    future_revision_rsdp[8] = 0u8.wrapping_sub(future_revision_rsdp[..20].iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    future_revision_rsdp[32] = 0;
    future_revision_rsdp[32] = 0u8.wrapping_sub(future_revision_rsdp.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    if !matches!(parse_acpi_rsdp(&future_revision_rsdp), Some(info) if info.revision == 3 && info.xsdt_address == Some(0x2000)) { return 116; }
    let mut bad_checksum = extended_rsdp;
    bad_checksum[32] ^= 1;
    if parse_acpi_rsdp(&bad_checksum).is_some() { return 25; }
    let mut bad_length = extended_rsdp;
    bad_length[20..24].copy_from_slice(&35u32.to_le_bytes());
    if parse_acpi_rsdp(&bad_length).is_some() { return 26; }
    // Reserved bytes must stay zero independently of checksum validity.
    let mut nonzero_reserved = extended_rsdp;
    nonzero_reserved[33] = 1;
    nonzero_reserved[32] = 0;
    nonzero_reserved[32] = 0u8.wrapping_sub(nonzero_reserved.iter().fold(0u8, |s, b| s.wrapping_add(*b)));
    if parse_acpi_rsdp(&nonzero_reserved).is_some() { return 31; }
    // ACPI 2.0+ may provide only one root-table pointer. Accept XSDT-only
    // and RSDT-only systems, but reject an RSDP with neither usable pointer.
    let mut xsdt_only = extended_rsdp;
    xsdt_only[16..20].fill(0);
    xsdt_only[8] = 0;
    xsdt_only[8] = 0u8.wrapping_sub(xsdt_only[..20].iter().fold(0u8, |s, b| s.wrapping_add(*b)));
    xsdt_only[32] = 0;
    xsdt_only[32] = 0u8.wrapping_sub(xsdt_only.iter().fold(0u8, |s, b| s.wrapping_add(*b)));
    if !matches!(parse_acpi_rsdp(&xsdt_only), Some(info) if info.rsdt_address == 0 && info.xsdt_address == Some(0x2000)) { return 27; }
    let mut no_root = xsdt_only;
    no_root[24..32].fill(0);
    no_root[8] = 0;
    no_root[8] = 0u8.wrapping_sub(no_root[..20].iter().fold(0u8, |s, b| s.wrapping_add(*b)));
    no_root[32] = 0;
    no_root[32] = 0u8.wrapping_sub(no_root.iter().fold(0u8, |s, b| s.wrapping_add(*b)));
    if parse_acpi_rsdp(&no_root).is_some() { return 28; }

    // RSDP root-table fields carry physical addresses. Do not reject them
    // solely because their low address bits are nonzero; table access will
    // validate the actual mapped range and table header before dereferencing.
    let mut unaligned_rsdt = extended_rsdp;
    unaligned_rsdt[16..20].copy_from_slice(&0x1001u32.to_le_bytes());
    unaligned_rsdt[8] = 0;
    unaligned_rsdt[8] = 0u8.wrapping_sub(unaligned_rsdt[..20].iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    unaligned_rsdt[32] = 0;
    unaligned_rsdt[32] = 0u8.wrapping_sub(unaligned_rsdt.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    if !matches!(parse_acpi_rsdp(&unaligned_rsdt), Some(info) if info.rsdt_address == 0x1001 && info.xsdt_address == Some(0x2000)) { return 29; }

    let mut unaligned_xsdt = xsdt_only;
    unaligned_xsdt[24..32].copy_from_slice(&0x2001u64.to_le_bytes());
    unaligned_xsdt[8] = 0;
    unaligned_xsdt[8] = 0u8.wrapping_sub(unaligned_xsdt[..20].iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    unaligned_xsdt[32] = 0;
    unaligned_xsdt[32] = 0u8.wrapping_sub(unaligned_xsdt.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    if !matches!(parse_acpi_rsdp(&unaligned_xsdt), Some(info) if info.rsdt_address == 0 && info.xsdt_address == Some(0x2001)) { return 30; }

    // Root-table parsing validates the standard SDT header, bounded length,
    // checksum, entry stride and non-null entries without dereferencing addresses.
    let mut rsdt = [0u8; 44];
    rsdt[..4].copy_from_slice(b"RSDT");
    rsdt[4..8].copy_from_slice(&44u32.to_le_bytes());
    rsdt[8] = 1;
    rsdt[36..40].copy_from_slice(&0x1000u32.to_le_bytes());
    rsdt[40..44].copy_from_slice(&0x2001u32.to_le_bytes());
    rsdt[9] = 0u8.wrapping_sub(rsdt.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    if !matches!(parse_acpi_root_table(&rsdt), Some(info) if info.signature == *b"RSDT" && info.revision == 1 && info.length == 44 && info.entry_count == 2 && info.entry_width == 4) { return 31; }
    if acpi_root_table_entry(&rsdt, 0) != Some(0x1000)
        || acpi_root_table_entry(&rsdt, 1) != Some(0x2001)
        || acpi_root_table_entry(&rsdt, 2).is_some()
        || acpi_root_table_entry(&rsdt, u32::MAX).is_some()
    { return 32; }

    let mut xsdt = [0u8; 52];
    xsdt[..4].copy_from_slice(b"XSDT");
    xsdt[4..8].copy_from_slice(&52u32.to_le_bytes());
    xsdt[8] = 1;
    xsdt[36..44].copy_from_slice(&0x1_0000_1000u64.to_le_bytes());
    xsdt[44..52].copy_from_slice(&0x2001u64.to_le_bytes());
    xsdt[9] = 0u8.wrapping_sub(xsdt.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    if !matches!(parse_acpi_root_table(&xsdt), Some(info) if info.signature == *b"XSDT" && info.revision == 1 && info.entry_count == 2 && info.entry_width == 8) { return 33; }
    if acpi_root_table_entry(&xsdt, 0) != Some(0x1_0000_1000)
        || acpi_root_table_entry(&xsdt, 1) != Some(0x2001)
        || acpi_root_table_entry(&xsdt, u32::MAX).is_some()
    { return 34; }

    // Root-table revision is fixed at 1 for both RSDT and XSDT; recompute
    // checksums so these cases reach the revision validator itself.
    let mut bad_rsdt_revision = rsdt;
    bad_rsdt_revision[8] = 2;
    bad_rsdt_revision[9] = 0;
    bad_rsdt_revision[9] = 0u8.wrapping_sub(bad_rsdt_revision.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    if parse_acpi_root_table(&bad_rsdt_revision).is_some()
        || acpi_root_table_entry(&bad_rsdt_revision, 0).is_some() { return 93; }
    let mut bad_xsdt_revision = xsdt;
    bad_xsdt_revision[8] = 2;
    bad_xsdt_revision[9] = 0;
    bad_xsdt_revision[9] = 0u8.wrapping_sub(bad_xsdt_revision.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    if parse_acpi_root_table(&bad_xsdt_revision).is_some()
        || acpi_root_table_entry(&bad_xsdt_revision, 0).is_some() { return 94; }

    // XSDT entries use an eight-byte stride; reject a checksum-correct
    // table whose payload ends with a partial physical-address field.
    let mut malformed_xsdt_stride = xsdt;
    malformed_xsdt_stride[4..8].copy_from_slice(&45u32.to_le_bytes());
    malformed_xsdt_stride[9] = 0;
    malformed_xsdt_stride[9] = 0u8.wrapping_sub(
        malformed_xsdt_stride[..45].iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
    );
    if parse_acpi_root_table(&malformed_xsdt_stride).is_some()
        || acpi_root_table_entry(&malformed_xsdt_stride, 0).is_some() { return 91; }

    // A checksum-correct XSDT with a null physical entry is malformed even
    // when the requested index would otherwise be within the declared table.
    let mut null_xsdt_entry = xsdt;
    null_xsdt_entry[44..52].fill(0);
    null_xsdt_entry[9] = 0;
    null_xsdt_entry[9] = 0u8.wrapping_sub(
        null_xsdt_entry.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
    );
    if parse_acpi_root_table(&null_xsdt_entry).is_some()
        || acpi_root_table_entry(&null_xsdt_entry, 1).is_some() { return 92; }

    let mut bad_sdt_checksum = rsdt;
    bad_sdt_checksum[40] ^= 1;
    if parse_acpi_root_table(&bad_sdt_checksum).is_some() { return 35; }
    let mut bad_sdt_length = rsdt;
    bad_sdt_length[4..8].copy_from_slice(&43u32.to_le_bytes());
    bad_sdt_length[9] = 0;
    bad_sdt_length[9] = 0u8.wrapping_sub(bad_sdt_length[..43].iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    if parse_acpi_root_table(&bad_sdt_length).is_some() { return 36; }
    let mut zero_root_entry = rsdt;
    zero_root_entry[36..40].fill(0);
    zero_root_entry[9] = 0;
    zero_root_entry[9] = 0u8.wrapping_sub(zero_root_entry.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    if parse_acpi_root_table(&zero_root_entry).is_some() { return 37; }
    let mut unknown_root_signature = rsdt;
    unknown_root_signature[..4].copy_from_slice(b"FACP");
    unknown_root_signature[9] = 0;
    unknown_root_signature[9] = 0u8.wrapping_sub(unknown_root_signature.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    if parse_acpi_root_table(&unknown_root_signature).is_some() { return 38; }
    if parse_acpi_root_table(&rsdt[..35]).is_some() { return 39; }

    // Generic ACPI SDT validation accepts non-root tables while retaining
    // strict header bounds and checksum validation.
    let mut facp = [0u8; 36];
    facp[..4].copy_from_slice(b"FACP");
    facp[4..8].copy_from_slice(&36u32.to_le_bytes());
    facp[8] = 6;
    facp[10..16].copy_from_slice(b"OPENAI");
    facp[16..24].copy_from_slice(b"LIONFACP");
    facp[9] = 0u8.wrapping_sub(facp.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    if !matches!(parse_acpi_sdt(&facp), Some(info) if info.signature == *b"FACP" && info.revision == 6 && info.length == 36 && info.oem_id == *b"OPENAI" && info.oem_table_id == *b"LIONFACP") { return 40; }
    let mut short_sdt = facp;
    short_sdt[4..8].copy_from_slice(&35u32.to_le_bytes());
    short_sdt[9] = 0;
    short_sdt[9] = 0u8.wrapping_sub(short_sdt[..35].iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    if parse_acpi_sdt(&short_sdt).is_some() { return 41; }
    let mut truncated_sdt = facp;
    truncated_sdt[4..8].copy_from_slice(&37u32.to_le_bytes());
    truncated_sdt[9] = 0;
    truncated_sdt[9] = 0u8.wrapping_sub(truncated_sdt.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    if parse_acpi_sdt(&truncated_sdt).is_some() { return 42; }
    let mut corrupt_sdt = facp;
    corrupt_sdt[35] ^= 1;
    if parse_acpi_sdt(&corrupt_sdt).is_some() { return 43; }
    if parse_acpi_sdt(&facp[..35]).is_some() { return 44; }

    // MADT parsing validates the entire variable record stream before
    // iteration, preserves unknown records, and applies one address override.
    let mut madt = [0u8; 64];
    madt[..4].copy_from_slice(b"APIC");
    madt[4..8].copy_from_slice(&64u32.to_le_bytes());
    madt[36..40].copy_from_slice(&0xFEE0_0000u32.to_le_bytes());
    madt[40..44].copy_from_slice(&1u32.to_le_bytes());
    madt[44..52].copy_from_slice(&[0, 8, 7, 2, 1, 0, 0, 0]);
    // Encode the I/O APIC MMIO base explicitly as little-endian 0xFEC00000.
    madt[52..56].copy_from_slice(&[1, 12, 3, 0]);
    madt[56..60].copy_from_slice(&0xFEC0_0000u32.to_le_bytes());
    madt[60..64].copy_from_slice(&0u32.to_le_bytes());
    madt[9] = 0u8.wrapping_sub(madt.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    if !matches!(parse_acpi_madt(&madt), Some(info)
        if info.local_apic_address == 0xFEE0_0000
            && info.flags == 1
            && info.entry_count == 2
            && info.io_apic_count == 1
            && info.first_io_apic == Some(AcpiMadtIoApicInfo {
                id: 3,
                physical_address: 0xFEC0_0000,
                global_system_interrupt_base: 0,
            }))
    { return 45; }
    // Duplicate I/O APIC descriptors are ambiguous even when individually valid.
    let mut duplicate_io_apic = [0u8; 76];
    duplicate_io_apic[..64].copy_from_slice(&madt);
    duplicate_io_apic[4..8].copy_from_slice(&76u32.to_le_bytes());
    duplicate_io_apic[64..76].copy_from_slice(&madt[52..64]);
    duplicate_io_apic[9] = 0;
    duplicate_io_apic[9] = 0u8.wrapping_sub(
        duplicate_io_apic.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
    );
    if acpi_madt_routing_unique(&duplicate_io_apic) != Some(false)
        || parse_acpi_madt(&duplicate_io_apic).is_some() { return 79; }
    // Distinct controllers are retained as a count plus the first descriptor,
    // without allocating a variable-length topology array during early boot.
    let mut multiple_io_apic = duplicate_io_apic;
    // Write the complete 12-byte MADT type-1 record: type, length, ID,
    // reserved byte, little-endian MMIO address, then little-endian GSI base.
    multiple_io_apic[64..76].copy_from_slice(&[
        1, 12, 4, 0, 0x00, 0x10, 0xC0, 0xFE, 24, 0, 0, 0,
    ]);
    multiple_io_apic[9] = 0;
    multiple_io_apic[9] = 0u8.wrapping_sub(
        multiple_io_apic.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
    );
    if !matches!(parse_acpi_madt(&multiple_io_apic), Some(info)
        if info.io_apic_count == 2
            && info.first_io_apic == Some(AcpiMadtIoApicInfo {
                id: 3,
                physical_address: 0xFEC0_0000,
                global_system_interrupt_base: 0,
            }))
    { return 122; }
    // Exercise each I/O APIC uniqueness key independently: controller ID,
    // physical MMIO base, and the first GSI handled by the controller.
    let mut duplicate_io_id = duplicate_io_apic;
    duplicate_io_id[68..72].copy_from_slice(&0xFEC0_1000u32.to_le_bytes());
    duplicate_io_id[72..76].copy_from_slice(&24u32.to_le_bytes());
    duplicate_io_id[9] = 0;
    duplicate_io_id[9] = 0u8.wrapping_sub(
        duplicate_io_id.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
    );
    if acpi_madt_routing_unique(&duplicate_io_id) != Some(false)
        || parse_acpi_madt(&duplicate_io_id).is_some() { return 82; }

    let mut duplicate_io_mmio = duplicate_io_apic;
    duplicate_io_mmio[66] = 4;
    duplicate_io_mmio[72..76].copy_from_slice(&24u32.to_le_bytes());
    duplicate_io_mmio[9] = 0;
    duplicate_io_mmio[9] = 0u8.wrapping_sub(
        duplicate_io_mmio.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
    );
    if acpi_madt_routing_unique(&duplicate_io_mmio) != Some(false)
        || parse_acpi_madt(&duplicate_io_mmio).is_some() { return 83; }

    let mut duplicate_io_gsi = duplicate_io_apic;
    duplicate_io_gsi[66] = 4;
    duplicate_io_gsi[68..72].copy_from_slice(&0xFEC0_1000u32.to_le_bytes());
    duplicate_io_gsi[9] = 0;
    duplicate_io_gsi[9] = 0u8.wrapping_sub(
        duplicate_io_gsi.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
    );
    if acpi_madt_routing_unique(&duplicate_io_gsi) != Some(false)
        || parse_acpi_madt(&duplicate_io_gsi).is_some() { return 84; }


    // Only MADT Flags bit 0 (PCAT_COMPAT) is defined; reserved bits fail closed.
    let mut reserved_madt_flags = madt;
    reserved_madt_flags[40..44].copy_from_slice(&2u32.to_le_bytes());
    reserved_madt_flags[9] = 0;
    reserved_madt_flags[9] = 0u8.wrapping_sub(
        reserved_madt_flags.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
    );
    if parse_acpi_madt(&reserved_madt_flags).is_some() { return 75; }
    // Processor flags define only Enabled (bit 0) and Online Capable (bit 1).
    let mut reserved_legacy_cpu_flags = madt;
    reserved_legacy_cpu_flags[48..52].copy_from_slice(&4u32.to_le_bytes());
    reserved_legacy_cpu_flags[9] = 0;
    reserved_legacy_cpu_flags[9] = 0u8.wrapping_sub(
        reserved_legacy_cpu_flags.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
    );
    if AcpiMadtEntries::new(&reserved_legacy_cpu_flags).is_some()
        || parse_acpi_madt(&reserved_legacy_cpu_flags).is_some()
        || acpi_madt_processor_topology_valid(&reserved_legacy_cpu_flags).is_some() { return 76; }
    // Enabled and Online Capable cannot both be set: Online Capable is
    // reserved for a processor already marked Enabled.
    let mut contradictory_legacy_cpu_flags = madt;
    contradictory_legacy_cpu_flags[48..52].copy_from_slice(&3u32.to_le_bytes());
    contradictory_legacy_cpu_flags[9] = 0;
    contradictory_legacy_cpu_flags[9] = 0u8.wrapping_sub(
        contradictory_legacy_cpu_flags.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
    );
    if AcpiMadtEntries::new(&contradictory_legacy_cpu_flags).is_some()
        || parse_acpi_madt(&contradictory_legacy_cpu_flags).is_some() { return 90; }
    let mut unaligned_base_madt = madt;
    unaligned_base_madt[36] |= 1;
    unaligned_base_madt[9] = 0;
    unaligned_base_madt[9] = 0u8.wrapping_sub(unaligned_base_madt.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    if parse_acpi_madt(&unaligned_base_madt).is_some() { return 67; }
    let mut entries = match AcpiMadtEntries::new(&madt) { Some(value) => value, None => return 46 };
    if !matches!(entries.next(), Some(entry) if entry.entry_type == 0 && entry.record.len() == 8
        && matches!(entry.processor_info(), Some(cpu) if cpu.processor_uid == 7 && cpu.apic_id == 2 && cpu.flags == 1 && cpu.is_enabled() && !cpu.is_online_capable() && !cpu.is_x2apic)) { return 47; }
    let io_apic_entry = match entries.next() { Some(entry) if entry.entry_type == 1 => entry, _ => return 48 };
    let io_apic = match io_apic_entry.io_apic_info() { Some(info) => info, None => return 72 };
    if io_apic.id != 3 || io_apic.physical_address != 0xFEC0_0000
        || io_apic.global_system_interrupt_base != 0 { return 73; }
    if entries.next().is_some() { return 74; }
    // I/O APIC records are rejected when their reserved byte is nonzero or
    // their physical MMIO base is zero/unaligned; no MMIO access is attempted.
    for (record_offset, field_offset, value) in [(52usize, 3usize, 1u8), (52, 4, 1)] {
        let mut invalid_io_apic = madt;
        invalid_io_apic[record_offset + field_offset] = value;
        invalid_io_apic[9] = 0;
        invalid_io_apic[9] = 0u8.wrapping_sub(invalid_io_apic.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
        if AcpiMadtEntries::new(&invalid_io_apic).is_some() || parse_acpi_madt(&invalid_io_apic).is_some() { return 70; }
    }
    let fabricated_io_apic = AcpiMadtEntry { entry_type: 1, record: &[1, 12, 3, 0, 0, 0] };
    if fabricated_io_apic.io_apic_info().is_some() { return 71; }
    // I/O SAPIC records include a reserved byte and a 64-bit MMIO base.
    let mut io_sapic_madt = [0u8; 60];
    io_sapic_madt[..4].copy_from_slice(b"APIC");
    io_sapic_madt[4..8].copy_from_slice(&60u32.to_le_bytes());
    io_sapic_madt[36..40].copy_from_slice(&0xFEE0_0000u32.to_le_bytes());
    io_sapic_madt[44..60].copy_from_slice(&[
        6, 16, 4, 0, 0x20, 0, 0, 0, 0x00, 0x10, 0xC0, 0xFE, 0, 0, 0, 0,
    ]);
    io_sapic_madt[9] = 0u8.wrapping_sub(
        io_sapic_madt.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
    );
    if !matches!(parse_acpi_madt(&io_sapic_madt), Some(info) if info.entry_count == 1) {
        return 86;
    }
    for (offset, value) in [(47usize, 1u8), (52, 1)] {
        let mut invalid_io_sapic = io_sapic_madt;
        invalid_io_sapic[offset] = value;
        invalid_io_sapic[9] = 0;
        invalid_io_sapic[9] = 0u8.wrapping_sub(
            invalid_io_sapic.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
        );
        if AcpiMadtEntries::new(&invalid_io_sapic).is_some()
            || parse_acpi_madt(&invalid_io_sapic).is_some()
        {
            return 87;
        }
    }
    // Platform Interrupt Source records carry both MPS INTI flags and a
    // separate one-bit CPEI override field. Validate both plus the type enum.
    let mut platform_interrupt_madt = [0u8; 60];
    platform_interrupt_madt[..4].copy_from_slice(b"APIC");
    platform_interrupt_madt[4..8].copy_from_slice(&60u32.to_le_bytes());
    platform_interrupt_madt[36..40].copy_from_slice(&0xFEE0_0000u32.to_le_bytes());
    platform_interrupt_madt[44..60].copy_from_slice(&[
        8, 16, 0, 0, 1, 2, 0, 0, 0x20, 0, 0, 0, 1, 0, 0, 0,
    ]);
    platform_interrupt_madt[9] = 0u8.wrapping_sub(
        platform_interrupt_madt.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
    );
    if !matches!(parse_acpi_madt(&platform_interrupt_madt), Some(info) if info.entry_count == 1) {
        return 88;
    }
    for (record_offset, field_offset, value) in [
        (46usize, 0usize, 2u8), // reserved MPS polarity encoding
        (48, 0, 4),              // reserved interrupt type
        (56, 1, 0),              // CPEI reserved bit
    ] {
        let mut invalid_platform_interrupt = platform_interrupt_madt;
        invalid_platform_interrupt[record_offset + field_offset] = value;
        if record_offset == 56 {
            invalid_platform_interrupt[56..60].copy_from_slice(&2u32.to_le_bytes());
        }
        invalid_platform_interrupt[9] = 0;
        invalid_platform_interrupt[9] = 0u8.wrapping_sub(
            invalid_platform_interrupt.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
        );
        if AcpiMadtEntries::new(&invalid_platform_interrupt).is_some()
            || parse_acpi_madt(&invalid_platform_interrupt).is_some()
        {
            return 89;
        }
    }

    // Local SAPIC records share Local APIC flag semantics and carry a
    // NUL-terminated ASCII processor UID string after their fixed fields.
    let mut local_sapic_madt = [0u8; 65];
    local_sapic_madt[..4].copy_from_slice(b"APIC");
    local_sapic_madt[4..8].copy_from_slice(&65u32.to_le_bytes());
    local_sapic_madt[36..40].copy_from_slice(&0xFEE0_0000u32.to_le_bytes());
    local_sapic_madt[44..65].copy_from_slice(&[
        7, 21, 1, 2, 3, 0, 0, 0, 1, 0, 0, 0, 0x42, 0, 0, 0,
        b'C', b'P', b'U', b'A', 0,
    ]);
    local_sapic_madt[9] = 0u8.wrapping_sub(
        local_sapic_madt.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
    );
    if !matches!(parse_acpi_madt(&local_sapic_madt), Some(info) if info.entry_count == 1) {
        return 92;
    }
    if !matches!(AcpiMadtEntries::new(&local_sapic_madt).and_then(|mut entries| entries.next()).and_then(|entry| entry.processor_info()),
        Some(info) if info.processor_uid == 0x42 && info.apic_id == 0x0203 && info.is_sapic && !info.is_x2apic)
    {
        return 104;
    }
    // Local SAPIC topology must reject duplicate processor UIDs and duplicate
    // (SAPIC ID, SAPIC EID) pairs, even when the numeric UID differs.
    let mut duplicate_sapic_uid = [0u8; 86];
    duplicate_sapic_uid[..44].copy_from_slice(&local_sapic_madt[..44]);
    duplicate_sapic_uid[4..8].copy_from_slice(&86u32.to_le_bytes());
    duplicate_sapic_uid[44..65].copy_from_slice(&local_sapic_madt[44..65]);
    duplicate_sapic_uid[65..86].copy_from_slice(&local_sapic_madt[44..65]);
    duplicate_sapic_uid[9] = 0;
    duplicate_sapic_uid[9] = 0u8.wrapping_sub(
        duplicate_sapic_uid.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
    );
    if acpi_madt_processor_topology_valid(&duplicate_sapic_uid) != Some(false)
        || parse_acpi_madt(&duplicate_sapic_uid).is_some()
    {
        return 105;
    }
    let mut duplicate_sapic_id = duplicate_sapic_uid;
    duplicate_sapic_id[67] = 2; // distinct legacy ACPI Processor ID
    duplicate_sapic_id[77..81].copy_from_slice(&0x43u32.to_le_bytes());
    duplicate_sapic_id[9] = 0;
    duplicate_sapic_id[9] = 0u8.wrapping_sub(
        duplicate_sapic_id.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
    );
    if acpi_madt_processor_topology_valid(&duplicate_sapic_id) != Some(false)
        || parse_acpi_madt(&duplicate_sapic_id).is_some()
    {
        return 106;
    }
    // The legacy ACPI Processor ID is not the numeric Processor UID. Two
    // Local SAPIC records may share that legacy byte while carrying distinct
    // numeric UIDs and distinct (SAPIC ID, EID) hardware identities.
    let mut same_legacy_id_distinct_uid = duplicate_sapic_id;
    same_legacy_id_distinct_uid[67] = 1;
    same_legacy_id_distinct_uid[68] = 4;
    // Keep the synthetic SDT valid after changing its record bytes.
    same_legacy_id_distinct_uid[9] = 0;
    same_legacy_id_distinct_uid[9] = 0u8.wrapping_sub(
        same_legacy_id_distinct_uid.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
    );
    if same_legacy_id_distinct_uid.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)) != 0 {
        return 121;
    }
    if acpi_madt_processor_topology_valid(&same_legacy_id_distinct_uid) != Some(true)
        || parse_acpi_madt(&same_legacy_id_distinct_uid).is_none()
    {
        return 120;
    }
    // A Local SAPIC (ID,EID) pair belongs to a distinct hardware-ID
    // namespace and must not collide with a numerically equal Local APIC ID.
    // Use x2APIC because the SAPIC (ID,EID) pair is 0x0203,
    // which cannot be represented by the 8-bit Local APIC ID field.
    // Keep the processor UID distinct so only the hardware-ID namespace
    // collision is under test.
    let mut sapic_and_apic = [0u8; 81];
    sapic_and_apic[..44].copy_from_slice(&local_sapic_madt[..44]);
    sapic_and_apic[4..8].copy_from_slice(&81u32.to_le_bytes());
    sapic_and_apic[44..65].copy_from_slice(&local_sapic_madt[44..65]);
    sapic_and_apic[65..81].copy_from_slice(&[
        9, 16, 0, 0, 0x03, 0x02, 0, 0, 2, 0, 0, 0, 0x43, 0, 0, 0,
    ]);
    sapic_and_apic[9] = 0;
    sapic_and_apic[9] = 0u8.wrapping_sub(
        sapic_and_apic.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
    );
    if acpi_madt_processor_topology_valid(&sapic_and_apic) != Some(true)
        || parse_acpi_madt(&sapic_and_apic).is_none()
    {
        return 107;
    }
    for (offset, value) in [(49usize, 1u8), (52, 3)] {
        let mut invalid_local_sapic = local_sapic_madt;
        if offset == 49 {
            invalid_local_sapic[offset] = value;
        } else {
            invalid_local_sapic[52..56].copy_from_slice(&(value as u32).to_le_bytes());
        }
        invalid_local_sapic[9] = 0;
        invalid_local_sapic[9] = 0u8.wrapping_sub(
            invalid_local_sapic.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
        );
        if AcpiMadtEntries::new(&invalid_local_sapic).is_some()
            || parse_acpi_madt(&invalid_local_sapic).is_some()
        {
            return 93;
        }
    }
    for invalid_kind in 0..3 {
        let mut invalid_local_sapic = local_sapic_madt;
        match invalid_kind {
            0 => invalid_local_sapic[64] = b'X', // missing final NUL
            1 => invalid_local_sapic[60] = 0x80, // non-ASCII byte
            _ => invalid_local_sapic[61] = 0,    // embedded NUL
        }
        invalid_local_sapic[9] = 0;
        invalid_local_sapic[9] = 0u8.wrapping_sub(
            invalid_local_sapic.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
        );
        if AcpiMadtEntries::new(&invalid_local_sapic).is_some()
            || parse_acpi_madt(&invalid_local_sapic).is_some()
        {
            return 94;
        }
    }

    // x2APIC records carry 32-bit APIC IDs and processor UIDs; normalize
    // both legacy and x2APIC records to the same processor-info interface.
    let mut x2_madt = [0u8; 60];
    x2_madt[..4].copy_from_slice(b"APIC");
    x2_madt[4..8].copy_from_slice(&60u32.to_le_bytes());
    x2_madt[36..40].copy_from_slice(&0xFEE0_0000u32.to_le_bytes());
    x2_madt[44..60].copy_from_slice(&[9, 16, 0, 0, 0x34, 0x12, 0, 0, 2, 0, 0, 0, 0x42, 0, 0, 0]);
    x2_madt[9] = 0u8.wrapping_sub(x2_madt.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    // ACPI Table 5.34 requires both reserved bytes in a Processor Local
    // x2APIC record to be zero; test each byte independently.
    for reserved_offset in [46usize, 47] {
        let mut invalid_reserved_x2 = x2_madt;
        invalid_reserved_x2[reserved_offset] = 1;
        invalid_reserved_x2[9] = 0;
        invalid_reserved_x2[9] = 0u8.wrapping_sub(
            invalid_reserved_x2.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
        );
        if AcpiMadtEntries::new(&invalid_reserved_x2).is_some()
            || parse_acpi_madt(&invalid_reserved_x2).is_some()
            || acpi_madt_record_flags_valid(9, &invalid_reserved_x2[44..60])
        {
            return 110;
        }
    }
    let mut reserved_x2_cpu_flags = x2_madt;
    reserved_x2_cpu_flags[52..56].copy_from_slice(&4u32.to_le_bytes());
    reserved_x2_cpu_flags[9] = 0;
    reserved_x2_cpu_flags[9] = 0u8.wrapping_sub(
        reserved_x2_cpu_flags.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
    );
    if AcpiMadtEntries::new(&reserved_x2_cpu_flags).is_some()
        || parse_acpi_madt(&reserved_x2_cpu_flags).is_some()
        || acpi_madt_processor_topology_valid(&reserved_x2_cpu_flags).is_some() { return 77; }
    let mut contradictory_x2_cpu_flags = x2_madt;
    contradictory_x2_cpu_flags[52..56].copy_from_slice(&3u32.to_le_bytes());
    contradictory_x2_cpu_flags[9] = 0;
    contradictory_x2_cpu_flags[9] = 0u8.wrapping_sub(
        contradictory_x2_cpu_flags.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
    );
    if AcpiMadtEntries::new(&contradictory_x2_cpu_flags).is_some()
        || parse_acpi_madt(&contradictory_x2_cpu_flags).is_some() { return 91; }
    let x2_cpu = AcpiMadtEntries::new(&x2_madt).and_then(|mut list| list.next()?.processor_info());
    if !matches!(x2_cpu, Some(cpu) if cpu.processor_uid == 0x42 && cpu.apic_id == 0x1234 && cpu.flags == 2 && !cpu.is_enabled() && cpu.is_online_capable() && cpu.is_x2apic) { return 54; }
    if acpi_madt_processor_topology_valid(&madt) != Some(true)
        || acpi_madt_processor_topology_valid(&x2_madt) != Some(true) { return 61; }
    // Duplicate processor UIDs and duplicate APIC IDs are independently
    // rejected, including when the records use different MADT encodings.
    let mut duplicate_uid = [0u8; 68];
    duplicate_uid[..52].copy_from_slice(&madt[..52]);
    duplicate_uid[4..8].copy_from_slice(&68u32.to_le_bytes());
    // Type-9 bytes 2..3 are reserved; the x2APIC ID starts at byte 4.
    duplicate_uid[52..68].copy_from_slice(&[9, 16, 0, 0, 0x34, 0x12, 0, 0, 1, 0, 0, 0, 7, 0, 0, 0]);
    duplicate_uid[48..52].fill(0); // disabled legacy record still participates in identity uniqueness
    duplicate_uid[9] = 0; // clear the inherited checksum before recomputing the new table checksum
    duplicate_uid[9] = 0u8.wrapping_sub(duplicate_uid.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    if acpi_madt_processor_topology_valid(&duplicate_uid) != Some(false) { return 62; }
    if parse_acpi_madt(&duplicate_uid).is_some() { return 65; }
    let mut duplicate_apic = duplicate_uid;
    duplicate_apic[52..68].copy_from_slice(&[9, 16, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 8, 0, 0, 0]);
    duplicate_apic[60..64].fill(0); // disabled x2APIC record still participates in identity uniqueness
    duplicate_apic[9] = 0;
    duplicate_apic[9] = 0u8.wrapping_sub(duplicate_apic.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    if acpi_madt_processor_topology_valid(&duplicate_apic) != Some(false) { return 63; }
    if parse_acpi_madt(&duplicate_apic).is_some() { return 66; }
    // Decode the remaining common interrupt-routing records without
    // touching controller hardware or interpreting reserved flag encodings.
    let mut routing_madt = [0u8; 84];
    routing_madt[..4].copy_from_slice(b"APIC");
    routing_madt[4..8].copy_from_slice(&80u32.to_le_bytes());
    routing_madt[36..40].copy_from_slice(&0xFEE0_0000u32.to_le_bytes());
    routing_madt[44..54].copy_from_slice(&[2, 10, 0, 9, 0x78, 0x56, 0x34, 0x12, 0x0F, 0x00]);
    routing_madt[54..62].copy_from_slice(&[3, 8, 0x05, 0x00, 0xEF, 0xCD, 0xAB, 0x90]);
    routing_madt[62..68].copy_from_slice(&[4, 6, 0xFF, 0x0F, 0x00, 1]);
    routing_madt[68..80].copy_from_slice(&[10, 12, 0x03, 0x00, 0x44, 0x33, 0x22, 0x11, 0, 0, 0, 0]);
    routing_madt[9] = 0u8.wrapping_sub(routing_madt.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    if acpi_madt_routing_unique(&routing_madt) != Some(true) { return 80; }
    // ACPI Table 5.35 requires all three trailing Local x2APIC NMI
    // reserved bytes to be zero; reject each independently.
    for reserved_offset in [77usize, 78, 79] {
        let mut invalid_reserved_x2_nmi = routing_madt;
        invalid_reserved_x2_nmi[reserved_offset] = 1;
        invalid_reserved_x2_nmi[9] = 0;
        invalid_reserved_x2_nmi[9] = 0u8.wrapping_sub(
            invalid_reserved_x2_nmi[..80].iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
        );
        if AcpiMadtEntries::new(&invalid_reserved_x2_nmi).is_some()
            || parse_acpi_madt(&invalid_reserved_x2_nmi).is_some()
        {
            return 111;
        }
    }
    // A bus/source pair may be overridden only once.
    let mut duplicate_override = [0u8; 90];
    duplicate_override[..80].copy_from_slice(&routing_madt[..80]);
    duplicate_override[4..8].copy_from_slice(&90u32.to_le_bytes());
    duplicate_override[80..90].copy_from_slice(&routing_madt[44..54]);
    duplicate_override[9] = 0;
    duplicate_override[9] = 0u8.wrapping_sub(
        duplicate_override.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
    );
    if acpi_madt_routing_unique(&duplicate_override) != Some(false)
        || parse_acpi_madt(&duplicate_override).is_some() { return 81; }

    let mut routing = match AcpiMadtEntries::new(&routing_madt) { Some(value) => value, None => return 55 };
    if !matches!(routing.next().and_then(|entry| entry.interrupt_source_override()),
        Some(info) if info.bus == 0 && info.source == 9 && info.global_system_interrupt == 0x1234_5678 && info.flags == 0x000F) { return 56; }
    if !matches!(routing.next().and_then(|entry| entry.nmi_source_info()),
        Some(info) if info.flags == 5 && info.global_system_interrupt == 0x90AB_CDEF) { return 57; }
    if !matches!(routing.next().and_then(|entry| entry.local_nmi_info()),
        Some(info) if info.processor_uid == 0xFF && info.flags == 0x000F && info.lint == 1 && !info.is_x2apic) { return 58; }
    if !matches!(routing.next().and_then(|entry| entry.local_nmi_info()),
        Some(info) if info.processor_uid == 0x1122_3344 && info.flags == 3 && info.lint == 0 && info.is_x2apic) || routing.next().is_some() { return 59; }
    // All four MADT routing record kinds reject reserved polarity/trigger
    // encodings and nonzero reserved bits before decoded data can be consumed.
    for (record_offset, flag_offset, invalid_flags) in [
        (44usize, 8usize, 0x0002u16), // ISO: reserved polarity
        (54, 2, 0x0008),              // NMI source: reserved trigger
        (62, 3, 0x0010),              // Local APIC NMI: reserved upper bit
        (68, 2, 0x0002),              // Local x2APIC NMI: reserved polarity
    ] {
        let mut invalid_routing = routing_madt;
        invalid_routing[record_offset + flag_offset..record_offset + flag_offset + 2]
            .copy_from_slice(&invalid_flags.to_le_bytes());
        invalid_routing[9] = 0;
        invalid_routing[9] = 0u8.wrapping_sub(
            invalid_routing[..80].iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
        );
        if AcpiMadtEntries::new(&invalid_routing).is_some()
            || parse_acpi_madt(&invalid_routing).is_some()
        {
            return 69;
        }
    }
    // MADT Interrupt Source Overrides support ISA bus zero and IRQ sources
    // 0..15 only; malformed bus/source identities must fail in both parsers.
    for (record_field, invalid_value) in [(2usize, 1u8), (3, 16), (3, u8::MAX)] {
        let mut invalid_override = routing_madt;
        invalid_override[44 + record_field] = invalid_value;
        invalid_override[9] = 0;
        invalid_override[9] = 0u8.wrapping_sub(
            invalid_override[..80].iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
        );
        if AcpiMadtEntries::new(&invalid_override).is_some()
            || parse_acpi_madt(&invalid_override).is_some()
        {
            return 83;
        }
    }
    // Local NMI routing supports only the architecturally defined LINT0/LINT1 pins.
    for (record_offset, lint_offset) in [(62usize, 5usize), (68usize, 8usize)] {
        let mut invalid_lint = routing_madt;
        invalid_lint[record_offset + lint_offset] = 2;
        invalid_lint[9] = 0;
        invalid_lint[9] = 0u8.wrapping_sub(
            invalid_lint[..80].iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
        );
        if AcpiMadtEntries::new(&invalid_lint).is_some()
            || parse_acpi_madt(&invalid_lint).is_some()
        {
            return 82;
        }
    }
    let fabricated = AcpiMadtEntry { entry_type: 9, record: &[9, 2] };
    if fabricated.processor_info().is_some() || fabricated.local_nmi_info().is_some() { return 60; }

    let mut truncated_madt = madt;
    truncated_madt[53] = 13;
    truncated_madt[9] = 0;
    truncated_madt[9] = 0u8.wrapping_sub(truncated_madt.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    if AcpiMadtEntries::new(&truncated_madt).is_some() { return 49; }
    if acpi_madt_processor_topology_valid(&truncated_madt) != None { return 64; }
    if acpi_madt_processor_topology_valid(&truncated_madt) != None { return 64; }
    let mut zero_length_madt = madt;
    zero_length_madt[45] = 0;
    zero_length_madt[9] = 0;
    zero_length_madt[9] = 0u8.wrapping_sub(zero_length_madt.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    if AcpiMadtEntries::new(&zero_length_madt).is_some() { return 50; }
    let mut short_known_record = madt;
    short_known_record[45] = 7;
    short_known_record[9] = 0;
    short_known_record[9] = 0u8.wrapping_sub(short_known_record.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    if parse_acpi_madt(&short_known_record).is_some() { return 51; }
    let mut overridden_madt = [0u8; 56];
    overridden_madt[..4].copy_from_slice(b"APIC");
    overridden_madt[4..8].copy_from_slice(&56u32.to_le_bytes());
    overridden_madt[36..40].copy_from_slice(&0xFEE0_0000u32.to_le_bytes());
    overridden_madt[44..56].copy_from_slice(&[5, 12, 0, 0, 0, 0, 0, 0xFE, 0, 0, 0, 0]);
    overridden_madt[9] = 0u8.wrapping_sub(overridden_madt.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    if !matches!(parse_acpi_madt(&overridden_madt), Some(info)
        if info.local_apic_address == 0xFE00_0000
            && info.entry_count == 1
            && info.io_apic_count == 0
            && info.first_io_apic.is_none())
    { return 52; }
    // A type-5 override supersedes the fixed 32-bit header address. The
    // obsolete header value must not invalidate an otherwise valid override.
    let mut overridden_zero_header = overridden_madt;
    overridden_zero_header[36..40].fill(0);
    overridden_zero_header[9] = 0;
    overridden_zero_header[9] = 0u8.wrapping_sub(
        overridden_zero_header.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
    );
    if !matches!(
        parse_acpi_madt(&overridden_zero_header),
        Some(info) if info.local_apic_address == 0xFE00_0000 && info.entry_count == 1
    ) {
        return 117;
    }
    // Without an override, the fixed header remains authoritative and must
    // still identify a valid, page-aligned Local APIC MMIO address.
    let mut zero_header_without_override = [0u8; 44];
    zero_header_without_override[..4].copy_from_slice(b"APIC");
    zero_header_without_override[4..8].copy_from_slice(&44u32.to_le_bytes());
    zero_header_without_override[9] = 0u8.wrapping_sub(
        zero_header_without_override.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
    );
    if parse_acpi_madt(&zero_header_without_override).is_some() {
        return 118;
    }
    let mut unaligned_override_madt = overridden_madt;
    unaligned_override_madt[48] = 1;
    unaligned_override_madt[9] = 0;
    unaligned_override_madt[9] = 0u8.wrapping_sub(unaligned_override_madt.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    if parse_acpi_madt(&unaligned_override_madt).is_some() { return 68; }
    // MADT type-5 Local APIC Address Override reserves bytes 2..3.
    // Recompute the SDT checksum so the parser reaches the reserved-field check.
    let mut reserved_override_madt = overridden_madt;
    reserved_override_madt[46] = 1;
    reserved_override_madt[9] = 0;
    reserved_override_madt[9] = 0u8.wrapping_sub(
        reserved_override_madt.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
    );
    if AcpiMadtEntries::new(&reserved_override_madt).is_some()
        || parse_acpi_madt(&reserved_override_madt).is_some()
    {
        return 85;
    }
    let mut duplicate_override = [0u8; 68];
    duplicate_override[..4].copy_from_slice(b"APIC");
    duplicate_override[4..8].copy_from_slice(&68u32.to_le_bytes());
    duplicate_override[36..40].copy_from_slice(&0xFEE0_0000u32.to_le_bytes());
    duplicate_override[44..56].copy_from_slice(&overridden_madt[44..56]);
    duplicate_override[56..68].copy_from_slice(&overridden_madt[44..56]);
    duplicate_override[9] = 0u8.wrapping_sub(duplicate_override.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    if parse_acpi_madt(&duplicate_override).is_some() { return 53; }

    // i686 SysV stack locals may be only 4-byte aligned. Multiboot2 requires
    // the information block to be 8-byte aligned, so enforce it explicitly.
    #[repr(align(8))]
    struct AlignedFixture<const WORDS: usize>([u64; WORDS]);

    let mut valid = AlignedFixture([0u64; 2]);
    let mut bad_reserved = AlignedFixture([0u64; 2]);
    let mut bad_end_size = AlignedFixture([0u64; 3]);
    let mut missing_end = AlignedFixture([0u64; 2]);
    let mut bad_memory_map = AlignedFixture([0u64; 5]);
    let mut valid_memory_map = AlignedFixture([0u64; 7]);
    let mut duplicate_memory_maps = AlignedFixture([0u64; 12]);
    let mut firmware_memory_map = AlignedFixture([0u64; 7]);
    let mut overlapping_memory_map = AlignedFixture([0u64; 10]);
    let mut unterminated_module = AlignedFixture([0u64; 5]);
    let mut valid_module = AlignedFixture([0u64; 5]);
    let mut reversed_module = AlignedFixture([0u64; 5]);
    let mut empty_module = AlignedFixture([0u64; 5]);
    let mut valid_indexed_framebuffer = AlignedFixture([0u64; 7]);
    let mut short_indexed_header = AlignedFixture([0u64; 6]);
    let mut short_indexed_palette = AlignedFixture([0u64; 7]);
    let mut valid_rgb_framebuffer = AlignedFixture([0u64; 7]);
    let mut short_rgb_framebuffer = AlignedFixture([0u64; 7]);
    let mut valid_text_framebuffer = AlignedFixture([0u64; 6]);
    let mut unknown_framebuffer = AlignedFixture([0u64; 6]);

    let valid_address = valid.0.as_mut_ptr() as usize;
    let reserved_address = bad_reserved.0.as_mut_ptr() as usize;
    let end_size_address = bad_end_size.0.as_mut_ptr() as usize;
    let missing_end_address = missing_end.0.as_mut_ptr() as usize;
    let memory_map_address = bad_memory_map.0.as_mut_ptr() as usize;
    let valid_memory_map_address = valid_memory_map.0.as_mut_ptr() as usize;
    let duplicate_memory_maps_address = duplicate_memory_maps.0.as_mut_ptr() as usize;
    let firmware_memory_map_address = firmware_memory_map.0.as_mut_ptr() as usize;
    let overlapping_memory_map_address = overlapping_memory_map.0.as_mut_ptr() as usize;
    let module_address = unterminated_module.0.as_mut_ptr() as usize;
    let valid_module_address = valid_module.0.as_mut_ptr() as usize;
    let reversed_module_address = reversed_module.0.as_mut_ptr() as usize;
    let empty_module_address = empty_module.0.as_mut_ptr() as usize;
    let indexed_framebuffer_address = valid_indexed_framebuffer.0.as_mut_ptr() as usize;
    let short_indexed_header_address = short_indexed_header.0.as_mut_ptr() as usize;
    let short_palette_address = short_indexed_palette.0.as_mut_ptr() as usize;
    let rgb_framebuffer_address = valid_rgb_framebuffer.0.as_mut_ptr() as usize;
    let short_rgb_address = short_rgb_framebuffer.0.as_mut_ptr() as usize;
    let text_framebuffer_address = valid_text_framebuffer.0.as_mut_ptr() as usize;
    let unknown_framebuffer_address = unknown_framebuffer.0.as_mut_ptr() as usize;
    if [valid_address, reserved_address, end_size_address, missing_end_address,
        memory_map_address, valid_memory_map_address, duplicate_memory_maps_address, firmware_memory_map_address,
        overlapping_memory_map_address, module_address, valid_module_address,
        reversed_module_address, empty_module_address,
        indexed_framebuffer_address, short_indexed_header_address, short_palette_address, rgb_framebuffer_address,
        short_rgb_address, text_framebuffer_address, unknown_framebuffer_address]
        .iter().any(|address| *address > u32::MAX as usize || *address & 7 != 0)
    {
        return 10;
    }

    unsafe {
        // Minimal valid block: fixed header followed by an 8-byte end tag.
        for block in [&mut valid.0[..], &mut bad_reserved.0[..]] {
            let base = block.as_mut_ptr().cast::<u8>();
            write_unaligned(base.cast::<u32>(), 16);
            write_unaligned(base.add(4).cast::<u32>(), 0);
            write_unaligned(base.add(8).cast::<u32>(), TAG_END);
            write_unaligned(base.add(12).cast::<u32>(), 8);
        }
        write_unaligned(bad_reserved.0.as_mut_ptr().cast::<u8>().add(4).cast::<u32>(), 1);

        // A terminal tag must be exactly eight bytes and end at total_size.
        let end_base = bad_end_size.0.as_mut_ptr().cast::<u8>();
        write_unaligned(end_base.cast::<u32>(), 24);
        write_unaligned(end_base.add(8).cast::<u32>(), TAG_END);
        write_unaligned(end_base.add(12).cast::<u32>(), 9);

        // A structurally bounded stream without TAG_END is still invalid.
        let missing_base = missing_end.0.as_mut_ptr().cast::<u8>();
        write_unaligned(missing_base.cast::<u32>(), 16);
        write_unaligned(missing_base.add(8).cast::<u32>(), 0xFFFF);
        write_unaligned(missing_base.add(12).cast::<u32>(), 8);

        // Reject undersized memory-map entries before iterating their payload.
        let map_base = bad_memory_map.0.as_mut_ptr().cast::<u8>();
        write_unaligned(map_base.cast::<u32>(), 40);
        write_unaligned(map_base.add(8).cast::<u32>(), TAG_MEMORY_MAP);
        write_unaligned(map_base.add(12).cast::<u32>(), 24);
        write_unaligned(map_base.add(16).cast::<u32>(), 8);
        write_unaligned(map_base.add(20).cast::<u32>(), 0);
        write_unaligned(map_base.add(32).cast::<u32>(), TAG_END);
        write_unaligned(map_base.add(36).cast::<u32>(), 8);

        // A well-formed memory map contains one complete 24-byte entry.
        let valid_map_base = valid_memory_map.0.as_mut_ptr().cast::<u8>();
        write_unaligned(valid_map_base.cast::<u32>(), 56);
        write_unaligned(valid_map_base.add(8).cast::<u32>(), TAG_MEMORY_MAP);
        write_unaligned(valid_map_base.add(12).cast::<u32>(), 40);
        write_unaligned(valid_map_base.add(16).cast::<u32>(), 24);
        write_unaligned(valid_map_base.add(20).cast::<u32>(), 0);
        // Populate a real non-empty available region; zero-filled fixture
        // memory must not accidentally masquerade as a valid memory entry.
        write_unaligned(valid_map_base.add(24).cast::<u64>(), 0x0010_0000);
        write_unaligned(valid_map_base.add(32).cast::<u64>(), 0x0000_1000);
        write_unaligned(valid_map_base.add(40).cast::<u32>(), 1);
        write_unaligned(valid_map_base.add(44).cast::<u32>(), 0);
        write_unaligned(valid_map_base.add(48).cast::<u32>(), TAG_END);
        write_unaligned(valid_map_base.add(52).cast::<u32>(), 8);

        // Multiboot2 permits a single memory-map tag. Duplicates are
        // rejected because downstream consumers must not choose between
        // competing physical-memory descriptions.
        let duplicate_maps_base = duplicate_memory_maps.0.as_mut_ptr().cast::<u8>();
        write_unaligned(duplicate_maps_base.cast::<u32>(), 96);
        for tag_offset in [8usize, 48usize] {
            write_unaligned(duplicate_maps_base.add(tag_offset).cast::<u32>(), TAG_MEMORY_MAP);
            write_unaligned(duplicate_maps_base.add(tag_offset + 4).cast::<u32>(), 40);
            write_unaligned(duplicate_maps_base.add(tag_offset + 8).cast::<u32>(), 24);
            write_unaligned(duplicate_maps_base.add(tag_offset + 16).cast::<u64>(), 0x0010_0000);
            write_unaligned(duplicate_maps_base.add(tag_offset + 24).cast::<u64>(), 0x1000);
            write_unaligned(duplicate_maps_base.add(tag_offset + 32).cast::<u32>(), 1);
        }
        write_unaligned(duplicate_maps_base.add(88).cast::<u32>(), TAG_END);
        write_unaligned(duplicate_maps_base.add(92).cast::<u32>(), 8);

        // A firmware-only map authorizes a fully contained range.
        let firmware_base = firmware_memory_map.0.as_mut_ptr().cast::<u8>();
        write_unaligned(firmware_base.cast::<u32>(), 56);
        write_unaligned(firmware_base.add(8).cast::<u32>(), TAG_MEMORY_MAP);
        write_unaligned(firmware_base.add(12).cast::<u32>(), 40);
        write_unaligned(firmware_base.add(16).cast::<u32>(), 24);
        write_unaligned(firmware_base.add(24).cast::<u64>(), 0x0020_0000);
        write_unaligned(firmware_base.add(32).cast::<u64>(), 0x0000_2000);
        write_unaligned(firmware_base.add(40).cast::<u32>(), 2);
        write_unaligned(firmware_base.add(48).cast::<u32>(), TAG_END);
        write_unaligned(firmware_base.add(52).cast::<u32>(), 8);

        // Even a containing firmware descriptor cannot authorize a range
        // that overlaps a second, usable-RAM descriptor.
        let overlap_base = overlapping_memory_map.0.as_mut_ptr().cast::<u8>();
        write_unaligned(overlap_base.cast::<u32>(), 80);
        write_unaligned(overlap_base.add(8).cast::<u32>(), TAG_MEMORY_MAP);
        write_unaligned(overlap_base.add(12).cast::<u32>(), 64);
        write_unaligned(overlap_base.add(16).cast::<u32>(), 24);
        write_unaligned(overlap_base.add(24).cast::<u64>(), 0x0020_0000);
        write_unaligned(overlap_base.add(32).cast::<u64>(), 0x0000_2000);
        write_unaligned(overlap_base.add(40).cast::<u32>(), 2);
        write_unaligned(overlap_base.add(48).cast::<u64>(), 0x0020_1000);
        write_unaligned(overlap_base.add(56).cast::<u64>(), 0x0000_1000);
        write_unaligned(overlap_base.add(64).cast::<u32>(), 1);
        write_unaligned(overlap_base.add(72).cast::<u32>(), TAG_END);
        write_unaligned(overlap_base.add(76).cast::<u32>(), 8);

        // A terminated module command line and a forward physical range pass.
        for (block, start, end) in [
            (&mut valid_module.0[..], 0x0010_0000u32, 0x0010_1000u32),
            (&mut reversed_module.0[..], 0x0010_1000u32, 0x0010_0000u32),
            (&mut empty_module.0[..], 0x0010_0000u32, 0x0010_0000u32),
        ] {
            let base = block.as_mut_ptr().cast::<u8>();
            write_unaligned(base.cast::<u32>(), 40);
            write_unaligned(base.add(8).cast::<u32>(), TAG_MODULE);
            write_unaligned(base.add(12).cast::<u32>(), 17);
            write_unaligned(base.add(16).cast::<u32>(), start);
            write_unaligned(base.add(20).cast::<u32>(), end);
            base.add(24).write_volatile(0);
            write_unaligned(base.add(32).cast::<u32>(), TAG_END);
            write_unaligned(base.add(36).cast::<u32>(), 8);
        }

        // Framebuffer fixtures cover every supported Multiboot2 layout and
        // reject truncated type-specific payloads before consumers inspect them.
        for (block, tag_size, framebuffer_type, palette_colors) in [
            (&mut valid_indexed_framebuffer.0[..], 40u32, 0u8, 2u16),
            (&mut short_indexed_header.0[..], 32u32, 0u8, 0u16),
            (&mut short_indexed_palette.0[..], 40u32, 0u8, 3u16),
            (&mut valid_rgb_framebuffer.0[..], 38u32, 1u8, 0u16),
            (&mut short_rgb_framebuffer.0[..], 37u32, 1u8, 0u16),
            (&mut valid_text_framebuffer.0[..], 32u32, 2u8, 0u16),
            (&mut unknown_framebuffer.0[..], 32u32, 3u8, 0u16),
        ] {
            let base = block.as_mut_ptr().cast::<u8>();
            let total_size = if tag_size == 32 { 48u32 } else { 56u32 };
            write_unaligned(base.cast::<u32>(), total_size);
            write_unaligned(base.add(4).cast::<u32>(), 0);
            write_unaligned(base.add(8).cast::<u32>(), TAG_FRAMEBUFFER);
            write_unaligned(base.add(12).cast::<u32>(), tag_size);
            base.add(8 + 29).write_volatile(framebuffer_type);
            if framebuffer_type == 0 && tag_size >= 34 {
                write_unaligned(base.add(40).cast::<u16>(), palette_colors);
            }
            let end_offset = if tag_size == 32 { 40usize } else { 48usize };
            write_unaligned(base.add(end_offset).cast::<u32>(), TAG_END);
            write_unaligned(base.add(end_offset + 4).cast::<u32>(), 8);
        }

        // A module command line must contain a NUL inside its declared tag.
        let module_base = unterminated_module.0.as_mut_ptr().cast::<u8>();
        write_unaligned(module_base.cast::<u32>(), 40);
        write_unaligned(module_base.add(8).cast::<u32>(), TAG_MODULE);
        write_unaligned(module_base.add(12).cast::<u32>(), 17);
        write_unaligned(module_base.add(16).cast::<u32>(), 0x0010_0000);
        write_unaligned(module_base.add(20).cast::<u32>(), 0x0010_1000);
        module_base.add(24).write_volatile(b'x');
        write_unaligned(module_base.add(32).cast::<u32>(), TAG_END);
        write_unaligned(module_base.add(36).cast::<u32>(), 8);

        if !matches!(
            validate(valid_address as u32),
            Ok(summary) if summary.total_size == 16 && summary.tag_count == 1
                && summary.memory_map_entries == 0 && summary.modules == 0
                && !summary.has_framebuffer
        ) { return 1; }
        if !matches!(validate(reserved_address as u32), Err(BootInfoError::InvalidReservedField)) {
            return 2;
        }
        if !matches!(validate(end_size_address as u32), Err(BootInfoError::InvalidTagSize)) {
            return 3;
        }
        if !matches!(validate(missing_end_address as u32), Err(BootInfoError::MissingEndTag)) {
            return 4;
        }
        if !matches!(validate(memory_map_address as u32), Err(BootInfoError::InvalidMemoryMap)) {
            return 5;
        }
        if !matches!(validate(valid_memory_map_address as u32), Ok(summary) if summary.memory_map_entries == 1) {
            return 6;
        }
        if !matches!(validate(duplicate_memory_maps_address as u32), Err(BootInfoError::InvalidMemoryMap)) {
            return 78;
        }
        if !matches!(validate(firmware_memory_map_address as u32), Ok(summary) if summary.memory_map_entries == 1)
            || !matches!(validate(overlapping_memory_map_address as u32), Err(BootInfoError::InvalidMemoryMap))
        { return 61; }
        // Adjacent physical regions are valid; overlapping and out-of-order
        // descriptors must be rejected by the parser before allocator use.
        write_unaligned(overlap_base.add(48).cast::<u64>(), 0x0020_2000);
        if !matches!(validate(overlapping_memory_map_address as u32), Ok(summary) if summary.memory_map_entries == 2) {
            return 96;
        }
        write_unaligned(overlap_base.add(48).cast::<u64>(), 0x0020_1FFF);
        if !matches!(validate(overlapping_memory_map_address as u32), Err(BootInfoError::InvalidMemoryMap)) {
            return 97;
        }
        write_unaligned(overlap_base.add(48).cast::<u64>(), 0x001F_FFFF);
        if !matches!(validate(overlapping_memory_map_address as u32), Err(BootInfoError::InvalidMemoryMap)) {
            return 98;
        }
        // Restore the original overlapping fixture for the ACPI authorization test.
        write_unaligned(overlap_base.add(48).cast::<u64>(), 0x0020_1000);
        if !acpi_physical_range_is_firmware(
            firmware_memory_map_address as u32, 56, 0x0020_0800, 0x1000,
        ) { return 62; }
        if acpi_physical_range_is_firmware(
            firmware_memory_map_address as u32, 56, 0x0020_1000, 0x2000,
        ) { return 63; }
        if acpi_physical_range_is_firmware(
            overlapping_memory_map_address as u32, 80, 0x0020_0800, 0x1000,
        ) { return 64; }
        // Firmware authorization must independently require a terminal end
        // tag; it cannot rely solely on an earlier validate() call.
        firmware_base.add(48).cast::<u32>().write_volatile(0x0000_FFFF);
        if acpi_physical_range_is_firmware(
            firmware_memory_map_address as u32, 56, 0x0020_0800, 0x1000,
        ) { return 82; }
        firmware_base.add(48).cast::<u32>().write_volatile(TAG_END);
        // Revalidate the live Multiboot2 header as part of the authorization
        // gate: a stale caller size or a changed reserved word must fail closed.
        firmware_base.cast::<u32>().write_volatile(48);
        if acpi_physical_range_is_firmware(
            firmware_memory_map_address as u32, 56, 0x0020_0800, 0x1000,
        ) { return 93; }
        firmware_base.cast::<u32>().write_volatile(56);
        firmware_base.add(4).cast::<u32>().write_volatile(1);
        if acpi_physical_range_is_firmware(
            firmware_memory_map_address as u32, 56, 0x0020_0800, 0x1000,
        ) { return 94; }
        firmware_base.add(4).cast::<u32>().write_volatile(0);
        if !acpi_physical_range_is_firmware(
            firmware_memory_map_address as u32, 56, 0x0020_0800, 0x1000,
        ) { return 95; }
        // The same structurally valid tag becomes invalid when its sole
        // region is changed to zero length.
        write_unaligned(valid_map_base.add(32).cast::<u64>(), 0);
        if !matches!(validate(valid_memory_map_address as u32), Err(BootInfoError::InvalidMemoryMap)) {
            return 19;
        }
        // Type zero is invalid, while unknown nonzero types are structurally
        // accepted and remain reserved by the physical frame allocator.
        write_unaligned(valid_map_base.add(32).cast::<u64>(), 0x0000_1000);
        write_unaligned(valid_map_base.add(40).cast::<u32>(), 0);
        if !matches!(validate(valid_memory_map_address as u32), Err(BootInfoError::InvalidMemoryMap)) {
            return 20;
        }
        write_unaligned(valid_map_base.add(40).cast::<u32>(), 6);
        if !matches!(validate(valid_memory_map_address as u32), Ok(summary) if summary.memory_map_entries == 1) {
            return 21;
        }
        write_unaligned(valid_map_base.add(40).cast::<u32>(), u32::MAX);
        if !matches!(validate(valid_memory_map_address as u32), Ok(summary) if summary.memory_map_entries == 1) {
            return 80;
        }
        write_unaligned(valid_map_base.add(40).cast::<u32>(), 1);
        if !matches!(validate(valid_memory_map_address as u32), Ok(summary) if summary.memory_map_entries == 1) {
            return 22;
        }
        if !matches!(validate(module_address as u32), Err(BootInfoError::InvalidTagSize)) {
            return 7;
        }
        if !matches!(validate(valid_module_address as u32), Ok(summary) if summary.modules == 1) {
            return 8;
        }
        if !matches!(validate(reversed_module_address as u32), Err(BootInfoError::InvalidModuleRange)) {
            return 9;
        }
        if !matches!(validate(empty_module_address as u32), Err(BootInfoError::InvalidModuleRange)) {
            return 11;
        }
        if !matches!(validate(indexed_framebuffer_address as u32), Ok(summary) if summary.has_framebuffer) {
            return 12;
        }
        if !matches!(validate(short_indexed_header_address as u32), Err(BootInfoError::InvalidTagSize)) {
            return 18;
        }
        if !matches!(validate(short_palette_address as u32), Err(BootInfoError::InvalidTagSize)) {
            return 13;
        }
        if !matches!(validate(rgb_framebuffer_address as u32), Ok(summary) if summary.has_framebuffer) {
            return 14;
        }
        if !matches!(validate(short_rgb_address as u32), Err(BootInfoError::InvalidTagSize)) {
            return 15;
        }
        if !matches!(validate(text_framebuffer_address as u32), Ok(summary) if summary.has_framebuffer) {
            return 16;
        }
        if !matches!(validate(unknown_framebuffer_address as u32), Err(BootInfoError::InvalidTagSize)) {
            return 17;
        }
        0
    }
}


pub fn self_test() -> bool {
    self_test_failure_code() == 0
}

pub unsafe fn validate(address: u32) -> Result<BootInfoSummary, BootInfoError> {
    if address == 0 { return Err(BootInfoError::NullPointer); }
    if address & 7 != 0 { return Err(BootInfoError::MisalignedPointer); }
    let base = address as *const u8;
    let total_size = read_unaligned(base.cast::<u32>());
    // Keep every tag read inside the 32-bit physical address space. The
    // initial size word is readable because the aligned u32 address cannot
    // place that four-byte header across the 4 GiB boundary.
    if !boot_info_range_valid(address, total_size) {
        return Err(BootInfoError::InvalidTotalSize);
    }
    let reserved = read_unaligned(base.add(4).cast::<u32>());
    if reserved != 0 { return Err(BootInfoError::InvalidReservedField); }

    let mut offset = 8usize;
    let mut tag_count = 0u32;
    let mut memory_map_entries = 0u32;
    let mut memory_map_seen = false;
    let mut modules = 0u32;
    let mut has_framebuffer = false;
    let mut acpi_rsdp: Option<AcpiRsdpInfo> = None;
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
        tag_count = checked_count_add(tag_count, 1).ok_or(BootInfoError::InvalidTagSize)?;

        match kind {
            TAG_END => {
                if size != 8 || offset.checked_add(8) != Some(limit) {
                    return Err(BootInfoError::InvalidTagSize);
                }
                end_seen = true;
                break;
            }
            TAG_MODULE => {
                if size < 17
                    || !module_command_line_terminated(core::slice::from_raw_parts(tag.add(16), size - 16))
                {
                    return Err(BootInfoError::InvalidTagSize);
                }
                let module_start = read_unaligned(tag.add(8).cast::<u32>());
                let module_end = read_unaligned(tag.add(12).cast::<u32>());
                if !module_range_valid(module_start, module_end) {
                    return Err(BootInfoError::InvalidModuleRange);
                }
                modules = checked_count_add(modules, 1).ok_or(BootInfoError::InvalidModuleRange)?;
            }
            TAG_MEMORY_MAP => {
                if memory_map_seen || size < 16 { return Err(BootInfoError::InvalidMemoryMap); }
                memory_map_seen = true;
                let entry_size = read_unaligned(tag.add(8).cast::<u32>()) as usize;
                let entry_version = read_unaligned(tag.add(12).cast::<u32>());
                if !memory_map_layout_valid(size, entry_size, entry_version) {
                    return Err(BootInfoError::InvalidMemoryMap);
                }
                let mut entry_offset = 16usize;
                let mut previous_end = None;
                while entry_offset < size {
                    let entry = tag.add(entry_offset);
                    let region_base = read_unaligned(entry.cast::<u64>());
                    let region_length = read_unaligned(entry.add(8).cast::<u64>());
                    let region_type = read_unaligned(entry.add(16).cast::<u32>());
                    let reserved = read_unaligned(entry.add(20).cast::<u32>());
                    if !memory_map_entry_valid(region_base, region_length, region_type, reserved)
                        || !memory_map_entry_follows(previous_end, region_base)
                    {
                        return Err(BootInfoError::InvalidMemoryMap);
                    }
                    previous_end = region_base.checked_add(region_length);
                    entry_offset += entry_size;
                }
                let entry_count = u32::try_from((size - 16) / entry_size)
                    .map_err(|_| BootInfoError::InvalidMemoryMap)?;
                memory_map_entries = checked_count_add(memory_map_entries, entry_count)
                    .ok_or(BootInfoError::InvalidMemoryMap)?;
            }
            TAG_ACPI_OLD | TAG_ACPI_NEW => {
                let payload = core::slice::from_raw_parts(tag.add(8), size - 8);
                let info = parse_acpi_rsdp_checked(payload)?;
                if (kind == TAG_ACPI_OLD && info.revision >= 2)
                    || (kind == TAG_ACPI_NEW && info.revision < 2)
                {
                    return Err(BootInfoError::InvalidAcpiRsdp);
                }
                // A bootloader may publish both compatibility tags. Keep
                // the extended descriptor when present; the legacy tag is
                // only a fallback and must not make a valid new tag fail.
                match (kind, acpi_rsdp) {
                    (TAG_ACPI_OLD, Some(existing)) if existing.revision >= 2 => {}
                    (TAG_ACPI_OLD, Some(_)) => return Err(BootInfoError::InvalidAcpiRsdp),
                    (TAG_ACPI_NEW, _) => acpi_rsdp = Some(info),
                    (TAG_ACPI_OLD, None) => acpi_rsdp = Some(info),
                    _ => return Err(BootInfoError::InvalidAcpiRsdp),
                }
            }
            TAG_FRAMEBUFFER => {
                if size < 32 { return Err(BootInfoError::InvalidTagSize); }
                let framebuffer_type = tag.add(29).read();
                // The indexed-color palette count is a two-byte field at
                // tag offset 32. Validate that both bytes belong to this tag
                // before reading; otherwise a short tag would consume padding
                // or the following tag header as palette metadata.
                if framebuffer_type == 0 && size < 34 {
                    return Err(BootInfoError::InvalidTagSize);
                }
                let palette_colors = if framebuffer_type == 0 {
                    read_unaligned(tag.add(32).cast::<u16>())
                } else {
                    0
                };
                if !framebuffer_tag_layout_valid(framebuffer_type, size, palette_colors) {
                    return Err(BootInfoError::InvalidTagSize);
                }
                has_framebuffer = true;
            }
            _ => {}
        }

        // Multiboot2 tags are padded to an 8-byte boundary. The padding
        // belongs to the information block too; never let the next tag start
        // beyond its declared end even when the unpadded payload fits.
        let next = aligned_tag_end(offset, size, limit);
        if next == 0 {
            return Err(BootInfoError::InvalidTagSize);
        }
        offset = next;
    }

    if !end_seen { return Err(BootInfoError::MissingEndTag); }
    Ok(BootInfoSummary { total_size, tag_count, memory_map_entries, modules, has_framebuffer, acpi_rsdp })
}
