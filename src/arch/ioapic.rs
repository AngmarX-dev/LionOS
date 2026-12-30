//! Hardware-independent I/O APIC register decoding and redirection policy.
//!
//! This module deliberately does not map an I/O APIC, write its selector/window,
//! or change interrupt routing. It provides checked primitives for the next
//! bring-up stage while the legacy PIC remains the active interrupt controller.

/// Firmware-provided I/O APIC identity and MMIO location from MADT type 1.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IoApicDescriptor {
    pub id: u8,
    pub physical_address: u64,
    pub global_system_interrupt_base: u32,
}

/// Decoded IOAPICID register value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IoApicId {
    /// Four-bit hardware ID stored in register bits 27:24.
    pub id: u8,
}

/// Decoded IOAPICVER register value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IoApicVersion {
    pub version: u8,
    /// Highest implemented redirection-table index, inclusive.
    pub max_redirection_entry: u8,
}

/// Fixed-delivery, physical-destination redirection entry policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RedirectionEntry {
    pub low: u32,
    pub high: u32,
}

/// Decode IOAPICID. Only bits 27:24 are architecturally defined.
pub const fn decode_id_register(raw: u32) -> Option<IoApicId> {
    if raw & !0x0F00_0000 != 0 {
        None
    } else {
        Some(IoApicId { id: ((raw >> 24) & 0x0F) as u8 })
    }
}

/// Decode IOAPICVER. Bits 7:0 and 23:16 are defined; all others are reserved.
pub const fn decode_version_register(raw: u32) -> Option<IoApicVersion> {
    if raw & 0xFF00_FF00 != 0 {
        None
    } else {
        Some(IoApicVersion {
            version: raw as u8,
            max_redirection_entry: (raw >> 16) as u8,
        })
    }
}

/// Match a firmware descriptor to the four-bit hardware identity.
pub const fn descriptor_matches_hardware_id(
    descriptor: IoApicDescriptor,
    hardware_id: IoApicId,
) -> bool {
    descriptor.id <= 0x0F && descriptor.id == hardware_id.id
}

/// Resolve a GSI to its inclusive redirection-table index without overflow.
pub const fn redirection_index(
    gsi_base: u32,
    max_redirection_entry: u8,
    global_system_interrupt: u32,
) -> Option<u8> {
    let last = match gsi_base.checked_add(max_redirection_entry as u32) {
        Some(value) => value,
        None => return None,
    };
    if global_system_interrupt < gsi_base || global_system_interrupt > last {
        None
    } else {
        Some((global_system_interrupt - gsi_base) as u8)
    }
}

/// Construct a fixed-delivery, physical-destination redirection entry.
///
/// The caller must keep the entry masked until the destination CPU, vector,
/// handler, and interrupt-controller routing policy are fully initialized.
pub const fn build_redirection_entry(
    vector: u8,
    destination_apic_id: u8,
    active_low: bool,
    level_triggered: bool,
    masked: bool,
) -> Option<RedirectionEntry> {
    if vector < 0x20 || vector == 0xFF {
        return None;
    }
    let low = vector as u32
        | ((active_low as u32) << 13)
        | ((level_triggered as u32) << 15)
        | ((masked as u32) << 16);
    let high = (destination_apic_id as u32) << 24;
    Some(RedirectionEntry { low, high })
}

/// Reject reserved bits and unsupported delivery/destination modes.
///
/// Delivery Status and Remote IRR are read-only hardware state and therefore
/// must be zero in a software-authored entry image.
pub const fn redirection_entry_valid(entry: RedirectionEntry) -> bool {
    const LOW_FORBIDDEN: u32 = 0xFFFE_5F00;
    entry.low & LOW_FORBIDDEN == 0
        && entry.high & 0x00FF_FFFF == 0
        && (entry.low & 0xFF) >= 0x20
        && (entry.low & 0xFF) != 0xFF
}

/// Hardware-independent register and routing-policy regression suite.
pub fn self_test() -> bool {
    let mut id = 0u32;
    while id <= 0x0F {
        let Some(decoded) = decode_id_register(id << 24) else {
            return false;
        };
        if decoded.id != id as u8 {
            return false;
        }
        id += 1;
    }
    let mut bit = 0u32;
    while bit < 32 {
        if bit < 24 || bit >= 28 {
            if decode_id_register(1u32 << bit).is_some() {
                return false;
            }
        }
        bit += 1;
    }

    let mut version = 0u32;
    while version <= u8::MAX as u32 {
        let mut maximum = 0u32;
        while maximum <= u8::MAX as u32 {
            let raw = version | (maximum << 16);
            let Some(decoded) = decode_version_register(raw) else {
                return false;
            };
            if decoded.version != version as u8
                || decoded.max_redirection_entry != maximum as u8
            {
                return false;
            }
            maximum += 1;
        }
        version += 1;
    }
    bit = 0;
    while bit < 32 {
        if (8..16).contains(&bit) || bit >= 24 {
            if decode_version_register(0x11 | (7 << 16) | (1u32 << bit)).is_some() {
                return false;
            }
        }
        bit += 1;
    }

    let descriptor = IoApicDescriptor {
        id: 3,
        physical_address: 0xFEC0_0000,
        global_system_interrupt_base: 24,
    };
    if !descriptor_matches_hardware_id(descriptor, IoApicId { id: 3 })
        || descriptor_matches_hardware_id(descriptor, IoApicId { id: 4 })
        || descriptor_matches_hardware_id(
            IoApicDescriptor { id: 0x10, ..descriptor },
            IoApicId { id: 0 },
        )
    {
        return false;
    }

    if redirection_index(24, 23, 23).is_some()
        || redirection_index(24, 23, 24) != Some(0)
        || redirection_index(24, 23, 47) != Some(23)
        || redirection_index(24, 23, 48).is_some()
        || redirection_index(24, 23, 49).is_some()
        || redirection_index(u32::MAX - 2, 4, u32::MAX).is_some()
        || redirection_index(u32::MAX - 2, 2, u32::MAX) != Some(2)
    {
        return false;
    }

    let mut vector = 0x20u16;
    while vector <= 0xFE {
        for destination in [0u8, 1, 0x7F, 0xFF] {
            for active_low in [false, true] {
                for level in [false, true] {
                    for masked in [false, true] {
                        let Some(entry) = build_redirection_entry(
                            vector as u8,
                            destination,
                            active_low,
                            level,
                            masked,
                        ) else {
                            return false;
                        };
                        let expected_low = vector as u32
                            | ((active_low as u32) << 13)
                            | ((level as u32) << 15)
                            | ((masked as u32) << 16);
                        if entry.low != expected_low
                            || entry.high != (destination as u32) << 24
                            || !redirection_entry_valid(entry)
                        {
                            return false;
                        }
                    }
                }
            }
        }
        vector += 1;
    }

    if build_redirection_entry(0x1F, 0, false, false, true).is_some()
        || build_redirection_entry(0xFF, 0, false, false, true).is_some()
    {
        return false;
    }

    // Every reserved/unsupported low-word bit and every reserved high-word
    // bit must be rejected independently by the entry validator.
    let valid = match build_redirection_entry(0x40, 2, false, false, true) {
        Some(entry) => entry,
        None => return false,
    };
    bit = 0;
    while bit < 32 {
        if (8..13).contains(&bit) || bit == 14 || bit >= 17 {
            if redirection_entry_valid(RedirectionEntry {
                low: valid.low | (1u32 << bit),
                high: valid.high,
            }) {
                return false;
            }
        }
        if bit < 24
            && redirection_entry_valid(RedirectionEntry {
                low: valid.low,
                high: valid.high | (1u32 << bit),
            })
        {
            return false;
        }
        bit += 1;
    }
    probe_policy_self_test()
}


/// Failure modes for the staged I/O APIC register probe.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProbePolicyError {
    InvalidDescriptor,
    MappingFailed,
    SelectorFailed,
    UnmappingFailed,
    MalformedId,
    IdMismatch,
    MalformedVersion,
    GsiOverflow,
}

impl ProbePolicyError {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidDescriptor => "firmware I/O APIC descriptor is invalid",
            Self::MappingFailed => "I/O APIC MMIO page could not be mapped",
            Self::SelectorFailed => "I/O APIC register selector could not be written",
            Self::UnmappingFailed => "temporary I/O APIC MMIO mapping could not be removed",
            Self::MalformedId => "I/O APIC ID register contains reserved bits",
            Self::IdMismatch => "I/O APIC hardware ID differs from the MADT descriptor",
            Self::MalformedVersion => "I/O APIC version register contains reserved bits",
            Self::GsiOverflow => "I/O APIC inclusive GSI range overflows u32",
        }
    }
}

/// Register snapshot obtained without changing I/O APIC routing configuration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IoApicSnapshot {
    pub descriptor: IoApicDescriptor,
    pub hardware_id: IoApicId,
    pub version: IoApicVersion,
    pub last_global_system_interrupt: u32,
}

// This fixed virtual page is reserved for the single BSP-side I/O APIC probe.
// It is distinct from the local-APIC probe page and is released immediately.
const IOAPIC_REGISTER_VIRTUAL_BASE: u32 = 0xFEC0_0000;
const IOAPIC_SELECTOR_OFFSET: usize = 0x00;
const IOAPIC_WINDOW_OFFSET: usize = 0x10;
// IOREGSEL is a write-only selector from the software perspective, so the
// temporary device mapping must include RW as well as uncached PWT|PCD.
const IOAPIC_MMIO_FLAGS: u32 = (1 << 1) | (1 << 3) | (1 << 4);
const _: [(); 1] = [(); (IOAPIC_MMIO_FLAGS == 0x1A) as usize];
const _: [(); 1] = [(); (IOAPIC_MMIO_FLAGS & (1 << 1) != 0) as usize];
const _: [(); 1] = [(); (IOAPIC_MMIO_FLAGS & ((1 << 3) | (1 << 4)) == 0x18) as usize];

/// Probe the first register pair of one firmware-described I/O APIC.
///
/// The selector register is written only to choose IOAPICID (0) and IOAPICVER
/// (1); the data window is read with volatile 32-bit accesses. No redirection
/// entry, mask, delivery mode, or interrupt-routing state is written.
///
/// # Safety
/// Paging must be active, this must run on the BSP before SMP startup, and no
/// other code may claim `IOAPIC_REGISTER_VIRTUAL_BASE` during the operation.
/// The descriptor must originate from validated firmware metadata. The
/// temporary mapping is writable for IOREGSEL and uses the kernel's uncached PWT|PCD policy; it is removed
/// before returning whenever mapping succeeded.
pub unsafe fn probe_ioapic(
    descriptor: IoApicDescriptor,
) -> Result<IoApicSnapshot, ProbePolicyError> {
    let registers = IOAPIC_REGISTER_VIRTUAL_BASE as *mut u32;
    let (hardware_id, version, last_global_system_interrupt) = probe_policy_with(
        descriptor,
        |physical_address, flags| unsafe {
            crate::paging::map_kernel_page(
                IOAPIC_REGISTER_VIRTUAL_BASE,
                physical_address,
                flags,
            )
        },
        |register_index| {
            if register_index > 1 {
                return false;
            }
            unsafe {
                registers
                    .add(IOAPIC_SELECTOR_OFFSET / core::mem::size_of::<u32>())
                    .write_volatile(register_index);
            }
            true
        },
        || unsafe {
            registers
                .add(IOAPIC_WINDOW_OFFSET / core::mem::size_of::<u32>())
                .read_volatile()
        },
        || unsafe { crate::paging::unmap_kernel_page(IOAPIC_REGISTER_VIRTUAL_BASE) },
    )?;

    Ok(IoApicSnapshot {
        descriptor,
        hardware_id,
        version,
        last_global_system_interrupt,
    })
}

fn probe_policy_with<M,S,R,U>(d:IoApicDescriptor,mut map:M,mut select:S,mut read:R,mut unmap:U)
    ->Result<(IoApicId,IoApicVersion,u32),ProbePolicyError>
where M:FnMut(u64,u32)->bool,S:FnMut(u32)->bool,R:FnMut()->u32,U:FnMut()->bool {
    if d.id>15 || d.physical_address==0 || d.physical_address&0xFFF!=0 {return Err(ProbePolicyError::InvalidDescriptor);}
    if !map(d.physical_address,IOAPIC_MMIO_FLAGS){return Err(ProbePolicyError::MappingFailed);}
    let id=if select(0){Some(read())}else{None};
    let ver=if id.is_some()&&select(1){Some(read())}else{None};
    let failed=id.is_none()||ver.is_none();
    if !unmap(){return Err(ProbePolicyError::UnmappingFailed);}
    if failed{return Err(ProbePolicyError::SelectorFailed);}
    let id=decode_id_register(id.unwrap()).ok_or(ProbePolicyError::MalformedId)?;
    if !descriptor_matches_hardware_id(d,id){return Err(ProbePolicyError::IdMismatch);}
    let ver=decode_version_register(ver.unwrap()).ok_or(ProbePolicyError::MalformedVersion)?;
    let last=d.global_system_interrupt_base.checked_add(ver.max_redirection_entry as u32).ok_or(ProbePolicyError::GsiOverflow)?;
    Ok((id,ver,last))
}
fn probe_policy_self_test()->bool {
    use core::cell::Cell;
    let d=IoApicDescriptor{id:3,physical_address:0xFEC00000,global_system_interrupt_base:24};
    let maps=Cell::new(0usize);let sels=Cell::new(0usize);let reads=Cell::new(0usize);let unmaps=Cell::new(0usize);let trace=Cell::new(0u32);
    let out=probe_policy_with(d,
        |base,flags|{maps.set(maps.get()+1);trace.set((trace.get()<<4)|1);base==d.physical_address&&flags==IOAPIC_MMIO_FLAGS},
        |index|{sels.set(sels.get()+1);trace.set((trace.get()<<4)|if index==0{2}else{4});true},
        ||{let n=reads.get();reads.set(n+1);trace.set((trace.get()<<4)|if n==0{3}else{5});if n==0{3<<24}else{0x11|(23<<16)}},
        ||{unmaps.set(unmaps.get()+1);trace.set((trace.get()<<4)|6);true});
    if out!=Ok((IoApicId{id:3},IoApicVersion{version:0x11,max_redirection_entry:23},47))
        ||(maps.get(),sels.get(),reads.get(),unmaps.get(),trace.get())!=(1,2,2,1,0x123456){return false;}
    let unmaps=Cell::new(0usize);
    let fail=probe_policy_with(d,|_,_|true,|index|index==0,||3<<24,||{unmaps.set(unmaps.get()+1);true});
    if fail!=Err(ProbePolicyError::SelectorFailed)||unmaps.get()!=1{return false;}
    let unmaps=Cell::new(0usize);
    let fail=probe_policy_with(d,|_,_|true,|_|true,||3<<24,||{unmaps.set(unmaps.get()+1);false});
    if fail!=Err(ProbePolicyError::UnmappingFailed)||unmaps.get()!=1{return false;}
    let bad=IoApicDescriptor{physical_address:d.physical_address+1,..d};
    let maps=Cell::new(0usize);
    let fail=probe_policy_with(bad,|_,_|{maps.set(maps.get()+1);true},|_|true,||0,||true);
    if fail!=Err(ProbePolicyError::InvalidDescriptor)||maps.get()!=0{return false;}
    if probe_policy_with(d,|_,_|true,|_|true,||4<<24,||true)!=Err(ProbePolicyError::IdMismatch){return false;}
    let over=IoApicDescriptor{global_system_interrupt_base:u32::MAX-2,..d};
    let reads=Cell::new(0usize);
    probe_policy_with(
        over,
        |_,_|true,
        |_|true,
        ||{
            let index=reads.get();
            reads.set(index+1);
            if index==0 {3<<24} else {0x11|(4<<16)}
        },
        ||true,
    )==Err(ProbePolicyError::GsiOverflow)
}
