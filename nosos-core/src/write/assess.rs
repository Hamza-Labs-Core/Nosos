// SPDX-License-Identifier: MPL-2.0
//! What a save would do to a document, before anything is written. It asks what
//! the writers ask, so that both give the same reasons.
use super::{docx_issues, objects, odt, without_pages};
use crate::rtf::{rtf_losses, RtfLoss};
use crate::{flat, Document, DocumentFormat};

/// How a file is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveRoute {
    /// The file the document came in is changed where the document was, and
    /// keeps all else that is in it.
    Patch,
    /// A new file of the format the document has.
    Rebuild,
    /// A new file of another format.
    Convert,
}
/// Something in a document that a new file could not keep, so that no file is
/// written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SaveIssue {
    /// Part of the document was not read.
    Truncated,
    TrackedChanges,
    CommentsAndNotes,
    Links,
    Equations,
    /// Objects that are not drawn, and that the new file cannot have.
    UndrawnObjects,
    Pictures,
}
/// What a save would do.
#[derive(Clone, Debug, PartialEq)]
pub struct SaveAssessment {
    pub route: SaveRoute,
    /// What stops the save, in the order the writer finds it.
    pub issues: Vec<SaveIssue>,
    /// How many undrawn objects the file gets.
    pub preserved_objects: usize,
    /// What Rich Text leaves out, for the user to agree to.
    pub rtf_losses: Vec<RtfLoss>,
    refusal: Option<&'static str>,
}
impl SaveAssessment {
    /// The error the writer would give, if the save cannot be done.
    pub fn refusal(&self) -> Option<&'static str> {
        self.refusal
    }
}

/// Find out what a save as `format` would do. Nothing is written. A writer can
/// still refuse what only shows as it writes, such as a file that is too large.
pub fn assess_save(doc: &Document, format: DocumentFormat) -> SaveAssessment {
    let word = format == DocumentFormat::Word;
    let open = format.is_open_document();
    let one_file = format == DocumentFormat::FlatOpenDocument;
    // A flat file is always made anew, out of a package that can be patched.
    let package = open.then(|| odt::prepared_patch(doc)).flatten();
    let patched = (word && doc.origin.is_some()) || package.is_some();
    let route = if patched && !one_file {
        SaveRoute::Patch
    } else if format == doc.format || (open && doc.format.is_open_document()) {
        SaveRoute::Rebuild
    } else {
        SaveRoute::Convert
    };
    let mut found = vec![];
    if doc.incomplete() {
        let reason = if format.is_text() {
            "refusing to export truncated document"
        } else {
            "refusing to serialize truncated document"
        };
        found.push((SaveIssue::Truncated, reason))
    }
    if word && !patched {
        let settled = crate::patch::pages::without_empty(doc);
        let doc = settled.as_ref().unwrap_or(doc);
        let text = without_pages(doc);
        found.extend(docx_issues(text.as_ref().unwrap_or(doc)))
    } else if open && !patched {
        found.extend(odt::issues(doc))
    }
    let kept = if word || open {
        objects::kept(doc, word)
    } else {
        None
    };
    let kept = kept.unwrap_or(0);
    let known = found.iter().any(|(i, _)| *i == SaveIssue::UndrawnObjects);
    if one_file && !known {
        // One XML file has no room for the parts of an object.
        let fits = match &package {
            Some((parts, content)) => flat::embeds_cleanly(parts, Some(content)),
            None => kept == 0,
        };
        if !fits {
            found.push((SaveIssue::UndrawnObjects, odt::OBJECTS))
        }
    }
    SaveAssessment {
        route,
        refusal: found.first().map(|(_, reason)| *reason),
        issues: found.into_iter().map(|(issue, _)| issue).collect(),
        preserved_objects: kept,
        rtf_losses: if format == DocumentFormat::RichText {
            rtf_losses(doc)
        } else {
            vec![]
        },
    }
}
