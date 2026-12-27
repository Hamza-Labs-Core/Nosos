// SPDX-License-Identifier: MPL-2.0
//! Bounded recursive descent shared by preview and insertion. The editing
//! string is reconstructed from OMML, including equations authored in Word.
use super::*;
use crate::{Equation, Page};
use std::fmt::Write as _;

const M: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";
struct Parser<'a> {
    rest: &'a str,
    rtl: bool,
    nodes: usize,
}
fn function(word: &str) -> bool {
    matches!(
        word,
        "جا" | "جتا" | "ظا" | "لو" | "نها" | "sin" | "cos" | "tan" | "log" | "ln" | "lim"
    )
}
fn frac(a: &str, b: &str) -> String {
    format!("<m:f><m:num>{a}</m:num><m:den>{b}</m:den></m:f>")
}
fn brackets(body: &str, l: &str, r: &str) -> String {
    format!(
        r#"<m:d><m:dPr><m:begChr m:val="{l}"/><m:endChr m:val="{r}"/></m:dPr><m:e>{body}</m:e></m:d>"#
    )
}
fn scripts(base: String, sub: String, sup: String) -> String {
    let tag = match (sub.is_empty(), sup.is_empty()) {
        (true, true) => return base,
        (false, true) => "sSub",
        (true, false) => "sSup",
        _ => "sSubSup",
    };
    let mut out = format!("<m:{tag}><m:e>{base}</m:e>");
    if !sub.is_empty() {
        write!(out, "<m:sub>{sub}</m:sub>").unwrap();
    }
    if !sup.is_empty() {
        write!(out, "<m:sup>{sup}</m:sup>").unwrap();
    }
    format!("{out}</m:{tag}>")
}

impl Parser<'_> {
    fn skip(&mut self) {
        self.rest = self.rest.trim_start();
    }
    fn take(&mut self, s: &str) -> bool {
        if let Some(next) = self.rest.strip_prefix(s) {
            self.rest = next;
            true
        } else {
            false
        }
    }
    fn bump(&mut self) -> Result<char> {
        let ch = self.rest.chars().next().ok_or(BAD)?;
        self.rest = &self.rest[ch.len_utf8()..];
        Ok(ch)
    }
    fn run(&self, text: &str) -> String {
        let rtl = if self.rtl
            || text
                .chars()
                .any(|c| crate::is_arabic(c) || matches!(c, '\u{1ee00}'..='\u{1eeff}'))
        {
            "<w:rPr><w:rtl/></w:rPr>"
        } else {
            ""
        };
        format!("<m:r>{rtl}<m:t>{}</m:t></m:r>", escaped(text))
    }
    fn series(&mut self, depth: usize, stops: &[char]) -> Result<String> {
        let mut out = String::new();
        loop {
            self.skip();
            if self.rest.is_empty() || self.rest.starts_with(stops) {
                break;
            }
            let mut term = self.atom(depth + 1, true)?;
            self.skip();
            while self.take("/") || self.take("⁄") {
                term = frac(&term, &self.atom(depth + 1, true)?);
                self.skip();
                if term.len() > 30000 {
                    return Err(BAD);
                }
            }
            out.push_str(&term);
        }
        Ok(out)
    }
    fn argument(&mut self, depth: usize) -> Result<String> {
        self.skip();
        let end = if self.take("{") {
            '}'
        } else if self.take("(") {
            ')'
        } else {
            return self.atom(depth + 1, false);
        };
        let body = self.series(depth, &[end])?;
        if body.is_empty() || self.bump()? != end {
            return Err(BAD);
        }
        Ok(body)
    }
    fn matrix(&mut self, depth: usize) -> Result<String> {
        if !self.take("(") {
            return Err(BAD);
        }
        let mut out = "<m:m><m:mr>".to_string();
        let mut width = None;
        let mut cols = 0;
        loop {
            let cell = self.series(depth, &['&', '@', ')'])?;
            if cell.is_empty() {
                return Err(BAD);
            }
            write!(out, "<m:e>{cell}</m:e>").unwrap();
            cols += 1;
            if self.take("&") {
                continue;
            }
            if *width.get_or_insert(cols) != cols || cols > 64 {
                return Err(BAD);
            }
            if self.take(")") {
                break;
            }
            if !self.take("@") {
                return Err(BAD);
            }
            cols = 0;
            out.push_str("</m:mr><m:mr>");
        }
        Ok(format!("{out}</m:mr></m:m>"))
    }
    fn atom(&mut self, depth: usize, with_scripts: bool) -> Result<String> {
        self.skip();
        self.nodes += 1;
        if depth > 20 || self.nodes > 450 {
            return Err(BAD);
        }
        let raw = self.rest;
        let ch = self.bump()?;
        let token = if ch == '\\' {
            let n = self
                .rest
                .bytes()
                .take_while(u8::is_ascii_alphabetic)
                .count();
            if n == 0 {
                return Err(BAD);
            }
            let cmd = &self.rest[..n];
            self.rest = &self.rest[n..];
            match cmd {
                "frac" | "dfrac" => "frac",
                "sqrt" => "√",
                "sum" => "∑",
                "prod" => "∏",
                "int" => "∫",
                "iint" => "∬",
                "oint" => "∮",
                "matrix" => "■",
                "alpha" => "α",
                "beta" => "β",
                "gamma" => "γ",
                "delta" => "δ",
                "theta" => "θ",
                "pi" => "π",
                "infty" => "∞",
                "times" => "×",
                "cdot" => "·",
                "pm" => "±",
                "le" | "leq" => "≤",
                "ge" | "geq" => "≥",
                "ne" | "neq" => "≠",
                "to" | "rightarrow" => "→",
                "partial" => "∂",
                "in" => "∈",
                s if function(s) => s,
                _ => return Err(BAD),
            }
        } else if ch.is_alphanumeric() {
            while self.rest.starts_with(char::is_alphanumeric) {
                self.bump()?;
            }
            &raw[..raw.len() - self.rest.len()]
        } else {
            &raw[..ch.len_utf8()]
        };
        let nary = matches!(token, "∑" | "∫" | "∏" | "∬" | "∮");
        let mut base = match token {
            "}" | ")" | "]" | "_" | "^" | "/" | "&" | "@" => return Err(BAD),
            "{" | "(" | "[" => {
                let end = match token {
                    "{" => '}',
                    "(" => ')',
                    _ => ']',
                };
                let body = self.series(depth, &[end])?;
                if self.bump()? != end {
                    return Err(BAD);
                }
                if token == "{" {
                    body
                } else {
                    brackets(&body, token, &end.to_string())
                }
            }
            "frac" => frac(&self.argument(depth)?, &self.argument(depth)?),
            "√" => {
                let degree = if self.take("[") {
                    let d = self.series(depth, &[']'])?;
                    if !self.take("]") {
                        return Err(BAD);
                    }
                    d
                } else {
                    String::new()
                };
                let hide = if degree.is_empty() {
                    r#"<m:radPr><m:degHide m:val="1"/></m:radPr>"#
                } else {
                    ""
                };
                let body = self.argument(depth)?;
                format!("<m:rad>{hide}<m:deg>{degree}</m:deg><m:e>{body}</m:e></m:rad>")
            }
            "■" => self.matrix(depth)?,
            _ => self.run(token),
        };
        let (mut sub, mut sup) = (String::new(), String::new());
        if with_scripts {
            for _ in 0..2 {
                self.skip();
                if sub.is_empty() && self.take("_") {
                    sub = self.argument(depth)?;
                } else if sup.is_empty() && self.take("^") {
                    sup = self.argument(depth)?;
                } else {
                    break;
                }
            }
        }
        if nary || function(token) {
            self.skip();
            self.take("▒");
            let body = if !self.rest.is_empty()
                && !self
                    .rest
                    .starts_with(['+', '-', '=', ')', ']', '}', '&', '@', '/'])
            {
                self.atom(depth + 1, true)?
            } else {
                String::new()
            };
            if nary {
                return Ok(format!(
                    r#"<m:nary><m:naryPr><m:chr m:val="{token}"/><m:subHide m:val="{}"/><m:supHide m:val="{}"/></m:naryPr><m:sub>{sub}</m:sub><m:sup>{sup}</m:sup><m:e>{body}</m:e></m:nary>"#,
                    u8::from(sub.is_empty()),
                    u8::from(sup.is_empty())
                ));
            }
            base = scripts(base, sub, sup);
            return Ok(format!(
                "<m:func><m:fName>{base}</m:fName><m:e>{body}</m:e></m:func>"
            ));
        }
        Ok(scripts(base, sub, sup))
    }
}

pub fn equation_xml(input: &str, rtl: bool, display: bool) -> Result<String> {
    if input.len() > 4096 || input.trim().is_empty() {
        return Err(BAD);
    }
    let mut input = input
        .replace("\\left", "")
        .replace("\\right", "")
        .replace(r"\begin{matrix}", "■(")
        .replace(r"\end{matrix}", ")")
        .replace(r"\begin{pmatrix}", "(■(")
        .replace(r"\end{pmatrix}", "))")
        .replace(r"\begin{bmatrix}", "[■(")
        .replace(r"\end{bmatrix}", ")]")
        .replace(r"\\", "@")
        .replace(r"\,", " ");
    if input.starts_with('$') && input.ends_with('$') {
        input = input.trim_matches('$').into();
    }
    let mut parser = Parser {
        rest: &input,
        rtl,
        nodes: 0,
    };
    let body = parser.series(0, &[])?;
    let ns = format!(r#"xmlns:m="{M}" xmlns:w="{W_NS}""#);
    let result = if display {
        format!("<m:oMathPara {ns}><m:oMath>{body}</m:oMath></m:oMathPara>")
    } else {
        format!("<m:oMath {ns}>{body}</m:oMath>")
    };
    if body.is_empty() || result.len() > 32768 {
        return Err(BAD);
    }
    Ok(result)
}
fn build(input: &str, rtl: bool, display: bool) -> Result<(String, Equation)> {
    let omml = equation_xml(input, rtl, display)?;
    let tree = xml(omml.as_bytes())?;
    let eq = Equation::read(tree.root_element(), &Format::default(), None).ok_or(BAD)?;
    Ok((omml, eq))
}
pub fn equation_preview(input: &str, rtl: bool) -> Result<Page> {
    let (_, eq) = build(input, rtl, false)?;
    Ok(Page::formula(&eq, rtl))
}
pub(crate) fn linear(n: Node<'_>) -> String {
    let child = |key| find(n, key).map(linear).unwrap_or_default();
    let prop = |key, default: &str| {
        n.children()
            .filter(|p| name(*p).ends_with("Pr"))
            .find_map(|p| find(p, key))
            .map_or_else(|| default.to_owned(), |p| attribute(p, "val").to_owned())
    };
    let all = || {
        n.children()
            .filter(|c| c.is_element() && !name(*c).ends_with("Pr"))
            .map(linear)
            .collect::<String>()
    };
    match name(n) {
        "t" => n.text().unwrap_or_default().to_owned(),
        "f" => format!("\\frac{{{}}}{{{}}}", child("num"), child("den")),
        "rad" => {
            let d = child("deg");
            let d = if d.is_empty() { d } else { format!("[{d}]") };
            format!("\\sqrt{d}{{{}}}", child("e"))
        }
        "d" => format!("{}{}{}", prop("begChr", "("), all(), prop("endChr", ")")),
        "sSub" | "sSup" | "sSubSup" | "nary" => {
            let mut s = if name(n) == "nary" {
                prop("chr", "∫")
            } else {
                child("e")
            };
            for (key, op) in [("sub", "_"), ("sup", "^")] {
                let arg = child(key);
                if !arg.is_empty() {
                    write!(s, "{op}{{{arg}}}").unwrap();
                }
            }
            if name(n) == "nary" {
                write!(s, " {{{}}}", child("e")).unwrap();
            }
            s
        }
        "m" => format!(
            "■({})",
            n.children()
                .filter(|r| name(*r) == "mr")
                .map(linear)
                .collect::<Vec<_>>()
                .join("@")
        ),
        "mr" => n
            .children()
            .filter(|r| name(*r) == "e")
            .map(linear)
            .collect::<Vec<_>>()
            .join("&"),
        "func" => format!("{} {{{}}}", child("fName"), child("e")),
        _ => all(),
    }
}

impl EditSession {
    pub fn equation_at(&self, pos: DocPos) -> Option<(String, bool, bool)> {
        let Block::Paragraph(p) = self.document().blocks.get(pos.block)? else {
            return None;
        };
        let mut at = 0;
        for run in &p.runs {
            let start = at;
            at += run.text.len();
            if start <= pos.offset && pos.offset <= at {
                if let Some(eq) = &run.format.equation {
                    return eq.input.clone();
                }
            }
        }
        None
    }
    pub fn set_equation(
        &mut self,
        pos: DocPos,
        input: &str,
        rtl: bool,
        display: bool,
    ) -> Result<()> {
        let (omml, _) = build(input, rtl, display)?;
        self.research(|pkg| pkg.inline(pos, omml, true))
    }
}

#[test]
fn grouping_and_bounds() {
    for input in [
        r"\frac{1}{\sqrt[3]{x}}",
        "√(س^2+ص^2)",
        "∫_(0)^(1)▒x",
        r"\matrix(a&b@c&d)",
    ] {
        let xml_text = equation_xml(input, true, false).unwrap();
        let tree = xml(xml_text.as_bytes()).unwrap();
        let back = linear(tree.root_element());
        assert!(equation_xml(&back, true, false).is_ok(), "{back}");
    }
    assert!(equation_xml("■(a&b@c)", false, false).is_err());
}
