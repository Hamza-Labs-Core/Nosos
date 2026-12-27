// SPDX-License-Identifier: MPL-2.0
//! A package is data, never a program. Only the caller chooses a destination.
use crate::package::unpack;
use crate::{Document, Result};
use std::{
    io::{Cursor, Read},
    sync::Arc,
};

pub struct EmbeddedFile {
    pub name: String,
    bytes: Arc<[u8]>,
}

impl Document {
    /// Enumerate package entries without opening any compound streams. Even a
    /// broken preview or relationship should not prevent recovery of the file.
    pub fn embedded_files(&self) -> Result<Vec<EmbeddedFile>> {
        let Some(origin) = &self.origin else {
            return Ok(vec![]);
        };
        Ok(unpack(&origin.0)?
            .into_iter()
            .filter(|(path, _)| {
                path.to_ascii_lowercase().starts_with("word/embeddings/")
                    && !path.ends_with('/')
                    && !path.ends_with(".rels")
            })
            .map(|(path, bytes)| EmbeddedFile {
                name: path.rsplit('/').next().unwrap_or_default().to_owned(),
                bytes,
            })
            .collect())
    }
}

fn size(data: &mut &[u8]) -> Option<usize> {
    let (value, rest) = data.split_at_checked(4)?;
    *data = rest;
    Some(u32::from_le_bytes(value.try_into().ok()?) as usize)
}

fn skip_string(data: &mut &[u8]) -> Option<()> {
    let end = data.iter().position(|b| *b == 0)?;
    *data = &data[end + 1..];
    Some(())
}

/// NativeDataSize, package flags, two NUL-terminated names, two WORDs,
/// a length-prefixed temporary path, and the payload. Ignore every path.
fn native(mut data: &[u8]) -> Option<&[u8]> {
    let len = size(&mut data)?;
    data = data.get(..len)?;
    if !data.starts_with(&[2, 0]) {
        return Some(data);
    }
    data = data.get(2..)?;
    skip_string(&mut data)?;
    skip_string(&mut data)?;
    data = data.get(4..)?;
    let name_len = size(&mut data)?;
    data = data.get(name_len..)?;
    let len = size(&mut data)?;
    data.get(..len)
}

impl EmbeddedFile {
    /// Call only after the person saving this file accepts the warning.
    pub fn payload(&self) -> Result<Vec<u8>> {
        if !crate::is_compound_file(&self.bytes) {
            return Ok(self.bytes.to_vec());
        }
        let mut file = cfb::CompoundFile::open(Cursor::new(&self.bytes[..]))
            .map_err(|_| "invalid embedded file")?;
        for key in ["/\u{1}Ole10Native", "/Package", "/CONTENTS"] {
            if !file.is_stream(key) {
                continue;
            }
            let stream = file.open_stream(key).map_err(|_| "invalid embedded file")?;
            let mut data = vec![];
            stream
                .take(self.bytes.len() as u64 + 1)
                .read_to_end(&mut data)
                .map_err(|_| "invalid embedded file")?;
            if data.len() > self.bytes.len() {
                return Err("entry limit");
            }
            tracing::info!(stream = key, bytes = data.len(), "Read embedded package");
            if key.ends_with("Ole10Native") {
                return native(&data)
                    .map(<[u8]>::to_vec)
                    .ok_or("invalid embedded file");
            }
            return Ok(data);
        }
        // A native legacy Office file (Workbook, WordDocument, ...) needs
        // its whole compound container, including its companion streams.
        Ok(self.bytes.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn compound(key: &str, data: &[u8]) -> EmbeddedFile {
        use std::io::Write;
        let mut f = cfb::CompoundFile::create(Cursor::new(vec![])).unwrap();
        f.create_stream(key).unwrap().write_all(data).unwrap();
        EmbeddedFile {
            name: "item.bin".into(),
            bytes: f.into_inner().into_inner().into(),
        }
    }
    #[test]
    fn extracts_compound_streams_without_using_embedded_paths() {
        let pdf = b"%PDF-x";
        for key in ["/Package", "/CONTENTS"] {
            assert_eq!(compound(key, pdf).payload().unwrap(), pdf)
        }
        let mut native =
            b"\x02\0label\0..\\unsafe\0\0\0\x03\0\x02\0\0\0x\0\x06\0\0\0%PDF-x".to_vec();
        native.splice(..0, (native.len() as u32).to_le_bytes());
        assert_eq!(
            compound("/\u{1}Ole10Native", &native).payload().unwrap(),
            pdf
        );
        native.pop();
        assert!(compound("/\u{1}Ole10Native", &native).payload().is_err());
        assert_eq!(
            EmbeddedFile {
                name: "x.pdf".into(),
                bytes: pdf.as_slice().into()
            }
            .payload()
            .unwrap(),
            pdf
        );
    }
}
