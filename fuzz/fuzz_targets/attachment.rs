// SPDX-License-Identifier: MPL-2.0
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    if let Ok(doc) = nosos_core::parse(bytes) {
        if let Ok(pages) = nosos_core::layout(&doc) {
            for page in pages.iter().take(2) {
                let stop = std::sync::atomic::AtomicBool::new(false);
                let _ = nosos_render::render_checked(page, 0.25, &stop);
            }
        }
    }
});
