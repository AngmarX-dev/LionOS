//! CPUID feature and bootstrap topology discovery for the 32-bit x86 kernel.

/// Features reported by CPUID leaves 1 and 0xB.
///
/// `avx_osxsave` means the processor advertises XSAVE, OSXSAVE and AVX
/// together. It does not mean AVX state has been enabled in XCR0.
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
    pub topology_leaf_supported: bool,
    pub logical_processors_per_package: u16,
    pub initial_apic_id: u32,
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
        topology_leaf_supported: false,
        logical_processors_per_package: if logical_count == 0 { 1 } else { logical_count },
        initial_apic_id: (leaf1_ebx >> 24) as u32,
    }
}

/// Apply one valid CPUID 0xB topology level.
///
/// Callers should enumerate all subleaves and apply each non-zero level;
/// the last valid level normally describes the package-wide logical count.
pub const fn apply_topology_level(
    mut features: CpuFeatures,
    level_type: u8,
    logical_count: u16,
    x2apic_id: u32,
) -> CpuFeatures {
    // CPUID leaf 0xB defines level type 1 as SMT and 2 as core.
    // Ignore reserved level types and empty levels rather than allowing
    // malformed/reserved entries to overwrite a previously valid level.
    if (level_type == 1 || level_type == 2) && logical_count != 0 {
        features.topology_leaf_supported = true;
        features.logical_processors_per_package = logical_count;
        features.initial_apic_id = x2apic_id;
    }
    features
}

/// Apply a valid CPUID 0x1F topology level, including extended domains.
const fn apply_topology_v2_level(
    mut features: CpuFeatures,
    level_type: u8,
    logical_count: u16,
    x2apic_id: u32,
) -> CpuFeatures {
    if topology_v2_level_type_valid(level_type) && logical_count != 0 {
        // Leaf 0x1F's last valid domain can be a die rather than the package.
        // Keep the package-wide count decoded from leaf 1 instead of
        // misreporting a die-local EBX count as a package-wide processor count.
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

/// CPUID leaf 0xB has at most one level for each defined hierarchy type.
/// Levels are reported from SMT toward core; duplicates and reversals are invalid.
const fn topology_level_order_valid(previous_level_type: u8, current_level_type: u8) -> bool {
    current_level_type > previous_level_type
}

const _: [(); 1] = [(); topology_level_order_valid(0, 1) as usize];
const _: [(); 1] = [(); topology_level_order_valid(1, 2) as usize];
const _: [(); 1] = [(); topology_level_order_valid(0, 2) as usize];
const _: [(); 0] = [(); topology_level_order_valid(1, 1) as usize];
const _: [(); 0] = [(); topology_level_order_valid(2, 2) as usize];
const _: [(); 0] = [(); topology_level_order_valid(2, 1) as usize];

/// CPUID leaf 0xB defines only SMT (1) and core (2) level types.
const fn topology_level_type_valid(level_type: u8) -> bool {
    level_type == 1 || level_type == 2
}

/// CPUID leaf 0x1F extends topology domains through module, tile and die.
const fn topology_v2_level_type_valid(level_type: u8) -> bool {
    level_type >= 1 && level_type <= 5
}

const _: [(); 1] = [(); topology_v2_level_type_valid(1) as usize];
const _: [(); 1] = [(); topology_v2_level_type_valid(2) as usize];
const _: [(); 1] = [(); topology_v2_level_type_valid(3) as usize];
const _: [(); 1] = [(); topology_v2_level_type_valid(4) as usize];
const _: [(); 1] = [(); topology_v2_level_type_valid(5) as usize];
const _: [(); 0] = [(); topology_v2_level_type_valid(0) as usize];
const _: [(); 0] = [(); topology_v2_level_type_valid(6) as usize];

const _: [(); 1] = [(); topology_level_type_valid(1) as usize];
const _: [(); 1] = [(); topology_level_type_valid(2) as usize];
const _: [(); 0] = [(); topology_level_type_valid(0) as usize];
const _: [(); 0] = [(); topology_level_type_valid(3) as usize];

/// Logical processor counts must not shrink as topology enumeration moves
/// from a lower level (SMT) toward a higher level (package/core).
const fn topology_logical_count_valid(previous_count: u16, current_count: u16) -> bool {
    current_count >= previous_count && current_count != 0
}

const _: [(); 1] = [(); topology_logical_count_valid(0, 1) as usize];
const _: [(); 1] = [(); topology_logical_count_valid(2, 2) as usize];
const _: [(); 1] = [(); topology_logical_count_valid(2, 12) as usize];
const _: [(); 0] = [(); topology_logical_count_valid(12, 2) as usize];
const _: [(); 0] = [(); topology_logical_count_valid(2, 0) as usize];

/// Validate the CPUID 0xB/0x1F x2APIC-ID shift and its relationship to the
/// logical-processor count reported for this hierarchy level.
const fn topology_shift_valid(shift: u8, logical_count: u16) -> bool {
    shift < 32 && logical_count != 0 && (logical_count as u32) <= (1u32 << shift)
}

const fn topology_shift_order_valid(previous_shift: u8, current_shift: u8) -> bool {
    current_shift >= previous_shift
}

const _: [(); 1] = [(); topology_shift_valid(0, 1) as usize];
const _: [(); 1] = [(); topology_shift_valid(1, 2) as usize];
const _: [(); 1] = [(); topology_shift_valid(4, 12) as usize];
const _: [(); 0] = [(); topology_shift_valid(0, 2) as usize];
const _: [(); 0] = [(); topology_shift_valid(3, 9) as usize];
const _: [(); 0] = [(); topology_shift_valid(0, 0) as usize];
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

/// All subleaves of CPUID 0xB/0x1F describe the same executing logical processor;
/// the x2APIC ID must therefore remain identical across accepted levels.
const fn topology_apic_id_consistent(first_id: u32, current_id: u32) -> bool {
    first_id == current_id
}

const _: [(); 1] = [(); topology_apic_id_consistent(0, 0) as usize];
const _: [(); 1] = [(); topology_apic_id_consistent(0x1234, 0x1234) as usize];
const _: [(); 0] = [(); topology_apic_id_consistent(0x1234, 0x1235) as usize];

/// Enumerate one Intel extended-topology CPUID leaf.
///
/// Leaf 0x1F is the preferred superset and has additional domain types. Its
/// level types are descriptive identifiers, not a numeric hierarchy ordering;
/// subleaf numbering supplies the hierarchy order. Leaf 0xB retains its
/// stricter SMT-then-core type ordering.
#[cfg(target_arch = "x86")]
fn enumerate_topology_leaf(
    mut features: CpuFeatures,
    leaf: u32,
    extended_domains: bool,
) -> CpuFeatures {
    let mut previous_level_type = 0u8;
    let mut previous_logical_count = 0u16;
    let mut previous_shift = 0u8;
    let mut topology_apic_id = None;

    for subleaf in 0..32u32 {
        let topology = core::arch::x86::__cpuid_count(leaf, subleaf);
        let reported_level_number = (topology.ecx & 0xFF) as u8;
        let level_type = ((topology.ecx >> 8) & 0xFF) as u8;
        let logical_count = (topology.ebx & 0xFFFF) as u16;
        let shift = (topology.eax & 0x1F) as u8;
        let valid_type = if extended_domains {
            topology_v2_level_type_valid(level_type)
        } else {
            topology_level_type_valid(level_type)
        };
        let valid_order = extended_domains
            || topology_level_order_valid(previous_level_type, level_type);

        if logical_count == 0
            || !topology_reserved_bits_valid(topology.eax, topology.ebx, topology.ecx)
            || !valid_type
            || !topology_level_number_valid(subleaf, reported_level_number)
            || !valid_order
            || !topology_logical_count_valid(previous_logical_count, logical_count)
            || !topology_shift_valid(shift, logical_count)
            || !topology_shift_order_valid(previous_shift, shift)
            || topology_apic_id
                .map_or(false, |first_id| !topology_apic_id_consistent(first_id, topology.edx))
        {
            break;
        }

        previous_level_type = level_type;
        previous_logical_count = logical_count;
        previous_shift = shift;
        if topology_apic_id.is_none() {
            topology_apic_id = Some(topology.edx);
        }

        features = if extended_domains {
            apply_topology_v2_level(features, level_type, logical_count, topology.edx)
        } else {
            apply_topology_level(features, level_type, logical_count, topology.edx)
        };
    }

    features
}

/// Read CPUID leaf 1 and prefer V2 extended topology (0x1F) over leaf 0xB.
pub fn features() -> CpuFeatures {
    #[cfg(target_arch = "x86")]
    {
        let maximum = core::arch::x86::__cpuid(0).eax;
        if maximum < 1 {
            return CpuFeatures::unavailable();
        }

        let leaf = core::arch::x86::__cpuid(1);
        let result = decode_features(maximum, leaf.ebx, leaf.ecx, leaf.edx);

        if maximum >= 0x1F {
            let extended = enumerate_topology_leaf(result, 0x1F, true);
            if extended.topology_leaf_supported {
                return extended;
            }
        }

        if maximum >= 0xB {
            return enumerate_topology_leaf(result, 0xB, false);
        }

        return result;
    }

    #[allow(unreachable_code)]
    CpuFeatures::unavailable()
}

/// Validate feature decoding, topology enumeration and fallback behavior.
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
    let smt = apply_topology_level(all, 1, 2, 0x1234);
    let package = apply_topology_level(smt, 2, 12, 0x1234);
    let v2_smt = apply_topology_v2_level(all, 1, 2, 0x1234);
    let v2_core = apply_topology_v2_level(v2_smt, 2, 8, 0x1234);
    let v2_module = apply_topology_v2_level(v2_core, 3, 12, 0x1234);
    let v2_tile = apply_topology_v2_level(v2_module, 4, 12, 0x1234);
    let v2_die = apply_topology_v2_level(v2_tile, 5, 12, 0x1234);
    let v2_reserved = apply_topology_v2_level(v2_die, 6, 64, 0xFFFF);
    let invalid_level = apply_topology_level(all, 0, 64, 0xFFFF);
    let reserved_level = apply_topology_level(all, 3, 64, 0xFFFF);
    let empty_level = apply_topology_level(all, 2, 0, 0xFFFF);

    all.cpuid
        && all.max_basic_leaf == 1
        && all.pse && all.pae && all.apic && all.sse && all.sse2
        && all.sse3 && all.ssse3 && all.sse41 && all.sse42
        && all.xsave && all.osxsave && all.avx_osxsave
        && all.logical_processors_per_package == 12
        && all.initial_apic_id == 0x2A
        && !all.topology_leaf_supported
        && !no_osxsave.avx_osxsave
        && !no_xsave.avx_osxsave
        && !no_leaf.cpuid
        && !no_leaf.pse && !no_leaf.sse3
        && no_leaf.logical_processors_per_package == 1
        && missing_topology.logical_processors_per_package == 1
        && missing_topology.initial_apic_id == 0
        && smt.topology_leaf_supported
        && smt.logical_processors_per_package == 2
        && package.logical_processors_per_package == 12
        && package.initial_apic_id == 0x1234
        && v2_smt.logical_processors_per_package == 12
        && v2_core.logical_processors_per_package == 12
        && v2_module.logical_processors_per_package == 12
        && v2_tile.logical_processors_per_package == 12
        && v2_die.logical_processors_per_package == 12
        && v2_die.initial_apic_id == 0x1234
        && v2_reserved.logical_processors_per_package == 12
        && v2_reserved.initial_apic_id == 0x1234
        && invalid_level.logical_processors_per_package == 12
        && invalid_level.initial_apic_id == 0x2A
        && reserved_level.logical_processors_per_package == 12
        && reserved_level.initial_apic_id == 0x2A
        && empty_level.logical_processors_per_package == 12
        && empty_level.initial_apic_id == 0x2A
        && topology_level_number_valid(0, 0)
        && topology_level_number_valid(1, 1)
        && !topology_level_number_valid(1, 0)
        && !topology_level_number_valid(2, 1)
        && topology_level_number_valid(32, 32)
        && !topology_level_number_valid(256, 0)
        && topology_level_order_valid(0, 1)
        && topology_level_order_valid(1, 2)
        && topology_level_order_valid(0, 2)
        && !topology_level_order_valid(1, 1)
        && !topology_level_order_valid(2, 2)
        && !topology_level_order_valid(2, 1)
        && topology_level_type_valid(1)
        && topology_level_type_valid(2)
        && !topology_level_type_valid(0)
        && !topology_level_type_valid(3)
        && topology_logical_count_valid(0, 1)
        && topology_logical_count_valid(2, 2)
        && topology_logical_count_valid(2, 12)
        && !topology_logical_count_valid(12, 2)
        && !topology_logical_count_valid(2, 0)
        && topology_shift_valid(0, 1)
        && topology_shift_valid(1, 2)
        && topology_shift_valid(4, 12)
        && !topology_shift_valid(0, 2)
        && !topology_shift_valid(3, 9)
        && !topology_shift_valid(0, 0)
        && topology_shift_order_valid(0, 1)
        && topology_shift_order_valid(4, 4)
        && !topology_shift_order_valid(4, 3)
        && topology_reserved_bits_valid(0x1F, 0xFFFF, 0x0201)
        && !topology_reserved_bits_valid(0x20, 1, 0x0100)
        && !topology_reserved_bits_valid(0, 0x0001_0000, 0x0100)
        && !topology_reserved_bits_valid(0, 1, 0x0001_0100)
        && topology_apic_id_consistent(0, 0)
        && topology_apic_id_consistent(0x1234, 0x1234)
        && !topology_apic_id_consistent(0x1234, 0x1235)
}
