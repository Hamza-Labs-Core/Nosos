// SPDX-License-Identifier: MPL-2.0
//! The editor owns the journal. Slint receives only a view of the current revision.
use maktab_kit::{
    files::{self, Answer, Ask, Save},
    print::session::{Outcome, Printers},
    recent::Shown,
    settings,
    store::Refused,
};
use nosos_core::{
    edit::{list_kind, DocPos, DocRange, EditSession, ParaFormatPatch, Pitch, RunFormatPatch},
    plain::{plain_copy, Lost, PlainCopy},
    store::{self, FileStamp},
    write::{
        export_text, same_file_identity, write_as, write_bytes_atomic, write_docx, write_new_file,
        ExportFormat,
    },
    Block, BodyLine, Document, DocumentFormat, DocumentLayout, Format, Item, Page, Paragraph,
    Result, Script, TextLine, MAX_PAGES,
};
use slint::{CloseRequestResponse, ComponentHandle, Image, ModelRc, SharedString, VecModel};
use std::{
    cell::RefCell,
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use unicode_segmentation::UnicodeSegmentation;

use super::{
    download_mark::Mark,
    recovery::{ago, recovered, Failure, Recovered, Recovery, LAST_COPY},
    reopen::View,
    saving::{self, INTERRUPTED, TOLD},
    update::{HostGuards, UpdateHandle},
    EditorState, EditorWindow, OutlineItem, PaperMark,
};

mod accessibility;
mod autocorrect;
mod caret;
mod cells;
mod clipboard;
mod content;
mod controls;
mod file_tools;
mod flow;
mod fonts;
mod formatting;
mod forms;
mod grammar;
mod inks;
mod leaving;
mod links;
mod macros;
mod merge;
mod navigation;
mod organizer;
mod pages;
mod paragraphs;
mod pictures;
mod replace;
mod research;
mod review;
mod rtf_loss;
mod ruler;
mod security;
mod selection;
mod speech;
mod spelling;
mod style_definition;
mod styles;
mod symbols;
mod tables;
mod templates;
mod text_tools;
mod views;
mod word_tools;
mod writing;
use super::matching::Query;
use caret::Taken;
pub use rtf_loss::rtf_export_note;

/// How often unsaved work is copied for recovery, when it changed.
const COPY_EVERY: Duration = Duration::from_secs(10);
/// How soon a window that was busy looks again at what Settings chose.
const LOOK_AGAIN: Duration = Duration::from_millis(200);
/// The work of others in the app, for the About box. Setup installs it too.
const NOTICES: &str = include_str!("../../THIRD-PARTY-NOTICES.txt");

/// Why the file a document was opened from is not saved over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Protection {
    Legacy,
    /// Its extension does not match the document format.
    Format,
    /// The system lets nobody write it.
    ReadOnly,
    /// It is a copy that does not last, such as a mail attachment.
    Copy,
}
impl Protection {
    fn of(path: &Path, copy: bool, format: DocumentFormat) -> Option<Self> {
        let extensions: &[&str] = match format {
            DocumentFormat::Word => &["docx", "docm"],
            // One is the other but for the type it names, which a save sets.
            DocumentFormat::OpenDocument | DocumentFormat::OpenDocumentTemplate => &["odt", "ott"],
            DocumentFormat::FlatOpenDocument => &["fodt"],
            DocumentFormat::RichText => &["rtf"],
            DocumentFormat::Markdown => &["md", "markdown"],
            DocumentFormat::PlainText => &["txt"],
        };
        if !has_extension(path, extensions) {
            Some(Self::Format)
        } else if copy || passing(path) {
            Some(Self::Copy)
        } else if store::writable(path) == Err(store::READ_ONLY_ERROR) {
            Some(Self::ReadOnly)
        } else {
            None
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Legacy => "legacy",
            Self::Format => "format",
            Self::ReadOnly => "read-only",
            Self::Copy => "copy",
        }
    }
}
/// The endings of the files that can be opened. Those after the first can be
/// saved as well.
pub(crate) const OPENS: [&str; 12] = [
    "doc", "docx", "docm", "odt", "fodt", "ott", "md", "markdown", "txt", "rtf", "dotx", "dotm",
];
/// The endings of files that hold text without the look of the document.
const TEXTS: [&str; 3] = ["md", "markdown", "txt"];
/// What is asked for in place of a name that ends in something else.
const CHOOSE: &str =
    "choose .docx, .docm, .odt, .fodt, .ott, .md, .txt, .rtf, .dotx, .dotm or .html";
const SAVE_AS: &str = "save as .docx, .docm, .odt, .fodt, .ott, .md, .txt, .rtf, .dotx or .dotm";
/// A document went on as a Markdown or a plain text file.
const NOW_MARKDOWN: &str = "saved as Markdown";
const NOW_TEXT: &str = "saved as plain text";
/// The document went on as an OpenDocument file, without its content controls.
const NOW_UNCONTROLLED: &str = "saved without the controls";

/// The format of the files with the ending of `path`. Without one that is
/// known, and for the relatives of `.docx`, that of Word.
fn format_of(path: &Path) -> DocumentFormat {
    path.extension()
        .and_then(|e| e.to_str())
        .and_then(DocumentFormat::from_extension)
        .unwrap_or_default()
}

/// Whether a file with this name is the document itself from then on. An
/// export (`aside`) of its text is only a copy.
fn saves(path: &Path, aside: bool) -> bool {
    has_extension(path, &OPENS[1..]) && !(aside && has_extension(path, &TEXTS))
}

fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| extensions.iter().any(|x| e.eq_ignore_ascii_case(x)))
}
/// The file is in a folder that mail programs open attachments from, or that
/// the system takes files out of an archive to, and that is emptied later.
/// Other files in the temporary folder are the user's own.
pub(crate) fn passing(path: &Path) -> bool {
    let full = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_owned());
    let path = full(path);
    let parts: Vec<String> = path
        .components()
        .map(|part| part.as_os_str().to_string_lossy().to_lowercase())
        .collect();
    let has = |run: &[&str]| {
        parts
            .windows(run.len())
            .any(|w| w.iter().zip(run).all(|(a, b)| a == b))
    };
    let begins = |start: &str| parts.iter().any(|p| p.starts_with(start));
    // Classic Outlook and the browser cache it uses, the new Outlook, Teams,
    // Windows Mail, Apple Mail and Outlook on the Mac, whose copies are in
    // its own folder or its "Outlook Temp".
    if has(&["content.outlook"])
        || has(&["inetcache"])
        || has(&["olk", "attachments"])
        || has(&["microsoft", "teams"])
        || begins("msteams_")
        || begins("microsoft.windowscommunicationsapps_")
        || has(&["com.apple.mail"])
        || has(&["mail downloads"])
        || has(&["containers", "com.microsoft.outlook"])
        || has(&["outlook temp"])
    {
        return true;
    }
    let Ok(rest) = path.strip_prefix(full(&std::env::temp_dir())) else {
        return false;
    };
    let mut inside = rest.components();
    let top = inside
        .next()
        .map(|part| part.as_os_str().to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if inside.next().is_none() {
        // Right in the temporary folder, where Thunderbird and others put
        // the attachments they open.
        return true;
    }
    // What the system took out of an archive (Temp1_name.zip), what 7-Zip,
    // WinRAR, WinZip and Bandizip took out, Thunderbird's own folder and
    // KMail's.
    let numbered = top.strip_prefix("temp").is_some_and(|tail| {
        let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
        digits > 0 && tail.as_bytes().get(digits) == Some(&b'_')
    });
    numbered
        || top.starts_with("7zo")
        || top.starts_with("rar$ex")
        || top.starts_with("wz")
        || top.starts_with("mozilla_")
        || top.starts_with("bnz.")
        || top.starts_with("messageviewer_")
}
/// Where a document with no folder of its own is saved at first.
fn documents() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os(if cfg!(windows) {
        "USERPROFILE"
    } else {
        "HOME"
    })?);
    let documents = home.join("Documents");
    [documents, home].into_iter().find(|path| path.is_dir())
}

#[derive(Clone, Copy, Default)]
struct Cursor {
    origin: Option<(usize, usize, usize)>,
    multi: bool,
    similar: bool,
    range: DocRange,
    cell: Option<(usize, usize, usize)>,
    // Preserve the visual edge of an ambiguous bidi or line-wrap boundary: (page, line_idx, x).
    visual: Option<(usize, usize, f32)>,
    // Whether the left arrow goes down, once an arrow has gone to another line.
    left_down: Option<bool>,
    // How far from the left of the page the up and down arrows go on.
    across: Option<f32>,
    // Cells of a table that are selected whole. The caret is in the last.
    cells: Option<tables::Chosen>,
    // The range that Backspace or Delete selected, to delete it with the next
    // press.
    whole: Option<DocRange>,
}

impl Cursor {
    fn at(pos: DocPos) -> Self {
        Self {
            range: DocRange::collapsed(pos),
            ..Self::default()
        }
    }
    /// After a change that no arrow made.
    fn forget(&mut self) {
        (self.visual, self.left_down, self.across) = (None, None, None);
    }
    fn matches(self, src: &BodyLine) -> bool {
        self.range.focus.block == src.block && self.cell == src.cell.map(|(r, c, p, _)| (r, c, p))
    }
}

pub struct EditorController {
    automation: bool,
    show_hidden: bool,
    edit: EditSession,
    source: Option<PathBuf>,
    legacy_source: bool,
    saved: Option<PathBuf>,
    layout: DocumentLayout,
    outline_dirty: bool,
    outline_blocks: Vec<usize>,
    cursor: Cursor,
    typing: Option<Format>,
    painter: styles::Painter,
    macros: macros::Recorder,
    history: HashMap<u64, selection::Snapshot>,
    pieces: selection::Pieces,
    gesture: selection::Gesture,
    zoom: i32,
    frame: Option<Frame>,
    partial: bool,
    clipboard: Option<arboard::Clipboard>,
    last_paste: Option<clipboard::Last>,
    /// What the file being edited held when it was read or written last. A
    /// document without one is saved under a new name.
    stamp: Option<FileStamp>,
    protection: Option<Protection>,
    /// The download mark of the file it was opened from, for its copies. It
    /// stays after Save as: the new file has the same one.
    mark: Mark,
    /// It began here, not in a file: its first save is in the format the user
    /// chose for new documents.
    fresh: bool,
    /// Restored work that was not saved yet. Its file may have lost the mark.
    restored: bool,
    /// It was saved since it was opened or restored. Then its file knows better
    /// than `mark` what a copy of later changes gets.
    in_file: bool,
    /// The user does not want the changes: the end of the window keeps no copy.
    let_go: bool,
    /// The dialog with values that came up last, and what these were.
    form: Option<(slint::SharedString, String)>,
    /// The window closes once the document is saved.
    closing: bool,
    /// The system's window that asks where to save or export is open.
    naming: bool,
    /// Something typed could not be used when the window was asked to close.
    stuck: bool,
    /// The copy for the end of the session brought something typed into the
    /// document. The question that comes next says so.
    brought: bool,
    /// Something to know about the document, until the first command.
    hint: Option<&'static str>,
    recovery: Option<Recovery>,
    /// The user knows that no recovery copy can be made.
    warned: bool,
    /// Why no recovery copy can be made, when none can.
    copy_failure: Option<Failure>,
    /// The folder the user's choices are kept in.
    settings: Option<PathBuf>,
    corrections: autocorrect::Options,
    corrected: Option<(u64, Place)>,
    /// The folder recovery copies are kept in.
    copy_folder: Option<PathBuf>,
    /// Why the last save was refused, or what it left beside the file.
    save_refused: Option<Refused>,
    /// Why the document could not be written into its own file.
    unwritten: Option<&'static str>,
    /// The copy that is offered then, or that was restored.
    copy: Option<PlainCopy>,
    /// An RTF file that waits for an answer: it would not keep everything.
    rtf_ask: Option<rtf_loss::Ask>,
    /// The answer to it, for the file it was about.
    rtf_answer: Option<rtf_loss::Answer>,
    /// The version an interrupted save left beside the file.
    interrupted: Option<maktab_kit::store::Recovered>,
    /// The document is signed, and the user was told what an edit does.
    signature_told: bool,
    /// The rule of the grammar suggestion that is shown, and what was ignored.
    told: Option<grammar::Rule>,
    set_aside: grammar::Ignored,
    /// The styles that the organizer shows.
    shelf: organizer::Shelf,
    /// The user was told that a save took the signature away.
    signature_removed: bool,
    /// Word's "Restrict editing" is on: the document is read only.
    restricted: bool,
    security: security::Security,
    offers: Vec<Recovered>,
    timer: Option<slint::Timer>,
    updater: Option<Rc<UpdateHandle>>,
    update_installing: Arc<AtomicBool>,
    update_install_dir: Option<PathBuf>,
    /// Why the document is shown but cannot be edited here, when it cannot.
    view_only: Option<&'static str>,
    /// The page shown instead of the caret's: one with no text to put the
    /// caret in, or one with a match in its header, footer or notes. The range
    /// is that match in the text of the page.
    viewed: Option<(usize, Range<usize>)>,
    /// The matches of the last search, for the next step through them.
    found: Option<Found>,
    /// What the last step over all matches did.
    outcome: replace::Outcome,
    /// The page as drawn on the other paper, for switching back at once.
    preview: Option<(Frame, Image)>,
    /// The name of a file that could not be opened, and why.
    refused: Option<(String, &'static str)>,
    /// The link that waits for the user to confirm it.
    link: Option<String>,
    /// What the open link dialog is about.
    linking: Option<links::Linking>,
    photos: pictures::Photos,
    margins: pages::Margins,
    flow: flow::Flow,
    mode: views::ViewMode,
    before_reading: Option<i32>,
    speech: speech::Session,
    spelling: spelling::Spelling,
    symbols: symbols::Symbols,
    merge: merge::Session,
    tables: tables::Tables,
    /// The window an update closed: the place in its document.
    resume: Option<View>,
    /// The language and theme the window shows: Arabic, dark.
    look: (bool, bool),
    /// The blank document has yet to turn with the language: a dialog is open.
    turning: bool,
    /// What the window says went wrong, until the next command.
    said: Option<String>,
    /// A page of the website help asked for, while a dialog is open.
    online: Option<String>,
    desktop: Desktop,
    /// The app's own data folder, where the list of recent files is kept.
    /// Without one it lives in this window only.
    recent_folder: Option<PathBuf>,
    /// The files opened last, in every window of the app.
    recent: Shown,
    /// Files that were chosen and wait for the open dialog to close.
    late: Vec<PathBuf>,
}

/// What the page on screen was drawn from: the revision, the page, the zoom,
/// the paper and the pixels per point of the screen.
type Frame = (u64, usize, i32, i32, f32);

/// A paragraph, by its block and table cell, and an offset in it.
type Place = (usize, Option<(usize, usize, usize)>, usize);
/// Where a search match is, in reading order: the page, then its header (0),
/// body (1) or notes and footer (2). Outside the body the place holds the
/// height on the page and the offset in the text of the page.
type Spot = (usize, u8, Place);
/// Where some words are in a revision of the document, in reading order, each
/// with its end.
struct Found {
    revision: u64,
    query: Query,
    hits: Vec<(Spot, usize)>,
    /// A text was too long for the pattern, so there may be more.
    cut: bool,
}

/// What the editor asks of the desktop around it.
#[derive(Clone, Copy)]
pub struct Desktop {
    /// The system has windows for opening and saving files. Without them the
    /// user types the path of the document.
    pub pick: bool,
    /// Shows a document, or a new one without a path, in a window of its own.
    /// Whether it started.
    pub window: fn(Option<&Path>) -> bool,
    /// Opens a web or mail address the user confirmed. Whether it started.
    pub browse: fn(&str) -> bool,
    /// The printers to offer.
    pub printers: fn() -> Arc<dyn Printers>,
}
impl Default for Desktop {
    fn default() -> Self {
        Self {
            pick: false,
            window: super::desktop::window,
            browse: super::desktop::browse,
            printers: || Arc::new(maktab_kit::print::session::System),
        }
    }
}

/// Refusal code when attempting to save or export inside the managed install folder.
pub(crate) const INSTALL_DIR_SAVE_ERROR: &str = "cannot save inside install directory";

/// No recovery copy can be kept. The notice says why.
const NO_COPY: &str = "no recovery copy";
/// The file cannot take the changes, so a copy is offered.
const COPY_OFFERED: &str = "a copy can be saved";
const COPY_SAVED: &str = "a copy was saved";
/// What was restored is a new file, as the old one could not take the changes.
const COPY_RESTORED: &str = "a copy was restored";
/// The document is signed: an edit removes the signature.
const SIGNED: &str = "the document is signed";
/// The first edit of a signed document is not made until the user knows.
const SIGN_FIRST: &str = "an edit removes the signature";
const SIGNATURE_REMOVED: &str = "the signature was removed";
/// Word's "Restrict editing" is on.
const RESTRICTED: &str = "editing is restricted";
/// Some objects in the document could not be drawn, while text is intact.
const UNDRAWN: &str = "some objects are not shown";
/// Layout did not complete for all content.
const INCOMPLETE_LAYOUT: &str = "incomplete layout";
/// Part of the file was not read: an edit could lose it.
const NOT_READ: &str = "cannot edit truncated document";
/// The document is longer than can be laid out.
const NOT_LAID_OUT: &str = "cannot edit incomplete layout";
/// No paragraph of the document is on a page.
const NO_TEXT: &str = "no editable text at this location";
/// The file is not one that can be shown. The notice says why.
const REFUSED: &str = "the file cannot be opened";
pub(crate) const FILE_UNREADABLE: &str = "the file cannot be read";
/// An update closed the document, and its file is no longer there.
const NOT_REOPENED: &str = "the file cannot be reopened";
/// An update closed documents that did not come back.
const SOME_NOT_REOPENED: &str = "some files cannot be reopened";
const NO_WINDOW: &str = "the new window cannot be started";
/// The caret is on another page, so an edit would change what nobody sees.
const AWAY: &str = "the caret is not on this page";
const NO_LINK: &str = "no link at the caret";
const LINK_REFUSED: &str = "the link is not a web or mail address";
const HIDDEN_CUT: &str = "selection includes hidden text";
/// Part of the page in view could not be rasterized within budget.
const PARTIAL_RENDER: &str = "partial render";

/// What a copy lacks, in words.
fn lost_name(lost: Lost, arabic: bool) -> Option<&'static str> {
    let (ar, en) = match lost {
        Lost::Headers => ("الترويسات والتذييلات", "headers and footers"),
        Lost::Notes => (
            "مواضع الحواشي والتعليقات (نصها في آخر النسخة)",
            "the places of notes and comments (their text is at the end)",
        ),
        Lost::Changes => ("سجل التغييرات المتعقّبة", "the record of tracked changes"),
        Lost::Drawings => (
            "بعض الرسوم والصور أو مواضعها",
            "some drawings and pictures, or their places",
        ),
        Lost::Macros => ("وحدات الماكرو", "macros"),
        Lost::Styles => (
            "أنماط الملف وحقول النماذج",
            "the file's styles and form fields",
        ),
        Lost::Formatting => ("التنسيق والجداول", "formatting and tables"),
        _ => return None,
    };
    Some(if arabic { ar } else { en })
}

fn untitled(arabic: bool) -> &'static str {
    if arabic {
        "بدون عنوان"
    } else {
        "Untitled"
    }
}

/// What to tell the user about a save, and about what an edit may not do.
fn explained(message: &str, arabic: bool) -> Option<&'static str> {
    let (ar, en) = match message {
        "unsupported or unresolved document field" => (
            "تحقق من رمز الحقل والمرجع.",
            "Check the field code and its reference.",
        ),
        crate::matching::BAD_PATTERN => (
            "تعذّرت قراءة نمط البحث. تحقق من الأقواس والأقواس المربعة، ومن أن كل تكرار يتبع حرفًا أو مجموعة.",
            "This search pattern can't be read. Check its brackets, and that each repeat follows a letter or a group.",
        ),
        crate::matching::LARGE_PATTERN => (
            "نمط البحث أطول أو أكثر تكرارًا مما يمكن البحث به. اختصره.",
            "This search pattern is too long or repeats too much. Make it shorter.",
        ),
        crate::matching::NO_GROUP => (
            "لم يُستبدل شيء. في النص البديل رقم مجموعة لا وجود لها في النمط. صحح الرقم، أو اكتب \\\\ للشرطة المائلة، و$$ لعلامة الدولار مع التعبير النمطي.",
            "Nothing was replaced. The new text has the number of a group that the pattern doesn't have. Correct the number, or write \\\\ for a backslash, and $$ for a dollar sign with regex.",
        ),
        replace::CUT => (
            "النمط معقد على فقرة طويلة، فلم تُفحص إلى آخرها. بسّط النمط ثم ابحث مرة أخرى.",
            "The pattern is too complex for a long paragraph, which was not searched to its end. Make the pattern simpler and search again.",
        ),
        replace::UNFINISHED => (
            "لم يُستبدل شيء. النمط معقد على فقرة طويلة، فلم تُفحص إلى آخرها. بسّط النمط ثم استبدل مرة أخرى.",
            "Nothing was replaced. The pattern is too complex for a long paragraph, which was not searched to its end. Make the pattern simpler and replace again.",
        ),
        "invalid page geometry" => (
            "حجم الصفحة أو هوامشها في هذا المستند غير صالح.",
            "The page size or the margins of this document are not valid.",
        ),
        "invalid selection" => ("حدد الفقرات أو الخلايا المناسبة لهذه العملية.", "Select the paragraphs or cells to use for this command."),
        "invalid recipient list" => ("تحقق من العناوين وقائمة المستلمين.", "Check the addresses and recipient list."),
        "invalid building block" => ("حدد نصاً واكتب اسماً جديداً، أو اختر كتلة موجودة.", "Select text and enter a new name, or choose an existing block."),
        "invalid table formula" => ("اختر اتجاهاً يحتوي أرقاماً وصيغة صالحة.", "Choose a direction with numbers and a valid formula."),
        "invalid stationery dimensions" => ("راجع أبعاد الورق وعدد الملصقات والهوامش.", "Check the paper dimensions, label count and margins."),
        "invalid text frame" => ("اختر فقرة نصية وتحقق من أبعاد الإطار.", "Choose a text paragraph and check the frame dimensions."),
        "new stationery file" => ("اختر مسار ملف DOCX جديداً ومصدراً صالحاً.", "Choose a new DOCX output path and a valid source."),
        "no document field" => (
            "ضع المؤشر في حقل أو حدّد حقلًا.",
            "Place the caret in a field or select one.",
        ),
        "paste options" => (
            "خيارات اللصق في قائمة الأوامر: احتفظ بالتنسيق أو طابقه أو اختر النص فقط.",
            "Paste options in Commands: keep formatting, match destination, or text only.",
        ),
        "paste outside table" => (
            "اختر خلايا غير مدمجة تتسع للبيانات.",
            "Choose unmerged cells with enough room for the pasted data.",
        ),
        "paste as text here" => (
            "الصق النص فقط هنا باستخدام Ctrl+Alt+V.",
            "Use Ctrl+Alt+V to paste text only here.",
        ),
        "no recent paste" => (
            "الصق أولًا ثم اختر طريقة اللصق.",
            "Paste first, then choose a paste option.",
        ),
        nosos_core::write::REVISION_SAVE_ERROR => (
            "في هذا المستند تغييرات من المراجعة على الجداول أو الترقيم أو الترويسات أو نص منقول، ولا يمكن نقلها إلى ملف جديد. اقبلها أو ارفضها في المستند الأصلي أولًا.",
            "This document has tracked changes to tables, numbering or headers, or moved text, which can't be moved to a new file. Accept or reject them in the original document first.",
        ),
        store::CHANGED_ERROR => (
            "تغيّر الملف على القرص منذ فتحه. احفظ نسختك باسم جديد كي لا يضيع أي من التعديلين.",
            "The file changed on disk since you opened it. Save your version under a new name so that neither is lost.",
        ),
        store::CHANGED_MEANWHILE => (
            "غيّر برنامج آخر هذا الملف أثناء الحفظ، فلم يُستبدل. احفظ مرة أخرى لاستبداله، أو اختر اسمًا آخر.",
            "Another program changed that file while you were saving, so it was not replaced. Save again to replace it, or choose another name.",
        ),
        store::READ_ONLY_ERROR => (
            "الملف للقراءة فقط. احفظ نسختك باسم جديد.",
            "The file is read-only. Save your version under a new name.",
        ),
        store::IN_USE_ERROR => (
            "الملف مفتوح في برنامج آخر. أغلقه هناك ثم أعد المحاولة، أو احفظ باسم جديد.",
            "The file is open in another program. Close it there and try again, or save under a new name.",
        ),
        store::GONE_ERROR => (
            "لم يعد الملف في مكانه. اختر مكانًا لحفظه.",
            "The file is no longer there. Choose where to save it.",
        ),
        m if m == store::UNREADABLE_ERROR
            || m.starts_with("failed to commit")
            || m.starts_with("failed to write temporary")
            || m.starts_with("failed to create temporary")
            || m.starts_with("failed to allocate") =>
        {
            (
                "تعذّر الحفظ هنا، والملف السابق كما هو. اختر مكانًا آخر.",
                "Could not save here. The file is as it was. Choose another place.",
            )
        }
        writing::UNREADABLE=>("تعذّرت قراءة بعض الخصائص. لم تُزل البيانات الشخصية.","Some properties could not be read. Personal details have not been removed."),
        writing::BAD_TAG=>("اكتب رمز لغة مثل en-GB أو ar-EG أو ja-JP.","Use a language tag such as en-GB, ar-EG or ja-JP."),
        writing::BAD_CUSTOM=>("اكتب كل خاصية في سطر بالصيغة اسم=قيمة دون تكرار الأسماء.","Use one unique name=value per line."),
        writing::CLEAN=>("لا توجد اقتراحات نحوية أخرى.","No grammar suggestions found."),
        writing::NO_SYNONYM=>("ضع المؤشر على كلمة لها مرادفات في القاموس المضمّن.","No built-in synonyms found. Place the caret on a single word."),
        writing::SCRUBBED=>("أُزيلت البيانات الشخصية من الخصائص. احفظ المستند قبل مشاركته.","Personal details removed from properties. Save before sharing."),
        spelling::NO_MISTAKES => (
            "لا توجد كلمات أخرى تحتاج إلى مراجعة إملائية.",
            "There are no more words to check for spelling.",
        ),
        spelling::NO_MISTAKES_IN_MARGIN => (
            "انتهت مراجعة الترويسة أو التذييل المفتوح فقط. أغلقه لمراجعة نص المستند.",
            "Only this header or footer was checked, and it has no more words to check. Close it to check the text of the document.",
        ),
        "invalid destination" => (
            "أدخل رقمًا موجودًا بدءًا من ١.",
            "Enter an existing destination number, starting at 1.",
        ),
        "invalid chapter move" => (
            "اختر عنوانًا يمكن نقله أو تغيير مستواه.",
            "Choose a heading that can move or change level.",
        ),
        spelling::SEARCHING => (
            "يجري البحث عن الكلمة التالية…",
            "Looking for the next word…",
        ),
        spelling::FIXED_WORD => (
            "لا يمكن تعديل هذه الكلمة هنا.",
            "This word can't be changed here.",
        ),
        autocorrect::NOT_KEPT => ("تعذّر حفظ خيارات الكتابة.", "Could not save typing options."),
        crate::settings::WORDS_NOT_SHARED => (
            "حُفظ التغيير في قاموس نصوص فقط. تعذّر تحديث قاموس مكتب المشترك.",
            "Saved in Nosos only. The shared Maktab dictionary could not be updated.",
        ),
        crate::settings::WORDS_NOT_KEPT => (
            "تعذّر حفظ قاموسك. يسري التغيير في هذه النافذة فقط.",
            "Your dictionary could not be saved. The change holds in this window only.",
        ),
        crate::settings::WORDS_IN_USE => (
            "قاموسك قيد الاستخدام الآن. سيواصل نصوص محاولة حفظ كلمتك.",
            "Your dictionary is in use. Nosos will keep trying to save your word.",
        ),
        crate::settings::WORDS_FULL => (
            "قاموسك ممتلئ، فلم تُحفظ الكلمة. أزل كلمة منه، ثم أضفها مرة أخرى.",
            "Your dictionary is full, so the word was not saved. Remove a word from it, then add this one again.",
        ),
        crate::settings::SPELLING_NOT_KEPT => (
            "تعذّر حفظ هذا الاختيار. يسري في هذه النافذة فقط.",
            "This choice could not be saved. It holds in this window only.",
        ),
        crate::settings::AUTHOR_NOT_KEPT => (
            "تعذّر حفظ اسم المؤلف. سيبقى الاسم السابق ظاهرًا مع التغييرات المتعقّبة.",
            "Couldn't save the author name. Tracked changes will still show the previous name.",
        ),
        crate::settings::AUTHOR_WAITS => (
            "لم يُحفظ الاسم الجديد بعد. اختر «حفظ» أو «إلغاء» أولًا.",
            "The new name is not saved yet. Choose Save or Cancel first.",
        ),
        "some objects are not shown" => (
            "لا تظهر بعض العناصر هنا، وتبقى محفوظة في الملف عند الحفظ.",
            "Some objects couldn't be shown here. They stay in the file when you save.",
        ),
        "Edit exceeds layout limits. The document is unchanged." => (
            "لم يُطبّق التعديل لأن المستند سيصبح أطول من ١٠٬٠٠٠ صفحة أو أعقد من أن يُعرض بالكامل. جرّب تقسيمه إلى ملفات أصغر.",
            "This edit would take the document past 10,000 pages or make it too complex to display in full. Try splitting it into smaller files.",
        ),
        m if nosos_core::error_kind(m) == nosos_core::ErrorKind::Limit
            && m.starts_with("serialized") =>
        {
            (
                "تعذّر حفظ المستند بهذا الحجم. بقي الملف الأصلي كما هو. جرّب تقسيم المستند إلى ملفات أصغر.",
                "This document is too large to save safely. The original file is unchanged. Try splitting the document into smaller files.",
            )
        }
        INCOMPLETE_LAYOUT => (
            "تعذّر تنسيق المستند بالكامل، ولم يتغيّر ملفك.",
            "This document couldn't be laid out in full. Your file hasn't been changed.",
        ),
        NOT_READ => (
            "تعذّرت قراءة جزء من هذا المستند، لذلك فُتح للقراءة فقط حفاظًا على ملفك.",
            "Part of this document couldn't be read, so it is open read-only to protect your file.",
        ),
        COPY_SAVED => (
            "حُفظت النسخة. ما زالت تغييراتك في هذه النافذة غير محفوظة في ملف المستند نفسه.",
            "The copy is saved. In this window your changes are still not saved in the document's own file.",
        ),
        NOW_MARKDOWN => (
            "حُفظ المستند بصيغة Markdown مع عناوينه وقوائمه وجداوله وروابطه وصوره. لا يحفظ هذا الملف تخطيط الصفحة ولا الترويسات ولا الألوان ولا الخطوط. للإبقاء عليها، احفظ نسخة ‎.odt أو ‎.docx.",
            "Saved as Markdown, with its headings, lists, tables, links and pictures. The file doesn't keep page layout, headers, colors or fonts. Save an .odt or .docx copy to keep them.",
        ),
        NOW_TEXT => (
            "حُفظ النص وحده. لا يحفظ هذا الملف التنسيق ولا الصور ولا الجداول. للإبقاء عليها، احفظ نسخة ‎.odt أو ‎.docx.",
            "Only the text was saved. The file doesn't keep formatting, pictures or tables. Save an .odt or .docx copy to keep them.",
        ),
        NOW_UNCONTROLLED => (
            "حُفظ النص الذي في عناصر تحكم المحتوى كنص عادي، فلا تعرف ملفات OpenDocument هذه العناصر. للإبقاء عليها، احفظ نسخة ‎.docx.",
            "The text in the content controls was saved as ordinary text, because OpenDocument files don't have these controls. Save a .docx copy to keep them.",
        ),
        NOT_LAID_OUT => (
            "هذا المستند أطول من أن يُعرض كاملًا، لذلك فُتح للقراءة فقط. لم يتغيّر ملفك.",
            "This document is too long to show in full, so it is open read-only. Your file hasn't been changed.",
        ),
        "list needs number" => (
            "أدخل عددًا من ٠ إلى ١٠٠٠٠٠٠.",
            "Enter a number from 0 to 1,000,000.",
        ),
        "list cannot change" => (
            "تحقق من تحديد العناوين أو القائمة المناسبة ومن وجود قائمة مرقمة سابقة عند المتابعة.",
            "Check the selected headings or list. To continue, you need an earlier numbered list.",
        ),
        "list needs bullet" => (
            "أدخل رمزًا من حرف واحد إلى ثمانية أحرف.",
            "Enter a bullet of one to eight characters.",
        ),
        NO_TEXT => (
            "لا يوجد في هذا المستند نص يمكن تعديله هنا، لذلك فُتح للقراءة فقط.",
            "This document has no text that can be edited here, so it is open read-only.",
        ),
        FILE_UNREADABLE => (
            "تعذّرت قراءة الملف. تحقق من المسار ومن أن لديك إذنًا بفتحه.",
            "Couldn't read the file. Check the path and that you are allowed to open it.",
        ),
        NO_WINDOW => (
            "تعذّر فتح نافذة جديدة. حاول مرة أخرى، أو افتح «نصوص» من جديد.",
            "Couldn't open a new window. Try again, or start Nosos again.",
        ),
        AWAY => (
            "لا يمكن الكتابة هنا. انقر في نص المستند أولًا، ثم اكتب.",
            "You can't type here. Click in the text of the document first, then type.",
        ),
        NO_LINK => ("لا يوجد رابط عند المؤشر.", "There is no link at the cursor."),
        LINK_REFUSED => (
            "لا يمكن فتح هذا الرابط من هنا. تُفتح روابط الويب والبريد فقط.",
            "This link can't be opened from here. Only web and mail links open.",
        ),
        fonts::BAD_SIZE => (
            "اكتب حجمًا من 1 إلى 1638 نقطة، مثل 13.5.",
            "Type a size from 1 to 1638 points, such as 13.5.",
        ),
        fonts::BAD_FONT => ("لا يصلح هذا اسمًا لخط.", "This can't be the name of a font."),
        "unsupported document design" => (
            "تعذر تطبيق التصميم على هذا المستند. استخدم ملف DOCX.",
            "Could not apply the design to this document. Use a DOCX file.",
        ),
        "cannot save design" => ("تعذر حفظ المجموعة.", "Could not save the set."),
        "no saved design" => ("لا توجد مجموعة محفوظة.", "No saved set is available."),
        nosos_core::NO_STYLE => (
            "هذا النمط ليس في المستند.",
            "This style is not in the document.",
        ),
        macros::NAME_NEEDED => (
            "اكتب اسمًا للماكرو، لا يزيد على 60 حرفًا.",
            "Type a name for the macro, of 60 letters at most.",
        ),
        macros::NAME_TAKEN => (
            "يوجد ماكرو بهذا الاسم. اختر اسمًا آخر.",
            "A macro has this name already. Choose another one.",
        ),
        macros::NOTHING_RECORDED => (
            "لم تُسجَّل أي خطوة بعد. عد إلى المستند ونسّق نصًا أو نظّفه.",
            "No step is recorded yet. Go back to the document and format or clean up some text.",
        ),
        macros::NOT_CHOSEN => ("اختر ماكرو من القائمة.", "Choose a macro in the list."),
        macros::TOO_MANY => (
            "عندك 100 ماكرو، وهذا أقصى عدد. احذف واحدًا لا تحتاج إليه.",
            "You have 100 macros, which is the most. Delete one you do not need.",
        ),
        macros::CLOSE_MARGIN => (
            "أغلق الرأس أو التذييل أولًا: هذا الماكرو يستبدل نصًا في المستند كله.",
            "Close the header or footer first: this macro replaces text in the whole document.",
        ),
        macros::STYLE_MISSING => (
            "في الماكرو نمط لا يوجد في هذا المستند. لم يتغير المستند.",
            "The macro uses a style that this document does not have. The document is unchanged.",
        ),
        macros::RECORDING => (
            "أوقف التسجيل أولًا.",
            "Stop recording first.",
        ),
        macros::NOT_READ => (
            "حُفظت وحدات الماكرو بإصدار أحدث من نصوص. حدّث التطبيق لاستخدامها.",
            "The macros were kept by a newer version of Nosos. Update the app to use them.",
        ),
        crate::settings::MACROS_NOT_READ => (
            "تعذرت قراءة وحدات الماكرو على هذا الجهاز.",
            "The macros on this device could not be read.",
        ),
        crate::settings::MACROS_NOT_KEPT => (
            "تعذر حفظ وحدات الماكرو على هذا الجهاز. حاول مرة أخرى.",
            "The macros could not be kept on this device. Try again.",
        ),
        inks::BAD_INK => (
            "اكتب رمز اللون بستة رموز، مثل ‎#2F5496.",
            "Type the code of a color with six digits, such as #2F5496.",
        ),
        symbols::NO_CODE => (
            "لا يوجد رمز رقمي لمحرف قبل المؤشر، مثل 2713.",
            "There is no character code before the cursor, such as 2713.",
        ),
        links::BAD_NAME => ("Use up to 40 letters, digits or underscores. Start with a letter.","ابدأ بحرف واستخدم حتى ٤٠ حرفًا أو رقمًا أو شرطة سفلية."),
        links::NO_ADDRESS => (
            "اكتب عنوانًا، أو اختر موضعًا في المستند.",
            "Type an address, or choose a place in the document.",
        ),
        links::BAD_ADDRESS => (
            "لا يصلح هذا عنوانًا لرابط. اكتب عنوان ويب مثل example.com أو عنوان بريد.",
            "This can't be used as a link. Type a web address such as example.com, or a mail address.",
        ),
        links::GONE => (
            "لم يعد الموضع الذي يشير إليه هذا الرابط في المستند.",
            "The place this link leads to is no longer in the document.",
        ),
        nosos_core::edit::NO_PICTURE_HERE => (
            "لا يمكن وضع صورة هنا. ضع المؤشر داخل فقرة واحدة خارج حقول النماذج.",
            "A picture can't go here. Place the cursor in one paragraph outside form fields.",
        ),
        nosos_core::edit::NOT_A_PICTURE => (
            "تعذّرت قراءة هذه الصورة. اختر صورة PNG أو JPEG أو GIF أو BMP سليمة.",
            "This picture couldn't be read. Choose a PNG, JPEG, GIF or BMP picture that isn't damaged.",
        ),
        nosos_core::edit::PICTURE_LOCKED => (
            "لا يمكن تغيير هذه الصورة هنا، وتبقى كما هي في الملف.",
            "This picture can't be changed here. It stays as it is in the file.",
        ),
        super::photo::TOO_LARGE => (
            "الصورة أكبر من أن يتسع لها المستند. جرّب نسخة أصغر منها.",
            "The picture is too large for this document. Try a smaller copy of it.",
        ),
        pictures::PREPARING => (
            "يجري تجهيز الصورة، وستظهر بعد لحظات.",
            "Preparing the picture. It will appear in a moment.",
        ),
        pictures::CROP_GONE => (
            "كانت الصورة السابقة مقتصة. تظهر الصورة الجديدة كاملة.",
            "The old picture was cropped. The new one is shown whole.",
        ),
        pictures::NONE_CHOSEN => (
            "انقر صورة في المستند أولًا.",
            "Click a picture in the document first.",
        ),
        pictures::BAD_WIDTH => (
            "اكتب العرض بالسنتيمتر، مثل 8.5.",
            "Type the width in centimeters, such as 8.5.",
        ),
        pages::NO_BREAK_HERE => (
            "لا يوضع فاصل صفحة في الترويسة أو التذييل.",
            "A page break can't go in a header or footer.",
        ),
        pages::NO_NUMBER_HERE => (
            "لا يمكن وضع رقم الصفحة هنا. ضع المؤشر في نص الترويسة أو التذييل، خارج الجداول والحقول.",
            "A page number can't go here. Put the cursor in the text of the header or footer, outside tables and form fields.",
        ),
        pages::NONE_OPEN => (
            "افتح ترويسة أو تذييلًا أولًا: انقر نقرًا مزدوجًا أعلى الصفحة أو أسفلها.",
            "Open a header or footer first: double-click at the top or bottom of the page.",
        ),
        paragraphs::BAD_SPACE => (
            "اكتب المسافة بالنقاط، من 0 إلى 1000، مثل 6.",
            "Type the space in points, from 0 to 1000, such as 6.",
        ),
        paragraphs::BAD_INDENT => (
            "اكتب المسافة البادئة بالسنتيمتر، حتى 55.88، مثل 1.27.",
            "Type the indent in centimeters, up to 55.88, such as 1.27.",
        ),
        paragraphs::BAD_LINES => (
            "اكتب عدد الأسطر من 0.1 إلى 10، مثل 1.5.",
            "Type a number of lines from 0.1 to 10, such as 1.5.",
        ),
        paragraphs::BAD_HEIGHT => (
            "اكتب ارتفاع السطر بالنقاط، من 1 إلى 1000، مثل 18.",
            "Type the line height in points, from 1 to 1000, such as 18.",
        ),
        pages::BAD_DESIGN => (
            "اكتب لونًا من ست خانات مثل FFEEDD، واختر نصًا قصيرًا أو مسار صورة فقط.",
            "Use six hex digits such as FFEEDD and either short text or a picture path.",
        ),
        pages::BAD_LENGTH => (
            "اكتب الأطوال بالسنتيمتر، مثل 2.5.",
            "Type the lengths in centimeters, such as 2.5.",
        ),
        nosos_core::edit::NO_ROOM => (
            "لا تترك هذه الهوامش مكانًا للنص، أو أن حجم الورق غير مناسب. جرّب قيمًا أخرى.",
            "These margins leave no room for text, or the paper size can't be used. Try other values.",
        ),
        nosos_core::STORY_TOO_TALL => (
            "الترويسة أو التذييل أطول من أن تتسع له الصفحة.",
            "The header or footer is too tall for the page.",
        ),
        nosos_core::edit::NOT_LINKABLE => (
            "لا يمكن وضع رابط هنا. الروابط للنص فقط.",
            "A link can't go here. Only text can be a link.",
        ),
        tables::NOT_IN_TABLE => (
            "ضع المؤشر في خلية من جدول أولًا.",
            "Put the cursor in a cell of a table first.",
        ),
        HIDDEN_CUT => (
            "يتضمن التحديد نصًا مخفيًا. اختر إظهار النص المخفي قبل القص. لم يُقص شيء.",
            "The selection includes hidden text. Choose Show hidden text before cutting. Nothing was cut.",
        ),
        tables::NOT_CUT => (
            "في الخلايا المحددة ما لا يُنسخ مع النص، كصورة أو مخطط أو حاشية أو تعليق، فلم يُقص شيء.",
            "The selected cells hold something that isn't copied with the text, such as a picture, a chart, a note or a comment. Nothing was cut.",
        ),
        "invalid table dimensions" => (
            "يتسع الجدول لما بين 1 و63 عمودًا. يمكن إضافة 500 صف و10,000 خلية على الأكثر في المرة الواحدة.",
            "A table can have 1 to 63 columns. Up to 500 rows and 10,000 cells can be added at a time.",
        ),
        nosos_core::edit::UNEVEN => (
            "لا يمكن نقل أعمدة هذا الجدول، لأن صفوفه لا تبدأ أو لا تنتهي عند العمود نفسه.",
            "The columns of this table can't be moved, because its rows don't all start and end at the same column.",
        ),
        "select text within one cell" => (
            "حدد نصًا أو خلايا داخل جدول واحد.",
            "Select text or cells inside one table.",
        ),
        replace::KEPT => (
            "لا يمكن تعديل هذه النتيجة هنا، كنص في حاشية أو تعليق، أو في عنصر تحكم مقفل، أو نص حُذف في المراجعة. لتعديل ترويسة أو تذييل، انقر نصه نقرًا مزدوجًا، أو استخدم «استبدال الكل».",
            "This match can't be edited here, such as text in a note, a comment or a locked content control, or text deleted in review. To change a header or footer, double-click it, or use Replace all.",
        ),
        PARTIAL_RENDER => (
            nosos_render::PARTIAL_NOTICE[1],
            nosos_render::PARTIAL_NOTICE[0],
        ),
        nosos_core::edit::PART_OF_LINKED_FIELD => (
            "هذا الحقل داخل رابط، ويُكتب الرابط حول الحقل كله. حدد الحقل كله لتغيير رابطه.",
            "This form field is inside a link, which the file writes around the whole field. Select all of the field to change its link.",
        ),
        "comment added" => (
            "أُضيف تعليق للمستند. احفظ وأعد الفتح لقراءته.",
            "Document comment added. Save and reopen to read it.",
        ),
        "invalid reference or equation"=>("تحقق من المعادلة أو الحقل ومن موضع المؤشر في مستند Word.","Check the expression, entry and insertion point in the Word document."),
        "invalid bibliography"=>("تحقق من مسار الملف والعناوين ومعرّفات المصادر الفريدة.","Check the file path, titles and unique source tags."),
        "invalid document comment" => ("أدخل تعليقًا قصيرًا.", "Enter a short comment."),
        "wrong password" => (
            "كلمة المرور غير صحيحة. حاول مجددًا.",
            "Incorrect password. Try again.",
        ),
        "password required" => (
            "أدخل كلمة مرور من ١ إلى ٢٥٥ وحدة UTF-16.",
            "Enter a password of 1–255 UTF-16 units.",
        ),
        "cannot decrypt" => (
            "الملف تالف أو تشفيره غير مدعوم.",
            "The file is damaged or uses unsupported encryption.",
        ),
        "cannot encrypt" => (
            "تعذّر تشفير المستند. لم يُحفظ.",
            "Encryption failed. The document was not saved.",
        ),
        "invalid form control" => (
            "تحقق من التاريخ أو الخيارات. قد يكون الحقل أو ارتباطه غير مدعوم.",
            "Check the date or options. This field or binding may be unsupported.",
        ),
        "invalid content control" => (
            "تحقق من الموضع ومن إعدادات عنصر التحكم. ما فيه جدول أو صورة لا يُستبدل بنص، والعنصر الأخير يبقى.",
            "Check the place and the settings of the control. One with a table or a picture in it isn't replaced by text, and the last item stays.",
        ),
        "the content control is locked" => (
            "عنصر التحكم مقفل. أزل القفل من إعداداته. وإن لم يكن عليه قفل فلا يستطيع نصوص كتابة البيانات التي يعرضها: اختر «إزالة وإبقاء المحتوى».",
            "This content control is locked. Take the lock off in its settings. If it has none, Nosos can't write the data it shows: choose Remove, keep contents.",
        ),
        "the data of the content control cannot be written" => (
            "يعرض عنصر التحكم بيانات من الملف لا يستطيع نصوص الكتابة فيها، فلم يتغير شيء. لتعديل نصه اختر أولًا «إزالة وإبقاء المحتوى».",
            "This content control shows data of the file that Nosos can't write, so nothing was changed. To edit its text, choose Remove, keep contents first.",
        ),
        "built-in styles cannot be renamed or deleted" => (
            "الأنماط المضمّنة في Word لا تُعاد تسميتها ولا تُحذف.",
            "Word's built-in styles can't be renamed or deleted.",
        ),
        "the list of this style cannot be copied" => (
            "لهذا النمط قائمة يعرّفها نمط قائمة آخر أو تعدادها صور، فلا يمكن نسخه. لم يتغير شيء في الملفين. انسخ الأنماط الأخرى وحدها.",
            "This style has a list that a list style defines, or bullets that are pictures, so it can't be copied. Neither file was changed. Copy the other styles by themselves.",
        ),
        organizer::NOT_A_TEMPLATE => (
            "تعذّرت قراءة الملف. اختر ملف ‎.dotx أو ‎.dotm أو ‎.docx أو ‎.docm.",
            "This file can't be read. Choose a .dotx, .dotm, .docx or .docm file.",
        ),
        organizer::SAME_FILE => (
            "هذا هو المستند المفتوح. اختر ملفًا آخر.",
            "This is the open document. Choose another file.",
        ),
        organizer::NOT_OPEN => (
            "افتح الملف الآخر أولًا، ثم أعد المحاولة.",
            "Open the other file first, then try again.",
        ),
        organizer::ALL_THERE => (
            "كل الأنماط المخصصة موجودة هناك.",
            "All the custom styles are there already.",
        ),
        "protected settings require Word" => (
            "غيّر قيود التحرير المحمية في Word.",
            "Change password-protected or advanced editing restrictions in Word.",
        ),
        "protected Word only" => (
            "احفظ بصيغة Word للحفاظ على الحماية.",
            "Save as a Word document to retain protection.",
        ),
        "security changed" => (
            "احفظ لتطبيق الحماية. الاسترداد متوقف مع التشفير وحتى إعادة الفتح بعد تغيير القيود.",
            "Save to apply protection. Recovery is off for encrypted files and until you reopen after changing limits.",
        ),
        SIGNED => (
            "المستند موقّع رقميًا. اضغط Alt+F9 لعرض الحالة. إذا عدّلته أُزيل التوقيع عند الحفظ، كما يفعل Word.",
            "This document is digitally signed. Press Alt+F9 for status. If you edit it, the signature is removed when you save, as Word does.",
        ),
        SIGN_FIRST => (
            "المستند موقّع رقميًا، وأي تعديل يزيل التوقيع عند الحفظ. لم يُطبَّق هذا التعديل: كرّره للمتابعة.",
            "This document is digitally signed, and any edit removes the signature when you save. This edit was not made: make it again to go on.",
        ),
        SIGNATURE_REMOVED => (
            "حُفظ المستند وأُزيل توقيعه الرقمي، لأن المستند تغيّر بعد التوقيع.",
            "Saved. The digital signature was removed, because the document changed after it was signed.",
        ),
        RESTRICTED => (
            "فعّل كاتب المستند «تقييد التحرير» في Word، فيُفتح للقراءة فقط. يمكنك حفظ نسخة منه.",
            "The author turned on \"Restrict editing\" in Word, so this document opens read-only. You can save a copy of it.",
        ),
        "the recovered copy cannot be opened" => (
            "تعذّر فتح النسخة المستعادة. بقيت في مكانها.",
            "The recovered copy could not be opened. It was left in place.",
        ),
        "save as .docm" => (
            "يحتوي المستند على وحدات ماكرو. اختر اسمًا ينتهي بـ .docm",
            "The document has macros. Choose a name that ends with .docm",
        ),
        INSTALL_DIR_SAVE_ERROR => (
            "لا يمكن حفظ المستندات داخل مجلد تثبيت «نصوص» لأن التحديثات تستبدل هذا المجلد. اختر مجلدًا آخر مثل «المستندات».",
            "Documents cannot be saved inside the Nosos installation folder because updates replace it. Choose another folder such as Documents.",
        ),
        m if m.contains("content control") => (
            "هذا التعديل يقسم حقل نموذج في الملف. تراجع عنه ثم احفظ.",
            "This edit would split a form field in the file. Undo it, then save.",
        ),
        m if m.contains("split a field") => (
            "هذا التعديل يقسم حقلًا مثل جدول المحتويات. تراجع عنه ثم احفظ.",
            "This edit would split a field, such as a table of contents. Undo it, then save.",
        ),
        "this edit would delete an object the page does not show" => (
            "هذا التعديل يحذف عنصرًا لا يظهر في الصفحة، مثل مخطط. تراجع عنه ثم احفظ.",
            "This edit would delete an object that the page does not show, such as a chart. Undo it, then save.",
        ),
        "this edit would break a table inside a table cell" => (
            "هذا التعديل يفسد جدولًا داخل خلية. تراجع عنه ثم احفظ.",
            "This edit would break a table inside a cell. Undo it, then save.",
        ),
        "this edit would damage an object in the text" => (
            "هذا التعديل يفسد عنصرًا في النص. تراجع عنه ثم احفظ.",
            "This edit would damage an object in the text. Undo it, then save.",
        ),
        m if m.contains("saved into this file yet")
            || m.contains("cannot be edited safely")
            || m.contains("would not read back") =>
        {
            (
                "تعذّر حفظ هذا التعديل دون الإضرار بالملف، فلم يُكتب شيء. تراجع عن آخر تعديل ثم احفظ.",
                "This change could not be saved without harm to the file, so nothing was written. Undo the last edit, then save.",
            )
        }
        _ => return None,
    };
    Some(if arabic { ar } else { en })
}

fn model<T: 'static + Clone>(items: Vec<T>) -> ModelRc<T> {
    Rc::new(VecModel::from(items)).into()
}

fn render(page: &Page, scale: f32, dpr: f32, dark: i32) -> Result<(Image, bool)> {
    // job caps the raster at 15 million pixels and 8000 pixels per side.
    // If the extra detail exhausts a drawing budget, retry at the original zoom.
    let target = super::job(0, page, scale * dpr).scale;
    let base = target.min(super::part(scale * dpr, 1. / dpr));
    let draw = |k| super::display(page, k, &AtomicBool::new(false), dark);
    let rendered = if target > base {
        draw(target).ok().filter(|frame| !frame.partial)
    } else {
        None
    };
    let rendered = match rendered {
        Some(frame) => frame,
        None => draw(base)?,
    };
    let map = rendered.pixmap;
    let pixels = super::Pixels::clone_from_slice(map.data(), map.width(), map.height());
    Ok((Image::from_rgba8_premultiplied(pixels), rendered.partial))
}

fn doc_exceeds_page_limit(doc: &Document) -> bool {
    let explicit_breaks = doc
        .blocks
        .iter()
        .filter(|b| matches!(b, Block::Break))
        .count();
    explicit_breaks >= MAX_PAGES
}

fn init_layout(doc: &Document) -> Result<DocumentLayout> {
    init_visible(doc, false)
}
fn init_visible(doc: &Document, show_hidden: bool) -> Result<DocumentLayout> {
    let mut layout = DocumentLayout::with_hidden(doc, true, show_hidden)?;
    // Publish an exact page count and look at the entire file before enabling
    // edits. One that is too long stops early, and is shown read-only.
    layout.ensure_all(doc)?;
    Ok(layout)
}

impl EditorController {
    /// The editor of a document. One that cannot be edited without losing part
    /// of it is shown read-only, and the notice says why.
    pub fn new(edit: EditSession, source: Option<PathBuf>) -> Result<Self> {
        super::document_fonts()?;
        let layout = init_layout(edit.document())?;
        let first = layout.first_line();
        let view_only = if edit.ensure_editable().is_err() {
            Some(NOT_READ)
        } else if layout.layout_stopped() {
            Some(NOT_LAID_OUT)
        } else if first.is_none() {
            Some(NO_TEXT)
        } else {
            None
        };
        let mark = source.as_deref().map(Mark::of).unwrap_or_default();
        let doc = edit.document();
        let fresh = source.is_none() && doc.origin.is_none() && doc.odt_origin.is_none();
        let mut editor = Self {
            fresh,
            automation: false,
            show_hidden: false,
            edit,
            source,
            legacy_source: false,
            mark,
            restored: false,
            in_file: false,
            let_go: false,
            form: None,
            saved: None,
            layout,
            outline_dirty: true,
            outline_blocks: Vec::new(),
            cursor: Cursor::default(),
            typing: None,
            painter: Default::default(),
            macros: Default::default(),
            history: HashMap::new(),
            pieces: Default::default(),
            gesture: Default::default(),
            zoom: 100,
            frame: None,
            partial: false,
            clipboard: None,
            last_paste: None,
            stamp: None,
            protection: None,
            closing: false,
            naming: false,
            stuck: false,
            brought: false,
            hint: None,
            recovery: None,
            warned: false,
            copy_failure: None,
            copy_folder: None,
            save_refused: None,
            unwritten: None,
            copy: None,
            rtf_ask: None,
            rtf_answer: None,
            interrupted: None,
            signature_told: false,
            told: None,
            set_aside: grammar::Ignored::default(),
            shelf: organizer::Shelf::default(),
            signature_removed: false,
            restricted: false,
            security: security::Security::default(),
            settings: crate::settings::settings_folder(),
            corrections: Default::default(),
            corrected: None,
            offers: vec![],
            timer: None,
            updater: None,
            update_installing: Arc::new(AtomicBool::new(false)),
            update_install_dir: None,
            view_only,
            viewed: None,
            found: None,
            outcome: Default::default(),
            preview: None,
            refused: None,
            link: None,
            linking: None,
            photos: Default::default(),
            margins: Default::default(),
            flow: Default::default(),
            mode: Default::default(),
            before_reading: None,
            speech: Default::default(),
            spelling: Default::default(),
            symbols: Default::default(),
            merge: Default::default(),
            tables: Default::default(),
            resume: None,
            look: (false, false),
            turning: false,
            said: None,
            online: None,
            desktop: Desktop::default(),
            recent_folder: None,
            recent: Shown::default(),
            late: vec![],
        };
        if let Some((page, line)) = first {
            editor.go(page, line, 0, None, false)?;
        }
        editor.introduce();
        Ok(editor)
    }

    /// The editor of the file at `path`, whose content is `bytes`. Saving
    /// writes the file itself. A file that cannot be written, has a mismatched
    /// extension, or is a passing copy is saved under a new name instead; `copy`
    /// says that it is one, such as a mail attachment.
    pub fn for_file(edit: EditSession, path: PathBuf, bytes: &[u8], copy: bool) -> Result<Self> {
        Self::for_source(edit, path, bytes, copy, nosos_core::is_compound_file(bytes))
    }

    // The stamp always describes the bytes on disk, including for a decrypted
    // OOXML document whose on-disk container has the same magic as a .doc.
    fn for_source(
        edit: EditSession,
        path: PathBuf,
        bytes: &[u8],
        copy: bool,
        legacy: bool,
    ) -> Result<Self> {
        if !legacy && has_extension(&path, &["dotx", "dotm"]) && edit.document().origin.is_some() {
            let mut edit = edit;
            edit.mark_unsaved();
            let mut editor = Self::new(edit, None)?;
            editor.mark = Mark::of(&path);
            tracing::info!(
                rtl = editor.starts_rtl(),
                "New document created from Word template"
            );
            return Ok(editor);
        }
        if !legacy && has_extension(&path, &["ott"]) && edit.document().format.is_open_document() {
            let mut edit = edit;
            edit.set_format(DocumentFormat::OpenDocument);
            edit.mark_unsaved();
            let mut editor = Self::new(edit, None)?;
            editor.mark = Mark::of(&path);
            tracing::info!(
                rtl = editor.starts_rtl(),
                "New document created from OpenDocument template"
            );
            return Ok(editor);
        }
        if bytes.starts_with(b"{\\rtf") {
            tracing::info!("RTF document imported");
        }
        let mut editor = Self::new(edit, Some(path.clone()))?;
        editor.protection = if legacy {
            editor.legacy_source = true;
            tracing::info!("Imported legacy Word document as a copy");
            Some(Protection::Legacy)
        } else {
            Protection::of(&path, copy, editor.edit.document().format)
        };
        editor.stamp = editor.protection.is_none().then(|| FileStamp::of(bytes));
        if editor.protection.is_none() {
            // Saves of this file that ended with their program left these.
            // Looking for them must not hold up the window.
            std::thread::spawn(move || {
                if !crate::update::is_inside_managed_install_dir(&path) {
                    store::sweep(&path);
                }
            });
        }
        Ok(editor)
    }

    /// A blank document, telling that the file at `path` could not be opened
    /// and why.
    pub fn refused(rtl: bool, path: &Path, error: &'static str) -> Result<Self> {
        let mut editor = Self::new(EditSession::new_blank(rtl), None)?;
        editor.refuse(path, error);
        Ok(editor)
    }

    fn refuse(&mut self, path: &Path, error: &'static str) {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        tracing::warn!(kind = ?nosos_core::error_kind(error), "Document open refused");
        self.refused = Some((name, error));
        self.hint = Some(REFUSED);
    }

    /// The document an update closed, from its file as it is now, and where
    /// the user was in it: `view` is what the closed window told the updater.
    /// Without the file the window is blank, as in an interface that is Arabic
    /// or not (`rtl`), and names it.
    pub fn reopened(path: &Path, view: &str, rtl: bool) -> Result<Self> {
        let view = View::parse(view);
        let mut editor = Self::found_again(path, view.as_ref(), rtl)?;
        editor.resume = view.map(|view| View {
            // A blank document has nothing to scroll to.
            scroll: editor.source.as_ref().map_or((0., 0.), |_| view.scroll),
            ..view
        });
        Ok(editor)
    }

    fn found_again(path: &Path, view: Option<&View>, rtl: bool) -> Result<Self> {
        let Ok(bytes) = super::desktop::read(path) else {
            let mut editor = Self::refused(rtl, path, FILE_UNREADABLE)?;
            editor.hint = Some(NOT_REOPENED);
            return Ok(editor);
        };
        let copy = view.is_some_and(|view| view.copy);
        let mut editor = Self::from_file(path, &bytes, copy, rtl)
            .or_else(|error| Self::refused(rtl, path, error))?;
        if let (Some(view), Some(_)) = (view, &editor.source) {
            editor.go_back(view);
        }
        Ok(editor)
    }

    /// Tell that an update closed documents that did not come back.
    pub fn some_not_reopened(mut self) -> Self {
        if self.refused.is_none() {
            self.hint = Some(SOME_NOT_REOPENED);
        }
        self
    }

    /// Where the user is, for the window that shows the document again.
    fn view(&self, ui: &EditorWindow) -> View {
        let place = |at: DocPos| (at.block, at.offset);
        // A header that is open is closed then: back to the text.
        let cursor = self.body_cursor();
        View {
            older: None,
            copy: self.protection == Some(Protection::Copy),
            zoom: self.zoom,
            anchor: place(cursor.range.anchor),
            focus: place(cursor.range.focus),
            cell: cursor.cell,
            page: self.viewed.as_ref().map(|(page, _)| *page),
            scroll: (ui.get_reading_x(), ui.get_reading_y()),
        }
    }

    /// Put the caret, the selection and the zoom back. The file may have
    /// changed since: a place it no longer has is left out.
    fn go_back(&mut self, view: &View) {
        self.zoom = view.zoom.clamp(30, 250);
        let before = self.cursor;
        let place = |(block, offset)| DocPos::new(block, offset);
        self.cursor = Cursor {
            range: DocRange::new(place(view.anchor), place(view.focus)),
            cell: view.cell,
            ..Cursor::default()
        };
        let focus = self.cursor.range.focus;
        let anchor = self.cursor.range.anchor;
        let there = self.text().is_ok_and(|text| {
            let fits = |at: DocPos| {
                let same = at.block == focus.block;
                let blocks = &self.edit.document().blocks;
                let text = match blocks.get(at.block) {
                    Some(_) if same => Some(text.clone()),
                    Some(Block::Paragraph(_)) if view.cell.is_none() => {
                        self.edit.paragraph_text(at.block)
                    }
                    _ => None,
                };
                text.is_some_and(|text| text.is_char_boundary(at.offset))
                    && at.offset >= self.marker_at(at.block, view.cell)
            };
            fits(focus) && fits(anchor)
        });
        if !there || self.current().is_none() {
            self.cursor = before;
        }
        self.viewed = view
            .page
            .filter(|&page| self.layout.page(page).is_some())
            .map(|page| (page, 0..0));
    }

    /// How the editor picks a document, starts a window and opens a link.
    pub fn with_desktop(mut self, desktop: Desktop) -> Self {
        self.desktop = desktop;
        self
    }

    /// Keep the choices of the user in `folder`.
    #[doc(hidden)]
    pub fn with_settings(mut self, folder: &Path) -> Self {
        self.settings = Some(folder.to_owned());
        self
    }

    /// The folder the choices of the user are kept in.
    pub(crate) fn settings_kept_in(&self) -> Option<&Path> {
        self.settings.as_deref()
    }

    /// Keep the list of recent files in `folder`, the app's own data folder.
    pub fn with_recent(mut self, folder: &Path) -> Self {
        self.recent_folder = Some(folder.to_owned());
        self
    }

    /// Why the document cannot be edited here, in Arabic or English. `None`
    /// when it can.
    pub fn read_only_reason(&self, arabic: bool) -> Option<&'static str> {
        let reason = self.view_only.or(self.restricted.then_some(RESTRICTED))?;
        explained(reason, arabic)
    }

    /// Keep copies of unsaved work in `folder`, and offer what a window that
    /// did not get to close left there: of this file, or of any when none is
    /// open.
    pub fn with_recovery(mut self, folder: &Path) -> Self {
        self.offers = recovered(folder);
        self.only_own_offers();
        self.recovery = Recovery::start(folder);
        self.copy_folder = Some(folder.to_owned());
        if self.recovery.is_none() {
            self.warned = true;
            self.copy_failure = Some(Failure::Folder);
            self.hint = Some(NO_COPY);
        }
        self
    }

    fn introduce(&mut self) {
        let doc = self.edit.document();
        self.automation = doc.has_automation();
        if self.automation {
            self.log_exchange("automation", true);
        }
        self.security.signed = doc.is_signed();
        #[cfg(windows)]
        if self.security.signed {
            self.security.valid = doc
                .origin
                .as_ref()
                .and_then(|origin| security::verify(origin.bytes()));
        }
        self.security.mode = doc.restriction().unwrap_or_default();
        self.restricted = !self.security.mode.is_empty();
        self.signature_told = false;
        self.signature_removed = false;
        self.rtf_ask = None;
        self.rtf_answer = None;
        if self.restricted {
            self.hint = Some(RESTRICTED);
        } else if doc.is_signed() {
            self.hint = Some(SIGNED);
        } else if doc.undrawn {
            self.hint = Some("some objects are not shown");
        }
    }

    /// What to tell about a file that could not be opened.
    fn refused_text(&self, arabic: bool) -> String {
        use nosos_core::ErrorKind;
        let (name, error) = self.refused.as_ref().map_or(("", ""), |(n, e)| (n, e));
        match (error, arabic) {
            ("encrypted legacy Word document", true) => return "هذا المستند مشفّر. احفظ نسخة غير مشفّرة في Word ثم افتحها. لم يتغيّر الأصل.".into(),
            ("encrypted legacy Word document", false) => return "This Word file is encrypted. Save an unencrypted copy in Word and open that copy. The original is unchanged.".into(),
            ("unsupported legacy Word version" | "unsupported compound document", true) => return "يفتح نصوص ملفات ‎.doc من Word 97 إلى 2003. احفظ نسخة بصيغة ‎.docx ثم افتحها.".into(),
            ("unsupported legacy Word version" | "unsupported compound document", false) => return "Nosos reads Word 97–2003 .doc files. Save a .docx copy and open that copy.".into(),
            ("invalid text file", true) => return format!(
                "تعذّر فتح «\u{2068}{name}\u{2069}» لأن نصه ليس بترميز UTF-8 أو UTF-16. احفظه بترميز UTF-8 ثم افتحه. لم يتغيّر الملف."
            ),
            ("invalid text file", false) => return format!(
                "“\u{2068}{name}\u{2069}” is not UTF-8 or UTF-16 text. Save it as UTF-8, then open it again. The file hasn't been changed."
            ),
            _ => (),
        }
        match (nosos_core::error_kind(error), arabic) {
            (ErrorKind::Limit, true) => format!(
                "تعذّر فتح «\u{2068}{name}\u{2069}» لأنه أكبر أو أعقد مما يمكن عرضه. لم يتغيّر الملف."
            ),
            (ErrorKind::Limit, false) => format!(
                "“\u{2068}{name}\u{2069}” is too large or complex to open. The file hasn't been changed."
            ),
            (ErrorKind::Corrupt, true) => format!(
                "تعذّر فتح «\u{2068}{name}\u{2069}». قد يكون الملف تالفًا، أو ليس بصيغة يفتحها نصوص. لم يتغيّر الملف."
            ),
            (ErrorKind::Corrupt, false) => format!(
                "Couldn't open “\u{2068}{name}\u{2069}”. The file may be damaged, or isn't in a format that Nosos opens. It hasn't been changed."
            ),
            (_, true) => format!(
                "تعذّر فتح «\u{2068}{name}\u{2069}». يفتح نصوص ملفات Word ‏(.doc، .docx، .docm، .dotx، .dotm) وOpenDocument ‏(.odt، .fodt، .ott) وMarkdown ‏(.md) والنص العادي (.txt) والنص المنسق (.rtf). لم يتغيّر الملف."
            ),
            (_, false) => format!(
                "Couldn't open “\u{2068}{name}\u{2069}”. Nosos opens Word (.doc, .docx, .docm, .dotx, .dotm), OpenDocument (.odt, .fodt, .ott), Markdown (.md), plain text (.txt) and Rich Text (.rtf) files. The file hasn't been changed."
            ),
        }
    }

    /// What to tell about documents an update closed and did not bring back.
    fn not_reopened(&self, arabic: bool) -> String {
        // The name keeps its own direction and does not turn the sentence.
        match (&self.refused, arabic) {
            (Some((name, _)), true) => {
                format!(
                    "تعذّر فتح «\u{2068}{name}\u{2069}» من جديد بعد التحديث. ربما نُقل الملف أو حُذف."
                )
            }
            (Some((name, _)), false) => {
                format!(
                    "Couldn't reopen “\u{2068}{name}\u{2069}” after the update. The file may have been moved or deleted."
                )
            }
            (None, true) => "تعذّر فتح بعض المستندات من جديد بعد التحديث.".into(),
            (None, false) => "Some documents could not be reopened after the update.".into(),
        }
    }

    /// What to tell when no recovery copy can be kept, with the reason.
    fn no_copy(&self, arabic: bool) -> String {
        let folder = self
            .copy_folder
            .as_deref()
            .map_or_else(String::new, |f| f.to_string_lossy().into_owned());
        let because = match self.copy_failure {
            Some(Failure::Document(reason)) => {
                let why = explained(reason, arabic).map_or(reason, |text| text);
                if arabic {
                    format!("لأن المستند لا يمكن كتابته الآن كملف Word: {why}")
                } else {
                    format!("because it cannot be written as a Word file now: {why}")
                }
            }
            Some(Failure::Folder) | None => {
                if arabic {
                    format!("لأن مجلد النسخ الاحتياطية لا يقبل الكتابة: {folder}")
                } else {
                    format!("because the recovery folder cannot be written to: {folder}")
                }
            }
        };
        if arabic {
            format!("لا يمكن الاحتفاظ بنسخة احتياطية من هذا المستند، {because}. احفظ عملك كثيرًا.")
        } else {
            format!(
                "No recovery copy can be kept of this document, {because}. Save your work often."
            )
        }
    }

    /// The file the document was saved to last, or opened from.
    fn place(&self) -> Option<&Path> {
        self.saved.as_deref().or(self.source.as_deref())
    }

    fn is_in_managed_install_dir(&self, path: &Path) -> bool {
        crate::update::is_inside_managed_install_dir(path)
            || self
                .update_install_dir
                .as_deref()
                .is_some_and(|dir| crate::update::is_path_inside_dir(path, dir))
    }

    /// Copy unsaved work for recovery, or remove a copy that has no use.
    fn keep_copy(&mut self) -> bool {
        if self.security.password.is_some()
            || self.security.changed
            || self.security.override_mode
            || !self.security.comments.is_empty()
        {
            return false;
        }
        let place = self.place().map(Path::to_owned);
        if self.recovery.is_none() {
            return false;
        }
        let dirty = self.dirty();
        let mark = self.mark_of_work();
        let (whole, part) = self.whole();
        let Some(mut recovery) = self.recovery.take() else {
            return false;
        };
        // A copy that is still on offer is not replaced by a new one.
        if dirty {
            // An update that was called off leaves the changes where they are.
            self.let_go = false;
            // One that fails after this is told again.
            if recovery.is_whole() {
                self.warned = false;
            }
            let edit = whole.as_ref().unwrap_or_else(|| self.body());
            recovery.copy_with(edit, part, place.as_deref(), self.stamp, &mark);
        } else {
            recovery.clear();
        }
        let failure = recovery.failed();
        self.recovery = Some(recovery);
        let warn = failure.is_some() && !self.warned;
        if warn {
            self.warned = true;
            self.copy_failure = failure;
            self.hint = Some(NO_COPY);
        }
        warn
    }

    /// The session of the computer ends: a copy of unsaved work is written when
    /// this returns, or `left` is over. Whether nothing is missing. It asks
    /// nothing, and the window can go on after it.
    ///
    /// Words that wait for the dictionary are kept too. Another program can
    /// hold it for long, so the copy of the document does not wait for them.
    pub fn keep_now(editor: &RefCell<Self>, ui: &EditorWindow, left: Duration) -> bool {
        let start = std::time::Instant::now();
        // In the middle of a command, the last regular copy is what is left.
        let Ok(mut held) = editor.try_borrow_mut() else {
            return false;
        };
        // An update that closes the window has asked about the changes.
        if held.is_update_installing(ui) {
            return held.keep_waiting(left).is_ok();
        }
        drop(held);
        // The word that the input method has not finished is typed text too.
        // One that the document did not take is missing.
        let composed = ui.invoke_flush_composition();
        let composed = Self::settle(editor, ui) && composed;
        let Ok(mut held) = editor.try_borrow_mut() else {
            return false;
        };
        held.stuck = !composed;
        if !ui.get_unsaved_open() {
            held.brought = ui.get_brought_in();
        }
        let rest = || left.saturating_sub(start.elapsed());
        // What the user let go is not kept, as at the end of the window. After an
        // update that was called off, the window is still there and so is the work.
        let is_let_go = held.let_go && !ui.window().is_visible();
        if is_let_go || !held.dirty() {
            return held.keep_waiting(rest()).is_ok() && composed;
        }
        // One try now, and the time that the copy leaves after it.
        let mut words = held.keep_waiting(Duration::ZERO);
        let kept = held.copy_now(rest());
        if words == Err(crate::settings::WORDS_IN_USE) {
            words = held.keep_waiting(rest());
        }
        kept && words.is_ok() && composed
    }

    fn mark_of_work(&self) -> Mark {
        let file = self.place().filter(|_| self.in_file);
        file.map_or_else(|| self.mark.clone(), |file| self.mark.now(file))
    }

    /// Write a copy of the document as it is now. Whether all of it is there.
    fn copy_now(&mut self, left: Duration) -> bool {
        if self.security.password.is_some()
            || self.security.changed
            || self.security.override_mode
            || !self.security.comments.is_empty()
        {
            return false;
        }
        let place = self.place().map(Path::to_owned);
        let mark = self.mark_of_work();
        let (whole, part) = self.whole();
        // A header that does not go into the document is not in the copy.
        let complete = whole.is_some() || part == 0;
        let Some(mut recovery) = self.recovery.take() else {
            return false;
        };
        let edit = whole.as_ref().unwrap_or_else(|| self.body());
        let kept = recovery.copy_now(edit, part, place.as_deref(), self.stamp, &mark, left);
        self.recovery = Some(recovery);
        kept && complete
    }

    fn offer(&self, ui: &EditorWindow) {
        if self.security.pending.is_some() {
            ui.set_dialog("password-open".into());
            ui.invoke_focus_dialog();
            return;
        }
        match self.offers.first() {
            Some(found) => {
                let name = found.path.as_deref().and_then(Path::file_name).map_or_else(
                    || untitled(ui.get_ui_rtl()).to_owned(),
                    |n| n.to_string_lossy().into_owned(),
                );
                let arabic = ui.get_ui_rtl();
                ui.set_recovered(format!("{name} · {}", ago(found.when, arabic)).into());
                ui.set_recovered_folder(found.folder(arabic).unwrap_or_default().into());
                ui.set_dialog("recover".into());
            }
            None if ui.get_dialog() == "recover" => ui.set_dialog("".into()),
            None => (),
        }
    }

    /// Show the work on offer in place of what is open.
    fn restore(&mut self) -> Result<()> {
        if self.offers.is_empty() {
            return Ok(());
        }
        const ERROR: &str = "the recovered copy cannot be opened";
        let bytes = self.offers[0].read().ok_or(ERROR)?;
        let mut edit = EditSession::open(&bytes).map_err(|_| ERROR)?;
        // The copy is a package. The file it belongs to is still what it was.
        if let Some(path) = self.offers[0].path.as_deref() {
            let format = format_of(path);
            let own = !format.is_open_document() || edit.document().odt_origin.is_some();
            if format != DocumentFormat::Word && own {
                edit.set_format(format)
            }
            if format == DocumentFormat::RichText {
                // The copy does not say what was not read from its file.
                if let Ok(rtf) = crate::desktop::read(path) {
                    edit.belongs_to_rtf(&rtf)
                }
            }
        }
        edit.ensure_editable().map_err(|_| ERROR)?;
        let layout = init_layout(edit.document()).map_err(|_| ERROR)?;
        if layout.layout_stopped() {
            return Err(ERROR);
        }
        let (p0, l0) = layout.first_line().ok_or(ERROR)?;
        edit.mark_unsaved();
        let found = self.offers.remove(0);
        self.security = security::Security::default();
        self.edit = edit;
        self.layout = layout;
        self.show_hidden = false;
        self.found = None;
        self.outline_dirty = true;
        self.cursor = Cursor::default();
        self.typing = None;
        self.history.clear();
        self.frame = None;
        self.flow.forget();
        self.preview = None;
        self.view_only = None;
        self.viewed = None;
        self.saved = None;
        // The file it belongs to may have changed since. The stamp tells, so
        // that a save does not undo that.
        self.stamp = found.stamp;
        self.source = found.path.clone();
        self.legacy_source = false;
        self.mark = found.mark();
        self.restored = true;
        self.in_file = false;
        self.fresh = self.source.is_none();
        self.protection = self.source.as_deref().and_then(|path| {
            Protection::of(path, found.stamp.is_none(), self.edit.document().format)
        });
        let lost = found.lost.clone();
        self.recovery = Some(found.adopt());
        self.offers.clear();
        self.introduce();
        if let Some(lost) = lost {
            self.copy = Some(PlainCopy {
                bytes: vec![],
                lost,
            });
            self.hint = Some(COPY_RESTORED);
        }
        self.go(p0, l0, 0, None, false)
    }

    pub fn session(&self) -> &EditSession {
        self.body()
    }

    fn is_update_installing(&self, ui: &EditorWindow) -> bool {
        self.update_installing.load(Ordering::SeqCst) || ui.get_update_installing()
    }

    pub fn attach(self, ui: &EditorWindow) -> Rc<RefCell<Self>> {
        self.attach_with_update_hook(ui, crate::update::attach_editor)
    }

    /// Exercise the editor with an isolated update configuration and driver.
    #[doc(hidden)]
    pub fn attach_with_update_driver(
        self,
        ui: &EditorWindow,
        config: maktab_kit::update::UpdateConfig,
        installed: bool,
        make: impl FnOnce(
            maktab_kit::update::UpdateConfig,
            bool,
            crate::update::EditorHost,
        )
            -> std::result::Result<crate::update::Driver, maktab_kit::update::UpdateError>,
    ) -> Rc<RefCell<Self>> {
        self.attach_with_update_hook(ui, move |ui, installing, guards| {
            crate::update::attach_editor_with_driver(
                ui, config, installed, installing, guards, make,
            )
        })
    }

    fn attach_with_update_hook(
        mut self,
        ui: &EditorWindow,
        attach_updater: impl FnOnce(&EditorWindow, Arc<AtomicBool>, HostGuards) -> Option<UpdateHandle>,
    ) -> Rc<RefCell<Self>> {
        maktab_kit::install_page_view!(ui, Nosos, crate);
        maktab_kit::install_unsaved! { ui: ui, types: crate }
        if settings::active() {
            self.corrections = autocorrect::Options::load(self.settings.as_deref());
        }
        if let Some(look) = settings::look() {
            ui.set_ui_rtl(look.rtl);
            ui.set_dark(look.dark);
        } else {
            // A host that did not start the shared settings. The page is dark in
            // the dark theme, and another choice is for this window only.
            let view = ui.global::<crate::PageView>();
            view.set_choice(1);
            view.on_remember(|_| {});
        }
        ui.set_version(env!("CARGO_PKG_VERSION").into());
        ui.set_licenses(format!("{NOTICES}\n\n{}", nosos_spell::NOTICES).into());
        // A file the user opened is a recent one. A passing copy is not, and
        // neither is one an update closed: it is in the list already.
        let recent = self
            .source
            .clone()
            .filter(|_| self.resume.is_none() && self.protection != Some(Protection::Copy));
        if let Some(view) = self.resume.take() {
            ui.invoke_restore_reading(view.scroll.0, view.scroll.1);
        }
        ui.set_tiles(self.flow.tiles());
        self.look = (ui.get_ui_rtl(), ui.get_dark());
        self.tell_interrupted(ui.get_ui_rtl());
        self.sync(ui, None);
        self.offer(ui);
        let installing_flag = self.update_installing.clone();
        let folder = self.recent_folder.clone();
        let shared = Rc::new(RefCell::new(self));
        let shown = {
            let shared = shared.clone();
            maktab_kit::install_recent_files!(ui, crate, folder, move |ui: &EditorWindow, path| {
                Self::open_files(&shared, ui, vec![path])
            })
        };
        if let Some(path) = recent {
            shown.opened(&path);
        }
        shared.borrow_mut().recent = shown;
        if shared.borrow().recovery.is_some() {
            let timer = slint::Timer::default();
            let (editor, weak) = (Rc::downgrade(&shared), ui.as_weak());
            timer.start(slint::TimerMode::Repeated, COPY_EVERY, move || {
                let (Some(editor), Some(ui)) = (editor.upgrade(), weak.upgrade()) else {
                    return;
                };
                // A command that is running has its turn first.
                let Ok(mut editor) = editor.try_borrow_mut() else {
                    return;
                };
                if editor.is_update_installing(&ui) {
                    return;
                }
                let copied = editor.keep_copy();
                let told = editor.words_later();
                if copied || told.is_some() {
                    editor.sync(&ui, told);
                }
            });
            shared.borrow_mut().timer = Some(timer);
        }
        let c = shared.clone();
        let weak = ui.as_weak();
        let review = RefCell::new(review::Preview::default());
        ui.on_command(move |cmd, arg| {
            if let Some(ui) = weak.upgrade() {
                if cmd == "print" {
                    // Opening it again would end the job that is running.
                    if ui.global::<crate::PrintState>().get_open() {
                        return;
                    }
                    let mut editor = c.borrow_mut();
                    if editor.is_update_installing(&ui) {
                        return;
                    }
                    // The document is printed, not the header that is open.
                    if editor.in_margin() {
                        let closed = editor.close_margin();
                        editor.sync(&ui, closed.err());
                        if closed.is_err() {
                            return;
                        }
                    }
                    drop(editor);
                    crate::print::open(&ui, Rc::downgrade(&c));
                    return;
                }
                // The choice is for every window of every Maktab app. It comes
                // back through `follow_look`, so the editor is not held.
                match cmd.as_str() {
                    "toggle-theme" => {
                        settings::toggle_theme();
                        return;
                    }
                    "toggle-language" => {
                        settings::toggle_language();
                        return;
                    }
                    _ => {}
                }
                // The window closes for an update and lets the changes go. The
                // updater asks the editor for its place, so it is not held.
                if cmd == "discard" && ui.get_asking_update() {
                    let updater = c.borrow().updater.clone();
                    if let Some(updater) = updater {
                        updater.discard_for_update();
                    }
                    return;
                }
                if cmd == "open" && c.borrow().desktop.pick {
                    if !c.borrow().is_update_installing(&ui) {
                        Self::pick_files(&c, &ui);
                    }
                    return;
                }
                if cmd == "file-browse" {
                    if !c.borrow().is_update_installing(&ui) {
                        Self::browse_exchange(&c, &ui, &arg);
                    }
                    return;
                }
                if c.borrow().asks_picture(&cmd) {
                    if !c.borrow().is_update_installing(&ui) {
                        Self::pick_picture(&c, &ui, &cmd);
                    }
                    return;
                }
                let mut editor = c.borrow_mut();
                if editor.is_update_installing(&ui) {
                    if cmd.as_str() != "refresh" {
                        tracing::debug!(
                            cmd = %cmd,
                            "blocked editor command while update installation is in progress"
                        );
                    }
                    return;
                }
                if matches!(
                    cmd.as_str(),
                    "speech-poll" | "speech-stop" | "read-aloud" | "dictate"
                ) {
                    editor.speech_command(&ui, &cmd);
                    return;
                }
                if cmd == "pane-change" {
                    editor.log_feature("window panes");
                    return;
                }
                if cmd == "math-preview" {
                    if arg == "source" {
                        research::source_preview(&ui);
                    } else {
                        research::preview(&ui, arg == "gallery");
                    }
                    return;
                }
                if cmd == "ruler-preview" {
                    ui.set_ruler_preview(editor.ruler_preview(&ui, &arg).unwrap_or_default());
                    return;
                }
                if matches!(
                    cmd.as_str(),
                    "accept-change" | "reject-change" | "accept-all" | "reject-all"
                ) {
                    let index = cmd
                        .ends_with("-change")
                        .then_some(ui.get_review_index().max(0) as usize);
                    let result = editor.transact(|e| {
                        if e.in_margin() || e.restricted {
                            return Err(RESTRICTED);
                        }
                        e.edit.decide_changes(index, cmd.starts_with("accept"))?;
                        e.caret_at(DocPos::default());
                        Ok(())
                    });
                    editor.sync(&ui, result.err());
                    if result.is_ok() && ui.get_dialog() == "review" {
                        if let Err(err) = review.borrow_mut().show(
                            &ui,
                            editor.body().document(),
                            &ui.get_review_mode().to_string(),
                        ) {
                            editor.sync(&ui, Some(err));
                        }
                    }
                    return;
                }
                if cmd == "review" {
                    if let Err(error) =
                        review
                            .borrow_mut()
                            .show(&ui, editor.body().document(), &arg)
                    {
                        editor.sync(&ui, Some(error));
                    }
                    return;
                }
                if cmd == "refresh" && ui.get_dialog() != "review" {
                    review.replace(review::Preview::default());
                }
                // A word list was read. The rest of the window is as it was.
                if cmd == "spelling-ready" {
                    editor.mark_spelling(&ui);
                    return;
                }
                // Another group of characters, or words to find them by.
                if cmd == "symbols-show" {
                    editor.show_symbols(&ui);
                    return;
                }
                // Another script, or words to find a font by.
                if cmd == "fonts-show" {
                    editor.show_fonts(&ui);
                    return;
                }
                // Words to find a style by.
                if cmd == "styles-show" {
                    if let Err(error) = editor.show_styles(&ui) {
                        editor.sync(&ui, Some(error));
                    }
                    return;
                }
                // The words to choose from came.
                if cmd == "spelling-words" {
                    editor.take_answers();
                    ui.set_spelling(editor.spelling_state());
                    return;
                }
                // Do not re-publish the editing state: that would scroll the
                // viewport back to the caret, even when it is off screen.
                if cmd == "paper-preview" {
                    if let Some(old) = editor.frame {
                        let mode = ui.global::<crate::PageView>().get_active();
                        let key = (old.0, old.1, old.2, mode, ui.window().scale_factor());
                        if key != old {
                            let cached = editor.preview.take().filter(|(k, _)| *k == key);
                            let next = cached.map(|(_, image)| image).or_else(|| {
                                render(
                                    editor.layout.page(old.1)?,
                                    old.2 as f32 * 0.0124,
                                    key.4,
                                    mode,
                                )
                                .ok()
                                .map(|v| v.0)
                            });
                            if let Some(image) = next {
                                // Only retain a second palette at the same DPI, up to 16 MiB.
                                let paper = ui.get_paper();
                                let size = paper.size();
                                if old.4 == key.4 && size.width * size.height <= 4 * 1024 * 1024 {
                                    editor.preview = Some((old, paper));
                                }
                                ui.set_paper(image);
                                editor.frame = Some(key);
                            }
                            editor.repaint(&ui);
                        }
                    }
                    return;
                }
                let before = editor.before_step();
                let apart = editor
                    .page_command(&ui, &cmd, &arg)
                    .or_else(|| editor.flow_command(&cmd, &arg))
                    .or_else(|| editor.spelling_command(&ui, &cmd, &arg));
                let error = match apart {
                    Some(result) => result.err(),
                    None => editor.typed_command(&ui, &cmd, &arg).err(),
                };
                if let Some(before) = before.filter(|_| error.is_none()) {
                    editor.record(&ui, &cmd, &arg, before);
                }
                // The next match is looked for once the page is laid out anew.
                let error = error.or_else(|| {
                    if cmd != "replace" {
                        return None;
                    }
                    let words = ui.get_find_text();
                    editor.transact(|e| e.find(&ui, &words, false)).err()
                });
                if error.is_none() && matches!(cmd.as_str(), "accessibility" | "access-fix") {
                    editor.show_accessibility(&ui, cmd == "accessibility");
                }
                editor.sync(&ui, error);
                if cmd == "file-apply"
                    && error.is_none()
                    && editor.desktop.pick
                    && matches!(ui.get_file_task().as_str(), "compare" | "combine")
                {
                    let output = PathBuf::from(ui.get_file_output().trim());
                    drop(editor);
                    Self::open_files(&c, &ui, vec![output]);
                    return;
                }
                if cmd == "file-tools" && arg == "clean" && error.is_none() && editor.desktop.pick {
                    drop(editor);
                    Self::browse_exchange(&c, &ui, "clean");
                    return;
                }
                let asks = match cmd.as_str() {
                    "save" | "save-as" | "save-close" => ui.get_dialog() == "save",
                    "export" => ui.get_dialog() == "export",
                    _ => false,
                };
                if asks && editor.desktop.pick {
                    drop(editor);
                    Self::pick_place(&c, &ui);
                }
            }
        });
        let c = shared.clone();
        let weak = ui.as_weak();
        ui.on_input_edited(move |text, caret| {
            if let Some(ui) = weak.upgrade() {
                let mut editor = c.borrow_mut();
                if editor.is_update_installing(&ui) {
                    tracing::debug!(
                        "blocked editor input edit while update installation is in progress"
                    );
                    if let Ok(current) = editor.text() {
                        let anchor = editor.input_anchor(current.len());
                        ui.invoke_sync_input(
                            current.into(),
                            anchor as i32,
                            editor.cursor.range.focus.offset as i32,
                        );
                    }
                    return;
                }
                let before = editor.cursor.range.ordered().0;
                editor.corrected = None;
                let error = editor
                    .transact(|e| e.input_edited(text.as_str(), caret))
                    .err();
                if error.is_none() && editor.cursor.range.focus.offset > before.offset {
                    editor.correct(&ui, None);
                }
                editor.spelling.typing = true;
                editor.sync(&ui, error);
            }
        });
        let c = shared.clone();
        let weak = ui.as_weak();
        ui.on_select_offsets(move |anchor, caret| {
            if let Some(ui) = weak.upgrade() {
                let mut editor = c.borrow_mut();
                if editor.is_update_installing(&ui) {
                    tracing::debug!(
                        "blocked editor selection update while update installation is in progress"
                    );
                    return;
                }
                let error = editor.select_offsets(anchor, caret).err();
                editor.spelling.typing = false;
                editor.sync(&ui, error);
            }
        });
        let c = shared.clone();
        let weak = ui.as_weak();
        ui.on_piece_hit(move |page, x, y, mode| {
            if let Some(ui) = weak.upgrade() {
                let mut editor = c.borrow_mut();
                if editor.is_update_installing(&ui) {
                    return;
                }
                if mode == "end" {
                    editor.gesture = Default::default();
                    return;
                }
                let error = editor.pointer(page as usize, x, y, mode.as_str()).err();
                editor.sync(&ui, error);
            }
        });
        let c = shared.clone();
        let weak = ui.as_weak();
        ui.on_hit(move |page, x, y, extend| {
            if let Some(ui) = weak.upgrade() {
                let mut editor = c.borrow_mut();
                if editor.is_update_installing(&ui) {
                    tracing::debug!(
                        "blocked editor pointer hit while update installation is in progress"
                    );
                    return;
                }
                let error = editor.drag(page as usize, x, y, extend).err();
                editor.spelling.typing = false;
                editor.sync(&ui, error);
            }
        });
        let c = shared.clone();
        let weak = ui.as_weak();
        ui.on_link_at(move |page, x, y| {
            if let Some(ui) = weak.upgrade() {
                let mut editor = c.borrow_mut();
                if editor.is_update_installing(&ui) {
                    return;
                }
                let error = editor.link_at(&ui, page as usize, x, y).err();
                editor.sync(&ui, error);
            }
        });
        let c = shared.clone();
        ui.on_page_at(move |x, y| {
            c.try_borrow()
                .map_or_else(|_| Default::default(), |editor| editor.page_at(x, y))
        });
        let c = shared.clone();
        let weak = ui.as_weak();
        ui.on_scrolled(move |y, width, height| {
            // While a command runs it tells the window itself what to show.
            if let (Some(ui), Ok(mut editor)) = (weak.upgrade(), c.try_borrow_mut()) {
                editor.scrolled(&ui, y, width, height);
            }
        });
        let c = shared.clone();
        let weak = ui.as_weak();
        ui.on_second_scroll(move |top, height| {
            if let (Some(ui), Ok(mut editor)) = (weak.upgrade(), c.try_borrow_mut()) {
                editor.second_scroll(&ui, top, height);
            }
        });
        let c = shared.clone();
        let weak = ui.as_weak();
        ui.on_draw_next(move || {
            if let (Some(ui), Ok(mut editor)) = (weak.upgrade(), c.try_borrow_mut()) {
                // The notice about a page that is not drawn in full, unless
                // the window has something else to say.
                if editor.draw_next(&ui) && ui.get_notice().is_empty() {
                    editor.sync(&ui, None);
                }
            }
        });
        let c = shared.clone();
        let weak = ui.as_weak();
        ui.on_thumbnail(move |i, dark, _| {
            let mode = if dark {
                weak.upgrade()
                    .map_or(0, |ui| ui.global::<crate::PageView>().get_active())
            } else {
                0
            };
            c.try_borrow()
                .ok()
                .and_then(|e| {
                    let page = e.sheet(i as usize)?;
                    let dpr = weak.upgrade()?.window().scale_factor();
                    let (image, partial) = render(page, 132. / page.width, dpr, mode).ok()?;
                    (!partial).then_some(image)
                })
                .unwrap_or_default()
        });
        inks::attach(ui);
        ui.on_filter_commands(|all, query| super::chrome::filter(&all, &query));
        ui.on_order_commands(|found, query| super::chrome::order(found, &query));
        super::chrome::attach(ui);
        let guards = Self::guards(&shared, ui);
        if let Some(handle) = attach_updater(ui, installing_flag.clone(), guards) {
            let mut editor = shared.borrow_mut();
            editor.update_install_dir = Some(handle.install_dir().to_path_buf());
            editor.updater = Some(Rc::new(handle));
        }
        let weak = ui.as_weak();
        let c_close = Rc::downgrade(&shared);
        ui.window().on_close_requested(move || {
            if let Some(ui) = weak.upgrade() {
                let updater = c_close
                    .upgrade()
                    .and_then(|editor| editor.try_borrow().ok()?.updater.clone());
                if let Some(updater) = &updater {
                    if !updater.may_close() {
                        return CloseRequestResponse::KeepWindowShown;
                    }
                }
                // A window that agreed to close for an update has nothing left
                // to save, and takes no more input.
                let agreed = updater.as_ref().is_some_and(|updater| updater.is_frozen());
                // A job on its way to the printer: the print window asks first.
                if !agreed && crate::print_window::hold_close(&ui) {
                    return CloseRequestResponse::KeepWindowShown;
                }
                if !agreed && !ui.invoke_flush_composition() {
                    return CloseRequestResponse::KeepWindowShown;
                }
                // What a dialog or a field has is asked about too, or stays with
                // the reason.
                let settled = agreed
                    || c_close
                        .upgrade()
                        .is_none_or(|editor| Self::settle(&editor, &ui));
                if !settled {
                    crate::update::raise(&ui);
                    return CloseRequestResponse::KeepWindowShown;
                }
                if agreed || !ui.get_state().dirty {
                    if let Some(updater) = &updater {
                        updater.shutdown();
                    }
                    return CloseRequestResponse::HideWindow;
                }
                // Neither the print window nor an open menu may cover the question.
                let print = ui.global::<crate::PrintState>();
                if print.get_open() {
                    print.invoke_close();
                }
                maktab_kit::window::close_popups(ui.window());
                ui.invoke_ask_unsaved();
                CloseRequestResponse::KeepWindowShown
            } else {
                CloseRequestResponse::HideWindow
            }
        });
        if settings::active() {
            crate::shared::install(ui, &Rc::downgrade(&shared));
        }
        shared
    }

    /// The shared settings gave the window a language and a theme. The words
    /// the editor put on screen, and a document that is still blank, follow.
    pub(crate) fn follow_look(shared: &Weak<RefCell<Self>>, ui: &EditorWindow) {
        let Some(editor) = shared.upgrade() else {
            return;
        };
        let look = (ui.get_ui_rtl(), ui.get_dark());
        // A command that is running, and a word the input method has not
        // finished, have their turn first.
        let later = || Self::again(shared, ui, Self::follow_look);
        let Ok(mut editor) = editor.try_borrow_mut() else {
            later();
            return;
        };
        let changed = editor.look != look;
        if !changed && !editor.turning {
            return;
        }
        if editor.is_update_installing(ui) || ui.get_has_composition() {
            later();
            return;
        }
        let dialog = ui.get_dialog();
        if editor.look.0 != look.0 {
            editor.turning = true;
            if dialog == "symbols" {
                let chosen = ui.get_symbol_chosen();
                editor.show_symbols(ui);
                ui.set_symbol_chosen(chosen);
            } else if dialog == "fonts" {
                ui.set_font_missing(editor.missing_fonts(look.0).into());
            } else if dialog == "styles" {
                // The list is as it was if it cannot be filled again.
                let _ = editor.show_styles(ui);
            } else if dialog == "colors" {
                let chosen = ui.get_ink_chosen();
                editor.show_inks(ui);
                ui.set_ink_chosen(chosen);
            } else if dialog == "paragraph" {
                let same = editor.form == forms::values(ui);
                Self::turn_paragraph_form(ui, look.0);
                if same {
                    editor.note_form(ui)
                }
            }
        }
        editor.look = look;
        // A dialog is about the document as it is: a blank one turns after it.
        if editor.turning && !dialog.is_empty() {
            later();
            if !changed {
                return;
            }
        }
        // What went wrong and may not have been read yet stays.
        let said = editor.said.take();
        let mut error = None;
        if editor.turning && dialog.is_empty() {
            editor.turning = false;
            error = editor.transact(|e| e.follow_language(look.0)).err();
        }
        editor.sync(ui, error.or(said.as_deref()));
    }

    /// Try again soon, when the window is less busy.
    fn again(
        shared: &Weak<RefCell<Self>>,
        ui: &EditorWindow,
        what: fn(&Weak<RefCell<Self>>, &EditorWindow),
    ) {
        let (shared, ui) = (shared.clone(), ui.as_weak());
        slint::Timer::single_shot(LOOK_AGAIN, move || {
            if let Some(ui) = ui.upgrade() {
                what(&shared, &ui);
            }
        });
    }

    /// Help has a link to the website: ask here before it is opened. A dialog
    /// that is open is answered first. After the answer the user types on where
    /// they were.
    pub(crate) fn ask_online(shared: &Weak<RefCell<Self>>, ui: &EditorWindow, address: &str) {
        let Some(editor) = shared.upgrade() else {
            return;
        };
        // It is asked already.
        if ui.get_dialog() == "link" && ui.get_destination() == address {
            return;
        }
        let Ok(mut editor) = editor.try_borrow_mut() else {
            return;
        };
        let waits = editor.online.replace(address.to_owned()).is_some();
        drop(editor);
        if !waits {
            Self::ask_waiting(shared, ui);
        }
    }

    fn ask_waiting(shared: &Weak<RefCell<Self>>, ui: &EditorWindow) {
        let Some(editor) = shared.upgrade() else {
            return;
        };
        let missing = ui.global::<crate::RecentFiles>().get_missing();
        let printing = ui.global::<crate::PrintState>().get_open();
        let free = ui.get_dialog().is_empty() && missing.is_empty() && !printing;
        if !free || !ui.invoke_flush_composition() {
            Self::again(shared, ui, Self::ask_waiting);
            return;
        }
        let Ok(mut editor) = editor.try_borrow_mut() else {
            Self::again(shared, ui, Self::ask_waiting);
            return;
        };
        let address = editor.online.take();
        if editor.is_update_installing(ui) {
            return;
        }
        if let Some(address) = address {
            let error = editor.ask_link(ui, address).err();
            editor.sync(ui, error);
            drop(editor);
            ui.invoke_focus_question();
        }
    }

    /// What an update asks of this window.
    fn guards(shared: &Rc<RefCell<Self>>, ui: &EditorWindow) -> HostGuards {
        let weak = Rc::downgrade(shared);
        let window = ui.as_weak();
        let document = {
            let weak = weak.clone();
            move || {
                let (editor, ui) = (weak.upgrade()?, window.upgrade()?);
                let editor = editor.try_borrow().ok()?;
                let path = std::path::absolute(editor.place()?).ok()?;
                Some((path, editor.view(&ui).to_string()))
            }
        };
        let changed = weak.clone();
        let busy = weak.clone();
        let asked = weak.clone();
        let window = ui.as_weak();
        let settle = move || {
            let both = asked.upgrade().zip(window.upgrade());
            both.is_none_or(|(editor, ui)| Self::settle(&editor, &ui))
        };
        let printing = ui.as_weak();
        HostGuards {
            document: Box::new(document),
            settle: Box::new(settle),
            has_unsaved_changes: Box::new(move || {
                changed
                    .upgrade()
                    .is_some_and(|editor| editor.try_borrow().map_or(true, |editor| editor.dirty()))
            }),
            is_busy: Box::new(move || {
                files::asking()
                    || printing.upgrade().is_some_and(|ui| crate::print::busy(&ui))
                    || busy
                        .upgrade()
                        .is_some_and(|editor| editor.try_borrow_mut().is_err())
            }),
            agreed: Box::new(move || {
                // On macOS and Linux the updating window becomes the new
                // version without closing first. Changes the user let go must
                // not be offered there. If the update is called off, the next
                // copy brings this one back.
                let Some(editor) = weak.upgrade() else {
                    return;
                };
                if let Ok(mut editor) = editor.try_borrow_mut() {
                    editor.let_go = true;
                    if let Some(recovery) = &mut editor.recovery {
                        recovery.clear();
                    }
                };
            }),
        }
    }

    fn cursor_page_hint(&self) -> usize {
        self.current().map_or(0, |(p, _)| p)
    }

    // Mutate in place with O(touched blocks) rollback so typing on a 1,000-page
    // document never clones the whole document or re-lays untouched pages.
    fn transact(&mut self, apply: impl FnOnce(&mut Self) -> Result<()>) -> Result<()> {
        if self.update_installing.load(Ordering::SeqCst) {
            return Err("update installation in progress");
        }
        self.security.field_edit = false;
        let prev_rev = self.edit.revision();
        let before = self.cursor;
        let saved_pieces = if before.multi {
            self.pieces.clone()
        } else {
            Default::default()
        };
        let typing = self.typing.clone();
        let before_page = self.cursor_page_hint();
        let mut layout_touched = false;
        self.edit.begin_transaction();
        let result = apply(self).and_then(|()| {
            if self.edit.revision() == prev_rev {
                return Ok(());
            }
            if let Some(reason) = self.view_only {
                return Err(reason);
            }
            if self.restricted && !self.security.field_edit {
                return Err(RESTRICTED);
            }
            // Another page is shown: never replace a selection out of sight,
            // and do not type past a match that only looks selected.
            if self.viewed.as_ref().is_some_and(|(_, found)| {
                !found.is_empty() || !before.range.is_collapsed() || before.cells.is_some()
            }) {
                return Err(AWAY);
            }
            // As Word does, a signed document is edited only once the user
            // knows that the signature goes.
            if !self.signature_told && self.edit.document().is_signed() {
                self.signature_told = true;
                return Err(SIGN_FIRST);
            }
            if doc_exceeds_page_limit(self.edit.document()) {
                return Err("Edit exceeds layout limits. The document is unchanged.");
            }
            let change = self.edit.last_change();
            layout_touched = true;
            let keep_page = before_page;
            if self.in_margin() || self.mode.continuous() {
                self.layout = self.laid_out()?;
            } else {
                self.layout
                    .apply_edit(self.edit.document(), change, keep_page)?;
                self.layout.ensure_all(self.edit.document())?;
            }
            if self.layout.layout_stopped()
                || !self
                    .layout
                    .any_line_matching(self.cursor.range.focus.block, self.cursor.cell)
            {
                return Err("Edit exceeds layout limits. The document is unchanged.");
            }
            if let Some(ch) = change {
                let touched_old_outline = self
                    .outline_blocks
                    .iter()
                    .any(|&b| b >= ch.start_block && b < ch.start_block + ch.old_len);
                if touched_old_outline
                    || ch.old_len != ch.new_len
                    || ch.start_block == 0
                    || self.edit.document().blocks
                        [ch.start_block..(ch.start_block + ch.new_len).min(self.edit.block_count())]
                        .iter()
                        .any(|b| matches!(b, Block::Paragraph(p) if p.format.heading > 0))
                {
                    self.outline_dirty = true;
                }
            } else {
                self.outline_dirty = true;
            }
            self.viewed = None;
            // Restore visual affinity only when returning to the exact layout
            // that recorded it. New edits may have reflowed the paragraph.
            self.cursor.forget();
            self.cursor.visual = self
                .history
                .get(&self.edit.revision())
                .and_then(|c| c.0.visual);
            // Undo restores the selection, but never a previous confirmation.
            let mut restored = before;
            if restored.multi || restored.range.anchor.block != restored.range.focus.block {
                restored.whole = None;
            }
            self.history
                .insert(prev_rev, (restored, saved_pieces.clone()));
            self.history = self
                .edit
                .checkpoint_revisions()
                .filter_map(|rev| self.history.get(&rev).map(|cursor| (rev, cursor.clone())))
                .collect();
            Ok(())
        });
        if result.is_ok() {
            self.edit.commit_transaction();
        } else {
            self.edit.rollback_transaction();
            self.cursor = before;
            self.pieces = saved_pieces;
            self.typing = typing;
            if layout_touched {
                self.layout = self.laid_out()?;
            }
        }
        // What an edit ran into matters less than why there is no editing.
        result.map_err(|error| match self.view_only {
            Some(reason) if explained(error, false).is_none() => reason,
            _ => error,
        })
    }

    /// Nothing was opened, typed or saved in this window yet. What was typed
    /// and undone counts: it can still be brought back.
    fn untouched(&self) -> bool {
        self.place().is_none()
            && self.body().revision() == 0
            && !self.dirty()
            && !self.body().can_redo()
    }

    /// Open another document: here when nothing was done in this window yet,
    /// and in a window of its own otherwise.
    fn open(&mut self, ui: &EditorWindow, path: &Path) -> Result<()> {
        self.hint = None;
        let path = std::path::absolute(path).map_err(|_| FILE_UNREADABLE)?;
        // It is open here already, and a second window on it could only get in
        // the way of this one.
        if self
            .place()
            .is_some_and(|own| same_file_identity(own, &path))
        {
            ui.set_dialog("".into());
            return Ok(());
        }
        if !self.untouched() {
            if !path.is_file() {
                return Err(FILE_UNREADABLE);
            }
            if !(self.desktop.window)(Some(&path)) {
                return Err(NO_WINDOW);
            }
            self.opened(&path);
            ui.set_dialog("".into());
            return Ok(());
        }
        let bytes = super::desktop::read(&path).map_err(|_| FILE_UNREADABLE)?;
        ui.set_dialog("".into());
        let opened = Self::from_file(&path, &bytes, false, ui.get_ui_rtl());
        let next = match opened {
            Ok(next) => next,
            Err(error) => {
                self.refuse(&path, error);
                return Ok(());
            }
        };
        // This one goes before a file that still waits.
        self.late.clear();
        self.go_on_with(next);
        if self.security.pending.is_some() {
            self.offer(ui);
            return Ok(());
        }
        self.offers = self.copy_folder.as_deref().map_or_else(Vec::new, recovered);
        self.only_own_offers();
        self.opened(&path);
        self.recent.opened(&path);
        self.tell_interrupted(ui.get_ui_rtl());
        self.offer(ui);
        Ok(())
    }

    /// Show another document in this window. The window goes on: what belongs
    /// to it stays.
    fn go_on_with(&mut self, next: Self) {
        *self = Self {
            zoom: self.zoom,
            clipboard: self.clipboard.take(),
            last_paste: None,
            recovery: self.recovery.take(),
            warned: self.warned,
            copy_failure: self.copy_failure,
            settings: self.settings.take(),
            corrections: std::mem::take(&mut self.corrections),
            macros: self.macros.go_on(),
            copy_folder: self.copy_folder.take(),
            timer: self.timer.take(),
            updater: self.updater.take(),
            update_installing: self.update_installing.clone(),
            update_install_dir: self.update_install_dir.take(),
            desktop: self.desktop,
            look: self.look,
            online: self.online.take(),
            recent_folder: self.recent_folder.take(),
            recent: std::mem::take(&mut self.recent),
            late: std::mem::take(&mut self.late),
            flow: self.flow.turned(),
            spelling: self.spelling_goes_on(next.spelling),
            ..next
        };
    }

    /// A new document that is still blank follows the language of the
    /// interface, as it does at the start.
    fn follow_language(&mut self, rtl: bool) -> Result<()> {
        if !self.untouched()
            || self.typing.is_some()
            // It looks empty because it could not be read: the window goes on
            // saying so.
            || self.view_only.is_some()
            || !self.edit.full_text().trim().is_empty()
        {
            return Ok(());
        }
        let next = Self::new(EditSession::new_blank(rtl), None)?;
        // What the window says, and the work it offers, is still so.
        let (hint, refused) = (self.hint, self.refused.take());
        let offers = std::mem::take(&mut self.offers);
        // A picture that is still being made ready goes into this one.
        let photos = std::mem::take(&mut self.photos);
        self.go_on_with(next);
        (self.hint, self.refused, self.offers) = (hint, refused, offers);
        self.photos = photos;
        Ok(())
    }

    /// Asks for documents with the system's own window, and opens them.
    fn pick_files(shared: &Rc<RefCell<Self>>, ui: &EditorWindow) {
        let arabic = ui.get_ui_rtl();
        let say = |ar: &str, en: &str| if arabic { ar } else { en }.to_owned();
        let recent = shared.borrow().recent.clone();
        // Another window may have opened a file since.
        recent.refresh();
        let ask = Ask {
            title: say("فتح مستند", "Open a document"),
            kinds: vec![
                (
                    say("المستندات", "Documents"),
                    OPENS.map(str::to_owned).to_vec(),
                ),
                (
                    say("مستند Word 97–2003 ‏(.doc)", "Word 97–2003 document (.doc)"),
                    vec!["doc".to_owned()],
                ),
                (
                    say("نص OpenDocument", "OpenDocument Text"),
                    ["odt", "fodt", "ott"].map(str::to_owned).to_vec(),
                ),
                (
                    say("Markdown ونص عادي", "Markdown and plain text"),
                    TEXTS.map(str::to_owned).to_vec(),
                ),
                (say("كل الملفات", "All files"), vec!["*".to_owned()]),
            ],
            folder: recent.folder(),
            many: true,
        };
        let (shared, weak) = (shared.clone(), ui.as_weak());
        files::open(ui.window(), ask, move |answer| {
            let Some(ui) = weak.upgrade() else { return };
            match answer {
                Answer::Files(paths) => Self::open_files(&shared, &ui, paths),
                Answer::Cancelled => ui.invoke_focus_editor(),
                // The user types the path instead. Not by a command: this may
                // be the answer to one, and Slint drops a call within a call.
                Answer::Unavailable => {
                    ui.set_destination("".into());
                    ui.set_dialog("open".into());
                    ui.invoke_focus_dialog();
                }
            }
        });
    }

    /// Open every one of these documents. The answer of a slow drive can come
    /// while a dialog is open: what is typed in it stays, and the documents
    /// open once it is closed.
    fn open_files(shared: &Rc<RefCell<Self>>, ui: &EditorWindow, paths: Vec<PathBuf>) {
        let waits = {
            let mut editor = shared.borrow_mut();
            !std::mem::replace(&mut editor.late, paths).is_empty()
        };
        if !waits {
            Self::open_late(&Rc::downgrade(shared), ui);
        }
    }

    /// What went wrong with the first document that did not open is told.
    fn open_late(shared: &Weak<RefCell<Self>>, ui: &EditorWindow) {
        let Some(editor) = shared.upgrade() else {
            return;
        };
        // A new document can have ended the wait.
        if editor.try_borrow().is_ok_and(|e| e.late.is_empty()) {
            return;
        }
        let missing = ui.global::<crate::RecentFiles>().get_missing();
        let printing = ui.global::<crate::PrintState>().get_open();
        let free = ui.get_dialog().is_empty() && missing.is_empty() && !printing;
        if !free && !ui.window().is_visible() {
            // The answer to the dialog closed the window.
            return;
        }
        // Letters that are still being composed belong to this document.
        if !free || !ui.invoke_flush_composition() {
            Self::again(shared, ui, Self::open_late);
            return;
        }
        let Ok(mut editor) = editor.try_borrow_mut() else {
            Self::again(shared, ui, Self::open_late);
            return;
        };
        let paths = std::mem::take(&mut editor.late);
        if editor.is_update_installing(ui) {
            return;
        }
        let mut error = None;
        for path in paths {
            if let Err(why) = editor.transact(|e| e.open(ui, &path)) {
                error.get_or_insert(why);
            }
        }
        editor.sync(ui, error);
        drop(editor);
        if ui.get_dialog().is_empty() {
            ui.invoke_focus_editor();
        }
    }

    /// The user opened this file: an earlier update must not open it again.
    fn opened(&self, path: &Path) {
        if let Some(updater) = &self.updater {
            updater.opened(path);
        }
    }

    /// Offer only the unsaved work of the file that is open, when one is.
    fn only_own_offers(&mut self) {
        let full = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_owned());
        if let Some(source) = &self.source {
            let source = full(source);
            self.offers
                .retain(|found| found.path.as_deref().is_some_and(|p| full(p) == source));
        }
    }

    /// The page on screen.
    fn shown(&self) -> usize {
        self.viewed
            .as_ref()
            .map(|(page, _)| *page)
            .or_else(|| self.current().map(|(page, _)| page))
            .unwrap_or(0)
    }

    /// Ask before the link at this point of the page is opened, if there is
    /// one.
    fn link_at(&mut self, ui: &EditorWindow, page: usize, x: f32, y: f32) -> Result<()> {
        let Some(page) = self.page_of(page) else {
            return Ok(());
        };
        let link = self
            .layout
            .page(page)
            .and_then(|page| page.link(x, y))
            .map(str::to_owned);
        link.map_or(Ok(()), |url| self.follow(ui, url))
    }

    fn ask_link(&mut self, ui: &EditorWindow, url: String) -> Result<()> {
        let url = super::desktop::address(&url).ok_or(LINK_REFUSED)?;
        ui.set_destination(url.as_str().into());
        ui.set_dialog("link".into());
        self.link = Some(url);
        Ok(())
    }

    /// Where a match outside the body comes among all matches: a header
    /// before the body of its page, notes and the footer after it.
    fn aside(&self, page: usize, at: usize) -> Spot {
        let lines = self.layout.page(page).map_or(&[][..], |p| &p.lines);
        let line = lines.partition_point(|l| l.start <= at).saturating_sub(1);
        let y = lines.get(line).map_or(0., |l| l.bounds.y);
        let body = self
            .layout
            .page_lines(page)
            .iter()
            .map(|s| self.line(s).bounds.y)
            .fold(f32::INFINITY, f32::min);
        let part = if y < body { 0 } else { 2 };
        (page, part, (y.max(0.) as usize, None, at))
    }

    /// Go to the next place these words are at, or the one before. Accents,
    /// vowel marks and the forms of alef make no difference. A match in the
    /// body is selected. One in a header, a footer or a note is only marked on
    /// its page: the caret cannot go there and stays where it was.
    fn find(&mut self, ui: &EditorWindow, words: &str, back: bool) -> Result<()> {
        let Some(query) = self.query(ui, words)? else {
            ui.set_find_status("".into());
            return Ok(());
        };
        let found = self.found(&query);
        self.step(ui, &found.hits, back);
        if found.cut {
            self.hint = Some(replace::CUT)
        }
        self.found = Some(found);
        Ok(())
    }

    /// The matches in the document as it is now.
    fn found(&mut self, query: &Query) -> Found {
        let revision = self.edit.revision();
        match self.found.take() {
            Some(found) if found.revision == revision && found.query == *query => found,
            _ => {
                let hits = self.search(query);
                Found {
                    revision,
                    query: query.clone(),
                    hits,
                    cut: query.is_cut(),
                }
            }
        }
    }

    /// Every place the words are at, in reading order.
    fn search(&self, query: &Query) -> Vec<(Spot, usize)> {
        // The pages each paragraph is on, with the offset it reaches them at.
        let mut laid = HashMap::<_, Vec<(usize, usize)>>::new();
        let mut hits: Vec<(Spot, usize)> = vec![];
        for (n, page) in self.layout.pages().iter().enumerate() {
            let mut body = vec![false; page.lines.len()];
            for s in self.layout.page_lines(n) {
                body[s.line] = true;
                laid.entry((s.block, s.cell.map(|(r, c, p, _)| (r, c, p))))
                    .or_default()
                    .push((self.line(s).line.range.start, n));
            }
            let mut line = 0;
            for part in body.chunk_by(|a, b| a == b) {
                let from = page.lines[line].start;
                line += part.len();
                let to = page.lines.get(line).map_or(page.text.len(), |l| l.start);
                // The page does not say how its text looks in the document.
                if !part[0] && !query.has_look() {
                    for found in query.ranges(&page.text[from..to]) {
                        hits.push((self.aside(n, from + found.start), from + found.end));
                    }
                }
            }
        }
        let page_of = |block, cell, offset| {
            let lines: &Vec<_> = laid.get(&(block, cell))?;
            let past = lines.partition_point(|(start, _)| *start <= offset);
            lines.get(past.saturating_sub(1)).map(|(_, page)| *page)
        };
        let mut search = |block, cell, p: &Paragraph| {
            if !laid.contains_key(&(block, cell)) {
                return;
            }
            let mut len = 0;
            let mut labels = vec![];
            for r in &p.runs {
                let start = len;
                len += r.text.len();
                if r.format.generated_marker {
                    labels.push(start..len);
                }
            }
            for found in query.matches(p) {
                // The number of a list is drawn, not written: nothing can be
                // typed over it.
                if labels
                    .iter()
                    .any(|l| l.start < found.end && found.start < l.end)
                {
                    continue;
                }
                if let Some(page) = page_of(block, cell, found.start) {
                    hits.push(((page, 1, (block, cell, found.start)), found.end));
                }
            }
        };
        for (i, block) in self.edit.document().blocks.iter().enumerate() {
            match block {
                Block::Paragraph(p) => search(i, None, p),
                Block::Table(rows) => {
                    for (r, row) in rows.iter().enumerate() {
                        for (c, cell) in row.iter().enumerate() {
                            for (n, p) in cell.paragraphs.iter().enumerate() {
                                search(i, Some((r, c, n)), p)
                            }
                        }
                    }
                }
                _ => (),
            }
        }
        hits.sort_unstable();
        hits
    }

    /// Go from where the search is now to the match after it or before it.
    fn step(&mut self, ui: &EditorWindow, hits: &[(Spot, usize)], back: bool) {
        if hits.is_empty() {
            ui.set_find_status("0 / 0".into());
            return;
        }
        let start = self.cursor.range.ordered().0;
        let (here, on_match) = match &self.viewed {
            Some((page, found)) if !found.is_empty() => (self.aside(*page, found.start), true),
            _ => {
                let place = (start.block, self.cursor.cell, start.offset);
                let line = self.layout.find_line_for_cursor(place.0, place.1, place.2);
                let page = line.map_or(0, |(page, _)| page);
                ((page, 1, place), !self.cursor.range.is_collapsed())
            }
        };
        let at = if back {
            hits.iter()
                .rposition(|(spot, _)| *spot < here)
                .unwrap_or(hits.len() - 1)
        } else {
            hits.iter()
                .position(|(spot, _)| *spot > here || (!on_match && *spot == here))
                .unwrap_or(0)
        };
        let ((page, part, (block, cell, from)), to) = hits[at];
        if part == 1 {
            self.cursor = Cursor {
                range: DocRange::new(DocPos::new(block, from), DocPos::new(block, to)),
                cell,
                ..Cursor::default()
            };
            self.viewed = None;
        } else {
            // Nothing stays selected out of sight.
            self.cursor.range = DocRange::new(start, start);
            self.cursor.cells = None;
            self.cursor.forget();
            self.viewed = Some((page, from..to));
        }
        self.typing = None;
        self.edit.break_typing_coalesce();
        ui.set_find_status(format!("{} / {}", at + 1, hits.len()).into());
    }

    fn line(&self, src: &BodyLine) -> &TextLine {
        &self.layout.pages()[src.page].lines[src.line]
    }

    fn body_line(&self, loc: (usize, usize)) -> Option<BodyLine> {
        self.layout.page_lines(loc.0).get(loc.1).copied()
    }

    fn current(&self) -> Option<(usize, usize)> {
        let pos = self.cursor.range.focus;
        if let Some((p, li, _)) = self.cursor.visual {
            if let Some(src) = self.body_line((p, li)) {
                if self.cursor.matches(&src) {
                    return Some((p, li));
                }
            }
        }
        self.layout
            .find_line_for_cursor(pos.block, self.cursor.cell, pos.offset)
    }

    fn marker_len(&self, block: usize) -> usize {
        self.marker_at(block, None)
    }

    fn marker_at(&self, block: usize, cell: Option<(usize, usize, usize)>) -> usize {
        let marks = self
            .paragraph_at((block, cell))
            .into_iter()
            .flat_map(|p| &p.runs);
        marks
            .take_while(|r| r.format.generated_marker)
            .map(|r| r.text.len())
            .sum()
    }

    fn go(
        &mut self,
        page: usize,
        li: usize,
        offset: usize,
        x: Option<f32>,
        extend: bool,
    ) -> Result<()> {
        let src = self
            .body_line((page, li))
            .ok_or("no editable text at this location")?;
        // Imported list labels are synthesized runs. Keep typed text outside them.
        self.corrected = None;
        let requested = offset;
        let cell = src.cell.map(|(r, c, p, _)| (r, c, p));
        let offset = offset.max(self.marker_at(src.block, cell));
        let pos = DocPos::new(src.block, offset);
        let (anchor, origin) = if extend {
            self.selection_origin()
        } else {
            (pos, cell)
        };
        if extend
            && anchor.block == pos.block
            && cell.is_some()
            && (cell != origin || self.has_cells())
            && self.gesture.corner.is_none()
        {
            if pos.block != self.cursor.range.focus.block {
                self.cursor = Cursor::at(anchor);
                self.cursor.cell = origin;
            }
            self.extend_over(src.block, cell, offset)?;
            self.viewed = None;
            self.typing = None;
            self.edit.break_typing_coalesce();
            return Ok(());
        }
        self.cursor = Cursor {
            range: DocRange::new(anchor, pos),
            origin,
            cell,
            visual: x.filter(|_| requested == offset).map(|x| (page, li, x)),
            ..Cursor::default()
        };
        self.viewed = None;
        self.typing = None;
        self.edit.break_typing_coalesce();
        Ok(())
    }

    /// The page of the document that is edited, for one of the pages on
    /// screen. Only the page of an open header has any of it.
    fn page_of(&self, page: usize) -> Option<usize> {
        if self.in_margin() {
            return (page == self.page_shown()).then(|| self.shown());
        }
        Some(page)
    }

    fn hit(&mut self, page: usize, x: f32, y: f32, extend: bool) -> Result<()> {
        let Some(page) = self.page_of(page) else {
            return Ok(());
        };
        self.hit_page(page, x, y, extend)
    }

    /// The same, with the page of the document that is edited.
    fn hit_page(&mut self, page: usize, x: f32, y: f32, extend: bool) -> Result<()> {
        if self
            .layout
            .page(page)
            .is_some_and(|p| p.in_repeated_header(x, y))
        {
            return Ok(());
        }
        if self.hit_table(page, x, y, extend)? {
            return Ok(());
        }
        // A hand that shakes while it clicks a picture selects no text.
        if if extend {
            page == self.shown() && self.on_chosen(x, y)
        } else {
            self.hit_picture(page, x, y)
        } {
            return Ok(());
        }
        if self.layout.page_lines(page).is_empty() {
            // A page with nothing to put the caret in, such as a picture.
            if !extend && page != self.shown() && self.layout.page(page).is_some() {
                self.viewed = Some((page, 0..0));
            }
            return Ok(());
        }
        let distance = |s: &BodyLine| {
            let b = s.cell.map_or(self.line(s).bounds, |v| v.3);
            let dy = (b.y - y).max(y - b.y - b.h).max(0.);
            let dx = if s.cell.is_some() || self.line(s).turn != nosos_core::table::Turn::Horizontal
            {
                (b.x - x).max(x - b.x - b.w).max(0.)
            } else {
                0.
            };
            dx.hypot(dy) + self.line(s).column_distance(x)
        };
        let nearest = self
            .layout
            .page_lines(page)
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| distance(a).total_cmp(&distance(b)));
        let Some((li, src)) = nearest else {
            return Ok(());
        };
        let src = *src;
        let row = self.line(&src);
        let x = row.along(x, y);
        self.go_near((page, li), x, extend)
    }

    fn paragraph(&self) -> Result<&Paragraph> {
        match (
            self.edit
                .document()
                .blocks
                .get(self.cursor.range.focus.block),
            self.cursor.cell,
        ) {
            (Some(Block::Paragraph(p)), None) => Ok(p),
            (Some(Block::Table(rows)), Some((r, c, p))) => rows
                .get(r)
                .and_then(|row| row.get(c))
                .and_then(|cell| cell.paragraphs.get(p))
                .ok_or("invalid cell"),
            _ => Err("select a paragraph"),
        }
    }

    fn text(&self) -> Result<String> {
        Ok(self
            .paragraph()?
            .runs
            .iter()
            .map(|r| r.text.as_str())
            .collect())
    }

    /// What is typed after Enter looks like the text before it, or as was
    /// chosen for the next text. At the end of a paragraph the caret has no
    /// text left to go by.
    fn next_look(&self) -> Option<Format> {
        let p = self.paragraph().ok()?;
        let at = self.cursor.range.focus.offset;
        let len: usize = p.runs.iter().map(|r| r.text.len()).sum();
        if !self.cursor.range.is_collapsed() || at < len || p.format.heading > 0 {
            return None;
        }
        // The style of the next paragraph says how its text looks.
        if self.edit.next_style(&p.format).is_some() {
            return None;
        }
        let mut chosen = self.typing.clone();
        if let Some(f) = &mut chosen {
            f.link = None
        }
        chosen.or_else(|| nosos_core::edit::next_paragraph_format(p, at))
    }

    fn run(&self) -> Result<Format> {
        if let Some(fmt) = &self.typing {
            return Ok(fmt.clone());
        }
        let start = self.cursor.range.ordered().0;
        let p = if self.multiple() {
            let pieces = self.pieces();
            if let Some(piece) = pieces.first() {
                self.selected_paragraph(piece.at)?
            } else {
                self.paragraph()?
            }
        } else {
            match self.edit.document().blocks.get(start.block) {
                Some(Block::Paragraph(p)) => p.as_ref(),
                _ => self.paragraph()?,
            }
        };
        let mut offset = if self.cursor.multi {
            self.pieces.first().map_or(start.offset, |p| p.bytes.start)
        } else {
            start.offset
        };
        if self.cursor.multi || !self.cursor.range.is_collapsed() {
            offset += 1;
        }
        for r in &p.runs {
            if offset <= r.text.len() {
                let note = r.format.note.is_some() && self.cursor.range.is_collapsed();
                if note || r.format.generated_marker {
                    // What is typed beside a note or list mark looks like the text.
                    return Ok(nosos_core::edit::typed_format(p, start.offset));
                }
                return Ok(r.format.clone());
            }
            offset -= r.text.len();
        }
        let mut format = p.runs.last().map_or(&p.format, |r| &r.format).clone();
        // The first text of a paragraph goes with it.
        format.rtl |= p.runs.is_empty() && p.format.bidi == Some(true);
        Ok(format)
    }

    fn move_cursor(&mut self, cmd: &str, extend: bool) -> Result<()> {
        if extend && self.has_cells() {
            return self.step_cells(cmd);
        }
        if !matches!(cmd, "up" | "down" | "next" | "previous") {
            return self.go_along(cmd, extend);
        }
        let row = self.current().ok_or("no editable line")?;
        let src = self.body_line(row).ok_or("no editable line")?;
        let forward = matches!(cmd, "down" | "next");
        if matches!(cmd, "next" | "previous") {
            // Rows are drawn one visual line at a time across all columns.
            // Tab visits each logical cell once, including multi-paragraph cells.
            // Within this outer cell each change of owning cell starts a
            // new Tab stop, including the return to text after the grid.
            let mut stops = Vec::new();
            if let Some((r, c, _, _)) = src.cell {
                if let Some(cell) = self
                    .edit
                    .table(src.block)
                    .and_then(|rows| rows.get(r)?.get(c))
                {
                    let mut last = None;
                    let mut stop = 0;
                    for (i, p) in cell.paragraphs.iter().enumerate() {
                        if last != Some(p.format.inner) {
                            stop = i;
                        }
                        stops.push(stop);
                        last = Some(p.format.inner);
                    }
                }
            }
            let key = |s: &BodyLine| {
                (
                    s.block,
                    s.cell.map(|(r, c, p, _)| {
                        let same = s.block == src.block
                            && src.cell.is_some_and(|(i, j, _, _)| (i, j) == (r, c));
                        (
                            r,
                            c,
                            if same {
                                stops.get(p).copied().unwrap_or(0)
                            } else {
                                0
                            },
                        )
                    }),
                )
            };
            let here = key(&src);
            // One cell may span many pages. Search the entire table in logical order.
            let candidates = (0..self.layout.pages().len()).flat_map(|p| {
                self.layout
                    .page_lines(p)
                    .iter()
                    .enumerate()
                    .map(move |(idx, s)| (key(s), (p, idx)))
            });
            let target = if forward {
                candidates.filter(|(k, _)| *k > here).min()
            } else {
                candidates.filter(|(k, _)| *k < here).max()
            };
            // In the last cell of a table, Tab adds a row.
            let leaves = target.is_none_or(|((block, _), _)| block != src.block);
            if forward && leaves && src.cell.is_some() && self.can_edit() {
                return self.add_last_row();
            }
            if let Some((_, target)) = target {
                self.go_to_edge(target, !forward, extend)?;
            }
            return Ok(());
        }
        // A short line on the way does not change how far from the left the
        // caret goes on.
        let across = self.cursor.across;
        let across = across.unwrap_or_else(|| self.line(&src).bounds.x + self.caret_x());
        if let Some(target) = self.line_beyond(row, across, forward) {
            let next = self.body_line(target).ok_or("no editable line")?;
            let across = across + self.line(&next).column.2 - self.line(&src).column.2;
            self.go_near(target, across - self.line(&next).bounds.x, extend)?;
            self.cursor.across = Some(across);
        } else if cmd == "down"
            && !extend
            && self.cursor.cell.is_some()
            && self.view_only.is_none()
            && !self.restricted
        {
            // A file can end with a table. There is a way to go on below it.
            self.cursor = Cursor::at(self.edit.exit_table(src.block)?);
            self.typing = None;
        }
        Ok(())
    }

    // The native field mirrors just the focused paragraph. A selection that
    // crosses paragraphs is clipped for the IME, but committed as one full edit.
    fn input_anchor(&self, len: usize) -> usize {
        let range = self.cursor.range;
        match range.anchor.block.cmp(&range.focus.block) {
            std::cmp::Ordering::Less => 0,
            std::cmp::Ordering::Greater => len,
            std::cmp::Ordering::Equal => range.anchor.offset,
        }
    }

    fn clamp_grapheme_boundary(text: &str, byte_offset: usize) -> usize {
        let target = byte_offset.min(text.len());
        if target == text.len() {
            return target;
        }
        let mut last = 0usize;
        for (idx, _) in text.grapheme_indices(true) {
            if idx > target {
                break;
            }
            last = idx;
        }
        last
    }

    fn select_offsets(&mut self, anchor: i32, caret: i32) -> Result<()> {
        let text = self.text()?;
        let block = self.cursor.range.focus.block;
        let marker = self.marker_at(block, self.cursor.cell);
        let position = |offset: i32| {
            let byte = (offset.max(0) as usize).clamp(marker, text.len());
            let aligned = Self::clamp_grapheme_boundary(&text, byte).max(marker);
            DocPos::new(block, aligned)
        };
        self.cursor.range = DocRange::new(position(anchor), position(caret));
        self.cursor.multi = false;
        self.cursor.origin = None;
        self.cursor.cells = None;
        self.cursor.forget();
        self.viewed = None;
        self.typing = None;
        self.edit.break_typing_coalesce();
        Ok(())
    }

    /// Whether a floating picture is anchored at this place in the paragraph.
    fn floats(&self, offset: usize) -> Result<bool> {
        let mut start = 0;
        for run in &self.paragraph()?.runs {
            if (start..start + run.text.len()).contains(&offset) {
                return Ok(run.picture.as_ref().is_some_and(|p| p.anchor.is_some()));
            }
            start += run.text.len();
        }
        Ok(false)
    }

    fn range_touches_picture(&self, start: usize, end: usize) -> Result<bool> {
        let para = self.paragraph()?;
        let mut cursor = 0usize;
        for run in &para.runs {
            let next = cursor + run.text.len();
            if run.picture.is_some() && next > start && cursor < end {
                return Ok(true);
            }
            cursor = next;
        }
        Ok(false)
    }

    fn range_preserves_rich_runs(&self, start: usize, end: usize) -> Result<bool> {
        Ok(Self::preserves_runs(self.paragraph()?, start, end))
    }

    fn preserves_runs(para: &Paragraph, start: usize, end: usize) -> bool {
        let mut cursor = 0usize;
        let mut first_fmt: Option<&Format> = None;
        for run in &para.runs {
            let next = cursor + run.text.len();
            if next > start && cursor < end {
                if run.picture.is_some()
                    || run.format.link.is_some()
                    || run.format.note.is_some()
                    || run.format.change.is_some()
                    || run.format.generated_marker
                {
                    return false;
                }
                if let Some(prev) = first_fmt {
                    if prev.bold != run.format.bold
                        || prev.italic != run.format.italic
                        || prev.underline != run.format.underline
                        || prev.underline_kind != run.format.underline_kind
                        || prev.underline_color != run.format.underline_color
                        || prev.text_scale != run.format.text_scale
                        || prev.kern != run.format.kern
                        || prev.letter_spacing != run.format.letter_spacing
                        || prev.strike != run.format.strike
                        || prev.double_strike != run.format.double_strike
                        || prev.script != run.format.script
                        || prev.raised != run.format.raised
                        || prev.caps != run.format.caps
                        || prev.small_caps != run.format.small_caps
                        || prev.color != run.format.color
                        || prev.highlight != run.format.highlight
                        || prev.shade != run.format.shade
                        || prev.size != run.format.size
                        || prev.font != run.format.font
                        || prev.cs_font != run.format.cs_font
                        || prev.western_font != run.format.western_font
                        || prev.cs_size != run.format.cs_size
                        || prev.cs_bold != run.format.cs_bold
                        || prev.cs_italic != run.format.cs_italic
                        || prev.bold_set != run.format.bold_set
                        || prev.hidden != run.format.hidden
                        || prev.language != run.format.language
                        || prev.rtl != run.format.rtl
                        || prev.bidi != run.format.bidi
                        || prev.eastern != run.format.eastern
                    {
                        return false;
                    }
                } else {
                    first_fmt = Some(&run.format);
                }
            }
            cursor = next;
        }
        true
    }

    fn replace_paragraph_text(&mut self, arg: &str) -> Result<()> {
        let pos = self.cursor.range.focus;
        let old = self.text()?;
        let marker = self.marker_at(pos.block, self.cursor.cell);
        let old_body = &old[marker..];
        let new_body = if marker > 0 {
            arg.strip_prefix(&old[..marker]).unwrap_or(arg)
        } else {
            arg
        };
        let old_g: Vec<(usize, &str)> = old_body.grapheme_indices(true).collect();
        let new_g: Vec<(usize, &str)> = new_body.grapheme_indices(true).collect();
        let mut p = 0usize;
        while p < old_g.len() && p < new_g.len() && old_g[p].1 == new_g[p].1 {
            p += 1;
        }
        let mut s = 0usize;
        while p + s < old_g.len()
            && p + s < new_g.len()
            && old_g[old_g.len() - 1 - s].1 == new_g[new_g.len() - 1 - s].1
        {
            s += 1;
        }
        let del_start = marker + old_g.get(p).map_or(old_body.len(), |(i, _)| *i);
        let del_end = marker
            + if s == 0 {
                old_body.len()
            } else {
                old_g[old_g.len() - s].0
            };
        let ins_start = new_g.get(p).map_or(new_body.len(), |(i, _)| *i);
        let ins_end = if s == 0 {
            new_body.len()
        } else {
            new_g[new_g.len() - s].0
        };
        let insert = &new_body[ins_start..ins_end];
        if del_start == del_end && insert.is_empty() {
            return Ok(());
        }
        if insert.contains('\u{FFFC}') || self.range_touches_picture(del_start, del_end)? {
            return Err("inline pictures cannot be replaced as plain text");
        }
        if !self.range_preserves_rich_runs(del_start, del_end)? {
            return Err("rich paragraph formatting cannot be replaced as plain text");
        }
        // Accessible whole-paragraph edits must preserve the replaced run's own formatting
        // rather than letting a pending collapsed-caret typing style overwrite it.
        self.typing = None;
        self.replace_input(
            DocRange::new(
                DocPos::new(pos.block, del_start),
                DocPos::new(pos.block, del_end),
            ),
            insert,
            false,
        )
    }

    fn input_edited(&mut self, value: &str, caret: i32) -> Result<()> {
        let old = self.text()?;
        let range = self.cursor.range;
        let focus = range.focus;
        let anchor = self.input_anchor(old.len());
        let lo = anchor.min(focus.offset);
        let hi = anchor.max(focus.offset);
        let caret = usize::try_from(caret).map_err(|_| "invalid input position")?;
        let prefix = value.get(..caret).ok_or("invalid input position")?;
        let suffix = &value[caret..];
        if !old.is_char_boundary(lo) || !old.is_char_boundary(hi) {
            return Err("invalid input selection");
        }
        if prefix.starts_with(&old[..lo])
            && suffix == &old[hi..]
            && Self::clamp_grapheme_boundary(&old, lo) == lo
            && Self::clamp_grapheme_boundary(&old, hi) == hi
        {
            let inserted = &prefix[lo..];
            if self.has_picture() && !inserted.is_empty() && !inserted.contains('\u{FFFC}') {
                self.leave_picture();
                return self.replace_input(self.cursor.range, inserted, false);
            }
            if inserted.contains('\u{FFFC}') || self.range_touches_picture(lo, hi)? {
                return Err("inline pictures cannot be replaced as plain text");
            }
            return self.replace_input(range, inserted, false);
        }
        // Some input methods reconvert preceding text by requesting their own
        // replacement range. Align both boundaries to grapheme clusters so core
        // deletion never strips an Arabic base letter when only a diacritic changed.
        let left = old
            .strip_suffix(suffix)
            .ok_or("invalid input replacement")?;
        let raw_start = left
            .chars()
            .zip(prefix.chars())
            .take_while(|(a, b)| a == b)
            .map(|(c, _)| c.len_utf8())
            .sum::<usize>();
        let start = Self::clamp_grapheme_boundary(&old, raw_start);
        let raw_end = left.len();
        let end = if Self::clamp_grapheme_boundary(&old, raw_end) == raw_end {
            raw_end
        } else {
            old.grapheme_indices(true)
                .find(|&(i, _)| i > raw_end)
                .map_or(old.len(), |(i, _)| i)
        };
        if start < self.marker_at(focus.block, self.cursor.cell)
            || range.anchor.block != focus.block
        {
            return Err("invalid input replacement");
        }
        let mut replacement = prefix[start..].to_string();
        if end > raw_end {
            replacement.push_str(&old[raw_end..end]);
        }
        if replacement.contains('\u{FFFC}') || self.range_touches_picture(start, end)? {
            return Err("inline pictures cannot be replaced as plain text");
        }
        self.replace_input(
            DocRange::new(
                DocPos::new(focus.block, start),
                DocPos::new(focus.block, end),
            ),
            &replacement,
            false,
        )
    }

    fn replace(&mut self, range: DocRange, value: &str) -> Result<()> {
        self.replace_input(range, value, true)
    }

    fn replace_input(&mut self, range: DocRange, value: &str, coalesce: bool) -> Result<()> {
        if self.security.mode == "forms" {
            if !self.in_form_field(range, value)? {
                return Err(RESTRICTED);
            }
            self.security.field_edit = true;
        }
        if self.has_cells() {
            return self.type_over_cells(value, coalesce);
        }
        let (start, end) = range.ordered();
        if self.cursor.multi
            || self.multiple() && (self.cursor.cell.is_some() || self.cursor.origin.is_some())
        {
            return self.replace_pieces(value);
        }
        let next = if let Some(cell) = self.cursor.cell.filter(|_| value.contains(['\n', '\r'])) {
            let part = [start, end].map(|pos| DocPos::new(cell.2, pos.offset));
            // Kept if the cell takes no more text.
            let mut typing = self.typing.clone();
            self.in_cell(|cell| {
                cell.replace_selection(DocRange::new(part[0], part[1]), value, typing.as_ref())
            })?;
            // A link ends with its line, as on the page.
            if let Some(f) = &mut typing {
                f.link = None
            }
            self.typing = typing;
            self.cursor.range.focus
        } else if let Some(cell) = self.cursor.cell {
            let next = self.edit.replace_cell_text(
                (start.block, Some(cell)),
                start.offset..end.offset,
                value,
                self.typing.as_ref(),
            )?;
            DocPos::new(start.block, next)
        } else if value.is_empty() {
            self.edit.delete_range(range)?
        } else if range.is_collapsed() && !value.contains(['\r', '\n']) {
            self.edit
                .insert_text(start, value, self.typing.as_ref(), coalesce)?
        } else {
            let next = self
                .edit
                .replace_selection(range, value, self.typing.as_ref())?;
            if value.contains(['\r', '\n']) {
                if let Some(f) = &mut self.typing {
                    f.link = None;
                }
            }
            next
        };
        self.cursor.range = DocRange::collapsed(next);
        Ok(())
    }

    /// The letter before the caret, or the one after it. A picture that floats
    /// on the page stands nowhere in the line, so deleting the letter beside
    /// its place does not take it.
    fn letter_to_delete(&self, back: bool) -> Result<Option<Range<usize>>> {
        let text = self.text()?;
        let mut from = self.cursor.range.focus.offset;
        loop {
            let to = if back {
                text.grapheme_indices(true)
                    .rev()
                    .find(|(i, _)| *i < from)
                    .map(|v| v.0)
            } else {
                text.grapheme_indices(true)
                    .map(|v| v.0)
                    .chain([text.len()])
                    .find(|i| *i > from)
            };
            let Some(to) = to else { return Ok(None) };
            if !self.floats(from.min(to))? {
                return Ok(Some(from.min(to)..from.max(to)));
            }
            from = to;
        }
    }

    /// Delete this range. With `words` the user did not select it, so a drawing
    /// that stands somewhere in it stays.
    fn take_out(&mut self, range: DocRange, back: bool, words: bool) -> Result<()> {
        let (start, end) = range.ordered();
        let text = self.text().ok();
        if words {
            let next = match self.cursor.cell {
                Some(_) => {
                    let at = (start.block, self.cursor.cell);
                    let part = start.offset..end.offset;
                    DocPos::new(start.block, self.edit.delete_cell_words(at, part)?)
                }
                None => self.edit.delete_words(range)?,
            };
            self.cursor.range = DocRange::collapsed(next);
        } else {
            self.replace(range, "")?;
        }
        if start.block == end.block && text.is_some() && self.text().ok() == text {
            // What was deleted in review stays, marked as deleted: step over it.
            self.cursor = Cursor {
                cell: self.cursor.cell,
                ..Cursor::at(if back { start } else { end })
            };
        }
        Ok(())
    }

    /// Delete what is selected, or else the letter before the caret or after
    /// it, or up to where a word starts.
    fn erase(&mut self, back: bool, by_word: bool) -> Result<()> {
        if self.multiple() {
            if self.cursor.whole != Some(self.cursor.range) && self.selection_takes_field()? {
                self.cursor.whole = Some(self.cursor.range);
                self.edit.break_typing_coalesce();
                return Ok(());
            }
            self.cursor.whole = None;
            return self.replace(self.cursor.range, "");
        }
        if self.has_cells() {
            return self.erase_cells(back);
        }
        if self.has_picture() {
            return self.remove_picture();
        }
        let range = self.cursor.range;
        if !range.is_collapsed() {
            return self.take_out(range, back, self.cursor.whole == Some(range));
        }
        let pos = range.focus;
        if back {
            let marker = self.marker_at(pos.block, self.cursor.cell);
            if marker > 0 && pos.offset <= marker {
                return self.make_list("");
            }
        }
        let taken = if by_word {
            self.word_to_delete(back)?
        } else {
            let letter = self.letter_to_delete(back)?;
            letter.map(|letter| self.letter_taken(letter)).transpose()?
        };
        match taken {
            Some(Taken::Whole(range)) => {
                self.choose_whole(range);
                return Ok(());
            }
            Some(Taken::Text(range)) => {
                let [start, end] = [range.start, range.end].map(|at| DocPos::new(pos.block, at));
                return self.take_out(DocRange::new(start, end), back, by_word);
            }
            None => {}
        }
        if self.cursor.cell.is_none() {
            let block = pos.block + usize::from(!back);
            if block > 0 && block < self.edit.block_count() {
                self.cursor = Cursor::at(self.edit.merge_with_previous(block)?);
            }
        } else if let Some((r, c, p)) = self.cursor.cell {
            let second = p + usize::from(!back);
            let joins = |first| self.edit.joins_in_cell((pos.block, Some((r, c, first))));
            if second.checked_sub(1).is_some_and(joins) {
                self.in_cell(|cell| cell.merge_with_previous(second))?
            }
        }
        Ok(())
    }

    fn format(&mut self, cmd: &str, arg: &str) -> Result<()> {
        use nosos_core::edit::ListEdit;
        if matches!(cmd, "indent" | "outdent" | "list-indent" | "list-outdent") && self.multiple() {
            return self.indent_pieces(
                matches!(cmd, "indent" | "list-indent"),
                cmd.starts_with("list-"),
            );
        }
        let f = self.run()?;
        if cmd.starts_with("list-") {
            let edit = match cmd {
                "list-indent" => ListEdit::Indent,
                "list-outdent" => ListEdit::Outdent,
                "list-style" => ListEdit::Style(arg),
                "list-headings" => ListEdit::Headings,
                "list-bullet" => ListEdit::Bullet(arg),
                "list-continue" => ListEdit::Continue,
                "list-scale" => ListEdit::MarkerScale(arg.parse().map_err(|_| "invalid spacing")?),
                "list-align" => ListEdit::MarkerAlignment(match arg {
                    "center" => nosos_core::MarkerAlignment::Center,
                    "end" => nosos_core::MarkerAlignment::End,
                    _ => nosos_core::MarkerAlignment::Start,
                }),
                "list-restart" => {
                    let digits: String = arg
                        .trim()
                        .chars()
                        .map(|c| match c {
                            '٠'..='٩' => (b'0' + (c as u32 - '٠' as u32) as u8) as char,
                            _ => c,
                        })
                        .collect();
                    ListEdit::Restart(
                        digits
                            .parse()
                            .ok()
                            .filter(|n| *n <= 1_000_000)
                            .ok_or("list needs number")?,
                    )
                }
                _ => return Err("unknown command"),
            };
            return self.change_list(edit).map_err(|error| match error {
                "invalid selection" if cmd == "list-bullet" => "list needs bullet",
                "invalid selection" => "list cannot change",
                _ => error,
            });
        }
        if matches!(cmd, "bullet" | "decimal") {
            let kind = list_kind(self.edit.document(), self.paragraph()?);
            return self.make_list(if kind == cmd { "" } else { cmd });
        }
        let mut run = RunFormatPatch::default();
        let mut para = ParaFormatPatch::default();
        match cmd {
            "highlight" => {
                run.highlight = Some(if arg == "none" {
                    None
                } else {
                    Some(inks::read(arg).ok_or("invalid selection")?)
                })
            }
            "indent" | "outdent" => {
                if !list_kind(self.edit.document(), self.paragraph()?).is_empty() {
                    return self.change_list(if cmd == "indent" {
                        ListEdit::Indent
                    } else {
                        ListEdit::Outdent
                    });
                }
                para.start_by = Some(if cmd == "indent" { 36. } else { -36. });
            }
            "bold" => run.bold = Some(!f.bold),
            "italic" => run.italic = Some(!f.italic),
            "underline-style" => {
                run.underline = Some(arg != "none");
                run.underline_kind = Some(match arg {
                    "none" | "single" => None,
                    "double" | "dotted" | "dash" | "wave" | "thick" | "words" => Some(arg.into()),
                    _ => return Err("unknown command"),
                });
            }
            "underline-color" => {
                run.underline = Some(true);
                run.underline_color = Some(if arg == "auto" {
                    None
                } else {
                    Some(inks::read(arg).ok_or("unknown command")?)
                });
            }
            "letter-spacing" => {
                run.letter_spacing = Some(
                    arg.parse::<f32>()
                        .ok()
                        .filter(|v| v.is_finite())
                        .ok_or("invalid spacing")?,
                )
            }
            "text-scale" => run.text_scale = Some(arg.parse().map_err(|_| "invalid spacing")?),
            "kerning" => {
                run.kern = Some(
                    (arg.parse::<f32>()
                        .ok()
                        .filter(|v| v.is_finite() && *v >= 0.)
                        .ok_or("invalid spacing")?
                        * 2.)
                        .round() as u16,
                )
            }
            "hidden" => run.hidden = Some(!f.hidden),
            "underline" => run.underline = Some(!f.underline),
            "strike" => run.strike = Some(!(f.strike || f.double_strike)),
            "superscript" | "subscript" => {
                let script = if cmd == "superscript" {
                    Script::Above
                } else {
                    Script::Below
                };
                run.script = Some(if f.script == script {
                    Script::None
                } else {
                    script
                })
            }
            "raise" => run.raised_by = Some(1.),
            "lower" => run.raised_by = Some(-1.),
            "position" => {
                let points = arg.parse::<f32>().ok().filter(|n| n.is_finite());
                run.raised = Some(points.ok_or("invalid position")?)
            }
            "caps" => run.caps = Some(!f.caps),
            "small-caps" => run.small_caps = Some(!f.small_caps),
            "font" => run = Self::font_patch(0, arg)?,
            "size" => run.size = Some(fonts::typed_size(arg)?),
            "larger" => run.size_by = Some(1.),
            "smaller" => run.size_by = Some(-1.),
            "rtl" | "ltr" => para.rtl = Some(cmd == "rtl"),
            "start" | "center" | "end-align" | "justify" => {
                para.align = Some(if cmd == "end-align" { "end" } else { cmd }.into())
            }
            "to-left" | "to-right" => return self.align_to_side(cmd == "to-right"),
            "spacing" => {
                let lines = arg.parse().map_err(|_| "invalid spacing")?;
                para.line = Some(Pitch::Lines(lines));
            }
            _ => return Err("unknown command"),
        }
        self.restyle(run, para)
    }

    /// Change the selected text, or the text typed next, and its paragraphs.
    fn restyle(&mut self, run: RunFormatPatch, para: ParaFormatPatch) -> Result<()> {
        tracing::debug!(
            in_table = self.cursor.cell.is_some(),
            whole_cells = self.has_cells(),
            character = !run.is_empty(),
            paragraph = !para.is_empty(),
            "format selection"
        );
        if self.multiple() {
            return self.apply_pieces(|edit, range| {
                if !para.is_empty() {
                    edit.apply_paragraph_format(range.anchor.block, range.focus.block, &para)?;
                }
                edit.apply_run_format(range, &run)
            });
        }
        if self.has_cells() {
            return self.in_chosen_cells(|cell, all| {
                if !para.is_empty() {
                    cell.apply_paragraph_format(0, all.focus.block, &para)?
                }
                cell.apply_run_format(all, &run)
            });
        }
        let range = self.cursor.range;
        if let Some(cell) = self
            .cursor
            .cell
            .filter(|_| !(run.is_empty() || range.is_collapsed()))
        {
            let (start, end) = range.ordered();
            let at = (start.block, Some(cell));
            self.edit
                .format_cell_text(at, start.offset..end.offset, &run)?;
        } else if let Some(cell) = self.cursor.cell.filter(|_| !para.is_empty()) {
            self.edit
                .format_cell_paragraph((range.focus.block, Some(cell)), &para)?;
            if let (Some(rtl), Some(f)) = (para.rtl, &mut self.typing) {
                f.bidi = Some(rtl);
                f.rtl = rtl;
            }
        } else if !para.is_empty() {
            self.edit
                .apply_paragraph_format(range.anchor.block, range.focus.block, &para)?;
            if let Some(rtl) = para.rtl {
                if let Some(f) = &mut self.typing {
                    f.bidi = Some(rtl);
                    f.rtl = rtl;
                }
            }
        } else if range.is_collapsed() {
            let mut next = self.run()?;
            run.apply_to(&mut next);
            self.typing = Some(next);
        } else {
            self.edit.apply_run_format(range, &run)?;
        }
        Ok(())
    }

    fn copy(&mut self, cut: bool) -> Result<()> {
        if cut && self.viewed.is_some() {
            return Err(AWAY);
        }
        if let Some((page, found)) = &self.viewed {
            // What is marked on the page, not a selection out of sight.
            let text = self
                .layout
                .page(*page)
                .and_then(|p| p.text.get(found.clone()));
            let Some(text) = text.filter(|t| !t.is_empty()).map(str::to_owned) else {
                return Ok(());
            };
            return self
                .clipboard()?
                .set_text(text)
                .map_err(|_| "clipboard write failed");
        }
        if self.multiple() {
            return self.copy_pieces(cut);
        }
        if self.has_picture() {
            return self.copy_picture();
        }
        if self.has_cells() {
            let selected = self.selected_rows().ok_or("invalid selection")?;
            let rows = clipboard::visible_rows(&selected, self.show_hidden, cut)?;
            let text = Self::cells_text(&rows);
            let html = clipboard::table_html(self.edit.document(), &rows);
            return self.write_clip(&html, &text);
        }
        let (a, b) = self.cursor.range.ordered();
        if a == b {
            return Ok(());
        }
        let mut out = String::new();
        let mut html = String::new();
        let mut signs = vec![];
        for block in a.block..=b.block {
            if block != a.block {
                out.push('\n');
            }
            if self.cursor.cell.is_none() {
                if let Some(Block::Table(rows)) = self.edit.document().blocks.get(block) {
                    let rows = clipboard::visible_rows(rows, self.show_hidden, cut)?;
                    html.push_str(&clipboard::table_html(self.edit.document(), &rows));
                    out.push_str(&clipboard::grid_text(&rows));
                    continue;
                }
            }
            let p = if self.cursor.cell.is_some() {
                self.paragraph()?
            } else if let Block::Paragraph(p) = &self.edit.document().blocks[block] {
                p
            } else {
                return Err("invalid selection");
            };
            let lo = if block == a.block { a.offset } else { 0 };
            let hi = if block == b.block {
                b.offset
            } else {
                p.runs.iter().map(|r| r.text.len()).sum()
            };
            let (p, part) = clipboard::selection(p, lo..hi, self.show_hidden, cut)?;
            let text: String = p.runs.iter().map(|r| r.text.as_str()).collect();
            let from = out.len();
            out.push_str(text.get(part.clone()).ok_or("invalid selection")?);
            clipboard::paragraph_html(&mut html, self.edit.document(), &p, part.clone());
            let here = nosos_core::edit::signs_in(&p, part).into_iter();
            signs.extend(here.map(|(at, sign)| (from + at, sign)));
        }
        self.write_clip(&html, &out)?;
        symbols::keep_copied(out, signs);
        Ok(())
    }

    fn clipboard(&mut self) -> Result<&mut arboard::Clipboard> {
        if self.clipboard.is_none() {
            self.clipboard = arboard::Clipboard::new().ok();
        }
        self.clipboard.as_mut().ok_or("clipboard unavailable")
    }

    /// Save the document as the file at `path`, or only a copy of its text
    /// (`aside`) if the file holds no more.
    fn save(&mut self, path: &Path, aside: bool) -> Result<()> {
        self.write_to(path, None, aside)
    }

    /// Save or export to `path`. A text export takes the place of a file that
    /// is there only when it was `chosen`: in the system's window, which has
    /// asked, with what the file held then, if it was there. A document never
    /// does here.
    fn write_to(
        &mut self,
        path: &Path,
        chosen: Option<(Option<FileStamp>, bool)>,
        aside: bool,
    ) -> Result<()> {
        if self.is_in_managed_install_dir(path) {
            tracing::warn!(
                "refusing to save or export document inside managed installation directory"
            );
            return Err(INSTALL_DIR_SAVE_ERROR);
        }
        self.security.destination(path)?;
        let source = self.source.clone();
        let source = source.as_deref();
        if saves(path, aside) {
            let bytes = self.written(path)?;
            write_bytes_atomic(&bytes, path, source, false)?;
            self.mark.settle(path, &bytes);
            self.took(path, &bytes);
            return Ok(());
        }
        let doc = self.edit.document();
        let text = if has_extension(path, &["html"]) {
            export_text(doc, ExportFormat::Html)?.into_bytes()
        } else if has_extension(path, &TEXTS) {
            write_as(doc, format_of(path))?
        } else {
            return Err(CHOOSE);
        };
        let (stamp, arabic) = match chosen {
            None => return write_bytes_atomic(&text, path, source, false),
            // No file was there, and one that is there by now stays.
            Some((None, _)) => return write_new_file(&text, path),
            Some((Some(stamp), arabic)) => (stamp, arabic),
        };
        if source.is_some_and(|source| same_file_identity(source, path)) {
            return Err("refusing to overwrite protected input document");
        }
        let done = saving::save(path, &text, stamp, arabic);
        // Text has nothing that Word would keep from running.
        Mark::default().settle_replaced(path, &text, &done);
        let Err(refused) = done else {
            return Ok(());
        };
        let reason = saving::reason_elsewhere(&refused);
        self.save_refused = Some(refused);
        Err(reason)
    }

    /// The document was written to the file at `path`, as `bytes`. From here on
    /// that is the file being edited.
    fn took(&mut self, path: &Path, bytes: &[u8]) {
        let (before, format) = (self.edit.document().format, format_of(path));
        let controls = format.is_open_document()
            && !before.is_open_document()
            && self.edit.document().content_control_count() > 0;
        self.edit.set_format(format);
        self.saved = Some(path.to_owned());
        self.protection = None;
        self.recent.saved(path);
        self.in_place(bytes);
        // What is on screen has more to it than the file, which is no news to
        // those who chose it for all new documents.
        let settings = self.settings.as_deref().filter(|_| self.fresh);
        let usual = settings.is_some_and(|f| crate::settings::default_format(f) == format);
        if self.hint.is_none() && !usual {
            self.hint = match format {
                DocumentFormat::Markdown if !before.is_text() => Some(NOW_MARKDOWN),
                DocumentFormat::PlainText if before != format => Some(NOW_TEXT),
                _ if controls => Some(NOW_UNCONTROLLED),
                _ => None,
            }
        }
        self.fresh = false;
    }

    /// Asks where to save or export with the system's own window, instead of the dialog
    /// that asks for a path. The window suggests what the dialog would.
    fn pick_place(shared: &Rc<RefCell<Self>>, ui: &EditorWindow) {
        let arabic = ui.get_ui_rtl();
        let say = |ar: &str, en: &str| if arabic { ar } else { en }.to_owned();
        let suggested = PathBuf::from(ui.get_destination().as_str());
        let dialog = ui.get_dialog();
        let aside = dialog == "export";
        ui.set_dialog("".into());
        let extension = shared.borrow().extension();
        let word = if shared.borrow().edit.document().has_macros() {
            "docm"
        } else {
            "docx"
        };
        let mut kinds = vec![
            (say("مستند Word", "Word document"), word),
            (
                say(
                    "نص OpenDocument ‏(.odt) — دون وحدات ماكرو Word أو تخطيطات المقاطع المتعددة",
                    "OpenDocument Text (.odt) — excludes Word macros and multiple section layouts",
                ),
                "odt",
            ),
            ("Markdown".to_owned(), "md"),
            (say("نص عادي", "Plain text"), "txt"),
            (
                say(
                    "نص OpenDocument في ملف XML واحد (.fodt)",
                    "Flat OpenDocument Text, one XML file (.fodt)",
                ),
                "fodt",
            ),
            (
                say("قالب OpenDocument ‏(.ott)", "OpenDocument template (.ott)"),
                "ott",
            ),
            (say("نص منسق (.rtf)", "Rich Text Format (.rtf)"), "rtf"),
        ];
        if word == "docx" {
            kinds.push((say("قالب Word (.dotx)", "Word template (.dotx)"), "dotx"));
        }
        kinds.push((
            say(
                "قالب Word يدعم وحدات الماكرو (.dotm)",
                "Word macro-enabled template (.dotm)",
            ),
            "dotm",
        ));
        if let Some(index) = kinds.iter().position(|(_, ext)| *ext == extension) {
            let own = kinds.remove(index);
            kinds.insert(0, own)
        }
        let title = if aside {
            kinds.push((say("صفحة ويب", "Web page"), "html"));
            say("تصدير", "Export")
        } else {
            say("حفظ باسم", "Save as")
        };
        let ask = Save {
            title,
            kinds: kinds
                .into_iter()
                .map(|(name, ending)| (name, vec![ending.to_owned()]))
                .collect(),
            folder: suggested.parent().map(Path::to_owned),
            name: suggested
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
        };
        // With another window of the system open, this one does not come up.
        if !files::asking() {
            shared.borrow_mut().naming = true;
        }
        let (shared, weak) = (shared.clone(), ui.as_weak());
        files::save(ui.window(), ask, move |answer| {
            let Some(ui) = weak.upgrade() else { return };
            let mut editor = shared.borrow_mut();
            editor.naming = false;
            if editor.is_update_installing(&ui) {
                return;
            }
            match answer {
                Answer::Files(paths) => {
                    let Some(path) = paths.first() else { return };
                    // The document is saved, not the header that is open.
                    let saved = editor.close_margin().and_then(|()| {
                        editor.transact(|e| {
                            e.unwritten = None;
                            e.rtf_answer = None;
                            let saved = e.save_chosen(&ui, path, aside);
                            saved.map_err(|error| e.offer_copy(&ui, error))
                        })
                    });
                    // The window still closes once the user agrees to the loss.
                    let asks = saved == Err(rtf_loss::ASKS);
                    let closing = !asks && std::mem::take(&mut editor.closing);
                    // A notice, such as the place of another version, is there to be read.
                    let closing = closing && saved.is_ok();
                    editor.sync(&ui, saved.err());
                    if closing && !editor.dirty() {
                        drop(editor);
                        let _ = ui.hide();
                        return;
                    }
                }
                Answer::Cancelled => editor.closing = false,
                // The user types the path instead.
                Answer::Unavailable => ui.set_dialog(dialog),
            }
            drop(editor);
            ui.invoke_focus_dialog();
        });
    }

    /// Save to the place the user chose in the system's window. It has asked
    /// before a file that is there is replaced.
    fn save_chosen(&mut self, ui: &EditorWindow, path: &Path, aside: bool) -> Result<()> {
        if self.legacy_source
            && self
                .source
                .as_deref()
                .is_some_and(|source| same_file_identity(source, path))
        {
            return Err("refusing to overwrite protected input document");
        }
        if !saves(path, aside) {
            let seen = saving::seen(path)?;
            return self.write_to(path, Some((seen, ui.get_ui_rtl())), aside);
        }
        let own = self
            .place()
            .is_some_and(|own| same_file_identity(own, path));
        let stamp = match saving::seen(path)? {
            // What another program wrote into the open file since is not
            // known to the user, so it is not replaced here either.
            Some(_) if own => self.stamp,
            seen => seen,
        };
        self.save_over(ui, path, aside, stamp)
    }

    /// Save to the chosen place, which held what `stamp` says when it was
    /// chosen. Without one there was no file.
    fn save_over(
        &mut self,
        ui: &EditorWindow,
        path: &Path,
        aside: bool,
        stamp: Option<FileStamp>,
    ) -> Result<()> {
        let own = self
            .place()
            .is_some_and(|own| same_file_identity(own, path));
        let ask = |e: &mut Self, error| {
            let way = rtf_loss::Way::Chosen(aside, stamp);
            e.ask_about_loss(ui, error, path, way)
        };
        let Some(stamp) = stamp.filter(|_| !self.is_in_managed_install_dir(path)) else {
            // A new file, or one that is never saved over.
            return self.save(path, aside).map_err(|e| ask(self, e));
        };
        let bytes = self.written(path).map_err(|e| ask(self, e))?;
        let done = saving::save(path, &bytes, stamp, ui.get_ui_rtl());
        // The open file itself keeps the mark it has, or that the user took away.
        if !own || matches!(done, Err(Refused::Deleted(_))) {
            self.mark.settle_replaced(path, &bytes, &done);
        } else if self.restored {
            self.mark.give_back(path, &bytes, &done);
        }
        let refused = done.err();
        // One that was kept is beside the file, and the notice says where.
        if matches!(refused, None | Some(Refused::Kept(_))) {
            self.took(path, &bytes);
        }
        let Some(refused) = refused else {
            return Ok(());
        };
        let reason = if own {
            saving::reason(&refused)
        } else {
            saving::reason_elsewhere(&refused)
        };
        self.save_refused = Some(refused);
        Err(reason)
    }

    /// The document as its file is to be.
    fn written(&mut self, path: &Path) -> Result<Vec<u8>> {
        self.unwritten = None;
        self.security.destination(path)?;
        let doc = self.edit.document();
        let mut lost = vec![];
        let format = if has_extension(path, &["rtf"]) {
            DocumentFormat::RichText
        } else if has_extension(path, &["dotx", "dotm"]) {
            DocumentFormat::Word
        } else {
            format_of(path)
        };
        let found = nosos_core::write::assess_save(doc, format);
        tracing::info!(
            event = "document.save.assess",
            ?format,
            route = ?found.route,
            issues = ?found.issues,
            objects = found.preserved_objects,
            losses = found.rtf_losses.len(),
            "assessed a save"
        );
        if let Some(reason) = found.refusal() {
            tracing::warn!(
                event = "document.save.refused",
                ?format,
                route = ?found.route,
                issues = ?found.issues,
                "a save was refused before anything was written"
            );
            self.unwritten = Some(reason);
            return Err(reason);
        }
        if has_extension(path, &["rtf"]) {
            lost = found.rtf_losses;
            let result = nosos_core::rtf::write(doc);
            tracing::info!(success = result.is_ok(), "RTF serialization completed");
            result
        } else if has_extension(path, &["dotx", "dotm"]) {
            let macros = has_extension(path, &["dotm"]);
            if doc.has_macros() && !macros {
                return Err("save as .docm");
            }
            let result = nosos_core::write::write_template(doc, macros);
            tracing::info!(
                success = result.is_ok(),
                "Word template serialization completed"
            );
            result
        } else if format_of(path) != DocumentFormat::Word {
            let format = format_of(path);
            let result = write_as(doc, format);
            tracing::info!(success = result.is_ok(), ?format, "serialization completed");
            result
        } else {
            if doc.has_macros() != has_extension(path, &["docm"]) {
                return Err(if doc.has_macros() {
                    "save as .docm"
                } else {
                    "save as .docx"
                });
            }
            let result = write_docx(doc).and_then(|bytes| self.security.encode(bytes));
            if doc.odt_origin.is_some() {
                tracing::info!(
                    success = result.is_ok(),
                    blocks = doc.blocks.len(),
                    "OpenDocument to Word conversion completed"
                );
            }
            result
        }
        .inspect_err(|reason| self.unwritten = Some(reason))
        .and_then(|bytes| {
            if self.security.signed && !self.signature_told && !self.signature_preserved(&bytes) {
                self.signature_told = true;
                return Err(SIGN_FIRST);
            }
            self.agreed_to_lose(path, lost)?;
            Ok(bytes)
        })
    }

    /// A save was refused. When that is because the file cannot take the
    /// changes, offer to save what is on screen as a new file.
    fn offer_copy(&mut self, ui: &EditorWindow, error: &'static str) -> &'static str {
        // An update waits for the answer to its own question.
        if self.security.password.is_some()
            || self.security.override_mode
            || !self.security.mode.is_empty()
            || !self.security.comments.is_empty()
            || self.unwritten.is_none()
            || ui.get_asking_update()
        {
            return error;
        }
        let Ok(copy) = plain_copy(self.edit.document()) else {
            return error;
        };
        if self.ask_for_name(ui, "save-copy").is_err() {
            return error;
        }
        let path = PathBuf::from(ui.get_destination().as_str()).with_extension("docx");
        ui.set_destination(path.to_string_lossy().as_ref().into());
        self.closing = false;
        self.copy = Some(copy);
        COPY_OFFERED
    }

    /// Write the offered copy. The document stays as it is, not saved.
    fn save_copy(&mut self, ui: &EditorWindow, path: &Path) -> Result<()> {
        if !has_extension(path, &["docx"]) {
            return Err("save as .docx");
        }
        if self.is_in_managed_install_dir(path) {
            return Err(INSTALL_DIR_SAVE_ERROR);
        }
        let copy = self.copy.as_ref().ok_or("no destination")?;
        write_bytes_atomic(&copy.bytes, path, self.source.as_deref(), false)?;
        self.mark.settle(path, &copy.bytes);
        ui.set_dialog("".into());
        ui.invoke_focus_editor();
        self.hint = Some(COPY_SAVED);
        Ok(())
    }

    /// What to tell of a copy: why it is offered, and what it lacks.
    fn about_copy(&self, offered: bool, arabic: bool) -> String {
        let lost = self.copy.as_ref().map_or(&[][..], |copy| &copy.lost);
        let names: Vec<&str> = lost.iter().filter_map(|l| lost_name(*l, arabic)).collect();
        let mut out = String::new();
        if offered {
            let reason = self.unwritten.unwrap_or_default();
            let own = explained(reason, arabic).unwrap_or(if arabic {
                "لا يستطيع ملف المستند حفظ تغييراتك."
            } else {
                "The file of this document can't take your changes."
            });
            out.push_str(own);
            out.push_str(if arabic {
                "\nأو احفظ نسخة في ملف جديد فيها النص كله"
            } else {
                "\nOr save a copy as a new file. It has all of your text"
            });
        } else {
            out.push_str(if arabic {
                "استُعيد النص كله في ملف جديد"
            } else {
                "All of your text was restored, as a new file"
            });
        }
        if !names.is_empty() {
            out.push_str(if arabic { "، دون: " } else { ", without: " });
            out.push_str(&names.join(if arabic { "، " } else { ", " }));
        }
        out.push('.');
        out
    }

    /// The name of the document without its ending.
    pub(crate) fn title(&self, arabic: bool) -> String {
        self.saved
            .as_ref()
            .or(self.source.as_ref())
            .and_then(|p| p.file_stem())
            .map_or_else(
                || untitled(arabic).into(),
                |n| n.to_string_lossy().into_owned(),
            )
    }

    pub(crate) fn desktop(&self) -> Desktop {
        self.desktop
    }

    /// Where a PDF of the document would go: beside it, unless it is a copy
    /// that is about to go or lies in the folder of the app.
    pub(crate) fn pdf_path(&self, arabic: bool) -> PathBuf {
        let name = format!("{}.pdf", self.title(arabic));
        self.place()
            .filter(|p| !passing(p) && !self.is_in_managed_install_dir(p))
            .and_then(|p| Some(p.parent()?.to_path_buf()))
            .or_else(documents)
            .unwrap_or_default()
            .join(name)
    }

    /// The print window closed.
    pub(crate) fn printed(&mut self, ui: &EditorWindow, outcome: &Outcome) {
        self.sync(ui, None);
        if let Some(told) = crate::print::told(outcome, ui.get_ui_rtl()) {
            ui.set_notice(told.into());
        }
    }

    /// The kind of file this document can be saved as.
    fn extension(&self) -> &'static str {
        if self.protection == Some(Protection::Legacy) {
            return "docx";
        }
        if let Some(path) = self.place() {
            for ext in ["rtf", "dotx", "dotm"] {
                if has_extension(path, &[ext]) {
                    return ext;
                }
            }
        }
        let doc = self.edit.document();
        let word = if doc.has_macros() { "docm" } else { "docx" };
        let format = match doc.format {
            DocumentFormat::Word if self.fresh && !doc.has_macros() => {
                let folder = self.settings.as_deref();
                folder.map_or(DocumentFormat::Word, crate::settings::default_format)
            }
            format => format,
        };
        // A password and limits on editing are only for Word files.
        let allowed = self
            .security
            .destination(&Path::new("a").with_extension(format.extension()));
        match format {
            DocumentFormat::Word => word,
            _ if allowed.is_err() => word,
            format => format.extension(),
        }
    }

    /// The window is closed. A recovery copy still being written ends
    /// first, so that the end of the app leaves none of work that was saved
    /// or discarded. A window can also end without a question, when a desktop
    /// on Linux takes the display away: unsaved work gets its last copy then.
    pub fn closed(&mut self) {
        self.timer = None;
        let start = std::time::Instant::now();
        let updating = self.update_installing.load(Ordering::SeqCst);
        if self.dirty() && !self.let_go && !updating && !self.copy_now(LAST_COPY) {
            tracing::warn!("the window ended without a copy of the last changes");
        }
        self.last_words();
        if let Some(updater) = self.updater.take() {
            updater.shutdown();
        }
        let unchanged = !self.dirty() && !updating;
        if let Some(recovery) = &mut self.recovery {
            // Changes that were taken back need no copy, nor a wait for one.
            if unchanged {
                recovery.clear();
            }
            // One that is stuck has had its time.
            recovery.finish_in(LAST_COPY.saturating_sub(start.elapsed()))
        }
    }

    /// The document is in its file as it is now.
    fn settled(&mut self) {
        self.security.changed = false;
        self.edit.mark_saved();
        // What was brought in is in the file too, and no news any more.
        self.brought = false;
        if let Some(recovery) = &mut self.recovery {
            recovery.clear();
        }
    }

    /// Save over the file the document is from. One that cannot be saved over
    /// is saved under a new name.
    fn save_in_place(&mut self, ui: &EditorWindow) -> Result<()> {
        if let Some(path) = self.place() {
            if self.is_in_managed_install_dir(path) {
                tracing::warn!("refusing in-place save inside managed installation directory");
                let _ = self.ask_for_name(ui, "save");
                return Err(INSTALL_DIR_SAVE_ERROR);
            }
        }
        let (Some(stamp), true) = (self.stamp, self.place().is_some()) else {
            return self.ask_for_name(ui, "save");
        };
        if !self.dirty() {
            return Ok(());
        }
        let destination = self.place().ok_or("no destination")?.to_owned();
        let path = destination.as_path();
        let bytes = self
            .written(path)
            .map_err(|e| self.ask_about_loss(ui, e, path, rtf_loss::Way::InPlace))?;
        let done = saving::save(path, &bytes, stamp, ui.get_ui_rtl());
        if self.restored {
            self.mark.give_back(path, &bytes, &done);
        }
        let Err(refused) = done else {
            self.in_place(&bytes);
            return Ok(());
        };
        let reason = saving::reason(&refused);
        match &refused {
            // The document is in its file. What another program wrote at the
            // last moment is beside it, and the notice says where.
            Refused::Kept(_) => self.in_place(&bytes),
            // Another window is at it: the same command works in a moment.
            Refused::Busy => {}
            refused => {
                if let Refused::Deleted(ours) = refused {
                    self.mark.settle(ours, &bytes);
                    // There is no file to save over any more.
                    self.stamp = None;
                }
                self.ask_for_name(ui, "save")?
            }
        }
        self.save_refused = Some(refused);
        Err(reason)
    }

    /// `bytes` took the place of the file.
    fn in_place(&mut self, bytes: &[u8]) {
        self.stamp = Some(FileStamp::of(bytes));
        self.restored = false;
        self.in_file = true;
        self.edit.clear_rtf_unread();
        self.unsigned(bytes);
        self.settled();
    }

    /// Tell of the version an interrupted save left beside the file.
    fn tell_interrupted(&mut self, arabic: bool) {
        // The notice has room for one thing, and an update tells what it could
        // not open only now. This one can wait until the file is opened again.
        if self.stamp.is_none() || self.hint == Some(SOME_NOT_REOPENED) {
            return;
        }
        let path = self.source.as_deref();
        self.interrupted = path.and_then(|path| saving::interrupted(path, arabic));
        if let Some(found) = &self.interrupted {
            self.mark.add_to(found.path());
            self.hint = Some(INTERRUPTED);
        }
    }

    fn signature_preserved(&self, bytes: &[u8]) -> bool {
        if self.security.password.is_some() {
            self.security.saved_signed
        } else {
            nosos_core::is_signed(bytes)
        }
    }

    /// Tell, once, that a save took the signature of the document away.
    fn unsigned(&mut self, bytes: &[u8]) {
        if self.security.signed && !self.signature_removed && !self.signature_preserved(bytes) {
            self.signature_removed = true;
            self.hint = Some(SIGNATURE_REMOVED);
        }
    }

    fn ask_for_name(&self, ui: &EditorWindow, dialog: &str) -> Result<()> {
        let extension = self.extension();
        let name = |stem: &std::ffi::OsStr, end: &str| {
            let mut name = stem.to_owned();
            name.push(end);
            name.push(".");
            name.push(extension);
            name
        };
        let path = match self.place() {
            None => documents()
                .unwrap_or_default()
                .join(name("Untitled".as_ref(), "")),
            Some(path) => {
                let stem = path.file_stem().unwrap_or_default();
                match documents().filter(|_| passing(path) || self.is_in_managed_install_dir(path))
                {
                    // A copy that is about to go, or a file inside the managed install
                    // folder, is saved where files stay.
                    Some(folder) if !folder.join(name(stem, "")).exists() => {
                        folder.join(name(stem, ""))
                    }
                    Some(folder) => folder.join(name(stem, "-edited")),
                    None => path.with_file_name(name(stem, "-edited")),
                }
            }
        };
        let path = std::path::absolute(path).map_err(|_| "unknown current directory")?;
        ui.set_destination(path.to_str().ok_or("path is not valid UTF-8")?.into());
        ui.set_dialog(dialog.into());
        Ok(())
    }

    fn command(&mut self, ui: &EditorWindow, cmd: &str, arg: &str) -> Result<()> {
        if matches!(
            cmd,
            "commit"
                | "text"
                | "enter"
                | "paste"
                | "paste-plain"
                | "paste-match"
                | "paste-option"
                | "symbol-insert"
                | "symbol-code"
        ) {
            self.leave_picture();
        }
        let range = self.cursor.range;
        let pos = range.focus;
        if !matches!(cmd, "refresh" | "language") {
            self.hint = None;
        }
        if self.cursor.whole.is_some()
            && self.multiple()
            && !matches!(cmd, "delete" | "backspace" | "refresh" | "language")
        {
            self.cursor.whole = None;
        }
        if self.picture_command(ui, cmd, arg)? {
            return Ok(());
        }
        // These are about one place.
        if matches!(cmd, "paragraph-text" | "symbol-code") {
            self.cursor.cells = None;
        }
        match cmd {
            "text-language"
            | "language-save"
            | "grammar"
            | "thesaurus"
            | "suggestion-use"
            | "suggestion-ignore"
            | "suggestion-ignore-rule"
            | "word-count"
            | "properties"
            | "properties-save"
            | "remove-personal" => self.writing(ui, cmd)?,
            "typography" => self.typography(arg)?,
            "view" => self.choose_view(arg)?,
            "reading-turn" => self.turn_reading(ui, arg == "right")?,
            "formatting-marks" => {
                let show = !ui.get_show_formatting();
                if show != self.show_hidden {
                    self.toggle_hidden()?;
                }
                ui.set_show_formatting(show);
            }
            "show-hidden" => self.toggle_hidden()?,
            "change-case" => self.turn_case(arg)?,
            "text-tool" => self.text_command(ui, arg)?,
            "macros" | "macro-show" | "macro-record" | "macro-save" | "macro-discard"
            | "macro-run" | "macro-rename" | "macro-delete" => self.macro_command(ui, cmd)?,
            "refresh" => {
                if ui.get_dialog().is_empty() {
                    self.security.pending = None;
                    // The question about an RTF file was answered with Cancel.
                    if self.rtf_ask.take().is_some() {
                        self.closing = false;
                    }
                }
            }
            "track-changes" => {
                if self.in_margin() || self.restricted {
                    return Err(RESTRICTED);
                }
                self.edit
                    .set_tracking(!self.edit.document().track_changes)?;
            }
            "comments" | "new-comment" | "thread" => {
                if self.in_margin() {
                    return Err(RESTRICTED);
                }
                let mut i = ui.get_review_index().max(0) as usize;
                if cmd != "thread" {
                    i = 0;
                    ui.set_destination("".into());
                }
                match arg {
                    "prev" => i = i.saturating_sub(1),
                    "next" => i += 1,
                    "add" | "reply" | "resolve" | "delete" | "edit" => {
                        if self.restricted {
                            return Err(RESTRICTED);
                        }
                        self.edit
                            .comment(range, i, arg, ui.get_destination().as_str())?;
                        ui.set_destination("".into());
                    }
                    _ => (),
                }
                let notes = self.edit.comments()?;
                if matches!(arg, "add" | "reply") {
                    i = notes.len()
                }
                i = i.min(notes.len().saturating_sub(1));
                if matches!(arg, "prev" | "next" | "delete") || cmd == "comments" {
                    if let Some(pos) = self.edit.comment_position(&notes, i) {
                        self.caret_at(pos)
                    } else if arg == "delete" {
                        self.caret_at(DocPos::default())
                    }
                }
                let ar = ui.get_ui_rtl();
                let labels = notes
                    .iter()
                    .enumerate()
                    .map(|(j, n)| {
                        let state = if n.resolved {
                            if ar {
                                "تم الحل · "
                            } else {
                                "Resolved · "
                            }
                        } else {
                            ""
                        };
                        let parent = n
                            .parent
                            .map_or_else(String::new, |p| format!("↳ {} · ", p + 1));
                        SharedString::from(format!(
                            "{} · {parent}{state}\u{2068}{}\u{2069} · \u{2068}{}\u{2069}",
                            j + 1,
                            n.author,
                            n.text
                        ))
                    })
                    .collect::<Vec<_>>();
                if arg == "load" {
                    if let Some(n) = notes.get(i) {
                        ui.set_destination(n.text.as_str().into());
                    }
                }
                ui.set_review_items(model(labels));
                ui.set_review_index(i as i32);
                ui.set_dialog("comments".into());
            }
            "typing-options" | "typing-save" | "typing-add" | "typing-delete" => {
                self.typing_options(ui, cmd, arg)?
            }
            "template" => {
                self.open_template(arg)?;
                ui.set_dialog("".into());
            }
            "goto-run" => self.navigate_number(ui, arg)?,
            "chapter-up" | "chapter-down" | "chapter-drop" | "chapter-raise" | "chapter-lower" => {
                self.chapter(cmd, arg)?
            }
            "accessibility" => {}
            "access-go" | "access-fix" => self.access_action(ui, cmd == "access-fix")?,
            "research" | "research-action" => {
                let result = self.research_command(ui, cmd == "research", arg);
                tracing::info!(
                    action = arg,
                    success = result.is_ok(),
                    "Word reference or equation command"
                );
                result?;
            }
            "content-control" | "content-action" => {
                self.content_command(ui, cmd == "content-control", arg)?
            }
            "organizer" | "organizer-action" => {
                let result = self.organizer_command(ui, cmd == "organizer", arg);
                if arg != "select" {
                    tracing::info!(action = arg, success = result.is_ok(), "style organizer");
                }
                result?;
            }
            "controls" | "control-select" | "control-save" | "control-insert" => {
                self.form_control(ui, cmd)?
            }
            "comment" | "protect" | "password" | "limit" | "remove-password" => {
                self.protect(ui, cmd, arg)?
            }
            "language" => self.follow_language(ui.get_ui_rtl())?,
            // In a window of its own: nothing happens to what is open here.
            "new" => {
                if !(self.desktop.window)(None) {
                    return Err(NO_WINDOW);
                }
                // The user went on: a file on a slow drive is not wanted now.
                self.late.clear();
                self.recent.stop();
            }
            "discard" => {
                self.let_go = true;
                if let Some(recovery) = &mut self.recovery {
                    recovery.clear();
                }
                ui.hide().map_err(|_| "could not close editor")?;
                self.timer = None;
            }
            "save" => {
                self.closing = false;
                self.save_in_place(ui).map_err(|e| self.offer_copy(ui, e))?
            }
            "save-close" => {
                // For an update the window stays until every window is ready.
                self.closing = !ui.get_asking_update();
                let saved = self.save_in_place(ui).map_err(|e| self.offer_copy(ui, e));
                // Back to the document, with the reason. An update still waits for an answer.
                if saved.is_err() && self.closing && ui.get_dialog() == "close" {
                    self.closing = false;
                    ui.set_dialog("".into());
                }
                saved?;
                if self.dirty() {
                    // It asks for a name now.
                } else if ui.get_asking_update() {
                    ui.set_dialog("".into());
                } else {
                    ui.hide().map_err(|_| "could not close editor")?
                }
            }
            "restore" => {
                ui.set_dialog("".into());
                self.restore()?
            }
            "forget" => {
                if !self.offers.is_empty() {
                    self.offers.remove(0).discard();
                }
                self.offer(ui);
            }
            "undo" | "redo" => {
                if self.restricted {
                    return Err(RESTRICTED);
                }
                let changed = if cmd == "undo" {
                    self.edit.undo()
                } else {
                    self.edit.redo()
                };
                if changed {
                    self.viewed = None;
                    (self.cursor, self.pieces) = self
                        .history
                        .get(&self.edit.revision())
                        .cloned()
                        .unwrap_or_default();
                    self.typing = None;
                }
            }
            // Enter does not take the text of many cells away.
            "enter" if self.has_cells() => self.cursor.cells = None,
            "enter" if self.multiple() => self.replace(range, "\n")?,
            "commit" => self.replace_input(range, arg, false)?,
            "paragraph-text" => self.replace_paragraph_text(arg)?,
            "text" => {
                if !arg.is_empty()
                    && !arg
                        .chars()
                        .any(|c| c.is_control() || ('\u{f700}'..='\u{f8ff}').contains(&c))
                {
                    self.replace(range, arg)?;
                }
            }
            "enter" => {
                let look = self.next_look();
                let next = if let Some(cell) = self.cursor.cell {
                    return self.enter_in_cell(cell.2);
                } else if range.is_collapsed() {
                    // In an item without text, the end of its list, as in Word.
                    let marker = self.marker_len(pos.block);
                    if marker > 0 && self.text()?.len() == marker {
                        return self.make_list("");
                    }
                    self.edit.split_paragraph(pos)?
                } else {
                    self.replace(range, "\n")?;
                    self.cursor.range.focus
                };
                self.cursor = Cursor::at(next);
                self.typing = look;
            }
            "backspace" | "delete" => {
                // What a press selected goes with the next one, not while the
                // key is held.
                let is_held = arg.ends_with("held");
                if !is_held || self.cursor.whole != Some(range) {
                    self.erase(cmd == "backspace", arg.starts_with("word"))?
                }
            }
            "tables" => self.table_command(ui, cmd, arg)?,
            _ if cmd == "table" || cmd.starts_with("table-") => self.table_command(ui, cmd, arg)?,
            "select-similar" => self.similar()?,
            "all" if self.whole_table() || self.multiple() => self.select_document()?,
            "all" if self.all_in_table()? => {}
            "all" if self.cursor.cell.is_none() => self.select_document()?,
            "column-break" if self.cursor.cell.is_none() && !self.in_margin() => {
                self.replace_input(range, "\u{b}", false)?
            }
            "break" => {
                self.cursor = Cursor::at(DocPos::new(self.edit.insert_page_break(pos.block)?, 0));
                self.typing = None;
            }
            "all" => {
                self.cursor.range = DocRange::new(
                    DocPos::new(pos.block, 0),
                    DocPos::new(pos.block, self.text()?.len()),
                );
                self.cursor.forget();
                self.viewed = None;
                self.typing = None;
                self.edit.break_typing_coalesce();
            }
            "cut" if self.multiple() => {
                if self.viewed.is_some() {
                    return Err(AWAY);
                }
                self.copy_pieces(true)?;
                self.replace(range, "")?;
            }
            "cut" if self.has_cells() => self.cut_cells()?,
            "copy" | "cut" => {
                self.copy(cmd == "cut")?;
                if cmd == "cut" && self.has_picture() {
                    self.remove_picture()?;
                } else if cmd == "cut" {
                    self.replace(range, "")?;
                }
            }
            "paste" | "paste-match" | "paste-plain" | "paste-option" => {
                self.paste_clip(ui, cmd, arg)?
            }
            "open" => {
                ui.set_destination("".into());
                ui.set_dialog("open".into());
            }
            "write" if ui.get_dialog() == "open" => {
                // "Copy as path" puts quotes around it.
                let path = arg.trim().trim_matches('"').trim();
                if path.is_empty() {
                    return Err(FILE_UNREADABLE);
                }
                self.open(ui, Path::new(path))?;
            }
            "find-next" | "find-previous" => self.find(ui, arg, cmd == "find-previous")?,
            "find-options" => self.show_find_styles(ui)?,
            "replace" => self.replace_one(ui)?,
            "replace-all" => self.replace_all(ui)?,
            "link" => {
                let run = self.run()?;
                let link = match (run.link, run.reference) {
                    (Some(link), _) => link.to_string(),
                    (_, Some(nosos_core::Reference::Target(name))) => format!("#{name}"),
                    _ => return Err(NO_LINK),
                };
                self.follow(ui, link)?;
            }
            "toc" | "toc-update" | "footnote" | "footnote-edit" | "footnote-save" => {
                if self.restricted {
                    return Err(RESTRICTED);
                }
                // The text of a note can be changed from a table too.
                let editing = cmd == "footnote-edit"
                    || cmd == "footnote-save" && ui.get_dialog() == "footnote-edit";
                if self.cursor.cell.is_some() && !editing {
                    return Err("invalid selection");
                }
                let at = (pos.block, self.cursor.cell);
                match cmd {
                    "footnote" | "footnote-edit" => {
                        let mut end = false;
                        let text = if editing {
                            let note = self.edit.note_at(at, pos.offset);
                            let (id, text) = note.ok_or("invalid selection")?;
                            end = id.starts_with("end:");
                            text
                        } else {
                            String::new()
                        };
                        ui.set_note_is_end(end);
                        ui.set_field_instruction(text.into());
                        ui.set_dialog(cmd.into());
                    }
                    _ if editing => {
                        let note = self.edit.note_at(at, pos.offset);
                        let (id, _) = note.ok_or("invalid selection")?;
                        self.edit.set_note(&id, arg)?;
                        self.viewed = None;
                        ui.set_dialog("".into());
                    }
                    _ => {
                        let next = if cmd == "footnote-save" {
                            self.edit.footnote(pos, arg, false)?
                        } else {
                            self.edit.table_of_contents(pos.block, cmd == "toc")?
                        };
                        self.cursor = Cursor::at(next);
                        self.viewed = None;
                        ui.set_dialog("".into());
                    }
                }
            }
            "caption" | "figure-list" | "references-update" => {
                if self.restricted {
                    return Err(RESTRICTED);
                }
                let ar = ui.get_ui_rtl();
                if cmd == "references-update" {
                    if self.edit.document().origin.is_some() && !self.in_margin() {
                        self.edit.edit_together(|e| {
                            e.update_references()?;
                            e.refresh_listings()
                        })?;
                    } else {
                        self.edit.update_references()?;
                    }
                    if let Ok(text) = self.text() {
                        let mut offset = pos.offset.min(text.len());
                        while !text.is_char_boundary(offset) {
                            offset -= 1
                        }
                        self.caret_at(DocPos::new(pos.block, offset));
                    }
                    self.hint = Some(if ar {
                        "تم تحديث التسميات والإحالات والقوائم."
                    } else {
                        "Captions, references and lists updated."
                    });
                    tracing::debug!("Updated document references");
                } else {
                    let label = match (arg.starts_with("table"), ar) {
                        (true, true) => "جدول",
                        (true, false) => "Table",
                        (false, true) => "شكل",
                        (false, false) => "Figure",
                    };
                    let next = if cmd == "caption" {
                        self.edit
                            .caption(pos.block, arg.ends_with("above"), label)?
                    } else {
                        self.edit.figure_list(pos.block, label)?
                    };
                    self.leave_picture();
                    self.cursor.cell = None;
                    self.viewed = None;
                    self.caret_at(next);
                    tracing::debug!(
                        list = cmd == "figure-list",
                        above = arg.ends_with("above"),
                        "Inserted document field"
                    );
                }
            }
            "bookmarks" | "bookmarks-name" | "bookmarks-location" | "bookmark-go"
            | "bookmark-delete" | "bookmark-add" | "bookmark-rename" => self.bookmarks(ui, cmd)?,
            "link-edit" => self.edit_link(ui)?,
            "ruler-edit" => self.ruler_edit(arg)?,
            "paragraph" | "paragraph-rule" | "paragraph-special" | "paragraph-save" => {
                self.paragraph_command(ui, cmd, arg)?
            }
            "field" => {
                ui.set_field_instruction("DATE".into());
                ui.set_dialog("field".into());
            }
            "field-code" | "field-update" | "field-insert" => {
                // A new field goes into the text only.
                if cmd == "field-insert" && self.cursor.cell.is_some() {
                    return Err("no document field");
                }
                if cmd == "field-code" {
                    let code = self
                        .edit
                        .field_code_at(&self.field_parts())
                        .ok_or("no document field")?;
                    ui.set_field_instruction(code.into());
                    ui.set_dialog("field-code".into());
                } else {
                    let ar = ui.get_ui_rtl() || self.run()?.rtl;
                    let file = self.place().and_then(|p| p.file_name()).map_or_else(
                        || untitled(ar).to_owned(),
                        |s| s.to_string_lossy().into_owned(),
                    );
                    let insert = cmd == "field-insert";
                    let result = self.transact(|e| {
                        e.leave_picture();
                        if insert {
                            if !e.cursor.range.is_collapsed() {
                                e.replace(e.cursor.range, "")?;
                            }
                            let pos = e.edit.insert_document_field(
                                e.cursor.range.focus,
                                arg,
                                &file,
                                ar,
                            )?;
                            e.cursor = Cursor::at(pos);
                        } else {
                            e.update_fields(&file, ar)?;
                        }
                        Ok(())
                    });
                    tracing::info!(insert, success = result.is_ok(), "document field operation");
                    result?;
                    ui.set_dialog("".into());
                }
            }
            "word-tools" => self.open_word_tool(ui, arg)?,
            "word-apply" => self.apply_word_tool(ui)?,
            "file-tools" => self.show_exchange(ui, arg)?,
            "file-apply" => self.apply_exchange(ui)?,
            "mail-merge" => self.merge_command(ui, arg)?,
            "symbols" | "symbol-insert" | "symbol-code" => self.symbol_command(ui, cmd, arg)?,
            "fonts" | "font-pick" | "font-size" => self.font_command(ui, cmd, arg)?,
            "painter" | "painter-lock" | "painter-cancel" | "copy-format" | "paint"
            | "apply-format" | "clear-characters" | "clear-paragraphs" | "clear-all" => {
                self.paint_command(ui, cmd)?
            }
            "style-new" | "style-edit" | "style-update" | "style-save" | "design-save"
            | "design-load" | "design-apply" | "styles" | "style" | "heading" | "clear-format" => {
                self.style_command(ui, cmd, arg)?
            }
            "colors" | "ink" | "ink-theme" | "ink-auto" => self.ink_command(ui, cmd, arg)?,
            "link-save" => self.save_link(ui)?,
            "link-remove" => self.remove_link(ui)?,
            "open-link" => {
                ui.set_dialog("".into());
                if let Some(url) = self.link.take() {
                    if !(self.desktop.browse)(&url) {
                        return Err(LINK_REFUSED);
                    }
                }
            }
            "column-down" | "column-up" => {
                let down = cmd == "column-down";
                let here = self.current().ok_or("no editable line")?;
                let src = self.body_line(here).ok_or("no editable line")?;
                let column = self.line(&src).column;
                let mut next = here;
                let step = |(p, i)| {
                    if down {
                        self.layout.next_line(p, i)
                    } else {
                        self.layout.prev_line(p, i)
                    }
                };
                while let Some(at) = step(next) {
                    let line = self.body_line(at).ok_or("no editable line")?;
                    next = at;
                    if at.0 != here.0 || self.line(&line).column != column {
                        break;
                    }
                }
                let line = self.body_line(next).ok_or("no editable line")?;
                let goal = self.line(&line).column;
                if down && next.0 == here.0 && goal == column {
                    return Ok(());
                }
                while let Some(i) = next.1.checked_sub(1) {
                    let Some(prev) = self.body_line((next.0, i)) else {
                        break;
                    };
                    if self.line(&prev).column != goal {
                        break;
                    }
                    next.1 = i;
                }
                let line = self.body_line(next).ok_or("no editable line")?;
                self.go(
                    next.0,
                    next.1,
                    self.line(&line).line.range.start,
                    None,
                    arg == "extend",
                )?;
            }
            "page"
                if arg.parse::<usize>().is_ok_and(|page| {
                    self.layout.page(page).is_some() && self.layout.page_lines(page).is_empty()
                }) =>
            {
                self.viewed = arg.parse().ok().map(|page| (page, 0..0));
            }
            "block" | "page" | "extend-page" | "extend-previous" => {
                let target = arg.parse::<usize>().map_err(|_| "invalid location")?;
                let (tp, tli) = if cmd == "block" {
                    self.layout
                        .find_first_line_of_block(target)
                        .ok_or("no editable text on page")?
                } else {
                    if self.layout.page_lines(target).is_empty() {
                        return Err("no editable text on page");
                    }
                    (target, 0)
                };
                let src = self
                    .body_line((tp, tli))
                    .ok_or("no editable text on page")?;
                let start_off = self.line(&src).line.range.start;
                if matches!(cmd, "extend-page" | "extend-previous") {
                    if tp == self.shown() {
                        self.flow_command(
                            if cmd == "extend-previous" {
                                "document-start"
                            } else {
                                "document-end"
                            },
                            "extend",
                        )
                        .transpose()?;
                    } else {
                        self.go_near((tp, tli), self.caret_x(), true)?;
                    }
                } else {
                    self.go(tp, tli, start_off, None, false)?;
                }
            }
            "home" | "end" | "up" | "down" | "left" | "right" | "word-left" | "word-right"
            | "line-left" | "line-right" | "next" | "previous" => {
                if arg == "rectangle" {
                    if !self.cursor.multi || self.gesture.corner.is_none() {
                        self.gesture.corner = self.corner();
                    }
                    self.move_cursor(cmd, true)?;
                    if let Some(to) = self.corner() {
                        self.rectangle(to);
                    }
                } else {
                    self.gesture = Default::default();
                    self.move_cursor(cmd, arg == "extend")?;
                }
            }
            "zoom" | "zoom-to" => {
                let zoom = if cmd == "zoom" {
                    self.zoom + arg.parse::<i32>().unwrap_or(0).clamp(-10, 10)
                } else {
                    arg.parse().unwrap_or(100)
                }
                .clamp(30, 250);
                if self.mode.continuous() {
                    self.change_view(self.mode, zoom)?;
                } else {
                    self.zoom = zoom;
                }
            }
            "save-as" => {
                self.closing = false;
                self.ask_for_name(ui, "save")?
            }
            "export" => {
                self.closing = false;
                self.ask_for_name(ui, "export")?
            }
            "author" => {
                let folder = self.settings.as_deref();
                let folder = folder.ok_or(crate::settings::AUTHOR_NOT_KEPT)?;
                ui.set_destination(crate::settings::author(folder).as_str().into());
                ui.set_dialog("author".into());
                self.note_form(ui);
            }
            "extension" => {
                if arg != "html" && !OPENS[1..].contains(&arg) {
                    return Err(CHOOSE);
                }
                let path = PathBuf::from(ui.get_destination().as_str()).with_extension(arg);
                ui.set_destination(path.to_string_lossy().as_ref().into());
            }
            "write" if ui.get_dialog() == "comment" => self.protect(ui, "comment-save", arg)?,
            "write" if ui.get_dialog() == "author" => {
                let folder = self.settings.as_deref();
                let folder = folder.ok_or(crate::settings::AUTHOR_NOT_KEPT)?;
                crate::settings::set_author(folder, arg)?;
                ui.set_dialog("".into());
                ui.invoke_focus_editor();
            }
            "write" if ui.get_dialog() == "save-copy" => self.save_copy(ui, Path::new(arg))?,
            "write" if ui.get_dialog() == rtf_loss::DIALOG => self.save_with_loss(ui)?,
            "write" => {
                let path = Path::new(arg);
                let aside = ui.get_dialog() != "save";
                if !aside && !saves(path, aside) {
                    return Err(SAVE_AS);
                }
                self.unwritten = None;
                self.rtf_answer = None;
                self.save(path, aside).map_err(|e| {
                    let e = self.ask_about_loss(ui, e, path, rtf_loss::Way::Typed(aside));
                    self.offer_copy(ui, e)
                })?;
                ui.set_dialog("".into());
                if self.closing && !self.dirty() {
                    ui.hide().map_err(|_| "could not close editor")?;
                } else {
                    ui.invoke_focus_editor();
                }
            }
            _ => self.format(cmd, arg)?,
        }
        Ok(())
    }

    /// A bounded local diagnostics file. Only fixed event names are accepted,
    /// so paths, document text, voice names and microphone data stay out.
    fn log_feature(&self, event: &'static str) {
        use std::{
            fs,
            io::Write,
            time::{SystemTime, UNIX_EPOCH},
        };
        tracing::debug!(event, "editor feature");
        let Some(folder) = self.settings.as_deref() else {
            return;
        };
        let file = folder.join("editor.log");
        if fs::create_dir_all(folder).is_err()
            || file.metadata().is_ok_and(|m| m.len() >= 256 * 1024)
        {
            return;
        }
        if let Ok(mut log) = fs::OpenOptions::new().create(true).append(true).open(file) {
            let timestamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let _ = writeln!(log, "{timestamp} {event}");
        }
    }

    fn sync(&mut self, ui: &EditorWindow, error: Option<&str>) {
        ui.set_tracking(self.body().document().track_changes);
        ui.set_reading(self.mode == views::ViewMode::Reading);
        ui.set_continuous(self.mode.continuous());
        ui.set_book_rtl(self.right_to_left());
        ui.set_automation_notice(
            if self.automation {
                super::automation_notice(ui.get_ui_rtl())
            } else {
                ""
            }
            .into(),
        );
        ui.set_can_comment(
            self.security.mode == "comments" && self.view_only.is_none() && !self.in_margin(),
        );
        ui.set_security_status(
            self.security
                .status(
                    self.security.signed && !self.signature_removed,
                    ui.get_ui_rtl(),
                )
                .into(),
        );
        self.said = error.map(str::to_owned);
        // Undone back to what is saved: the copy has no use, even if the
        // window closes before the next round of copies.
        if !self.dirty() {
            if let Some(recovery) = self.recovery.as_mut().filter(|r| r.kept()) {
                recovery.clear()
            }
        }
        let mut state = ui.get_state();
        state.show_hidden = self.show_hidden;
        if !self.show_hidden && ui.get_show_formatting() {
            ui.set_show_formatting(false);
        }
        ui.set_macro_recording(self.macros.recording());
        state.painting = self.painter.active();
        state.paint_locked = self.painter.locked();
        state.dirty = self.dirty();
        // The document is the same as a file on this device.
        state.stored = !state.dirty && (self.saved.is_some() || self.source.is_some());
        state.named = self.saved.is_some() || self.source.is_some();
        state.protection = self.protection.map_or("", Protection::name).into();
        state.read_only = self.view_only.is_some() || self.restricted;
        state.undo = self.edit.can_undo() || self.body().can_undo();
        state.redo = self.edit.can_redo();
        state.name = self
            .saved
            .as_ref()
            .or(self.source.as_ref())
            .and_then(|p| p.file_name())
            .map_or_else(
                || untitled(ui.get_ui_rtl()).into(),
                |n| n.to_string_lossy().as_ref().into(),
            );
        let result = self.update(ui, &mut state);
        state.footnote_description = if !self.in_margin() {
            let focus = self.cursor.range.focus;
            self.edit
                .note_at((focus.block, self.cursor.cell), focus.offset)
                .map(|(id, body)| {
                    let kind = match (id.starts_with("end:"), ui.get_ui_rtl()) {
                        (false, false) => "Footnote, ",
                        (true, false) => "Endnote, ",
                        (false, true) => "حاشية سفلية، ",
                        (true, true) => "حاشية ختامية، ",
                    };
                    format!("{kind}{}", body.replace('\n', " "))
                })
                .unwrap_or_default()
                .into()
        } else {
            Default::default()
        };
        ui.set_state(state);
        let mut offset = 0;
        let focus = self.cursor.range.focus.offset;
        let description = self
            .paragraph()
            .ok()
            .and_then(|p| {
                p.runs.iter().find_map(|r| {
                    let start = offset;
                    offset += r.text.len();
                    r.format
                        .equation
                        .as_ref()
                        .filter(|_| (start..=offset).contains(&focus))
                })
            })
            .map_or("", |m| m.speech(ui.get_ui_rtl()));
        if !description.is_empty() && ui.get_equation_description().as_str() != description {
            tracing::debug!("Exposed equation description at caret");
        }
        ui.set_equation_description(description.into());
        ui.set_picture(self.picture_state());
        ui.set_margin(self.margin_state());
        ui.set_ruler(self.ruler_state());
        ui.set_table(self.table_state(ui.get_ui_rtl()));
        ui.set_spelling(self.spelling_state());
        self.mark_spelling(ui);
        self.show_pages(ui);
        if let Ok(text) = self.text() {
            let anchor = self.input_anchor(text.len());
            ui.invoke_sync_input(
                text.into(),
                anchor as i32,
                self.cursor.range.focus.offset as i32,
            );
        }
        let trunc_kind = self.layout.truncation(self.edit.document());
        let warning =
            if trunc_kind != nosos_core::TruncationKind::None || self.layout.pages().is_empty() {
                Some(INCOMPLETE_LAYOUT)
            } else if self.partial || self.partly_drawn() {
                Some(PARTIAL_RENDER)
            } else {
                None
            };
        let message = error
            .or(self.view_only)
            .or(warning)
            .or(result.err())
            .or(self.hint)
            .unwrap_or_default();
        let ar = ui.get_ui_rtl();
        // For as long as the question is open, whatever else is told meanwhile.
        ui.set_rtf_loss_text(self.about_loss(ar).into());
        if let Some(updater) = &self.updater {
            updater.refresh_language(ar);
        }
        let told;
        let message = match message {
            "style inheritance cycle" if ar => {
                "لا يمكن أن يستند النمط إلى نفسه مباشرة أو عبر نمط آخر."
            }
            "style name already exists" if ar => "اسم النمط مستخدم بالفعل.",
            "styles require DOCX" if ar => "احفظ المستند بصيغة DOCX لتعديل الأنماط.",
            "invalid style settings" if ar => "تحقق من اسم النمط والأحجام والمسافات واللون.",
            "style would change document text" if ar => "تعذر تغيير النمط مع الحفاظ على النص.",
            NO_COPY => {
                told = self.no_copy(ar);
                told.as_str()
            }
            UNDRAWN => {
                told = super::undrawn_notice(&self.edit.document().undrawn_counts, true, ar);
                told.as_str()
            }
            INCOMPLETE_LAYOUT => {
                let kind = self.layout.truncation(self.edit.document());
                told = super::truncation_notice(kind, self.layout.pages().len(), ar);
                told.as_str()
            }
            COPY_OFFERED | COPY_RESTORED => {
                told = self.about_copy(message == COPY_OFFERED, ar);
                told.as_str()
            }
            // The dialog has words of its own.
            rtf_loss::ASKS => "",
            TOLD => {
                let refused = self.save_refused.as_ref();
                told = refused.map_or_else(String::new, |refused| refused.message(ar));
                told.as_str()
            }
            INTERRUPTED => {
                let found = self.interrupted.as_ref();
                told = found.map_or_else(String::new, |found| found.message(ar));
                told.as_str()
            }
            replace::REPLACED => {
                told = self.outcome.told(ar);
                told.as_str()
            }
            REFUSED => {
                told = self.refused_text(ar);
                told.as_str()
            }
            NOT_REOPENED | SOME_NOT_REOPENED => {
                told = self.not_reopened(ar);
                told.as_str()
            }
            m => m,
        };
        let message = match message {
            m if m.starts_with("destination file already exists")
                || m.contains("protected input") =>
            {
                if ar {
                    "الملف موجود. اختر اسمًا جديدًا لحماية النسخة الأصلية."
                } else {
                    "File already exists. Choose a new name to keep the original safe."
                }
            }
            m if explained(m, ar).is_some() => explained(m, ar).unwrap_or_default(),
            m if ar && m.contains("limit") => "تجاوز التعديل الحد المسموح به. حاول إدخال نص أقصر.",
            m if ar && m.contains("lossy docx") => {
                "يتضمن المستند عناصر لا يمكن حفظها دون فقدانها. اختر تصدير النص."
            }
            CHOOSE if ar => {
                "اختر صيغة .docx أو .docm أو .odt أو .fodt أو .ott أو .md أو .txt أو .rtf أو .dotx أو .dotm أو .html"
            }
            SAVE_AS if ar => {
                "اختر اسم ملف ينتهي بـ .docx أو .docm أو .odt أو .fodt أو .ott أو .md أو .txt أو .rtf أو .dotx أو .dotm"
            }
            "save as .docx" if ar => "اختر اسم ملف ينتهي بـ .docx",
            "inline pictures cannot be replaced as plain text" if ar => {
                "لا يمكن استبدال الصور المضمّنة بنص عادي."
            }
            "rich paragraph formatting cannot be replaced as plain text" if ar => {
                "لا يمكن استبدال فقرة منسّقة أو ذات روابط بنص عادي."
            }
            "select text without crossing a table" if ar => "حدد نصًا لا يشمل جدولًا.",
            _ => message,
        };
        if message.is_empty() && self.multiple() && self.cursor.whole == Some(self.cursor.range) {
            let warning = if ar {
                "سيؤدي الحذف إلى إزالة حقل أو إفراغه. اضغط مفتاح الحذف مرة أخرى للتأكيد."
            } else {
                "Deleting these ranges will remove or empty a field. Press Delete or Backspace again to confirm."
            };
            ui.set_notice(warning.into());
        } else if message.is_empty() && self.multiple() {
            let count = self.pieces().len();
            let label = match (ar, self.cursor.similar, self.cursor.multi) {
                (true, true, _) => "مقاطع محددة بتنسيق مماثل",
                (true, _, true) => "مقاطع محددة",
                (true, _, _) => "فقرات محددة عبر الجدول",
                (false, true, _) => "Similar formatting matches selected",
                (false, _, true) => "Text ranges selected",
                (false, _, _) => "Paragraphs selected across tables",
            };
            ui.set_notice(format!("{label}: {count}").into());
        } else {
            ui.set_notice(message.into());
        }
    }

    fn update(&mut self, ui: &EditorWindow, state: &mut EditorState) -> Result<()> {
        let current = self.current();
        if current.is_none() && self.layout.first_line().is_some() {
            return Err("no editable line");
        }
        let shown = self.shown();
        self.layout.page(shown).ok_or("page index")?;
        let key = (
            self.edit.revision(),
            shown,
            self.zoom,
            ui.global::<crate::PageView>().get_active(),
            ui.window().scale_factor(),
        );
        if self.frame != Some(key) {
            let (image, partial) = self.draw_sheet(ui, key)?;
            self.partial = partial;
            ui.set_paper(image);
            if self.frame.is_none_or(|old| old.0 != key.0) {
                if self.outline_dirty && !self.in_margin() {
                    let mut outline = Vec::new();
                    self.outline_blocks.clear();
                    for (i, b) in self.edit.document().blocks.iter().enumerate() {
                        if let Block::Paragraph(p) = b {
                            if p.format.heading > 0 || outline.is_empty() {
                                let title: String = p
                                    .runs
                                    .iter()
                                    .flat_map(|r| r.text.chars())
                                    .take(80)
                                    .collect();
                                self.outline_blocks.push(i);
                                outline.push(OutlineItem {
                                    block: i as i32,
                                    title: title.into(),
                                    level: p.format.heading.into(),
                                });
                            }
                        }
                    }
                    ui.set_outline(model(outline));
                    self.outline_dirty = false;
                }
                state.words = self.body().word_count() as i32;
                state.version = state.version.wrapping_add(1);
            }
            self.frame = Some(key);
        }
        self.arrange(ui);
        let page = self.layout.page(shown).ok_or("page index")?;
        state.pages = self.page_count() as i32;
        state.page = self.page_shown() as i32;
        state.zoom = self.zoom;
        state.w = page.width;
        state.h = page.height;
        let Some(current) = current.filter(|_| self.viewed.is_none()) else {
            // There is no caret on this page. A match is scrolled to instead.
            let mut marks = Self::list_marks(&self.layout, self.edit.document(), shown);
            let found = self
                .viewed
                .as_ref()
                .map_or(vec![], |(_, found)| page.selection(found.clone()));
            let first = found.first().map_or((0., 0.), |r| (r.x, r.y));
            (state.x, state.y, state.caret_height) = (first.0, first.1, 0.);
            marks.extend(found.iter().map(|r| PaperMark {
                x: r.x,
                y: r.y,
                w: r.w,
                h: r.h,
                label: SharedString::default(),
                deep: false,
            }));
            ui.set_marks(model(marks));
            return Ok(());
        };
        let src = self.body_line(current).ok_or("no editable line")?;
        let row = self.line(&src);
        let para = &self.paragraph()?.format;
        let run = self.run()?;
        state.block = src.block as i32;
        let caret = self.caret_x();
        let point = row.segment(caret..caret + 1.);
        state.x = point.x;
        state.y = point.y;
        state.caret_height = point.h.max(2.);
        state.column_number = row.column.0 as i32 + 1;
        state.column_count = row.column.1 as i32;
        state.bold = run.bold;
        state.italic = run.italic;
        state.underline = run.underline;
        state.strike = run.strike || run.double_strike;
        state.superscript = run.script == Script::Above;
        state.subscript = run.script == Script::Below;
        state.raised = run.raised;
        state.underline_kind = if run.underline {
            run.underline_kind.as_deref().unwrap_or("single")
        } else {
            "none"
        }
        .into();
        state.underline_ink = run
            .underline_color
            .map(inks::digits)
            .unwrap_or_default()
            .into();
        state.letter_spacing = run.letter_spacing;
        state.text_scale = i32::from(run.text_scale.unwrap_or(100));
        state.kern = run.kern.map_or(-1., |k| f32::from(k) / 2.);
        state.hidden_text = run.hidden;
        [state.raised_mixed, state.font_mixed, state.size_mixed, _] = self.differences(0);
        state.caps = run.caps;
        state.small_caps = run.small_caps && !run.caps;
        state.rtl = para.bidi.unwrap_or(row.line.rtl);
        state.align = match para.align.as_ref() {
            "center" => "center",
            "justify" | "both" | "distribute" => "justify",
            "right" | "end" => "end-align",
            _ => "start",
        }
        .into();
        state.list = list_kind(self.edit.document(), self.paragraph()?).into();
        state.list_level = para.level.min(8) as i32 + 1;
        // Tab follows selected list items even when the active range is plain text.
        state.selection_has_list = self.multiple()
            && self.pieces().iter().any(|piece| {
                self.paragraph_at(piece.at)
                    .is_some_and(|p| !list_kind(self.edit.document(), p).is_empty())
            });
        state.heading = para.heading.into();
        state.style_name = self.style_shown(ui.get_ui_rtl()).into();
        let arabic = self.in_arabic(&run);
        let (font, size) = Self::font_of(&run, arabic);
        let shown = nosos_text::Font::stand_in(&font, arabic);
        state.font_large = shown.is_some() && nosos_text::Font::too_large(&font);
        state.font_shown = shown.unwrap_or_default().into();
        state.font = font.as_str().into();
        state.size = size;
        state.spacing = para.spacing[2].unwrap_or(-1.).abs();
        state.ink = inks::digits(run.color.unwrap_or([8; 3])).as_str().into();
        ui.set_ink_now(Self::ink(&run));
        state.spacing_points = !matches!(Pitch::of(para), Pitch::Lines(_));
        let mut marks = Self::list_marks(&self.layout, self.edit.document(), src.page);
        self.chosen_marks(src.page, &mut marks);
        ui.set_marks(model(marks));
        Ok(())
    }

    /// The part of the selection that is on a page.
    fn chosen_marks(&self, page: usize, marks: &mut Vec<PaperMark>) {
        // A picture that is chosen has a frame instead.
        if !self.multiple()
            && !self.has_cells()
            && (self.cursor.range.is_collapsed() || self.has_picture())
        {
            return;
        }
        let pieces = self.pieces();
        // The colours that are under the text of the page.
        let shown = self.layout.pages().get(page);
        let grounds: Vec<_> = shown
            .iter()
            .flat_map(|page| &page.items)
            .filter_map(|item| match item {
                Item::Rect(r, c) | Item::Highlight(r, c) => {
                    nosos_render::selection_fades(*c).then_some(r)
                }
                _ => None,
            })
            .collect();
        let deep_at = |x: f32, y: f32| grounds.iter().any(|r| r.contains(x, y));
        for r in self.cell_rects(page) {
            marks.push(PaperMark {
                deep: deep_at(r.x + r.w / 2., r.y + r.h / 2.),
                x: r.x,
                y: r.y,
                w: r.w,
                h: r.h,
                label: SharedString::default(),
            });
        }
        if self.has_cells() {
            return;
        }
        for (at, offset, r) in self.pictures_on(page) {
            if pieces
                .iter()
                .any(|p| p.at == at && p.bytes.contains(&offset))
            {
                marks.push(PaperMark {
                    x: r.x,
                    y: r.y,
                    w: r.w,
                    h: r.h,
                    deep: false,
                    label: Default::default(),
                });
            }
        }
        for s in self.layout.page_lines(page) {
            let l = self.line(s);
            let at = (s.block, s.cell.map(|(r, c, p, _)| (r, c, p)));
            let i = pieces.partition_point(|piece| piece.at < at);
            for piece in pieces[i..].iter().take_while(|piece| piece.at == at) {
                for span in l.line.selection(piece.bytes.clone()) {
                    let rect = l.segment(span);
                    let x = rect.x + rect.w / 2.;
                    let y = rect.y + rect.h / 2.;
                    marks.push(PaperMark {
                        deep: deep_at(x, y),
                        x: rect.x,
                        y: rect.y,
                        w: rect.w,
                        h: rect.h,
                        label: SharedString::default(),
                    });
                }
            }
        }
    }
    /// The numbers and bullets of the lists on a page.
    fn list_marks(layout: &DocumentLayout, doc: &Document, page: usize) -> Vec<PaperMark> {
        let line = |s: &BodyLine| &layout.pages()[s.page].lines[s.line];
        let mut marks = Vec::new();
        let page_lines = layout.page_lines(page);
        let blocks = &doc.blocks;
        // Compute decimal list counter before the first body block on this page only if needed.
        let mut number = 0usize;
        if let Some(first_body) = page_lines.iter().find(|s| s.cell.is_none()) {
            let needs_decimal = page_lines.iter().any(|s| {
                s.cell.is_none()
                    && matches!(
                        blocks.get(s.block),
                        Some(Block::Paragraph(p)) if p.format.list.as_ref() == "decimal"
                    )
            });
            if needs_decimal {
                let mut k = if line(first_body).line.range.start > 0 {
                    first_body.block + 1
                } else {
                    first_body.block
                };
                while k > 0 {
                    k -= 1;
                    if let Some(Block::Paragraph(p)) = blocks.get(k) {
                        if p.format.list.as_ref() == "decimal" {
                            number += 1;
                            continue;
                        }
                    }
                    break;
                }
            }
        }
        for s in page_lines {
            let l = line(s);
            if s.cell.is_none() && l.line.range.start == 0 {
                if let Block::Paragraph(p) = &blocks[s.block] {
                    let list = p.format.list.as_ref();
                    number = if list == "decimal" { number + 1 } else { 0 };
                    if matches!(list, "decimal" | "bullet")
                        && !p.runs.iter().any(|r| r.format.generated_marker)
                    {
                        let x = if l.line.rtl {
                            l.bounds.x + l.bounds.w + 3.
                        } else {
                            l.bounds.x - 23.
                        };
                        marks.push(PaperMark {
                            x,
                            y: l.bounds.y,
                            w: 20.,
                            h: l.bounds.h,
                            label: if number > 0 {
                                format!("{number}.").into()
                            } else {
                                "•".into()
                            },
                            deep: false,
                        });
                    }
                }
            }
        }
        marks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Word does not run the macros of a downloaded file, nor may a copy get
    /// around that. And a document of one's own does not get the mark of the
    /// file it replaces.
    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn only_a_copy_of_a_downloaded_document_is_marked() {
        use crate::download_mark::tests::{marked, put};
        use std::{fs, io::Cursor};
        i_slint_backend_testing::init_no_event_loop();
        let folder = std::env::temp_dir().join(format!("nosos-mark-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let blank = write_docx(EditSession::new_blank(false).document()).unwrap();
        let mut zip = zip::ZipWriter::new_append(Cursor::new(blank.clone())).unwrap();
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zip.start_file("word/vbaProject.bin", options).unwrap();
        let macros = zip.finish().unwrap().into_inner();
        let ui = EditorWindow::new().unwrap();
        for (ending, bytes) in [("docx", blank), ("docm", macros)] {
            for downloaded in [true, false] {
                let place = |name: &str| folder.join(format!("{name}-{downloaded}.{ending}"));
                let [source, fresh, old] = ["source", "fresh", "old"].map(place);
                let text = folder.join(format!("{ending}-{downloaded}.txt"));
                fs::write(&source, &bytes).unwrap();
                fs::write(&old, "before").unwrap();
                fs::write(&text, "before").unwrap();
                put(&text);
                put(if downloaded { &source } else { &old });
                let open = || {
                    let edit = EditSession::open(&bytes).unwrap();
                    EditorController::for_file(edit, source.clone(), &bytes, false).unwrap()
                };
                open().save(&fresh, false).unwrap();
                assert_eq!(marked(&fresh), downloaded, "{fresh:?}");
                let mut editor = open();
                // Its file may be gone by the time of the save.
                fs::remove_file(&source).unwrap();
                editor.save_chosen(&ui, &text, true).unwrap();
                assert!(!marked(&text), "{text:?}");
                editor.save_chosen(&ui, &old, false).unwrap();
                assert_eq!(marked(&old), downloaded, "{old:?}");
                assert!(EditSession::open(&fs::read(&old).unwrap()).is_ok());
                // The document is now the file that it was saved to.
                editor.save_chosen(&ui, &old, false).unwrap();
                assert_eq!(marked(&old), downloaded, "{old:?}");
                // The user may take the mark away from the open file.
                Mark::default().settle(&old, &fs::read(&old).unwrap());
                editor.save_chosen(&ui, &old, false).unwrap();
                assert!(!marked(&old), "{old:?}");
                // The copy that is offered when the file cannot take the changes.
                let copy = folder.join(format!("{ending}-{downloaded}-copy.docx"));
                editor.copy = Some(PlainCopy {
                    bytes: bytes.clone(),
                    lost: vec![],
                });
                editor.save_copy(&ui, &copy).unwrap();
                assert_eq!(marked(&copy), downloaded, "{copy:?}");
            }
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn the_copy_at_the_end_of_the_session_is_marked_like_its_document() {
        use crate::download_mark::tests::{marked, put};
        use std::fs;
        let folder = std::env::temp_dir().join(format!("nosos-end-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let bytes = write_docx(EditSession::new_blank(false).document()).unwrap();
        for downloaded in [true, false] {
            let path = folder.join(format!("report-{downloaded}.docx"));
            fs::write(&path, &bytes).unwrap();
            if downloaded {
                put(&path);
            }
            let kept = folder.join(format!("recovery-{downloaded}"));
            let edit = EditSession::open(&bytes).unwrap();
            let editor = EditorController::for_file(edit, path.clone(), &bytes, false).unwrap();
            let mut editor = editor.with_recovery(&kept);
            // The mark is known, though the file is gone.
            fs::remove_file(&path).unwrap();
            assert!(editor.copy_now(Duration::from_secs(60)));
            let mut copies = fs::read_dir(&kept)
                .unwrap()
                .map(|file| file.unwrap().path());
            let copy = copies.find(|file| file.extension().is_some_and(|e| e == "docx"));
            assert_eq!(marked(&copy.unwrap()), downloaded);
        }
        fs::remove_dir_all(folder).unwrap();
    }

    /// The copy knows of the download when the file does not any more.
    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn restored_work_from_a_downloaded_document_stays_marked() {
        use crate::download_mark::tests::{marked, put};
        use std::fs;
        i_slint_backend_testing::init_no_event_loop();
        let folder = std::env::temp_dir().join(format!("nosos-back-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let bytes = write_docx(EditSession::new_blank(false).document()).unwrap();
        let kept = folder.join("recovery");
        for downloaded in [true, false] {
            let path = folder.join(format!("report-{downloaded}.docx"));
            fs::write(&path, &bytes).unwrap();
            if downloaded {
                put(&path);
            }
            let open = || {
                let edit = EditSession::open(&bytes).unwrap();
                EditorController::for_file(edit, path.clone(), &bytes, false)
                    .unwrap()
                    .with_recovery(&kept)
            };
            let mut editor = open();
            editor.edit.mark_unsaved();
            assert!(editor.copy_now(Duration::from_secs(60)));
            drop(editor);
            // The same document again, without its mark.
            fs::remove_file(&path).unwrap();
            fs::write(&path, &bytes).unwrap();
            let start = std::time::Instant::now();
            let mut editor = open();
            // Another test may hold the lock for a moment.
            while editor.offers.is_empty() && start.elapsed() < Duration::from_secs(5) {
                editor = open();
            }
            editor.restore().unwrap();
            let ui = EditorWindow::new().unwrap();
            editor.save_in_place(&ui).unwrap();
            assert_eq!(marked(&path), downloaded);
            // From here on the file is the user's.
            Mark::default().settle(&path, &fs::read(&path).unwrap());
            editor.edit.mark_unsaved();
            editor.save_in_place(&ui).unwrap();
            assert!(!marked(&path));
            // And after the next crash too.
            editor.edit.mark_unsaved();
            assert!(editor.copy_now(Duration::from_secs(60)));
            assert_eq!(editor.mark_of_work(), Mark::default());
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn the_other_version_of_a_downloaded_document_is_marked() {
        use crate::download_mark::tests::{marked, put};
        use std::fs;
        let folder = std::env::temp_dir().join(format!("nosos-cut-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let bytes = write_docx(EditSession::new_blank(false).document()).unwrap();
        for downloaded in [true, false] {
            let path = folder.join(format!("report-{downloaded}.docx"));
            maktab_kit::store::simulate_interrupted(&path, &bytes, b"other").unwrap();
            if downloaded {
                put(&path);
            }
            let edit = EditSession::open(&bytes).unwrap();
            let mut editor = EditorController::for_file(edit, path, &bytes, false).unwrap();
            editor.tell_interrupted(false);
            let found = editor.interrupted.as_ref().unwrap().path();
            assert_eq!(fs::read(found).unwrap(), b"other");
            assert_eq!(marked(found), downloaded);
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn largest_page_stays_complete_at_maximum_zoom_on_a_triple_density_screen() {
        let mut edit = EditSession::new_blank(false);
        edit.insert_text(DocPos::default(), "Large page", None, false)
            .unwrap();
        let mut doc = edit.document().clone();
        doc.section.width = 2400.;
        doc.section.height = 2400.;
        let editor = EditorController::new(EditSession::from_document(doc), None).unwrap();
        let page = &editor.layout.pages()[0];
        assert_eq!((page.width, page.height), (2400., 2400.));
        let zoom = 250. * 0.0124;
        let (base, partial) = render(page, zoom, 1., 0).unwrap();
        assert!(!partial);
        // As much detail as a raster may hold, less a step of its stretching.
        let full = |image: Image| (3750..=3873).contains(&image.size().width);
        assert!(full(base));
        let (dense, partial) = render(page, zoom, 3., 0).unwrap();
        assert!(!partial);
        assert!(full(dense));
        let thumb = |dpr| {
            render(page, 132. / page.width, dpr, 0)
                .unwrap()
                .0
                .size()
                .width
        };
        let small = thumb(1.);
        assert!(thumb(3.) > small);
        assert_eq!(thumb(1.), small);
    }

    #[test]
    fn only_mail_programs_and_archives_hand_out_passing_copies() {
        let temp = std::env::temp_dir();
        let home = temp.join(format!("nosos-home-{}", std::process::id()));
        let cases = [
            // Right in the temporary folder, as Thunderbird leaves them.
            (temp.join(format!("nosos-loose-{}.docx", std::process::id())), true),
            // Taken out of a zip by Windows, 7-Zip or WinRAR.
            (temp.join("Temp1_report.zip").join("a.docx"), true),
            (temp.join("7zO1A2B3C").join("a.docx"), true),
            (temp.join("Rar$EXa1234.5678").join("a.docx"), true),
            (temp.join("BNZ.62a3c7c1290c2b8").join("a.docx"), true),
            // KMail's folder for the attachments it opens.
            (temp.join("messageviewer_AbC123").join("a.docx"), true),
            // The user's own work kept under the temporary folder.
            (temp.join(format!("nosos-work-{}", std::process::id())).join("a.docx"), false),
            (temp.join("Template_1").join("a.docx"), false),
            // The folders of mail programs.
            (home.join("AppData/Local/Microsoft/Windows/INetCache/Content.Outlook/X1/a.docx"), true),
            (home.join("AppData/Local/Microsoft/Olk/Attachments/ooa-1/a.docx"), true),
            (home.join("AppData/Local/Packages/MSTeams_8wekyb3d8bbwe/LocalCache/a.docx"), true),
            (home.join("AppData/Roaming/Microsoft/Teams/a.docx"), true),
            (
                home.join("AppData/Local/Packages/microsoft.windowscommunicationsapps_8wekyb3d8bbwe/LocalState/a.docx"),
                true,
            ),
            (home.join("Library/Containers/com.apple.mail/Data/Library/Mail Downloads/X/a.docx"), true),
            (home.join("Library/Containers/com.microsoft.Outlook/Data/tmp/Outlook Temp/a.docx"), true),
            (home.join("Library/Caches/TemporaryItems/Outlook Temp/a.docx"), true),
            (home.join("Documents/a.docx"), false),
            (home.join("Documents/Containers/a.docx"), false),
            (home.join("Documents/Olk/a.docx"), false),
        ];
        for (path, expected) in &cases {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "x").unwrap();
            assert_eq!(passing(path), *expected, "{path:?}");
        }
        for (path, _) in &cases {
            let _ = std::fs::remove_file(path);
            if path.parent() != Some(&*temp) {
                let top = path
                    .strip_prefix(&temp)
                    .ok()
                    .and_then(|rest| rest.components().next())
                    .map(|first| temp.join(first));
                if let Some(top) = top {
                    let _ = std::fs::remove_dir_all(top);
                }
            }
        }
        let _ = std::fs::remove_dir_all(home);
    }

    /// The only test of this crate that sets the author name, which is one
    /// for the whole app.
    #[test]
    fn the_author_name_is_the_one_the_user_chose() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = EditorWindow::new().unwrap();
        let mut e = EditorController::new(EditSession::new_blank(false), None).unwrap();
        let folder = std::env::temp_dir().join(format!("nosos-author-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        e.settings = Some(folder.clone());
        let send = |e: &mut EditorController, cmd: &str, arg: &str| e.command(&ui, cmd, arg);
        // None chosen yet: the field is empty, not the name of the login.
        send(&mut e, "author", "").unwrap();
        assert_eq!(ui.get_dialog(), "author");
        assert_eq!(ui.get_destination(), "");
        send(&mut e, "write", "  مها\tالكاتبة \n").unwrap();
        assert_eq!(ui.get_dialog(), "");
        assert_eq!(&*nosos_core::edit::author(), "مها الكاتبة");
        // Kept for the next start.
        assert_eq!(crate::settings::author(&folder), "مها الكاتبة");
        send(&mut e, "author", "").unwrap();
        assert_eq!(ui.get_destination(), "مها الكاتبة");
        // Blank: changes carry Word's name for none.
        send(&mut e, "write", "  ").unwrap();
        assert_eq!(crate::settings::author(&folder), "");
        assert_eq!(&*nosos_core::edit::author(), nosos_core::edit::NO_AUTHOR);
        // Nowhere to keep it: it says so.
        e.settings = None;
        assert_eq!(
            send(&mut e, "author", ""),
            Err(crate::settings::AUTHOR_NOT_KEPT)
        );
        assert!(explained(crate::settings::AUTHOR_NOT_KEPT, true).is_some());
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_reopened_document_shows_the_place_the_user_was_at() {
        let mut edit = EditSession::new_blank(false);
        let end = edit
            .insert_text(DocPos::default(), "سطر one", None, false)
            .unwrap();
        let next = edit.split_paragraph(end).unwrap();
        edit.insert_text(next, "two", None, false).unwrap();
        let table = edit.insert_table(1, 2, 2).unwrap();
        edit.set_cell_text(table, 1, 0, "cell").unwrap();
        let bytes = write_docx(edit.document()).unwrap();
        let folder = std::env::temp_dir().join(format!("nosos-again-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("again.docx");
        std::fs::write(&path, &bytes).unwrap();
        let open = |view: &View| {
            let editor = EditorController::reopened(&path, &view.to_string(), false).unwrap();
            assert_eq!(editor.place(), Some(&*path));
            assert!(!editor.edit.is_dirty());
            editor
        };

        // A selection over two paragraphs, backwards, and a zoom.
        let view = View {
            zoom: 140,
            anchor: (1, 2),
            focus: (0, "سط".len()),
            ..View::default()
        };
        let editor = open(&view);
        assert_eq!(editor.zoom, 140);
        let range = DocRange::new(DocPos::new(1, 2), DocPos::new(0, "سط".len()));
        assert_eq!(editor.cursor.range, range);
        // A caret in a cell.
        let view = View {
            zoom: 100,
            anchor: (table, 4),
            focus: (table, 4),
            cell: Some((1, 0, 0)),
            ..View::default()
        };
        let editor = open(&view);
        assert_eq!(editor.cursor.cell, Some((1, 0, 0)));
        assert_eq!(editor.text().unwrap(), "cell");

        // The file changed since: what is not there is left out.
        let start = open(&View::default()).cursor;
        for (anchor, focus, cell) in [
            ((0, 0), (0, 1), None),
            ((0, 0), (0, 400), None),
            ((90, 0), (0, 0), None),
            ((0, 0), (90, 0), None),
            ((table, 0), (table, 0), None),
            ((table, 0), (table, 0), Some((7, 0, 0))),
            ((0, 0), (table, 0), Some((1, 0, 0))),
        ] {
            let view = View {
                zoom: 9999,
                anchor,
                focus,
                cell,
                page: Some(50),
                ..View::default()
            };
            let editor = open(&view);
            assert_eq!(editor.cursor.range, start.range, "{view:?}");
            assert_eq!(editor.cursor.cell, None);
            assert_eq!(editor.zoom, 250);
            assert!(editor.viewed.is_none());
        }
        // A view that cannot be read, and a copy.
        let editor = EditorController::reopened(&path, "?", true).unwrap();
        assert_eq!((editor.zoom, editor.cursor.range), (100, start.range));
        let copy = View {
            copy: true,
            ..View::default()
        };
        assert_eq!(open(&copy).protection, Some(Protection::Copy));

        // The file is gone: a blank document that names it.
        std::fs::remove_file(&path).unwrap();
        let view = View {
            zoom: 100,
            ..View::default()
        };
        let editor = EditorController::reopened(&path, &view.to_string(), true).unwrap();
        assert!(editor.untouched());
        assert_eq!(editor.edit.document().section.rtl, Some(true));
        assert_eq!(editor.hint, Some(NOT_REOPENED));
        for arabic in [false, true] {
            assert!(editor.not_reopened(arabic).contains("again.docx"));
        }
        let editor = editor.some_not_reopened();
        assert_eq!(editor.hint, Some(NOT_REOPENED));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn coalesced_typing_preserves_checkpoint_selection_and_redo_caret() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = EditorWindow::new().unwrap();
        let mut e = EditorController::new(EditSession::new_blank(false), None).unwrap();
        let send = |e: &mut EditorController, cmd: &str, arg: &str| {
            e.transact(|e| e.command(&ui, cmd, arg)).unwrap();
        };
        send(&mut e, "text", "abcde");
        e.cursor.range = DocRange::new(DocPos::new(0, 4), DocPos::new(0, 2));
        let selection = e.cursor.range;
        send(&mut e, "text", "X");
        let start = e.cursor.range;
        for _ in 0..300 {
            send(&mut e, "text", "y");
        }
        let end = e.cursor.range;
        assert_eq!(e.history.len(), 3);
        send(&mut e, "undo", "");
        assert_eq!(e.cursor.range, start);
        assert_eq!(e.edit.full_text(), "abXe");
        send(&mut e, "undo", "");
        assert_eq!(e.cursor.range, selection);
        send(&mut e, "redo", "");
        send(&mut e, "redo", "");
        assert_eq!(e.cursor.range, end);
    }

    #[test]
    fn arrows_go_from_line_to_line_where_one_is_broken() {
        let mut s = EditSession::new_blank(false);
        s.insert_text(DocPos::default(), &"wrap ".repeat(90), None, false)
            .unwrap();
        let mut e = EditorController::new(s, None).unwrap();
        let l0 = e.layout.page_lines(0)[0];
        let l1 = e.layout.page_lines(0)[1];
        let boundary = e.line(&l1).line.range.start;
        assert_eq!(boundary, e.line(&l0).line.range.end);
        e.go(0, 1, boundary, None, false).unwrap();
        e.move_cursor("left", false).unwrap();
        // The space at the break is not a step of its own.
        assert_eq!(e.current(), Some((0, 0)));
        assert_eq!(e.cursor.range.focus.offset, boundary - 1);
        e.move_cursor("left", true).unwrap();
        assert!(e.cursor.range.focus.offset < boundary);
        e.move_cursor("right", false).unwrap();
        e.move_cursor("right", false).unwrap();
        assert_eq!(e.current(), Some((0, 1)));
        assert_eq!(e.cursor.range.focus.offset, boundary);
        e.move_cursor("down", false).unwrap();
        assert_eq!(e.current(), Some((0, 2)));
        e.move_cursor("up", false).unwrap();
        assert_eq!(e.current(), Some((0, 1)));
        e.move_cursor("up", false).unwrap();
        assert_eq!(e.current(), Some((0, 0)));
    }

    #[test]
    fn tab_visits_wrapped_cells_in_logical_order_in_both_directions() {
        for rtl in [false, true] {
            let mut s = EditSession::new_blank(rtl);
            s.insert_table(0, 2, 2).unwrap();
            for c in 0..2 {
                s.set_cell_text(1, 0, c, &"wrap ".repeat(50)).unwrap();
            }
            let mut e = EditorController::new(s, None).unwrap();
            assert!(e.layout.all_lines().len() > 6);
            e.move_cursor("next", false).unwrap();
            assert_eq!(e.cursor.cell, Some((0, 0, 0)));
            for (dir, cells) in [
                ("next", [(0, 1), (1, 0), (1, 1)]),
                ("previous", [(1, 0), (0, 1), (0, 0)]),
            ] {
                for (r, c) in cells {
                    e.move_cursor(dir, false).unwrap();
                    assert_eq!(e.cursor.cell, Some((r, c, 0)));
                }
            }
        }
    }

    #[test]
    fn ltr_paragraph_with_wrapped_arabic_does_not_skip_lines_on_right() {
        let mut s = EditSession::new_blank(false);
        let arabic = "عربي".repeat(90);
        s.insert_text(DocPos::default(), &arabic, None, false)
            .unwrap();
        let mut e = EditorController::new(s, None).unwrap();
        assert!(
            e.layout.page_lines(0).len() >= 3,
            "expected wrapped Arabic run across >= 3 lines"
        );
        // Walk from the visual left edge of line 0 to its visual right edge.
        let l0 = e.layout.page_lines(0)[0];
        let line0_right = e.line(&l0).line.hit(f32::INFINITY);
        e.go(0, 0, line0_right.byte, Some(line0_right.x), false)
            .unwrap();
        // One Right crosses from line 0 onto line 1's visual LEFT edge.
        e.move_cursor("right", false).unwrap();
        assert_eq!(e.current(), Some((0, 1)));
        assert_eq!(e.cursor.visual.map(|(_, _, x)| x), Some(0.0));
        // Another Right must step within line 1, never skip line 1 to line 2.
        e.move_cursor("right", false).unwrap();
        assert_eq!(
            e.current(),
            Some((0, 1)),
            "second Right must remain on line 1 instead of skipping it"
        );
    }

    #[test]
    fn cursor_navigation_breaks_typing_undo_coalescing() {
        let mut e = EditorController::new(EditSession::new_blank(false), None).unwrap();
        e.transact(|e| e.replace(e.cursor.range, "a")).unwrap();
        e.move_cursor("left", false).unwrap();
        e.move_cursor("right", false).unwrap();
        e.transact(|e| e.replace(e.cursor.range, "b")).unwrap();
        assert_eq!(e.edit.full_text(), "ab");
        assert!(e.edit.undo());
        assert_eq!(
            e.edit.full_text(),
            "a",
            "navigation between 'a' and 'b' must create a separate undo checkpoint"
        );
    }

    #[test]
    fn ime_reconversion_of_arabic_diacritic_preserves_base_letter() {
        let mut s = EditSession::new_blank(true);
        s.insert_text(DocPos::default(), "بَ", None, false).unwrap();
        let mut e = EditorController::new(s, None).unwrap();
        // Caret at end of "بَ" (4 bytes), IME replaces with "بِ" via replacement range.
        e.cursor.range = DocRange::collapsed(DocPos::new(0, "بَ".len()));
        e.input_edited("بِ", "بِ".len() as i32).unwrap();
        assert_eq!(
            e.edit.full_text(),
            "بِ",
            "reconverting diacritic must preserve Arabic base letter"
        );
    }

    #[test]
    fn accessible_paragraph_text_preserves_inline_pictures_and_blocks_lossy_replace() {
        let mut doc = EditSession::new_blank(false).document().clone();
        let bold_fmt = Format {
            bold: true,
            ..Default::default()
        };
        let pic = nosos_core::Picture {
            anchor: None,
            data: Some(std::sync::Arc::from([0u8; 4])),
            source: "word/media/image1.png".into(),
            width: 10.0,
            height: 10.0,
            ..Default::default()
        };
        doc.blocks[0] = Block::Paragraph(Box::new(Paragraph {
            format: Format::default(),
            runs: vec![
                nosos_core::Run {
                    text: "A".into(),
                    format: bold_fmt,
                    picture: None,
                },
                nosos_core::Run {
                    text: "\u{FFFC}".into(),
                    format: Format::default(),
                    picture: Some(pic),
                },
                nosos_core::Run {
                    text: "B".into(),
                    format: Format::default(),
                    picture: None,
                },
            ],
        }));
        let mut e = EditorController::new(EditSession::from_document(doc), None).unwrap();
        // Editing text after the inline picture preserves both the picture run and bold run.
        e.transact(|e| e.replace_paragraph_text("A\u{FFFC}C"))
            .unwrap();
        let Block::Paragraph(ref p) = e.edit.document().blocks[0] else {
            panic!("expected paragraph");
        };
        assert_eq!(e.edit.full_text(), "A\u{FFFC}C");
        assert!(p.runs[0].format.bold, "unchanged bold run must stay bold");
        assert!(
            p.runs.iter().any(|r| r.picture.is_some()),
            "inline picture must remain intact after accessible edit"
        );
        // Attempting to replace across the inline picture must be rejected.
        assert!(e.replace_paragraph_text("X\u{FFFC}Y").is_err());
        assert!(e.replace_paragraph_text("AC").is_err());
        assert_eq!(e.edit.full_text(), "A\u{FFFC}C");
    }

    #[test]
    fn round3_rich_accessible_rejection_mixed_para_crossing_and_regional_indicator_replace() {
        // 1. P1: Accessible SetValue("XBY") across [plain A, bold+link B, plain C] must be rejected.
        let mut doc = EditSession::new_blank(false).document().clone();
        doc.blocks[0] = Block::Paragraph(Box::new(Paragraph {
            format: Format::default(),
            runs: vec![
                nosos_core::Run {
                    text: "A".into(),
                    format: Format::default(),
                    picture: None,
                },
                nosos_core::Run {
                    text: "B".into(),
                    format: Format {
                        bold: true,
                        link: Some("https://example.com".into()),
                        ..Default::default()
                    },
                    picture: None,
                },
                nosos_core::Run {
                    text: "C".into(),
                    format: Format::default(),
                    picture: None,
                },
            ],
        }));
        let mut e = EditorController::new(EditSession::from_document(doc), None).unwrap();
        assert!(e.replace_paragraph_text("XBY").is_err());
        assert_eq!(e.edit.full_text(), "ABC");

        // 2. P2: Shift+Right from end of LTR paragraph "A" into RTL paragraph "سلام" enters it from the left: the end (8).
        let mut s = EditSession::new_blank(false);
        let p = s.insert_text(DocPos::default(), "A", None, false).unwrap();
        let p2 = s.split_paragraph(p).unwrap();
        s.apply_paragraph_format(
            p2.block,
            p2.block,
            &ParaFormatPatch {
                rtl: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        s.insert_text(p2, "سلام", None, false).unwrap();
        let mut e2 = EditorController::new(s, None).unwrap();
        e2.go(0, 0, 1, None, false).unwrap();
        e2.move_cursor("right", true).unwrap();
        assert_eq!(e2.cursor.range.focus, DocPos::new(1, 8));

        // 3. P2: Replacing "x" with "y" between regional indicators "🇦x🇧" must yield "🇦y🇧", not "y🇦🇧".
        let mut s3 = EditSession::new_blank(false);
        s3.insert_text(DocPos::default(), "🇦x🇧", None, false)
            .unwrap();
        let mut e3 = EditorController::new(s3, None).unwrap();
        e3.transact(|e| e.replace_paragraph_text("🇦y🇧")).unwrap();
        assert_eq!(e3.edit.full_text(), "🇦y🇧");

        // 4. P1 (r4): Accessible SetValue("AXCYE") on [plain A, bold BCD, plain E] preserves bold on XCY.
        let mut doc4 = EditSession::new_blank(false).document().clone();
        doc4.blocks[0] = Block::Paragraph(Box::new(Paragraph {
            format: Format::default(),
            runs: vec![
                nosos_core::Run {
                    text: "A".into(),
                    format: Format::default(),
                    picture: None,
                },
                nosos_core::Run {
                    text: "BCD".into(),
                    format: Format {
                        bold: true,
                        ..Default::default()
                    },
                    picture: None,
                },
                nosos_core::Run {
                    text: "E".into(),
                    format: Format::default(),
                    picture: None,
                },
            ],
        }));
        let mut e4 = EditorController::new(EditSession::from_document(doc4), None).unwrap();
        e4.transact(|e| e.replace_paragraph_text("AXCYE")).unwrap();
        assert_eq!(e4.edit.full_text(), "AXCYE");
        let Block::Paragraph(ref p4) = e4.edit.document().blocks[0] else {
            panic!("expected paragraph");
        };
        assert_eq!(p4.runs.len(), 3);
        assert!(!p4.runs[0].format.bold && p4.runs[0].text == "A");
        assert!(p4.runs[1].format.bold && p4.runs[1].text == "XCY");
        assert!(!p4.runs[2].format.bold && p4.runs[2].text == "E");

        // 5. P2 (r4): Multiline replacement of "x" in "🇦x🇧" with "y\nz" produces "🇦y\nz🇧".
        let mut s5 = EditSession::new_blank(false);
        s5.insert_text(DocPos::default(), "🇦x🇧", None, false)
            .unwrap();
        let next5 = s5
            .replace_selection(
                DocRange::new(DocPos::new(0, 4), DocPos::new(0, 5)),
                "y\nz",
                None,
            )
            .unwrap();
        assert_eq!(s5.paragraph_text(0).unwrap(), "🇦y");
        assert_eq!(s5.paragraph_text(1).unwrap(), "z🇧");
        assert_eq!(next5, DocPos::new(1, 1));

        // 6. P2 (r4): Separate runs ["🇦", "🇧🇨"] replacing final "🇨" with "X" yields "🇦🇧X".
        let mut doc6 = EditSession::new_blank(false).document().clone();
        doc6.blocks[0] = Block::Paragraph(Box::new(Paragraph {
            format: Format::default(),
            runs: vec![
                nosos_core::Run {
                    text: "🇦".into(),
                    format: Format::default(),
                    picture: None,
                },
                nosos_core::Run {
                    text: "🇧🇨".into(),
                    format: Format {
                        bold: true,
                        ..Default::default()
                    },
                    picture: None,
                },
            ],
        }));
        let mut s6 = EditSession::from_document(doc6);
        let next6 = s6
            .replace_selection(
                DocRange::new(DocPos::new(0, 8), DocPos::new(0, 12)),
                "X",
                None,
            )
            .unwrap();
        assert_eq!(s6.paragraph_text(0).unwrap(), "🇦🇧X");
        assert_eq!(next6, DocPos::new(0, 9));

        // 7. P1 (r5): Pending italic typing style at caret after A must not override bold BCD on SetValue("AXCYE").
        let mut doc7 = EditSession::new_blank(false).document().clone();
        doc7.blocks[0] = Block::Paragraph(Box::new(Paragraph {
            format: Format::default(),
            runs: vec![
                nosos_core::Run {
                    text: "A".into(),
                    format: Format::default(),
                    picture: None,
                },
                nosos_core::Run {
                    text: "BCD".into(),
                    format: Format {
                        bold: true,
                        ..Default::default()
                    },
                    picture: None,
                },
                nosos_core::Run {
                    text: "E".into(),
                    format: Format::default(),
                    picture: None,
                },
            ],
        }));
        let mut e7 = EditorController::new(EditSession::from_document(doc7), None).unwrap();
        e7.go(0, 0, 1, None, false).unwrap();
        e7.typing = Some(Format {
            italic: true,
            ..Default::default()
        });
        e7.transact(|e| e.replace_paragraph_text("AXCYE")).unwrap();
        let Block::Paragraph(ref p7) = e7.edit.document().blocks[0] else {
            panic!("expected paragraph");
        };
        assert!(p7.runs[1].format.bold && !p7.runs[1].format.italic);
        assert_eq!(p7.runs[1].text, "XCY");

        // 8. P2 (r5): Cross-paragraph replacement of (0,4)..(1,0) in "🇦x\n🇧" with "y\nz" yields "🇦y" and "z🇧".
        let mut s8 = EditSession::new_blank(false);
        let p8 = s8
            .insert_text(DocPos::default(), "🇦x", None, false)
            .unwrap();
        let p8b = s8.split_paragraph(p8).unwrap();
        s8.insert_text(p8b, "🇧", None, false).unwrap();
        let next8 = s8
            .replace_selection(
                DocRange::new(DocPos::new(0, 4), DocPos::new(1, 0)),
                "y\nz",
                None,
            )
            .unwrap();
        assert_eq!(s8.paragraph_text(0).unwrap(), "🇦y");
        assert_eq!(s8.paragraph_text(1).unwrap(), "z🇧");
        assert_eq!(next8, DocPos::new(1, 1));

        // 9. P2 (r5): Multiline replacement at end of heading with page_break clears both on new paragraph,
        //    and inserting "\nX" between [linked A, plain B] does not propagate link onto X.
        let mut doc9 = EditSession::new_blank(false).document().clone();
        doc9.blocks[0] = Block::Paragraph(Box::new(Paragraph {
            format: Format {
                heading: 1,
                page_break: true,
                ..Default::default()
            },
            runs: vec![nosos_core::Run {
                text: "Title".into(),
                format: Format::default(),
                picture: None,
            }],
        }));
        let mut s9 = EditSession::from_document(doc9);
        s9.replace_selection(DocRange::collapsed(DocPos::new(0, 5)), "\nBody", None)
            .unwrap();
        let Block::Paragraph(ref p9_new) = s9.document().blocks[1] else {
            panic!("expected paragraph");
        };
        assert_eq!(p9_new.format.heading, 0);
        assert!(!p9_new.format.page_break);

        let mut doc10 = EditSession::new_blank(false).document().clone();
        doc10.blocks[0] = Block::Paragraph(Box::new(Paragraph {
            format: Format::default(),
            runs: vec![
                nosos_core::Run {
                    text: "A".into(),
                    format: Format {
                        link: Some("https://example.com".into()),
                        ..Default::default()
                    },
                    picture: None,
                },
                nosos_core::Run {
                    text: "B".into(),
                    format: Format::default(),
                    picture: None,
                },
            ],
        }));
        let mut s10 = EditSession::from_document(doc10.clone());
        s10.replace_selection(DocRange::collapsed(DocPos::new(0, 1)), "\nX", None)
            .unwrap();
        let Block::Paragraph(ref p10_new) = s10.document().blocks[1] else {
            panic!("expected paragraph");
        };
        assert!(
            p10_new.runs.iter().all(|r| r.format.link.is_none()),
            "inserting \\nX between linked A and plain B must not propagate A's link"
        );

        // 10. P2 (r6/r7): Pending italic format cloned from linked A keeps italic without
        //     propagating link across \n OR onto subsequent keystrokes via EditorController.
        let mut s11 = EditSession::from_document(doc10.clone());
        let pending_italic = Format {
            italic: true,
            link: Some("https://example.com".into()),
            ..Default::default()
        };
        s11.replace_selection(
            DocRange::collapsed(DocPos::new(0, 1)),
            "\nX",
            Some(&pending_italic),
        )
        .unwrap();
        let Block::Paragraph(ref p11_new) = s11.document().blocks[1] else {
            panic!("expected paragraph");
        };
        assert!(p11_new.runs[0].format.italic && p11_new.runs[0].format.link.is_none());

        let mut e10 = EditorController::new(EditSession::from_document(doc10), None).unwrap();
        e10.go(0, 0, 1, None, false).unwrap();
        e10.transact(|e| e.format("italic", "")).unwrap();
        assert!(
            e10.typing
                .as_ref()
                .is_some_and(|f| f.italic && f.link.is_some()),
            "toggling italic after linked A captures inherited link in pending typing format"
        );
        e10.transact(|e| e.replace(e.cursor.range, "\nX")).unwrap();
        assert!(
            e10.typing
                .as_ref()
                .is_some_and(|f| f.italic && f.link.is_none()),
            "multiline paste must clear inherited link from pending typing format while keeping italic"
        );
        e10.transact(|e| e.replace_input(e.cursor.range, "Y", true))
            .unwrap();
        let Block::Paragraph(ref p10_ctrl) = e10.edit.document().blocks[1] else {
            panic!("expected paragraph");
        };
        assert_eq!(e10.edit.paragraph_text(1).as_deref(), Some("XYB"));
        assert!(
            p10_ctrl.runs.iter().all(|r| r.format.link.is_none()),
            "neither pasted X nor subsequently typed Y may inherit A's hyperlink"
        );
        let italic_text: String = p10_ctrl
            .runs
            .iter()
            .filter(|r| r.format.italic)
            .map(|r| r.text.as_str())
            .collect();
        assert_eq!(italic_text, "XY");

        // 11. P2 (r6): Replacing (0,0)..(1,0) with "X\n" from empty para 0 to linked para 1 keeps X unlinked.
        let mut doc12 = EditSession::new_blank(false).document().clone();
        doc12.blocks.push(Block::Paragraph(Box::new(Paragraph {
            format: Format::default(),
            runs: vec![nosos_core::Run {
                text: "B".into(),
                format: Format {
                    link: Some("https://example.com".into()),
                    ..Default::default()
                },
                picture: None,
            }],
        })));
        let mut s12 = EditSession::from_document(doc12);
        s12.replace_selection(
            DocRange::new(DocPos::new(0, 0), DocPos::new(1, 0)),
            "X\n",
            None,
        )
        .unwrap();
        let Block::Paragraph(ref p12_head) = s12.document().blocks[0] else {
            panic!("expected paragraph");
        };
        assert!(
            p12_head.runs.iter().all(|r| r.format.link.is_none()),
            "X in preceding empty paragraph must not inherit hyperlink backward from para 1"
        );
    }

    #[test]
    fn multi_run_table_cell_can_be_edited_through_the_controller() {
        let mut doc = EditSession::new_blank(false).document().clone();
        let bold = Format {
            bold: true,
            ..Default::default()
        };
        let plain = Format::default();
        doc.blocks = vec![Block::Table(vec![vec![nosos_core::Cell {
            paragraphs: vec![Paragraph {
                format: Format::default(),
                runs: vec![
                    nosos_core::Run {
                        text: "Two ".into(),
                        format: bold,
                        picture: None,
                    },
                    nosos_core::Run {
                        text: "runs".into(),
                        format: plain,
                        picture: None,
                    },
                ],
            }],
            ..Default::default()
        }]])];
        let mut ctrl = EditorController::new(EditSession::from_document(doc), None).unwrap();
        ctrl.cursor.cell = Some((0, 0, 0));
        ctrl.cursor.range = DocRange::collapsed(DocPos::new(0, 4));
        ctrl.transact(|e| e.replace_input(e.cursor.range, "bold ", true))
            .unwrap();
        let Block::Table(ref rows) = ctrl.edit.document().blocks[0] else {
            panic!("expected table");
        };
        let runs = &rows[0][0].paragraphs[0].runs;
        let text: String = runs.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(text, "Two bold runs");
        assert!(runs[0].format.bold && !runs.last().unwrap().format.bold);
    }

    #[test]
    fn refuses_save_and_export_inside_managed_install_dir() {
        let root =
            std::env::temp_dir().join(format!("nosos-editor-install-dir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let install_dir = root.join("install");
        let safe_dir = root.join("documents");
        std::fs::create_dir_all(&install_dir).unwrap();
        std::fs::create_dir_all(&safe_dir).unwrap();

        let mut ctrl = EditorController::new(EditSession::new_blank(false), None).unwrap();
        ctrl.update_install_dir = Some(install_dir.clone());
        ctrl.transact(|e| e.replace(e.cursor.range, "keep me safe"))
            .unwrap();
        assert!(ctrl.edit.is_dirty());

        let inside_docx = install_dir.join("nested").join("draft.docx");
        assert_eq!(ctrl.save(&inside_docx, false), Err(INSTALL_DIR_SAVE_ERROR));
        assert!(!inside_docx.exists());
        assert!(ctrl.edit.is_dirty());

        let inside_export = install_dir.join("draft.md");
        assert_eq!(ctrl.save(&inside_export, true), Err(INSTALL_DIR_SAVE_ERROR));
        assert!(!inside_export.exists());
        assert!(ctrl.edit.is_dirty());

        // Clear bilingual explanations exist for both English and Arabic.
        let en = explained(INSTALL_DIR_SAVE_ERROR, false).expect("EN explanation");
        let ar = explained(INSTALL_DIR_SAVE_ERROR, true).expect("AR explanation");
        assert!(en.contains("installation folder"));
        assert!(ar.contains("مجلد تثبيت «نصوص»"));

        // A document whose pages cannot be drawn says so in both languages.
        for arabic in [false, true] {
            let why = explained("invalid page geometry", arabic).unwrap();
            assert_eq!(why.contains("صفحة"), arabic, "{why}");
        }

        // Dynamic placeholders match between Arabic and English messages.
        ctrl.copy_folder = Some(PathBuf::from("recovery-dir"));
        ctrl.copy_failure = Some(Failure::Folder);
        assert!(ctrl.no_copy(false).contains("recovery-dir"));
        assert!(ctrl.no_copy(true).contains("recovery-dir"));

        // Saving outside the managed install directory succeeds cleanly.
        let outside_docx = safe_dir.join("draft.docx");
        ctrl.save(&outside_docx, false).unwrap();
        assert!(outside_docx.is_file());
        assert!(!ctrl.edit.is_dirty());

        let _ = std::fs::remove_dir_all(&root);
    }
}
