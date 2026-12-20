// SPDX-License-Identifier: MPL-2.0
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    if let Ok(doc) = nosos_core::parse(bytes) {
        // An edit either saves as a file that opens again, or is refused.
        let mut edit = nosos_core::edit::EditSession::from_document(doc.clone());
        if edit
            .insert_text(Default::default(), "x", None, false)
            .is_ok()
        {
            if let Ok(saved) = nosos_core::write::write_docx(edit.document()) {
                assert!(nosos_core::parse(&saved).is_ok());
            }
        }
        if let Ok(pages) = nosos_core::layout(&doc) {
            for page in pages.iter().take(2) {
                let stop = std::sync::atomic::AtomicBool::new(false);
                let _ = nosos_render::render_checked(page, 0.25, &stop);
            }
        }
    }
});
