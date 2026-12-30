use std::{env, path::PathBuf, process::Command};

fn run(command: &mut Command, label: &str) {
    let status = command
        .status()
        .unwrap_or_else(|error| panic!("failed to start {label}: {error}"));
    if !status.success() {
        panic!("{label} failed with status {status}");
    }
}

fn main() {
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("missing manifest dir"));
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("missing OUT_DIR"));
    let object = out.join("lionos_boot.o");
    let archive = out.join("liblionos_boot.a");

    let mut nasm = Command::new("nasm");
    nasm.arg("-f")
        .arg("elf32")
        .arg(manifest.join("boot/boot.asm"))
        .arg("-o")
        .arg(&object);
    run(&mut nasm, "NASM Multiboot2 entry assembly");

    let mut ar = Command::new("ar");
    ar.arg("crs").arg(&archive).arg(&object);
    run(&mut ar, "boot archive creation");

    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=lionos_boot");
    println!("cargo:rerun-if-changed=boot/boot.asm");
    println!("cargo:rerun-if-changed=linker.ld");
}
