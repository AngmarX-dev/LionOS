//! Read-only xAPIC MMIO inspection.
//!
//! This module deliberately does not enable the local APIC, change IA32_APIC_BASE,
//! program LVT entries, send IPIs, or alter interrupt routing. It only maps the
//! firmware-enabled xAPIC register page with an uncached mapping, reads the ID
//! and version registers, and immediately removes the temporary mapping.

use crate::arch::cpu::{self, ApicBaseState, CpuFeatures};
use crate::paging;

const LOCAL_APIC_VIRTUAL_BASE: u32 = 0xFEE0_0000;
const APIC_ID_OFFSET: usize = 0x20;
const APIC_VERSION_OFFSET: usize = 0x30;
// PWT|PCD selects the uncached PAT entry in the kernel's default PAT policy.
const MMIO_UNCACHED_FLAGS: u32 = (1 << 3) | (1 << 4);
// Keep the APIC probe's cache policy pinned to PWT|PCD (uncached PAT entry).
const _: [(); 1] = [(); (MMIO_UNCACHED_FLAGS == 0x18) as usize];
const APIC_ID_RESERVED_MASK: u32 = 0x00FF_FFFF;
const APIC_VERSION_RESERVED_MASK: u32 = 0xFE00_FF00;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ApicVersion {
    pub version: u8,
    pub max_lvt_entry: u8,
    /// xAPIC version-register bit 24.
    pub eoi_broadcast_suppression_supported: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LocalApicSnapshot {
    pub physical_base: u64,
    pub apic_id: u8,
    pub version: ApicVersion,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ApicProbeError {
    InvalidBaseState,
    MappingFailed,
    UnmappingFailed,
    MalformedIdRegister,
    MalformedVersionRegister,
}

impl ApicProbeError {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidBaseState => "IA32_APIC_BASE snapshot failed validation",
            Self::MappingFailed => "local APIC MMIO page could not be mapped",
            Self::UnmappingFailed => "temporary local APIC MMIO mapping could not be removed",
            Self::MalformedIdRegister => "local APIC ID register contains reserved bits",
            Self::MalformedVersionRegister => "local APIC version register contains reserved bits",
        }
    }
}

/// Decode the xAPIC ID register, whose ID occupies bits 31:24.
pub const fn decode_apic_id_register(value: u32) -> Option<u8> {
    if value & APIC_ID_RESERVED_MASK != 0 {
        None
    } else {
        Some((value >> 24) as u8)
    }
}

/// Decode the xAPIC version, maximum-LVT, and EOI-broadcast-suppression fields.
pub const fn decode_apic_version_register(value: u32) -> Option<ApicVersion> {
    if value & APIC_VERSION_RESERVED_MASK != 0 {
        None
    } else {
        Some(ApicVersion {
            version: value as u8,
            max_lvt_entry: (value >> 16) as u8,
            eoi_broadcast_suppression_supported: value & (1 << 24) != 0,
        })
    }
}

/// The read-only xAPIC probe requires all three architectural discovery
/// prerequisites. x2APIC capability alone does not disqualify xAPIC mode.
const fn xapic_probe_features_available(cpuid: bool, apic: bool, msr: bool) -> bool {
    cpuid && apic && msr
}

/// Exhaust all combinations of CPUID, APIC, and MSR availability.
fn xapic_probe_feature_self_test() -> bool {
    let mut flags = 0u8;
    while flags < 8 {
        let cpuid = flags & 1 != 0;
        let apic = flags & 2 != 0;
        let msr = flags & 4 != 0;
        if xapic_probe_features_available(cpuid, apic, msr) != (cpuid && apic && msr) {
            return false;
        }
        flags += 1;
    }
    true
}

/// A live xAPIC MMIO probe is permitted only on the BSP when firmware
/// selected enabled xAPIC mode. Other modes must remain observationally untouched.
const fn xapic_probe_mode_is_eligible(state: ApicBaseState) -> bool {
    state.is_bsp && state.enabled && !state.x2apic_enabled
}

/// Combine CPU feature prerequisites with the firmware-selected local APIC mode.
/// Keeping the full gate pure makes it possible to verify that no unsupported
/// processor or controller mode can reach the MMIO probe.
const fn xapic_probe_is_eligible(
    cpuid: bool,
    apic: bool,
    msr: bool,
    state: ApicBaseState,
) -> bool {
    xapic_probe_features_available(cpuid, apic, msr)
        && xapic_probe_mode_is_eligible(state)
}

/// Exhaust all 64 feature/topology/mode combinations without hardware access.
fn xapic_probe_gate_self_test() -> bool {
    let mut feature_flags = 0u8;
    while feature_flags < 8 {
        let mut mode_flags = 0u8;
        while mode_flags < 8 {
            let state = ApicBaseState {
                physical_base: 0xFEE0_0000,
                is_bsp: mode_flags & 1 != 0,
                enabled: mode_flags & 2 != 0,
                x2apic_enabled: mode_flags & 4 != 0,
            };
            let expected = feature_flags == 7
                && mode_flags & 1 != 0
                && mode_flags & 2 != 0
                && mode_flags & 4 == 0;
            if xapic_probe_is_eligible(
                feature_flags & 1 != 0,
                feature_flags & 2 != 0,
                feature_flags & 4 != 0,
                state,
            ) != expected {
                return false;
            }
            mode_flags += 1;
        }
        feature_flags += 1;
    }
    true
}

/// Exhaustively validate the BSP/enable/x2APIC policy without hardware access.
fn xapic_probe_mode_self_test() -> bool {
    let mut bsp = 0u8;
    while bsp < 2 {
        let mut enabled = 0u8;
        while enabled < 2 {
            let mut x2apic = 0u8;
            while x2apic < 2 {
                let state = ApicBaseState {
                    physical_base: 0xFEE0_0000,
                    is_bsp: bsp != 0,
                    enabled: enabled != 0,
                    x2apic_enabled: x2apic != 0,
                };
                if xapic_probe_mode_is_eligible(state) != (bsp != 0 && enabled != 0 && x2apic == 0) {
                    return false;
                }
                x2apic += 1;
            }
            enabled += 1;
        }
        bsp += 1;
    }
    true
}

/// Run the mapped-register lifecycle through injectable operations so cleanup
/// ordering and failure paths can be verified without touching MMIO hardware.
fn probe_xapic_registers_with<M, R, U>(
    physical_base: u64,
    mut map_page: M,
    mut read_register: R,
    mut unmap_page: U,
) -> Result<LocalApicSnapshot, ApicProbeError>
where
    M: FnMut(u64, u32) -> bool,
    R: FnMut(usize) -> u32,
    U: FnMut() -> bool,
{
    if physical_base == 0
        || physical_base & 0xFFF != 0
        || physical_base & !0x0000_000F_FFFF_F000 != 0
    {
        return Err(ApicProbeError::InvalidBaseState);
    }
    if !map_page(physical_base, MMIO_UNCACHED_FLAGS) {
        return Err(ApicProbeError::MappingFailed);
    }

    let id_raw = read_register(APIC_ID_OFFSET);
    let version_raw = read_register(APIC_VERSION_OFFSET);

    if !unmap_page() {
        return Err(ApicProbeError::UnmappingFailed);
    }

    let apic_id =
        decode_apic_id_register(id_raw).ok_or(ApicProbeError::MalformedIdRegister)?;
    let version = decode_apic_version_register(version_raw)
        .ok_or(ApicProbeError::MalformedVersionRegister)?;

    Ok(LocalApicSnapshot {
        physical_base,
        apic_id,
        version,
    })
}

/// Exercise successful, rejected, and failed mapping lifecycles with synthetic
/// callbacks. The trace proves unmapping precedes register decoding failures.
fn probe_register_lifecycle_self_test() -> bool {
    fn run_case(
        physical_base: u64,
        id_raw: u32,
        version_raw: u32,
        map_succeeds: bool,
        unmap_succeeds: bool,
    ) -> (Result<LocalApicSnapshot, ApicProbeError>, usize, usize, usize, u16) {
        use core::cell::Cell;

        let map_calls = Cell::new(0usize);
        let read_calls = Cell::new(0usize);
        let unmap_calls = Cell::new(0usize);
        let trace = Cell::new(0u16);

        let result = probe_xapic_registers_with(
            physical_base,
            |base, flags| {
                map_calls.set(map_calls.get() + 1);
                trace.set((trace.get() << 4) | 1);
                base == physical_base && flags == MMIO_UNCACHED_FLAGS && map_succeeds
            },
            |offset| {
                read_calls.set(read_calls.get() + 1);
                let event = match offset {
                    APIC_ID_OFFSET => 2,
                    APIC_VERSION_OFFSET => 3,
                    _ => 0xF,
                };
                trace.set((trace.get() << 4) | event);
                if offset == APIC_ID_OFFSET { id_raw } else { version_raw }
            },
            || {
                unmap_calls.set(unmap_calls.get() + 1);
                trace.set((trace.get() << 4) | 4);
                unmap_succeeds
            },
        );

        (
            result,
            map_calls.get(),
            read_calls.get(),
            unmap_calls.get(),
            trace.get(),
        )
    }

    let valid_version = 0x14 | (5 << 16) | (1 << 24);
    let (success, maps, reads, unmaps, trace) =
        run_case(0xFEE0_0000, 0x2A00_0000, valid_version, true, true);
    if success
        != Ok(LocalApicSnapshot {
            physical_base: 0xFEE0_0000,
            apic_id: 0x2A,
            version: ApicVersion {
                version: 0x14,
                max_lvt_entry: 5,
                eoi_broadcast_suppression_supported: true,
            },
        })
        || (maps, reads, unmaps, trace) != (1, 2, 1, 0x1234)
    {
        return false;
    }

    // The architectural IA32_APIC_BASE address field accepts its lowest
    // and highest page-aligned values. Verify both boundaries reach the mapper
    // unchanged and complete the same read/unmap sequence.
    let mut boundary_index = 0usize;
    while boundary_index < 2 {
        let boundary_base = if boundary_index == 0 {
            0x0000_0000_0000_1000
        } else {
            0x0000_000F_FFFF_F000
        };
        let (boundary, maps, reads, unmaps, trace) = run_case(
            boundary_base,
            0x2A00_0000,
            valid_version,
            true,
            true,
        );
        if boundary
            != Ok(LocalApicSnapshot {
                physical_base: boundary_base,
                apic_id: 0x2A,
                version: ApicVersion {
                    version: 0x14,
                    max_lvt_entry: 5,
                    eoi_broadcast_suppression_supported: true,
                },
            })
            || (maps, reads, unmaps, trace) != (1, 2, 1, 0x1234)
        {
            return false;
        }
        boundary_index += 1;
    }

    let (bad_id, maps, reads, unmaps, trace) =
        run_case(0xFEE0_0000, 1, valid_version, true, true);
    if bad_id != Err(ApicProbeError::MalformedIdRegister)
        || (maps, reads, unmaps, trace) != (1, 2, 1, 0x1234)
    {
        return false;
    }

    // Exercise every reserved ID-register bit through the complete
    // map/read/unmap lifecycle, not only through the pure decoder.
    let mut reserved_id_bit = 0u32;
    while reserved_id_bit < 24 {
        let (bad_id_bit, maps, reads, unmaps, trace) = run_case(
            0xFEE0_0000,
            1u32 << reserved_id_bit,
            valid_version,
            true,
            true,
        );
        if bad_id_bit != Err(ApicProbeError::MalformedIdRegister)
            || (maps, reads, unmaps, trace) != (1, 2, 1, 0x1234)
        {
            return false;
        }
        reserved_id_bit += 1;
    }

    // When both sampled registers are malformed, ID validation is reported
    // first; the temporary mapping must still be released exactly once.
    let (both_registers_bad, maps, reads, unmaps, trace) = run_case(
        0xFEE0_0000,
        1,
        valid_version | (1 << 25),
        true,
        true,
    );
    if both_registers_bad != Err(ApicProbeError::MalformedIdRegister)
        || (maps, reads, unmaps, trace) != (1, 2, 1, 0x1234)
    {
        return false;
    }

    // Exercise every reserved version-register bit through the complete
    // map/read/unmap lifecycle, not only through the pure decoder.
    let mut reserved_bit = 8u32;
    while reserved_bit < 16 {
        let (bad_version, maps, reads, unmaps, trace) = run_case(
            0xFEE0_0000,
            0x2A00_0000,
            valid_version | (1 << reserved_bit),
            true,
            true,
        );
        if bad_version != Err(ApicProbeError::MalformedVersionRegister)
            || (maps, reads, unmaps, trace) != (1, 2, 1, 0x1234)
        {
            return false;
        }
        reserved_bit += 1;
    }
    reserved_bit = 25;
    while reserved_bit < 32 {
        let (bad_version, maps, reads, unmaps, trace) = run_case(
            0xFEE0_0000,
            0x2A00_0000,
            valid_version | (1 << reserved_bit),
            true,
            true,
        );
        if bad_version != Err(ApicProbeError::MalformedVersionRegister)
            || (maps, reads, unmaps, trace) != (1, 2, 1, 0x1234)
        {
            return false;
        }
        reserved_bit += 1;
    }

    let (map_failed, maps, reads, unmaps, trace) =
        run_case(0xFEE0_0000, 0x2A00_0000, valid_version, false, true);
    if map_failed != Err(ApicProbeError::MappingFailed)
        || (maps, reads, unmaps, trace) != (1, 0, 0, 1)
    {
        return false;
    }

    let (unmap_failed, maps, reads, unmaps, trace) =
        run_case(0xFEE0_0000, 0x2A00_0000, valid_version, true, false);
    if unmap_failed != Err(ApicProbeError::UnmappingFailed)
        || (maps, reads, unmaps, trace) != (1, 2, 1, 0x1234)
    {
        return false;
    }

    // Cleanup failure takes precedence even when a sampled register is invalid.
    let (invalid_and_unmap_failed, maps, reads, unmaps, trace) = run_case(
        0xFEE0_0000,
        0x2A00_0000,
        valid_version | (1 << 25),
        true,
        false,
    );
    if invalid_and_unmap_failed != Err(ApicProbeError::UnmappingFailed)
        || (maps, reads, unmaps, trace) != (1, 2, 1, 0x1234)
    {
        return false;
    }

    let (invalid_zero, maps, reads, unmaps, trace) =
        run_case(0, 0x2A00_0000, valid_version, true, true);
    if invalid_zero != Err(ApicProbeError::InvalidBaseState)
        || (maps, reads, unmaps, trace) != (0, 0, 0, 0)
    {
        return false;
    }

    // Exhaust every possible low-page offset. Only the aligned base may
    // proceed to mapping; malformed offsets must have no observable effects.
    let mut offset = 1u64;
    while offset < 0x1000 {
        let (invalid, maps, reads, unmaps, trace) =
            run_case(0xFEE0_0000 | offset, 0x2A00_0000, valid_version, true, true);
        if invalid != Err(ApicProbeError::InvalidBaseState)
            || (maps, reads, unmaps, trace) != (0, 0, 0, 0)
        {
            return false;
        }
        offset += 1;
    }

    // IA32_APIC_BASE allocates address bits 12..35 only. Every higher
    // address bit must be rejected before the mapper can observe the base.
    let mut address_bit = 36u32;
    while address_bit < 64 {
        // Combine each forbidden high bit with the highest legal address field.
        // This rejects mixed legal/reserved values, not only isolated high-bit samples.
        let invalid_base = 0x0000_0F_FFFF_F000 | (1u64 << address_bit);
        let (invalid, maps, reads, unmaps, trace) =
            run_case(invalid_base, 0x2A00_0000, valid_version, true, true);
        if invalid != Err(ApicProbeError::InvalidBaseState)
            || (maps, reads, unmaps, trace) != (0, 0, 0, 0)
        {
            return false;
        }
        address_bit += 1;
    }

    true
}

/// Exhaustively validate the register field decoders, probe policy, and
/// temporary-mapping lifecycle without touching hardware.
pub fn self_test() -> bool {
    let mut id = 0u32;
    while id <= u8::MAX as u32 {
        if decode_apic_id_register(id << 24) != Some(id as u8) {
            return false;
        }
        id += 1;
    }

    let mut bit = 0u32;
    while bit < 24 {
        if decode_apic_id_register(1u32 << bit).is_some() {
            return false;
        }
        bit += 1;
    }

    let mut version = 0u32;
    while version <= u8::MAX as u32 {
        let mut max_lvt = 0u32;
        while max_lvt <= u8::MAX as u32 {
            for eoi_suppression in [false, true] {
                let raw = version | (max_lvt << 16)
                    | if eoi_suppression { 1 << 24 } else { 0 };
                let Some(decoded) = decode_apic_version_register(raw) else {
                    return false;
                };
                if decoded.version != version as u8
                    || decoded.max_lvt_entry != max_lvt as u8
                    || decoded.eoi_broadcast_suppression_supported != eoi_suppression
                {
                    return false;
                }
            }
            max_lvt += 1;
        }
        version += 1;
    }

    let mut reserved_bit = 8u32;
    while reserved_bit < 16 {
        if decode_apic_version_register(0x14 | (5 << 16) | (1u32 << reserved_bit)).is_some() {
            return false;
        }
        reserved_bit += 1;
    }
    // Bit 24 is defined: it reports EOI-broadcast-suppression support.
    // Only bits 25..31 are reserved in the upper byte.
    reserved_bit = 25;
    while reserved_bit < 32 {
        if decode_apic_version_register(0x14 | (5 << 16) | (1u32 << reserved_bit)).is_some() {
            return false;
        }
        reserved_bit += 1;
    }
    xapic_probe_mode_self_test()
        && xapic_probe_feature_self_test()
        && xapic_probe_gate_self_test()
        && xapic_probe_callback_gate_self_test()
        && probe_register_lifecycle_self_test()
}

/// Read the ID and version registers of a firmware-enabled xAPIC.
///
/// Returns Ok(None) when CPUID/APIC/MSR prerequisites are absent, this is
/// not the BSP, the local APIC is disabled, or firmware selected x2APIC mode.
/// No APIC state is modified.
///
/// # Safety
/// Paging must be active and initialized, this must run on the BSP before SMP
/// startup, and no other code or CPU may concurrently claim the fixed temporary
/// virtual page. `features` must be an authentic CPUID-derived snapshot for
/// this same BSP logical processor; its CPUID, APIC, and MSR capability flags
/// must not be synthesized or reused from another processor. The caller must
/// keep execution on that processor through the probe. A false MSR capability
/// assertion can permit an unsupported `RDMSR` instruction. The function maps
/// one page with PWT|PCD, performs aligned volatile 32-bit reads, and removes
/// the mapping before returning.
fn probe_xapic_with<F, M, R, U>(
    cpuid: bool,
    apic: bool,
    msr: bool,
    mut read_base_state: F,
    mut map_page: M,
    mut read_register: R,
    mut unmap_page: U,
) -> Result<Option<LocalApicSnapshot>, ApicProbeError>
where
    F: FnMut() -> Option<ApicBaseState>,
    M: FnMut(u64, u32) -> bool,
    R: FnMut(usize) -> u32,
    U: FnMut() -> bool,
{
    // Do not invoke the MSR reader unless every architectural prerequisite
    // is present. The mode gate must then reject before any MMIO callback.
    if !xapic_probe_features_available(cpuid, apic, msr) {
        return Ok(None);
    }
    let state = read_base_state().ok_or(ApicProbeError::InvalidBaseState)?;
    if !xapic_probe_is_eligible(cpuid, apic, msr, state) {
        return Ok(None);
    }
    probe_xapic_registers_with(
        state.physical_base,
        |base, flags| map_page(base, flags),
        |offset| read_register(offset),
        || unmap_page(),
    )
    .map(Some)
}

/// Verify that feature and firmware-mode rejection happen before their
/// respective hardware callbacks. This matrix covers all 64 combinations.
fn xapic_probe_callback_gate_self_test() -> bool {
    use core::cell::Cell;

    let mut feature_flags = 0u8;
    while feature_flags < 8 {
        let mut mode_flags = 0u8;
        while mode_flags < 8 {
            let state = ApicBaseState {
                physical_base: 0xFEE0_0000,
                is_bsp: mode_flags & 1 != 0,
                enabled: mode_flags & 2 != 0,
                x2apic_enabled: mode_flags & 4 != 0,
            };
            let state_reads = Cell::new(0usize);
            let maps = Cell::new(0usize);
            let reads = Cell::new(0usize);
            let unmaps = Cell::new(0usize);
            let result = probe_xapic_with(
                feature_flags & 1 != 0,
                feature_flags & 2 != 0,
                feature_flags & 4 != 0,
                || {
                    state_reads.set(state_reads.get() + 1);
                    Some(state)
                },
                |base, flags| {
                    maps.set(maps.get() + 1);
                    base == state.physical_base && flags == MMIO_UNCACHED_FLAGS
                },
                |offset| {
                    reads.set(reads.get() + 1);
                    match offset {
                        APIC_ID_OFFSET => 0x2A00_0000,
                        APIC_VERSION_OFFSET => 0x14 | (5 << 16),
                        _ => 0,
                    }
                },
                || {
                    unmaps.set(unmaps.get() + 1);
                    true
                },
            );
            let features_ready = feature_flags == 7;
            let mode_ready = mode_flags & 1 != 0
                && mode_flags & 2 != 0
                && mode_flags & 4 == 0;
            let expected = features_ready && mode_ready;
            let Ok(snapshot) = result else {
                return false;
            };
            if snapshot.is_some() != expected
                || state_reads.get() != features_ready as usize
                || maps.get() != expected as usize
                || reads.get() != (expected as usize) * 2
                || unmaps.get() != expected as usize
            {
                return false;
            }
            mode_flags += 1;
        }
        feature_flags += 1;
    }
    // A failed guarded IA32_APIC_BASE snapshot must stop before MMIO.
    let state_reads = Cell::new(0usize);
    let maps = Cell::new(0usize);
    let reads = Cell::new(0usize);
    let unmaps = Cell::new(0usize);
    let missing_state = probe_xapic_with(
        true,
        true,
        true,
        || {
            state_reads.set(state_reads.get() + 1);
            None
        },
        |_, _| {
            maps.set(maps.get() + 1);
            true
        },
        |_| {
            reads.set(reads.get() + 1);
            0
        },
        || {
            unmaps.set(unmaps.get() + 1);
            true
        },
    );
    if missing_state != Err(ApicProbeError::InvalidBaseState)
        || state_reads.get() != 1
        || maps.get() != 0
        || reads.get() != 0
        || unmaps.get() != 0
    {
        return false;
    }

    true
}

/// Read the ID and version registers of a firmware-enabled xAPIC.
///
/// Returns Ok(None) when CPUID/APIC/MSR prerequisites are absent, this is
/// not the BSP, the local APIC is disabled, or firmware selected x2APIC mode.
/// No APIC state is modified.
///
/// # Safety
/// Paging must be active and initialized, this must run on the BSP before SMP
/// startup, and no other code or CPU may concurrently claim the fixed temporary
/// virtual page. The function maps one page with PWT|PCD, performs aligned
/// volatile 32-bit reads, and removes the mapping before returning.
pub unsafe fn probe_xapic(
    features: CpuFeatures,
) -> Result<Option<LocalApicSnapshot>, ApicProbeError> {
    let register_base = LOCAL_APIC_VIRTUAL_BASE as *const u32;
    probe_xapic_with(
        features.cpuid,
        features.apic,
        features.msr,
        || unsafe { cpu::apic_base_state(features) },
        |physical_base, flags| unsafe {
            paging::map_kernel_page(LOCAL_APIC_VIRTUAL_BASE, physical_base, flags)
        },
        |offset| unsafe {
            core::ptr::read_volatile(
                register_base.add(offset / core::mem::size_of::<u32>()),
            )
        },
        || unsafe { paging::unmap_kernel_page(LOCAL_APIC_VIRTUAL_BASE) },
    )
}
