//! Minimal freestanding memory primitive required by compiler-generated code.
//! Preserve all callee-saved registers while using x86 string-copy registers.

use core::arch::asm;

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
