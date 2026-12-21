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

/// Exercise the freestanding C-ABI memory primitives without relying on
/// compiler-generated memory operations to initialize the test buffers.
#[inline(never)]
pub(crate) fn self_test() -> bool {
    use core::mem::MaybeUninit;

    let mut source = MaybeUninit::<[u8; 8]>::uninit();
    let mut destination = MaybeUninit::<[u8; 12]>::uninit();
    let source_ptr = source.as_mut_ptr().cast::<u8>();
    let destination_ptr = destination.as_mut_ptr().cast::<u8>();

    unsafe {
        for index in 0..8 {
            source_ptr.add(index).write_volatile(0x10 + index as u8);
        }
        for index in 0..12 {
            destination_ptr.add(index).write_volatile(0xA5);
        }

        let copy_target = destination_ptr.add(2);
        let copy_result = memcpy(
            copy_target.cast::<c_void>(),
            source_ptr.cast::<c_void>(),
            8,
        );
        if copy_result != copy_target.cast::<c_void>() {
            return false;
        }

        if destination_ptr.read_volatile() != 0xA5
            || destination_ptr.add(1).read_volatile() != 0xA5
            || destination_ptr.add(10).read_volatile() != 0xA5
            || destination_ptr.add(11).read_volatile() != 0xA5
        {
            return false;
        }
        for index in 0..8 {
            if destination_ptr.add(index + 2).read_volatile() != 0x10 + index as u8 {
                return false;
            }
        }

        let fill_target = destination_ptr.add(3);
        let fill_result = memset(fill_target.cast::<c_void>(), 0x1234, 4);
        if fill_result != fill_target.cast::<c_void>() {
            return false;
        }
        for index in 0..12 {
            let expected = match index {
                0 | 1 | 10 | 11 => 0xA5,
                2 => 0x10,
                3..=6 => 0x34,
                7..=9 => 0x15 + (index - 7) as u8,
                _ => return false,
            };
            if destination_ptr.add(index).read_volatile() != expected {
                return false;
            }
        }

        // A zero-length operation must preserve the target and return it.
        let empty_target = destination_ptr.add(1);
        let copy_empty = memcpy(
            empty_target.cast::<c_void>(),
            source_ptr.cast::<c_void>(),
            0,
        );
        let fill_empty = memset(empty_target.cast::<c_void>(), 0x55, 0);
        copy_empty == empty_target.cast::<c_void>()
            && fill_empty == empty_target.cast::<c_void>()
            && destination_ptr.add(1).read_volatile() == 0xA5
    }
}
