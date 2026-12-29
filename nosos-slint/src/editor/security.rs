// SPDX-License-Identifier: MPL-2.0
use super::*;
use zeroize::Zeroizing;

#[derive(Default)]
pub(super) struct Security {
    pub pending: Option<(PathBuf, bool)>,
    pub password: Option<Zeroizing<String>>,
    pub mode: &'static str,
    pub override_mode: bool,
    pub changed: bool,
    pub saved_signed: bool,
    pub field_edit: bool,
    pub comments: Vec<(String, Arc<str>)>,
    pub signed: bool,
    pub valid: Option<bool>,
}

impl Security {
    pub fn destination(&self, path: &Path) -> Result<()> {
        if (self.password.is_some() || !self.mode.is_empty() || !self.comments.is_empty())
            && !has_extension(path, &["docx", "docm"])
        {
            return Err("protected Word only");
        }
        Ok(())
    }

    fn encode_plain(&self, mut bytes: Vec<u8>) -> Result<Vec<u8>> {
        if self.override_mode {
            bytes = nosos_core::set_restriction(&bytes, self.mode)?
        }
        for (text, author) in &self.comments {
            bytes = nosos_core::add_document_comment(&bytes, text, author)?;
        }
        Ok(bytes)
    }
    pub fn encode(&mut self, bytes: Vec<u8>) -> Result<Vec<u8>> {
        let bytes = self.encode_plain(bytes)?;
        if let Some(password) = &self.password {
            self.saved_signed = nosos_core::is_signed(&bytes);
            let result = msoffice_crypto::encrypt_ooxml(&bytes, password);
            tracing::info!(success = result.is_ok(), "Office encryption completed");
            return result.map_err(|_| "cannot encrypt");
        }
        Ok(bytes)
    }

    pub fn status(&self, signed: bool, ar: bool) -> String {
        let mode = match self.mode {
            "forms" => ("Forms only", "النماذج فقط"),
            "comments" => ("Comments only", "التعليقات فقط"),
            "readOnly" => ("Read only", "للقراءة فقط"),
            "trackedChanges" => ("Tracked changes", "تعقّب التغييرات"),
            _ => ("Editing allowed", "التحرير متاح"),
        };
        let encryption = if self.password.is_some() {
            ("Encrypted", "مشفّر")
        } else {
            ("No password", "بلا كلمة مرور")
        };
        let signature = if signed {
            match self.valid {
                Some(true) => (
                    "Signature valid · signer untrusted until checked",
                    "التوقيع صالح · تحقّق من هوية الموقّع",
                ),
                Some(false) => ("Invalid signature", "توقيع غير صالح"),
                None => ("Signature unverified", "التوقيع غير متحقق منه"),
            }
        } else {
            ("Unsigned", "غير موقّع")
        };
        [mode, encryption, signature]
            .map(|x| if ar { x.1 } else { x.0 })
            .join(" · ")
    }
}

impl EditorController {
    pub fn from_file(path: &Path, bytes: &[u8], copy: bool, rtl: bool) -> Result<Self> {
        // Binary Word and password-protected OOXML share the CFB signature.
        // Only prompt for a password when there is no WordDocument stream.
        let extension = path.extension().unwrap_or_default().to_string_lossy();
        match EditSession::open_as(bytes, &extension) {
            Err("unsupported compound document") if msoffice_crypto::is_cfb_office(bytes) => {
                let mut editor = Self::new(EditSession::new_blank(rtl), None)?;
                editor.security.pending = Some((path.to_owned(), copy));
                Ok(editor)
            }
            result => Self::for_file(result?, path.to_owned(), bytes, copy),
        }
    }

    fn mode_for_comment(&self) -> bool {
        self.security.mode == "comments"
    }
    fn signed_comment_warning(&mut self) -> bool {
        if self.security.signed && !self.signature_told {
            self.signature_told = true;
            return true;
        }
        false
    }

    pub(super) fn protect(&mut self, ui: &EditorWindow, cmd: &str, arg: &str) -> Result<()> {
        if cmd == "protect" {
            ui.set_dialog("protect".into());
            return Ok(());
        }
        if cmd == "comment" {
            if self.mode_for_comment() && !self.in_margin() && self.view_only.is_none() {
                if self.signed_comment_warning() {
                    return Err(SIGN_FIRST);
                }
                ui.set_destination("".into());
                ui.set_dialog("comment".into());
                return Ok(());
            }
            return Err(RESTRICTED);
        }
        if cmd == "comment-save" {
            if !self.mode_for_comment() || self.in_margin() || self.view_only.is_some() {
                return Err(RESTRICTED);
            }
            if self.signed_comment_warning() {
                return Err(SIGN_FIRST);
            }
            let author = nosos_core::edit::author();
            let bytes = self
                .security
                .encode_plain(write_docx(self.edit.document())?)?;
            nosos_core::add_document_comment(&bytes, arg, &author)?;
            self.security.comments.push((arg.to_owned(), author));
            self.security.changed = true;
            self.hint = Some("comment added");
            ui.set_destination("".into());
            ui.set_dialog("".into());
            return Ok(());
        }
        if cmd == "password" {
            if arg.is_empty() || arg.encode_utf16().count() > 255 {
                return Err("password required");
            }
            let password = Zeroizing::new(arg.to_owned());
            if ui.get_dialog() == "password-open" {
                let (path, copy) = self.security.pending.clone().ok_or(FILE_UNREADABLE)?;
                let bytes = super::super::desktop::read(&path).map_err(|_| FILE_UNREADABLE)?;
                let result = msoffice_crypto::decrypt_ooxml(&bytes, &password);
                tracing::info!(success = result.is_ok(), "Office decryption completed");
                let plain = Zeroizing::new(result.map_err(|err| match err {
                    msoffice_crypto::Error::WrongPassword => "wrong password",
                    _ => "cannot decrypt",
                })?);
                let mut next = Self::for_source(
                    EditSession::open(&plain)?,
                    path.clone(),
                    &bytes,
                    copy,
                    false,
                )?;
                next.security.password = Some(password);
                self.go_on_with(next);
                self.opened(&path);
                if !copy {
                    self.recent.opened(&path);
                }
                ui.set_dialog("".into());
                return Ok(());
            }
            self.security.password = Some(password);
            if let Some(r) = &mut self.recovery {
                r.clear()
            }
        } else if cmd == "remove-password" {
            if self.security.password.is_none() {
                return Err("password required");
            }
            self.security.password = None;
        } else {
            if let Some(reason) = self.view_only {
                return Err(reason);
            }
            if self.in_margin() {
                return Err(RESTRICTED);
            }
            let mode = match arg {
                "readOnly" => "readOnly",
                "comments" => "comments",
                "forms" => "forms",
                "trackedChanges" => "trackedChanges",
                "" => "",
                _ => return Err(RESTRICTED),
            };
            if mode != self.security.mode {
                if self.edit.document().is_signed() && !self.signature_told {
                    self.signature_told = true;
                    return Err(SIGN_FIRST);
                }
                nosos_core::set_restriction(&write_docx(self.edit.document())?, mode)?;
                self.security.mode = mode;
                self.security.override_mode = true;
                self.restricted = !mode.is_empty();
            } else {
                ui.set_dialog("".into());
                return Ok(());
            }
        }
        self.security.changed = true;
        self.hint = Some("security changed");
        ui.set_dialog("".into());
        Ok(())
    }
}

/// Verify the signed parts through the Windows OPC provider. This checks
/// integrity only. A certificate supplied by a document is not a trust anchor.
#[cfg(windows)]
pub(super) fn verify(bytes: &[u8]) -> Option<bool> {
    use windows::Win32::{
        Security::Cryptography::CertFreeCertificateContext,
        Storage::Packaging::Opc::*,
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED,
        },
        UI::Shell::SHCreateMemStream,
    };
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: constructed only after successful initialization on this thread.
            unsafe { CoUninitialize() }
        }
    }
    // SAFETY: all COM objects stay on the calling thread and drop before
    // the apartment. GetCurrent returns a certificate reference owned by
    // the caller, released immediately after the synchronous validation.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
        let _apartment = Apartment;
        let factory: IOpcFactory =
            CoCreateInstance(&OpcFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = SHCreateMemStream(Some(bytes))?;
        let package = factory
            .ReadPackageFromStream(&stream, OPC_CACHE_ON_ACCESS)
            .ok()?;
        let manager = factory.CreateDigitalSignatureManager(&package).ok()?;
        let signatures = manager.GetSignatureEnumerator().ok()?;
        let mut found = false;
        while signatures.MoveNext().ok()?.as_bool() {
            let signature = signatures.GetCurrent().ok()?;
            let certs = signature.GetCertificateEnumerator().ok()?;
            let mut valid = None;
            while certs.MoveNext().ok()?.as_bool() {
                let cert = certs.GetCurrent().ok()?;
                if cert.is_null() {
                    return None;
                }
                let result = manager.Validate(&signature, cert);
                let _ = CertFreeCertificateContext(Some(cert));
                match result {
                    Ok(OPC_SIGNATURE_VALID) => {
                        valid = Some(true);
                        break;
                    }
                    Ok(OPC_SIGNATURE_INVALID) => valid = Some(false),
                    _ => {}
                }
            }
            if !valid? {
                return Some(false);
            }
            found = true;
        }
        found.then_some(true)
    }
}
