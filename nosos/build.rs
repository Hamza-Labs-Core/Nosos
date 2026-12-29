// SPDX-License-Identifier: MPL-2.0
//! Gives the main thread on Windows the 8 MiB of stack that it has on Linux
//! and macOS. The linker reserves 1 MiB there, and the code that Slint
//! generates for the window needs more than that in a debug build. Only
//! addresses are reserved: memory is used as the stack grows.
const STACK: u32 = 8 * 1024 * 1024;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    // Of the system it is built for, not the one it is built on.
    let target = |name: &str| std::env::var(name).unwrap_or_default();
    if target("CARGO_CFG_TARGET_OS") != "windows" {
        return;
    }
    // For the tests of this package too: some open the window themselves.
    if target("CARGO_CFG_TARGET_ENV") == "msvc" {
        println!("cargo::rustc-link-arg=/STACK:{STACK}");
    } else {
        println!("cargo::rustc-link-arg=-Wl,--stack,{STACK}");
    }
}
