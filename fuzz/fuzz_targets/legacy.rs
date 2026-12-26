// SPDX-License-Identifier: MPL-2.0
#![no_main]
use libfuzzer_sys::fuzz_target;
#[path = "../../nosos-core/tests/support/legacy.rs"]
mod fixture;

fuzz_target!(|bytes: &[u8]| {
    // Mutate a valid container to reach the FIB, pieces, FKPs and miniFAT
    // even when the fuzzer has no .doc corpus.
    let mut doc = fixture::sample();
    for change in bytes.as_chunks::<3>().0.iter().take(1024) {
        let index = u16::from_le_bytes([change[0], change[1]]) as usize % doc.len();
        doc[index] ^= change[2];
    }
    if let Ok(model) = nosos_core::parse(&doc) {
        if let Ok(saved) = nosos_core::write::write_docx(&model) {
            assert!(nosos_core::parse(&saved).is_ok());
        }
    }
});
