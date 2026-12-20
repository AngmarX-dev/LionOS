//! Minimal freestanding memory primitives required by compiler-generated code.
//! Preserve all callee-saved registers while using x86 string instructions.

use core::arch::asm;
use core::ffi::{c_int, c_void};

#[no_mangle]
pub unsafe extern "C" fn memcpy(dest: *mut u8, src: *const u8, len: usize) -> *mut u8 {
    let result = dest;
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
            src = in(reg) src,
            dest = in(reg) dest,
            len = in(reg) len,
        );
    }
    result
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
            lateout("eax") _,
        );
    }
    dest
}
