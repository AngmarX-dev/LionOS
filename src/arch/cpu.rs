//! CPUID feature and bootstrap topology discovery for the 32-bit x86 kernel.


/// Architectural CPUID vendor identity (leaf 0, EBX:EDX:ECX order).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CpuVendor { Intel, Amd, Hygon, Via, Zhaoxin, Unknown }
impl CpuVendor { pub const fn name(self) -> &'static str { match self { Self::Intel => "Intel", Self::Amd => "AMD", Self::Hygon => "Hygon", Self::Via => "VIA", Self::Zhaoxin => "Zhaoxin", Self::Unknown => "Unknown" } } }
/// Decode the 12-byte vendor ID returned by CPUID leaf 0.
pub const fn decode_vendor(ebx: u32, edx: u32, ecx: u32) -> CpuVendor {
    match (ebx, edx, ecx) {
        (1970169159, 1231384169, 1818588270) => CpuVendor::Intel,
        (1752462657, 1769238117, 1145913699) => CpuVendor::Amd,
        (1869052232, 1852131182, 1701734773) => CpuVendor::Hygon,
        (1953391939, 1215460705, 1936487777) => CpuVendor::Via,
        (1750278176, 1751608929, 538995041) => CpuVendor::Zhaoxin,
        _ => CpuVendor::Unknown,
    }
}
const _: [(); 1] = [(); matches!(decode_vendor(1970169159, 1231384169, 1818588270), CpuVendor::Intel) as usize];
const _: [(); 1] = [(); matches!(decode_vendor(1752462657, 1769238117, 1145913699), CpuVendor::Amd) as usize];
const _: [(); 1] = [(); matches!(decode_vendor(1869052232, 1852131182, 1701734773), CpuVendor::Hygon) as usize];
const _: [(); 1] = [(); matches!(decode_vendor(1953391939, 1215460705, 1936487777), CpuVendor::Via) as usize];
const _: [(); 1] = [(); matches!(decode_vendor(1750278176, 1751608929, 538995041), CpuVendor::Zhaoxin) as usize];
const _: [(); 1] = [(); matches!(decode_vendor(0, 0, 0), CpuVendor::Unknown) as usize];
pub fn vendor() -> CpuVendor {
    #[cfg(target_arch = "x86")]
    { if !cpuid_instruction_supported() { return CpuVendor::Unknown; } let r = core::arch::x86::__cpuid(0); return decode_vendor(r.ebx, r.edx, r.ecx); }
    #[allow(unreachable_code)] CpuVendor::Unknown
}

/// Core class reported for the currently executing Intel logical processor.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CpuCoreType {
    /// No recognized hybrid core class was reported.
    Unknown,
    /// Intel Core-class logical processor (CPUID.1AH:EAX[31:24] = 40H).
    IntelCore,
    /// Intel Atom-class logical processor (CPUID.1AH:EAX[31:24] = 20H).
    IntelAtom,
}

/// Read-only snapshot of the architectural IA32_APIC_BASE MSR.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ApicBaseState {
    /// Page-aligned physical base of the local APIC register window.
    pub physical_base: u64,
    /// True on the bootstrap processor, as reported by IA32_APIC_BASE[8].
    pub is_bsp: bool,
    /// IA32_APIC_BASE[11]; this does not imply that interrupt routing is configured.
    pub enabled: bool,
    /// IA32_APIC_BASE[10]; valid only when CPUID advertises x2APIC support.
    pub x2apic_enabled: bool,
}

/// Decode IA32_APIC_BASE without touching hardware or changing controller state.
pub const fn decode_apic_base(
    value: u64,
    physical_address_bits: u8,
    x2apic_supported: bool,
) -> Option<ApicBaseState> {
    if !physical_address_width_valid(physical_address_bits) {
        return None;
    }
    let physical_mask = (1u64 << physical_address_bits) - 1;
    // IA32_APIC_BASE allocates only bits 12..35 to the physical base address,
    // even on CPUs whose general physical-address width is greater than 36.
    // Bits 0..7 and 9 are reserved; bits 8, 10 and 11 are architectural flags.
    const APIC_BASE_ADDRESS_MASK: u64 = 0x0000_000F_FFFF_F000;
    if value & 0x2FF != 0
        || value & !physical_mask != 0
        || value & !(APIC_BASE_ADDRESS_MASK | 0xD00 | 0x2FF) != 0
    {
        return None;
    }
    let enabled = value & (1 << 11) != 0;
    let x2apic_enabled = value & (1 << 10) != 0;
    if x2apic_enabled && (!enabled || !x2apic_supported) {
        return None;
    }
    Some(ApicBaseState {
        physical_base: value & APIC_BASE_ADDRESS_MASK,
        is_bsp: value & (1 << 8) != 0,
        enabled,
        x2apic_enabled,
    })
}


/// Exhaust all low 12-bit IA32_APIC_BASE control combinations with both
/// x2APIC capability states. Only BSP, global-enable and x2APIC-enable bits
/// are defined in this field; x2APIC additionally requires global enable and
/// CPUID capability.
fn apic_base_control_field_domain_is_exact() -> bool {
    let mut low_fields = 0u32;
    while low_fields < 1 << 12 {
        let reserved_clear = low_fields & 0x2FF == 0;
        let bsp = low_fields & (1 << 8) != 0;
        let enabled = low_fields & (1 << 11) != 0;
        let x2apic = low_fields & (1 << 10) != 0;
        let mut capability_case = 0u8;
        while capability_case < 2 {
            let x2apic_supported = capability_case == 1;
            let expected_valid = reserved_clear
                && (!x2apic || enabled)
                && (!x2apic || x2apic_supported);
            let decoded = decode_apic_base(
                0xFEE0_0000 | low_fields as u64,
                36,
                x2apic_supported,
            );
            if decoded.is_some() != expected_valid {
                return false;
            }
            if let Some(state) = decoded {
                if state.physical_base != 0xFEE0_0000
                    || state.is_bsp != bsp
                    || state.enabled != enabled
                    || state.x2apic_enabled != x2apic
                {
                    return false;
                }
            }
            capability_case += 1;
        }
        low_fields += 1;
    }
    true
}

/// Verify that the IA32_APIC_BASE address field obeys both the CPU-reported
/// physical width and its architectural 36-bit ceiling. This sweeps every
/// possible width byte and each address bit without executing RDMSR.
fn apic_base_physical_width_domain_is_exact() -> bool {
    for width in 0u16..=u8::MAX as u16 {
        let bits = width as u8;
        let valid_width = physical_address_width_valid(bits);
        let baseline = decode_apic_base((1 << 11) | (1 << 8), bits, true);
        if baseline.is_some() != valid_width {
            return false;
        }
        let mut address_bit = 12u32;
        while address_bit < 64 {
            let raw = (1u64 << address_bit) | (1 << 11);
            let expected = valid_width && address_bit < bits as u32 && address_bit < 36;
            if decode_apic_base(raw, bits, true).is_some() != expected {
                return false;
            }
            address_bit += 1;
        }
    }
    true
}

/// Gate the IA32_APIC_BASE read before invoking the hardware access callback.
/// Keeping the read behind this pure boundary makes unsupported-CPU behavior
/// testable without executing RDMSR on hardware that may not implement it.
fn apic_base_state_with<F>(features: CpuFeatures, read_msr: F) -> Option<ApicBaseState>
where
    F: FnOnce() -> u64,
{
    if !features.cpuid || !features.apic || !features.msr {
        return None;
    }
    decode_apic_base(read_msr(), features.physical_address_bits, features.x2apic)
}

/// Exhaust all CPUID/APIC/MSR feature combinations and verify that the
/// IA32_APIC_BASE reader is called only when every architectural prerequisite
/// is present. The callback is synthetic; this test never executes RDMSR.
fn apic_base_reader_feature_gate_is_exact() -> bool {
    let mut flags = 0u8;
    while flags < 8 {
        let cpuid = flags & 1 != 0;
        let apic = flags & 2 != 0;
        let msr = flags & 4 != 0;
        let edx = (if apic { 1 << 9 } else { 0 }) | (if msr { 1 << 5 } else { 0 });
        let mut features = decode_features(if cpuid { 1 } else { 0 }, 0, 0, edx);
        features.physical_address_bits = 36;
        let mut reads = 0u8;
        let state = apic_base_state_with(features, || {
            reads += 1;
            0xFEE0_0000 | (1 << 8) | (1 << 11)
        });
        let expected_read = cpuid && apic && msr;
        if reads != expected_read as u8 || state.is_some() != expected_read {
            return false;
        }
        if let Some(state) = state {
            if state.physical_base != 0xFEE0_0000 || !state.is_bsp || !state.enabled || state.x2apic_enabled {
                return false;
            }
        }
        flags += 1;
    }
    true
}

/// Read IA32_APIC_BASE only when CPUID advertises both APIC and MSR support.
/// This routine is observational: it never writes the MSR or changes APIC mode.
///
/// # Safety
/// `features` must be a genuine CPUID-derived snapshot for the logical
/// processor executing this call, and its `cpuid`, `apic`, and `msr`
/// fields must accurately describe that processor. In particular, callers
/// must not synthesize these flags or reuse a snapshot from another processor:
/// if the MSR feature is falsely reported, the `rdmsr` instruction can raise
/// an invalid-opcode exception. The caller must also ensure that execution
/// remains on the processor from which the snapshot was obtained.
#[cfg(target_arch = "x86")]
pub unsafe fn apic_base_state(features: CpuFeatures) -> Option<ApicBaseState> {
    apic_base_state_with(features, || {
        let low: u32;
        let high: u32;
        core::arch::asm!(
            "rdmsr",
            in("ecx") 0x1B_u32,
            out("eax") low,
            out("edx") high,
            options(nostack, preserves_flags),
        );
        ((high as u64) << 32) | low as u64
    })
}

#[cfg(not(target_arch = "x86"))]
pub unsafe fn apic_base_state(_features: CpuFeatures) -> Option<ApicBaseState> {
    None
}

/// Features reported by CPUID leaves 1, 0x7, 0x1A, 0xB and 0x1F.
///
/// `avx_osxsave` means the processor advertises XSAVE, OSXSAVE and AVX
/// together. It does not mean AVX state has been enabled in XCR0. Hybrid
/// metadata describes only the logical processor on which CPUID was run.
#[derive(Clone, Copy)]
pub struct CpuFeatures {
    pub cpuid: bool,
    pub max_basic_leaf: u32,
    /// Implemented physical-address width from CPUID 0x80000008 (or the PAE 36-bit baseline).
    pub physical_address_bits: u8,
    pub pse: bool,
    pub pae: bool,
    /// Execute-disable capability from CPUID 0x80000001:EDX[20].
    /// Detection alone does not enable EFER.NXE or alter page permissions.
    pub nx: bool,
    /// RDMSR/WRMSR availability from CPUID.01H:EDX[5].
    pub msr: bool,
    pub apic: bool,
    /// CPUID.01H:ECX[21] advertises x2APIC capability; it does not mean the mode is enabled.
    pub x2apic: bool,
    pub sse: bool,
    pub sse2: bool,
    pub sse3: bool,
    pub ssse3: bool,
    pub sse41: bool,
    pub sse42: bool,
    pub xsave: bool,
    pub osxsave: bool,
    pub avx_osxsave: bool,
    /// CPUID.7.0:EDX[15] reports Intel hybrid-architecture capability.
    pub hybrid: bool,
    /// Core class of the logical processor executing the CPUID query.
    pub core_type: CpuCoreType,
    pub topology_leaf_supported: bool,
    pub logical_processors_per_package: u16,
    pub initial_apic_id: u32,
}

impl CpuFeatures {
    const fn unavailable() -> Self {
        Self {
            cpuid: false,
            max_basic_leaf: 0,
            physical_address_bits: 0,
            pse: false,
            pae: false,
            nx: false,
            msr: false,
            apic: false,
            x2apic: false,
            sse: false,
            sse2: false,
            sse3: false,
            ssse3: false,
            sse41: false,
            sse42: false,
            xsave: false,
            osxsave: false,
            avx_osxsave: false,
            hybrid: false,
            core_type: CpuCoreType::Unknown,
            topology_leaf_supported: false,
            logical_processors_per_package: 1,
            initial_apic_id: 0,
        }
    }
}

/// Decode CPUID leaf 1 feature flags and legacy topology fields.
pub const fn decode_features(
    max_basic_leaf: u32,
    leaf1_ebx: u32,
    leaf1_ecx: u32,
    leaf1_edx: u32,
) -> CpuFeatures {
    if max_basic_leaf < 1 {
        return CpuFeatures::unavailable();
    }

    let logical_count = ((leaf1_ebx >> 16) & 0xFF) as u16;
    let xsave = leaf1_ecx & (1 << 26) != 0;
    let osxsave = leaf1_ecx & (1 << 27) != 0;
    let avx = leaf1_ecx & (1 << 28) != 0;

    CpuFeatures {
        cpuid: true,
        max_basic_leaf,
        physical_address_bits: 0,
        pse: leaf1_edx & (1 << 3) != 0,
        pae: leaf1_edx & (1 << 6) != 0,
        nx: false,
        msr: leaf1_edx & (1 << 5) != 0,
        apic: leaf1_edx & (1 << 9) != 0,
        x2apic: leaf1_ecx & (1 << 21) != 0,
        sse: leaf1_edx & (1 << 25) != 0,
        sse2: leaf1_edx & (1 << 26) != 0,
        sse3: leaf1_ecx & (1 << 0) != 0,
        ssse3: leaf1_ecx & (1 << 9) != 0,
        sse41: leaf1_ecx & (1 << 19) != 0,
        sse42: leaf1_ecx & (1 << 20) != 0,
        xsave,
        osxsave,
        avx_osxsave: xsave && osxsave && avx,
        hybrid: false,
        core_type: CpuCoreType::Unknown,
        topology_leaf_supported: false,
        logical_processors_per_package: if logical_count == 0 { 1 } else { logical_count },
        initial_apic_id: (leaf1_ebx >> 24) as u32,
    }
}


/// Decode Intel hybrid capability and the executing logical processor's core class.
///
/// Leaf 0x7 subleaf 0 EDX[15] advertises hybrid architecture; leaf 0x1A
/// identifies the current logical processor as Core (40H) or Atom (20H).
/// Unknown classes remain explicit, and non-Intel vendors never inherit the
/// Intel-specific interpretation.
const fn decode_hybrid_core_info(
    mut features: CpuFeatures,
    vendor: CpuVendor,
    max_basic_leaf: u32,
    leaf7_edx: u32,
    leaf1a_eax: u32,
) -> CpuFeatures {
    let hybrid = matches!(vendor, CpuVendor::Intel)
        && max_basic_leaf >= 7
        && leaf7_edx & (1 << 15) != 0;
    features.hybrid = hybrid;
    features.core_type = if hybrid && max_basic_leaf >= 0x1A {
        match (leaf1a_eax >> 24) as u8 {
            0x40 => CpuCoreType::IntelCore,
            0x20 => CpuCoreType::IntelAtom,
            _ => CpuCoreType::Unknown,
        }
    } else {
        CpuCoreType::Unknown
    };
    features
}

const _: [(); 1] = [(); matches!(decode_hybrid_core_info(
    decode_features(1, 0, 0, 0), CpuVendor::Intel, 0x1A, 1 << 15, 0x4000_0000,
).core_type, CpuCoreType::IntelCore) as usize];
const _: [(); 1] = [(); matches!(decode_hybrid_core_info(
    decode_features(1, 0, 0, 0), CpuVendor::Intel, 0x1A, 1 << 15, 0x2000_0000,
).core_type, CpuCoreType::IntelAtom) as usize];

/// Decode extended processor features without treating an unavailable leaf as zero-valued support.
const fn decode_extended_features(
    mut features: CpuFeatures,
    max_extended_leaf: u32,
    leaf_80000001_edx: u32,
) -> CpuFeatures {
    features.nx = max_extended_leaf >= 0x8000_0001
        && leaf_80000001_edx & (1 << 20) != 0;
    features
}

const _: [(); 1] = [(); decode_extended_features(
    decode_features(1, 0, 0, 1 << 6), 0x8000_0001, 1 << 20
).nx as usize];
const _: [(); 0] = [(); decode_extended_features(
    decode_features(1, 0, 0, 1 << 6), 0x8000_0001, 0
).nx as usize];
const _: [(); 0] = [(); decode_extended_features(
    decode_features(1, 0, 0, 1 << 6), 0x8000_0000, 1 << 20
).nx as usize];

/// Validate the physical-address width reported by CPUID 0x80000008.
const fn physical_address_width_valid(bits: u8) -> bool {
    bits >= 32 && bits <= 52
}

/// Decode the architectural physical-address width. PAE predates the extended
/// width leaf and guarantees a 36-bit minimum when that leaf is unavailable.
const fn decode_physical_address_bits(
    max_extended_leaf: u32,
    leaf_80000008_eax: u32,
    pae_supported: bool,
) -> u8 {
    if max_extended_leaf < 0x8000_0008 {
        return if pae_supported { 36 } else { 0 };
    }
    let bits = (leaf_80000008_eax & 0xFF) as u8;
    if physical_address_width_valid(bits) { bits } else { 0 }
}

/// Exhaust every CPUID 0x80000008 physical-address-width byte. The extended
/// leaf is authoritative when present; the legacy PAE 36-bit floor applies
/// only when that leaf is unavailable.
fn physical_address_width_domain_is_exhaustive() -> bool {
    for value in 0u16..=u8::MAX as u16 {
        let bits = value as u8;
        let expected = if bits >= 32 && bits <= 52 { bits } else { 0 };
        let encoded = 0xA5A5_0000 | value as u32;
        if physical_address_width_valid(bits) != (expected != 0)
            || decode_physical_address_bits(0x8000_0008, encoded, true) != expected
            || decode_physical_address_bits(0x8000_0008, encoded, false) != expected
        {
            return false;
        }
    }

    decode_physical_address_bits(0x8000_0007, 0xFFFF_FFFF, true) == 36
        && decode_physical_address_bits(0x8000_0007, 0xFFFF_FFFF, false) == 0
        && decode_physical_address_bits(0x8000_0008, 36, true) == 36
}

/// Apply one valid CPUID 0xB topology level.
///
/// Callers should validate the complete mandatory SMT/core hierarchy before
/// accepting the discovered x2APIC ID. EBX counts are diagnostic only.
pub const fn apply_topology_level(
    mut features: CpuFeatures,
    level_type: u8,
    x2apic_id: u32,
) -> CpuFeatures {
    // EBX[15:0] is diagnostic only; topology is derived from EAX's x2APIC
    // shift field, never from the reported logical-processor count.
    if topology_level_type_valid(level_type) {
        features.topology_leaf_supported = true;
        features.initial_apic_id = x2apic_id;
    }
    features
}

/// Apply a valid CPUID 0x1F topology level, including extended domains.
const fn apply_topology_v2_level(
    mut features: CpuFeatures,
    level_type: u8,
    x2apic_id: u32,
) -> CpuFeatures {
    // EBX[15:0] is for display/diagnostics only and is not an enumeration
    // input. Keep the package-wide fallback count decoded from CPUID leaf 1.
    if topology_v2_level_type_valid(level_type) {
        features.topology_leaf_supported = true;
        features.initial_apic_id = x2apic_id;
    }
    features
}

/// Validate the level number reported in CPUID leaves 0xB and 0x1F against the
/// subleaf that was requested. A malformed or inconsistent sequence must
/// not be allowed to overwrite the last trusted topology level.
const fn topology_level_number_valid(subleaf: u32, reported_level_number: u8) -> bool {
    subleaf <= u8::MAX as u32 && reported_level_number as u32 == subleaf
}

const _: [(); 1] = [(); topology_level_number_valid(0, 0) as usize];
const _: [(); 1] = [(); topology_level_number_valid(1, 1) as usize];
const _: [(); 0] = [(); topology_level_number_valid(1, 0) as usize];
const _: [(); 1] = [(); topology_level_number_valid(32, 32) as usize];
const _: [(); 0] = [(); topology_level_number_valid(256, 0) as usize];

/// Intel defines a type-zero topology subleaf as the end of enumeration.
/// Its EAX and EBX outputs must be zero, while ECX echoes the requested index.
const fn topology_terminator_valid(subleaf: u32, eax: u32, ebx: u32, ecx: u32) -> bool {
    eax == 0
        && ebx == 0
        && ((ecx >> 8) & 0xFF) == 0
        && topology_level_number_valid(subleaf, (ecx & 0xFF) as u8)
        && topology_reserved_bits_valid(eax, ebx, ecx)
}

const _: [(); 1] = [(); topology_terminator_valid(2, 0, 0, 2) as usize];
const _: [(); 1] = [(); topology_terminator_valid(31, 0, 0, 31) as usize];
// The maximum supported level count may place the terminator at subleaf 32.
const _: [(); 1] = [(); topology_terminator_valid(32, 0, 0, 32) as usize];
const _: [(); 0] = [(); topology_terminator_valid(2, 1, 0, 2) as usize];
const _: [(); 0] = [(); topology_terminator_valid(2, 0, 1, 2) as usize];
const _: [(); 0] = [(); topology_terminator_valid(2, 0, 0, 0x0102) as usize];
const _: [(); 0] = [(); topology_terminator_valid(2, 0, 0, 3) as usize];

/// Accept topology only after both mandatory levels and a valid terminator.
const fn topology_enumeration_complete(accepted_levels: u8, terminated: bool) -> bool {
    accepted_levels >= 2 && terminated
}

const _: [(); 1] = [(); topology_enumeration_complete(2, true) as usize];
const _: [(); 1] = [(); topology_enumeration_complete(32, true) as usize];
const _: [(); 0] = [(); topology_enumeration_complete(1, true) as usize];
const _: [(); 0] = [(); topology_enumeration_complete(2, false) as usize];

/// Intel requires the logical-processor and core domains at subleaves 0 and 1.
/// For leaf 0x1F, later subleaf indices define hierarchy order; the numeric
/// domain identifiers are descriptive and must not be treated as rank values.
const fn topology_hierarchy_level_valid(
    subleaf: u32,
    previous_level_type: u8,
    current_level_type: u8,
    extended_domains: bool,
) -> bool {
    if subleaf == 0 {
        return current_level_type == 1;
    }
    if subleaf == 1 {
        return previous_level_type == 1 && current_level_type == 2;
    }
    extended_domains && topology_v2_level_type_valid(current_level_type)
}

const _: [(); 1] = [(); topology_hierarchy_level_valid(0, 0, 1, true) as usize];
const _: [(); 1] = [(); topology_hierarchy_level_valid(1, 1, 2, true) as usize];
const _: [(); 0] = [(); topology_hierarchy_level_valid(0, 0, 2, true) as usize];
const _: [(); 0] = [(); topology_hierarchy_level_valid(1, 1, 3, true) as usize];
const _: [(); 1] = [(); topology_hierarchy_level_valid(2, 2, 5, true) as usize];
const _: [(); 1] = [(); topology_hierarchy_level_valid(2, 5, 4, true) as usize];
const _: [(); 1] = [(); topology_hierarchy_level_valid(3, 4, 3, true) as usize];
const _: [(); 0] = [(); topology_hierarchy_level_valid(2, 2, 3, false) as usize];
const _: [(); 0] = [(); topology_hierarchy_level_valid(2, 2, 7, true) as usize];

/// CPUID leaf 0xB defines only SMT (1) and core (2) level types.
const fn topology_level_type_valid(level_type: u8) -> bool {
    level_type == 1 || level_type == 2
}

/// CPUID leaf 0x1F supports logical-processor, core, module, tile, die and
/// die-group domains. Unknown future identifiers are rejected conservatively.
const fn topology_v2_level_type_valid(level_type: u8) -> bool {
    level_type >= 1 && level_type <= 6
}

const _: [(); 1] = [(); topology_v2_level_type_valid(1) as usize];
const _: [(); 1] = [(); topology_v2_level_type_valid(2) as usize];
const _: [(); 1] = [(); topology_v2_level_type_valid(3) as usize];
const _: [(); 1] = [(); topology_v2_level_type_valid(4) as usize];
const _: [(); 1] = [(); topology_v2_level_type_valid(5) as usize];
const _: [(); 1] = [(); topology_v2_level_type_valid(6) as usize];
const _: [(); 0] = [(); topology_v2_level_type_valid(0) as usize];
const _: [(); 0] = [(); topology_v2_level_type_valid(7) as usize];

const _: [(); 1] = [(); topology_level_type_valid(1) as usize];
const _: [(); 1] = [(); topology_level_type_valid(2) as usize];
const _: [(); 0] = [(); topology_level_type_valid(0) as usize];
const _: [(); 0] = [(); topology_level_type_valid(3) as usize];

/// A non-terminating topology level must report a nonzero 16-bit processor count.
const fn topology_level_count_valid(ebx: u32) -> bool {
    (ebx & 0xFFFF) != 0 && ebx & 0xFFFF_0000 == 0
}

/// Each outer topology level contains at least as many logical processors as
/// the preceding inner level (for example, package count >= SMT count).
const fn topology_level_count_order_valid(previous: u16, current: u16) -> bool {
    current >= previous
}

const _: [(); 1] = [(); topology_level_count_valid(1) as usize];
const _: [(); 1] = [(); topology_level_count_valid(0xFFFF) as usize];
const _: [(); 0] = [(); topology_level_count_valid(0) as usize];
const _: [(); 0] = [(); topology_level_count_valid(0x0001_0001) as usize];
const _: [(); 1] = [(); topology_level_count_order_valid(1, 1) as usize];
const _: [(); 1] = [(); topology_level_count_order_valid(2, 8) as usize];
const _: [(); 1] = [(); topology_level_count_order_valid(0xFFFF, 0xFFFF) as usize];
const _: [(); 0] = [(); topology_level_count_order_valid(8, 2) as usize];

/// Exhaust the complete 16-bit logical-processor count field and independently
/// set every reserved upper EBX bit alongside a valid nonzero count.
fn topology_level_count_domain_is_exact() -> bool {
    let mut count = 0u32;
    while count <= 0xFFFF {
        if topology_level_count_valid(count) != (count != 0) {
            return false;
        }
        count += 1;
    }

    let mut reserved_bit = 16u32;
    while reserved_bit < 32 {
        if topology_level_count_valid(1 | (1u32 << reserved_bit)) {
            return false;
        }
        reserved_bit += 1;
    }
    true
}

/// Validate the CPUID 0xB/0x1F x2APIC-ID shift field.
const fn topology_shift_valid(shift: u8) -> bool {
    // EAX[4:0] is the complete architectural shift field.
    shift < 32
}

const fn topology_shift_order_valid(previous_shift: u8, current_shift: u8) -> bool {
    current_shift >= previous_shift
}

const _: [(); 1] = [(); topology_shift_valid(0) as usize];
const _: [(); 1] = [(); topology_shift_valid(1) as usize];
const _: [(); 1] = [(); topology_shift_valid(31) as usize];
const _: [(); 1] = [(); topology_shift_order_valid(0, 1) as usize];
const _: [(); 1] = [(); topology_shift_order_valid(4, 4) as usize];
const _: [(); 0] = [(); topology_shift_order_valid(4, 3) as usize];

/// Reject nonzero reserved bits in CPUID leaves 0xB and 0x1F EAX, EBX and ECX fields.
/// Only EAX[4:0], EBX[15:0], and ECX[15:0] carry defined level data.
const fn topology_reserved_bits_valid(eax: u32, ebx: u32, ecx: u32) -> bool {
    eax & !0x1F == 0 && ebx & 0xFFFF_0000 == 0 && ecx & 0xFFFF_0000 == 0
}

const _: [(); 1] = [(); topology_reserved_bits_valid(0x1F, 0xFFFF, 0x0201) as usize];
const _: [(); 0] = [(); topology_reserved_bits_valid(0x20, 1, 0x0100) as usize];
const _: [(); 0] = [(); topology_reserved_bits_valid(0, 0x0001_0000, 0x0100) as usize];
const _: [(); 0] = [(); topology_reserved_bits_valid(0, 1, 0x0001_0100) as usize];

/// Feed every reserved topology-register bit through the complete leaf parser.
fn topology_reserved_bits_rejected_by_enumerator() -> bool {
    let baseline = decode_features(1, 0x0C00_0000, 0, 0);
    let mut field = 0u32;
    while field < 3 {
        let first_reserved = if field == 0 { 5 } else { 16 };
        let mut bit = first_reserved;
        while bit < 32 {
            let mask = 1u32 << bit;
            let malformed = enumerate_topology_leaf_with(
                baseline,
                0x1F,
                true,
                |_, subleaf| match subleaf {
                    0 => {
                        let mut registers = TopologyRegisters {
                            eax: 0, ebx: 2, ecx: 0x100, edx: 0x1234,
                        };
                        match field {
                            0 => registers.eax |= mask,
                            1 => registers.ebx |= mask,
                            _ => registers.ecx |= mask,
                        }
                        registers
                    }
                    1 => TopologyRegisters { eax: 1, ebx: 2, ecx: 0x201, edx: 0x1234 },
                    _ => TopologyRegisters { eax: 0, ebx: 0, ecx: 2, edx: 0x1234 },
                },
            );
            if malformed.topology_leaf_supported || malformed.initial_apic_id != baseline.initial_apic_id {
                return false;
            }
            bit += 1;
        }
        field += 1;
    }
    true
}

/// Reject a topology hierarchy if any level or its terminator reports a different
/// x2APIC ID from the first accepted subleaf.
fn topology_apic_id_mismatch_rejected_by_enumerator() -> bool {
    let baseline = decode_features(1, 0x0C00_0000, 0, 0);
    let mismatch_cases = [1u32, 2u32];
    let mut case_index = 0usize;
    while case_index < mismatch_cases.len() {
        let mismatch_subleaf = mismatch_cases[case_index];
        let malformed = enumerate_topology_leaf_with(
            baseline,
            0x1F,
            true,
            |_, subleaf| {
                let apic_id = if subleaf == mismatch_subleaf { 0x1235 } else { 0x1234 };
                match subleaf {
                    0 => TopologyRegisters { eax: 0, ebx: 2, ecx: 0x100, edx: apic_id },
                    1 => TopologyRegisters { eax: 1, ebx: 2, ecx: 0x201, edx: apic_id },
                    _ => TopologyRegisters { eax: 0, ebx: 0, ecx: 2, edx: apic_id },
                }
            },
        );
        if malformed.topology_leaf_supported
            || malformed.initial_apic_id != baseline.initial_apic_id
        {
            return false;
        }
        case_index += 1;
    }
    true
}

/// Exhaust all 256 CPUID 0x1F level-type encodings through the full parser.
/// Type zero is a terminator; all defined domain types 1..=6 are accepted
/// at later levels, while reserved values must fail closed.
fn topology_v2_level_types_exhaustively_validated() -> bool {
    let fallback = decode_features(1, 0x0C00_0000, 0, 0);
    let mut level_type = 0u32;
    while level_type < 256 {
        let parsed = enumerate_topology_leaf_with(
            fallback,
            0x1F,
            true,
            |_, subleaf| match subleaf {
                0 => TopologyRegisters { eax: 0, ebx: 2, ecx: 0x100, edx: 0x1234 },
                1 => TopologyRegisters { eax: 1, ebx: 2, ecx: 0x201, edx: 0x1234 },
                2 if level_type == 0 => {
                    TopologyRegisters { eax: 0, ebx: 0, ecx: 2, edx: 0x1234 }
                }
                2 => TopologyRegisters {
                    eax: 2,
                    ebx: 2,
                    ecx: (level_type << 8) | 2,
                    edx: 0x1234,
                },
                _ => TopologyRegisters { eax: 0, ebx: 0, ecx: 3, edx: 0x1234 },
            },
        );
        let expected_valid = level_type <= 6;
        if parsed.topology_leaf_supported != expected_valid
            || parsed.initial_apic_id
                != if expected_valid { 0x1234 } else { fallback.initial_apic_id }
        {
            return false;
        }
        level_type += 1;
    }
    true
}

/// Exercise all 65,025 nonzero 8-bit SMT/Core processor-count pairs through
/// the full CPUID 0x1F parser, including equal and descending boundaries.
fn topology_level_count_order_domain_is_exhaustive() -> bool {
    let fallback = decode_features(1, 0x0C00_0000, 0, 0);
    let mut previous = 1u32;
    while previous <= 255 {
        let mut current = 1u32;
        while current <= 255 {
            let parsed = enumerate_topology_leaf_with(
                fallback,
                0x1F,
                true,
                |_, subleaf| match subleaf {
                    0 => TopologyRegisters {
                        eax: 0,
                        ebx: previous,
                        ecx: 0x100,
                        edx: 0x1234,
                    },
                    1 => TopologyRegisters {
                        eax: 1,
                        ebx: current,
                        ecx: 0x201,
                        edx: 0x1234,
                    },
                    _ => TopologyRegisters {
                        eax: 0,
                        ebx: 0,
                        ecx: 2,
                        edx: 0x1234,
                    },
                },
            );
            let expected_valid = current >= previous;
            if parsed.topology_leaf_supported != expected_valid
                || parsed.initial_apic_id
                    != if expected_valid { 0x1234 } else { fallback.initial_apic_id }
            {
                return false;
            }
            current += 1;
        }
        previous += 1;
    }

    // Exercise the maximum representable count at both levels independently.
    let maximum = enumerate_topology_leaf_with(
        fallback,
        0x1F,
        true,
        |_, subleaf| match subleaf {
            0 => TopologyRegisters { eax: 0, ebx: 0xFFFF, ecx: 0x100, edx: 0x1234 },
            1 => TopologyRegisters { eax: 1, ebx: 0xFFFF, ecx: 0x201, edx: 0x1234 },
            _ => TopologyRegisters { eax: 0, ebx: 0, ecx: 2, edx: 0x1234 },
        },
    );
    maximum.topology_leaf_supported && maximum.initial_apic_id == 0x1234
}

/// Exercise every ordered pair of CPUID topology shift values through the full leaf parser.
/// The second hierarchy level must never report a narrower shift than the SMT level.
fn topology_shift_order_domain_is_exhaustive() -> bool {
    let fallback = decode_features(1, 0x0C00_0000, 0, 0);
    let mut previous = 0u32;
    while previous < 32 {
        let mut current = 0u32;
        while current < 32 {
            let parsed = enumerate_topology_leaf_with(
                fallback,
                0x1F,
                true,
                |_, subleaf| match subleaf {
                    0 => TopologyRegisters {
                        eax: previous,
                        ebx: 2,
                        ecx: 0x100,
                        edx: 0x1234,
                    },
                    1 => TopologyRegisters {
                        eax: current,
                        ebx: 2,
                        ecx: 0x201,
                        edx: 0x1234,
                    },
                    _ => TopologyRegisters {
                        eax: 0,
                        ebx: 0,
                        ecx: 2,
                        edx: 0x1234,
                    },
                },
            );
            let expected_valid = current >= previous;
            if parsed.topology_leaf_supported != expected_valid
                || parsed.initial_apic_id
                    != if expected_valid { 0x1234 } else { fallback.initial_apic_id }
            {
                return false;
            }
            current += 1;
        }
        previous += 1;
    }
    true
}

/** Exhaust every bit in the CPUID topology EAX, EBX and ECX register fields. */
fn topology_reserved_bits_domain_is_exact() -> bool {
    let mut field = 0u32;
    while field < 3 {
        let mut bit = 0u32;
        while bit < 32 {
            let mask = 1u32 << bit;
            let (eax, ebx, ecx, allowed) = match field {
                0 => (mask, 0, 0, 0x0000_001F),
                1 => (0, mask, 0, 0x0000_FFFF),
                _ => (0, 0, mask, 0x0000_FFFF),
            };
            if topology_reserved_bits_valid(eax, ebx, ecx) != (mask & allowed != 0) {
                return false;
            }
            bit += 1;
        }
        field += 1;
    }
    true
}

/// All subleaves of CPUID 0xB/0x1F describe the same executing logical processor;
/// the x2APIC ID must therefore remain identical across accepted levels.
const fn topology_apic_id_consistent(first_id: u32, current_id: u32) -> bool {
    first_id == current_id
}

const _: [(); 1] = [(); topology_apic_id_consistent(0, 0) as usize];
const _: [(); 1] = [(); topology_apic_id_consistent(0x1234, 0x1234) as usize];
const _: [(); 0] = [(); topology_apic_id_consistent(0x1234, 0x1235) as usize];

/// Register image returned by one synthetic or hardware CPUID topology read.
#[derive(Clone, Copy)]
struct TopologyRegisters {
    eax: u32,
    ebx: u32,
    ecx: u32,
    edx: u32,
}

/// Enumerate one Intel extended-topology CPUID leaf using an injectable reader.
///
/// Keeping the validation algorithm independent from the CPUID instruction
/// allows boot self-tests to exercise complete, malformed and unterminated
/// hierarchies without depending on the host CPU's topology.
fn enumerate_topology_leaf_with<F>(
    mut features: CpuFeatures,
    leaf: u32,
    extended_domains: bool,
    mut read: F,
) -> CpuFeatures
where
    F: FnMut(u32, u32) -> TopologyRegisters,
{
    let fallback_features = features;
    let mut accepted_levels = 0u8;
    let mut terminated = false;
    let mut previous_level_type = 0u8;
    let mut previous_shift = 0u8;
    let mut previous_level_count = 0u16;
    let mut topology_apic_id = None;

    // Permit 32 reported levels followed by the type-zero terminator at subleaf 32.
    for subleaf in 0..=32u32 {
        let topology = read(leaf, subleaf);
        let reported_level_number = (topology.ecx & 0xFF) as u8;
        let level_type = ((topology.ecx >> 8) & 0xFF) as u8;
        // EBX[15:0] is informational; EAX[4:0] carries topology shifts.
        let shift = (topology.eax & 0x1F) as u8;
        // A type-zero level is the architectural terminator, not an ordinary
        // malformed level. Intel requires its EAX and EBX outputs to be zero.
        if level_type == 0 {
            if !topology_terminator_valid(
                subleaf,
                topology.eax,
                topology.ebx,
                topology.ecx,
            ) || topology_apic_id
                .map_or(false, |first_id| !topology_apic_id_consistent(first_id, topology.edx))
            {
                return fallback_features;
            }
            terminated = true;
            break;
        }

        let valid_type = if extended_domains {
            topology_v2_level_type_valid(level_type)
        } else {
            topology_level_type_valid(level_type)
        };
        let valid_order = topology_hierarchy_level_valid(
            subleaf,
            previous_level_type,
            level_type,
            extended_domains,
        );

        // A nonzero but reserved domain identifier is not a valid terminator.
        // Reject the leaf rather than silently treating reserved output as the
        // end of an otherwise accepted hierarchy.
        if !valid_type {
            return fallback_features;
        }

        if !topology_reserved_bits_valid(topology.eax, topology.ebx, topology.ecx)
            || !topology_level_count_valid(topology.ebx)
            || !topology_level_count_order_valid(previous_level_count, (topology.ebx & 0xFFFF) as u16)
            || !topology_level_number_valid(subleaf, reported_level_number)
            || !valid_order
            || !topology_shift_valid(shift)
            || !topology_shift_order_valid(previous_shift, shift)
            || topology_apic_id
                .map_or(false, |first_id| !topology_apic_id_consistent(first_id, topology.edx))
        {
            // A malformed level invalidates the entire leaf. Do not retain
            // the previously accepted prefix as if it were a complete tree.
            return fallback_features;
        }

        previous_level_type = level_type;
        previous_shift = shift;
        previous_level_count = (topology.ebx & 0xFFFF) as u16;
        accepted_levels += 1;
        if topology_apic_id.is_none() {
            topology_apic_id = Some(topology.edx);
        }

        features = if extended_domains {
            apply_topology_v2_level(features, level_type, topology.edx)
        } else {
            apply_topology_level(features, level_type, topology.edx)
        };
    }

    // Do not publish a partial or unterminated hierarchy. Both mandatory
    // levels and the architectural type-zero terminator must be observed.
    if topology_enumeration_complete(accepted_levels, terminated) {
        features
    } else {
        fallback_features
    }
}

/// Read one hardware topology subleaf and pass it through the shared validator.
#[cfg(target_arch = "x86")]
fn enumerate_topology_leaf(
    features: CpuFeatures,
    leaf: u32,
    extended_domains: bool,
) -> CpuFeatures {
    enumerate_topology_leaf_with(features, leaf, extended_domains, |leaf, subleaf| {
        let registers = core::arch::x86::__cpuid_count(leaf, subleaf);
        TopologyRegisters {
            eax: registers.eax,
            ebx: registers.ebx,
            ecx: registers.ecx,
            edx: registers.edx,
        }
    })
}

/// Test whether EFLAGS.ID is writable before executing CPUID.
///
/// CPUID is optional on early 32-bit x86 processors. Toggling ID (bit 21)
/// and reading it back is the architectural availability check. The original
/// EFLAGS value is restored before returning, including the caller's IF state.
#[cfg(target_arch = "x86")]
fn cpuid_instruction_supported() -> bool {
    let original_flags: u32;
    let observed_flags: u32;
    unsafe {
        core::arch::asm!(
            "pushfd",
            "pop {original:e}",
            "mov {observed:e}, {original:e}",
            "xor {observed:e}, 0x00200000",
            "push {observed:e}",
            "popfd",
            "pushfd",
            "pop {observed:e}",
            "push {original:e}",
            "popfd",
            original = lateout(reg) original_flags,
            observed = lateout(reg) observed_flags,
        );
    }
    (original_flags ^ observed_flags) & (1 << 21) != 0
}

/// Select the best validated topology candidate without publishing a partial leaf.
/// A malformed preferred 0x1F leaf falls back to a complete 0xB leaf; if both
/// candidates are invalid or unavailable, preserve the original leaf-1 data.
fn select_topology_features(
    fallback: CpuFeatures,
    extended: Option<CpuFeatures>,
    legacy: Option<CpuFeatures>,
) -> CpuFeatures {
    if let Some(candidate) = extended {
        if candidate.topology_leaf_supported {
            return candidate;
        }
    }
    if let Some(candidate) = legacy {
        if candidate.topology_leaf_supported {
            return candidate;
        }
    }
    fallback
}

/// Read CPUID leaf 1 and prefer V2 extended topology (0x1F) over leaf 0xB.
pub fn features() -> CpuFeatures {
    #[cfg(target_arch = "x86")]
    {
        if !cpuid_instruction_supported() {
            return CpuFeatures::unavailable();
        }
        let vendor_registers = core::arch::x86::__cpuid(0);
        let maximum = vendor_registers.eax;
        if maximum < 1 {
            return CpuFeatures::unavailable();
        }
        let vendor = decode_vendor(
            vendor_registers.ebx,
            vendor_registers.edx,
            vendor_registers.ecx,
        );

        let leaf = core::arch::x86::__cpuid(1);
        let extended_maximum = core::arch::x86::__cpuid(0x8000_0000).eax;
        let extended_width_eax = if extended_maximum >= 0x8000_0008 {
            core::arch::x86::__cpuid(0x8000_0008).eax
        } else {
            0
        };
        let extended_features_edx = if extended_maximum >= 0x8000_0001 {
            core::arch::x86::__cpuid(0x8000_0001).edx
        } else {
            0
        };
        let mut result = decode_features(maximum, leaf.ebx, leaf.ecx, leaf.edx);
        let hybrid_leaf7_edx = if vendor == CpuVendor::Intel && maximum >= 7 {
            core::arch::x86::__cpuid_count(7, 0).edx
        } else {
            0
        };
        let hybrid_leaf1a_eax = if maximum >= 0x1A && hybrid_leaf7_edx & (1 << 15) != 0 {
            core::arch::x86::__cpuid(0x1A).eax
        } else {
            0
        };
        result = decode_hybrid_core_info(
            result,
            vendor,
            maximum,
            hybrid_leaf7_edx,
            hybrid_leaf1a_eax,
        );
        result.physical_address_bits = decode_physical_address_bits(
            extended_maximum,
            extended_width_eax,
            result.pae,
        );
        result = decode_extended_features(
            result,
            extended_maximum,
            extended_features_edx,
        );

        let extended = if maximum >= 0x1F {
            Some(enumerate_topology_leaf(result, 0x1F, true))
        } else {
            None
        };
        // Avoid the legacy CPUID read unless the preferred leaf is absent or
        // fails validation; valid extended topology remains the fast path.
        if extended.map_or(false, |candidate| candidate.topology_leaf_supported) {
            return extended.unwrap_or(result);
        }
        let legacy = if maximum >= 0xB {
            Some(enumerate_topology_leaf(result, 0xB, false))
        } else {
            None
        };
        return select_topology_features(result, extended, legacy);
    }

    #[allow(unreachable_code)]
    CpuFeatures::unavailable()
}

/// Validate feature decoding, topology enumeration and fallback behavior.
pub fn self_test() -> bool {
    if !physical_address_width_domain_is_exhaustive()
        || !apic_base_control_field_domain_is_exact()
        || !apic_base_reader_feature_gate_is_exact()
        || !apic_base_physical_width_domain_is_exact()
        || !topology_level_count_domain_is_exact()
        || !topology_reserved_bits_domain_is_exact()
        || !topology_reserved_bits_rejected_by_enumerator()
        || !topology_apic_id_mismatch_rejected_by_enumerator()
        || !topology_v2_level_types_exhaustively_validated()
        || !topology_level_count_order_domain_is_exhaustive()
    { return false; }
    let edx = (1 << 3) | (1 << 5) | (1 << 6) | (1 << 9) | (1 << 25) | (1 << 26);
    let ecx = (1 << 0) | (1 << 9) | (1 << 19) | (1 << 20) | (1 << 21)
        | (1 << 26) | (1 << 27) | (1 << 28);
    let ebx = (12 << 16) | (0x2A << 24);
    let all = decode_features(1, ebx, ecx, edx);
    let hybrid_core = decode_hybrid_core_info(
        all, CpuVendor::Intel, 0x1A, 1 << 15, 0x4000_0000,
    );
    let hybrid_atom = decode_hybrid_core_info(
        all, CpuVendor::Intel, 0x1A, 1 << 15, 0x2000_0000,
    );
    let hybrid_unknown_type = decode_hybrid_core_info(
        all, CpuVendor::Intel, 0x1A, 1 << 15, 0x1000_0000,
    );
    let hybrid_no_leaf1a = decode_hybrid_core_info(
        all, CpuVendor::Intel, 7, 1 << 15, 0x4000_0000,
    );
    // Leaf 7 and leaf 0x1A have independent availability boundaries.
    let hybrid_leaf7_unavailable = decode_hybrid_core_info(
        all, CpuVendor::Intel, 6, 1 << 15, 0x4000_0000,
    );
    let hybrid_leaf1a_unavailable = decode_hybrid_core_info(
        all, CpuVendor::Intel, 0x19, 1 << 15, 0x4000_0000,
    );
    let no_hybrid_flag = decode_hybrid_core_info(
        all, CpuVendor::Intel, 0x1A, 0, 0x4000_0000,
    );
    let non_intel_hybrid_bits = decode_hybrid_core_info(
        all, CpuVendor::Amd, 0x1A, 1 << 15, 0x4000_0000,
    );

    let apic_xapic = decode_apic_base(0xFEE0_0000 | (1 << 8) | (1 << 11), 36, true);
    let apic_x2 = decode_apic_base(0xFEE0_0000 | (1 << 8) | (1 << 10) | (1 << 11), 36, true);
    let apic_disabled = decode_apic_base(0xFEE0_0000 | (1 << 8), 36, true);
    let apic_reserved_low = decode_apic_base(0xFEE0_0001 | (1 << 11), 36, true);
    let apic_reserved_bit9 = decode_apic_base(0xFEE0_0000 | (1 << 9) | (1 << 11), 36, true);
    let apic_out_of_width = decode_apic_base((1u64 << 36) | 0xFEE0_0000 | (1 << 11), 36, true);
    let apic_x2_unsupported = decode_apic_base(0xFEE0_0000 | (1 << 10) | (1 << 11), 36, false);
    let apic_x2_without_enable = decode_apic_base(0xFEE0_0000 | (1 << 10), 36, true);
    let apic_bad_width = decode_apic_base(0xFEE0_0000 | (1 << 11), 31, true);
    let apic_reserved_bit36 = decode_apic_base(0xFEE0_0000 | (1 << 36) | (1 << 11), 52, true);
    let apic_reserved_bit51 = decode_apic_base(0xFEE0_0000 | (1 << 51) | (1 << 11), 52, true);
    let apic_max_base = decode_apic_base(0x0000_000F_FFFF_F000 | (1 << 11), 52, true);
    let apic_base_beyond_cpu_width = decode_apic_base((1u64 << 35) | (1 << 11), 35, true);
    // Sweep every reserved low and upper IA32_APIC_BASE bit independently.
    // Bits 0..7, 9 and 36..63 must never be accepted as address or flag data.
    let mut apic_reserved_fields_rejected = true;
    let mut reserved_bit = 0u32;
    while reserved_bit < 64 {
        if reserved_bit <= 7 || reserved_bit == 9 || reserved_bit >= 36 {
            let candidate = 0xFEE0_0000 | (1 << 11) | (1u64 << reserved_bit);
            if decode_apic_base(candidate, 52, true).is_some() {
                apic_reserved_fields_rejected = false;
            }
        }
        reserved_bit += 1;
    }
    let no_osxsave = decode_features(1, ebx, ecx & !(1 << 27), edx);
    let no_msr = decode_features(1, ebx, ecx, edx & !(1 << 5));
    let no_xsave = decode_features(1, ebx, ecx & !(1 << 26), edx);
    let no_x2apic = decode_features(1, ebx, ecx & !(1 << 21), edx);
    let x2apic_without_legacy_apic = decode_features(1, ebx, ecx, edx & !(1 << 9));
    let no_leaf = decode_features(0, ebx, ecx, edx);
    let missing_topology = decode_features(1, 0, ecx, edx);
    let nx_supported = decode_extended_features(all, 0x8000_0001, 1 << 20);
    let nx_unsupported = decode_extended_features(all, 0x8000_0001, 0);
    let nx_without_msr = decode_extended_features(no_msr, 0x8000_0001, 1 << 20);
    let nx_leaf_unavailable = decode_extended_features(all, 0x8000_0000, 1 << 20);
    let smt = apply_topology_level(all, 1, 0x1234);
    let package = apply_topology_level(smt, 2, 0x1234);
    let v2_smt = apply_topology_v2_level(all, 1, 0x1234);
    let v2_core = apply_topology_v2_level(v2_smt, 2, 0x1234);
    let v2_module = apply_topology_v2_level(v2_core, 3, 0x1234);
    let v2_tile = apply_topology_v2_level(v2_module, 4, 0x1234);
    let v2_die = apply_topology_v2_level(v2_tile, 5, 0x1234);
    let v2_die_group = apply_topology_v2_level(v2_die, 6, 0x1234);
    let v2_reserved = apply_topology_v2_level(v2_die_group, 7, 0xFFFF);
    let invalid_level = apply_topology_level(all, 0, 0xFFFF);
    let reserved_level = apply_topology_level(all, 3, 0xFFFF);

    // Exercise the complete leaf enumerator with deterministic register images:
    // SMT, core, then the architectural type-zero terminator.
    let synthetic_v2 = enumerate_topology_leaf_with(all, 0x1F, true, |_, subleaf| {
        match subleaf {
            0 => TopologyRegisters { eax: 0, ebx: 2, ecx: 0x100, edx: 0x1234 },
            1 => TopologyRegisters { eax: 1, ebx: 2, ecx: 0x201, edx: 0x1234 },
            _ => TopologyRegisters { eax: 0, ebx: 0, ecx: 2, edx: 0x1234 },
        }
    });
    let malformed_v2 = enumerate_topology_leaf_with(all, 0x1F, true, |_, subleaf| {
        match subleaf {
            0 => TopologyRegisters { eax: 0, ebx: 2, ecx: 0x100, edx: 0x1234 },
            1 => TopologyRegisters { eax: 1, ebx: 2, ecx: 0x201, edx: 0x1234 },
            _ => TopologyRegisters { eax: 0, ebx: 0, ecx: 2, edx: 0x1235 },
        }
    });
    let synthetic_v1 = enumerate_topology_leaf_with(all, 0xB, false, |_, subleaf| {
        match subleaf {
            0 => TopologyRegisters { eax: 0, ebx: 2, ecx: 0x100, edx: 0x5678 },
            1 => TopologyRegisters { eax: 1, ebx: 2, ecx: 0x201, edx: 0x5678 },
            _ => TopologyRegisters { eax: 0, ebx: 0, ecx: 2, edx: 0x5678 },
        }
    });
    let malformed_v1 = enumerate_topology_leaf_with(all, 0xB, false, |_, subleaf| {
        match subleaf {
            0 => TopologyRegisters { eax: 0, ebx: 2, ecx: 0x100, edx: 0x5678 },
            1 => TopologyRegisters { eax: 1, ebx: 2, ecx: 0x201, edx: 0x5678 },
            2 => TopologyRegisters { eax: 2, ebx: 2, ecx: 0x302, edx: 0x5678 },
            _ => TopologyRegisters { eax: 0, ebx: 0, ecx: 3, edx: 0x5678 },
        }
    });
    // Prefer a complete 0x1F hierarchy, fall back to a complete 0xB
    // hierarchy when 0x1F is malformed, and retain leaf-1 identity if neither
    // topology source is trustworthy.
    let preferred_topology = select_topology_features(all, Some(synthetic_v2), Some(synthetic_v1));
    let legacy_fallback_topology = select_topology_features(all, Some(malformed_v2), Some(synthetic_v1));
    let leaf1_fallback_topology = select_topology_features(all, Some(malformed_v2), Some(malformed_v1));

    // A malformed later level or terminator invalidates the entire leaf,
    // rather than publishing a plausible but incomplete topology prefix.
    let descending_shift_v2 = enumerate_topology_leaf_with(all, 0x1F, true, |_, subleaf| {
        match subleaf {
            0 => TopologyRegisters { eax: 4, ebx: 2, ecx: 0x100, edx: 0x1234 },
            1 => TopologyRegisters { eax: 3, ebx: 2, ecx: 0x201, edx: 0x1234 },
            _ => TopologyRegisters { eax: 0, ebx: 0, ecx: 2, edx: 0x1234 },
        }
    });
    let reserved_domain_v2 = enumerate_topology_leaf_with(all, 0x1F, true, |_, subleaf| {
        match subleaf {
            0 => TopologyRegisters { eax: 0, ebx: 2, ecx: 0x100, edx: 0x1234 },
            1 => TopologyRegisters { eax: 1, ebx: 2, ecx: 0x201, edx: 0x1234 },
            2 => TopologyRegisters { eax: 2, ebx: 2, ecx: 0x702, edx: 0x1234 },
            _ => TopologyRegisters { eax: 0, ebx: 0, ecx: 3, edx: 0x1234 },
        }
    });
    let malformed_terminator_v2 = enumerate_topology_leaf_with(all, 0x1F, true, |_, subleaf| {
        match subleaf {
            0 => TopologyRegisters { eax: 0, ebx: 2, ecx: 0x100, edx: 0x1234 },
            1 => TopologyRegisters { eax: 1, ebx: 2, ecx: 0x201, edx: 0x1234 },
            _ => TopologyRegisters { eax: 1, ebx: 0, ecx: 2, edx: 0x1234 },
        }
    });

    // Exercise the maximum supported hierarchy: 32 valid levels followed by
    // the type-zero terminator at subleaf 32. The reader also proves that the
    // enumerator stops immediately after observing that terminator.
    let mut maximum_reads = 0u32;
    let maximum_v2 = enumerate_topology_leaf_with(all, 0x1F, true, |_, subleaf| {
        maximum_reads += 1;
        if subleaf == 32 {
            return TopologyRegisters { eax: 0, ebx: 0, ecx: 32, edx: 0x9ABC };
        }
        let level_type = match subleaf {
            0 => 1,
            1 => 2,
            _ => 3 + ((subleaf - 2) % 4) as u32,
        };
        TopologyRegisters {
            eax: 1,
            ebx: 2,
            ecx: (level_type << 8) | subleaf,
            edx: 0x9ABC,
        }
    });
    let mut unterminated_reads = 0u32;
    let unterminated_v2 = enumerate_topology_leaf_with(all, 0x1F, true, |_, subleaf| {
        unterminated_reads += 1;
        let level_type = match subleaf {
            0 => 1,
            1 => 2,
            _ => 3 + ((subleaf - 2) % 4) as u32,
        };
        TopologyRegisters {
            eax: 1,
            ebx: 2,
            ecx: (level_type << 8) | subleaf,
            edx: 0x9ABC,
        }
    });

    matches!(apic_xapic, Some(state) if state.physical_base == 0xFEE0_0000 && state.is_bsp && state.enabled && !state.x2apic_enabled)
        && matches!(apic_x2, Some(state) if state.physical_base == 0xFEE0_0000 && state.is_bsp && state.enabled && state.x2apic_enabled)
        && matches!(apic_disabled, Some(state) if !state.enabled && !state.x2apic_enabled)
        && apic_reserved_low.is_none()
        && apic_reserved_bit9.is_none()
        && apic_out_of_width.is_none()
        && apic_x2_unsupported.is_none()
        && apic_x2_without_enable.is_none()
        && apic_bad_width.is_none()
        && apic_reserved_bit36.is_none()
        && apic_reserved_bit51.is_none()
        && apic_max_base.map(|state| state.physical_base) == Some(0x0000_000F_FFFF_F000)
        && apic_base_beyond_cpu_width.is_none()
        && apic_reserved_fields_rejected
        &&     decode_vendor(1970169159, 1231384169, 1818588270) == CpuVendor::Intel
        && decode_vendor(1752462657, 1769238117, 1145913699) == CpuVendor::Amd
        && decode_vendor(1869052232, 1852131182, 1701734773) == CpuVendor::Hygon
        && decode_vendor(1953391939, 1215460705, 1936487777) == CpuVendor::Via
        && decode_vendor(1750278176, 1751608929, 538995041) == CpuVendor::Zhaoxin
        && decode_vendor(0, 0, 0) == CpuVendor::Unknown
        && decode_vendor(0xFFFF_FFFF, 0xFFFF_FFFF, 0xFFFF_FFFF) == CpuVendor::Unknown
        && all.cpuid
        && !all.hybrid
        && all.core_type == CpuCoreType::Unknown
        && hybrid_core.hybrid
        && hybrid_core.core_type == CpuCoreType::IntelCore
        && hybrid_atom.hybrid
        && hybrid_atom.core_type == CpuCoreType::IntelAtom
        && hybrid_unknown_type.hybrid
        && hybrid_unknown_type.core_type == CpuCoreType::Unknown
        && hybrid_no_leaf1a.hybrid
        && hybrid_no_leaf1a.core_type == CpuCoreType::Unknown
        && !hybrid_leaf7_unavailable.hybrid
        && hybrid_leaf7_unavailable.core_type == CpuCoreType::Unknown
        && hybrid_leaf1a_unavailable.hybrid
        && hybrid_leaf1a_unavailable.core_type == CpuCoreType::Unknown
        && !no_hybrid_flag.hybrid
        && no_hybrid_flag.core_type == CpuCoreType::Unknown
        && !non_intel_hybrid_bits.hybrid
        && non_intel_hybrid_bits.core_type == CpuCoreType::Unknown
        && all.max_basic_leaf == 1
        && all.physical_address_bits == 0
        && physical_address_width_valid(32)
        && physical_address_width_valid(36)
        && physical_address_width_valid(52)
        && !physical_address_width_valid(31)
        && !physical_address_width_valid(53)
        && decode_physical_address_bits(0x8000_0007, 0, true) == 36
        && decode_physical_address_bits(0x8000_0007, 0, false) == 0
        && decode_physical_address_bits(0x8000_0008, 36, true) == 36
        && decode_physical_address_bits(0x8000_0008, 40, true) == 40
        && decode_physical_address_bits(0x8000_0008, 52, true) == 52
        && decode_physical_address_bits(0x8000_0008, 31, true) == 0
        && decode_physical_address_bits(0x8000_0008, 53, true) == 0
        && !all.nx
        && all.msr
        && !no_msr.msr
        && nx_supported.nx
        && nx_supported.msr
        && !nx_unsupported.nx
        && !nx_leaf_unavailable.nx
        && nx_without_msr.nx
        && !nx_without_msr.msr
        && all.pse && all.pae && all.apic && all.x2apic && all.sse && all.sse2
        && !no_x2apic.x2apic
        && x2apic_without_legacy_apic.x2apic && !x2apic_without_legacy_apic.apic
        && all.sse3 && all.ssse3 && all.sse41 && all.sse42
        && all.xsave && all.osxsave && all.avx_osxsave
        && all.logical_processors_per_package == 12
        && all.initial_apic_id == 0x2A
        && !all.topology_leaf_supported
        && !no_osxsave.avx_osxsave
        && !no_xsave.avx_osxsave
        && !no_leaf.cpuid && !no_leaf.x2apic
        && !no_leaf.pse && !no_leaf.sse3
        && no_leaf.logical_processors_per_package == 1
        && missing_topology.logical_processors_per_package == 1
        && missing_topology.initial_apic_id == 0
        && smt.topology_leaf_supported
        && smt.logical_processors_per_package == 12
        && package.logical_processors_per_package == 12
        && package.initial_apic_id == 0x1234
        && v2_smt.logical_processors_per_package == 12
        && v2_core.logical_processors_per_package == 12
        && v2_module.logical_processors_per_package == 12
        && v2_tile.logical_processors_per_package == 12
        && v2_die.logical_processors_per_package == 12
        && v2_die.initial_apic_id == 0x1234
        && v2_die_group.initial_apic_id == 0x1234
        && v2_reserved.logical_processors_per_package == 12
        && v2_reserved.initial_apic_id == 0x1234
        && invalid_level.logical_processors_per_package == 12
        && invalid_level.initial_apic_id == 0x2A
        && reserved_level.logical_processors_per_package == 12
        && reserved_level.initial_apic_id == 0x2A
        && topology_level_number_valid(0, 0)
        && topology_level_number_valid(1, 1)
        && !topology_level_number_valid(1, 0)
        && !topology_level_number_valid(2, 1)
        && topology_level_number_valid(32, 32)
        && !topology_level_number_valid(256, 0)
        && topology_terminator_valid(2, 0, 0, 2)
        && topology_terminator_valid(31, 0, 0, 31)
        && topology_terminator_valid(32, 0, 0, 32)
        && !topology_terminator_valid(2, 1, 0, 2)
        && !topology_terminator_valid(2, 0, 1, 2)
        && !topology_terminator_valid(2, 0, 0, 0x0102)
        && !topology_terminator_valid(2, 0, 0, 3)
        && topology_enumeration_complete(2, true)
        && topology_enumeration_complete(32, true)
        && !topology_enumeration_complete(1, true)
        && !topology_enumeration_complete(2, false)
        && topology_hierarchy_level_valid(0, 0, 1, true)
        && topology_hierarchy_level_valid(1, 1, 2, true)
        && !topology_hierarchy_level_valid(0, 0, 2, true)
        && !topology_hierarchy_level_valid(1, 1, 3, true)
        && topology_hierarchy_level_valid(2, 2, 5, true)
        && topology_hierarchy_level_valid(2, 5, 4, true)
        && topology_hierarchy_level_valid(3, 4, 3, true)
        && !topology_hierarchy_level_valid(2, 2, 3, false)
        && !topology_hierarchy_level_valid(2, 2, 7, true)
        && topology_level_type_valid(1)
        && topology_level_type_valid(2)
        && !topology_level_type_valid(0)
        && !topology_level_type_valid(3)
        && topology_shift_valid(0)
        && topology_shift_valid(1)
        && topology_shift_valid(31)
        && topology_shift_order_valid(0, 1)
        && topology_shift_order_valid(4, 4)
        && !topology_shift_order_valid(4, 3)
        && topology_shift_order_domain_is_exhaustive()
        && topology_reserved_bits_valid(0x1F, 0xFFFF, 0x0201)
        && topology_level_count_valid(1)
        && topology_level_count_valid(0xFFFF)
        && topology_level_count_order_valid(2, 4)
        && !topology_level_count_order_valid(4, 2)
        && !topology_level_count_valid(0)
        && !topology_level_count_valid(0x0001_0001)
        && !topology_reserved_bits_valid(0x20, 1, 0x0100)
        && !topology_reserved_bits_valid(0, 0x0001_0000, 0x0100)
        && !topology_reserved_bits_valid(0, 1, 0x0001_0100)
        && topology_apic_id_consistent(0, 0)
        && topology_apic_id_consistent(0x1234, 0x1234)
        && !topology_apic_id_consistent(0x1234, 0x1235)
        && synthetic_v2.topology_leaf_supported
        && synthetic_v2.initial_apic_id == 0x1234
        && synthetic_v2.logical_processors_per_package == 12
        && !malformed_v2.topology_leaf_supported
        && malformed_v2.initial_apic_id == 0x2A
        && synthetic_v1.topology_leaf_supported
        && synthetic_v1.initial_apic_id == 0x5678
        && preferred_topology.topology_leaf_supported
        && preferred_topology.initial_apic_id == 0x1234
        && legacy_fallback_topology.topology_leaf_supported
        && legacy_fallback_topology.initial_apic_id == 0x5678
        && !leaf1_fallback_topology.topology_leaf_supported
        && leaf1_fallback_topology.initial_apic_id == all.initial_apic_id
        && !malformed_v1.topology_leaf_supported
        && malformed_v1.initial_apic_id == 0x2A
        && !descending_shift_v2.topology_leaf_supported
        && descending_shift_v2.initial_apic_id == all.initial_apic_id
        && !reserved_domain_v2.topology_leaf_supported
        && reserved_domain_v2.initial_apic_id == all.initial_apic_id
        && !malformed_terminator_v2.topology_leaf_supported
        && malformed_terminator_v2.initial_apic_id == all.initial_apic_id
        && maximum_v2.topology_leaf_supported
        && maximum_v2.initial_apic_id == 0x9ABC
        && maximum_reads == 33
        && !unterminated_v2.topology_leaf_supported
        && unterminated_v2.initial_apic_id == 0x2A
        && unterminated_reads == 33
}
