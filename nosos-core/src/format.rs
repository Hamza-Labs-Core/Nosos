// SPDX-License-Identifier: MPL-2.0
//! The file format a document came from, or is saved in. A save keeps it: a
//! Markdown or OpenDocument file never turns into a Word file by itself.
use crate::{
    edit::{EditSession, MAX_DOC_BYTES},
    is_arabic,
    write::{export_text, ExportFormat},
    Block, Document, Format, Origin, Paragraph, Result, Run,
};
use std::sync::Arc;

/// The formats a document can be opened from and saved in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DocumentFormat {
    /// `.docx` and its relatives.
    #[default]
    Word,
    /// `.odt`
    OpenDocument,
    /// `.ott`
    OpenDocumentTemplate,
    /// `.fodt`, one XML file in place of a package.
    FlatOpenDocument,
    /// `.rtf`
    RichText,
    /// `.md`
    Markdown,
    /// `.txt`
    PlainText,
}

impl DocumentFormat {
    /// The format of files with this extension, in any case.
    pub fn from_extension(extension: &str) -> Option<Self> {
        Some(match extension.to_ascii_lowercase().as_str() {
            "docx" => Self::Word,
            "odt" => Self::OpenDocument,
            "ott" => Self::OpenDocumentTemplate,
            "fodt" => Self::FlatOpenDocument,
            "rtf" => Self::RichText,
            "md" | "markdown" => Self::Markdown,
            "txt" => Self::PlainText,
            _ => return None,
        })
    }

    /// The usual extension, without the dot.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Word => "docx",
            Self::OpenDocument => "odt",
            Self::OpenDocumentTemplate => "ott",
            Self::FlatOpenDocument => "fodt",
            Self::RichText => "rtf",
            Self::Markdown => "md",
            Self::PlainText => "txt",
        }
    }

    /// Whether files of this format hold text and no layout.
    pub fn is_text(self) -> bool {
        matches!(self, Self::Markdown | Self::PlainText)
    }

    /// Whether it is one of the OpenDocument family.
    pub fn is_open_document(self) -> bool {
        matches!(
            self,
            Self::OpenDocument | Self::OpenDocumentTemplate | Self::FlatOpenDocument
        )
    }
}

/// What a text file says beside its text, so that a save keeps it.
#[derive(Clone, Debug, Default)]
pub struct TextFile {
    /// Lines end as on Windows.
    pub(crate) crlf: bool,
    /// The file starts with a byte order mark.
    pub(crate) bom: bool,
    /// The file as it was read. Markdown that was not edited is written the
    /// way its author wrote it.
    pub(crate) source: Option<Origin>,
}

impl TextFile {
    /// Text with `\n` line ends as this file has it.
    pub(crate) fn encode(&self, text: &str) -> Vec<u8> {
        let mut out = String::with_capacity(text.len() + 3);
        if self.bom {
            out.push('\u{feff}')
        }
        if self.crlf {
            out.push_str(&text.replace('\n', "\r\n"))
        } else {
            out.push_str(text)
        }
        out.into_bytes()
    }
}

/// The text of a file, with `\n` line ends and without its byte order mark,
/// and what else the file says.
pub(crate) fn decode(bytes: &[u8]) -> Result<(String, TextFile)> {
    if bytes.len() > crate::package::INPUT {
        return Err("expanded size limit");
    }
    let wide = |read: fn([u8; 2]) -> u16| {
        if !bytes.len().is_multiple_of(2) {
            return Err("invalid text file");
        }
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| read(*b))
            .collect();
        String::from_utf16(&units).map_err(|_| "invalid text file")
    };
    let (text, bom) = if bytes.starts_with(&[0xff, 0xfe]) {
        (wide(u16::from_le_bytes)?, true)
    } else if bytes.starts_with(&[0xfe, 0xff]) {
        (wide(u16::from_be_bytes)?, true)
    } else {
        let text = std::str::from_utf8(bytes).map_err(|_| "invalid text file")?;
        let own = text.strip_prefix('\u{feff}');
        (own.unwrap_or(text).to_owned(), own.is_some())
    };
    let known = |c: char| !c.is_control() || matches!(c, '\r' | '\n' | '\t' | '\u{c}');
    if !text.chars().all(known) {
        return Err("invalid text file");
    }
    let crlf = text.contains("\r\n");
    let text = if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text
    };
    let file = TextFile {
        crlf,
        bom,
        source: None,
    };
    Ok((text, file))
}

/// The direction of the first letter that has one.
pub(crate) fn direction(text: &str) -> Option<bool> {
    text.chars().find(|c| c.is_alphabetic()).map(is_rtl)
}

/// Whether a letter belongs to a script that is written from the right.
pub(crate) fn is_rtl(c: char) -> bool {
    is_arabic(c) || matches!(c, '\u{590}'..='\u{5ff}' | '\u{fb1d}'..='\u{fb4f}')
}

/// Read a plain text file. Each line is a paragraph, in the direction of its
/// first letter.
pub fn parse_text(bytes: &[u8]) -> Result<Document> {
    let (text, file) = decode(bytes)?;
    if text.len() > MAX_DOC_BYTES {
        return Err("document text exceeds size limit");
    }
    let mut rtl = direction(&text).unwrap_or_default();
    let mut doc = EditSession::new_blank(rtl).into_document();
    doc.format = DocumentFormat::PlainText;
    doc.text_file = Some(Arc::new(file));
    doc.blocks.clear();
    for line in text.split('\n') {
        if doc.blocks.len() >= crate::edit::MAX_BLOCKS {
            return Err("document block limit exceeded");
        }
        if line.len() > crate::edit::MAX_PARAGRAPH_BYTES {
            return Err("paragraph text exceeds 128 KiB layout limit");
        }
        // A line of signs alone goes with the line before it.
        rtl = direction(line).unwrap_or(rtl);
        let format = Format {
            spacing: [None, Some(0.), Some(-1.)],
            bidi: Some(rtl),
            rtl,
            ..Default::default()
        };
        let runs = if line.is_empty() {
            vec![]
        } else {
            vec![Run {
                text: line.into(),
                format: format.clone(),
                picture: None,
            }]
        };
        doc.blocks
            .push(Block::Paragraph(Box::new(Paragraph { format, runs })))
    }
    tracing::info!(blocks = doc.blocks.len(), "read a plain text file");
    Ok(doc)
}

/// The text of a document alone, with the line ends of the file it is from.
pub fn write_text(doc: &Document) -> Result<Vec<u8>> {
    let text = export_text(doc, ExportFormat::PlainText)?;
    // Marks that stand for objects mean nothing in a text file.
    let mut text = text.replace('\u{fffc}', "");
    if doc.text_file.is_none() && !text.is_empty() && !text.ends_with('\n') {
        text.push('\n')
    }
    tracing::info!(blocks = doc.blocks.len(), "wrote plain text");
    let own = doc.text_file.as_deref().cloned().unwrap_or_default();
    Ok(own.encode(&text))
}

/// Read a file by what it holds, and by its extension where the content does
/// not say: text files have no mark of their own.
pub fn parse_as(bytes: &[u8], extension: &str) -> Result<Document> {
    let known = crate::is_compound_file(bytes)
        || bytes.starts_with(b"{\\rtf")
        || bytes.starts_with(b"PK\x03\x04");
    let format = DocumentFormat::from_extension(extension);
    match format {
        Some(DocumentFormat::Markdown) if !known => crate::parse_markdown(bytes),
        Some(DocumentFormat::PlainText) if !known => parse_text(bytes),
        Some(DocumentFormat::FlatOpenDocument) if !known => crate::flat::read(bytes),
        _ => crate::parse(bytes),
    }
    .inspect_err(|error| tracing::warn!(?format, error, "a file could not be read"))
}
