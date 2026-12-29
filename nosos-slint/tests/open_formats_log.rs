// SPDX-License-Identifier: MPL-2.0
//! Opening and saving the open formats is in the log, without the names and
//! the text of the files. Alone in its program: there is one log for all of it.
use nosos_slint::nosos_core::{
    parse_as,
    write::{write_as, write_docx},
    DocumentFormat,
};

#[test]
fn reads_and_writes_are_logged_without_what_is_in_them() {
    let folder = std::env::temp_dir().join(format!("nosos-formats-log-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    nosos_slint::start_logging(&folder);
    let doc = parse_as(
        "# canary\n\nنص [canary](https://canary.example)\n".as_bytes(),
        "md",
    );
    let doc = doc.unwrap();
    for ext in ["odt", "ott", "fodt", "md", "txt"] {
        let bytes = write_as(&doc, DocumentFormat::from_extension(ext).unwrap()).unwrap();
        assert!(parse_as(&bytes, ext).is_ok(), "{ext}");
    }
    assert!(write_docx(&doc).is_ok());
    assert!(parse_as(b"<office:document canary", "fodt").is_err());
    let log = std::fs::read_to_string(folder.join("nosos.log")).unwrap();
    for module in [
        "INFO nosos_core::markdown:",
        "INFO nosos_core::markdown::write:",
        "INFO nosos_core::format:",
        "INFO nosos_core::flat:",
        "INFO nosos_core::write::odt:",
        "WARN nosos_core::format:",
    ] {
        assert!(log.contains(module), "{module} is not in\n{log}");
    }
    for told in ["canary", "نص", "nosos-formats-log"] {
        assert!(!log.contains(told), "{log}");
    }
    std::fs::remove_dir_all(folder).unwrap();
}
