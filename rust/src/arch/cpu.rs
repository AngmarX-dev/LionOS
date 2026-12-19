//! CPUID feature discovery for the 32-bit x86 bootstrap.
#[derive(Clone, Copy)]
pub struct CpuFeatures {
    pub cpuid: bool,
    pub pse: bool,
    pub pae: bool,
    pub apic: bool,
    pub sse: bool,
    pub sse2: bool,
}

pub fn features() -> CpuFeatures {
    #[cfg(target_arch = "x86")]
    unsafe {
        let maximum = core::arch::x86::__cpuid(0).eax;
        if maximum == 0 {
            return CpuFeatures { cpuid:false, pse:false, pae:false, apic:false, sse:false, sse2:false };
        }
        let leaf = core::arch::x86::__cpuid(1);
        return CpuFeatures {
            cpuid: true,
            pse: leaf.edx & (1 << 3) != 0,
            pae: leaf.edx & (1 << 6) != 0,
            apic: leaf.edx & (1 << 9) != 0,
            sse: leaf.edx & (1 << 25) != 0,
            sse2: leaf.edx & (1 << 26) != 0,
        };
    }
    #[allow(unreachable_code)]
    CpuFeatures { cpuid:false, pse:false, pae:false, apic:false, sse:false, sse2:false }
}
