// SPDX-License-Identifier: MPL-2.0
//! The class of an engine error.
//!
//! Errors of this workspace are fixed phrases (`&'static str`). A caller that must
//! react to one, such as a host that reports "too large" differently from "damaged",
//! asks for its [`ErrorKind`] here and never reads the phrase itself. Every phrase the
//! reader, the editor, the writer, layout and the renderer can return is listed in
//! [`ERROR_KINDS`]; a test fails when one is added without a class.

/// What went wrong, as a class a caller can act on.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum ErrorKind {
    /// The input or the result is larger than a fixed budget allows.
    Limit,
    /// The input is damaged or malformed.
    Corrupt,
    /// The input is well formed, but not something this engine reads or writes.
    Unsupported,
    /// Anything else: a request that does not fit the document, a cancelled or
    /// refused operation, or a failure of the file system.
    Other,
}

/// Every error phrase of the engine with its class.
pub const ERROR_KINDS: &[(&str, ErrorKind)] = &[
    ("invalid embedded file", ErrorKind::Corrupt),
    ("invalid text file", ErrorKind::Corrupt),
    ("comparison requires Word documents", ErrorKind::Unsupported),
    ("comparison limit", ErrorKind::Limit),
    ("invalid legacy Word document", ErrorKind::Corrupt),
    ("legacy Word document limit", ErrorKind::Limit),
    ("unsupported compound document", ErrorKind::Unsupported),
    ("unsupported legacy Word version", ErrorKind::Unsupported),
    ("encrypted legacy Word document", ErrorKind::Unsupported),
    ("invalid table formula", ErrorKind::Other),
    ("invalid building block", ErrorKind::Other),
    ("invalid text frame", ErrorKind::Other),
    ("invalid stationery dimensions", ErrorKind::Other),
    ("invalid recipient list", ErrorKind::Corrupt),
    ("mail merge limit", ErrorKind::Limit),
    ("unknown merge field", ErrorKind::Other),
    ("invalid merge template", ErrorKind::Other),
    ("unsupported editing restriction", ErrorKind::Unsupported),
    ("invalid form control", ErrorKind::Unsupported),
    ("invalid content control", ErrorKind::Other),
    (
        "built-in styles cannot be renamed or deleted",
        ErrorKind::Other,
    ),
    ("the content control is locked", ErrorKind::Other),
    (
        "the data of the content control cannot be written",
        ErrorKind::Unsupported,
    ),
    ("the list of this style cannot be copied", ErrorKind::Other),
    ("protected settings require Word", ErrorKind::Unsupported),
    ("invalid document comment", ErrorKind::Other),
    ("invalid reference or equation", ErrorKind::Other),
    ("invalid bibliography", ErrorKind::Other),
    // Limit
    ("XML limit", ErrorKind::Limit),
    ("cell text exceeds 128 KiB layout limit", ErrorKind::Limit),
    ("directory limit", ErrorKind::Limit),
    ("document block limit exceeded", ErrorKind::Limit),
    ("document text exceeds size limit", ErrorKind::Limit),
    ("document work limit", ErrorKind::Limit),
    ("entry limit", ErrorKind::Limit),
    ("expanded size limit", ErrorKind::Limit),
    ("inserted text exceeds size limit", ErrorKind::Limit),
    ("layout limit", ErrorKind::Limit),
    (
        "merged paragraph exceeds 128 KiB layout limit",
        ErrorKind::Limit,
    ),
    ("page limit", ErrorKind::Limit),
    ("paragraph limit", ErrorKind::Limit),
    (
        "paragraph text exceeds 128 KiB layout limit",
        ErrorKind::Limit,
    ),
    ("raster limit", ErrorKind::Limit),
    (
        "serialized XML part exceeds reader 24 MiB limit",
        ErrorKind::Limit,
    ),
    (
        "serialized document.xml exceeds reader 24 MiB part limit",
        ErrorKind::Limit,
    ),
    (
        "serialized document.xml exceeds reader XML node limit",
        ErrorKind::Limit,
    ),
    ("serialized docx exceeds reader budgets", ErrorKind::Limit),
    ("table content limit", ErrorKind::Limit),
    ("table limit", ErrorKind::Limit),
    (
        "the pictures exceed the size limit of a document",
        ErrorKind::Limit,
    ),
    // Corrupt
    ("XML encoding", ErrorKind::Corrupt),
    ("bad central header", ErrorKind::Corrupt),
    ("corrupt entry", ErrorKind::Corrupt),
    ("duplicate entry", ErrorKind::Corrupt),
    ("empty image", ErrorKind::Corrupt),
    ("image dimensions", ErrorKind::Corrupt),
    ("image format", ErrorKind::Corrupt),
    ("invalid RTF", ErrorKind::Corrupt),
    ("invalid XML", ErrorKind::Corrupt),
    ("invalid entry", ErrorKind::Corrupt),
    ("invalid entry name", ErrorKind::Corrupt),
    ("invalid image", ErrorKind::Corrupt),
    ("invalid package size", ErrorKind::Corrupt),
    ("invalid page", ErrorKind::Corrupt),
    ("invalid page geometry", ErrorKind::Corrupt),
    ("invalid section", ErrorKind::Corrupt),
    ("invalid table dimensions", ErrorKind::Corrupt),
    ("invalid zip", ErrorKind::Corrupt),
    ("missing directory", ErrorKind::Corrupt),
    ("missing span", ErrorKind::Corrupt),
    ("offset", ErrorKind::Corrupt),
    ("size mismatch", ErrorKind::Corrupt),
    ("truncated directory", ErrorKind::Corrupt),
    ("unsafe entry", ErrorKind::Corrupt),
    // Unsupported
    ("DTD disabled", ErrorKind::Unsupported),
    ("missing body", ErrorKind::Unsupported),
    ("missing document", ErrorKind::Unsupported),
    (
        "refusing lossy docx save: embedded pictures are not yet serializable",
        ErrorKind::Unsupported,
    ),
    (
        "refusing lossy docx save: headers, footers, notes, or comments are not yet serializable",
        ErrorKind::Unsupported,
    ),
    (
        "refusing lossy docx save: unsupported OpenDocument hyperlink target",
        ErrorKind::Unsupported,
    ),
    (
        "refusing lossy docx save: unsupported OpenDocument objects or hidden text",
        ErrorKind::Unsupported,
    ),
    ("unsupported directory", ErrorKind::Unsupported),
    ("unsupported document design", ErrorKind::Unsupported),
    ("styles require DOCX", ErrorKind::Unsupported),
    ("wrong root", ErrorKind::Unsupported),
    (
        "an object cannot be saved into this file yet",
        ErrorKind::Unsupported,
    ),
    (
        "header, footer, note or comment changes cannot be saved into this file yet",
        ErrorKind::Unsupported,
    ),
    (
        "linked picture cannot be saved into this file yet",
        ErrorKind::Unsupported,
    ),
    (
        "list definition changes cannot be saved into this file yet",
        ErrorKind::Unsupported,
    ),
    (
        "tracked changes cannot be saved into this file yet",
        ErrorKind::Unsupported,
    ),
    (
        "page setup changes cannot be saved into this file yet",
        ErrorKind::Unsupported,
    ),
    (
        "the document uses markup that cannot be edited safely",
        ErrorKind::Unsupported,
    ),
    // Other
    ("adjacent block is not mergeable", ErrorKind::Other),
    ("block index out of bounds", ErrorKind::Other),
    ("cancelled", ErrorKind::Other),
    ("cannot edit truncated document", ErrorKind::Other),
    (
        "destination file already exists (pass --force to overwrite)",
        ErrorKind::Other,
    ),
    ("end position is not inside a paragraph", ErrorKind::Other),
    ("expected table", ErrorKind::Other),
    ("failed to allocate unique temporary file", ErrorKind::Other),
    ("failed to commit saved file", ErrorKind::Other),
    ("failed to create temporary file", ErrorKind::Other),
    ("failed to finish zip archive", ErrorKind::Other),
    ("failed to inspect docx zip entry", ErrorKind::Other),
    ("failed to start zip entry", ErrorKind::Other),
    ("failed to verify docx zip", ErrorKind::Other),
    ("failed to write temporary file", ErrorKind::Other),
    ("failed to write zip entry", ErrorKind::Other),
    ("invalid chapter move", ErrorKind::Other),
    ("invalid selection", ErrorKind::Other),
    ("no fonts registered", ErrorKind::Other),
    ("no previous block to merge with", ErrorKind::Other),
    ("paste as text here", ErrorKind::Other),
    ("paste outside table", ErrorKind::Other),
    ("position is not inside a paragraph", ErrorKind::Other),
    ("previous block is not a paragraph", ErrorKind::Other),
    ("refusing to export truncated document", ErrorKind::Other),
    (
        "refusing to overwrite protected input document",
        ErrorKind::Other,
    ),
    ("refusing to serialize truncated document", ErrorKind::Other),
    ("select a paragraph", ErrorKind::Other),
    ("start position is not inside a paragraph", ErrorKind::Other),
    ("invalid style settings", ErrorKind::Other),
    ("style inheritance cycle", ErrorKind::Other),
    ("style name already exists", ErrorKind::Other),
    ("style would change document text", ErrorKind::Other),
    ("table cell out of bounds", ErrorKind::Other),
    ("target block is not a paragraph", ErrorKind::Other),
    (
        "the cell holds a picture, a note or a comment",
        ErrorKind::Other,
    ),
    (
        "the saved file would not read back as the edited document",
        ErrorKind::Other,
    ),
    (
        "this edit would break a table inside a table cell",
        ErrorKind::Other,
    ),
    (
        "this edit would damage an object in the text",
        ErrorKind::Other,
    ),
    (
        "this edit would delete an object the page does not show",
        ErrorKind::Other,
    ),
    (
        "this edit would split a content control, such as a form field",
        ErrorKind::Other,
    ),
    (
        "this edit would split a field, such as a table of contents",
        ErrorKind::Other,
    ),
    ("select text without crossing a table", ErrorKind::Other),
    ("use one line per cell", ErrorKind::Other),
];

/// The class of an error this workspace returned. A phrase that is not one of the
/// engine's is [`ErrorKind::Other`].
pub fn error_kind(message: &str) -> ErrorKind {
    ERROR_KINDS
        .iter()
        .find(|(phrase, _)| *phrase == message)
        .map_or(ErrorKind::Other, |(_, kind)| *kind)
}
