//! Minimal freestanding memory primitives required by compiler-generated code.
//! Preserve all callee-saved registers while using x86 string instructions.

use core::arch::asm;
use core::ffi::{c_int, c_void};

/// C ABI memcpy symbol used by LLVM in the freestanding kernel.
#[no_mangle]
pub unsafe extern "C" fn memcpy(
    dest: *mut c_void,
    src: *const c_void,
    len: usize,
) -> *mut c_void {
    if len != 0 {
        asm!(
            "push esi",
            "push edi",
            "push ecx",
            "mov esi, {src:e}",
            "mov edi, {dest:e}",
            "mov ecx, {len:e}",
            "cld",
            "rep movsb",
            "pop ecx",
            "pop edi",
            "pop esi",
            src = in(reg) src as usize,
            dest = in(reg) dest as usize,
            len = in(reg) len,
            // These fixed registers are modified by the string operation.
            // Declare them clobbered so LLVM cannot also allocate an input
            // operand there and have an earlier MOV overwrite that operand.
            out("esi") _,
            out("edi") _,
            out("ecx") _,
        );
    }
    dest
}

/// C ABI memset required by LLVM for optimized zero-initialization operations.
#[no_mangle]
pub unsafe extern "C" fn memset(
    dest: *mut c_void,
    value: c_int,
    len: usize,
) -> *mut c_void {
    if len != 0 {
        asm!(
            "push edi",
            "push ecx",
            "mov edi, {dest:e}",
            "mov ecx, {len:e}",
            "mov eax, {value:e}",
            "cld",
            "rep stosb",
            "pop ecx",
            "pop edi",
            dest = in(reg) dest as usize,
            value = in(reg) value,
            len = in(reg) len,
            // Keep the address/count inputs out of the fixed string registers.
            out("edi") _,
            out("ecx") _,
            lateout("eax") _,
        );
    }
    dest
}
