//! Bounded office package reader and paginated document model. Geometry is in points.
mod layout;
mod package;
mod parse;
pub use layout::*;
pub use parse::parse;
use std::sync::Arc;
pub type Result<T> = std::result::Result<T, &'static str>;
pub type Color = [u8; 3];
#[derive(Clone, Debug, Default)]
pub struct Format {
    pub font: Arc<str>,
    pub size: Option<f32>,
    pub color: Option<Color>,
    pub highlight: Option<Color>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub rtl: bool,
    pub bidi: Option<bool>,
    pub align: Arc<str>,
    pub heading: u8,
    pub keep: bool,
    pub page_break: bool,
    pub break_after: bool,
    pub hyphenate: bool,
    pub eastern: bool,
    pub list: Arc<str>,
    pub link: Option<Arc<str>>,
    pub change: Option<Change>,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Insertion,
    Deletion,
    Comment,
}
#[derive(Clone, Debug)]
pub struct Picture {
    pub data: Option<Arc<[u8]>>,
    pub source: Arc<str>,
    pub width: f32,
    pub height: f32,
}
#[derive(Clone, Debug)]
pub struct Run {
    pub text: String,
    pub format: Format,
    pub picture: Option<Picture>,
}
#[derive(Clone, Debug, Default)]
pub struct Paragraph {
    pub format: Format,
    pub runs: Vec<Run>,
}
#[derive(Clone, Debug, Default)]
pub struct Cell {
    pub paragraphs: Vec<Paragraph>,
    pub width: Option<f32>,
    pub span: usize,
    pub rows: usize,
    pub fill: Option<Color>,
    pub border: Option<Color>,
    pub continuation: bool,
}
#[derive(Clone, Debug)]
pub enum Block {
    Paragraph(Paragraph),
    Table(Vec<Vec<Cell>>),
    Break,
}
#[derive(Clone, Debug)]
pub struct Section {
    pub width: f32,
    pub height: f32,
    pub margins: [f32; 4],
    pub rtl: Option<bool>,
}
impl Default for Section {
    fn default() -> Self {
        Self {
            width: 612.,
            height: 792.,
            margins: [54.; 4],
            rtl: None,
        }
    }
}
#[derive(Debug, Default)]
pub struct Document {
    pub section: Section,
    pub blocks: Vec<Block>,
    pub header: Vec<Paragraph>,
    pub footer: Vec<Paragraph>,
    pub footnotes: Vec<Paragraph>,
    pub comments: Vec<Paragraph>,
    pub external: Vec<Arc<str>>,
}
