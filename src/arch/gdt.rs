//! Flat 32-bit x86 GDT: ring-0/ring-3 code and data plus a 32-bit TSS.
use core::arch::asm;


/// GDT slot containing the available 32-bit TSS descriptor.
const TSS_DESCRIPTOR_INDEX: usize = 5;
/// Selector derived from the TSS descriptor's GDT slot.
pub(crate) const TSS_SELECTOR: u16 =
    (TSS_DESCRIPTOR_INDEX * core::mem::size_of::<u64>()) as u16;

const GDT_ENTRY_COUNT: usize = 6;
const EFLAGS_INTERRUPT_ENABLE: u32 = 1 << 9;

/// GDT descriptor writes and GDTR reloads require local maskable IRQs disabled.
const fn gdt_mutation_allowed(eflags: u32) -> bool {
    eflags & EFLAGS_INTERRUPT_ENABLE == 0
}

const _: [(); 1] = [(); gdt_mutation_allowed(0x0000_0002) as usize];
const _: [(); 0] = [(); gdt_mutation_allowed(0x0000_0202) as usize];
const _: [(); 0] = [(); gdt_mutation_allowed(EFLAGS_INTERRUPT_ENABLE) as usize];
// A 32-bit TSS occupies bytes 0..=103; a shorter descriptor would expose
// only a truncated architectural structure to the processor.
const MIN_TSS_DESCRIPTOR_LIMIT: u32 = 103;
const _: [(); 1] = [(); (TSS_DESCRIPTOR_INDEX < GDT_ENTRY_COUNT) as usize];
const _: [(); 0x28] = [(); TSS_SELECTOR as usize];
#[repr(C, packed)]
struct DescriptorPointer { limit: u16, base: u32 }

static mut GDT: [u64; GDT_ENTRY_COUNT] = [
    0,
    0x00CF_9A00_0000_FFFF, // ring-0 code, selector 0x08
    0x00CF_9200_0000_FFFF, // ring-0 data, selector 0x10
    0x00CF_FA00_0000_FFFF, // ring-3 code, selector 0x18
    0x00CF_F200_0000_FFFF, // ring-3 data, selector 0x20
    0,                     // 32-bit TSS, selector 0x28
];

/// Encode a byte-granular, present 32-bit available-TSS descriptor.
///
/// The 32-bit descriptor format has a 20-bit limit field. Reject larger
/// limits instead of silently truncating them and describing a smaller TSS.
const fn encode_tss_descriptor(base: u32, limit: u32) -> Option<u64> {
    if base == 0
        || limit < MIN_TSS_DESCRIPTOR_LIMIT
        || limit > 0x000F_FFFF
        || base.checked_add(limit).is_none()
    {
        return None;
    }
    Some(
        ((limit & 0xFFFF) as u64)
            | (((base & 0xFFFF) as u64) << 16)
            | ((((base >> 16) & 0xFF) as u64) << 32)
            | (0x89u64 << 40)
            | ((((limit >> 16) & 0x0F) as u64) << 48)
            | ((((base >> 24) & 0xFF) as u64) << 56)
    )
}

// Keep const checks compatible with stable Rust: compare the payload only
// after explicitly matching the Option rather than invoking Option::eq.
const fn descriptor_matches(base: u32, limit: u32, expected: u64) -> bool {
    match encode_tss_descriptor(base, limit) {
        Some(actual) => actual == expected,
        None => false,
    }
}

const _: [(); 1] = [(); descriptor_matches(0x1234_5678, 0x67, 0x1200_8934_5678_0067) as usize];
const _: [(); 1] = [(); descriptor_matches(0xFFFF_0000, 0xFFFF, 0xFF00_89FF_0000_FFFF) as usize];
// Exercise both the upper four limit bits and the highest base byte; these
// fields occupy non-adjacent descriptor positions and must not be truncated.
const _: [(); 1] = [(); descriptor_matches(0x89AB_CDEF, 0x000A_BCDE, 0x890A_89AB_CDEF_BCDE) as usize];
const _: [(); 1] = [(); (match encode_tss_descriptor(0, 0x67) { None => true, Some(_) => false }) as usize];
const _: [(); 1] = [(); (match encode_tss_descriptor(0xFFFF_FFFF, 1) { None => true, Some(_) => false }) as usize];
const _: [(); 1] = [(); (match encode_tss_descriptor(0xFFFF_FFFF, 0) { None => true, Some(_) => false }) as usize];
const _: [(); 1] = [(); (match encode_tss_descriptor(0x1234_5678, 0x66) { None => true, Some(_) => false }) as usize];
const _: [(); 1] = [(); (match encode_tss_descriptor(0x1234_5678, 0x67) { Some(_) => true, None => false }) as usize];

// LTR changes an available 32-bit TSS descriptor (type 0x9) to busy (0xB).
// Verify the exact descriptor after loading TR instead of publishing TSS_ACTIVE
// based only on the fact that the LTR instruction returned.
const fn busy_tss_descriptor_matches(base: u32, limit: u32, actual: u64) -> bool {
    match encode_tss_descriptor(base, limit) {
        Some(available) => actual == (available | (0x2u64 << 40)),
        None => false,
    }
}

const _: [(); 1] = [(); busy_tss_descriptor_matches(
    0x1234_5678, 0x67, 0x1200_8B34_5678_0067,
) as usize];
const _: [(); 0] = [(); busy_tss_descriptor_matches(
    0x1234_5678, 0x67, 0x1200_8934_5678_0067,
) as usize];
const _: [(); 0] = [(); busy_tss_descriptor_matches(
    0x1234_5679, 0x67, 0x1200_8B34_5678_0067,
) as usize];
const _: [(); 0] = [(); busy_tss_descriptor_matches(
    0x1234_5678, 0x66, 0x1200_8B34_5678_0067,
) as usize];

/// Confirm that LTR published the exact busy descriptor for this TSS.
///
/// The expected value includes the base, inclusive limit, present bit, and
/// busy 32-bit TSS type; checking only the type would accept a corrupted
/// descriptor that points at another object or truncates the TSS.
pub(crate) fn tss_descriptor_is_busy(base: u32, limit: u32) -> bool {
    let actual = unsafe {
        core::ptr::read_volatile(core::ptr::addr_of!(GDT[TSS_DESCRIPTOR_INDEX]))
    };
    busy_tss_descriptor_matches(base, limit, actual)
}

/// Cross-check the exact busy-TSS descriptor validator against single-bit damage.
///
/// This is a pure test: it never mutates the live GDT entry or the descriptor
/// cached by TR. Every one of the 64 descriptor bits is flipped independently;
/// none of those altered encodings may be accepted for the original base/limit.
pub(crate) fn busy_descriptor_validation_self_test() -> bool {
    const BASE: u32 = 0x1234_5678;
    const LIMIT: u32 = 0x67;
    let available = match encode_tss_descriptor(BASE, LIMIT) {
        Some(value) => value,
        None => return false,
    };
    let expected_busy = available | (0x2u64 << 40);
    if !busy_tss_descriptor_matches(BASE, LIMIT, expected_busy) {
        return false;
    }

    let mut bit = 0;
    while bit < 64 {
        if busy_tss_descriptor_matches(BASE, LIMIT, expected_busy ^ (1u64 << bit)) {
            return false;
        }
        bit += 1;
    }

    !busy_tss_descriptor_matches(BASE ^ 1, LIMIT, expected_busy)
        && !busy_tss_descriptor_matches(BASE, LIMIT - 1, expected_busy)
        && !busy_tss_descriptor_matches(0, LIMIT, expected_busy)
        && !busy_tss_descriptor_matches(u32::MAX, LIMIT, expected_busy)
}

// The inclusive descriptor limit may end at the final 32-bit address, but
// advancing the same range by one byte must be rejected rather than wrapping.
const _: [(); 1] = [(); (match encode_tss_descriptor(0xFFFF_FF98, 0x67) { Some(_) => true, None => false }) as usize];
const _: [(); 1] = [(); (match encode_tss_descriptor(0xFFFF_FF99, 0x67) { None => true, Some(_) => false }) as usize];
const _: [(); 1] = [(); (match encode_tss_descriptor(0x1234_5678, 0x10_0000) { None => true, Some(_) => false }) as usize];

/// A TSS descriptor slot is installable only while it is still zeroed.
const fn tss_descriptor_slot_is_available(existing: u64) -> bool {
    existing == 0
}

const _: [(); 1] = [(); tss_descriptor_slot_is_available(0) as usize];
const _: [(); 0] = [(); tss_descriptor_slot_is_available(0x0000_8900_0000_0067) as usize];
const _: [(); 0] = [(); tss_descriptor_slot_is_available(0x0000_8B00_0000_0067) as usize];

/// Install a 32-bit available TSS descriptor in the still-empty GDT slot 5.
///
/// Kept crate-private so only the TSS lifecycle owner can publish the
/// descriptor. Refuse to overwrite any existing entry: in particular, LTR
/// changes this descriptor to busy, and replacing it would invalidate the
/// processor's task-register contract.
///
/// Returns false when the slot is occupied or the requested limit cannot
/// cover the complete 104-byte TSS / fit the 20-bit descriptor field.
pub(crate) unsafe fn install_tss_descriptor(base: u32, limit: u32) -> bool {
    let current_eflags: u32;
    asm!("pushfd", "pop {0:e}", out(reg) current_eflags, options(preserves_flags));
    if !gdt_mutation_allowed(current_eflags) {
        return false;
    }
    let descriptor = match encode_tss_descriptor(base, limit) {
        Some(descriptor) => descriptor,
        None => return false,
    };
    let slot = core::ptr::addr_of_mut!(GDT[TSS_DESCRIPTOR_INDEX]);
    if !tss_descriptor_slot_is_available(core::ptr::read_volatile(slot)) {
        return false;
    }
    core::ptr::write_volatile(slot, descriptor);
    true
}

extern "C" {
    /// Load GDTR and perform the far control transfer in a dedicated assembly routine.
    fn lionos_load_gdt(pointer: *const DescriptorPointer);
}

pub(crate) unsafe fn init() {
    let current_eflags: u32;
    asm!("pushfd", "pop {0:e}", out(reg) current_eflags, options(preserves_flags));
    if !gdt_mutation_allowed(current_eflags) {
        crate::serial_write("[FAIL] GDT initialization requires maskable interrupts disabled\n");
        crate::halt_forever();
    }
    let pointer = DescriptorPointer {
        limit: (core::mem::size_of::<[u64; GDT_ENTRY_COUNT]>() - 1) as u16,
        base: core::ptr::addr_of!(GDT) as u32,
    };
    lionos_load_gdt(&pointer);
}
