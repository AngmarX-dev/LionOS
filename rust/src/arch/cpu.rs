//! CPUID feature and bootstrap topology discovery for the 32-bit x86 kernel.

/// Features reported by CPUID leaf 1.
///
/// `avx_osxsave` means the processor advertises XSAVE, OSXSAVE and AVX
/// together. It does not mean AVX state has been enabled in XCR0, and this
/// module deliberately does not execute AVX instructions or modify CR4.
#[derive(Clone, Copy)]
pub struct CpuFeatures {
    pub cpuid: bool,
    pub max_basic_leaf: u32,
    pub pse: bool,
    pub pae: bool,
    pub apic: bool,
    pub sse: bool,
    pub sse2: bool,
    pub sse3: bool,
    pub ssse3: bool,
    pub sse41: bool,
    pub sse42: bool,
    pub xsave: bool,
    pub osxsave: bool,
    pub avx_osxsave: bool,
    pub logical_processors_per_package: u8,
    pub initial_apic_id: u8,
}

impl CpuFeatures {
    const fn unavailable() -> Self {
        Self {
            cpuid: false,
            max_basic_leaf: 0,
            pse: false,
            pae: false,
            apic: false,
            sse: false,
            sse2: false,
            sse3: false,
            ssse3: false,
            sse41: false,
            sse42: false,
            xsave: false,
            osxsave: false,
            avx_osxsave: false,
            logical_processors_per_package: 1,
            initial_apic_id: 0,
        }
    }
}

/// Decode CPUID leaf 1 registers without executing the instruction.
pub const fn decode_features(
    max_basic_leaf: u32,
    leaf1_ebx: u32,
    leaf1_ecx: u32,
    leaf1_edx: u32,
) -> CpuFeatures {
    if max_basic_leaf == 0 {
        return CpuFeatures::unavailable();
    }

    let logical_count = ((leaf1_ebx >> 16) & 0xFF) as u8;
    let xsave = leaf1_ecx & (1 << 26) != 0;
    let osxsave = leaf1_ecx & (1 << 27) != 0;
    let avx = leaf1_ecx & (1 << 28) != 0;

    CpuFeatures {
        cpuid: true,
        max_basic_leaf,
        pse: leaf1_edx & (1 << 3) != 0,
        pae: leaf1_edx & (1 << 6) != 0,
        apic: leaf1_edx & (1 << 9) != 0,
        sse: leaf1_edx & (1 << 25) != 0,
        sse2: leaf1_edx & (1 << 26) != 0,
        sse3: leaf1_ecx & (1 << 0) != 0,
        ssse3: leaf1_ecx & (1 << 9) != 0,
        sse41: leaf1_ecx & (1 << 19) != 0,
        sse42: leaf1_ecx & (1 << 20) != 0,
        xsave,
        osxsave,
        avx_osxsave: xsave && osxsave && avx,
        logical_processors_per_package: if logical_count == 0 { 1 } else { logical_count },
        initial_apic_id: (leaf1_ebx >> 24) as u8,
    }
}

/// Read the processor's supported basic CPUID leaf and decode leaf 1.
pub fn features() -> CpuFeatures {
    #[cfg(target_arch = "x86")]
    {
        let maximum = core::arch::x86::__cpuid(0).eax;
        if maximum == 0 {
            return CpuFeatures::unavailable();
        }
        let leaf = core::arch::x86::__cpuid(1);
        return decode_features(maximum, leaf.ebx, leaf.ecx, leaf.edx);
    }

    #[allow(unreachable_code)]
    CpuFeatures::unavailable()
}

/// Validate CPUID bit positions, AVX prerequisites and topology fallbacks.
pub fn self_test() -> bool {
    let edx = (1 << 3) | (1 << 6) | (1 << 9) | (1 << 25) | (1 << 26);
    let ecx = (1 << 0) | (1 << 9) | (1 << 19) | (1 << 20)
        | (1 << 26) | (1 << 27) | (1 << 28);
    let ebx = (12 << 16) | (0x2A << 24);
    let all = decode_features(1, ebx, ecx, edx);

    let no_osxsave = decode_features(1, ebx, ecx & !(1 << 27), edx);
    let no_xsave = decode_features(1, ebx, ecx & !(1 << 26), edx);
    let no_leaf = decode_features(0, ebx, ecx, edx);
    let missing_topology = decode_features(1, 0, ecx, edx);

    all.cpuid
        && all.max_basic_leaf == 1
        && all.pse && all.pae && all.apic && all.sse && all.sse2
        && all.sse3 && all.ssse3 && all.sse41 && all.sse42
        && all.xsave && all.osxsave && all.avx_osxsave
        && all.logical_processors_per_package == 12
        && all.initial_apic_id == 0x2A
        && !no_osxsave.avx_osxsave
        && !no_xsave.avx_osxsave
        && !no_leaf.cpuid
        && !no_leaf.pse && !no_leaf.sse3
        && no_leaf.logical_processors_per_package == 1
        && missing_topology.logical_processors_per_package == 1
        && missing_topology.initial_apic_id == 0
}
