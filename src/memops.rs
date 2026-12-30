//! Minimal freestanding memory primitives required by compiler-generated code.
//! Preserve all callee-saved registers while using x86 string instructions.

use core::arch::asm;
use core::ffi::{c_char, c_int, c_void};

/// C ABI memcpy symbol used by LLVM in the freestanding kernel.
#[no_mangle]
pub unsafe extern "C" fn memcpy(
    dest: *mut c_void,
    src: *const c_void,
    len: usize,
) -> *mut c_void {
    if len != 0 {
        asm!(
            // Preserve the ABI's callee-saved string registers. Stage generic
            // inputs on the stack before loading the implicit instruction regs.
            "push esi",
            "push edi",
            "push {src:e}",
            "push {dest:e}",
            "push {len:e}",
            "pop ecx",
            "pop edi",
            "pop esi",
            "cld",
            "rep movsb",
            "pop edi",
            "pop esi",
            src = inout(reg) src as usize => _,
            dest = inout(reg) dest as usize => _,
            len = inout(reg) len => _,
            // String instructions overwrite ECX; keep LLVM from assuming it survives.
            lateout("ecx") _,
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
            // EDI is callee-saved. Stage generic inputs before loading EAX/EDI/ECX.
            "push edi",
            "push {dest:e}",
            "push {value:e}",
            "push {len:e}",
            "pop ecx",
            "pop eax",
            "pop edi",
            "cld",
            "rep stosb",
            "pop edi",
            dest = inout(reg) dest as usize => _,
            value = inout(reg) value as u32 => _,
            len = inout(reg) len => _,
            // String instructions overwrite ECX; keep LLVM from assuming it survives.
            lateout("ecx") _,

            // STOSB also overwrites EAX with the fill byte.

            lateout("eax") _,
        );
    }
    dest
}

/// C ABI memmove symbol used when LLVM lowers overlapping copies.
///
/// Unlike memcpy, this routine preserves the original byte sequence when the
/// source and destination ranges overlap. The direction decision uses address
/// subtraction only after proving the destination is above the source, so the
/// overlap check itself cannot overflow.
#[no_mangle]
pub unsafe extern "C" fn memmove(
    dest: *mut c_void,
    src: *const c_void,
    len: usize,
) -> *mut c_void {
    if len != 0 {
        let dest_address = dest as usize;
        let src_address = src as usize;
        if dest_address > src_address && dest_address - src_address < len {
            asm!(
                // Preserve callee-saved ESI/EDI; stack-staged generic operands
                // avoid LLVM's reserved-register restriction on explicit ESI.
                "push esi",
                "push edi",
                "push {src:e}",
                "push {dest:e}",
                "push {len:e}",
                "pop ecx",
                "pop edi",
                "pop esi",
                "add esi, ecx",
                "add edi, ecx",
                "dec esi",
                "dec edi",
                "std",
                "rep movsb",
                "cld",
                "pop edi",
                "pop esi",
                src = inout(reg) src_address => _,
                dest = inout(reg) dest_address => _,
                len = inout(reg) len => _,
                // String instructions overwrite ECX; keep LLVM from assuming it survives.
                lateout("ecx") _,
            );
        } else {
            asm!(
                "push esi",
                "push edi",
                "push {src:e}",
                "push {dest:e}",
                "push {len:e}",
                "pop ecx",
                "pop edi",
                "pop esi",
                "cld",
                "rep movsb",
                "pop edi",
                "pop esi",
                src = inout(reg) src_address => _,
                dest = inout(reg) dest_address => _,
                len = inout(reg) len => _,
                // String instructions overwrite ECX; keep LLVM from assuming it survives.
                lateout("ecx") _,
            );
        }
    }
    dest
}

/// C ABI memcmp symbol for freestanding comparisons emitted by compiler code.
///
/// Bytes are compared as unsigned values, and the first differing byte
/// determines the sign of the result as required by the C ABI contract.
#[no_mangle]
pub unsafe extern "C" fn memcmp(
    lhs: *const c_void,
    rhs: *const c_void,
    len: usize,
) -> c_int {
    let left = lhs.cast::<u8>();
    let right = rhs.cast::<u8>();
    for index in 0..len {
        // Volatile reads prevent this freestanding implementation from being
        // optimized back into a call to the memcmp symbol it provides.
        let left_byte = left.add(index).read_volatile();
        let right_byte = right.add(index).read_volatile();
        if left_byte != right_byte {
            return left_byte as c_int - right_byte as c_int;
        }
    }
    0
}

/// C ABI bcmp symbol used by LLVM when only equality, not ordering, is needed.
///
/// Unlike memcmp, bcmp only promises zero for equal ranges and nonzero for
/// differing ranges. Volatile byte reads keep this implementation from being
/// optimized into a recursive call to the symbol it provides.
#[no_mangle]
pub unsafe extern "C" fn bcmp(
    lhs: *const c_void,
    rhs: *const c_void,
    len: usize,
) -> c_int {
    let left = lhs.cast::<u8>();
    let right = rhs.cast::<u8>();
    for index in 0..len {
        if left.add(index).read_volatile() != right.add(index).read_volatile() {
            return 1;
        }
    }
    0
}

/// C ABI memchr symbol for freestanding byte searches emitted by compiler code.
///
/// The search value is converted to an unsigned byte before comparison, and
/// the returned pointer identifies the first matching byte in the input range.
#[no_mangle]
pub unsafe extern "C" fn memchr(
    ptr: *const c_void,
    value: c_int,
    len: usize,
) -> *mut c_void {
    let bytes = ptr.cast::<u8>();
    let needle = value as u8;
    for index in 0..len {
        // Volatile reads prevent optimization into a recursive memchr call.
        if bytes.add(index).read_volatile() == needle {
            return bytes.add(index) as *mut c_void;
        }
    }
    core::ptr::null_mut()
}

/// C ABI strlen symbol for freestanding NUL-terminated string operations.
///
/// Volatile reads keep LLVM from lowering this implementation into a call
/// to the same strlen symbol.
#[no_mangle]
pub unsafe extern "C" fn strlen(ptr: *const c_char) -> usize {
    let mut length = 0usize;
    while ptr.cast::<u8>().add(length).read_volatile() != 0 {
        length += 1;
    }
    length
}

/// Snapshot ESP without changing flags or touching the stack.
///
/// The string primitives stage their implicit operands with PUSH/POP; this
/// probe catches an unbalanced stack sequence at the public C ABI boundary.
#[inline(always)]
fn current_stack_pointer() -> usize {
    let stack: usize;
    unsafe {
        asm!(
            "mov {stack:e}, esp",
            stack = out(reg) stack,
            options(nomem, nostack, preserves_flags),
        );
    }
    stack
}

/// Read EFLAGS.DF to verify that string primitives leave the C ABI's
/// required forward string direction active on return.
#[inline(always)]
fn direction_flag_is_clear() -> bool {
    let flags: u32;
    unsafe {
        asm!(
            "pushfd",
            "pop {flags:e}",
            flags = out(reg) flags,
            options(preserves_flags),
        );
    }
    flags & (1 << 10) == 0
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
        let copy_stack_before = current_stack_pointer();
        let copy_result = memcpy(
            copy_target.cast::<c_void>(),
            source_ptr.cast::<c_void>(),
            8,
        );
        if copy_result != copy_target.cast::<c_void>()
            || current_stack_pointer() != copy_stack_before
            || !direction_flag_is_clear()
        {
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
        let fill_stack_before = current_stack_pointer();
        let fill_result = memset(fill_target.cast::<c_void>(), 0x1234, 4);
        if fill_result != fill_target.cast::<c_void>()
            || current_stack_pointer() != fill_stack_before
            || !direction_flag_is_clear()
        {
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

        // Exhaust memset's byte conversion and every valid offset/length pair in
        // a bounded fixture. Guard bytes must remain unchanged for every fill.
        let mut fill_matrix = MaybeUninit::<[u8; 12]>::uninit();
        let fill_matrix_ptr = fill_matrix.as_mut_ptr().cast::<u8>();
        for fill_value in 0u16..=u8::MAX as u16 {
            for offset in 0usize..=12 {
                for length in 0usize..=(12 - offset) {
                    for index in 0..12 {
                        fill_matrix_ptr.add(index).write_volatile(0xA5);
                    }
                    let target = fill_matrix_ptr.add(offset);
                    let stack_before = current_stack_pointer();
                    let result = memset(target.cast::<c_void>(), fill_value as c_int, length);
                    if result != target.cast::<c_void>()
                        || current_stack_pointer() != stack_before
                        || !direction_flag_is_clear()
                    { return false; }
                    for index in 0..12 {
                        let expected = if index >= offset && index < offset + length {
                            fill_value as u8
                        } else { 0xA5 };
                        if fill_matrix_ptr.add(index).read_volatile() != expected {
                            return false;
                        }
                    }
                }
            }
        }

        // C memset converts its int argument to unsigned char before filling.
        // Include negative, oversized, and signed-boundary values explicitly.
        let fill_values: [c_int; 10] = [
            c_int::MIN, -257, -256, -1, 0, 255, 256, 257, 511, c_int::MAX,
        ];
        for fill_value in fill_values {
            for offset in 0usize..=12 {
                for length in 0usize..=(12 - offset) {
                    for index in 0..12 {
                        fill_matrix_ptr.add(index).write_volatile(0x5A);
                    }
                    let target = fill_matrix_ptr.add(offset);
                    let stack_before = current_stack_pointer();
                    let result = memset(target.cast::<c_void>(), fill_value, length);
                    if result != target.cast::<c_void>()
                        || current_stack_pointer() != stack_before
                        || !direction_flag_is_clear()
                    { return false; }
                    for index in 0..12 {
                        let expected = if index >= offset && index < offset + length {
                            fill_value as u8
                        } else { 0x5A };
                        if fill_matrix_ptr.add(index).read_volatile() != expected {
                            return false;
                        }
                    }
                }
            }
        }

        // memcmp uses unsigned-byte ordering and stops at the first difference.
        let mut compare_left = MaybeUninit::<[u8; 4]>::uninit();
        let mut compare_right = MaybeUninit::<[u8; 4]>::uninit();
        let left_ptr = compare_left.as_mut_ptr().cast::<u8>();
        let right_ptr = compare_right.as_mut_ptr().cast::<u8>();
        for index in 0..4 {
            left_ptr.add(index).write_volatile([0x10, 0x80, 0x20, 0x30][index]);
            right_ptr.add(index).write_volatile([0x10, 0x7F, 0xFF, 0x30][index]);
        }
        if memcmp(left_ptr.cast::<c_void>(), right_ptr.cast::<c_void>(), 4) != 1
            || memcmp(right_ptr.cast::<c_void>(), left_ptr.cast::<c_void>(), 4) != -1
            || memcmp(left_ptr.cast::<c_void>(), left_ptr.cast::<c_void>(), 4) != 0
            || memcmp(left_ptr.cast::<c_void>(), right_ptr.cast::<c_void>(), 1) != 0
            || memcmp(left_ptr.cast::<c_void>(), right_ptr.cast::<c_void>(), 0) != 0
        {
            return false;
        }

        // The first differing byte determines memcmp's result. Exercise every
        // possible mismatch position, with later bytes deliberately ordered in
        // the opposite direction so a scan that continues past the first
        // mismatch cannot accidentally satisfy the oracle.
        for first_difference in 0usize..4 {
            for index in 0usize..4 {
                let left_byte = if index < first_difference {
                    0x40 + index as u8
                } else if index == first_difference {
                    0x80
                } else {
                    0x01
                };
                let right_byte = if index < first_difference {
                    0x40 + index as u8
                } else if index == first_difference {
                    0x7F
                } else {
                    0xFE
                };
                left_ptr.add(index).write_volatile(left_byte);
                right_ptr.add(index).write_volatile(right_byte);
            }

            let stack_before = current_stack_pointer();
            let forward_full = memcmp(left_ptr.cast::<c_void>(), right_ptr.cast::<c_void>(), 4);
            let reverse_full = memcmp(right_ptr.cast::<c_void>(), left_ptr.cast::<c_void>(), 4);
            let equal_prefix = memcmp(
                left_ptr.cast::<c_void>(),
                right_ptr.cast::<c_void>(),
                first_difference,
            );
            let mismatch_included = memcmp(
                left_ptr.cast::<c_void>(),
                right_ptr.cast::<c_void>(),
                first_difference + 1,
            );
            if forward_full != 1
                || reverse_full != -1
                || equal_prefix != 0
                || mismatch_included != 1
                || current_stack_pointer() != stack_before
                || !direction_flag_is_clear()
            {
                return false;
            }
        }

        // Restore the original shared fixture: later bcmp and memchr cases
        // intentionally rely on its known byte pattern.
        for index in 0usize..4 {
            left_ptr.add(index).write_volatile([0x10, 0x80, 0x20, 0x30][index]);
            right_ptr.add(index).write_volatile([0x10, 0x7F, 0xFF, 0x30][index]);
        }

        // Check every contiguous range of the restored four-byte operands.
        // This includes suffixes and empty ranges, not only prefixes beginning
        // at byte zero. The independent oracle stops at the first mismatch
        // and compares only the sign promised by the C memcmp contract.
        for range_start in 0usize..=4 {
            for range_length in 0usize..=(4 - range_start) {
                let mut expected_sign = 0i8;
                for index in 0usize..range_length {
                    let left_byte = left_ptr.add(range_start + index).read_volatile();
                    let right_byte = right_ptr.add(range_start + index).read_volatile();
                    if left_byte != right_byte {
                        expected_sign = if left_byte < right_byte { -1 } else { 1 };
                        break;
                    }
                }

                let stack_before = current_stack_pointer();
                let actual = memcmp(
                    left_ptr.add(range_start).cast::<c_void>(),
                    right_ptr.add(range_start).cast::<c_void>(),
                    range_length,
                );
                if (actual < 0 && expected_sign != -1)
                    || (actual > 0 && expected_sign != 1)
                    || (actual == 0 && expected_sign != 0)
                    || current_stack_pointer() != stack_before
                    || !direction_flag_is_clear()
                {
                    return false;
                }
            }
        }

        // Exhaust the complete 16-bit byte-pair domain against a fixed
        // unsigned reference. Use deliberately unaligned operands and guard
        // bytes so the comparison checks both lexicographic precedence and
        // the byte-oriented ABI's lack of alignment assumptions.
        let mut pair_left = MaybeUninit::<[u8; 4]>::uninit();
        let mut pair_right = MaybeUninit::<[u8; 4]>::uninit();
        let pair_left_ptr = pair_left.as_mut_ptr().cast::<u8>();
        let pair_right_ptr = pair_right.as_mut_ptr().cast::<u8>();
        pair_left_ptr.write_volatile(0xD3);
        pair_left_ptr.add(3).write_volatile(0x6C);
        pair_right_ptr.write_volatile(0xD3);
        pair_right_ptr.add(1).write_volatile(0x80);
        pair_right_ptr.add(2).write_volatile(0x80);
        pair_right_ptr.add(3).write_volatile(0x6C);

        for candidate in 0u32..=u16::MAX as u32 {
            let high = (candidate >> 8) as u8;
            let low = candidate as u8;
            pair_left_ptr.add(1).write_volatile(high);
            pair_left_ptr.add(2).write_volatile(low);

            let expected_sign = if high < 0x80 {
                -1
            } else if high > 0x80 {
                1
            } else if low < 0x80 {
                -1
            } else if low > 0x80 {
                1
            } else {
                0
            };

            let expected_prefix_sign = if high < 0x80 {
                -1
            } else if high > 0x80 {
                1
            } else {
                0
            };

            let stack_before = current_stack_pointer();
            let forward_prefix = memcmp(
                pair_left_ptr.add(1).cast::<c_void>(),
                pair_right_ptr.add(1).cast::<c_void>(),
                1,
            );
            let reverse_prefix = memcmp(
                pair_right_ptr.add(1).cast::<c_void>(),
                pair_left_ptr.add(1).cast::<c_void>(),
                1,
            );
            let forward = memcmp(
                pair_left_ptr.add(1).cast::<c_void>(),
                pair_right_ptr.add(1).cast::<c_void>(),
                2,
            );
            let reverse = memcmp(
                pair_right_ptr.add(1).cast::<c_void>(),
                pair_left_ptr.add(1).cast::<c_void>(),
                2,
            );
            if (forward_prefix < 0 && expected_prefix_sign != -1)
                || (forward_prefix > 0 && expected_prefix_sign != 1)
                || (forward_prefix == 0 && expected_prefix_sign != 0)
                || (reverse_prefix < 0 && expected_prefix_sign != 1)
                || (reverse_prefix > 0 && expected_prefix_sign != -1)
                || (reverse_prefix == 0 && expected_prefix_sign != 0)
                || (forward < 0 && expected_sign != -1)
                || (forward > 0 && expected_sign != 1)
                || (forward == 0 && expected_sign != 0)
                || (reverse < 0 && expected_sign != 1)
                || (reverse > 0 && expected_sign != -1)
                || (reverse == 0 && expected_sign != 0)
                || current_stack_pointer() != stack_before
                || !direction_flag_is_clear()
                || pair_left_ptr.read_volatile() != 0xD3
                || pair_left_ptr.add(3).read_volatile() != 0x6C
                || pair_right_ptr.read_volatile() != 0xD3
                || pair_right_ptr.add(3).read_volatile() != 0x6C
            {
                return false;
            }
        }

        // Exhaust bcmp's complete two-byte equality domain against 0x8080.
        // Both directions are checked for the full range and the high-byte
        // prefix, so a one-byte length cannot accidentally inspect byte two.
        // The operands remain deliberately unaligned and retain guard bytes.
        for candidate in 0u32..=u16::MAX as u32 {
            let high = (candidate >> 8) as u8;
            let low = candidate as u8;
            pair_left_ptr.add(1).write_volatile(high);
            pair_left_ptr.add(2).write_volatile(low);

            let expected_prefix_equal = high == 0x80;
            let expected_full_equal = candidate == 0x8080;
            let stack_before = current_stack_pointer();
            let forward_prefix_equal = bcmp(
                pair_left_ptr.add(1).cast::<c_void>(),
                pair_right_ptr.add(1).cast::<c_void>(),
                1,
            ) == 0;
            let reverse_prefix_equal = bcmp(
                pair_right_ptr.add(1).cast::<c_void>(),
                pair_left_ptr.add(1).cast::<c_void>(),
                1,
            ) == 0;
            let forward_full_equal = bcmp(
                pair_left_ptr.add(1).cast::<c_void>(),
                pair_right_ptr.add(1).cast::<c_void>(),
                2,
            ) == 0;
            let reverse_full_equal = bcmp(
                pair_right_ptr.add(1).cast::<c_void>(),
                pair_left_ptr.add(1).cast::<c_void>(),
                2,
            ) == 0;
            if forward_prefix_equal != expected_prefix_equal
                || reverse_prefix_equal != expected_prefix_equal
                || forward_full_equal != expected_full_equal
                || reverse_full_equal != expected_full_equal
                || current_stack_pointer() != stack_before
                || !direction_flag_is_clear()
                || pair_left_ptr.read_volatile() != 0xD3
                || pair_left_ptr.add(3).read_volatile() != 0x6C
                || pair_right_ptr.read_volatile() != 0xD3
                || pair_right_ptr.add(3).read_volatile() != 0x6C
            {
                return false;
            }
        }

        // Cross every possible high-byte reference with every low-byte
        // candidate. The one-byte prefix must remain equal for all 256 low
        // bytes, while the full two-byte comparison is equal only at the
        // adjacent-byte reference value. This complements the fixed 0x8080
        // sweep with complete coverage of the high-byte key domain.
        for high in 0u16..=u8::MAX as u16 {
            let reference_low = (high as u8).wrapping_add(1);
            pair_right_ptr.add(1).write_volatile(high as u8);
            pair_right_ptr.add(2).write_volatile(reference_low);
            for low in 0u16..=u8::MAX as u16 {
                pair_left_ptr.add(1).write_volatile(high as u8);
                pair_left_ptr.add(2).write_volatile(low as u8);
                let expected_prefix_equal = true;
                let expected_full_equal = low as u8 == reference_low;
                let stack_before = current_stack_pointer();
                let forward_prefix_equal = bcmp(
                    pair_left_ptr.add(1).cast::<c_void>(),
                    pair_right_ptr.add(1).cast::<c_void>(),
                    1,
                ) == 0;
                let reverse_prefix_equal = bcmp(
                    pair_right_ptr.add(1).cast::<c_void>(),
                    pair_left_ptr.add(1).cast::<c_void>(),
                    1,
                ) == 0;
                let forward_full_equal = bcmp(
                    pair_left_ptr.add(1).cast::<c_void>(),
                    pair_right_ptr.add(1).cast::<c_void>(),
                    2,
                ) == 0;
                let reverse_full_equal = bcmp(
                    pair_right_ptr.add(1).cast::<c_void>(),
                    pair_left_ptr.add(1).cast::<c_void>(),
                    2,
                ) == 0;
                if forward_prefix_equal != expected_prefix_equal
                    || reverse_prefix_equal != expected_prefix_equal
                    || forward_full_equal != expected_full_equal
                    || reverse_full_equal != expected_full_equal
                    || current_stack_pointer() != stack_before
                    || !direction_flag_is_clear()
                    || pair_left_ptr.read_volatile() != 0xD3
                    || pair_left_ptr.add(3).read_volatile() != 0x6C
                    || pair_right_ptr.read_volatile() != 0xD3
                    || pair_right_ptr.add(3).read_volatile() != 0x6C
                {
                    return false;
                }
            }
        }

        // Shared one-byte fixtures are initialized before the bcmp matrix and
        // reused by the following memcmp ordering matrix.
        let mut scalar_left = MaybeUninit::<[u8; 1]>::uninit();
        let mut scalar_right = MaybeUninit::<[u8; 1]>::uninit();
        let scalar_left_ptr = scalar_left.as_mut_ptr().cast::<u8>();
        let scalar_right_ptr = scalar_right.as_mut_ptr().cast::<u8>();

        // bcmp has equality-only semantics: the exact nonzero value is
        // intentionally not part of its ABI contract.
        if bcmp(left_ptr.cast::<c_void>(), right_ptr.cast::<c_void>(), 0) != 0
            || bcmp(left_ptr.cast::<c_void>(), right_ptr.cast::<c_void>(), 1) != 0
            || bcmp(left_ptr.cast::<c_void>(), right_ptr.cast::<c_void>(), 4) == 0
            || bcmp(right_ptr.cast::<c_void>(), left_ptr.cast::<c_void>(), 4) == 0
        {
            return false;
        }

        // Differentially validate bcmp over every contiguous range of the
        // four-byte shared fixture. The oracle checks equality only, matching
        // bcmp's contract, and both operand directions must agree.
        for range_start in 0usize..=4 {
            for range_length in 0usize..=(4 - range_start) {
                let mut expected_equal = true;
                for index in 0usize..range_length {
                    if left_ptr.add(range_start + index).read_volatile()
                        != right_ptr.add(range_start + index).read_volatile()
                    {
                        expected_equal = false;
                        break;
                    }
                }

                let stack_before = current_stack_pointer();
                let forward_equal = bcmp(
                    left_ptr.add(range_start).cast::<c_void>(),
                    right_ptr.add(range_start).cast::<c_void>(),
                    range_length,
                ) == 0;
                let reverse_equal = bcmp(
                    right_ptr.add(range_start).cast::<c_void>(),
                    left_ptr.add(range_start).cast::<c_void>(),
                    range_length,
                ) == 0;
                if forward_equal != expected_equal
                    || reverse_equal != expected_equal
                    || current_stack_pointer() != stack_before
                    || !direction_flag_is_clear()
                {
                    return false;
                }
            }
        }

        // Move the sole mismatch through every byte position and verify
        // equal prefixes, mismatch inclusion, and equal suffixes.
        for mismatch_index in 0usize..4 {
            for index in 0usize..4 {
                let left_byte = if index < mismatch_index { 0x40 + index as u8 }
                    else if index == mismatch_index { 0x80 } else { 0x01 };
                let right_byte = if index < mismatch_index { 0x40 + index as u8 }
                    else if index == mismatch_index { 0x7F } else { 0x01 };
                left_ptr.add(index).write_volatile(left_byte);
                right_ptr.add(index).write_volatile(right_byte);
            }
            let stack_before = current_stack_pointer();
            let forward_full = bcmp(left_ptr.cast::<c_void>(), right_ptr.cast::<c_void>(), 4) != 0;
            let reverse_full = bcmp(right_ptr.cast::<c_void>(), left_ptr.cast::<c_void>(), 4) != 0;
            let equal_prefix = bcmp(left_ptr.cast::<c_void>(), right_ptr.cast::<c_void>(), mismatch_index) == 0;
            let mismatch_included = bcmp(left_ptr.cast::<c_void>(), right_ptr.cast::<c_void>(), mismatch_index + 1) != 0;
            let equal_suffix = bcmp(
                left_ptr.add(mismatch_index + 1).cast::<c_void>(),
                right_ptr.add(mismatch_index + 1).cast::<c_void>(),
                3 - mismatch_index,
            ) == 0;
            if !forward_full || !reverse_full || !equal_prefix || !mismatch_included
                || !equal_suffix || current_stack_pointer() != stack_before
                || !direction_flag_is_clear()
            { return false; }
        }

        // Restore the shared fixture before the exhaustive scalar bcmp matrix.
        for index in 0usize..4 {
            left_ptr.add(index).write_volatile([0x10, 0x80, 0x20, 0x30][index]);
            right_ptr.add(index).write_volatile([0x10, 0x7F, 0xFF, 0x30][index]);
        }

        // Exhaust bcmp's equality-only contract across every ordered byte pair.
        // The exact nonzero result is deliberately ignored; only zero/nonzero
        // and symmetry are part of the public contract.
        for left in 0u16..=u8::MAX as u16 {
            for right in 0u16..=u8::MAX as u16 {
                scalar_left_ptr.write_volatile(left as u8);
                scalar_right_ptr.write_volatile(right as u8);
                let equal = left == right;
                let forward_equal = bcmp(
                    scalar_left_ptr.cast::<c_void>(),
                    scalar_right_ptr.cast::<c_void>(),
                    1,
                ) == 0;
                let reverse_equal = bcmp(
                    scalar_right_ptr.cast::<c_void>(),
                    scalar_left_ptr.cast::<c_void>(),
                    1,
                ) == 0;
                if forward_equal != equal || reverse_equal != equal {
                    return false;
                }
            }
        }

        // Exhaust the unsigned-byte ordering domain independently of the
        // implementation: C memcmp compares each byte as unsigned char.
        for left in 0u16..=u8::MAX as u16 {
            for right in 0u16..=u8::MAX as u16 {
                scalar_left_ptr.write_volatile(left as u8);
                scalar_right_ptr.write_volatile(right as u8);
                let expected = left as c_int - right as c_int;
                if memcmp(
                    scalar_left_ptr.cast::<c_void>(),
                    scalar_right_ptr.cast::<c_void>(),
                    1,
                ) != expected
                {
                    return false;
                }
            }
        }

        // strlen counts bytes up to (but not including) the first NUL.
        let mut string_bytes = MaybeUninit::<[u8; 6]>::uninit();
        let string_ptr = string_bytes.as_mut_ptr().cast::<u8>();
        for (index, byte) in [b'L', b'i', b'o', b'n', 0, b'X'].iter().enumerate() {
            string_ptr.add(index).write_volatile(*byte);
        }
        if strlen(string_ptr.cast::<c_char>()) != 4 {
            return false;
        }
        string_ptr.write_volatile(0);
        if strlen(string_ptr.cast::<c_char>()) != 0 {
            return false;
        }

        // strlen measures bytes, not Unicode code points.
        string_ptr.write_volatile(0xC3);
        string_ptr.add(1).write_volatile(0xA9);
        string_ptr.add(2).write_volatile(0);
        if strlen(string_ptr.cast::<c_char>()) != 2 {
            return false;
        }

        // Exhaust every possible NUL position in a 13-byte fixture. All
        // bytes before the terminator are nonzero, including high-bit values;
        // bytes after it remain nonzero to prove the first NUL ends the scan.
        let mut strlen_matrix = MaybeUninit::<[u8; 13]>::uninit();
        let strlen_matrix_ptr = strlen_matrix.as_mut_ptr().cast::<u8>();
        for nul_position in 0usize..13 {
            for index in 0usize..13 {
                let nonzero = (index as u8).wrapping_mul(37) | 1;
                strlen_matrix_ptr.add(index).write_volatile(nonzero);
            }
            strlen_matrix_ptr.add(nul_position).write_volatile(0);
            let stack_before = current_stack_pointer();
            let measured = strlen(strlen_matrix_ptr.cast::<c_char>());
            if measured != nul_position
                || current_stack_pointer() != stack_before
                || !direction_flag_is_clear()
            {
                return false;
            }
        }

        // A signed c_char must not turn any nonzero byte into a terminator.
        // Exhaust all 255 nonzero byte values, followed by an explicit NUL.
        for byte in 1u16..=u8::MAX as u16 {
            strlen_matrix_ptr.write_volatile(byte as u8);
            strlen_matrix_ptr.add(1).write_volatile(0);
            for index in 2usize..13 {
                strlen_matrix_ptr.add(index).write_volatile(0xA7);
            }
            let stack_before = current_stack_pointer();
            let measured = strlen(strlen_matrix_ptr.cast::<c_char>());
            if measured != 1
                || current_stack_pointer() != stack_before
                || !direction_flag_is_clear()
            {
                return false;
            }
        }

        // memchr returns the first match, treats the value as an unsigned byte,
        // and returns null when no byte matches or the range is empty.
        if memchr(left_ptr.cast::<c_void>(), 0x180, 4) != left_ptr.add(1) as *mut c_void
            || memchr(left_ptr.cast::<c_void>(), 0x55, 4) != core::ptr::null_mut()
            || memchr(left_ptr.cast::<c_void>(), 0x10, 0) != core::ptr::null_mut()
        {
            return false;
        }

        // Exhaust the byte-valued search domain at every prefix length.
        // The oracle scans the fixture independently and checks the exact
        // first-match pointer, including the no-match and empty-range cases.
        for needle in 0u16..=u8::MAX as u16 {
            for offset in 0usize..=4 {
                for length in 0usize..=(4 - offset) {
                    let range_start = left_ptr.add(offset);
                    let mut expected = core::ptr::null_mut();
                    for index in 0..length {
                        if range_start.add(index).read_volatile() == needle as u8 {
                            expected = range_start.add(index) as *mut c_void;
                            break;
                        }
                    }
                    if memchr(
                        range_start.cast::<c_void>(),
                        needle as c_int,
                        length,
                    ) != expected
                    {
                        return false;
                    }
                }
            }
        }

        // Exhaust all two-byte haystacks for the boundary search keys 0x00
        // and 0xFF. The existing 0x80 sweep covers the interior key; these
        // additional domains pin both ends of the unsigned-byte range.
        // Check the full range and first-byte prefix independently so a
        // length-two search cannot report a match beyond length one.
        // Unaligned operands and guard bytes make overreads observable.
        let mut memchr_pair = MaybeUninit::<[u8; 4]>::uninit();
        let memchr_pair_ptr = memchr_pair.as_mut_ptr().cast::<u8>();
        memchr_pair_ptr.write_volatile(0xD3);
        memchr_pair_ptr.add(3).write_volatile(0x6C);
        for needle in [0x00u8, 0xFF] {
            for candidate in 0u32..=u16::MAX as u32 {
                let high = (candidate >> 8) as u8;
                let low = candidate as u8;
                memchr_pair_ptr.add(1).write_volatile(high);
                memchr_pair_ptr.add(2).write_volatile(low);
                let expected_full = if high == needle {
                    memchr_pair_ptr.add(1) as *mut c_void
                } else if low == needle {
                    memchr_pair_ptr.add(2) as *mut c_void
                } else {
                    core::ptr::null_mut()
                };
                let expected_prefix = if high == needle {
                    memchr_pair_ptr.add(1) as *mut c_void
                } else {
                    core::ptr::null_mut()
                };
                let stack_before = current_stack_pointer();
                let full = memchr(
                    memchr_pair_ptr.add(1).cast::<c_void>(),
                    needle as c_int,
                    2,
                );
                let prefix = memchr(
                    memchr_pair_ptr.add(1).cast::<c_void>(),
                    needle as c_int,
                    1,
                );
                if full != expected_full
                    || prefix != expected_prefix
                    || current_stack_pointer() != stack_before
                    || !direction_flag_is_clear()
                    || memchr_pair_ptr.read_volatile() != 0xD3
                    || memchr_pair_ptr.add(3).read_volatile() != 0x6C
                {
                    return false;
                }
            }
        }

        // Cross every byte-valued key with a cyclic set of adjacent byte
        // pairs. Across the 65,536 combinations this covers first-byte
        // matches, second-byte-only matches, and no-match cases for every key.
        // The one-byte prefix must only observe the high byte.
        for needle_value in 0u16..=u8::MAX as u16 {
            let needle = needle_value as u8;
            for high_value in 0u16..=u8::MAX as u16 {
                let high = high_value as u8;
                let low = high.wrapping_add(1);
                memchr_pair_ptr.add(1).write_volatile(high);
                memchr_pair_ptr.add(2).write_volatile(low);
                let expected_full = if high == needle {
                    memchr_pair_ptr.add(1) as *mut c_void
                } else if low == needle {
                    memchr_pair_ptr.add(2) as *mut c_void
                } else {
                    core::ptr::null_mut()
                };
                let expected_prefix = if high == needle {
                    memchr_pair_ptr.add(1) as *mut c_void
                } else {
                    core::ptr::null_mut()
                };
                let stack_before = current_stack_pointer();
                let full = memchr(
                    memchr_pair_ptr.add(1).cast::<c_void>(),
                    needle as c_int,
                    2,
                );
                let prefix = memchr(
                    memchr_pair_ptr.add(1).cast::<c_void>(),
                    needle as c_int,
                    1,
                );
                if full != expected_full
                    || prefix != expected_prefix
                    || current_stack_pointer() != stack_before
                    || !direction_flag_is_clear()
                    || memchr_pair_ptr.read_volatile() != 0xD3
                    || memchr_pair_ptr.add(3).read_volatile() != 0x6C
                {
                    return false;
                }
            }
        }

        // C memchr converts its int key to unsigned char before searching.
        // Probe negative and oversized values at signed and byte-wrap boundaries.
        let search_values: [c_int; 10] = [
            c_int::MIN,
            -257,
            -256,
            -1,
            0,
            255,
            256,
            257,
            511,
            c_int::MAX,
        ];
        for search_value in search_values {
            let needle = search_value as u8;
            for offset in 0usize..=4 {
                for length in 0usize..=(4 - offset) {
                    let range_start = left_ptr.add(offset);
                    let mut expected = core::ptr::null_mut();
                    for index in 0..length {
                        if range_start.add(index).read_volatile() == needle {
                            expected = range_start.add(index) as *mut c_void;
                            break;
                        }
                    }
                    if memchr(
                        range_start.cast::<c_void>(),
                        search_value,
                        length,
                    ) != expected
                    {
                        return false;
                    }
                }
            }
        }

        // Overlapping moves must copy from the correct direction.
        let mut overlap = MaybeUninit::<[u8; 12]>::uninit();
        let overlap_ptr = overlap.as_mut_ptr().cast::<u8>();
        for index in 0..12 {
            overlap_ptr.add(index).write_volatile(index as u8);
        }
        let backward_target = overlap_ptr.add(2);
        let backward_stack_before = current_stack_pointer();
        let backward_result = memmove(
            backward_target.cast::<c_void>(),
            overlap_ptr.cast::<c_void>(),
            8,
        );
        if backward_result != backward_target.cast::<c_void>()
            || current_stack_pointer() != backward_stack_before
            || !direction_flag_is_clear()
            || overlap_ptr.read_volatile() != 0
            || overlap_ptr.add(1).read_volatile() != 1
        {
            return false;
        }
        for index in 0..8 {
            if overlap_ptr.add(index + 2).read_volatile() != index as u8 {
                return false;
            }
        }
        if overlap_ptr.add(10).read_volatile() != 10
            || overlap_ptr.add(11).read_volatile() != 11
        {
            return false;
        }

        // Reset and exercise the opposite (forward-copy) overlap direction.
        for index in 0..12 {
            overlap_ptr.add(index).write_volatile(index as u8);
        }
        let forward_stack_before = current_stack_pointer();
        let forward_result = memmove(
            overlap_ptr.cast::<c_void>(),
            overlap_ptr.add(2).cast::<c_void>(),
            8,
        );
        if forward_result != overlap_ptr.cast::<c_void>()
            || current_stack_pointer() != forward_stack_before
            || !direction_flag_is_clear()
        {
            return false;
        }
        for index in 0..8 {
            if overlap_ptr.add(index).read_volatile() != (index + 2) as u8 {
                return false;
            }
        }
        for index in 8..12 {
            if overlap_ptr.add(index).read_volatile() != index as u8 {
                return false;
            }
        }

        // Equal source/destination is a no-op even when the requested
        // range is non-empty; the returned pointer must still be the target.
        for index in 0..12 {
            overlap_ptr.add(index).write_volatile((index + 0x20) as u8);
        }
        let same_target = overlap_ptr.add(4);
        let same_stack_before = current_stack_pointer();
        let same_result = memmove(
            same_target.cast::<c_void>(),
            same_target.cast::<c_void>(),
            4,
        );
        if same_result != same_target.cast::<c_void>()
            || current_stack_pointer() != same_stack_before
            || !direction_flag_is_clear()
            || overlap_ptr.add(3).read_volatile() != 0x23
            || overlap_ptr.add(4).read_volatile() != 0x24
            || overlap_ptr.add(7).read_volatile() != 0x27
            || overlap_ptr.add(8).read_volatile() != 0x28
        {
            return false;
        }

        // Adjacent, non-overlapping ranges must use the forward path even
        // when the destination address is above the source address.
        for index in 0..12 {
            overlap_ptr.add(index).write_volatile(index as u8);
        }
        let adjacent_high_target = overlap_ptr.add(8);
        let adjacent_high_stack_before = current_stack_pointer();
        let adjacent_high_result = memmove(
            adjacent_high_target.cast::<c_void>(),
            overlap_ptr.cast::<c_void>(),
            4,
        );
        if adjacent_high_result != adjacent_high_target.cast::<c_void>()
            || current_stack_pointer() != adjacent_high_stack_before
            || !direction_flag_is_clear()
            || overlap_ptr.add(8).read_volatile() != 0
            || overlap_ptr.add(9).read_volatile() != 1
            || overlap_ptr.add(10).read_volatile() != 2
            || overlap_ptr.add(11).read_volatile() != 3
        {
            return false;
        }

        // The opposite adjacent layout (destination below source) is also
        // non-overlapping and must preserve the four source bytes.
        for index in 0..12 {
            overlap_ptr.add(index).write_volatile(index as u8);
        }
        let adjacent_low_stack_before = current_stack_pointer();
        let adjacent_low_result = memmove(
            overlap_ptr.cast::<c_void>(),
            overlap_ptr.add(4).cast::<c_void>(),
            4,
        );
        if adjacent_low_result != overlap_ptr.cast::<c_void>()
            || current_stack_pointer() != adjacent_low_stack_before
            || !direction_flag_is_clear()
            || overlap_ptr.read_volatile() != 4
            || overlap_ptr.add(1).read_volatile() != 5
            || overlap_ptr.add(2).read_volatile() != 6
            || overlap_ptr.add(3).read_volatile() != 7
        {
            return false;
        }

        // Differentially validate every valid source offset, destination
        // offset, and length in this 12-byte buffer. The reference path first
        // snapshots the source bytes, so it models memmove semantics even
        // when the two ranges overlap in either direction.
        let mut expected = [0u8; 12];
        let mut snapshot = [0u8; 12];
        let mut source_offset = 0usize;
        while source_offset <= 12 {
            let mut destination_offset = 0usize;
            while destination_offset <= 12 {
                let mut length = 0usize;
                while length <= 12 {
                    if source_offset + length <= 12
                        && destination_offset + length <= 12
                    {
                        for index in 0..12 {
                            let value = (index as u8).wrapping_mul(17).wrapping_add(3);
                            overlap_ptr.add(index).write_volatile(value);
                            expected[index] = value;
                        }
                        for index in 0..length {
                            snapshot[index] = overlap_ptr
                                .add(source_offset + index)
                                .read_volatile();
                        }
                        for index in 0..length {
                            expected[destination_offset + index] = snapshot[index];
                        }
                        let target = overlap_ptr.add(destination_offset);
                        let stack_before = current_stack_pointer();
                        let result = memmove(
                            target.cast::<c_void>(),
                            overlap_ptr.add(source_offset).cast::<c_void>(),
                            length,
                        );
                        if result != target.cast::<c_void>()
                            || current_stack_pointer() != stack_before
                            || !direction_flag_is_clear()
                        {
                            return false;
                        }
                        for index in 0..12 {
                            if overlap_ptr.add(index).read_volatile() != expected[index] {
                                return false;
                            }
                        }
                    }
                    length += 1;
                }
                destination_offset += 1;
            }
            source_offset += 1;
        }

        // Exhaust memcpy across every valid disjoint source/destination range pair.
        // Independent buffers make overlap impossible by construction; the oracle
        // verifies exact bytes, untouched destination guards, and source stability.
        let mut copy_source_matrix = MaybeUninit::<[u8; 12]>::uninit();
        let mut copy_destination_matrix = MaybeUninit::<[u8; 12]>::uninit();
        let copy_source_matrix_ptr = copy_source_matrix.as_mut_ptr().cast::<u8>();
        let copy_destination_matrix_ptr = copy_destination_matrix.as_mut_ptr().cast::<u8>();
        for source_offset in 0usize..=12 {
            for destination_offset in 0usize..=12 {
                let max_length = core::cmp::min(12 - source_offset, 12 - destination_offset);
                for length in 0usize..=max_length {
                    for index in 0..12 {
                        let value = (index as u8).wrapping_mul(29).wrapping_add(7);
                        copy_source_matrix_ptr.add(index).write_volatile(value);
                        copy_destination_matrix_ptr.add(index).write_volatile(0xD6);
                    }
                    let source = copy_source_matrix_ptr.add(source_offset);
                    let target = copy_destination_matrix_ptr.add(destination_offset);
                    let stack_before = current_stack_pointer();
                    let result = memcpy(target.cast::<c_void>(), source.cast::<c_void>(), length);
                    if result != target.cast::<c_void>()
                        || current_stack_pointer() != stack_before
                        || !direction_flag_is_clear()
                    {
                        return false;
                    }
                    for index in 0..12 {
                        let source_expected = (index as u8).wrapping_mul(29).wrapping_add(7);
                        if copy_source_matrix_ptr.add(index).read_volatile() != source_expected {
                            return false;
                        }
                        let copied = index >= destination_offset
                            && index < destination_offset + length;
                        let expected = if copied {
                            ((source_offset + index - destination_offset) as u8)

                                .wrapping_mul(29).wrapping_add(7)
                        } else {
                            0xD6
                        };
                        if copy_destination_matrix_ptr.add(index).read_volatile() != expected {
                            return false;
                        }
                    }
                }
            }
        }

        // Zero-length fast paths must preserve the target, stack, and ABI DF.
        let empty_target = destination_ptr.add(1);
        let empty_copy_stack_before = current_stack_pointer();
        let copy_empty = memcpy(
            empty_target.cast::<c_void>(),
            source_ptr.cast::<c_void>(),
            0,
        );
        if copy_empty != empty_target.cast::<c_void>()
            || current_stack_pointer() != empty_copy_stack_before
            || !direction_flag_is_clear()
        {
            return false;
        }

        let empty_fill_stack_before = current_stack_pointer();
        let fill_empty = memset(empty_target.cast::<c_void>(), 0x55, 0);
        if fill_empty != empty_target.cast::<c_void>()
            || current_stack_pointer() != empty_fill_stack_before
            || !direction_flag_is_clear()
        {
            return false;
        }

        let empty_move_stack_before = current_stack_pointer();
        let move_empty = memmove(
            empty_target.cast::<c_void>(),
            source_ptr.cast::<c_void>(),
            0,
        );
        move_empty == empty_target.cast::<c_void>()
            && current_stack_pointer() == empty_move_stack_before
            && direction_flag_is_clear()
            && destination_ptr.add(1).read_volatile() == 0xA5
    }
}
