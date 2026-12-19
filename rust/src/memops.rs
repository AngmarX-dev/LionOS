//! Minimal freestanding memory primitive required by compiler-generated code.
//! Keep this implementation in assembly so LLVM cannot lower its loop back to memcpy.

use core::arch::asm;

#[no_mangle]
pub unsafe extern "C" fn memcpy(dest: *mut u8, src: *const u8, len: usize) -> *mut u8 {
    let result = dest;
    if len != 0 {
        asm!(
            "cld",
            "rep movsb",
            inout("edi") dest => _,
            inout("esi") src => _,
            inout("ecx") len => _,
            options(nostack),
        );
    }
    result
}
