// SPDX-License-Identifier: MPL-2.0
//! Automation is opaque package data. Never load a script engine or follow a URL.
use super::*;

fn active(path: &str) -> bool {
    let path = path.trim_start_matches('/').to_ascii_lowercase();
    let file = path
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .trim_end_matches(".rels");
    path.starts_with("basic/")
        || path.starts_with("scripts/")
        || path.split('/').any(|p| p == "webextensions")
        || matches!(
            file,
            "vbaproject.bin"
                | "vbadata.xml"
                | "vbaprojectsignature.bin"
                | "vbaprojectsignatureagile.bin"
                | "vbaprojectsignaturev3.bin"
        )
}

impl Document {
    /// Includes OpenDocument Basic libraries and Office web add-ins. These do
    /// not change which extension Word needs for a normal save.
    pub fn has_automation(&self) -> bool {
        self.origin
            .as_ref()
            .or(self.odt_origin.as_ref())
            .is_some_and(|origin| {
                zip::ZipArchive::new(Cursor::new(&origin.0[..]))
                    .is_ok_and(|archive| archive.file_names().flatten().any(|name| active(&name)))
            })
    }
}

fn automation_type(value: &str) -> bool {
    let kind = value.to_ascii_lowercase();
    ["vbaproject", "vbadata", "wordvbadata", "webextension"]
        .iter()
        .any(|s| kind.contains(s))
}

/// Write current edits first. Keep the session attached to its original file.
pub fn without_macros(doc: &Document) -> Result<Vec<u8>> {
    clean(&crate::write::write_docx(doc)?)
}

pub(super) fn clean(bytes: &[u8]) -> Result<Vec<u8>> {
    let parts = unpack(bytes)?;
    let mut changed = BTreeMap::new();
    let mut omitted: HashSet<String> = parts.keys().filter(|key| active(key)).cloned().collect();
    if let Some(data) = parts.get(TYPES) {
        let tree = xml(data)?;
        for n in tree
            .root_element()
            .children()
            .filter(|n| name(*n) == "Override")
        {
            if automation_type(attribute(n, "ContentType")) {
                let path = attribute(n, "PartName").trim_start_matches('/');
                omitted.insert(path.to_owned());
                omitted.insert(part_rels(path));
            }
        }
    }
    for (key, data) in &parts {
        if omitted.contains(key) || (key != TYPES && !key.ends_with(".rels")) {
            continue;
        }
        let tree = xml(data)?;
        let raw = tree.input_text();
        let mut edits = vec![];
        for n in tree.root_element().children().filter(|n| n.is_element()) {
            let ty = attribute(n, "ContentType");
            let target = attribute(n, "Target").replace('\\', "/");
            let path = attribute(n, "PartName").trim_start_matches('/');
            if name(n) == "Default"
                && attribute(n, "Extension").eq_ignore_ascii_case("bin")
                && automation_type(ty)
                && parts
                    .keys()
                    .any(|s| s.starts_with("word/embeddings/") && s.ends_with(".bin"))
            {
                // A shared .bin default must still describe opaque OLE parts.
                let entry = raw[n.range()].replace(
                    ty,
                    "application/vnd.openxmlformats-officedocument.oleObject",
                );
                edits.push((n.range(), entry));
            } else if name(n) == "Override" && ty.to_ascii_lowercase().contains("macroenabled") {
                const DOCX: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
                let entry = raw[n.range()].replace(ty, DOCX);
                edits.push((n.range(), entry));
            } else if active(path)
                || omitted.contains(path)
                || active(&target)
                || automation_type(attribute(n, "Type"))
                || automation_type(ty)
            {
                edits.push((n.range(), String::new()));
            }
        }
        if !edits.is_empty() {
            changed.insert(key.clone(), splice(raw, edits).into_bytes());
        }
    }
    unsign(&parts, &mut changed)?;
    tracing::info!(
        removed = omitted.len(),
        "Writing Word copy without automation"
    );
    let result = repack_filtered(bytes, changed, true, |key| {
        active(key) || omitted.contains(key)
    })?;
    if crate::parse(&result)?.has_automation() {
        return Err("the document uses markup that cannot be edited safely");
    }
    Ok(result)
}
