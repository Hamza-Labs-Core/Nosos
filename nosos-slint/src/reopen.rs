// SPDX-License-Identifier: MPL-2.0
//! Where the user is in a document, for the window that shows it again after
//! an update of the app. The Kit keeps this text together with the path.

/// A document is not scrolled further than this, in logical pixels.
const FAR: f32 = 1e7;

/// Whether a document is a copy, and the place in it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct View {
    /// Arabic and dark, as versions before the shared settings tell it. They
    /// kept neither, so this is all there is of what the user chose.
    pub older: Option<(bool, bool)>,
    /// The file is a copy that is not saved over, such as a mail attachment.
    pub copy: bool,
    pub zoom: i32,
    /// The selection: the block and the byte in its text, from and to.
    pub anchor: (usize, usize),
    pub focus: (usize, usize),
    /// The row, column and paragraph of the table cell the caret is in.
    pub cell: Option<(usize, usize, usize)>,
    /// The page on screen, when it is not the one of the caret.
    pub page: Option<usize>,
    /// How far the page is scrolled, in logical pixels.
    pub scroll: (f32, f32),
}

impl std::fmt::Display for View {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let flag = u8::from;
        match self.older {
            Some((arabic, dark)) => write!(f, "1 {} {}", flag(arabic), flag(dark))?,
            None => write!(f, "2")?,
        }
        write!(
            f,
            " {} {} {} {} {} {}",
            flag(self.copy),
            self.zoom,
            self.anchor.0,
            self.anchor.1,
            self.focus.0,
            self.focus.1
        )?;
        match self.cell {
            Some((row, column, paragraph)) => write!(f, " {row},{column},{paragraph}")?,
            None => write!(f, " -")?,
        }
        match self.page {
            Some(page) => write!(f, " {page}")?,
            None => write!(f, " -")?,
        }
        write!(f, " {} {}", self.scroll.0, self.scroll.1)
    }
}

impl View {
    /// Reads what [`Display`](std::fmt::Display) wrote. Anything else is `None`:
    /// the document then opens at its start.
    pub fn parse(text: &str) -> Option<Self> {
        let parts: Vec<&str> = text.split(' ').collect();
        let flag = |text: &str| match text {
            "0" => Some(false),
            "1" => Some(true),
            _ => None,
        };
        let (older, place) = match &parts[..] {
            ["1", arabic, dark, place @ ..] => (Some((flag(arabic)?, flag(dark)?)), place),
            ["2", place @ ..] => (None, place),
            _ => return None,
        };
        let [copy, zoom, from, from_at, to, to_at, cell, page, x, y] = place[..] else {
            return None;
        };
        let scroll = |text: &str| {
            let value = text.parse::<f32>().ok()?;
            value.is_finite().then(|| value.clamp(-FAR, FAR))
        };
        Some(Self {
            older,
            copy: flag(copy)?,
            zoom: zoom.parse().ok()?,
            anchor: (from.parse().ok()?, from_at.parse().ok()?),
            focus: (to.parse().ok()?, to_at.parse().ok()?),
            cell: match cell {
                "-" => None,
                cell => {
                    let mut parts = cell.split(',').map(|n| n.parse().ok());
                    let cell = (parts.next()??, parts.next()??, parts.next()??);
                    if parts.next().is_some() {
                        return None;
                    }
                    Some(cell)
                }
            },
            page: match page {
                "-" => None,
                page => Some(page.parse().ok()?),
            },
            scroll: (scroll(x)?, scroll(y)?),
        })
    }
}

#[test]
fn a_view_is_read_as_it_was_written() {
    let plain = View {
        zoom: 100,
        ..View::default()
    };
    let full = View {
        older: Some((true, false)),
        copy: true,
        zoom: 175,
        anchor: (3, 12),
        focus: (4, 0),
        cell: Some((1, 2, 0)),
        page: Some(7),
        scroll: (-12.5, -4096.25),
    };
    for view in [plain, full] {
        assert_eq!(View::parse(&view.to_string()), Some(view));
    }
}

#[test]
fn a_damaged_view_is_left_out() {
    for text in [
        "",
        "1",
        "2",
        "3 0 100 0 0 0 0 - - 0 0",
        "2 0 0 0 100 0 0 0 0 - - 0 0",
        "2 0 100 0 0 0 0 - - 0",
        "1 0 0 0 100 0 0 0 0 - - 0",
        "1 0 0 0 100 0 0 0 0 - - 0 0 0",
        "1 yes 0 0 100 0 0 0 0 - - 0 0",
        "1 0 0 0 100 -1 0 0 0 - - 0 0",
        "1 0 0 0 100 0 0 0 0 1,2 - 0 0",
        "1 0 0 0 100 0 0 0 0 1,2,3,4 - 0 0",
        "1 0 0 0 100 0 0 0 0 - - NaN 0",
        "1 0 0 0 100 0 0 0 0 - - 0 inf",
    ] {
        assert_eq!(View::parse(text), None, "{text:?}");
    }
    let far = View::parse("1 0 0 0 100 0 0 0 0 - - 0 -1e30").unwrap();
    assert_eq!(far.scroll, (0., -FAR));
}
