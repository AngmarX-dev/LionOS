//! Flat 32-bit x86 GDT: ring-0/ring-3 code and data plus a 32-bit TSS.
#[repr(C, packed)]
struct DescriptorPointer { limit: u16, base: u32 }

static mut GDT: [u64; 6] = [
    0,
    0x00CF_9A00_0000_FFFF, // ring-0 code, selector 0x08
    0x00CF_9200_0000_FFFF, // ring-0 data, selector 0x10
    0x00CF_FA00_0000_FFFF, // ring-3 code, selector 0x18
    0x00CF_F200_0000_FFFF, // ring-3 data, selector 0x20
    0,                     // 32-bit TSS, selector 0x28
];

/// Encode a byte-granular, present 32-bit available-TSS descriptor.
const fn encode_tss_descriptor(base: u32, limit: u32) -> u64 {
    ((limit & 0xFFFF) as u64)
        | (((base & 0xFFFF) as u64) << 16)
        | ((((base >> 16) & 0xFF) as u64) << 32)
        | (0x89u64 << 40)
        | ((((limit >> 16) & 0x0F) as u64) << 48)
        | ((((base >> 24) & 0xFF) as u64) << 56)
}

// Verify the base, 20-bit limit, and access-byte encoding independently of hardware.
const _: [(); 1] = [(); (encode_tss_descriptor(0x1234_5678, 0x67) == 0x1200_8934_5678_0067) as usize];
const _: [(); 1] = [(); (encode_tss_descriptor(0xFFFF_FFFF, 0xFFFFF) == 0xFF0F_89FF_FFFF_FFFF) as usize];

/// Install a 32-bit available TSS descriptor in GDT slot 5.
pub unsafe fn install_tss_descriptor(base: u32, limit: u32) {
    core::ptr::write_volatile(
        core::ptr::addr_of_mut!(GDT[5]),
        encode_tss_descriptor(base, limit),
    );
}

extern "C" {
    /// Load GDTR and perform the far control transfer in a dedicated assembly routine.
    fn lionos_load_gdt(pointer: *const DescriptorPointer);
}

pub unsafe fn init() {
    let pointer = DescriptorPointer {
        limit: (core::mem::size_of::<[u64; 6]>() - 1) as u16,
        base: core::ptr::addr_of!(GDT) as u32,
    };
    lionos_load_gdt(&pointer);
}
