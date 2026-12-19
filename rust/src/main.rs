#![no_std]
#![no_main]

use core::arch::asm;
use core::panic::PanicInfo;

const MULTIBOOT2_BOOT_MAGIC: u32 = 0x36D7_6289;
const SERIAL_COM1: u16 = 0x3F8;

unsafe fn outb(port: u16, value: u8) {
    asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags));
}

unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    asm!("in al, dx", in("dx") port, out("al") value, options(nomem, nostack, preserves_flags));
    value
}

fn serial_init() {
    unsafe {
        outb(SERIAL_COM1 + 1, 0x00);
        outb(SERIAL_COM1 + 3, 0x80);
        outb(SERIAL_COM1, 0x01);
        outb(SERIAL_COM1 + 1, 0x00);
        outb(SERIAL_COM1 + 3, 0x03);
        outb(SERIAL_COM1 + 2, 0xC7);
        outb(SERIAL_COM1 + 4, 0x0B);
    }
}

fn serial_byte(byte: u8) {
    for _ in 0..100_000 {
        let ready = unsafe { inb(SERIAL_COM1 + 5) & 0x20 != 0 };
        if ready {
            unsafe { outb(SERIAL_COM1, byte) };
            return;
        }
        unsafe { asm!("pause", options(nomem, nostack, preserves_flags)) };
    }
}

fn serial_write(message: &str) {
    for byte in message.bytes() {
        if byte == b'\n' {
            serial_byte(b'\r');
        }
        serial_byte(byte);
    }
}

#[no_mangle]
pub extern "C" fn rust_kernel_main(boot_magic: u32, boot_info: u32) -> ! {
    serial_init();
    serial_write("\nLionOS Rust kernel: stage-1 entry\n");

    if boot_magic != MULTIBOOT2_BOOT_MAGIC {
        serial_write("[FAIL] Invalid Multiboot2 boot magic\n");
    } else if boot_info == 0 || (boot_info & 7) != 0 {
        serial_write("[FAIL] Invalid Multiboot2 information pointer\n");
    } else {
        serial_write("[ OK ] Multiboot2 entry verified\n");
        serial_write("[ OK ] Rust no_std kernel reached its first boot milestone\n");
    }

    loop {
        unsafe { asm!("cli; hlt", options(nomem, nostack)) };
    }
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    serial_write("[PANIC] Rust kernel panic\n");
    loop {
        unsafe { asm!("cli; hlt", options(nomem, nostack)) };
    }
}
