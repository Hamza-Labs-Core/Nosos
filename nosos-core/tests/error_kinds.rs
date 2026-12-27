// SPDX-License-Identifier: MPL-2.0
//! Every error phrase the engine can return has a class, and only one.

use nosos_core::{error_kind, ErrorKind, ERROR_KINDS};
use std::collections::BTreeSet;
use std::path::Path;

/// String literals in error position: `Err("...")`, `ok_or("...")` and
/// `map_err(|_| "...")`, also when the literal is on the next line or comes with
/// the error of the system: `Err(("...", error))`.
fn phrases(source: &str, found: &mut BTreeSet<String>) {
    for opener in ["Err(", "ok_or(", "map_err(|"] {
        let mut rest = source;
        while let Some(at) = rest.find(opener) {
            rest = &rest[at + opener.len()..];
            let mut tail = rest;
            if opener.ends_with('|') {
                // Skip the closure's parameter.
                let Some(bar) = tail.find('|') else { continue };
                tail = &tail[bar + 1..];
            }
            let tail = tail.trim_start().trim_start_matches('(').trim_start();
            let Some(literal) = tail.strip_prefix('"') else {
                continue;
            };
            if let Some(end) = literal.find('"') {
                found.insert(literal[..end].to_owned());
            }
        }
    }
}

fn scan(dir: &Path, found: &mut BTreeSet<String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            scan(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            phrases(&std::fs::read_to_string(&path).unwrap(), found);
        }
    }
}

#[test]
fn every_error_phrase_has_exactly_one_class() {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut found = BTreeSet::new();
    for member in ["nosos-core", "nosos-text", "nosos-render"] {
        scan(&workspace.join(member).join("src"), &mut found);
    }
    assert!(
        found.len() > 50,
        "the scan found too few phrases: {found:?}"
    );

    let listed: BTreeSet<&str> = ERROR_KINDS.iter().map(|(phrase, _)| *phrase).collect();
    assert_eq!(listed.len(), ERROR_KINDS.len(), "a phrase is listed twice");
    let unlisted: Vec<&String> = found
        .iter()
        .filter(|phrase| !listed.contains(phrase.as_str()))
        .collect();
    assert!(unlisted.is_empty(), "errors without a class: {unlisted:?}");
    let stale: Vec<&&str> = listed
        .iter()
        .filter(|phrase| !found.contains(**phrase))
        .collect();
    assert!(
        stale.is_empty(),
        "classes for errors that are gone: {stale:?}"
    );
}

#[test]
fn classes_follow_what_went_wrong() {
    assert_eq!(
        error_kind("invalid legacy Word document"),
        ErrorKind::Corrupt
    );
    assert_eq!(error_kind("legacy Word document limit"), ErrorKind::Limit);
    assert_eq!(
        error_kind("encrypted legacy Word document"),
        ErrorKind::Unsupported
    );
    assert_eq!(error_kind("XML limit"), ErrorKind::Limit);
    assert_eq!(error_kind("expanded size limit"), ErrorKind::Limit);
    assert_eq!(
        error_kind("paragraph text exceeds 128 KiB layout limit"),
        ErrorKind::Limit
    );
    assert_eq!(error_kind("invalid zip"), ErrorKind::Corrupt);
    assert_eq!(error_kind("invalid RTF"), ErrorKind::Corrupt);
    assert_eq!(error_kind("invalid XML"), ErrorKind::Corrupt);
    assert_eq!(error_kind("DTD disabled"), ErrorKind::Unsupported);
    assert_eq!(error_kind("wrong root"), ErrorKind::Unsupported);
    assert_eq!(error_kind("invalid form control"), ErrorKind::Unsupported);
    assert_eq!(
        error_kind("unsupported document design"),
        ErrorKind::Unsupported
    );
    assert_eq!(
        error_kind("position is not inside a paragraph"),
        ErrorKind::Other
    );
    assert_eq!(error_kind("styles require DOCX"), ErrorKind::Unsupported);
    for phrase in [
        "invalid style settings",
        "style inheritance cycle",
        "style name already exists",
        "style would change document text",
    ] {
        assert_eq!(error_kind(phrase), ErrorKind::Other, "{phrase}");
    }
    // Not an engine phrase at all.
    assert_eq!(error_kind("limit"), ErrorKind::Other);
    // No budget error is classed as anything but a limit.
    for (phrase, kind) in ERROR_KINDS {
        let budget = phrase.contains("limit") || phrase.contains("exceeds");
        assert_eq!(budget, *kind == ErrorKind::Limit, "{phrase}");
    }
}

#[test]
fn a_hostile_part_is_refused_as_a_limit() {
    use nosos_core::parse;
    use std::io::Write;
    let package = |document: &str| {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
        zip.start_file(
            "word/document.xml",
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored),
        )
        .unwrap();
        zip.write_all(document.as_bytes()).unwrap();
        zip.finish().unwrap().into_inner()
    };
    let namespace = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let attributes: String = (0..10_000).map(|n| format!(" a{n}=\"1\"")).collect();
    let wide = format!("<w:document xmlns:w=\"{namespace}\"><w:body{attributes}/></w:document>");
    let deep = format!(
        "<w:document xmlns:w=\"{namespace}\"><w:body>{}{}</w:body></w:document>",
        "<w:p>".repeat(100),
        "</w:p>".repeat(100)
    );
    for document in [wide, deep] {
        let Err(error) = parse(&package(&document)) else {
            panic!("a hostile part was read");
        };
        assert_eq!(error_kind(error), ErrorKind::Limit, "{error}");
    }
}
