//! Early 32-bit PAE paging: identity map RAM and reserve a high MMIO window.
use core::arch::asm;
use core::sync::atomic::{AtomicU8, Ordering};
use crate::sync::IrqSpinLock;
const PAGE_SIZE: u32 = 4096;
const IDENTITY_PT_COUNT: usize = 128;
const MMIO_PT_COUNT: usize = 128;
/// Bound range permission scans and updates while the IRQ-safe mapping lock is held.
const MAX_MMIO_PERMISSION_RANGE_PAGES: u64 = MAX_MMIO_BATCH_PAGES as u64;
const MMIO_BASE: u32 = 0xF000_0000;
// Dedicated scratch page for bounded firmware/physical-memory reads.
const PHYSICAL_COPY_VIRTUAL: u32 = 0xFFFF_E000;
const MAX_PHYSICAL_COPY_BYTES: usize = 64 * 1024;
/// Bound transactional MMIO page batches to 64 KiB of page-table work.
const MAX_MMIO_BATCH_PAGES: usize = 16;

/// Reject copy destinations that alias the private physical-copy scratch page.
/// The half-open destination range must be representable and disjoint from the
/// one-page virtual mapping used internally by copy_physical_range.
const fn physical_copy_destination_disjoint(destination: usize, length: usize) -> bool {
    if length == 0 { return false; }
    let end = match destination.checked_add(length) {
        Some(value) => value,
        None => return false,
    };
    let scratch_start = PHYSICAL_COPY_VIRTUAL as usize;
    let scratch_end = scratch_start + PAGE_SIZE as usize;
    end <= scratch_start || destination >= scratch_end
}

const _: [(); 1] = [(); physical_copy_destination_disjoint(0x1000, 16) as usize];
const _: [(); 0] = [(); physical_copy_destination_disjoint(PHYSICAL_COPY_VIRTUAL as usize, 1) as usize];
const _: [(); 0] = [(); physical_copy_destination_disjoint(PHYSICAL_COPY_VIRTUAL as usize - 1, 2) as usize];
const _: [(); 1] = [(); physical_copy_destination_disjoint(PHYSICAL_COPY_VIRTUAL as usize - 16, 16) as usize];
const _: [(); 1] = [(); physical_copy_destination_disjoint(PHYSICAL_COPY_VIRTUAL as usize + PAGE_SIZE as usize, 16) as usize];
const _: [(); 0] = [(); physical_copy_destination_disjoint(usize::MAX - 3, 8) as usize];

/// Reject a destination that aliases the physical source through the low
/// identity map. The source may extend above the identity map, but only the
/// destination portion backed by identity-mapped physical addresses can alias
/// it through this direct virtual-to-physical correspondence.
const fn physical_copy_destination_disjoint_from_source(
    destination: usize,
    length: usize,
    physical_address: u64,
) -> bool {
    if length == 0 {
        return false;
    }
    let destination_end = match destination.checked_add(length) {
        Some(value) => value as u64,
        None => return false,
    };
    if destination as u64 >= IDENTITY_MAP_LIMIT {
        return true;
    }
    let source_end = match physical_address.checked_add(length as u64) {
        Some(value) if value > physical_address => value,
        _ => return false,
    };
    let identity_destination_end = if destination_end < IDENTITY_MAP_LIMIT {
        destination_end
    } else {
        IDENTITY_MAP_LIMIT
    };
    identity_destination_end <= physical_address
        || destination as u64 >= source_end
}

const _: [(); 0] = [(); physical_copy_destination_disjoint_from_source(0x2000, 16, 0x2000) as usize];
const _: [(); 0] = [(); physical_copy_destination_disjoint_from_source(0x2008, 16, 0x2000) as usize];
const _: [(); 1] = [(); physical_copy_destination_disjoint_from_source(0x2010, 16, 0x2000) as usize];
const _: [(); 1] = [(); physical_copy_destination_disjoint_from_source(0x1FF0, 16, 0x2000) as usize];
const _: [(); 1] = [(); physical_copy_destination_disjoint_from_source(0x2000, 16, IDENTITY_MAP_LIMIT) as usize];
const _: [(); 1] = [(); physical_copy_destination_disjoint_from_source(IDENTITY_MAP_LIMIT as usize, 16, 0x2000) as usize];
const _: [(); 0] = [(); physical_copy_destination_disjoint_from_source(
    (IDENTITY_MAP_LIMIT as usize) - 8, 16, IDENTITY_MAP_LIMIT - 4,
) as usize];
const _: [(); 0] = [(); physical_copy_destination_disjoint_from_source(usize::MAX - 3, 8, 0x2000) as usize];

/// Validate a physical byte-copy request before acquiring the scratch mapping.
/// The exclusive end may equal the CPU physical-address limit, but may not
/// wrap, exceed the negotiated width, or request an empty/oversized transfer.
const fn physical_copy_range_valid(address: u64, length: usize, bits: u8) -> bool {
    if address == 0 || length == 0 || length > MAX_PHYSICAL_COPY_BYTES
        || bits < 36 || bits > 52
    {
        return false;
    }
    match address.checked_add(length as u64) {
        Some(end) => end > address && end <= (1u64 << bits),
        None => false,
    }
}

const _: [(); 1] = [(); physical_copy_range_valid(0x0000_000F_FFFF_F000, 4096, 36) as usize];
const _: [(); 0] = [(); physical_copy_range_valid(0, 1, 36) as usize];
const _: [(); 0] = [(); physical_copy_range_valid(1, 0, 36) as usize];
const _: [(); 0] = [(); physical_copy_range_valid(1, MAX_PHYSICAL_COPY_BYTES + 1, 36) as usize];
const _: [(); 0] = [(); physical_copy_range_valid(0x0000_000F_FFFF_FFFF, 2, 36) as usize];
const _: [(); 1] = [(); physical_copy_range_valid(0x0000_00FF_FFFF_F000, 4096, 40) as usize];
const _: [(); 0] = [(); physical_copy_range_valid(0x0000_00FF_FFFF_F000, 4097, 40) as usize];
const _: [(); 0] = [(); physical_copy_range_valid(1, 1, 35) as usize];
const _: [(); 0] = [(); physical_copy_range_valid(1, 1, 53) as usize];
const MMIO_FIRST_PDE: usize = 384;

// Pin the paging geometry to the ranges consumed by init(): the identity
// tables cover exactly the first 256 MiB, while the MMIO tables cover the
// complete final 256 MiB of the 32-bit virtual address space.
const _: [(); 1] = [(); (PAGE_SIZE == 4096) as usize];
const _: [(); 1] = [(); (IDENTITY_PT_COUNT * 512 * PAGE_SIZE as usize == 0x1000_0000) as usize];
const _: [(); 1] = [(); (MMIO_FIRST_PDE == ((MMIO_BASE >> 21) & 0x1FF) as usize) as usize];
const _: [(); 1] = [(); (MMIO_FIRST_PDE + MMIO_PT_COUNT <= 512) as usize];
const _: [(); 1] = [(); ((MMIO_BASE as u64
    + MMIO_PT_COUNT as u64 * 512 * PAGE_SIZE as u64) == 0x1_0000_0000) as usize];

const PRESENT: u64 = 1;
const WRITABLE: u64 = 2;
// Hardware may set Accessed (and, for PTEs, Dirty) while the mappings are in use.
const ACCESSED: u64 = 1 << 5;
// In PAE PDEs that reference 4-KiB page tables, bit 6 and bits 11:8 are
// architecturally ignored; do not treat their values as mapping corruption.
const PDE_IGNORED_FLAGS: u64 = (1 << 6) | (0xF << 8);
const DIRTY: u64 = 1 << 6;
const PTE_HARDWARE_FLAGS: u64 = ACCESSED | DIRTY;
const IA32_EFER: u32 = 0xC000_0080;
const EFER_NXE: u64 = 1 << 11;
/// PAE PTE execute-disable bit; meaningful only while EFER.NXE is enabled.
const PTE_NX: u64 = 1 << 63;
// The page-table structures and bootstrap identity map remain below 256 MiB.
// Dynamic MMIO PTE validation uses the physical width discovered through CPUID.
const ADDRESS_MASK: u64 = 0x0000_000F_FFFF_F000;
const PAE_MAX_ADDRESS_MASK: u64 = 0x000F_FFFF_FFFF_F000;
// Caller-controlled PTE flags: writable, write-through and cache-disable.
// Present is set internally; U/S is forbidden; global is excluded because
// CR4.PGE is not enabled by init and accepting it would imply unsupported semantics.
const FLAGS_MASK: u64 = 0x01A;

// The conservative compile-time fixtures use the 36-bit PAE baseline. Runtime
// mapping validation narrows the full PAE address field to the CPU's CPUID width.
// The accepted flag mask intentionally permits only RW, PWT and PCD.
const PAE_PHYSICAL_LIMIT: u64 = 1u64 << 36;
const _: [(); 1] = [(); ((ADDRESS_MASK & (PAGE_SIZE as u64 - 1)) == 0) as usize];
const _: [(); 1] = [(); ((ADDRESS_MASK | (PAGE_SIZE as u64 - 1)) == PAE_PHYSICAL_LIMIT - 1) as usize];
const _: [(); 1] = [(); ((ADDRESS_MASK & FLAGS_MASK) == 0) as usize];
const _: [(); 1] = [(); ((ADDRESS_MASK & !((1u64 << 36) - 1)) == 0) as usize];
const _: [(); 1] = [(); ((FLAGS_MASK & !(WRITABLE | (1 << 3) | (1 << 4))) == 0) as usize];
const _: [(); 1] = [(); ((FLAGS_MASK & (PRESENT | (1 << 2) | (1 << 5) | (1 << 6) | (1 << 7) | (1 << 8))) == 0) as usize];

// Keep virtual page zero absent in the identity map so null-pointer
// dereferences fault instead of silently accessing physical address zero.
const fn identity_pte(physical_address: u64) -> u64 {
    if physical_address == 0 {
        0
    } else {
        physical_address | PRESENT | WRITABLE
    }
}

#[derive(Clone, Copy)]
struct KernelSectionRange { start: u32, end: u32 }

#[derive(Clone, Copy)]
struct KernelSections {
    multiboot: KernelSectionRange,
    text: KernelSectionRange,
    rodata: KernelSectionRange,
    data: KernelSectionRange,
    bss: KernelSectionRange,
}

const fn section_range_valid(range: KernelSectionRange) -> bool {
    range.start != 0
        && range.start <= range.end
        && range.start & (PAGE_SIZE - 1) == 0
        && range.end & (PAGE_SIZE - 1) == 0
        && range.end as u64 <= IDENTITY_MAP_LIMIT
}

const fn kernel_sections_valid(sections: KernelSections) -> bool {
    section_range_valid(sections.multiboot)
        && section_range_valid(sections.text)
        && section_range_valid(sections.rodata)
        && section_range_valid(sections.data)
        && section_range_valid(sections.bss)
        && sections.multiboot.start < sections.multiboot.end
        && sections.multiboot.end <= sections.text.start
        && sections.text.start < sections.text.end
        && sections.text.end <= sections.rodata.start
        && sections.rodata.end <= sections.data.start
        && sections.data.end <= sections.bss.start
}

const fn section_contains(range: KernelSectionRange, address: u64) -> bool {
    address >= range.start as u64 && address < range.end as u64
}

/// Build a supervisor identity PTE from linker-owned section boundaries.
/// Text is read-only/executable, rodata is read-only, and data/BSS are
/// writable. NX is applied only when the CPU has enabled EFER.NXE.
const fn identity_pte_for_sections(
    physical_address: u64,
    sections: KernelSections,
    nx_enabled: bool,
) -> u64 {
    if physical_address == 0 { return 0; }
    let readonly = section_contains(sections.multiboot, physical_address)
        || section_contains(sections.text, physical_address)
        || section_contains(sections.rodata, physical_address);
    // Only kernel .text is executable. Every other identity-mapped page,
    // including gaps and firmware/allocator memory, is NX when supported.
    let non_executable = !section_contains(sections.text, physical_address);
    physical_address | PRESENT
        | (if readonly { 0 } else { WRITABLE })
        | (if nx_enabled && non_executable { PTE_NX } else { 0 })
}

const TEST_KERNEL_SECTIONS: KernelSections = KernelSections {
    multiboot: KernelSectionRange { start: 0x0010_0000, end: 0x0010_1000 },
    text: KernelSectionRange { start: 0x0010_1000, end: 0x0010_3000 },
    rodata: KernelSectionRange { start: 0x0010_3000, end: 0x0010_4000 },
    data: KernelSectionRange { start: 0x0010_4000, end: 0x0010_5000 },
    bss: KernelSectionRange { start: 0x0010_5000, end: 0x0010_7000 },
};
const _: [(); 1] = [(); kernel_sections_valid(TEST_KERNEL_SECTIONS) as usize];
const _: [(); 0] = [(); kernel_sections_valid(KernelSections {
    text: KernelSectionRange { start: 0x0010_1001, end: 0x0010_3000 },
    ..TEST_KERNEL_SECTIONS
}) as usize];
const _: [(); 0] = [(); kernel_sections_valid(KernelSections {
    rodata: KernelSectionRange { start: 0x0010_2000, end: 0x0010_4000 },
    ..TEST_KERNEL_SECTIONS
}) as usize];
const _: [(); 1] = [(); (identity_pte_for_sections(0x0010_0000, TEST_KERNEL_SECTIONS, true)
    == (0x0010_0000 | PRESENT | PTE_NX)) as usize];
const _: [(); 1] = [(); (identity_pte_for_sections(0x0010_1000, TEST_KERNEL_SECTIONS, true)
    == (0x0010_1000 | PRESENT)) as usize];
const _: [(); 1] = [(); (identity_pte_for_sections(0x0010_3000, TEST_KERNEL_SECTIONS, true)
    == (0x0010_3000 | PRESENT | PTE_NX)) as usize];
const _: [(); 1] = [(); (identity_pte_for_sections(0x0010_4000, TEST_KERNEL_SECTIONS, true)
    == (0x0010_4000 | PRESENT | WRITABLE | PTE_NX)) as usize];
const _: [(); 1] = [(); (identity_pte_for_sections(0x0010_5000, TEST_KERNEL_SECTIONS, true)
    == (0x0010_5000 | PRESENT | WRITABLE | PTE_NX)) as usize];
const _: [(); 1] = [(); (identity_pte_for_sections(0x0010_3000, TEST_KERNEL_SECTIONS, false)
    == (0x0010_3000 | PRESENT)) as usize];
const _: [(); 1] = [(); (identity_pte_for_sections(0x0010_7000, TEST_KERNEL_SECTIONS, true)
    == (0x0010_7000 | PRESENT | WRITABLE | PTE_NX)) as usize];
const _: [(); 1] = [(); (identity_pte_for_sections(0x0200_0000, TEST_KERNEL_SECTIONS, true)
    == (0x0200_0000 | PRESENT | WRITABLE | PTE_NX)) as usize];
const _: [(); 1] = [(); (identity_pte(0) == 0) as usize];
const _: [(); 1] = [(); (identity_pte(PAGE_SIZE as u64)
    == (PAGE_SIZE as u64 | PRESENT | WRITABLE)) as usize];
const _: [(); 1] = [(); ((FLAGS_MASK & (1 << 0)) == 0) as usize];
const _: [(); 1] = [(); ((FLAGS_MASK & (1 << 2)) == 0) as usize];
const _: [(); 1] = [(); ((FLAGS_MASK & (1 << 8)) == 0) as usize];

/// Validate caller-controlled flags without touching page-table memory.
const fn kernel_pte_flags_supported(flags: u32) -> bool {
    (flags as u64 & !FLAGS_MASK) == 0
}

/// Validate that a physical address names one aligned page in the PAE address
/// range supported by this kernel's conservative 36-bit baseline.
const fn physical_address_mask(bits: u8) -> u64 {
    if bits < 36 || bits > 52 { 0 }
    else { ((1u64 << bits) - 1) & !(PAGE_SIZE as u64 - 1) }
}

const fn physical_page_address_valid_for_bits(address: u64, bits: u8) -> bool {
    let mask = physical_address_mask(bits);
    mask != 0 && address != 0
        && address & (PAGE_SIZE as u64 - 1) == 0
        && address & !mask == 0
}

const fn physical_page_address_valid(address: u64) -> bool {
    physical_page_address_valid_for_bits(address, 36)
}


/// Validate the complete half-open physical span of a contiguous PAE page run.
/// The final byte may equal the negotiated physical-address limit minus one;
/// the exclusive end itself may equal the limit but must never exceed it.
const fn physical_page_run_valid_for_bits(
    address: u64,
    page_count: usize,
    bits: u8,
) -> bool {
    if page_count == 0
        || page_count > MAX_MMIO_BATCH_PAGES
        || !physical_page_address_valid_for_bits(address, bits)
    {
        return false;
    }
    let Some(byte_length) = (page_count as u64).checked_mul(PAGE_SIZE as u64) else {
        return false;
    };
    match address.checked_add(byte_length) {
        Some(end) => end > address && end <= (1u64 << bits),
        None => false,
    }
}

const _: [(); 1] = [(); physical_page_run_valid_for_bits(
    0x000F_FFFF_FFFF_F000, 1, 52,
) as usize];
const _: [(); 0] = [(); physical_page_run_valid_for_bits(
    0x000F_FFFF_FFFF_F000, 2, 52,
) as usize];
const _: [(); 1] = [(); physical_page_run_valid_for_bits(
    0x0000_00FF_FFFF_E000, 2, 40,
) as usize];
const _: [(); 0] = [(); physical_page_run_valid_for_bits(
    0x0000_00FF_FFFF_E000, 3, 40,
) as usize];
const _: [(); 0] = [(); physical_page_run_valid_for_bits(
    0x0000_00FF_FFFF_F000, 0, 40,
) as usize];
const _: [(); 0] = [(); physical_page_run_valid_for_bits(
    0x0000_00FF_FFFF_F000, MAX_MMIO_BATCH_PAGES + 1, 40,
) as usize];
const _: [(); 0] = [(); physical_page_run_valid_for_bits(
    0x0000_00FF_FFFF_F001, 1, 40,
) as usize];
const _: [(); 0] = [(); physical_page_run_valid_for_bits(
    0x0000_00FF_FFFF_F000, 1, 35,
) as usize];

const _: [(); 0] = [(); physical_page_address_valid(0) as usize];
const _: [(); 1] = [(); physical_page_address_valid(0x0000_000F_FFFF_F000) as usize];
const _: [(); 0] = [(); physical_page_address_valid(1) as usize];
const _: [(); 0] = [(); physical_page_address_valid(0x0000_0010_0000_0000) as usize];
const _: [(); 1] = [(); physical_page_address_valid_for_bits(0x0000_00FF_FFFF_F000, 40) as usize];
const _: [(); 0] = [(); physical_page_address_valid_for_bits(0x0000_00FF_FFFF_F000, 36) as usize];
const _: [(); 1] = [(); physical_page_address_valid_for_bits(0x000F_FFFF_FFFF_F000, 52) as usize];
const _: [(); 0] = [(); physical_page_address_valid_for_bits(0x000F_FFFF_FFFF_F000, 51) as usize];
const _: [(); 0] = [(); physical_page_address_valid_for_bits(0x0000_0000_0000_1000, 35) as usize];
const _: [(); 0] = [(); physical_page_address_valid_for_bits(0x0000_0000_0000_1000, 53) as usize];
const _: [(); 1] = [(); kernel_pte_entry_valid_for_bits(0x0000_00FF_FFFF_F000 | PRESENT | WRITABLE, 40) as usize];
const _: [(); 0] = [(); kernel_pte_entry_valid_for_bits(0x0000_00FF_FFFF_F000 | PRESENT | WRITABLE, 36) as usize];
const _: [(); 1] = [(); kernel_pte_entry_valid_for_bits(0x000F_FFFF_FFFF_F000 | PRESENT | WRITABLE, 52) as usize];
const _: [(); 0] = [(); kernel_pte_entry_valid_for_bits(0x000F_FFFF_FFFF_F000 | PRESENT | WRITABLE, 51) as usize];

/// Accept only PTEs produced by map_kernel_page plus hardware Accessed/Dirty bits.
/// Unexpected software or reserved bits indicate corrupted page-table metadata.
const PTE_ENTRY_ALLOWED: u64 =
    PAE_MAX_ADDRESS_MASK | FLAGS_MASK | PRESENT | ACCESSED | DIRTY | PTE_NX;

const fn kernel_pte_entry_valid_for_bits(entry: u64, bits: u8) -> bool {
    let address_mask = physical_address_mask(bits);
    address_mask != 0
        && entry & PRESENT != 0
        && entry & !(address_mask | FLAGS_MASK | PRESENT | ACCESSED | DIRTY | PTE_NX) == 0
        && kernel_pte_mapping_supported_for_bits(
            entry & address_mask, (entry & FLAGS_MASK) as u32, bits,
        )
}

const fn kernel_pte_entry_valid(entry: u64) -> bool {
    kernel_pte_entry_valid_for_bits(entry, 36)
}

/// Validate the NX bit against an explicit capability state.
/// Kept pure so both NX-capable and legacy PAE formats can be checked at
/// compile time without depending on the live paging initialization state.
const fn mmio_pte_entry_valid_for_bits(entry: u64, bits: u8, nx_enabled: bool) -> bool {
    kernel_pte_entry_valid_for_bits(entry, bits)
        && ((entry & PTE_NX != 0) == nx_enabled)
}

/// Validate a live MMIO PTE against the policy published by paging init.
fn mmio_pte_entry_valid(entry: u64, bits: u8) -> bool {
    mmio_pte_entry_valid_for_bits(entry, bits, NX_ENABLED.load(Ordering::Acquire) == 1)
}

const _: [(); 1] = [(); kernel_pte_entry_valid(0x0010_0000 | PRESENT | WRITABLE) as usize];
const _: [(); 1] = [(); kernel_pte_entry_valid(
    0x0010_0000 | PRESENT | WRITABLE | ACCESSED | DIRTY
) as usize];
const _: [(); 1] = [(); kernel_pte_entry_valid(
    0x0010_0000 | PRESENT | WRITABLE | PTE_NX
) as usize];
const _: [(); 0] = [(); kernel_pte_entry_valid(
    0x0010_0000 | PRESENT | WRITABLE | (1u64 << 62)
) as usize];
const _: [(); 0] = [(); kernel_pte_entry_valid(0) as usize];
const _: [(); 0] = [(); kernel_pte_entry_valid(0x0010_0000 | WRITABLE) as usize];
const _: [(); 0] = [(); kernel_pte_entry_valid(
    0x0010_0000 | PRESENT | WRITABLE | (1 << 8)
) as usize];
const _: [(); 0] = [(); kernel_pte_entry_valid(
    0x0010_0000 | PRESENT | WRITABLE | (1 << 40)
) as usize];
const _: [(); 0] = [(); kernel_pte_entry_valid(PRESENT | WRITABLE) as usize];
const _: [(); 1] = [(); mmio_pte_entry_valid_for_bits(
    0x0010_0000 | PRESENT | WRITABLE | PTE_NX, 36, true,
) as usize];
const _: [(); 0] = [(); mmio_pte_entry_valid_for_bits(
    0x0010_0000 | PRESENT | WRITABLE | PTE_NX, 36, false,
) as usize];
const _: [(); 1] = [(); mmio_pte_entry_valid_for_bits(
    0x0010_0000 | PRESENT | WRITABLE, 36, false,
) as usize];
const _: [(); 0] = [(); mmio_pte_entry_valid_for_bits(
    0x0010_0000 | PRESENT | WRITABLE, 36, true,
) as usize];

const _: [(); 1] = [(); kernel_pte_flags_supported(WRITABLE as u32) as usize];
const _: [(); 0] = [(); kernel_pte_flags_supported(PRESENT as u32) as usize];
const _: [(); 0] = [(); kernel_pte_flags_supported(1 << 2) as usize];
const _: [(); 0] = [(); kernel_pte_flags_supported(1 << 5) as usize];
const _: [(); 0] = [(); kernel_pte_flags_supported(1 << 6) as usize];
const _: [(); 0] = [(); kernel_pte_flags_supported(1 << 7) as usize];
const _: [(); 0] = [(); kernel_pte_flags_supported(1 << 8) as usize];
extern "C" {
    static _multiboot_start: u8;
    static _multiboot_end: u8;
    static _text_start: u8;
    static _text_end: u8;
    static _rodata_start: u8;
    static _rodata_end: u8;
    static _data_start: u8;
    static _data_end: u8;
    static _bss_start: u8;
    static _bss_end: u8;
}

fn linker_kernel_sections() -> KernelSections {
    KernelSections {
        multiboot: KernelSectionRange {
            start: core::ptr::addr_of!(_multiboot_start) as u32,
            end: core::ptr::addr_of!(_multiboot_end) as u32,
        },
        text: KernelSectionRange {
            start: core::ptr::addr_of!(_text_start) as u32,
            end: core::ptr::addr_of!(_text_end) as u32,
        },
        rodata: KernelSectionRange {
            start: core::ptr::addr_of!(_rodata_start) as u32,
            end: core::ptr::addr_of!(_rodata_end) as u32,
        },
        data: KernelSectionRange {
            start: core::ptr::addr_of!(_data_start) as u32,
            end: core::ptr::addr_of!(_data_end) as u32,
        },
        bss: KernelSectionRange {
            start: core::ptr::addr_of!(_bss_start) as u32,
            end: core::ptr::addr_of!(_bss_end) as u32,
        },
    }
}

#[repr(C, align(32))] struct Pdpt([u64; 4]);
#[repr(C, align(4096))] #[derive(Clone, Copy)] struct PageTable([u64; 512]);

// PAE hardware walks these objects directly. Keep the root and leaf-table
// representations pinned to their architectural sizes and alignment so a
// future field or wrapper change cannot silently invalidate CR3/PDE pointers.
const _: [(); 32] = [(); core::mem::size_of::<Pdpt>()];
const _: [(); 32] = [(); core::mem::align_of::<Pdpt>()];
const _: [(); 4096] = [(); core::mem::size_of::<PageTable>()];
const _: [(); 4096] = [(); core::mem::align_of::<PageTable>()];
const _: [(); 4] = [(); core::mem::size_of::<Pdpt>() / size_of::<u64>()];
const _: [(); 512] = [(); core::mem::size_of::<PageTable>() / size_of::<u64>()];
static mut PAGE_ROOT: Pdpt = Pdpt([0; 4]);
static mut KERNEL_PD: [PageTable; 4] = [PageTable([0; 512]); 4];
static mut IDENTITY_PT: [PageTable; IDENTITY_PT_COUNT] = [PageTable([0; 512]); IDENTITY_PT_COUNT];
static mut MMIO_PT: [PageTable; MMIO_PT_COUNT] = [PageTable([0; 512]); MMIO_PT_COUNT];
// 0 = uninitialized, 1 = initialization in progress, 2 = active. The
// intermediate state prevents concurrent callers from rebuilding live tables.
static PAGING_STATE: AtomicU8 = AtomicU8::new(0);
// Published before PAGING_STATE becomes active; live PTE operations use this width.
static PHYSICAL_ADDRESS_BITS: AtomicU8 = AtomicU8::new(0);
static NX_ENABLED: AtomicU8 = AtomicU8::new(0);
// Serialize shared MMIO PTE updates and mask local IRQs while holding the lock.
// This lock does not perform a remote TLB shootdown; the MMIO API remains BSP-only
// until per-CPU invalidation/IPI support is implemented.
static MMIO_MAPPING_LOCK: IrqSpinLock<()> = IrqSpinLock::new(());
// Serializes use of the one-page scratch mapping across complete copy operations.
static PHYSICAL_COPY_LOCK: IrqSpinLock<()> = IrqSpinLock::new(());
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PagingError { UnsupportedPae, UnsupportedPhysicalAddressWidth, InvalidStructures, InvalidKernelSections, NxEnableFailed, ControlRegisterActivationFailed, AlreadyInitialized }


const CR4_PAE: u32 = 1 << 5;
const CR0_WP: u32 = 1 << 16;
const CR0_PG: u32 = 1 << 31;

/// Require the architectural control-register state written by paging init.
/// Unrelated CR0/CR4 bits are preserved; CR3 must identify the exact PDPT.
const fn paging_control_registers_match(cr0: u32, cr3: u32, cr4: u32, root: u32) -> bool {
    cr4 & CR4_PAE != 0
        && cr3 == root
        && cr0 & (CR0_PG | CR0_WP) == (CR0_PG | CR0_WP)
}

const _: [(); 1] = [(); paging_control_registers_match(
    CR0_PG | CR0_WP, 0x0010_0020, CR4_PAE, 0x0010_0020,
) as usize];
const _: [(); 0] = [(); paging_control_registers_match(
    CR0_PG, 0x0010_0020, CR4_PAE, 0x0010_0020,
) as usize];
const _: [(); 0] = [(); paging_control_registers_match(
    CR0_PG | CR0_WP, 0x0010_0020, 0, 0x0010_0020,
) as usize];
const _: [(); 0] = [(); paging_control_registers_match(
    CR0_PG | CR0_WP, 0x0010_0020, CR4_PAE, 0x0010_0000,
) as usize];

/// The current PAE entry format reserves 36 physical-address bits; reject a
/// CPU that cannot implement that baseline before touching paging structures.
const fn physical_address_width_supported(bits: u8) -> bool {
    bits >= 36 && bits <= 52
}

const _: [(); 1] = [(); physical_address_width_supported(36) as usize];
const _: [(); 1] = [(); physical_address_width_supported(40) as usize];
const _: [(); 1] = [(); physical_address_width_supported(52) as usize];
const _: [(); 0] = [(); physical_address_width_supported(0) as usize];
const _: [(); 0] = [(); physical_address_width_supported(35) as usize];
const _: [(); 0] = [(); physical_address_width_supported(53) as usize];

/// Validate one hardware-consumed paging structure before its address is
/// truncated into a 32-bit page-table entry or the structure is modified.
/// The structure must also remain reachable through the kernel's identity map:
/// early paging maps only the first 256 MiB, not the entire 32-bit address space.
const IDENTITY_MAP_LIMIT: u64 =
    IDENTITY_PT_COUNT as u64 * 512 * PAGE_SIZE as u64;

const fn paging_structure_range_valid(address: u32, length: u32, alignment: u32) -> bool {
    if address == 0 || length == 0 || alignment == 0 || alignment & (alignment - 1) != 0 {
        return false;
    }
    address & (alignment - 1) == 0
        && (address as u64) + (length as u64) <= IDENTITY_MAP_LIMIT
}

const _: [(); 1] = [(); paging_structure_range_valid(0x0010_0000, 32, 32) as usize];
const _: [(); 1] = [(); paging_structure_range_valid(0x0010_1000, 4096, 4096) as usize];
const _: [(); 1] = [(); paging_structure_range_valid(0x0FFF_F000, 4096, 4096) as usize];
const _: [(); 0] = [(); paging_structure_range_valid(0, 32, 32) as usize];
const _: [(); 0] = [(); paging_structure_range_valid(0x0010_0001, 32, 32) as usize];
const _: [(); 0] = [(); paging_structure_range_valid(0x0010_1000, 4096, 8192) as usize];
const _: [(); 0] = [(); paging_structure_range_valid(0x0010_1000, 0, 4096) as usize];
const _: [(); 0] = [(); paging_structure_range_valid(0x0FFF_F000, 4097, 4096) as usize];
const _: [(); 0] = [(); paging_structure_range_valid(0x1000_0000, 32, 32) as usize];

/// Cache attributes must agree with the permanent identity alias for physical
/// pages inside the early 256 MiB map, which is installed as default write-back.
/// PWT/PCD are therefore allowed only for physical pages outside that alias.
const CACHE_POLICY_FLAGS: u32 = (1 << 3) | (1 << 4);

const fn kernel_pte_mapping_supported_for_bits(
    physical_address: u64, flags: u32, bits: u8,
) -> bool {
    if !physical_page_address_valid_for_bits(physical_address, bits)
        || !kernel_pte_flags_supported(flags) { return false; }
    physical_address >= IDENTITY_MAP_LIMIT || flags & CACHE_POLICY_FLAGS == 0
}

const fn kernel_pte_mapping_supported(physical_address: u64, flags: u32) -> bool {
    kernel_pte_mapping_supported_for_bits(physical_address, flags, 36)
}

const _: [(); 1] = [(); kernel_pte_mapping_supported(0x0010_0000, WRITABLE as u32) as usize];
const _: [(); 0] = [(); kernel_pte_mapping_supported(
    0x0010_0000, WRITABLE as u32 | (1 << 3)
) as usize];
const _: [(); 0] = [(); kernel_pte_mapping_supported(
    0x0010_0000, WRITABLE as u32 | (1 << 4)
) as usize];
const _: [(); 1] = [(); kernel_pte_mapping_supported(
    0x1000_0000, WRITABLE as u32 | (1 << 3) | (1 << 4)
) as usize];

/// Exhaustively cross-check cache-policy acceptance at the identity-map edge.
///
/// The identity map has default write-back attributes, so PWT/PCD aliases are
/// forbidden below its exclusive limit. Above that limit, all four caller
/// combinations (WB, WT, CD, WT+CD) remain valid when the physical page is
/// representable. Exercise the last identity page, the first two pages beyond
/// it, and the final physical page for each supported PAE address width.
const fn cache_policy_boundary_matrix_valid() -> bool {
    let widths = [36u8, 40u8, 52u8];
    let cache_flags = [0u32, 1 << 3, 1 << 4, (1 << 3) | (1 << 4)];
    let mut width_index = 0usize;
    while width_index < widths.len() {
        let bits = widths[width_index];
        let addresses = [
            IDENTITY_MAP_LIMIT - PAGE_SIZE as u64,
            IDENTITY_MAP_LIMIT,
            IDENTITY_MAP_LIMIT + PAGE_SIZE as u64,
            (1u64 << bits) - PAGE_SIZE as u64,
        ];
        let mut address_index = 0usize;
        while address_index < addresses.len() {
            let address = addresses[address_index];
            let mut flags_index = 0usize;
            while flags_index < cache_flags.len() {
                let cache = cache_flags[flags_index];
                let flags = WRITABLE as u32 | cache;
                let expected = physical_page_address_valid_for_bits(address, bits)
                    && (address >= IDENTITY_MAP_LIMIT || cache == 0);
                if kernel_pte_mapping_supported_for_bits(address, flags, bits) != expected
                    || kernel_pte_entry_valid_for_bits(address | PRESENT | flags as u64, bits)
                        != expected
                {
                    return false;
                }
                // Global mappings are not enabled by this paging setup and
                // must remain rejected on both sides of the cache-policy edge.
                if kernel_pte_mapping_supported_for_bits(
                    address, flags | (1 << 8), bits,
                ) {
                    return false;
                }
                flags_index += 1;
            }
            address_index += 1;
        }
        width_index += 1;
    }
    true
}

const _: [(); 1] = [(); cache_policy_boundary_matrix_valid() as usize];
const _: [(); 0] = [(); kernel_pte_mapping_supported(
    0x0010_0000, WRITABLE as u32 | (1 << 8)
) as usize];
const _: [(); 1] = [(); kernel_pte_entry_valid(
    0x0010_0000 | PRESENT | WRITABLE | ACCESSED | DIRTY
) as usize];
const _: [(); 0] = [(); kernel_pte_entry_valid(
    0x0010_0000 | PRESENT | WRITABLE | (1 << 3)
) as usize];
const _: [(); 0] = [(); kernel_pte_entry_valid(
    0x0010_0000 | PRESENT | WRITABLE | (1 << 4)
) as usize];
const _: [(); 1] = [(); kernel_pte_entry_valid(
    0x1000_0000 | PRESENT | WRITABLE | (1 << 3) | ACCESSED
) as usize];

/// Check both ends of every reserved 2 MiB MMIO page table. This proves
/// that each table's first and final PTE resolve to the expected table/page
/// pair, including every transition between adjacent tables.
const fn mmio_table_boundaries_are_contiguous() -> bool {
    let mut table = 0usize;
    while table < MMIO_PT_COUNT {
        let table_base = MMIO_BASE as u64
            + table as u64 * 512 * PAGE_SIZE as u64;
        if table_base > u32::MAX as u64
            || !mmio_page_indices_match(table_base as u32, table, 0)
        {
            return false;
        }
        let last_page = table_base + 511 * PAGE_SIZE as u64;
        if last_page > u32::MAX as u64
            || !mmio_page_indices_match(last_page as u32, table, 511)
        {
            return false;
        }
        table += 1;
    }
    true
}

const _: [(); 1] = [(); mmio_table_boundaries_are_contiguous() as usize];

/// Resolve an aligned virtual address to its reserved MMIO page-table indices.
/// This is pure validation: it does not dereference page-table memory.
const fn mmio_page_indices(virtual_address: u32) -> Option<(usize, usize)> {
    if virtual_address < MMIO_BASE || virtual_address & (PAGE_SIZE - 1) != 0 {
        return None;
    }
    let pdpt_index = (virtual_address >> 30) as usize;
    let pd_index = ((virtual_address >> 21) & 0x1FF) as usize;
    let pt_index = ((virtual_address >> 12) & 0x1FF) as usize;
    if pdpt_index != 3 || pd_index < MMIO_FIRST_PDE {
        return None;
    }
    let table_index = pd_index - MMIO_FIRST_PDE;
    if table_index >= MMIO_PT_COUNT {
        return None;
    }
    Some((table_index, pt_index))
}

/// Compare resolved MMIO indices without relying on const PartialEq
/// implementations for Option and tuple types.
const fn mmio_page_indices_match(
    virtual_address: u32,
    expected_table: usize,
    expected_page: usize,
) -> bool {
    match mmio_page_indices(virtual_address) {
        Some((table, page)) => table == expected_table && page == expected_page,
        None => false,
    }
}

// Compile-time boundary checks pin exact table/PTE indices at the start,
// across a 2 MiB page-table boundary, and at the end of the MMIO window.
const _: [(); 1] = [(); mmio_page_indices_match(MMIO_BASE, 0, 0) as usize];
const _: [(); 1] = [(); mmio_page_indices_match(MMIO_BASE + 0x001F_F000, 0, 511) as usize];
const _: [(); 1] = [(); mmio_page_indices_match(MMIO_BASE + 0x0020_0000, 1, 0) as usize];
const _: [(); 1] = [(); mmio_page_indices_match(0xFFFF_F000, MMIO_PT_COUNT - 1, 511) as usize];
const _: [(); 0] = [(); mmio_page_indices(MMIO_BASE - PAGE_SIZE).is_some() as usize];
const _: [(); 0] = [(); mmio_page_indices(MMIO_BASE + 1).is_some() as usize];
const _: [(); 0] = [(); mmio_page_indices(0xEFFF_FFFF).is_some() as usize];
// The final byte of the 32-bit virtual space is not a page-aligned MMIO address.
const _: [(); 0] = [(); mmio_page_indices(0xFFFF_FFFF).is_some() as usize];

/// Validate a page-aligned MMIO virtual run without touching page-table memory.
/// The private physical-copy slot is excluded even when it is only the final
/// page of a request. Keeping batches bounded also bounds lock/TLB work.
const fn mmio_page_run_valid(virtual_address: u32, page_count: usize) -> bool {
    if page_count == 0 || page_count > MAX_MMIO_BATCH_PAGES
        || virtual_address & (PAGE_SIZE - 1) != 0
    {
        return false;
    }
    let span = match (page_count as u64 - 1).checked_mul(PAGE_SIZE as u64) {
        Some(value) => value,
        None => return false,
    };
    let last = match (virtual_address as u64).checked_add(span) {
        Some(value) if value <= u32::MAX as u64 => value as u32,
        _ => return false,
    };
    if virtual_address <= PHYSICAL_COPY_VIRTUAL && PHYSICAL_COPY_VIRTUAL <= last {
        return false;
    }
    mmio_page_indices(virtual_address).is_some()
        && mmio_page_indices(last).is_some()
}

const _: [(); 1] = [(); mmio_page_run_valid(MMIO_BASE, 1) as usize];
const _: [(); 1] = [(); mmio_page_run_valid(MMIO_BASE + 0x001F_F000, 2) as usize];
const _: [(); 1] = [(); mmio_page_run_valid(0xFFFF_D000 - 15 * PAGE_SIZE, 16) as usize];
const _: [(); 0] = [(); mmio_page_run_valid(MMIO_BASE, 0) as usize];
const _: [(); 0] = [(); mmio_page_run_valid(MMIO_BASE, MAX_MMIO_BATCH_PAGES + 1) as usize];
const _: [(); 0] = [(); mmio_page_run_valid(MMIO_BASE + 1, 1) as usize];
const _: [(); 0] = [(); mmio_page_run_valid(0xFFFF_F000, 2) as usize];
const _: [(); 0] = [(); mmio_page_run_valid(PHYSICAL_COPY_VIRTUAL - PAGE_SIZE, 2) as usize];

/// Keep range operations bounded because they hold the IRQ-safe mapping lock.
const fn mmio_permission_page_count_valid(page_count: u64) -> bool {
    page_count != 0 && page_count <= MAX_MMIO_PERMISSION_RANGE_PAGES
}

const _: [(); 1] = [(); mmio_permission_page_count_valid(1) as usize];
const _: [(); 1] = [(); mmio_permission_page_count_valid(MAX_MMIO_PERMISSION_RANGE_PAGES) as usize];
const _: [(); 0] = [(); mmio_permission_page_count_valid(0) as usize];
const _: [(); 0] = [(); mmio_permission_page_count_valid(MAX_MMIO_PERMISSION_RANGE_PAGES + 1) as usize];

/// Calculate the exact page coverage for a non-empty 32-bit virtual byte range.
/// Returns (first page, last page, byte offset, page count) with checked arithmetic.
const fn mmio_virtual_range_bounds(
    virtual_address: u32,
    length: u64,
) -> Option<(u32, u32, u64, u64)> {
    if length == 0 {
        return None;
    }
    let last_virtual = match (virtual_address as u64).checked_add(length - 1) {
        Some(value) if value <= u32::MAX as u64 => value,
        _ => return None,
    };
    let first_page = virtual_address & !(PAGE_SIZE - 1);
    let last_page = (last_virtual as u32) & !(PAGE_SIZE - 1);
    let offset = (virtual_address & (PAGE_SIZE - 1)) as u64;
    let covered_bytes = match offset.checked_add(length) {
        Some(value) => value,
        None => return None,
    };
    let rounded = match covered_bytes.checked_add(PAGE_SIZE as u64 - 1) {
        Some(value) => value,
        None => return None,
    };
    Some((first_page, last_page, offset, rounded / PAGE_SIZE as u64))
}

const _: [(); 1] = [(); match mmio_virtual_range_bounds(MMIO_BASE, 16 * PAGE_SIZE as u64) {
    Some((first, last, offset, count)) =>
        first == MMIO_BASE && last == MMIO_BASE + 15 * PAGE_SIZE
            && offset == 0 && mmio_permission_page_count_valid(count),
    None => false,
} as usize];
const _: [(); 1] = [(); match mmio_virtual_range_bounds(
    MMIO_BASE + 1, 16 * PAGE_SIZE as u64 - 1,
) {
    Some((_, _, offset, count)) =>
        offset == 1 && mmio_permission_page_count_valid(count),
    None => false,
} as usize];
const _: [(); 0] = [(); match mmio_virtual_range_bounds(
    MMIO_BASE + 1, 16 * PAGE_SIZE as u64,
) {
    Some((_, _, _, count)) => mmio_permission_page_count_valid(count),
    None => false,
} as usize];
const _: [(); 0] = [(); mmio_virtual_range_bounds(u32::MAX - 3, 8).is_some() as usize];

const _: [(); 1] = [(); match mmio_virtual_range_bounds(u32::MAX, 1) {
    Some((first, last, offset, count)) =>
        first == 0xFFFF_F000 && last == 0xFFFF_F000
            && offset == PAGE_SIZE as u64 - 1 && count == 1,
    None => false,
} as usize];
const _: [(); 1] = [(); match mmio_virtual_range_bounds(
    0xFFFF_F000, PAGE_SIZE as u64,
) {
    Some((first, last, offset, count)) =>
        first == 0xFFFF_F000 && last == 0xFFFF_F000
            && offset == 0 && count == 1,
    None => false,
} as usize];
const _: [(); 0] = [(); mmio_virtual_range_bounds(
    0xFFFF_F000, PAGE_SIZE as u64 + 1,
).is_some() as usize];
const _: [(); 1] = [(); match mmio_virtual_range_bounds(
    0xFFFF_EFFF, 2,
) {
    Some((first, last, offset, count)) =>
        first == 0xFFFF_E000 && last == 0xFFFF_F000
            && offset == PAGE_SIZE as u64 - 1 && count == 2,
    None => false,
} as usize];
const _: [(); 1] = [(); match mmio_virtual_range_bounds(
    0xFFFF_EFFF, 4097,
) {
    Some((first, last, offset, count)) =>
        first == 0xFFFF_E000 && last == 0xFFFF_F000
            && offset == PAGE_SIZE as u64 - 1 && count == 2,
    None => false,
} as usize];


#[inline] unsafe fn table_ptr(table: *mut PageTable) -> *mut u64 { core::ptr::addr_of_mut!((*table).0).cast::<u64>() }
#[inline] unsafe fn write_entry(table: *mut u64, index: usize, value: u64) { table.add(index).write_volatile(value); }
/// Enable EFER.NXE only after CPUID has confirmed both NX and MSR support.
#[cfg(target_arch = "x86")]
unsafe fn enable_nx_if_supported(nx_supported: bool, msr_supported: bool) -> Result<bool, PagingError> {
    if !nx_supported || !msr_supported {
        return Ok(false);
    }
    let original = read_efer();
    write_efer(original | EFER_NXE);
    let observed = read_efer();
    if observed & EFER_NXE != 0 {
        return Ok(true);
    }
    // Fail closed and preserve the firmware/bootloader EFER value if the
    // processor does not retain the requested enable bit.
    write_efer(original);
    if read_efer() != original {
        return Err(PagingError::NxEnableFailed);
    }
    Err(PagingError::NxEnableFailed)
}

#[cfg(target_arch = "x86")]
unsafe fn read_efer() -> u64 {
    let low: u32;
    let high: u32;
    asm!(
        "rdmsr",
        in("ecx") IA32_EFER,
        out("eax") low,
        out("edx") high,
        options(nostack, preserves_flags),
    );
    ((high as u64) << 32) | low as u64
}

#[cfg(target_arch = "x86")]
unsafe fn write_efer(value: u64) {
    asm!(
        "wrmsr",
        in("ecx") IA32_EFER,
        in("eax") value as u32,
        in("edx") (value >> 32) as u32,
        options(nostack, preserves_flags),
    );
}

#[cfg(not(target_arch = "x86"))]
unsafe fn enable_nx_if_supported(_nx_supported: bool, _msr_supported: bool) -> Result<bool, PagingError> {
    Ok(false)
}

/// Build and activate the kernel's initial PAE page tables.
///
/// # Safety
/// The caller must pass `true` only after confirming CPU PAE support, must
/// invoke initialization before relying on these mappings, and must ensure
/// the page-table structures and currently executing kernel image are
/// identity-addressable while CR3 and CR0 are updated. This routine replaces
/// the active address space and is not safe to call again after paging users
/// have started relying on the existing mappings.
pub unsafe fn init(pae_supported: bool, physical_address_bits: u8, nx_supported: bool, msr_supported: bool) -> Result<(), PagingError> {
    if !pae_supported { return Err(PagingError::UnsupportedPae); }
    if !physical_address_width_supported(physical_address_bits) {
        return Err(PagingError::UnsupportedPhysicalAddressWidth);
    }
    if PAGING_STATE.compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed).is_err() {
        return Err(PagingError::AlreadyInitialized);
    }
    let kernel_sections = linker_kernel_sections();
    if !kernel_sections_valid(kernel_sections) {
        PAGING_STATE.store(0, Ordering::Release);
        return Err(PagingError::InvalidKernelSections);
    }
    let root_address = core::ptr::addr_of!(PAGE_ROOT) as u32;
    let kernel_pd_address = core::ptr::addr_of!(KERNEL_PD) as u32;
    let identity_pt_address = core::ptr::addr_of!(IDENTITY_PT) as u32;
    let mmio_pt_address = core::ptr::addr_of!(MMIO_PT) as u32;
    // Every object consumed by a hardware page walk must fit completely in
    // the early identity-mapped 256 MiB window and meet its architectural
    // alignment. Validate all structures before clearing even the first table.
    if !paging_structure_range_valid(root_address, core::mem::size_of::<Pdpt>() as u32, 32)
        || !paging_structure_range_valid(
            kernel_pd_address,
            core::mem::size_of_val(&KERNEL_PD) as u32,
            PAGE_SIZE,
        )
        || !paging_structure_range_valid(
            identity_pt_address,
            core::mem::size_of_val(&IDENTITY_PT) as u32,
            PAGE_SIZE,
        )
        || !paging_structure_range_valid(
            mmio_pt_address,
            core::mem::size_of_val(&MMIO_PT) as u32,
            PAGE_SIZE,
        )
    {
        PAGING_STATE.store(0, Ordering::Release);
        return Err(PagingError::InvalidStructures);
    }
    let nx_enabled = match enable_nx_if_supported(nx_supported, msr_supported) {
        Ok(enabled) => enabled,
        Err(error) => { PAGING_STATE.store(0, Ordering::Release); return Err(error); }
    };
    let pdpt = core::ptr::addr_of_mut!(PAGE_ROOT.0).cast::<u64>();
    for i in 0..4 {
        write_entry(pdpt, i, 0);
        let pd = core::ptr::addr_of_mut!(KERNEL_PD).cast::<PageTable>().add(i);
        for j in 0..512 { write_entry(table_ptr(pd), j, 0); }
    }
    for i in 0..IDENTITY_PT_COUNT {
        let pt = core::ptr::addr_of_mut!(IDENTITY_PT).cast::<PageTable>().add(i);
        for page in 0..512 {
            let physical = ((i * 512 + page) as u64) * PAGE_SIZE as u64;
            write_entry(
                table_ptr(pt),
                page,
                identity_pte_for_sections(physical, kernel_sections, nx_enabled),
            );
        }
        let pd = core::ptr::addr_of_mut!(KERNEL_PD).cast::<PageTable>();
        write_entry(table_ptr(pd), i, (pt as u32 as u64 & ADDRESS_MASK) | PRESENT | WRITABLE);
    }
    // Explicitly reset every MMIO PTE before publishing the page-directory
    // entries. This keeps initialization deterministic if paging is rebuilt
    // before any subsystem starts using the MMIO window.
    for i in 0..MMIO_PT_COUNT {
        let pt = core::ptr::addr_of_mut!(MMIO_PT).cast::<PageTable>().add(i);
        for page in 0..512 {
            write_entry(table_ptr(pt), page, 0);
        }
        let pd = core::ptr::addr_of_mut!(KERNEL_PD).cast::<PageTable>().add(3);
        write_entry(table_ptr(pd), MMIO_FIRST_PDE + i, (pt as u32 as u64 & ADDRESS_MASK) | PRESENT | WRITABLE);
    }
    let pd_base = core::ptr::addr_of_mut!(KERNEL_PD).cast::<PageTable>();
    // Publish only the directories currently backed by mappings:
    // PD0 contains the identity map and PD3 contains the MMIO window.
    // Keep PD1 and PD2 absent in the PDPT, matching the audited layout.
    for i in [0usize, 3usize] {
        let pd = pd_base.add(i);
        write_entry(pdpt, i, (pd as u32 as u64 & ADDRESS_MASK) | PRESENT);
    }
    let mut cr4: u32;
    asm!("mov {0:e}, cr4", out(reg) cr4, options(nomem, nostack, preserves_flags));
    cr4 |= CR4_PAE;
    asm!("mov cr4, {0:e}", in(reg) cr4, options(nostack, preserves_flags));
    let mut observed_cr4: u32;
    asm!("mov {0:e}, cr4", out(reg) observed_cr4, options(nomem, nostack, preserves_flags));

    asm!("mov cr3, {0:e}", in(reg) root_address, options(nostack, preserves_flags));
    let mut observed_cr3: u32;
    asm!("mov {0:e}, cr3", out(reg) observed_cr3, options(nomem, nostack, preserves_flags));

    let mut cr0: u32;
    asm!("mov {0:e}, cr0", out(reg) cr0, options(nomem, nostack, preserves_flags));
    cr0 |= CR0_PG | CR0_WP;
    asm!("mov cr0, {0:e}", in(reg) cr0, options(nostack, preserves_flags));
    let mut observed_cr0: u32;
    asm!("mov {0:e}, cr0", out(reg) observed_cr0, options(nomem, nostack, preserves_flags));

    if !paging_control_registers_match(
        observed_cr0, observed_cr3, observed_cr4, root_address,
    ) {
        // Never permit a retry against potentially active or partially activated
        // paging hardware. The caller treats this dedicated error as fatal.
        PAGING_STATE.store(3, Ordering::Release);
        return Err(PagingError::ControlRegisterActivationFailed);
    }
    // Serialize instruction fetch after enabling paging and supervisor write protection.
    asm!("jmp 2f; 2:", options(nostack));
    PHYSICAL_ADDRESS_BITS.store(physical_address_bits, Ordering::Release);
    NX_ENABLED.store(nx_enabled as u8, Ordering::Release);
    PAGING_STATE.store(2, Ordering::Release);
    Ok(())
}
/// Report whether the kernel's PAE address space is fully active.
#[inline]
pub fn paging_is_active() -> bool {
    PAGING_STATE.load(Ordering::Acquire) == 2
}

/// Report whether EFER.NXE was successfully enabled during paging setup.
pub fn nx_enabled() -> bool {
    paging_is_active() && NX_ENABLED.load(Ordering::Acquire) == 1
}


/**
 * Copy a bounded physical byte range through a dedicated temporary MMIO mapping.
 *
 * The operation maps one physical page at a time, reads bytes with volatile
 * accesses, and removes each temporary mapping before advancing. It does not
 * assume that firmware memory is inside the early identity map and never
 * returns a direct physical pointer. The destination is caller-owned storage.
 *
 * The destination is caller-owned storage. A destination that overlaps the
 * private scratch virtual page is rejected before the copy lock is acquired.
 *
 * # Safety
 * The complete physical range must be readable RAM or firmware memory reserved
 * by the platform and must remain stable for the duration of the copy. The
 * destination slice must describe valid writable memory for its full length
 * and must not physically alias the source range through any mapping other than
 * the low identity map (identity-map overlap is rejected automatically).
 * Call only from boot/foreground context, never from an IRQ handler. The caller
 * must not independently map the reserved scratch page.
 */
pub unsafe fn copy_physical_range(
    physical_address: u64,
    destination: &mut [u8],
) -> bool {
    if PAGING_STATE.load(Ordering::Acquire) != 2 {
        return false;
    }
    let bits = PHYSICAL_ADDRESS_BITS.load(Ordering::Acquire);
    let destination_address = destination.as_mut_ptr() as usize;
    if !physical_copy_range_valid(physical_address, destination.len(), bits)
        || !physical_copy_destination_disjoint(destination_address, destination.len())
        || !physical_copy_destination_disjoint_from_source(
            destination_address, destination.len(), physical_address,
        )
    {
        return false;
    }

    let _copy_guard = PHYSICAL_COPY_LOCK.lock();
    let mut copied = 0usize;
    while copied < destination.len() {
        let current = match physical_address.checked_add(copied as u64) {
            Some(value) => value,
            None => return false,
        };
        let page_address = current & !(PAGE_SIZE as u64 - 1);
        let page_offset = (current & (PAGE_SIZE as u64 - 1)) as usize;
        let chunk = core::cmp::min(
            PAGE_SIZE as usize - page_offset,
            destination.len() - copied,
        );
        if !unsafe { map_physical_copy_page(page_address) } {
            return false;
        }
        let source = (PHYSICAL_COPY_VIRTUAL as *const u8).wrapping_add(page_offset);
        for index in 0..chunk {
            destination[copied + index] = unsafe { source.add(index).read_volatile() };
        }
        if !unsafe { unmap_physical_copy_page() } {
            return false;
        }
        copied += chunk;
    }
    true
}

/// Differentially verify physical-copy alias rejection around the identity-map edge.
fn physical_copy_alias_self_test() -> bool {
    const EDGE_WINDOW: u64 = 16;
    const SAMPLE_COUNT: u64 = EDGE_WINDOW * 2 + 1;
    let first = IDENTITY_MAP_LIMIT - EDGE_WINDOW;

    for destination_offset in 0..SAMPLE_COUNT {
        let destination = first + destination_offset;
        for source_offset in 0..SAMPLE_COUNT {
            let physical_address = first + source_offset;
            for length in 1..=EDGE_WINDOW {
                let destination_end = destination + length;
                let source_end = physical_address + length;
                let identity_destination_end = core::cmp::min(
                    destination_end,
                    IDENTITY_MAP_LIMIT,
                );
                let expected_disjoint = destination >= IDENTITY_MAP_LIMIT
                    || identity_destination_end <= physical_address
                    || destination >= source_end;
                let actual_disjoint = physical_copy_destination_disjoint_from_source(
                    destination as usize,
                    length as usize,
                    physical_address,
                );
                if actual_disjoint != expected_disjoint {
                    return false;
                }
            }
        }
    }
    true
}

/// Exercise physical-range copying across a page boundary and verify that
/// temporary mappings release their allocator pins before frames are freed.
fn physical_copy_self_test() -> bool {
    const COPY_OFFSET: usize = PAGE_SIZE as usize - 11;
    const COPY_LENGTH: usize = 32;
    // Invalid requests must fail before touching the reserved scratch PTE.
    let mut empty_destination = [];
    let mut invalid_probe = [0u8; 1];
    let alias_policy_valid = physical_copy_alias_self_test();
    let invalid_requests_rejected = unsafe {
        !copy_physical_range(0, &mut invalid_probe)
            && !copy_physical_range(1, &mut empty_destination)
            && !copy_physical_range(1u64 << 52, &mut invalid_probe)
    } && mapped_kernel_page(PHYSICAL_COPY_VIRTUAL).is_none();

    // An identity-mapped destination may otherwise alias the physical source.
    // Forward copying such an overlapping range can repeatedly overwrite the
    // next source byte, so reject it before the scratch PTE is installed.
    let Some(overlap_probe) = crate::memory::allocate_frame() else {
        return false;
    };
    let overlap_pattern = [0x13u8, 0x27, 0x3B, 0x4F, 0x63, 0x77, 0x8B, 0x9F, 0xB3];
    for (index, value) in overlap_pattern.iter().copied().enumerate() {
        unsafe {
            (overlap_probe as *mut u8).add(64 + index).write_volatile(value);
        }
    }
    let overlap_destination = unsafe {
        core::slice::from_raw_parts_mut((overlap_probe as *mut u8).add(65), 8)
    };
    let overlap_rejected = !unsafe {
        copy_physical_range(overlap_probe as u64 + 64, overlap_destination)
    } && (0..overlap_pattern.len()).all(|index| unsafe {
        (overlap_probe as *const u8).add(64 + index).read_volatile()
            == overlap_pattern[index]
    }) && mapped_kernel_page(PHYSICAL_COPY_VIRTUAL).is_none();
    let overlap_unpinned = crate::memory::allocated_frame_mapping_refs_match(
        overlap_probe as u64, 0,
    );
    let overlap_released = overlap_unpinned && crate::memory::free_frame(overlap_probe);
    if !overlap_rejected || !overlap_released {
        return false;
    }

    // The scratch slot is not part of the public MMIO mapping contract:
    // public map/unmap calls must not be able to steal or tear it down.
    let Some(scratch_probe) = crate::memory::allocate_frame() else {
        return false;
    };
    let public_map_rejected = !unsafe {
        map_kernel_page(PHYSICAL_COPY_VIRTUAL, scratch_probe as u64, 0)
    } && !unsafe {
        map_kernel_page(PHYSICAL_COPY_VIRTUAL + 1, scratch_probe as u64, 0)
    } && mapped_kernel_page(PHYSICAL_COPY_VIRTUAL).is_none()
        && crate::memory::allocated_frame_mapping_refs_match(scratch_probe as u64, 0);
    let internal_map = unsafe { map_physical_copy_page(scratch_probe as u64) };
    // The scratch mapping makes this a valid writable slice, but the copy API
    // must reject it before acquiring its lock or changing the live PTE.
    let mut scratch_alias = unsafe {
        core::slice::from_raw_parts_mut(PHYSICAL_COPY_VIRTUAL as *mut u8, 1)
    };
    let scratch_destination_rejected = internal_map
        && !unsafe { copy_physical_range(scratch_probe as u64, &mut scratch_alias) }
        && mapped_kernel_page(PHYSICAL_COPY_VIRTUAL) == Some((scratch_probe as u64, 0));
    let public_permissions_rejected = internal_map
        && !unsafe { set_kernel_page_writable(PHYSICAL_COPY_VIRTUAL, true) }
        && !unsafe { set_kernel_page_writable(PHYSICAL_COPY_VIRTUAL + 1, true) }
        && !unsafe {
            set_kernel_range_writable(PHYSICAL_COPY_VIRTUAL - 1, 2, true)
        }
        && mapped_kernel_page(PHYSICAL_COPY_VIRTUAL)
            == Some((scratch_probe as u64, 0));
    let public_unmap_rejected = internal_map
        && !unsafe { unmap_kernel_page(PHYSICAL_COPY_VIRTUAL) }
        && !unsafe { unmap_kernel_page(PHYSICAL_COPY_VIRTUAL + 1) }
        && mapped_kernel_page(PHYSICAL_COPY_VIRTUAL).is_some();
    let internal_unmap = if internal_map {
        unsafe { unmap_physical_copy_page() }
    } else {
        false
    };
    let scratch_probe_unpinned = crate::memory::allocated_frame_mapping_refs_match(
        scratch_probe as u64, 0,
    );
    let scratch_probe_released = scratch_probe_unpinned
        && crate::memory::free_frame(scratch_probe);
    if !public_map_rejected || !scratch_destination_rejected
        || !public_permissions_rejected || !public_unmap_rejected
        || !internal_unmap || !scratch_probe_released
    {
        return false;
    }

    let Some(start) = crate::memory::allocate_contiguous_frames(2, 1) else {
        return false;
    };
    let mut expected = [0u8; COPY_LENGTH];
    let mut observed = [0u8; COPY_LENGTH];
    for index in 0..COPY_LENGTH {
        expected[index] = (index as u8).wrapping_mul(7).wrapping_add(3);
        unsafe {
            ((start as *mut u8).add(COPY_OFFSET + index)).write_volatile(expected[index]);
        }
    }
    let copied = unsafe {
        copy_physical_range(start as u64 + COPY_OFFSET as u64, &mut observed)
    };
    let bytes_match = observed == expected;
    let first_unpinned = crate::memory::allocated_frame_mapping_refs_match(start as u64, 0);
    let second_unpinned = crate::memory::allocated_frame_mapping_refs_match(
        (start + PAGE_SIZE) as u64, 0,
    );
    let scratch_unmapped = mapped_kernel_page(PHYSICAL_COPY_VIRTUAL).is_none();
    let released = first_unpinned && second_unpinned && scratch_unmapped
        && crate::memory::free_contiguous_frames(start, 2);
    let small_copy_valid = alias_policy_valid && invalid_requests_rejected
        && copied && bytes_match && released
        && mapped_kernel_page_count() == Some(0);
    small_copy_valid && physical_copy_max_range_self_test()
}
/// Exercise the exact 64 KiB physical-copy limit without placing large buffers
/// on the boot stack. The destination uses allocator-backed identity-mapped RAM.
fn physical_copy_max_range_self_test() -> bool {
    const PAGE_COUNT: usize = MAX_PHYSICAL_COPY_BYTES / PAGE_SIZE as usize;
    const SOURCE_PAGES: usize = PAGE_COUNT + 1;
    const DESTINATION_PAGES: usize = PAGE_COUNT + 1;
    const SOURCE_OFFSET: usize = 73;
    let baseline = crate::memory::free_frame_count();

    // A nonzero source offset forces the maximum-length request to cross
    // seventeen physical pages rather than the sixteen used by an aligned run.
    let Some(source) = crate::memory::allocate_contiguous_frames(SOURCE_PAGES, 1) else {
        return false;
    };
    let Some(destination) =
        crate::memory::allocate_contiguous_frames(DESTINATION_PAGES, 1)
    else {
        let _ = crate::memory::free_contiguous_frames(source, SOURCE_PAGES);
        return false;
    };

    // A byte pattern that varies across both low and high offset bits catches
    // page-fragment, loop-boundary, and stale-scratch-page copy errors.
    for offset in 0..MAX_PHYSICAL_COPY_BYTES {
        let value = (offset as u8)
            .wrapping_mul(37)
            .wrapping_add((offset >> 8) as u8)
            .wrapping_add((offset >> 12) as u8);
        unsafe {
            (source as *mut u8).add(SOURCE_OFFSET + offset).write_volatile(value);
        }
    }

    let destination_bytes = unsafe {
        core::slice::from_raw_parts_mut(
            destination as *mut u8,
            MAX_PHYSICAL_COPY_BYTES + 1,
        )
    };
    destination_bytes.fill(0xA5);

    let exact_copy = unsafe {
        copy_physical_range(
            source as u64 + SOURCE_OFFSET as u64,
            &mut destination_bytes[..MAX_PHYSICAL_COPY_BYTES],
        )
    };
    let exact_copy_matches = exact_copy
        && (0..MAX_PHYSICAL_COPY_BYTES).all(|offset| {
            let expected = (offset as u8)
                .wrapping_mul(37)
                .wrapping_add((offset >> 8) as u8)
                .wrapping_add((offset >> 12) as u8);
            unsafe {
                (destination as *const u8).add(offset).read_volatile() == expected
            }
        });

    // Poison the entire destination again before the oversized request.
    // Checking only the final guard byte would miss a faulty implementation
    // that copied a prefix and then rejected the remaining byte.
    for offset in 0..=MAX_PHYSICAL_COPY_BYTES {
        unsafe {
            (destination as *mut u8).add(offset).write_volatile(0x5A);
        }
    }
    let oversized_copy_rejected = !unsafe {
        copy_physical_range(source as u64, destination_bytes)
    };
    let oversized_destination_unchanged = (0..=MAX_PHYSICAL_COPY_BYTES).all(|offset| {
        unsafe { (destination as *const u8).add(offset).read_volatile() == 0x5A }
    });
    let oversized_rejected = oversized_copy_rejected
        && oversized_destination_unchanged
        && mapped_kernel_page(PHYSICAL_COPY_VIRTUAL).is_none();

    let scratch_empty = mapped_kernel_page(PHYSICAL_COPY_VIRTUAL).is_none();
    let source_unpinned = (0..SOURCE_PAGES).all(|index| {
        crate::memory::allocated_frame_mapping_refs_match(
            source as u64 + index as u64 * PAGE_SIZE as u64,
            0,
        )
    });
    let destination_unpinned = (0..DESTINATION_PAGES).all(|index| {
        crate::memory::allocated_frame_mapping_refs_match(
            destination as u64 + index as u64 * PAGE_SIZE as u64,
            0,
        )
    });

    let source_released = scratch_empty && source_unpinned
        && crate::memory::free_contiguous_frames(source, SOURCE_PAGES);
    let destination_released = destination_unpinned
        && crate::memory::free_contiguous_frames(destination, DESTINATION_PAGES);

    exact_copy_matches
        && oversized_rejected
        && scratch_empty
        && source_unpinned
        && destination_unpinned
        && source_released
        && destination_released
        && crate::memory::free_frame_count() == baseline
        && crate::memory::invariants_hold()
}


/// Map one page in the reserved MMIO window with supervisor-only permissions.
///
/// Unsupported PTE bits (including present, user/supervisor and global) are
/// rejected rather than silently discarded. Present is set by this routine;
/// global mappings are unavailable because initialization does not enable PGE.
/// Physical pages in the permanent 256 MiB identity map retain its default
/// write-back cache policy; PWT/PCD aliases are rejected for those pages.
/// # Safety
/// Paging must have been initialized by `init`. The caller must own or
/// otherwise reserve the physical page for the full lifetime of this mapping,
/// ensure no conflicting alias violates the kernel's memory/cache policy, and
/// avoid freeing or repurposing the page until it has been unmapped. The
/// reserved MMIO virtual window must not be used for unrelated allocations.
/// This implementation invalidates only the calling CPU's TLB. Until remote TLB
/// shootdowns exist, the caller must ensure no other CPU can access this virtual
/// address or retain a cached translation while the mapping is installed/changed.
pub unsafe fn map_kernel_page(virtual_address: u32, physical_address: u64, flags: u32) -> bool {
    // Mapping APIs operate on page bases. Reject offsets instead of letting
    // an unaligned alias bypass the reserved scratch-page ownership check.
    if virtual_address & (PAGE_SIZE - 1) != 0
        || virtual_address == PHYSICAL_COPY_VIRTUAL {
        return false;
    }
    unsafe { map_kernel_page_inner(virtual_address, physical_address, flags) }
}

/// Atomically map a bounded run of physically contiguous pages into the MMIO window.
///
/// Every destination PTE must be completely empty and every physical frame
/// must pass the same supervisor/cache/NX policy as a single-page mapping.
/// Allocator mapping references are acquired as one transaction before any
/// PTE is published. A failure leaves every destination slot and reference
/// count unchanged.
///
/// # Safety
/// Paging must be active. The caller must own or reserve the complete physical
/// run, coordinate all virtual-address users, and ensure no remote CPU can
/// retain a cached translation. This performs local TLB invalidation only and
/// is BSP/single-core only.
pub unsafe fn map_kernel_pages(
    virtual_address: u32,
    physical_address: u64,
    page_count: usize,
    flags: u32,
) -> bool {
    if !mmio_page_run_valid(virtual_address, page_count)
        || physical_address == 0
        || physical_address & (PAGE_SIZE as u64 - 1) != 0
        || PAGING_STATE.load(Ordering::Acquire) != 2
    {
        return false;
    }
    let _mapping_guard = MMIO_MAPPING_LOCK.lock();
    if PAGING_STATE.load(Ordering::Acquire) != 2 {
        return false;
    }
    let bits = PHYSICAL_ADDRESS_BITS.load(Ordering::Acquire);
    if !physical_page_run_valid_for_bits(physical_address, page_count, bits) {
        return false;
    }
    let tables = unsafe { core::ptr::addr_of_mut!(MMIO_PT).cast::<PageTable>() };
    let execute_disable = if NX_ENABLED.load(Ordering::Acquire) == 1 { PTE_NX } else { 0 };

    // Stage exact PTE pointers, virtual addresses, and final entries before
    // acquiring allocator pins. Publication must not repeat range arithmetic
    // or page-table lookup after the first mapping becomes visible.
    let mut entry_pointers = [core::ptr::null_mut::<u64>(); MAX_MMIO_BATCH_PAGES];
    let mut page_virtuals = [0u32; MAX_MMIO_BATCH_PAGES];
    let mut page_entries = [0u64; MAX_MMIO_BATCH_PAGES];

    for index in 0..page_count {
        let offset = match (index as u64).checked_mul(PAGE_SIZE as u64) {
            Some(value) => value,
            None => return false,
        };
        let page_virtual = match (virtual_address as u64).checked_add(offset) {
            Some(value) if value <= u32::MAX as u64 => value as u32,
            _ => return false,
        };
        let page_physical = match physical_address.checked_add(offset) {
            Some(value) => value,
            None => return false,
        };
        if !kernel_pte_mapping_supported_for_bits(page_physical, flags, bits) {
            return false;
        }
        let Some((table_index, pt_index)) = mmio_page_indices(page_virtual) else {
            return false;
        };
        let table = unsafe { tables.add(table_index) };
        let entry_pointer = unsafe { table_ptr(table).add(pt_index) };
        if unsafe { entry_pointer.read_volatile() } != 0 {
            return false;
        }

        entry_pointers[index] = entry_pointer;
        page_virtuals[index] = page_virtual;
        page_entries[index] = (page_physical & physical_address_mask(bits))
            | ((flags as u64) & FLAGS_MASK)
            | PRESENT
            | execute_disable;
    }

    if !crate::memory::pin_contiguous_frame_mappings(physical_address, page_count) {
        return false;
    }

    // Pinning and all validation are complete. Commit only staged writes and
    // local TLB invalidations; no lookup, unwrap, or checked arithmetic remains.
    for index in 0..page_count {
        unsafe {
            entry_pointers[index].write_volatile(page_entries[index]);
            asm!(
                "invlpg [{0:e}]",
                in(reg) page_virtuals[index],
                options(nostack, preserves_flags)
            );
        }
    }
    true
}
/// Internal mapping entry point for the physical-copy scratch page. The public
/// MMIO API deliberately cannot claim this slot.
unsafe fn map_physical_copy_page(physical_address: u64) -> bool {
    unsafe { map_kernel_page_inner(PHYSICAL_COPY_VIRTUAL, physical_address, 0) }
}

unsafe fn map_kernel_page_inner(virtual_address: u32, physical_address: u64, flags: u32) -> bool {
    if PAGING_STATE.load(Ordering::Acquire) != 2 {
        return false;
    }
    let physical_address_bits = PHYSICAL_ADDRESS_BITS.load(Ordering::Acquire);
    if !kernel_pte_mapping_supported_for_bits(physical_address, flags, physical_address_bits) { return false; }
    let Some((table_index, pt_index)) = mmio_page_indices(virtual_address) else { return false; };
    let _mapping_guard = MMIO_MAPPING_LOCK.lock();
    // Recheck after acquiring the lock so initialization cannot race a mapping
    // request that observed an earlier state.
    if PAGING_STATE.load(Ordering::Acquire) != 2 {
        return false;
    }
    let pt = core::ptr::addr_of_mut!(MMIO_PT).cast::<PageTable>().add(table_index);
    let entry = table_ptr(pt).add(pt_index);
    // Do not silently replace a live mapping: the caller may still own and
    // use its backing frame, and overwriting it would lose the only VA record.
    // A vacant slot must be entirely zero. Non-present garbage is still
    // corrupted page-table state and must not be silently overwritten.
    if entry.read_volatile() != 0 { return false; }
    // Pin allocator-owned RAM before publishing its PTE. A free frame cannot
    // be mapped; reserved firmware/device frames need no allocator pin.
    if crate::memory::pin_frame_mapping(physical_address).is_none() {
        return false;
    }
    // The reserved MMIO window is data/device memory, never executable code.
    // Preserve executable identity mappings for the kernel image itself.
    let execute_disable = if NX_ENABLED.load(Ordering::Acquire) == 1 { PTE_NX } else { 0 };
    entry.write_volatile(
        (physical_address & physical_address_mask(physical_address_bits))
            | ((flags as u64) & FLAGS_MASK) | PRESENT | execute_disable,
    );
    asm!("invlpg [{0:e}]", in(reg) virtual_address, options(nostack, preserves_flags));
    true
}
/// Change the writable permission of an existing MMIO mapping without changing
/// its physical frame, cache attributes, supervisor-only status, or NX policy.
///
/// The operation validates the complete live PTE and allocator mapping pin
/// before changing only the RW bit. It invalidates the local TLB after publish.
/// # Safety
/// Paging must be active. The caller must coordinate all users of the mapping
/// and ensure no other CPU can retain or use a cached translation; this API
/// performs only a local TLB invalidation and is BSP/single-core only.
pub unsafe fn set_kernel_page_writable(virtual_address: u32, writable: bool) -> bool {
    // Page permission APIs take page bases. Without this check an offset into
    // the reserved scratch page would address the same PTE but evade the guard.
    if virtual_address & (PAGE_SIZE - 1) != 0
        || virtual_address == PHYSICAL_COPY_VIRTUAL
        || PAGING_STATE.load(Ordering::Acquire) != 2
    { return false; }
    let Some((table_index, pt_index)) = mmio_page_indices(virtual_address) else { return false; };
    let _mapping_guard = MMIO_MAPPING_LOCK.lock();
    if PAGING_STATE.load(Ordering::Acquire) != 2 { return false; }
    let pt = core::ptr::addr_of_mut!(MMIO_PT).cast::<PageTable>().add(table_index);
    let entry = table_ptr(pt).add(pt_index);
    let current = entry.read_volatile();
    let bits = PHYSICAL_ADDRESS_BITS.load(Ordering::Acquire);
    if !mmio_pte_entry_valid(current, bits) { return false; }
    let physical = current & physical_address_mask(bits);
    if !crate::memory::mapping_reference_matches(physical) { return false; }
    let updated = if writable { current | WRITABLE } else { current & !WRITABLE };
    if updated != current {
        entry.write_volatile(updated);
        asm!("invlpg [{0:e}]", in(reg) virtual_address, options(nostack, preserves_flags));
    }
    true
}

/// Change the writable permission of a complete MMIO byte range.
///
/// Every covered page is validated under one mapping-lock snapshot before any
/// PTE is modified. Pages must be present, pin-consistent, physically contiguous,
/// and have identical permission/cache flags; a mixed or malformed range is
/// rejected without partial permission changes. Only the RW bit is modified.
/// The scan is limited to 16 pages to bound IRQ-disabled mapping-lock hold time.
///
/// # Safety
/// The caller must coordinate all users and ensure no remote CPU can retain or
/// use a cached translation. This performs local TLB invalidation only and is
/// BSP/single-core only.
pub unsafe fn set_kernel_range_writable(
    virtual_address: u32,
    length: usize,
    writable: bool,
) -> bool {
    if PAGING_STATE.load(Ordering::Acquire) != 2 {
        return false;
    }
    let length = match u64::try_from(length) {
        Ok(value) => value,
        Err(_) => return false,
    };
    let (first_page, last_page, offset, page_count) =
        match mmio_virtual_range_bounds(virtual_address, length) {
            Some(bounds) => bounds,
            None => return false,
        };
    // Reject any range that touches the private physical-copy scratch page,
    // including ranges that begin on a preceding page and cross into it.
    if first_page <= PHYSICAL_COPY_VIRTUAL && PHYSICAL_COPY_VIRTUAL <= last_page {
        return false;
    }
    if !mmio_permission_page_count_valid(page_count)
        || mmio_page_indices(first_page).is_none()
        || mmio_page_indices(last_page).is_none()
    {
        return false;
    }

    let _mapping_guard = MMIO_MAPPING_LOCK.lock();
    if PAGING_STATE.load(Ordering::Acquire) != 2 {
        return false;
    }
    let bits = PHYSICAL_ADDRESS_BITS.load(Ordering::Acquire);

    // Stage exact PTE pointers, virtual addresses, and permission updates while
    // validating the complete range. The fixed-size arrays are bounded by the
    // 16-page MMIO transaction limit, so publication needs no second lookup.
    let mut entry_pointers = [core::ptr::null_mut::<u64>(); MAX_MMIO_BATCH_PAGES];
    let mut page_virtuals = [0u32; MAX_MMIO_BATCH_PAGES];
    let mut original_entries = [0u64; MAX_MMIO_BATCH_PAGES];
    let mut updated_entries = [0u64; MAX_MMIO_BATCH_PAGES];
    let mut first_physical = 0u64;
    let mut flags = 0u32;

    for index in 0..page_count as usize {
        let virtual_offset = match (index as u64).checked_mul(PAGE_SIZE as u64) {
            Some(value) => value,
            None => return false,
        };
        let page_virtual = match (first_page as u64).checked_add(virtual_offset) {
            Some(value) if value <= last_page as u64 && value <= u32::MAX as u64 => value as u32,
            _ => return false,
        };
        let (table_index, pt_index) = match mmio_page_indices(page_virtual) {
            Some(value) => value,
            None => return false,
        };
        let table = unsafe {
            core::ptr::addr_of_mut!(MMIO_PT).cast::<PageTable>().add(table_index)
        };
        let entry = unsafe { table_ptr(table).add(pt_index) };
        let current = unsafe { entry.read_volatile() };
        let (physical, page_flags) = match mapped_kernel_page_locked(page_virtual, bits) {
            Some(value) => value,
            None => return false,
        };
        if current & physical_address_mask(bits) != physical {
            return false;
        }
        if index == 0 {
            first_physical = physical;
            flags = page_flags;
        } else {
            let expected_physical = match first_physical.checked_add(virtual_offset) {
                Some(value) => value,
                None => return false,
            };
            if page_flags != flags || physical != expected_physical {
                return false;
            }
        }

        entry_pointers[index] = entry;
        page_virtuals[index] = page_virtual;
        original_entries[index] = current;
        updated_entries[index] = if writable {
            current | WRITABLE
        } else {
            current & !WRITABLE
        };
    }

    let physical_start = match first_physical.checked_add(offset) {
        Some(value) => value,
        None => return false,
    };
    if physical_start.checked_add(length - 1).is_none() {
        return false;
    }

    // Every fallible check is complete. Publish only the staged PTE values;
    // no range arithmetic, page-table lookup, or validation can fail midway.
    for index in 0..page_count as usize {
        if updated_entries[index] != original_entries[index] {
            unsafe {
                entry_pointers[index].write_volatile(updated_entries[index]);
                asm!(
                    "invlpg [{0:e}]",
                    in(reg) page_virtuals[index],
                    options(nostack, preserves_flags)
                );
            }
        }
    }
    true
}

/// Resolve a byte range only when every covered MMIO page is mapped to a
/// physically contiguous run with identical permission/cache flags.
///
/// The mapping lock is held for the complete walk, so the result describes one
/// consistent page-table snapshot. The range must be non-empty and remain
/// inside the reserved MMIO virtual window. The returned physical address
/// includes the first byte's page offset. The scan is limited to 16 pages so
/// the IRQ-safe mapping lock cannot be held for an unbounded walk.
pub fn mapped_kernel_range(virtual_address: u32, length: usize) -> Option<(u64, u32)> {
    if PAGING_STATE.load(Ordering::Acquire) != 2 {
        return None;
    }
    let length = u64::try_from(length).ok()?;
    let (first_page, _last_page, offset, page_count) =
        mmio_virtual_range_bounds(virtual_address, length)?;
    if !mmio_permission_page_count_valid(page_count) {
        return None;
    }

    let _mapping_guard = MMIO_MAPPING_LOCK.lock();
    if PAGING_STATE.load(Ordering::Acquire) != 2 {
        return None;
    }
    let bits = PHYSICAL_ADDRESS_BITS.load(Ordering::Acquire);
    let (first_physical, flags) = mapped_kernel_page_locked(first_page, bits)?;
    let mut page_index = 1u64;
    while page_index < page_count {
        let virtual_offset = page_index.checked_mul(PAGE_SIZE as u64)?;
        let page_virtual = (first_page as u64).checked_add(virtual_offset)?;
        if page_virtual > u32::MAX as u64 {
            return None;
        }
        let (physical, page_flags) = mapped_kernel_page_locked(page_virtual as u32, bits)?;
        if page_flags != flags || physical != first_physical.checked_add(virtual_offset)? {
            return None;
        }
        page_index += 1;
    }
    let physical_start = first_physical.checked_add(offset)?;
    physical_start.checked_add(length - 1)?;
    Some((physical_start, flags))
}

/// Inspect one MMIO PTE while the caller holds MMIO_MAPPING_LOCK.
fn mapped_kernel_page_locked(virtual_address: u32, physical_address_bits: u8) -> Option<(u64, u32)> {
    let (table_index, pt_index) = mmio_page_indices(virtual_address)?;
    let table = unsafe {
        core::ptr::addr_of_mut!(MMIO_PT).cast::<PageTable>().add(table_index)
    };
    let entry = unsafe { table_ptr(table).add(pt_index).read_volatile() };
    if !mmio_pte_entry_valid(entry, physical_address_bits) {
        return None;
    }
    let physical_address = entry & physical_address_mask(physical_address_bits);
    if !crate::memory::mapping_reference_matches(physical_address) {
        return None;
    }
    Some((physical_address, (entry & FLAGS_MASK) as u32))
}

/// Return the physical page and caller-controlled flags for a valid MMIO mapping.
///
/// The returned physical address is page-aligned. The flags exclude PRESENT,
/// hardware-maintained Accessed/Dirty bits, and the internal NX policy bit.
/// NX is applied automatically to MMIO pages when EFER.NXE is enabled;
/// invalid addresses, absent entries, and corrupted PTEs
/// return None without modifying page-table state.
pub fn mapped_kernel_page(virtual_address: u32) -> Option<(u64, u32)> {
    if PAGING_STATE.load(Ordering::Acquire) != 2 {
        return None;
    }
    if mmio_page_indices(virtual_address).is_none() {
        return None;
    }
    let _mapping_guard = MMIO_MAPPING_LOCK.lock();
    if PAGING_STATE.load(Ordering::Acquire) != 2 {
        return None;
    }
    let physical_address_bits = PHYSICAL_ADDRESS_BITS.load(Ordering::Acquire);
    mapped_kernel_page_locked(virtual_address, physical_address_bits)
}

/// Check that every raw PTE in a bounded MMIO run is exactly zero.
/// Unlike mapped_kernel_page(), this deliberately distinguishes an absent
/// entry from malformed/non-present garbage. Test cleanup must never release
/// backing frames merely because a corrupt live PTE fails normal decoding.
fn mmio_page_slots_empty(virtual_address: u32, page_count: usize) -> bool {
    if !mmio_page_run_valid(virtual_address, page_count)
        || PAGING_STATE.load(Ordering::Acquire) != 2
    {
        return false;
    }
    let _mapping_guard = MMIO_MAPPING_LOCK.lock();
    if PAGING_STATE.load(Ordering::Acquire) != 2 {
        return false;
    }
    let tables = unsafe { core::ptr::addr_of_mut!(MMIO_PT).cast::<PageTable>() };
    for index in 0..page_count {
        let Some(offset) = (index as u64).checked_mul(PAGE_SIZE as u64) else {
            return false;
        };
        let Some(address) = (virtual_address as u64).checked_add(offset) else {
            return false;
        };
        if address > u32::MAX as u64 {
            return false;
        }
        let Some((table_index, page_index)) = mmio_page_indices(address as u32) else {
            return false;
        };
        let table = unsafe { tables.add(table_index) };
        let entry = unsafe { table_ptr(table).add(page_index).read_volatile() };
        if entry != 0 {
            return false;
        }
    }
    true
}

/// Translate any byte address in the reserved MMIO virtual window.
///
/// The returned physical address includes the original page offset; the flags
/// are the validated PTE permission/cache flags for the containing page.
/// Unmapped pages and addresses outside the MMIO window return None.
pub fn mapped_kernel_address(virtual_address: u32) -> Option<(u64, u32)> {
    let page_address = virtual_address & !(PAGE_SIZE - 1);
    let offset = (virtual_address & (PAGE_SIZE - 1)) as u64;
    let (physical_page, flags) = mapped_kernel_page(page_address)?;
    Some((physical_page.checked_add(offset)?, flags))
}

/// Audit every page in the reserved MMIO window and count live mappings.
///
/// Returns `None` while paging is inactive or if any non-empty PTE is
/// malformed, violates the negotiated NX/physical-address policy, or no
/// longer has a matching allocator mapping reference. The scan is serialized
/// with map/unmap operations and is intended for diagnostics, not hot paths.
pub fn mapped_kernel_page_count() -> Option<usize> {
    if PAGING_STATE.load(Ordering::Acquire) != 2 {
        return None;
    }
    let _mapping_guard = MMIO_MAPPING_LOCK.lock();
    if PAGING_STATE.load(Ordering::Acquire) != 2 {
        return None;
    }
    let physical_address_bits = PHYSICAL_ADDRESS_BITS.load(Ordering::Acquire);
    let tables = unsafe { core::ptr::addr_of_mut!(MMIO_PT).cast::<PageTable>() };
    let mut count = 0usize;
    for table_index in 0..MMIO_PT_COUNT {
        let table = unsafe { tables.add(table_index) };
        for page_index in 0..512 {
            let entry = unsafe { table_ptr(table).add(page_index).read_volatile() };
            if entry == 0 { continue; }
            if !mmio_pte_entry_valid(entry, physical_address_bits) {
                return None;
            }
            let physical_address = entry & physical_address_mask(physical_address_bits);
            if !crate::memory::mapping_reference_matches(physical_address) {
                return None;
            }
            count = count.checked_add(1)?;
        }
    }
    Some(count)
}

/// Remove a mapping from the reserved MMIO virtual window.
///
/// # Safety
/// Paging must have been initialized by `init`. The caller must ensure the
/// virtual page is not currently required by executing code, an active stack,
/// or another subsystem, and must coordinate teardown with every user of the
/// mapping before the backing physical page is released. This implementation
/// invalidates only the calling CPU's TLB: the caller must also ensure that no
/// other CPU can retain or use a cached translation before the frame is reused.
pub unsafe fn unmap_kernel_page(virtual_address: u32) -> bool {
    // Require a page base so an unaligned alias cannot tear down the private
    // physical-copy PTE through the public MMIO interface.
    if virtual_address & (PAGE_SIZE - 1) != 0
        || virtual_address == PHYSICAL_COPY_VIRTUAL {
        return false;
    }
    unsafe { unmap_kernel_page_inner(virtual_address) }
}

/// Atomically unmap a bounded run of physically contiguous MMIO pages.
///
/// The complete run is preflighted before any PTE is cleared. PTE snapshots
/// are retained so a failed allocator unpin restores every translation. This
/// API intentionally accepts only physically contiguous runs, matching
/// `map_kernel_pages`, and performs local TLB invalidation only.
///
/// # Safety
/// The caller must coordinate every user of the range and ensure no remote CPU
/// can retain or use cached translations. This API is BSP/single-core only.
pub unsafe fn unmap_kernel_pages(virtual_address: u32, page_count: usize) -> bool {
    if !mmio_page_run_valid(virtual_address, page_count)
        || PAGING_STATE.load(Ordering::Acquire) != 2
    {
        return false;
    }
    let _mapping_guard = MMIO_MAPPING_LOCK.lock();
    if PAGING_STATE.load(Ordering::Acquire) != 2 {
        return false;
    }
    let bits = PHYSICAL_ADDRESS_BITS.load(Ordering::Acquire);
    let tables = unsafe { core::ptr::addr_of_mut!(MMIO_PT).cast::<PageTable>() };
    let mut entry_pointers = [core::ptr::null_mut::<u64>(); MAX_MMIO_BATCH_PAGES];
    let mut page_virtuals = [0u32; MAX_MMIO_BATCH_PAGES];
    let mut entries = [0u64; MAX_MMIO_BATCH_PAGES];
    let mut first_physical = 0u64;

    // Snapshot and validate every PTE. Stage its exact pointer and virtual
    // address as well, so neither retirement nor rollback needs another lookup.
    for index in 0..page_count {
        let page_offset = match (index as u64).checked_mul(PAGE_SIZE as u64) {
            Some(value) => value,
            None => return false,
        };
        let page_virtual = match (virtual_address as u64).checked_add(page_offset) {
            Some(value) if value <= u32::MAX as u64 => value as u32,
            _ => return false,
        };
        let Some((table_index, pt_index)) = mmio_page_indices(page_virtual) else {
            return false;
        };
        let table = unsafe { tables.add(table_index) };
        let entry_pointer = unsafe { table_ptr(table).add(pt_index) };
        let entry = unsafe { entry_pointer.read_volatile() };
        if !mmio_pte_entry_valid(entry, bits) {
            return false;
        }
        let physical = entry & physical_address_mask(bits);
        if !crate::memory::mapping_reference_matches(physical) {
            return false;
        }
        if index == 0 {
            first_physical = physical;
        } else {
            let expected_physical = match first_physical.checked_add(page_offset) {
                Some(value) => value,
                None => return false,
            };
            if physical != expected_physical {
                return false;
            }
        }
        entry_pointers[index] = entry_pointer;
        page_virtuals[index] = page_virtual;
        entries[index] = entry;
    }

    // Validate the complete half-open physical run before retiring any PTE.
    // The allocator's batch-unpin requires a representable exclusive byte end;
    // reject such a range here instead of relying on the later rollback path.
    if !physical_page_run_valid_for_bits(first_physical, page_count, bits) {
        return false;
    }

    // Retire the complete virtual range before dropping its allocator pins.
    // All pointers and addresses were staged during the successful preflight.
    for index in 0..page_count {
        unsafe {
            entry_pointers[index].write_volatile(0);
            asm!(
                "invlpg [{0:e}]",
                in(reg) page_virtuals[index],
                options(nostack, preserves_flags)
            );
        }
    }

    if !crate::memory::unpin_contiguous_frame_mappings(first_physical, page_count) {
        // Batch unpin is itself all-or-nothing. Restore every exact PTE through
        // its staged pointer and invalidate again; no lookup can fail mid-rollback.
        for index in 0..page_count {
            unsafe {
                entry_pointers[index].write_volatile(entries[index]);
                asm!(
                    "invlpg [{0:e}]",
                    in(reg) page_virtuals[index],
                    options(nostack, preserves_flags)
                );
            }
        }
        return false;
    }
    true
}

/// Internal teardown entry point for the physical-copy scratch page.
unsafe fn unmap_physical_copy_page() -> bool {
    unsafe { unmap_kernel_page_inner(PHYSICAL_COPY_VIRTUAL) }
}

unsafe fn unmap_kernel_page_inner(virtual_address: u32) -> bool {
    if PAGING_STATE.load(Ordering::Acquire) != 2 {
        return false;
    }
    let Some((table_index, pt_index)) = mmio_page_indices(virtual_address) else { return false; };
    let _mapping_guard = MMIO_MAPPING_LOCK.lock();
    if PAGING_STATE.load(Ordering::Acquire) != 2 {
        return false;
    }
    let pt = core::ptr::addr_of_mut!(MMIO_PT).cast::<PageTable>().add(table_index);
    let entry = table_ptr(pt).add(pt_index);
    // Refuse to clear absent or malformed entries. In particular, do not
    // hide reserved-bit corruption by treating any PRESENT bit as a valid map.
    let current_entry = entry.read_volatile();
    let physical_address_bits = PHYSICAL_ADDRESS_BITS.load(Ordering::Acquire);
    if !mmio_pte_entry_valid(current_entry, physical_address_bits) { return false; }
    // Validate allocator ownership and the live mapping pin before removing
    // the PTE. A metadata mismatch must leave the translation intact so a
    // failed unpin cannot silently discard the only record of this mapping.
    let current_physical_address = current_entry & physical_address_mask(physical_address_bits);
    if !crate::memory::mapping_reference_matches(current_physical_address) {
        return false;
    }
    entry.write_volatile(0);
    asm!("invlpg [{0:e}]", in(reg) virtual_address, options(nostack, preserves_flags));
    // Drop the reference only after removing the PTE and invalidating this CPU.
    if crate::memory::unpin_frame_mapping(current_physical_address).is_none() {
        // The allocator's unpin transition is atomic: on failure it leaves the
        // reference count untouched. Restore the exact PTE before returning so
        // the mapping and its still-live allocator pin remain represented as a
        // consistent pair. Flush again because the first invalidation retired
        // the translation before the failed ownership transition was known.
        entry.write_volatile(current_entry);
        asm!("invlpg [{0:e}]", in(reg) virtual_address, options(nostack, preserves_flags));
        return false;
    }
    true
}
/// Verify range-wide permission changes preflight every page and never leave
/// a partially modified range when one page has different attributes.
/// Exercise all-or-nothing contiguous MMIO map/unmap batches and allocator pins.
fn mmio_batch_mapping_self_test() -> bool {
    const VIRTUAL: u32 = MMIO_BASE + 0x0080_0000;
    const PAGE_COUNT: usize = 3;
    let baseline = crate::memory::free_frame_count();
    let Some(run_start) = crate::memory::allocate_contiguous_frames(PAGE_COUNT, 1) else {
        return false;
    };
    let Some(probe_frame) = crate::memory::allocate_frame() else {
        let _ = crate::memory::free_contiguous_frames(run_start, PAGE_COUNT);
        return false;
    };

    let probe_mapped = unsafe {
        map_kernel_page(VIRTUAL + (PAGE_COUNT as u32 - 1) * PAGE_SIZE, probe_frame as u64, WRITABLE as u32)
    };
    if !probe_mapped {
        // A failed map is not proof that the destination PTE stayed empty.
        // Reclaim either allocation only after the raw slot is exactly zero;
        // otherwise retain both runs because a faulty publication could have
        // installed an unexpected reference to either backing allocation.
        if mmio_page_slots_empty(VIRTUAL, PAGE_COUNT) {
            let _ = crate::memory::free_frame(probe_frame);
            let _ = crate::memory::free_contiguous_frames(run_start, PAGE_COUNT);
        }
        return false;
    }

    let collision_rejected_atomically = !unsafe {
        map_kernel_pages(VIRTUAL, run_start as u64, PAGE_COUNT, WRITABLE as u32)
    }
        && mmio_page_slots_empty(VIRTUAL, 2)
        && mapped_kernel_page(VIRTUAL + 2 * PAGE_SIZE) == Some((probe_frame as u64, WRITABLE as u32))
        && (0..PAGE_COUNT).all(|index| {
            crate::memory::allocated_frame_mapping_refs_match(
                run_start as u64 + index as u64 * PAGE_SIZE as u64,
                0,
            )
        })
        && crate::memory::allocated_frame_mapping_refs_match(probe_frame as u64, 1);

    let probe_removed = unsafe { unmap_kernel_page(VIRTUAL + 2 * PAGE_SIZE) };
    let probe_freed = probe_removed && crate::memory::free_frame(probe_frame);
    let invalid_ranges_rejected = !unsafe {
        map_kernel_pages(VIRTUAL, run_start as u64, 0, WRITABLE as u32)
    }
        && !unsafe {
            map_kernel_pages(VIRTUAL, run_start as u64, MAX_MMIO_BATCH_PAGES + 1, WRITABLE as u32)
        }
        && !unsafe {
            map_kernel_pages(VIRTUAL + 1, run_start as u64, 1, WRITABLE as u32)
        }
        && !unsafe {
            map_kernel_pages(PHYSICAL_COPY_VIRTUAL - PAGE_SIZE, run_start as u64, 2, WRITABLE as u32)
        };

    // Invalid physical ranges and caller flags must fail during preflight,
    // before acquiring mapping pins or publishing any destination PTE.
    let physical_bits = PHYSICAL_ADDRESS_BITS.load(Ordering::Acquire);
    let beyond_physical_limit = 1u64 << physical_bits;
    let overflowing_physical_base = u64::MAX & !(PAGE_SIZE as u64 - 1);
    // This base is itself a valid final physical page, but the two-page
    // transaction crosses the negotiated limit and must fail before pinning.
    let crossing_physical_limit = beyond_physical_limit - PAGE_SIZE as u64;
    let invalid_physical_requests_rejected = !unsafe {
        map_kernel_pages(VIRTUAL, beyond_physical_limit, PAGE_COUNT, WRITABLE as u32)
    }
        && !unsafe {
            map_kernel_pages(VIRTUAL, crossing_physical_limit, 2, WRITABLE as u32)
        }
        && !unsafe {
            map_kernel_pages(VIRTUAL, overflowing_physical_base, PAGE_COUNT, WRITABLE as u32)
        }
        && !unsafe {
            map_kernel_pages(VIRTUAL, run_start as u64, PAGE_COUNT, 1 << 2)
        }
        && (0..PAGE_COUNT).all(|index| {
            mmio_page_slots_empty(VIRTUAL + index as u32 * PAGE_SIZE, 1)
                && crate::memory::allocated_frame_mapping_refs_match(
                    run_start as u64 + index as u64 * PAGE_SIZE as u64,
                    0,
                )
        });

    let mapped = probe_freed && unsafe {
        map_kernel_pages(VIRTUAL, run_start as u64, PAGE_COUNT, WRITABLE as u32)
    };
    let every_page_pinned = mapped && (0..PAGE_COUNT).all(|index| {
        let physical = run_start as u64 + index as u64 * PAGE_SIZE as u64;
        mapped_kernel_page(VIRTUAL + index as u32 * PAGE_SIZE)
            == Some((physical, WRITABLE as u32))
            && crate::memory::allocated_frame_mapping_refs_match(physical, 1)
    });

    // A malformed middle PTE must reject the complete batch before the first
    // page is retired. Restore the exact entry before continuing the fixture.
    let malformed_pte_rejected_atomically = if every_page_pinned {
        let (table_index, page_index) =
            mmio_page_indices(VIRTUAL + PAGE_SIZE).expect("batch middle page must be in MMIO window");
        let table = unsafe {
            core::ptr::addr_of_mut!(MMIO_PT)
                .cast::<PageTable>()
                .add(table_index)
        };
        let middle_pte = unsafe { table_ptr(table).add(page_index) };
        let original_entry = unsafe { middle_pte.read_volatile() };
        let malformed_entry = original_entry | (1u64 << 40);
        unsafe {
            middle_pte.write_volatile(malformed_entry);
            asm!(
                "invlpg [{0:e}]",
                in(reg) VIRTUAL + PAGE_SIZE,
                options(nostack, preserves_flags)
            );
        }
        let rejected = !unsafe { unmap_kernel_pages(VIRTUAL, PAGE_COUNT) }
            && mapped_kernel_page(VIRTUAL) == Some((run_start as u64, WRITABLE as u32))
            && mapped_kernel_page(VIRTUAL + 2 * PAGE_SIZE)
                == Some(((run_start + 2 * PAGE_SIZE) as u64, WRITABLE as u32))
            && unsafe { middle_pte.read_volatile() } == malformed_entry
            && (0..PAGE_COUNT).all(|index| {
                crate::memory::allocated_frame_mapping_refs_match(
                    run_start as u64 + index as u64 * PAGE_SIZE as u64,
                    1,
                )
            });
        unsafe {
            middle_pte.write_volatile(original_entry);
            asm!(
                "invlpg [{0:e}]",
                in(reg) VIRTUAL + PAGE_SIZE,
                options(nostack, preserves_flags)
            );
        }
        rejected
            && mapped_kernel_page(VIRTUAL + PAGE_SIZE)
                == Some(((run_start + PAGE_SIZE) as u64, WRITABLE as u32))
    } else {
        false
    };

    // A valid but non-contiguous middle physical frame must also reject the
    // batch before any PTE is retired. Give the probe frame a real allocator
    // mapping pin so the preflight reaches the physical-contiguity check.
    let noncontiguous_pte_rejected_atomically = if malformed_pte_rejected_atomically {
        if let Some(probe_physical) = crate::memory::allocate_frame() {
            let probe_pinned =
                crate::memory::pin_frame_mapping(probe_physical as u64).is_some();
            if probe_pinned {
                let (table_index, page_index) =
                    mmio_page_indices(VIRTUAL + PAGE_SIZE)
                        .expect("batch middle page must be in MMIO window");
                let table = unsafe {
                    core::ptr::addr_of_mut!(MMIO_PT)
                        .cast::<PageTable>()
                        .add(table_index)
                };
                let middle_pte = unsafe { table_ptr(table).add(page_index) };
                let original_entry = unsafe { middle_pte.read_volatile() };
                let address_mask = physical_address_mask(physical_bits);
                let replacement_entry =
                    (original_entry & !address_mask) | (probe_physical as u64 & address_mask);
                unsafe {
                    middle_pte.write_volatile(replacement_entry);
                    asm!(
                        "invlpg [{0:e}]",
                        in(reg) VIRTUAL + PAGE_SIZE,
                        options(nostack, preserves_flags)
                    );
                }
                let rejected = !unsafe { unmap_kernel_pages(VIRTUAL, PAGE_COUNT) }
                    && mapped_kernel_page(VIRTUAL)
                        == Some((run_start as u64, WRITABLE as u32))
                    && mapped_kernel_page(VIRTUAL + PAGE_SIZE)
                        == Some((probe_physical as u64, WRITABLE as u32))
                    && mapped_kernel_page(VIRTUAL + 2 * PAGE_SIZE)
                        == Some(((run_start + 2 * PAGE_SIZE) as u64, WRITABLE as u32))
                    && (0..PAGE_COUNT).all(|index| {
                        crate::memory::allocated_frame_mapping_refs_match(
                            run_start as u64 + index as u64 * PAGE_SIZE as u64,
                            1,
                        )
                    })
                    && crate::memory::allocated_frame_mapping_refs_match(
                        probe_physical as u64,
                        1,
                    );
                unsafe {
                    middle_pte.write_volatile(original_entry);
                    asm!(
                        "invlpg [{0:e}]",
                        in(reg) VIRTUAL + PAGE_SIZE,
                        options(nostack, preserves_flags)
                    );
                }
                let probe_unpinned =
                    crate::memory::unpin_frame_mapping(probe_physical as u64).is_some();
                let probe_released = probe_unpinned
                    && crate::memory::free_frame(probe_physical);
                rejected
                    && probe_released
                    && mapped_kernel_page(VIRTUAL + PAGE_SIZE)
                        == Some(((run_start + PAGE_SIZE) as u64, WRITABLE as u32))
            } else {
                let _ = crate::memory::free_frame(probe_physical);
                false
            }
        } else {
            false
        }
    } else {
        false
    };

    // A hole in the middle must reject the entire unmap while preserving both
    // remaining PTEs and their allocator pins.
    let middle_removed = noncontiguous_pte_rejected_atomically
        && unsafe { unmap_kernel_page(VIRTUAL + PAGE_SIZE) };
    let hole_rejected_atomically = middle_removed
        && !unsafe { unmap_kernel_pages(VIRTUAL, PAGE_COUNT) }
        && mapped_kernel_page(VIRTUAL) == Some((run_start as u64, WRITABLE as u32))
        && mmio_page_slots_empty(VIRTUAL + PAGE_SIZE, 1)
        && mapped_kernel_page(VIRTUAL + 2 * PAGE_SIZE)
            == Some(((run_start + 2 * PAGE_SIZE) as u64, WRITABLE as u32))
        && crate::memory::allocated_frame_mapping_refs_match(run_start as u64, 1)
        && crate::memory::allocated_frame_mapping_refs_match(
            (run_start + 2 * PAGE_SIZE) as u64, 1,
        );

    let middle_restored = hole_rejected_atomically && unsafe {
        map_kernel_page(VIRTUAL + PAGE_SIZE, (run_start + PAGE_SIZE) as u64, WRITABLE as u32)
    };
    let all_unmapped = middle_restored && unsafe {
        unmap_kernel_pages(VIRTUAL, PAGE_COUNT)
    };
    let every_pin_dropped = all_unmapped && (0..PAGE_COUNT).all(|index| {
        crate::memory::allocated_frame_mapping_refs_match(
            run_start as u64 + index as u64 * PAGE_SIZE as u64,
            0,
        ) && mmio_page_slots_empty(VIRTUAL + index as u32 * PAGE_SIZE, 1)
    });
    let run_freed = every_pin_dropped
        && crate::memory::free_contiguous_frames(run_start, PAGE_COUNT);

    collision_rejected_atomically
        && probe_removed
        && probe_freed
        && invalid_ranges_rejected
        && invalid_physical_requests_rejected
        && every_page_pinned
        && malformed_pte_rejected_atomically
        && noncontiguous_pte_rejected_atomically
        && hole_rejected_atomically
        && middle_restored
        && all_unmapped
        && every_pin_dropped
        && run_freed
        && crate::memory::free_frame_count() == baseline
        && crate::memory::invariants_hold()
        && mmio_batch_mapping_limit_self_test()
}
/// Exercise the maximum supported MMIO batch across a 2 MiB page-table boundary.
/// Every PTE and allocator pin is checked before the contiguous backing run is reclaimed.
fn mmio_batch_mapping_limit_self_test() -> bool {
    const VIRTUAL: u32 = MMIO_BASE + 0x001F_F000;
    const PAGE_COUNT: usize = MAX_MMIO_BATCH_PAGES;
    let baseline = crate::memory::free_frame_count();
    let Some(run_start) = crate::memory::allocate_contiguous_frames(PAGE_COUNT, 1) else {
        return false;
    };

    let mapped = unsafe {
        map_kernel_pages(VIRTUAL, run_start as u64, PAGE_COUNT, WRITABLE as u32)
    };
    if !mapped {
        // A failed batch must not be used as evidence that no PTE or pin was
        // published. Reclaim only after both independent states are pristine.
        let slots_empty = mmio_page_slots_empty(VIRTUAL, PAGE_COUNT);
        let pins_clear = (0..PAGE_COUNT).all(|index| {
            crate::memory::allocated_frame_mapping_refs_match(
                run_start as u64 + index as u64 * PAGE_SIZE as u64,
                0,
            )
        });
        if slots_empty && pins_clear {
            let _ = crate::memory::free_contiguous_frames(run_start, PAGE_COUNT);
        }
        return false;
    }

    let every_mapping_matches = (0..PAGE_COUNT).all(|index| {
        let virtual_page = VIRTUAL + index as u32 * PAGE_SIZE;
        let physical_page = run_start as u64 + index as u64 * PAGE_SIZE as u64;
        mapped_kernel_page(virtual_page) == Some((physical_page, WRITABLE as u32))
            && crate::memory::allocated_frame_mapping_refs_match(physical_page, 1)
    });

    // Teardown is attempted even when a diagnostic comparison fails. A failed
    // unmap retains the allocation because a live or uncertain PTE may remain.
    let unmapped = unsafe { unmap_kernel_pages(VIRTUAL, PAGE_COUNT) };
    let every_slot_empty = unmapped && mmio_page_slots_empty(VIRTUAL, PAGE_COUNT);
    let every_pin_dropped = unmapped && (0..PAGE_COUNT).all(|index| {
        crate::memory::allocated_frame_mapping_refs_match(
            run_start as u64 + index as u64 * PAGE_SIZE as u64,
            0,
        )
    });
    let released = every_slot_empty
        && every_pin_dropped
        && crate::memory::free_contiguous_frames(run_start, PAGE_COUNT);

    every_mapping_matches
        && unmapped
        && every_slot_empty
        && every_pin_dropped
        && released
        && crate::memory::free_frame_count() == baseline
        && crate::memory::invariants_hold()
}

/// Verify that hardware-maintained PTE Accessed/Dirty bits do not make a
/// physically contiguous MMIO range appear to have inconsistent permissions.
fn mmio_range_hardware_flags_self_test(virtual_address: u32, physical_address: u64) -> bool {
    const RANGE_LENGTH: usize = PAGE_SIZE as usize * 2 - 26;
    let Some(second_virtual) = virtual_address.checked_add(PAGE_SIZE) else {
        return false;
    };
    let Some((table_index, pt_index)) = mmio_page_indices(second_virtual) else {
        return false;
    };

    // Inject both hardware-maintained bits into only the second PTE. They are
    // deliberately excluded from the caller-visible permission/cache flags.
    let original_entry = {
        let _mapping_guard = MMIO_MAPPING_LOCK.lock();
        if PAGING_STATE.load(Ordering::Acquire) != 2 {
            return false;
        }
        let bits = PHYSICAL_ADDRESS_BITS.load(Ordering::Acquire);
        let table = unsafe {
            core::ptr::addr_of_mut!(MMIO_PT).cast::<PageTable>().add(table_index)
        };
        let entry = unsafe { table_ptr(table).add(pt_index) };
        let original = unsafe { entry.read_volatile() };
        if !mmio_pte_entry_valid(original, bits) {
            return false;
        }
        unsafe { entry.write_volatile(original | PTE_HARDWARE_FLAGS) };
        original
    };

    let translation_matches = mapped_kernel_range(
        virtual_address + 13,
        RANGE_LENGTH,
    ) == Some((physical_address + 13, WRITABLE as u32));

    // Toggle the complete range read-only and writable again. The processor
    // owns Accessed/Dirty, so permission publication must preserve both bits.
    let readonly_transition = translation_matches
        && unsafe {
            set_kernel_range_writable(virtual_address + 13, RANGE_LENGTH, false)
        };
    let readonly_entry = if readonly_transition {
        let _mapping_guard = MMIO_MAPPING_LOCK.lock();
        if PAGING_STATE.load(Ordering::Acquire) == 2 {
            let table = unsafe {
                core::ptr::addr_of_mut!(MMIO_PT).cast::<PageTable>().add(table_index)
            };
            let entry = unsafe { table_ptr(table).add(pt_index) };
            Some(unsafe { entry.read_volatile() })
        } else {
            None
        }
    } else {
        None
    };
    let readonly_preserves_hardware_flags = readonly_entry.is_some_and(|entry| {
        entry & WRITABLE == 0
            && entry & PTE_HARDWARE_FLAGS == PTE_HARDWARE_FLAGS
    });

    // Always attempt to restore the original writable permission, including
    // when an earlier assertion fails, so later boot diagnostics see a clean map.
    let writable_transition = unsafe {
        set_kernel_range_writable(virtual_address + 13, RANGE_LENGTH, true)
    };
    let writable_entry = if writable_transition {
        let _mapping_guard = MMIO_MAPPING_LOCK.lock();
        if PAGING_STATE.load(Ordering::Acquire) == 2 {
            let table = unsafe {
                core::ptr::addr_of_mut!(MMIO_PT).cast::<PageTable>().add(table_index)
            };
            let entry = unsafe { table_ptr(table).add(pt_index) };
            Some(unsafe { entry.read_volatile() })
        } else {
            None
        }
    } else {
        None
    };
    let writable_preserves_hardware_flags = writable_entry.is_some_and(|entry| {
        entry & WRITABLE != 0
            && entry & PTE_HARDWARE_FLAGS == PTE_HARDWARE_FLAGS
            && entry & !PTE_HARDWARE_FLAGS == original_entry & !PTE_HARDWARE_FLAGS
    });

    // Restore the original software-controlled entry while retaining any
    // Accessed/Dirty bits the processor may have set during the query.
    let restored = {
        let _mapping_guard = MMIO_MAPPING_LOCK.lock();
        if PAGING_STATE.load(Ordering::Acquire) != 2 {
            false
        } else {
            let table = unsafe {
                core::ptr::addr_of_mut!(MMIO_PT).cast::<PageTable>().add(table_index)
            };
            let entry = unsafe { table_ptr(table).add(pt_index) };
            let current = unsafe { entry.read_volatile() };
            if current & !PTE_HARDWARE_FLAGS != original_entry & !PTE_HARDWARE_FLAGS {
                false
            } else {
                unsafe {
                    entry.write_volatile(
                        original_entry | (current & PTE_HARDWARE_FLAGS),
                    )
                };
                true
            }
        }
    };

    translation_matches
        && readonly_transition
        && readonly_preserves_hardware_flags
        && writable_transition
        && writable_preserves_hardware_flags
        && restored
}

fn mmio_range_permission_self_test() -> bool {
    const VIRTUAL: u32 = MMIO_BASE + 0x0040_0000;
    let baseline = crate::memory::free_frame_count();

    let Some(run_start) = crate::memory::allocate_contiguous_frames(2, 1) else {
        return false;
    };
    let first_mapped = unsafe { map_kernel_page(VIRTUAL, run_start as u64, WRITABLE as u32) };
    if !first_mapped {
        // A failed map is expected to leave no PTE. Prove exact-zero slots
        // before returning either frame, rather than relying on the decoder's
        // None result for both absent and malformed entries.
        if mmio_page_slots_empty(VIRTUAL, 1) {
            release_self_test_frame(run_start);
        }
        if mmio_page_slots_empty(VIRTUAL + PAGE_SIZE, 1) {
            release_self_test_frame(run_start + PAGE_SIZE);
        }
        return false;
    }
    let second_mapped = unsafe {
        map_kernel_page(VIRTUAL + PAGE_SIZE, (run_start + PAGE_SIZE) as u64, WRITABLE as u32)
    };
    if !second_mapped {
        let first_removed = unsafe { unmap_kernel_page(VIRTUAL) };
        if mmio_page_slots_empty(VIRTUAL + PAGE_SIZE, 1) {
            release_self_test_frame(run_start + PAGE_SIZE);
        }
        if first_removed && mmio_page_slots_empty(VIRTUAL, 1) {
            release_self_test_frame(run_start);
        }
        return false;
    }

    // Translation must preserve the byte offset while crossing a page boundary
    // inside one physically contiguous mapping run.
    let cross_page_range_matches = mapped_kernel_range(
        VIRTUAL + PAGE_SIZE - 16, 32,
    ) == Some((run_start as u64 + PAGE_SIZE as u64 - 16, WRITABLE as u32));
    let full_two_page_range_matches = mapped_kernel_range(
        VIRTUAL + 13, PAGE_SIZE as usize * 2 - 26,
    ) == Some((run_start as u64 + 13, WRITABLE as u32));
    let hardware_flags_ignored =
        mmio_range_hardware_flags_self_test(VIRTUAL, run_start as u64);

    // Translation queries must reject empty, over-limit, out-of-window, and
    // top-of-address-space ranges before returning a partial physical result.
    let invalid_translation_ranges_rejected =
        mapped_kernel_range(VIRTUAL, 0).is_none()
            && mapped_kernel_range(
                VIRTUAL,
                (MAX_MMIO_PERMISSION_RANGE_PAGES as usize + 1) * PAGE_SIZE as usize,
            ).is_none()
            && mapped_kernel_range(MMIO_BASE - 1, 1).is_none()
            && mapped_kernel_range(
                u32::MAX - PAGE_SIZE + 2,
                PAGE_SIZE as usize,
            ).is_none();

    let invalid_inputs_rejected = unsafe {
        !set_kernel_range_writable(VIRTUAL, 0, false)
            && !set_kernel_range_writable(MMIO_BASE - PAGE_SIZE, 1, false)
            && !set_kernel_range_writable(0xFFFF_F000, PAGE_SIZE as usize + 1, false)
    };
    let unmapped_tail_rejected_atomically = unsafe {
        !set_kernel_range_writable(VIRTUAL, PAGE_SIZE as usize * 3, false)
    } && mapped_kernel_page(VIRTUAL) == Some((run_start as u64, WRITABLE as u32))
        && mapped_kernel_page(VIRTUAL + PAGE_SIZE)
            == Some(((run_start + PAGE_SIZE) as u64, WRITABLE as u32));

    let range_read_only = unsafe {
        set_kernel_range_writable(VIRTUAL + 7, PAGE_SIZE as usize, false)
    } && mapped_kernel_page(VIRTUAL) == Some((run_start as u64, 0))
        && mapped_kernel_page(VIRTUAL + PAGE_SIZE) == Some(((run_start + PAGE_SIZE) as u64, 0));

    let second_made_writable = unsafe { set_kernel_page_writable(VIRTUAL + PAGE_SIZE, true) };
    let mixed_range_rejected_atomically = second_made_writable
        && !unsafe { set_kernel_range_writable(VIRTUAL, PAGE_SIZE as usize * 2, false) }
        && mapped_kernel_page(VIRTUAL) == Some((run_start as u64, 0))
        && mapped_kernel_page(VIRTUAL + PAGE_SIZE)
            == Some(((run_start + PAGE_SIZE) as u64, WRITABLE as u32));
    let mixed_permission_translation_rejected = second_made_writable
        && mapped_kernel_range(VIRTUAL, PAGE_SIZE as usize * 2).is_none();

    let normalized = unsafe { set_kernel_page_writable(VIRTUAL + PAGE_SIZE, false) };
    let range_writable = normalized
        && unsafe { set_kernel_range_writable(VIRTUAL, PAGE_SIZE as usize * 2, true) }
        && mapped_kernel_page(VIRTUAL) == Some((run_start as u64, WRITABLE as u32))
        && mapped_kernel_page(VIRTUAL + PAGE_SIZE)
            == Some(((run_start + PAGE_SIZE) as u64, WRITABLE as u32));

    // A range lookup must reject adjacent virtual pages whose backing frames
    // are not physically contiguous, even when both PTEs are individually valid.
    let Some(probe_run) = crate::memory::allocate_contiguous_frames(2, 1) else {
        // The original two-page fixture is already mapped. If probe allocation
        // fails under memory pressure, retire both mappings before returning so
        // the failed self-test does not strand allocator-owned pinned frames.
        let first_removed = unsafe { unmap_kernel_page(VIRTUAL) };
        let second_removed = unsafe { unmap_kernel_page(VIRTUAL + PAGE_SIZE) };
        if first_removed { release_self_test_frame(run_start); }
        if second_removed { release_self_test_frame(run_start + PAGE_SIZE); }
        return false;
    };
    let probe_frame = probe_run + PAGE_SIZE;
    if probe_frame == run_start + PAGE_SIZE {
        release_self_test_frame(probe_frame);
        release_self_test_frame(probe_run);
        return false;
    }

    // The target PTE is occupied by the original contiguous mapping.
    // Remove it before installing the probe; map_kernel_page must not overwrite
    // an existing live PTE.
    let original_second_removed = unsafe { unmap_kernel_page(VIRTUAL + PAGE_SIZE) };
    if !original_second_removed {
        release_self_test_frame(probe_frame);
        release_self_test_frame(probe_run);
        return false;
    }
    let probe_mapped = unsafe {
        map_kernel_page(VIRTUAL + PAGE_SIZE, probe_frame as u64, WRITABLE as u32)
    };
    if !probe_mapped {
        let original_restored = unsafe {
            map_kernel_page(
                VIRTUAL + PAGE_SIZE,
                (run_start + PAGE_SIZE) as u64,
                WRITABLE as u32,
            )
        };
        // The destination may contain an unexpected entry despite the failed
        // map result. It is safe to reclaim the probe run only if the slot is
        // exactly empty or the original mapping was restored and validates as
        // the expected original frame; malformed or unexpected entries retain
        // both probe frames conservatively.
        let probe_cleanup_safe = mmio_page_slots_empty(VIRTUAL + PAGE_SIZE, 1)
            || (original_restored
                && mapped_kernel_page(VIRTUAL + PAGE_SIZE)
                    == Some(((run_start + PAGE_SIZE) as u64, WRITABLE as u32)));
        if probe_cleanup_safe {
            let _probe_frame_freed = release_self_test_frame(probe_frame);
            let _probe_run_freed = release_self_test_frame(probe_run);
        }
        return false;
    }
    let noncontiguous_range_rejected =
        mapped_kernel_range(VIRTUAL, PAGE_SIZE as usize * 2).is_none()
            && mapped_kernel_page(VIRTUAL + PAGE_SIZE)
                == Some((probe_frame as u64, WRITABLE as u32));
    let probe_removed = unsafe { unmap_kernel_page(VIRTUAL + PAGE_SIZE) };
    if !probe_removed {
        // Keep the probe allocation alive while its PTE still owns a mapping pin.
        return false;
    }
    let probe_frame_freed = release_self_test_frame(probe_frame);
    let probe_run_freed = release_self_test_frame(probe_run);
    let original_second_mapping_restored = unsafe {
        map_kernel_page(
            VIRTUAL + PAGE_SIZE,
            (run_start + PAGE_SIZE) as u64,
            WRITABLE as u32,
        )
    } && mapped_kernel_range(VIRTUAL, PAGE_SIZE as usize * 2)
        == Some((run_start as u64, WRITABLE as u32));
    let probe_resources_released = probe_frame_freed && probe_run_freed;

    // Both pages remain allocator-owned and pinned until their PTEs are
    // removed. Rejected releases must preserve the exact per-frame pin counts.
    let pinned_release_rejected = !crate::memory::free_frame(run_start)
        && !crate::memory::free_contiguous_frames(run_start, 2)
        && crate::memory::free_frame_count() == baseline - 2
        && mapped_kernel_page(VIRTUAL) == Some((run_start as u64, WRITABLE as u32))
        && mapped_kernel_page(VIRTUAL + PAGE_SIZE)
            == Some(((run_start + PAGE_SIZE) as u64, WRITABLE as u32))
        && crate::memory::allocated_frame_mapping_refs_match(run_start as u64, 1)
        && crate::memory::allocated_frame_mapping_refs_match(
            (run_start + PAGE_SIZE) as u64, 1,
        )
        && crate::memory::invariants_hold();

    let first_removed = unsafe { unmap_kernel_page(VIRTUAL) };
    let second_removed = unsafe { unmap_kernel_page(VIRTUAL + PAGE_SIZE) };
    let pins_dropped_after_unmap = first_removed && second_removed
        && crate::memory::allocated_frame_mapping_refs_match(run_start as u64, 0)
        && crate::memory::allocated_frame_mapping_refs_match(
            (run_start + PAGE_SIZE) as u64, 0,
        );
    let first_freed = first_removed && release_self_test_frame(run_start);
    let second_freed = second_removed && release_self_test_frame(run_start + PAGE_SIZE);
    cross_page_range_matches && full_two_page_range_matches
        && hardware_flags_ignored && invalid_translation_ranges_rejected
        && invalid_inputs_rejected && unmapped_tail_rejected_atomically
        && range_read_only && mixed_range_rejected_atomically
        && mixed_permission_translation_rejected
        && range_writable && noncontiguous_range_rejected
        && original_second_mapping_restored && probe_resources_released
        && pinned_release_rejected && pins_dropped_after_unmap
        && first_freed && second_freed
}

/// Exercise the maximum supported permission transaction over a complete
/// 16-page run, including an unaligned byte-range start and atomic rejection
/// of a request that would cover a seventeenth page.
fn mmio_permission_max_range_self_test() -> bool {
    const VIRTUAL: u32 = MMIO_BASE + 0x0200_0000;
    const PAGE_COUNT: usize = MAX_MMIO_BATCH_PAGES;
    const RANGE_OFFSET: u32 = 11;
    const RANGE_LENGTH: usize = PAGE_COUNT * PAGE_SIZE as usize - RANGE_OFFSET as usize;
    let baseline = crate::memory::free_frame_count();
    let Some(run_start) = crate::memory::allocate_contiguous_frames(PAGE_COUNT, 1) else {
        return false;
    };

    let mapped = unsafe {
        map_kernel_pages(VIRTUAL, run_start as u64, PAGE_COUNT, WRITABLE as u32)
    };
    if !mapped {
        let empty = mmio_page_slots_empty(VIRTUAL, PAGE_COUNT);
        let unpinned = (0..PAGE_COUNT).all(|index| {
            crate::memory::allocated_frame_mapping_refs_match(
                run_start as u64 + index as u64 * PAGE_SIZE as u64, 0,
            )
        });
        if empty && unpinned {
            let _ = crate::memory::free_contiguous_frames(run_start, PAGE_COUNT);
        }
        return false;
    }

    // Offset + length equals exactly sixteen pages, so the first and final
    // partial pages are included while the seventeenth page is not.
    let exact_limit_read_only = unsafe {
        set_kernel_range_writable(VIRTUAL + RANGE_OFFSET, RANGE_LENGTH, false)
    };
    let all_read_only = exact_limit_read_only && (0..PAGE_COUNT).all(|index| {
        mapped_kernel_page(VIRTUAL + index as u32 * PAGE_SIZE)
            == Some((run_start as u64 + index as u64 * PAGE_SIZE as u64, 0))
    });

    // One additional byte crosses into page seventeen. Rejection must leave
    // every page read-only and preserve the original physical translations.
    let over_limit_rejected_atomically = !unsafe {
        set_kernel_range_writable(VIRTUAL, PAGE_COUNT * PAGE_SIZE as usize + 1, true)
    } && all_read_only && (0..PAGE_COUNT).all(|index| {
        mapped_kernel_page(VIRTUAL + index as u32 * PAGE_SIZE)
            == Some((run_start as u64 + index as u64 * PAGE_SIZE as u64, 0))
    });

    let exact_limit_writable = unsafe {
        set_kernel_range_writable(VIRTUAL + RANGE_OFFSET, RANGE_LENGTH, true)
    };
    let all_writable = exact_limit_writable && (0..PAGE_COUNT).all(|index| {
        mapped_kernel_page(VIRTUAL + index as u32 * PAGE_SIZE)
            == Some((run_start as u64 + index as u64 * PAGE_SIZE as u64, WRITABLE as u32))
    });

    let unmapped = unsafe { unmap_kernel_pages(VIRTUAL, PAGE_COUNT) };
    let teardown_valid = unmapped
        && mmio_page_slots_empty(VIRTUAL, PAGE_COUNT)
        && (0..PAGE_COUNT).all(|index| {
            crate::memory::allocated_frame_mapping_refs_match(
                run_start as u64 + index as u64 * PAGE_SIZE as u64, 0,
            )
        });
    let released = teardown_valid
        && crate::memory::free_contiguous_frames(run_start, PAGE_COUNT);

    exact_limit_read_only
        && all_read_only
        && over_limit_rejected_atomically
        && exact_limit_writable
        && all_writable
        && teardown_valid
        && released
        && crate::memory::free_frame_count() == baseline
        && crate::memory::invariants_hold()
}

/// Release a frame owned by a paging self-test and report allocator failures.
///
/// Cleanup failures are never treated as successful test teardown: leaking a
/// frame is safer than silently claiming that it returned to the allocator.
fn release_self_test_frame(address: u32) -> bool {
    let released = crate::memory::free_frame(address);
    if !released {
        crate::serial_write("[TRACE] PAE self-test could not release frame ");
        crate::serial_hex(address);
        crate::serial_write("\n");
    }
    released
}

/// Verify that adjacent virtual pages on opposite sides of a 2 MiB
/// page-table boundary resolve to independent physical frames.
fn mmio_page_table_boundary_self_test() -> bool {
    const LEFT_VIRTUAL: u32 = MMIO_BASE + 0x001F_F000;
    const RIGHT_VIRTUAL: u32 = MMIO_BASE + 0x0020_0000;
    const LEFT_PATTERN: u32 = 0x4C45_4654;
    const RIGHT_PATTERN: u32 = 0x5249_4748;

    // Leave the middle physical frame unmapped so the two adjacent virtual
    // pages are guaranteed not to form one physically contiguous range.
    let Some(run_start) = crate::memory::allocate_contiguous_frames(3, 1) else {
        return false;
    };
    let left_frame = run_start;
    let gap_frame = run_start + PAGE_SIZE;
    let right_frame = run_start + PAGE_SIZE * 2;

    let left_mapped = unsafe {
        map_kernel_page(LEFT_VIRTUAL, left_frame as u64, WRITABLE as u32)
    };
    if !left_mapped {
        // Neither destination may be assumed empty from a failed decoder
        // lookup; release only frames whose raw PTE is exactly zero.
        if mmio_page_slots_empty(RIGHT_VIRTUAL, 1) {
            release_self_test_frame(right_frame);
        }
        if mmio_page_slots_empty(LEFT_VIRTUAL, 1) {
            release_self_test_frame(left_frame);
        }
        release_self_test_frame(gap_frame);
        return false;
    }

    let right_mapped = unsafe {
        map_kernel_page(RIGHT_VIRTUAL, right_frame as u64, WRITABLE as u32)
    };
    if !right_mapped {
        // Never return a frame to the allocator while a live PTE may still
        // reference it. A failed teardown is a safe leak, not use-after-free.
        let left_unmapped = unsafe { unmap_kernel_page(LEFT_VIRTUAL) };
        if mmio_page_slots_empty(RIGHT_VIRTUAL, 1) {
            release_self_test_frame(right_frame);
        }
        release_self_test_frame(gap_frame);
        if left_unmapped && mmio_page_slots_empty(LEFT_VIRTUAL, 1) {
            release_self_test_frame(left_frame);
        }
        return false;
    }

    let byte_range_matches = mapped_kernel_range(LEFT_VIRTUAL + 17, 64)
        == Some((left_frame as u64 + 17, WRITABLE as u32));
    let discontinuous_range_rejected =
        mapped_kernel_range(LEFT_VIRTUAL, PAGE_SIZE as usize + 1).is_none();
    let empty_range_rejected = mapped_kernel_range(LEFT_VIRTUAL, 0).is_none();
    let unmapped_range_rejected = mapped_kernel_range(LEFT_VIRTUAL - PAGE_SIZE, 1).is_none();

    let (
        left_observed,
        right_observed,
        left_backing_observed,
        right_backing_observed,
        left_unmapped,
        right_unmapped,
    ) = unsafe {
        (LEFT_VIRTUAL as *mut u32).write_volatile(LEFT_PATTERN);
        (RIGHT_VIRTUAL as *mut u32).write_volatile(RIGHT_PATTERN);
        let left = (LEFT_VIRTUAL as *const u32).read_volatile();
        let right = (RIGHT_VIRTUAL as *const u32).read_volatile();
        // Confirm each virtual page reaches its own requested physical frame;
        // checking only virtual read-back could miss two aliases to one frame.
        let left_backing = (left_frame as *const u32).read_volatile();
        let right_backing = (right_frame as *const u32).read_volatile();
        let left_removed = unmap_kernel_page(LEFT_VIRTUAL);
        let right_removed = unmap_kernel_page(RIGHT_VIRTUAL);
        (left, right, left_backing, right_backing, left_removed, right_removed)
    };

    // A frame is reusable only after its virtual mapping is confirmed absent.
    let right_freed = right_unmapped && release_self_test_frame(right_frame);
    let gap_freed = release_self_test_frame(gap_frame);
    let left_freed = left_unmapped && release_self_test_frame(left_frame);
    let independent_mapping_checks = left_observed == LEFT_PATTERN
        && right_observed == RIGHT_PATTERN
        && left_backing_observed == LEFT_PATTERN
        && right_backing_observed == RIGHT_PATTERN
        && left_unmapped
        && right_unmapped
        && right_freed
        && gap_freed
        && left_freed
        && byte_range_matches
        && discontinuous_range_rejected
        && empty_range_rejected
        && unmapped_range_rejected;

    // Exercise the batch mapper across the same 2 MiB boundary. This crosses
    // from the final PTE of one page table to the first PTE of the next.
    let Some(batch_start) = crate::memory::allocate_contiguous_frames(2, 1) else {
        return false;
    };
    let batch_mapped = unsafe {
        map_kernel_pages(LEFT_VIRTUAL, batch_start as u64, 2, WRITABLE as u32)
    };
    if !batch_mapped {
        // A failed batch must publish no PTE. If a regression leaves either
        // page visible, retain the allocation rather than freeing live backing.
        if mmio_page_slots_empty(LEFT_VIRTUAL, 2) {
            let _ = crate::memory::free_contiguous_frames(batch_start, 2);
        }
        return false;
    }

    let batch_entries_match =
        mapped_kernel_page(LEFT_VIRTUAL) == Some((batch_start as u64, WRITABLE as u32))
            && mapped_kernel_page(RIGHT_VIRTUAL)
                == Some(((batch_start + PAGE_SIZE) as u64, WRITABLE as u32))
            && mapped_kernel_range(LEFT_VIRTUAL, PAGE_SIZE as usize * 2)
                == Some((batch_start as u64, WRITABLE as u32))
            && crate::memory::allocated_frame_mapping_refs_match(batch_start as u64, 1)
            && crate::memory::allocated_frame_mapping_refs_match(
                (batch_start + PAGE_SIZE) as u64, 1,
            );

    let batch_unmapped = unsafe { unmap_kernel_pages(LEFT_VIRTUAL, 2) };
    if !batch_unmapped {
        // Preserve the complete run if teardown cannot prove that both PTEs
        // and their allocator pins have been retired.
        return false;
    }
    let batch_teardown_matches = mmio_page_slots_empty(LEFT_VIRTUAL, 2)
        && crate::memory::allocated_frame_mapping_refs_match(batch_start as u64, 0)
        && crate::memory::allocated_frame_mapping_refs_match(
            (batch_start + PAGE_SIZE) as u64, 0,
        );
    let batch_run_freed = batch_teardown_matches
        && crate::memory::free_contiguous_frames(batch_start, 2);

    independent_mapping_checks && batch_entries_match && batch_unmapped
        && batch_teardown_matches && batch_run_freed
}
fn identity_pte_for_address(virtual_address: u32) -> Option<u64> {
    if virtual_address & (PAGE_SIZE - 1) != 0
        || virtual_address as u64 >= IDENTITY_MAP_LIMIT
    {
        return None;
    }
    let page_index = (virtual_address / PAGE_SIZE) as usize;
    let table_index = page_index / 512;
    let entry_index = page_index % 512;
    let table = unsafe {
        core::ptr::addr_of_mut!(IDENTITY_PT).cast::<PageTable>().add(table_index)
    };
    Some(unsafe { table_ptr(table).add(entry_index).read_volatile() })
}

fn section_permission_matches(
    range: KernelSectionRange,
    writable: bool,
    nx_enabled: bool,
) -> bool {
    if range.start == range.end { return true; }
    // Audit every page, not only the section endpoints: a single corrupted
    // middle PTE must not be hidden by otherwise-correct boundary entries.
    let mut address = range.start;
    while address < range.end {
        let Some(entry) = identity_pte_for_address(address) else { return false; };
        let expected = address as u64 | PRESENT
            | (if writable { WRITABLE } else { 0 })
            | (if nx_enabled { PTE_NX } else { 0 });
        if entry & !PTE_HARDWARE_FLAGS != expected { return false; }
        address += PAGE_SIZE;
    }
    true
}

fn section_middle_page_corruption_rejected(
    range: KernelSectionRange,
    writable: bool,
    nx_enabled: bool,
) -> bool {
    let page_count = (range.end - range.start) / PAGE_SIZE;
    if page_count < 3 { return false; }
    let address = range.start + (page_count / 2) * PAGE_SIZE;
    let page_index = (address / PAGE_SIZE) as usize;
    let table_index = page_index / 512;
    let entry_index = page_index % 512;
    let table = unsafe {
        core::ptr::addr_of_mut!(IDENTITY_PT).cast::<PageTable>().add(table_index)
    };
    let entry_ptr = unsafe { table_ptr(table).add(entry_index) };
    let original = unsafe { entry_ptr.read_volatile() };
    if original & PRESENT == 0 { return false; }
    // Corrupt only the middle page's RW bit; boundary PTEs stay intact.
    unsafe { entry_ptr.write_volatile(original ^ WRITABLE); }
    let rejected = !section_permission_matches(range, writable, nx_enabled);
    unsafe { entry_ptr.write_volatile(original); }
    let restored = unsafe { entry_ptr.read_volatile() == original };
    rejected && restored
}

fn identity_section_middle_page_corruption_self_test() -> bool {
    let sections = linker_kernel_sections();
    let nx_enabled = NX_ENABLED.load(Ordering::Acquire) == 1;
    let mut tested = false;
    for (range, writable, section_nx) in [
        (sections.multiboot, false, nx_enabled),
        (sections.text, false, false),
        (sections.rodata, false, nx_enabled),
        (sections.data, true, nx_enabled),
        (sections.bss, true, nx_enabled),
    ] {
        if (range.end - range.start) / PAGE_SIZE < 3 { continue; }
        tested = true;
        if !section_middle_page_corruption_rejected(range, writable, section_nx) {
            return false;
        }
    }
    tested
}

fn identity_map_permissions_match(sections: KernelSections, nx_enabled: bool) -> bool {
    let mut address = 0u32;
    while (address as u64) < IDENTITY_MAP_LIMIT {
        let Some(actual) = identity_pte_for_address(address) else { return false; };
        let expected = identity_pte_for_sections(address as u64, sections, nx_enabled);
        if actual & !PTE_HARDWARE_FLAGS != expected { return false; }
        address += PAGE_SIZE;
    }
    true
}

fn pae_hierarchy_layout_matches() -> bool {
    let pdpt = unsafe { core::ptr::addr_of_mut!(PAGE_ROOT.0).cast::<u64>() };
    let directories = unsafe { core::ptr::addr_of_mut!(KERNEL_PD).cast::<PageTable>() };
    let identity_tables = unsafe { core::ptr::addr_of_mut!(IDENTITY_PT).cast::<PageTable>() };
    let mmio_tables = unsafe { core::ptr::addr_of_mut!(MMIO_PT).cast::<PageTable>() };

    // PAE PDPTEs publish only PD0 (identity) and PD3 (MMIO). PD1/PD2
    // must remain absent, and no user/cache-control bits are accepted.
    for directory_index in 0..4 {
        let expected_pdpt = if directory_index == 0 || directory_index == 3 {
            let directory = unsafe { directories.add(directory_index) };
            (directory as u32 as u64 & ADDRESS_MASK) | PRESENT
        } else {
            0
        };
        let actual_pdpt = unsafe { pdpt.add(directory_index).read_volatile() };
        if !pae_pdpt_entry_matches(actual_pdpt, expected_pdpt) {
            crate::serial_write("[TRACE] PAE hierarchy PDPT mismatch index=");
            crate::serial_hex(directory_index as u32);
            crate::serial_write(" actual=");
            crate::serial_hex(actual_pdpt as u32);
            crate::serial_write(" expected=");
            crate::serial_hex(expected_pdpt as u32);
            crate::serial_write("\n");
            return false;
        }

        let directory = unsafe { directories.add(directory_index) };
        for entry_index in 0..512 {
            let expected_pde = if directory_index == 0 && entry_index < IDENTITY_PT_COUNT {
                let table = unsafe { identity_tables.add(entry_index) };
                (table as u32 as u64 & ADDRESS_MASK) | PRESENT | WRITABLE
            } else if directory_index == 3
                && entry_index >= MMIO_FIRST_PDE
                && entry_index < MMIO_FIRST_PDE + MMIO_PT_COUNT
            {
                let table = unsafe { mmio_tables.add(entry_index - MMIO_FIRST_PDE) };
                (table as u32 as u64 & ADDRESS_MASK) | PRESENT | WRITABLE
            } else {
                0
            };
            let actual = unsafe { table_ptr(directory).add(entry_index).read_volatile() };
            // Hardware may set the Accessed bit on a live PDE.
            if actual & !(ACCESSED | PDE_IGNORED_FLAGS) != expected_pde {
                crate::serial_write("[TRACE] PAE hierarchy PDE mismatch directory=");
                crate::serial_hex(directory_index as u32);
                crate::serial_write(" index=");
                crate::serial_hex(entry_index as u32);
                crate::serial_write(" actual=");
                crate::serial_hex(actual as u32);
                crate::serial_write(" expected=");
                crate::serial_hex(expected_pde as u32);
                crate::serial_write("\n");
                return false;
            }
        }
    }
    true
}


/// Match a live legacy-PAE PDPTE against the software-published layout.
///
/// QEMU's legacy-PAE page-walk model sets bit 5 in present PDPTEs. The boot
/// audit already accounts for this observed bit; keep absent slots exact and
/// reject every other unexpected bit in present entries.
const fn pae_pdpt_entry_matches(actual: u64, expected: u64) -> bool {
    if expected & PRESENT != 0 {
        actual & !ACCESSED == expected
    } else {
        actual == expected
    }
}

const _: [(); 1] = [(); pae_pdpt_entry_matches(
    0x0027_6021, 0x0027_6001,
) as usize];
const _: [(); 0] = [(); pae_pdpt_entry_matches(
    0x0027_6023, 0x0027_6001,
) as usize];
const _: [(); 0] = [(); pae_pdpt_entry_matches(
    ACCESSED, 0,
) as usize];

fn pae_hierarchy_rejects_stray_unpublished_entry() -> bool {
    let directories = unsafe { core::ptr::addr_of_mut!(KERNEL_PD).cast::<PageTable>() };
    // PD1 is deliberately absent from the PDPT. A nonzero entry inside its
    // backing directory is still stale/corrupt state and must be detected.
    let directory = unsafe { directories.add(1) };
    let entry = unsafe { table_ptr(directory).add(0) };
    let original = unsafe { entry.read_volatile() };
    if original != 0 {
        crate::serial_write("[TRACE] PAE unpublished directory test found a nonzero baseline entry\n");
        return false;
    }
    unsafe { entry.write_volatile(PRESENT | WRITABLE); }
    let rejected = !pae_hierarchy_layout_matches();
    if !rejected {
        crate::serial_write("[TRACE] PAE hierarchy audit accepted an injected unpublished PDE\n");
    }
    unsafe { entry.write_volatile(original); }
    rejected && unsafe { entry.read_volatile() == original }
}

fn identity_section_permissions_self_test() -> bool {
    let sections = linker_kernel_sections();
    let nx_enabled = NX_ENABLED.load(Ordering::Acquire) == 1;
    kernel_sections_valid(sections)
        && pae_hierarchy_layout_matches()
        && pae_hierarchy_rejects_stray_unpublished_entry()
        && identity_map_permissions_match(sections, nx_enabled)
        && section_permission_matches(sections.multiboot, false, nx_enabled)
        && section_permission_matches(sections.text, false, false)
        && section_permission_matches(sections.rodata, false, nx_enabled)
        && section_permission_matches(sections.data, true, nx_enabled)
        && section_permission_matches(sections.bss, true, nx_enabled)
        && identity_section_middle_page_corruption_self_test()
}

/// Verify boundary-constrained allocations, including zero-before-publish semantics.
fn boundary_contiguous_allocation_self_test() -> bool {
    if !crate::memory::invariants_hold() { return false; }
    let baseline = crate::memory::free_frame_count();

    // Exercise the exclusive ceiling at both sides of a complete-page edge.
    // The allocator's first free frame must fit when the ceiling is exactly
    // its exclusive end, but must not fit when that ceiling is one byte lower.
    let Some(ceiling_probe) = crate::memory::allocate_contiguous_frames(1, 1) else {
        return false;
    };
    let Some(exact_page_ceiling) = ceiling_probe.checked_add(PAGE_SIZE) else {
        let _ = crate::memory::free_frame(ceiling_probe);
        return false;
    };
    if !crate::memory::free_frame(ceiling_probe) {
        return false;
    }
    let exact_ceiling_allocation = crate::memory::allocate_contiguous_frames_below(
        1, 1, exact_page_ceiling,
    );
    let (exact_ceiling_reused, exact_ceiling_released) = match exact_ceiling_allocation {
        Some(address) => (
            address == ceiling_probe,
            crate::memory::free_frame(address),
        ),
        None => (false, true),
    };
    let partial_page_rejected = crate::memory::allocate_contiguous_frames_below(
        1, 1, exact_page_ceiling - 1,
    ).is_none();
    if !exact_ceiling_reused
        || !exact_ceiling_released
        || !partial_page_rejected
        || crate::memory::free_frame_count() != baseline
        || !crate::memory::invariants_hold()
    {
        return false;
    }
    // A 64 KiB boundary contains 16 physical 4 KiB frames.
    if crate::memory::allocate_contiguous_frames_with_boundary(3, 1, 0).is_some()
        || crate::memory::allocate_contiguous_frames_with_boundary(3, 1, 12).is_some()
        || crate::memory::allocate_contiguous_frames_with_boundary(17, 1, 16).is_some()
        || crate::memory::allocate_zeroed_contiguous_frames_with_boundary(3, 1, 0).is_some()
        || crate::memory::allocate_zeroed_contiguous_frames_with_boundary(3, 1, 12).is_some()
        || crate::memory::allocate_zeroed_contiguous_frames_with_boundary(17, 1, 16).is_some()
        || crate::memory::allocate_zeroed_contiguous_frames_below_with_boundary(3, 1, 0, 16).is_some()
        || crate::memory::allocate_zeroed_contiguous_frames_below_with_boundary(3, 1, (2 * PAGE_SIZE), 16).is_some()
        || crate::memory::allocate_zeroed_contiguous_frames_below_with_boundary(3, 1, 16 * 1024 * 1024, 12).is_some()
        || crate::memory::allocate_zeroed_contiguous_frames_below_with_boundary(17, 1, 16 * 1024 * 1024, 16).is_some()
        || crate::memory::free_frame_count() != baseline
        || !crate::memory::invariants_hold()
    {
        return false;
    }

    // A partially owned range must be rejected before any remaining frame
    // is released. Free one interior frame first, then verify the failed batch
    // release preserves both still-owned frames and the aggregate free count.
    let Some(partial_run) = crate::memory::allocate_contiguous_frames(3, 1) else {
        return false;
    };
    if !crate::memory::free_frame(partial_run + PAGE_SIZE) {
        let _ = crate::memory::free_contiguous_frames(partial_run, 3);
        return false;
    }
    let partial_free_count = crate::memory::free_frame_count();
    let partial_release_rejected =
        !crate::memory::free_contiguous_frames(partial_run, 3)
            && crate::memory::free_frame_count() == partial_free_count
            && crate::memory::invariants_hold();
    let first_partial_frame_released = crate::memory::free_frame(partial_run);
    let last_partial_frame_released =
        crate::memory::free_frame(partial_run + PAGE_SIZE * 2);
    if !partial_release_rejected
        || !first_partial_frame_released
        || !last_partial_frame_released
        || crate::memory::free_frame_count() != baseline
        || !crate::memory::invariants_hold()
    {
        return false;
    }

    // Poison a complete valid run, release it, then require the zeroed API
    // to return cleared contents before publishing the same owned range.
    const TEST_ALIGNMENT_FRAMES: usize = 4;
    let Some(poisoned) = crate::memory::allocate_contiguous_frames_with_boundary(
        3, TEST_ALIGNMENT_FRAMES, 16,
    ) else {
        return false;
    };
    let first_frame = (poisoned / PAGE_SIZE) as usize;
    let last_frame = first_frame + 2;
    if first_frame % TEST_ALIGNMENT_FRAMES != 0
        || first_frame / 16 != last_frame / 16
        || crate::memory::free_frame_count() != baseline - 3
        || !crate::memory::invariants_hold()
    {
        let _ = crate::memory::free_contiguous_frames(poisoned, 3);
        return false;
    }
    // SAFETY: paging is active and the complete contiguous run is exclusively owned.
    unsafe { core::ptr::write_bytes(poisoned as *mut u8, 0xA5, 3 * PAGE_SIZE as usize); }
    if !crate::memory::free_contiguous_frames(poisoned, 3)
        || crate::memory::free_frame_count() != baseline
        || !crate::memory::invariants_hold()
    {
        return false;
    }

    const DMA_TEST_CEILING: u32 = 16 * 1024 * 1024;
    let Some(zeroed) =
        crate::memory::allocate_zeroed_contiguous_frames_below_with_boundary(
            3, TEST_ALIGNMENT_FRAMES, DMA_TEST_CEILING, 16,
        )
    else {
        return false;
    };
    let zeroed_first = (zeroed / PAGE_SIZE) as usize;
    let zeroed_last = zeroed_first + 2;
    let zeroed_end = zeroed as u64 + (3 * PAGE_SIZE) as u64;
    let mut all_zero = zeroed == poisoned
        && zeroed_first % TEST_ALIGNMENT_FRAMES == 0
        && zeroed_end <= DMA_TEST_CEILING as u64
        && zeroed_first / 16 == zeroed_last / 16
        && crate::memory::free_frame_count() == baseline - 3
        && crate::memory::invariants_hold();
    for offset in 0..(3 * PAGE_SIZE as usize) {
        let value = unsafe { ((zeroed as *const u8).add(offset)).read_volatile() };
        if value != 0 {
            all_zero = false;
            break;
        }
    }
    let released = crate::memory::free_contiguous_frames(zeroed, 3);
    released && all_zero
        && crate::memory::free_frame_count() == baseline
        && crate::memory::invariants_hold()
}

/// Verify that the zeroed-frame API clears stale contents before publishing
/// a recycled allocator frame to its caller.
fn zeroed_frame_reuse_self_test() -> bool {
    if !crate::memory::invariants_hold() {
        return false;
    }
    let baseline_free = crate::memory::free_frame_count();
    let Some(expected_after_alloc) = baseline_free.checked_sub(1) else {
        return false;
    };
    let Some(frame) = crate::memory::allocate_frame() else { return false; };
    if crate::memory::free_frame_count() != expected_after_alloc
        || !crate::memory::invariants_hold()
    {
        let _ = crate::memory::free_frame(frame);
        return false;
    }
    // SAFETY: paging is active, and this frame is exclusively allocator-owned.
    for offset in 0..PAGE_SIZE as usize {
        unsafe { ((frame as *mut u8).add(offset)).write_volatile(0xA5); }
    }
    if !crate::memory::free_frame(frame)
        || crate::memory::free_frame_count() != baseline_free
        || !crate::memory::invariants_hold()
    {
        return false;
    }
    // A ceiling below the first complete frame must fail without changing
    // allocator state; the usable ceiling must return the same recycled frame.
    if crate::memory::allocate_zeroed_frame_below(crate::memory::PAGE_SIZE) .is_some()
        || crate::memory::free_frame_count() != baseline_free
        || !crate::memory::invariants_hold()
    {
        return false;
    }
    let Some(recycled) = crate::memory::allocate_zeroed_frame_below(0x1000_0000) else {
        return false;
    };
    let mut all_zero = recycled == frame
        && crate::memory::free_frame_count() == expected_after_alloc
        && crate::memory::invariants_hold();
    // Volatile reads make the boot test observe every byte, not merely an
    // optimized-away sequence of ordinary loads.
    for offset in 0..PAGE_SIZE as usize {
        let value = unsafe { ((recycled as *const u8).add(offset)).read_volatile() };
        if value != 0 {
            all_zero = false;
            break;
        }
    }
    let released = crate::memory::free_frame(recycled);
    released
        && all_zero
        && crate::memory::free_frame_count() == baseline_free
        && crate::memory::invariants_hold()
}

pub fn self_test() -> bool {
    let physical_address_bits = PHYSICAL_ADDRESS_BITS.load(Ordering::Acquire);
    if physical_address_bits < 36 || physical_address_bits > 52
        || physical_address_mask(physical_address_bits) == 0
    {
        crate::serial_write("[TRACE] PAE self-test found invalid published physical-address width\n");
        return false;
    }
    crate::serial_write("[ OK ] PAE MMIO PTE validation enforces the CPUID physical-address width\n");
    // Temporary boot diagnostics identify which PAE invariant rejects the live hierarchy.
    let report_failure = |stage: u32| {
        crate::serial_write("[TRACE] PAE self-test stage failed: ");
        crate::serial_hex(stage);
        crate::serial_write("\n");
        false
    };
    if !zeroed_frame_reuse_self_test() {
        crate::serial_write("[TRACE] PAE zeroed-frame reuse self-test failed\n");
        return report_failure(0x11);
    }
    crate::serial_write("[ OK ] Ceiling-bounded zeroed-frame reuse preserves identity-map bounds, allocator ownership and free-count invariants\n");
    if !boundary_contiguous_allocation_self_test() {
        crate::serial_write("[TRACE] PAE boundary-constrained contiguous allocation self-test failed\n");
        return report_failure(0x12);
    }
    crate::serial_write("[ OK ] Zeroed contiguous allocations enforce address ceilings and power-of-two device boundaries, clear every byte before publication, and restore allocator accounting\n");
    if !identity_section_permissions_self_test() {
        crate::serial_write("[TRACE] PAE linker-section permission audit failed\n");
        return report_failure(0x10);
    }
    crate::serial_write("[ OK ] PAE identity map enforces read-only executable text, read-only NX multiboot/rodata, and NX on every non-text page when supported\n");
    crate::serial_write("[ OK ] PAE hierarchy audit validates all PDPT entries and 2,048 PDE slots for identity and MMIO mappings\n");
    crate::serial_write("[ OK ] PAE hierarchy audit rejects stray entries in unpublished page directories and restores them\n");
    crate::serial_write("[ OK ] PAE identity-map audit verifies all 65,536 PTEs against the linker W^X policy\n");

    crate::serial_write("[ OK ] PAE section audit rejects middle-page permission corruption and restores the original PTEs\n");
    // Validate the identity-map edges after paging activation: null stays
    // absent, the first usable page maps to itself, and the final tracked
    // page still maps the top of the 256 MiB window.
    let (null_entry, first_mapped_entry, final_mapped_entry,
        first_identity_pde, final_identity_pde) = unsafe {
        let identity_tables = core::ptr::addr_of_mut!(IDENTITY_PT).cast::<PageTable>();
        let first_table = identity_tables;
        let final_table = identity_tables.add(IDENTITY_PT_COUNT - 1);
        let page_directories = core::ptr::addr_of_mut!(KERNEL_PD).cast::<PageTable>();
        let first_directory = page_directories;
        (
            table_ptr(first_table).read_volatile(),
            table_ptr(first_table).add(1).read_volatile(),
            table_ptr(final_table).add(511).read_volatile(),
            table_ptr(first_directory).read_volatile(),
            table_ptr(first_directory).add(IDENTITY_PT_COUNT - 1).read_volatile(),
        )
    };
    let final_physical = ((IDENTITY_PT_COUNT * 512 - 1) as u64)
        * PAGE_SIZE as u64;
    let (expected_first_pde, expected_final_pde) = unsafe {
        let identity_tables = core::ptr::addr_of_mut!(IDENTITY_PT).cast::<PageTable>();
        (
            (identity_tables as u32 as u64 & ADDRESS_MASK) | PRESENT | WRITABLE,
            (identity_tables.add(IDENTITY_PT_COUNT - 1) as u32 as u64 & ADDRESS_MASK)
                | PRESENT | WRITABLE,
        )
    };
    let identity_failure_mask =
        (null_entry != 0) as u32
        | (((first_mapped_entry & !PTE_HARDWARE_FLAGS) != identity_pte(PAGE_SIZE as u64)) as u32) << 1
        | (((final_mapped_entry & !PTE_HARDWARE_FLAGS) != identity_pte(final_physical)) as u32) << 2
        | (((first_identity_pde & !ACCESSED) != expected_first_pde) as u32) << 3
        | (((final_identity_pde & !ACCESSED) != expected_final_pde) as u32) << 4;
    if identity_failure_mask != 0 {
        crate::serial_write("[TRACE] PAE identity mismatch mask: ");
        crate::serial_hex(identity_failure_mask);
        crate::serial_write(" null=");
        crate::serial_hex(null_entry as u32);
        crate::serial_write(" first_pte=");
        crate::serial_hex(first_mapped_entry as u32);
        crate::serial_write(" final_pte=");
        crate::serial_hex(final_mapped_entry as u32);
        crate::serial_write(" first_pde=");
        crate::serial_hex(first_identity_pde as u32);
        crate::serial_write(" final_pde=");
        crate::serial_hex(final_identity_pde as u32);
        crate::serial_write("\n");
        return report_failure(1);
    }

    // Validate the complete four-entry PDPT. Only PD0 (identity map)
    // and PD3 (MMIO window) are published; PD1 and PD2 must stay absent.
    let pdpt_layout_valid = unsafe {
        let pdpt = core::ptr::addr_of_mut!(PAGE_ROOT.0).cast::<u64>();
        let directories = core::ptr::addr_of_mut!(KERNEL_PD).cast::<PageTable>();
        let mut valid = true;
        for index in 0..4 {
            let expected = if index == 0 || index == 3 {
                let directory = directories.add(index);
                (directory as u32 as u64 & ADDRESS_MASK) | PRESENT
            } else {
                0
            };
            let actual = pdpt.add(index).read_volatile();
            if !pae_pdpt_entry_matches(actual, expected) {
                valid = false;
                break;
            }
        }
        valid
    };
    if !pdpt_layout_valid {
        return report_failure(2);
    }

    // Audit every directory entry, not only the edge samples above. The
    // kernel currently exposes exactly 128 identity PDEs in PD0 and 128 MMIO
    // PDEs in PD3; every other PDE must remain absent.
    let hierarchy_valid = unsafe {
        let directories = core::ptr::addr_of_mut!(KERNEL_PD).cast::<PageTable>();
        let identity_tables = core::ptr::addr_of_mut!(IDENTITY_PT).cast::<PageTable>();
        let mmio_tables = core::ptr::addr_of_mut!(MMIO_PT).cast::<PageTable>();
        let mut valid = true;
        for directory_index in 0..4 {
            let directory = directories.add(directory_index);
            for entry_index in 0..512 {
                let actual = table_ptr(directory).add(entry_index).read_volatile();
                let expected = if directory_index == 0 && entry_index < IDENTITY_PT_COUNT {
                    let table = identity_tables.add(entry_index);
                    (table as u32 as u64 & ADDRESS_MASK) | PRESENT | WRITABLE
                } else if directory_index == 3
                    && (MMIO_FIRST_PDE..MMIO_FIRST_PDE + MMIO_PT_COUNT)
                        .contains(&entry_index)
                {
                    let table = mmio_tables.add(entry_index - MMIO_FIRST_PDE);
                    (table as u32 as u64 & ADDRESS_MASK) | PRESENT | WRITABLE
                } else {
                    0
                };
                // The processor sets the PDE Accessed bit during page walks.
                if (actual & !ACCESSED) != expected {
                    valid = false;
                    break;
                }
            }
            if !valid {
                break;
            }
        }
        valid
    };
    if !hierarchy_valid {
        return report_failure(3);
    }

    let empty_mmio_mapping_count = mapped_kernel_page_count() == Some(0);

    const TEST_VIRTUAL: u32 = MMIO_BASE;
    const PATTERN: u32 = 0x4C49_4F4E;
    let Some(frame) = crate::memory::allocate_frame() else { return report_failure(4); };
    let Some(replacement_frame) = crate::memory::allocate_frame() else {
        release_self_test_frame(frame);
        return report_failure(5);
    };
    // A frame returned to the free pool must not be accepted as a mapping
    // target. Exercise the public mapping path with a real released frame.
    let Some(free_candidate) = crate::memory::allocate_frame() else {
        release_self_test_frame(replacement_frame);
        release_self_test_frame(frame);
        return report_failure(6);
    };
    if !crate::memory::free_frame(free_candidate) {
        release_self_test_frame(free_candidate);
        release_self_test_frame(replacement_frame);
        release_self_test_frame(frame);
        return report_failure(7);
    }
    const FREE_FRAME_VIRTUAL: u32 = TEST_VIRTUAL + PAGE_SIZE;
    let free_candidate_map_attempted = unsafe {
        map_kernel_page(FREE_FRAME_VIRTUAL, free_candidate as u64, WRITABLE as u32)
    };
    if free_candidate_map_attempted && !unsafe { unmap_kernel_page(FREE_FRAME_VIRTUAL) } {
        // Do not continue boot tests if an unexpected live PTE cannot be
        // retired: the allocator already considers this candidate free.
        crate::serial_write("[FAIL] Free-frame mapping unexpectedly remained live\n");
        return false;
    }
    let free_candidate_mapping_rejected = !free_candidate_map_attempted
        && mapped_kernel_page(FREE_FRAME_VIRTUAL).is_none();
    if !unsafe { map_kernel_page(TEST_VIRTUAL, frame as u64, WRITABLE as u32) } {
        release_self_test_frame(replacement_frame);
        release_self_test_frame(frame);
        return report_failure(6);
    }
    let initial_mapping_query = mapped_kernel_page(TEST_VIRTUAL)
        == Some((frame as u64, WRITABLE as u32));
    let initial_mapping_count_matches = mapped_kernel_page_count() == Some(1);
    let initial_mapping_reference_count_matches =
        crate::memory::allocated_frame_mapping_refs_match(frame as u64, 1);
    let byte_translation_matches =
        mapped_kernel_address(TEST_VIRTUAL) == Some((frame as u64, WRITABLE as u32))
            && mapped_kernel_address(TEST_VIRTUAL + 1)
                == Some((frame as u64 + 1, WRITABLE as u32))
            && mapped_kernel_address(TEST_VIRTUAL + PAGE_SIZE - 1)
                == Some((frame as u64 + PAGE_SIZE as u64 - 1, WRITABLE as u32))
            && mapped_kernel_address(TEST_VIRTUAL + PAGE_SIZE).is_none()
            && mapped_kernel_address(MMIO_BASE - 1).is_none();
    let free_while_mapped_rejected = !crate::memory::free_frame(frame);
    // A rejected release must be observationally atomic: the original PTE
    // remains queryable and its allocator pin still matches the live mapping.
    let pinned_state_preserved_after_free_rejection =
        free_while_mapped_rejected
            && mapped_kernel_page(TEST_VIRTUAL)
                == Some((frame as u64, WRITABLE as u32))
            && crate::memory::mapping_reference_matches(frame as u64)
            && crate::memory::allocated_frame_mapping_refs_match(frame as u64, 1);
    const ALIAS_VIRTUAL: u32 = TEST_VIRTUAL + 2 * PAGE_SIZE;
    let alias_mapped = unsafe { map_kernel_page(ALIAS_VIRTUAL, frame as u64, WRITABLE as u32) };
    let alias_mapping_reference_count_matches = alias_mapped
        && crate::memory::allocated_frame_mapping_refs_match(frame as u64, 2);
    let alias_mapping_audit_count_matches = alias_mapped
        && mapped_kernel_page_count() == Some(2);
    let alias_removed = alias_mapped && unsafe { unmap_kernel_page(ALIAS_VIRTUAL) };
    let free_after_one_alias_removed_rejected =
        alias_removed && !crate::memory::free_frame(frame);
    // Removing one of two aliases must leave exactly a valid allocated/pinned
    // state for the still-live TEST_VIRTUAL translation.
    let remaining_alias_state_preserved =
        free_after_one_alias_removed_rejected
            && mapped_kernel_page(TEST_VIRTUAL)
                == Some((frame as u64, WRITABLE as u32))
            && crate::memory::mapping_reference_matches(frame as u64);
    let invalid_mapping_queries_rejected =
        mapped_kernel_page(MMIO_BASE - PAGE_SIZE).is_none()
            && mapped_kernel_page(TEST_VIRTUAL + 1).is_none();
    let passed = unsafe {
        (TEST_VIRTUAL as *mut u32).write_volatile(PATTERN);
        // Rejected requests must not replace the live kernel mapping, even
        // when the attempted replacement points at a different owned frame.
        let user_mapping_rejected = !map_kernel_page(TEST_VIRTUAL, frame as u64, 1 << 2);
        let duplicate_mapping_rejected =
            !map_kernel_page(TEST_VIRTUAL, frame as u64, WRITABLE as u32);
        let different_frame_replacement_rejected =
            !map_kernel_page(TEST_VIRTUAL, replacement_frame as u64, WRITABLE as u32);
        let unknown_flags_rejected = !map_kernel_page(TEST_VIRTUAL, frame as u64, 1 << 31);
        let caller_present_rejected = !map_kernel_page(TEST_VIRTUAL, frame as u64, PRESENT as u32);
        let global_flag_rejected = !map_kernel_page(TEST_VIRTUAL, frame as u64, 1 << 8);
        // Allocator frames are inside the permanent identity map. Reject
        // cache-policy aliases there, even when the target MMIO VA is vacant.
        let write_through_alias_rejected = !map_kernel_page(
            TEST_VIRTUAL + PAGE_SIZE, frame as u64, WRITABLE as u32 | (1 << 3),
        );
        let cache_disable_alias_rejected = !map_kernel_page(
            TEST_VIRTUAL + PAGE_SIZE, frame as u64, WRITABLE as u32 | (1 << 4),
        );
        let cache_alias_slot_stays_empty =
            mapped_kernel_page(TEST_VIRTUAL + PAGE_SIZE).is_none();
        let accessed_flag_rejected = !map_kernel_page(TEST_VIRTUAL, frame as u64, 1 << 5);
        let dirty_flag_rejected = !map_kernel_page(TEST_VIRTUAL, frame as u64, 1 << 6);
        let pat_flag_rejected = !map_kernel_page(TEST_VIRTUAL, frame as u64, 1 << 7);
        let unaligned_frame_rejected = !map_kernel_page(TEST_VIRTUAL, frame as u64 + 1, WRITABLE as u32);
        let null_physical_page_rejected = !map_kernel_page(TEST_VIRTUAL, 0, WRITABLE as u32);
        let out_of_range_frame_rejected = !map_kernel_page(TEST_VIRTUAL, 1u64 << 36, WRITABLE as u32);
        let unaligned_virtual_rejected = !map_kernel_page(TEST_VIRTUAL + 1, frame as u64, WRITABLE as u32);
        let observed = (TEST_VIRTUAL as *const u32).read_volatile();
        // The allocator's physical window is identity-mapped during early
        // paging. Verify the PTE targets the frame supplied by the caller,
        // not merely that the virtual address is readable and writable.
        let backing_observed = (frame as *const u32).read_volatile();

        // Corrupt a live PTE with a reserved high bit. Teardown must reject
        // it without clearing the evidence; restore the valid entry before
        // any further access to the mapped virtual address.
        let (test_table_index, test_page_index) =
            mmio_page_indices(TEST_VIRTUAL).expect("self-test VA must be in MMIO window");
        let test_table = core::ptr::addr_of_mut!(MMIO_PT)
            .cast::<PageTable>()
            .add(test_table_index);
        let test_pte = table_ptr(test_table).add(test_page_index);
        // Touch the mapped page before taking the hardware-bit baseline.
        // The CPU may set Accessed/Dirty during translation and writes; the
        // regression must compare permission updates against that settled state.
        unsafe { (TEST_VIRTUAL as *mut u32).write_volatile(PATTERN); }
        let valid_test_pte = test_pte.read_volatile();
        let nx_policy_applied = (valid_test_pte & PTE_NX != 0) == nx_enabled();
        // Exercise both sides of the negotiated NX policy. On NX-capable
        // CPUs, removing NX is corruption; on legacy CPUs, setting NX is
        // reserved-bit corruption. Inspection and teardown must reject the
        // mismatched entry without discarding the live mapping.
        let nx_policy_corruption_rejected = if nx_enabled() {
            let missing_nx_pte = valid_test_pte & !PTE_NX;
            test_pte.write_volatile(missing_nx_pte);
            let rejected = mapped_kernel_page(TEST_VIRTUAL).is_none()
                && !unmap_kernel_page(TEST_VIRTUAL)
                && test_pte.read_volatile() == missing_nx_pte;
            test_pte.write_volatile(valid_test_pte);
            rejected
        } else {
            let unexpected_nx_pte = valid_test_pte | PTE_NX;
            test_pte.write_volatile(unexpected_nx_pte);
            let rejected = mapped_kernel_page(TEST_VIRTUAL).is_none()
                && !unmap_kernel_page(TEST_VIRTUAL)
                && test_pte.read_volatile() == unexpected_nx_pte;
            test_pte.write_volatile(valid_test_pte);
            rejected
        };
        // Real hardware sets Accessed during translation and Dirty after the
        // write above. The query must accept those CPU-maintained bits while
        // returning only the flags originally requested by the caller.
        // Accessed/Dirty are CPU-maintained state, not caller-visible mapping
        // requirements. Their presence can vary with emulator/CPU behavior;
        // the regression below verifies exact preservation of whatever state
        // was observed after touching the page.
        let hardware_bits_query_matches =
            mapped_kernel_page(TEST_VIRTUAL)
                == Some((frame as u64, WRITABLE as u32));
        let malformed_test_pte = valid_test_pte | (1u64 << 40);
        test_pte.write_volatile(malformed_test_pte);
        let malformed_query_rejected =
            mapped_kernel_page(TEST_VIRTUAL).is_none()
                && test_pte.read_volatile() == malformed_test_pte;
        let malformed_mapping_audit_rejected = mapped_kernel_page_count().is_none();
        let malformed_unmap_rejected =
            !unmap_kernel_page(TEST_VIRTUAL)
                && test_pte.read_volatile() == malformed_test_pte;
        test_pte.write_volatile(valid_test_pte);
        let mapping_restored_after_malformed_rejection =
            test_pte.read_volatile() == valid_test_pte;

        // Exercise the cache-alias rule against a live PTE, not only the
        // pure compile-time predicate. The backing frame is in the permanent
        // write-back identity map, so either cache override must make reads
        // and teardown fail closed without destroying the original mapping.
        let write_through_alias_pte = valid_test_pte | (1 << 3);
        test_pte.write_volatile(write_through_alias_pte);
        let write_through_live_query_rejected =
            mapped_kernel_page(TEST_VIRTUAL).is_none()
                && test_pte.read_volatile() == write_through_alias_pte;
        let write_through_live_unmap_rejected =
            !unmap_kernel_page(TEST_VIRTUAL)
                && test_pte.read_volatile() == write_through_alias_pte;
        test_pte.write_volatile(valid_test_pte);

        let cache_disable_alias_pte = valid_test_pte | (1 << 4);
        test_pte.write_volatile(cache_disable_alias_pte);
        let cache_disable_live_query_rejected =
            mapped_kernel_page(TEST_VIRTUAL).is_none()
                && test_pte.read_volatile() == cache_disable_alias_pte;
        let cache_disable_live_unmap_rejected =
            !unmap_kernel_page(TEST_VIRTUAL)
                && test_pte.read_volatile() == cache_disable_alias_pte;
        test_pte.write_volatile(valid_test_pte);
        let cache_alias_mapping_restored =
            test_pte.read_volatile() == valid_test_pte
                && mapped_kernel_page(TEST_VIRTUAL)
                    == Some((frame as u64, WRITABLE as u32));

        // Permission updates must preserve every CPU-maintained Accessed/Dirty bit
        // already observed in the baseline. The CPU may legitimately set an
        // additional bit between PTE snapshots, so require monotonic retention
        // rather than exact equality of hardware-owned state.
        // Exercise both the single-page and range APIs against the same live PTE.
        let hardware_bits_before_permission_updates =
            valid_test_pte & PTE_HARDWARE_FLAGS;
        let single_permission_downgrade =
            set_kernel_page_writable(TEST_VIRTUAL, false);
        let downgraded_permission_pte = test_pte.read_volatile();
        let downgrade_hardware_bits_preserved =
            downgraded_permission_pte & hardware_bits_before_permission_updates
                == hardware_bits_before_permission_updates;
        let downgrade_read_only = downgraded_permission_pte & WRITABLE == 0;
        // Query the downgraded mapping before the range API restores write access.
        let downgrade_query_matches =
            mapped_kernel_page(TEST_VIRTUAL) == Some((frame as u64, 0));
        let range_permission_restore =
            set_kernel_range_writable(TEST_VIRTUAL, PAGE_SIZE as usize, true);
        let restored_permission_pte = test_pte.read_volatile();
        let restore_hardware_bits_preserved =
            restored_permission_pte & hardware_bits_before_permission_updates
                == hardware_bits_before_permission_updates;
        let restore_writable = restored_permission_pte & WRITABLE != 0;
        let restore_query_matches =
            mapped_kernel_page(TEST_VIRTUAL)
                == Some((frame as u64, WRITABLE as u32));
        let permission_updates_preserve_hardware_bits =
            single_permission_downgrade
                && downgrade_hardware_bits_preserved
                && downgrade_read_only
                && downgrade_query_matches
                && range_permission_restore
                && restore_hardware_bits_preserved
                && restore_writable
                && restore_query_matches;

        // Retire the valid mapping exactly once, then verify duplicate teardown
        // is rejected. The following garbage-entry test starts from a truly
        // vacant slot and must not overwrite its malformed metadata.
        let unmapped = unmap_kernel_page(TEST_VIRTUAL);
        let primary_mapping_reference_released = unmapped
            && crate::memory::allocated_frame_mapping_refs_match(frame as u64, 0);
        let duplicate_unmap_rejected = !unmap_kernel_page(TEST_VIRTUAL);
        let unmapped_query_rejected = mapped_kernel_page(TEST_VIRTUAL).is_none();
        let invalid_unmap_rejected = !unmap_kernel_page(MMIO_BASE - PAGE_SIZE);

        // A non-present entry containing garbage is not a free slot. Mapping
        // must reject it without overwriting the corrupted metadata.
        let nonpresent_garbage = 1u64 << 40;
        test_pte.write_volatile(nonpresent_garbage);
        let malformed_empty_slot_rejected =
            !map_kernel_page(TEST_VIRTUAL, replacement_frame as u64, WRITABLE as u32)
                && test_pte.read_volatile() == nonpresent_garbage;
        let nonpresent_garbage_query_rejected =
            mapped_kernel_page(TEST_VIRTUAL).is_none()
                && test_pte.read_volatile() == nonpresent_garbage;
        let nonpresent_garbage_audit_rejected = mapped_kernel_page_count().is_none();
        test_pte.write_volatile(0);

        // A successfully unmapped virtual page must be reusable. Remap the
        // same VA to a different owned frame and verify the new backing page.
        const REMAP_PATTERN: u32 = 0x5245_4D41;
        // This frame is inside the identity map, so remapping keeps its
        // existing default write-back cache policy.
        const REMAP_FLAGS: u32 = WRITABLE as u32;
        let remapped = map_kernel_page(
            TEST_VIRTUAL,
            replacement_frame as u64,
            REMAP_FLAGS,
        );
        let remap_flags_preserved = remapped
            && (test_pte.read_volatile() & (PRESENT | FLAGS_MASK))
                == (PRESENT | REMAP_FLAGS as u64);
        let remap_query_matches = remapped
            && mapped_kernel_page(TEST_VIRTUAL)
                == Some((replacement_frame as u64, REMAP_FLAGS));
        let remap_read_only = remapped
            && unsafe { set_kernel_page_writable(TEST_VIRTUAL, false) }
            && mapped_kernel_page(TEST_VIRTUAL) == Some((replacement_frame as u64, 0));
        let remap_read_only_idempotent = remap_read_only
            && unsafe { set_kernel_page_writable(TEST_VIRTUAL, false) }
            && mapped_kernel_page(TEST_VIRTUAL) == Some((replacement_frame as u64, 0));
        let remap_writable_restored = remap_read_only_idempotent
            && unsafe { set_kernel_page_writable(TEST_VIRTUAL, true) }
            && mapped_kernel_page(TEST_VIRTUAL)
                == Some((replacement_frame as u64, REMAP_FLAGS));
        let invalid_permission_change_rejected =
            !unsafe { set_kernel_page_writable(MMIO_BASE - PAGE_SIZE, false) }
                && !unsafe { set_kernel_page_writable(TEST_VIRTUAL + 1, false) };
        let (remap_round_trip, remap_unmapped) = if remapped {
            let round_trip = if remap_writable_restored {
                (TEST_VIRTUAL as *mut u32).write_volatile(REMAP_PATTERN);
                let observed = (TEST_VIRTUAL as *const u32).read_volatile();
                let backing = (replacement_frame as *const u32).read_volatile();
                observed == REMAP_PATTERN && backing == REMAP_PATTERN
            } else { false };
            let removed = unmap_kernel_page(TEST_VIRTUAL);
            (round_trip && removed, removed)
        } else { (false, true) };

        // Exercise the final page in the reserved 256 MiB MMIO window as well
        // as its first page. This covers the last page-table and PTE indices
        // through the public mapping API, including TLB invalidation on teardown.
        const LAST_MMIO_PAGE: u32 = 0xFFFF_F000;
        let last_page_mapped =
            map_kernel_page(LAST_MMIO_PAGE, frame as u64, WRITABLE as u32);
        let last_page_offset_translation =
            last_page_mapped
                && mapped_kernel_address(LAST_MMIO_PAGE | (PAGE_SIZE - 1))
                    == Some((frame as u64 + PAGE_SIZE as u64 - 1, WRITABLE as u32));
        let (last_page_round_trip, last_page_unmapped) = if last_page_mapped {
            (LAST_MMIO_PAGE as *mut u32).write_volatile(!PATTERN);
            let last_observed = (LAST_MMIO_PAGE as *const u32).read_volatile();
            let removed = unmap_kernel_page(LAST_MMIO_PAGE);
            (last_observed == !PATTERN && removed, removed)
        } else {
            (false, true)
        };

        // The frame backs both test virtual addresses. Do not recycle it if
        // either PTE may still reference it after a failed teardown.
        // Do not recycle the replacement frame if a failed remap teardown
        // could leave a live PTE referencing it.
        let replacement_frame_freed =
            remap_unmapped && release_self_test_frame(replacement_frame);
        let final_mapping_references_released = last_page_unmapped
            && crate::memory::allocated_frame_mapping_refs_match(frame as u64, 0);
        let freed = unmapped && last_page_unmapped && final_mapping_references_released
            && release_self_test_frame(frame);
        let final_mapping_audit_empty = mapped_kernel_page_count() == Some(0);
        macro_rules! trace_failed_mapping_checks {
            ($($check:ident),+ $(,)?) => {
                $(
                    if !$check {
                        crate::serial_write("[TRACE] PAE mapping predicate failed: ");
                        crate::serial_write(stringify!($check));
                        crate::serial_write("\n");
                    }
                )+
            };
        }
        trace_failed_mapping_checks!(
            user_mapping_rejected, duplicate_mapping_rejected, different_frame_replacement_rejected,
            unknown_flags_rejected, caller_present_rejected, global_flag_rejected,
            write_through_alias_rejected, cache_disable_alias_rejected, cache_alias_slot_stays_empty,
            accessed_flag_rejected, dirty_flag_rejected, pat_flag_rejected, unaligned_frame_rejected,
            null_physical_page_rejected, out_of_range_frame_rejected, unaligned_virtual_rejected,
            duplicate_unmap_rejected, invalid_unmap_rejected, malformed_unmap_rejected,
            malformed_query_rejected, unmapped_query_rejected, invalid_mapping_queries_rejected,
            single_permission_downgrade, downgrade_hardware_bits_preserved,
            downgrade_read_only, downgrade_query_matches, range_permission_restore,
            restore_hardware_bits_preserved, restore_writable, restore_query_matches,
            permission_updates_preserve_hardware_bits, free_candidate_mapping_rejected,
            free_while_mapped_rejected, initial_mapping_reference_count_matches,
            pinned_state_preserved_after_free_rejection, alias_mapped,
            alias_mapping_reference_count_matches, alias_removed, free_after_one_alias_removed_rejected,
            remaining_alias_state_preserved, primary_mapping_reference_released,
            mapping_restored_after_malformed_rejection, write_through_live_query_rejected,
            write_through_live_unmap_rejected, cache_disable_live_query_rejected,
            cache_disable_live_unmap_rejected, cache_alias_mapping_restored,
            hardware_bits_query_matches, nx_policy_applied, nx_policy_corruption_rejected,
            malformed_empty_slot_rejected, nonpresent_garbage_query_rejected,
            initial_mapping_query, empty_mmio_mapping_count, initial_mapping_count_matches,
            alias_mapping_audit_count_matches, malformed_mapping_audit_rejected,
            nonpresent_garbage_audit_rejected, final_mapping_audit_empty,
            byte_translation_matches, last_page_offset_translation, remap_flags_preserved,
            remap_query_matches, remap_round_trip, last_page_round_trip, remap_read_only,
            remap_read_only_idempotent, remap_writable_restored, invalid_permission_change_rejected,
            replacement_frame_freed, final_mapping_references_released, freed
        );
        user_mapping_rejected && duplicate_mapping_rejected && unknown_flags_rejected
            && different_frame_replacement_rejected
            && caller_present_rejected && global_flag_rejected
            && write_through_alias_rejected && cache_disable_alias_rejected
            && cache_alias_slot_stays_empty && accessed_flag_rejected
            && dirty_flag_rejected && pat_flag_rejected && unaligned_frame_rejected
            && null_physical_page_rejected && out_of_range_frame_rejected
            && unaligned_virtual_rejected && duplicate_unmap_rejected
            && invalid_unmap_rejected && malformed_unmap_rejected
            && malformed_query_rejected && unmapped_query_rejected
            && invalid_mapping_queries_rejected
            && permission_updates_preserve_hardware_bits
            && free_candidate_mapping_rejected
            && free_while_mapped_rejected
            && initial_mapping_reference_count_matches
            && pinned_state_preserved_after_free_rejection
            && alias_mapped && alias_mapping_reference_count_matches && alias_removed
            && free_after_one_alias_removed_rejected
            && remaining_alias_state_preserved
            && primary_mapping_reference_released
            && mapping_restored_after_malformed_rejection
            && write_through_live_query_rejected
            && write_through_live_unmap_rejected
            && cache_disable_live_query_rejected
            && cache_disable_live_unmap_rejected
            && cache_alias_mapping_restored
            && hardware_bits_query_matches
            && nx_policy_applied && nx_policy_corruption_rejected
            && malformed_empty_slot_rejected && nonpresent_garbage_query_rejected
            && initial_mapping_query
            && empty_mmio_mapping_count && initial_mapping_count_matches
            && alias_mapping_audit_count_matches
            && malformed_mapping_audit_rejected && nonpresent_garbage_audit_rejected
            && final_mapping_audit_empty
            && byte_translation_matches
            && last_page_offset_translation
            && observed == PATTERN
            && backing_observed == PATTERN && unmapped
            && remap_flags_preserved && remap_query_matches
            && remap_round_trip && last_page_round_trip
            && remap_read_only && remap_read_only_idempotent && remap_writable_restored
            && invalid_permission_change_rejected
            && replacement_frame_freed && final_mapping_references_released && freed
            && {
                let boundary_valid = mmio_page_table_boundary_self_test();
                if !boundary_valid { report_failure(7) } else { true }
            }
     };
    let range_permissions_valid = mmio_range_permission_self_test()
        && mmio_permission_max_range_self_test();
    let batch_mapping_valid = mmio_batch_mapping_self_test();
    let physical_copy_valid = physical_copy_self_test();
    if passed && range_permissions_valid && physical_copy_valid {
        crate::serial_write("[ OK ] Bounded physical-range copy maps page fragments temporarily, handles page crossings, and releases every mapping pin\n");
    }
    if passed && range_permissions_valid {
        crate::serial_write("[ OK ] MMIO range permission updates preflight every page, preserve mapping attributes, and reject mixed-flag or unmapped-tail ranges\n");
    }
    if passed && range_permissions_valid {
        crate::serial_write("[ OK ] MMIO mappings support validated read-only and writable permission transitions without changing NX policy\n");
        crate::serial_write("[ OK ] MMIO address translation preserves byte offsets and rejects unmapped pages\n");
        crate::serial_write("[ OK ] MMIO range translation requires complete, physically contiguous pages with identical flags\n");
        crate::serial_write("[ OK ] MMIO mapping audit counts live mappings and rejects malformed PTEs\n");
    }
    if passed && range_permissions_valid && batch_mapping_valid && physical_copy_valid {
        crate::serial_write("[ OK ] MMIO page batches map and unmap contiguous runs atomically, preserve allocator pins on rejection, and restore every PTE on teardown\n");
    }
    passed && range_permissions_valid && batch_mapping_valid && physical_copy_valid
}
