// SPDX-License-Identifier: MPL-2.0
//! The file picker of the system, for a document or a picture.
use std::path::PathBuf;

/// Whether there is a picker to show here. Without one the user types the
/// path of the file.
pub const AVAILABLE: bool = cfg!(windows);

/// Asks the user for a document, in Arabic or English. `None` when they
/// cancel, and where there is no picker.
pub fn pick(arabic: bool) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        // Pairs of a name and its pattern, each ended by a NUL.
        if arabic {
            windows::pick(
                "فتح مستند",
                "المستندات (*.docx، *.odt)\0*.docx;*.odt\0كل الملفات\0*.*\0",
            )
        } else {
            windows::pick(
                "Open a document",
                "Documents (*.docx, *.odt)\0*.docx;*.odt\0All files\0*.*\0",
            )
        }
    }
    #[cfg(not(windows))]
    {
        let _ = arabic;
        None
    }
}

/// Asks the user for a picture, in the same way.
pub fn pick_picture(arabic: bool) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        const KINDS: &str = "*.png;*.jpg;*.jpeg;*.jpe;*.jfif;*.gif;*.bmp";
        if arabic {
            windows::pick("اختيار صورة", &format!("الصور\0{KINDS}\0كل الملفات\0*.*\0"))
        } else {
            windows::pick(
                "Choose a picture",
                &format!("Pictures\0{KINDS}\0All files\0*.*\0"),
            )
        }
    }
    #[cfg(not(windows))]
    {
        let _ = arabic;
        None
    }
}

#[cfg(windows)]
mod windows {
    use std::{
        ffi::{c_void, OsString},
        os::windows::ffi::OsStringExt,
        path::PathBuf,
        ptr::{null, null_mut},
    };

    /// `OPENFILENAMEW` of `commdlg.h`.
    #[repr(C)]
    #[allow(dead_code)]
    struct OpenFileName {
        size: u32,
        owner: *mut c_void,
        instance: *mut c_void,
        filter: *const u16,
        custom_filter: *mut u16,
        custom_filter_len: u32,
        filter_index: u32,
        file: *mut u16,
        file_len: u32,
        file_title: *mut u16,
        file_title_len: u32,
        initial_dir: *const u16,
        title: *const u16,
        flags: u32,
        file_offset: u16,
        file_extension: u16,
        default_extension: *const u16,
        custom_data: isize,
        hook: *const c_void,
        template_name: *const u16,
        reserved: *mut c_void,
        reserved_flags: u32,
        flags_ex: u32,
    }

    /// OFN_HIDEREADONLY | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST |
    /// OFN_FILEMUSTEXIST | OFN_EXPLORER.
    const FLAGS: u32 = 0x4 | 0x8 | 0x800 | 0x1000 | 0x8_0000;

    #[link(name = "comdlg32")]
    unsafe extern "system" {
        fn GetOpenFileNameW(dialog: *mut OpenFileName) -> i32;
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetActiveWindow() -> *mut c_void;
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    pub fn pick(title: &str, filter: &str) -> Option<PathBuf> {
        let (title, filter) = (wide(title), wide(filter));
        let mut file = vec![0u16; 4096];
        let mut dialog = OpenFileName {
            size: size_of::<OpenFileName>() as u32,
            // SAFETY: takes nothing; the window of this thread, or null.
            owner: unsafe { GetActiveWindow() },
            instance: null_mut(),
            filter: filter.as_ptr(),
            custom_filter: null_mut(),
            custom_filter_len: 0,
            filter_index: 1,
            file: file.as_mut_ptr(),
            file_len: file.len() as u32,
            file_title: null_mut(),
            file_title_len: 0,
            initial_dir: null(),
            title: title.as_ptr(),
            flags: FLAGS,
            file_offset: 0,
            file_extension: 0,
            default_extension: null(),
            custom_data: 0,
            hook: null(),
            template_name: null(),
            reserved: null_mut(),
            reserved_flags: 0,
            flags_ex: 0,
        };
        // SAFETY: the structure has the layout and the size of
        // OPENFILENAMEW, and every string it points to ends in a NUL and
        // outlives the call. The path is written into `file`, within
        // `file_len`.
        if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
            return None;
        }
        let end = file.iter().position(|&unit| unit == 0)?;
        (end > 0).then(|| PathBuf::from(OsString::from_wide(&file[..end])))
    }

    /// The system reads the structure by its size.
    #[cfg(target_pointer_width = "64")]
    #[test]
    fn the_structure_has_the_size_the_system_expects() {
        assert_eq!(size_of::<OpenFileName>(), 152);
    }
}
