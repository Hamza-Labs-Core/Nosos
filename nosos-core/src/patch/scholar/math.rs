// SPDX-License-Identifier: MPL-2.0
//! Bounded recursive descent shared by preview and insertion. The editing
//! string is reconstructed from OMML, including equations authored in Word.
use super::*;
use crate::{Equation, Page};
use std::fmt::Write as _;
mod names;
use names::{accent, function, large, limit, named, symbol, ACCENTS};

const M: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";
/// The look of a name that is not a product of letters.
const UPRIGHT: &str = r#"<m:rPr><m:sty m:val="p"/></m:rPr>"#;
const BOLD: &str = r#"<m:rPr><m:sty m:val="b"/></m:rPr>"#;
/// Words, with their spaces.
const WORDS: &str = "<m:rPr><m:nor/></m:rPr>";

struct Parser<'a> {
    rest: &'a str,
    rtl: bool,
    nodes: usize,
}
/// What a term starts with.
enum Term<'a> {
    /// A name, a number or a sign.
    Text(&'a str),
    /// It is written before what it is a function of.
    Function(&'a str),
    /// A sign for the whole of what comes after it, such as that of a sum.
    Large(&'a str),
    /// Something with parts. A script of some goes below or above them.
    Built(String, bool),
    /// A small space, which the layout sees to.
    Nothing,
}

fn frac(kind: &str, a: &str, b: &str) -> String {
    let kind = if kind.is_empty() {
        String::new()
    } else {
        format!(r#"<m:fPr><m:type m:val="{kind}"/></m:fPr>"#)
    };
    format!("<m:f>{kind}<m:num>{a}</m:num><m:den>{b}</m:den></m:f>")
}
fn brackets(body: &str, l: &str, r: &str) -> String {
    fenced(&[body.to_owned()], l, "", r)
}
fn fenced(parts: &[String], l: &str, between: &str, r: &str) -> String {
    let mut out = format!(r#"<m:d><m:dPr><m:begChr m:val="{}"/>"#, escaped(l));
    if !between.is_empty() {
        write!(out, r#"<m:sepChr m:val="{}"/>"#, escaped(between)).unwrap();
    }
    write!(out, r#"<m:endChr m:val="{}"/></m:dPr>"#, escaped(r)).unwrap();
    for part in parts {
        write!(out, "<m:e>{part}</m:e>").unwrap();
    }
    out + "</m:d>"
}
fn root(degree: &str, body: &str) -> String {
    let hide = if degree.is_empty() {
        r#"<m:radPr><m:degHide m:val="1"/></m:radPr>"#
    } else {
        ""
    };
    format!("<m:rad>{hide}<m:deg>{degree}</m:deg><m:e>{body}</m:e></m:rad>")
}
fn table(rows: &[Vec<String>], left: bool) -> String {
    let mut out = String::from("<m:m>");
    if left {
        let width = rows.first().map_or(1, Vec::len);
        write!(
            out,
            r#"<m:mPr><m:mcs><m:mc><m:mcPr><m:count m:val="{width}"/><m:mcJc m:val="left"/></m:mcPr></m:mc></m:mcs></m:mPr>"#
        )
        .unwrap();
    }
    for row in rows {
        out.push_str("<m:mr>");
        for cell in row {
            write!(out, "<m:e>{cell}</m:e>").unwrap();
        }
        out.push_str("</m:mr>");
    }
    out + "</m:m>"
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
fn below_and_above(mut base: String, below: &str, above: &str) -> String {
    for (tag, note) in [("limLow", below), ("limUpp", above)] {
        if !note.is_empty() {
            base = format!("<m:{tag}><m:e>{base}</m:e><m:lim>{note}</m:lim></m:{tag}>");
        }
    }
    base
}
fn group_sign(sign: &str, top: bool, body: &str) -> String {
    let (place, base) = if top { ("top", "bot") } else { ("bot", "top") };
    format!(
        r#"<m:groupChr><m:groupChrPr><m:chr m:val="{sign}"/><m:pos m:val="{place}"/><m:vertJc m:val="{base}"/></m:groupChrPr><m:e>{body}</m:e></m:groupChr>"#
    )
}
/// Letters of a group that is read as it is, without what kept their meaning.
fn unescaped(text: &str) -> String {
    let mut out = String::new();
    let mut kept = false;
    for c in text.chars() {
        kept = c == '\\' && !kept;
        if !kept {
            out.push(c);
        }
    }
    out
}

impl<'a> Parser<'a> {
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
    /// What is left after this command, when it comes next.
    fn after(&self, command: &str) -> Option<&'a str> {
        let rest = self.rest.strip_prefix('\\')?.strip_prefix(command)?;
        let more = rest.starts_with(|c: char| c.is_ascii_alphabetic());
        (!more).then_some(rest)
    }
    fn word(&mut self, command: &str) -> bool {
        self.skip();
        let Some(rest) = self.after(command) else {
            return false;
        };
        self.rest = rest;
        true
    }
    /// Something that began outside of here ends or goes on.
    fn closes(&self) -> bool {
        self.rest.starts_with("\\\\")
            || ["right", "middle", "end"]
                .iter()
                .any(|command| self.after(command).is_some())
    }
    fn bump(&mut self) -> Result<char> {
        let ch = self.rest.chars().next().ok_or(BAD)?;
        self.rest = &self.rest[ch.len_utf8()..];
        Ok(ch)
    }
    fn run(&self, text: &str, look: &str) -> String {
        let rtl = if self.rtl
            || text
                .chars()
                .any(|c| crate::is_arabic(c) || matches!(c, '\u{1ee00}'..='\u{1eeff}'))
        {
            "<w:rPr><w:rtl/></w:rPr>"
        } else {
            ""
        };
        let space = if text.contains(char::is_whitespace) {
            r#" xml:space="preserve""#
        } else {
            ""
        };
        format!("<m:r>{look}{rtl}<m:t{space}>{}</m:t></m:r>", escaped(text))
    }
    fn series(&mut self, depth: usize, stops: &[char]) -> Result<String> {
        let mut out = String::new();
        loop {
            self.skip();
            if self.rest.is_empty() || self.rest.starts_with(stops) || self.closes() {
                break;
            }
            let mut term = self.atom(depth + 1, true)?;
            self.skip();
            loop {
                let kind = if self.take("/") || self.take("⁄") {
                    ""
                } else if self.take("¦") {
                    "noBar"
                } else if self.take("∕") {
                    "lin"
                } else {
                    break;
                };
                term = frac(kind, &term, &self.atom(depth + 1, true)?);
                self.skip();
                if term.len() > 30000 {
                    return Err(BAD);
                }
            }
            out.push_str(&term);
        }
        Ok(out)
    }
    /// What is up to the bracket that closes the one before.
    fn closed(&mut self, depth: usize, end: char) -> Result<String> {
        let body = self.series(depth, &[end])?;
        if self.bump()? != end {
            return Err(BAD);
        }
        Ok(body)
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
        let body = self.closed(depth, end)?;
        if body.is_empty() {
            return Err(BAD);
        }
        Ok(body)
    }
    /// The text of a group in braces, read as it is.
    fn group(&mut self) -> Result<&'a str> {
        self.skip();
        if !self.take("{") {
            return Err(BAD);
        }
        let mut open = 1;
        let mut kept = false;
        for (i, c) in self.rest.char_indices() {
            match c {
                _ if kept => kept = false,
                '\\' => kept = true,
                '{' => open += 1,
                '}' => open -= 1,
                _ => {}
            }
            if open == 0 {
                let text = &self.rest[..i];
                self.rest = &self.rest[i + 1..];
                return Ok(text);
            }
        }
        Err(BAD)
    }
    /// The cells of a table: in brackets, or up to the end of an environment,
    /// where a row may stop early.
    fn rows(&mut self, depth: usize, environment: Option<&str>) -> Result<Vec<Vec<String>>> {
        self.skip();
        if environment.is_none() && !self.take("(") {
            return Err(BAD);
        }
        let mut rows = vec![];
        let mut row = vec![];
        loop {
            row.push(self.series(depth, &['&', '@', ')'])?);
            if self.take("&") {
                continue;
            }
            rows.push(std::mem::take(&mut row));
            let ends = match environment {
                None => self.take(")"),
                Some(name) if self.word("end") => {
                    if self.group()? != name {
                        return Err(BAD);
                    }
                    true
                }
                Some(_) => false,
            };
            if ends {
                break;
            }
            if !self.take("@") && !self.take("\\\\") {
                return Err(BAD);
            }
        }
        // The last row may end as the others do.
        if rows.len() > 1 && rows.last().is_some_and(|r| r.len() == 1 && r[0].is_empty()) {
            rows.pop();
        }
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        let uneven = rows.iter().any(|r| r.len() != width);
        let empty = rows.iter().flatten().all(String::is_empty);
        if width > 64 || empty || (uneven && environment.is_none()) {
            return Err(BAD);
        }
        for row in &mut rows {
            row.resize(width, String::new());
        }
        Ok(rows)
    }
    /// A table by its name, as a command or as an environment.
    fn table(&mut self, depth: usize, name: &str, environment: bool) -> Result<String> {
        if name == "array" && environment {
            // How its columns are aligned.
            self.group()?;
        }
        let rows = self.rows(depth, environment.then_some(name))?;
        let grid = table(&rows, name == "cases");
        Ok(match name {
            "matrix" | "smallmatrix" | "array" => grid,
            "pmatrix" => brackets(&grid, "(", ")"),
            "bmatrix" => brackets(&grid, "[", "]"),
            "Bmatrix" => brackets(&grid, "{", "}"),
            "vmatrix" => brackets(&grid, "|", "|"),
            "Vmatrix" => brackets(&grid, "‖", "‖"),
            "cases" => brackets(&grid, "{", ""),
            "aligned" | "align" | "eqarray" => {
                let mark = self.run("&", "");
                let mut out = String::from("<m:eqArr>");
                for row in rows {
                    write!(out, "<m:e>{}</m:e>", row.join(&mark)).unwrap();
                }
                out + "</m:eqArr>"
            }
            _ => return Err(BAD),
        })
    }
    fn delimiter(&mut self) -> Result<String> {
        self.skip();
        let raw = self.rest;
        let ch = self.bump()?;
        if ch != '\\' {
            return match ch {
                '.' => Ok(String::new()),
                '<' => Ok("⟨".into()),
                '>' => Ok("⟩".into()),
                _ if ch.is_alphanumeric() || "_^&@{}".contains(ch) => Err(BAD),
                _ => Ok(ch.into()),
            };
        }
        let n = raw[1..].bytes().take_while(u8::is_ascii_alphabetic).count();
        if n == 0 {
            return match self.bump()? {
                c @ ('{' | '}') => Ok(c.into()),
                '|' => Ok("‖".into()),
                _ => Err(BAD),
            };
        }
        self.rest = &raw[1 + n..];
        let sign = symbol(&raw[1..1 + n]).ok_or(BAD)?;
        Ok(sign.into())
    }
    /// What is between `\\left` and `\\right`, with a sign of any kind for each.
    fn between(&mut self, depth: usize) -> Result<String> {
        let open = self.delimiter()?;
        let mut signs: Option<String> = None;
        let mut parts = vec![];
        loop {
            parts.push(self.series(depth, &[])?);
            if !self.word("middle") {
                break;
            }
            let sign = self.delimiter()?;
            // The file has one sign for all of them.
            if signs.get_or_insert_with(|| sign.clone()) != &sign {
                return Err(BAD);
            }
        }
        if !self.word("right") {
            return Err(BAD);
        }
        let close = self.delimiter()?;
        Ok(fenced(&parts, &open, &signs.unwrap_or_default(), &close))
    }
    fn degree(&mut self, depth: usize) -> Result<String> {
        self.skip();
        if self.take("[") {
            self.closed(depth, ']')
        } else {
            Ok(String::new())
        }
    }
    fn command(&mut self, depth: usize) -> Result<Term<'a>> {
        let raw = self.rest;
        let n = raw.bytes().take_while(u8::is_ascii_alphabetic).count();
        if n == 0 {
            let ch = self.bump()?;
            return match ch {
                ',' | ';' | ':' | '!' | ' ' => Ok(Term::Nothing),
                '|' => Ok(Term::Text("‖")),
                _ if "{}()[]_^&@/#$%".contains(ch) => Ok(Term::Text(&raw[..1])),
                _ => Err(BAD),
            };
        }
        let command = &raw[..n];
        self.rest = &raw[n..];
        if let Some(sign) = symbol(command) {
            return Ok(if large(sign) {
                Term::Large(sign)
            } else {
                Term::Text(sign)
            });
        }
        if let Some(mark) = accent(command) {
            let body = self.argument(depth)?;
            let built = format!(
                r#"<m:acc><m:accPr><m:chr m:val="{mark}"/></m:accPr><m:e>{body}</m:e></m:acc>"#
            );
            return Ok(Term::Built(built, false));
        }
        let built = match command {
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                frac("", &self.argument(depth)?, &self.argument(depth)?)
            }
            "sfrac" => frac("skw", &self.argument(depth)?, &self.argument(depth)?),
            "binom" | "dbinom" | "tbinom" => {
                let both = frac("noBar", &self.argument(depth)?, &self.argument(depth)?);
                brackets(&both, "(", ")")
            }
            "sqrt" => root(&self.degree(depth)?, &self.argument(depth)?),
            "cbrt" => root(&self.run("3", ""), &self.argument(depth)?),
            "begin" => {
                let name = self.group()?;
                self.table(depth, name.trim_end_matches('*'), true)?
            }
            "matrix" | "smallmatrix" | "array" | "pmatrix" | "bmatrix" | "Bmatrix" | "vmatrix"
            | "Vmatrix" | "cases" | "aligned" | "eqarray" => self.table(depth, command, false)?,
            "left" => self.between(depth)?,
            "overline" | "underline" => {
                let place = if command == "overline" { "top" } else { "bot" };
                let body = self.argument(depth)?;
                format!(
                    r#"<m:bar><m:barPr><m:pos m:val="{place}"/></m:barPr><m:e>{body}</m:e></m:bar>"#
                )
            }
            "overbrace" => {
                let body = self.argument(depth)?;
                return Ok(Term::Built(group_sign("⏞", true, &body), true));
            }
            "underbrace" => {
                let body = self.argument(depth)?;
                return Ok(Term::Built(group_sign("⏟", false, &body), true));
            }
            "overrightarrow" => group_sign("→", true, &self.argument(depth)?),
            "overleftarrow" => group_sign("←", true, &self.argument(depth)?),
            "overset" | "stackrel" => {
                let above = self.argument(depth)?;
                below_and_above(self.argument(depth)?, "", &above)
            }
            "underset" => {
                let below = self.argument(depth)?;
                below_and_above(self.argument(depth)?, &below, "")
            }
            "pre" => {
                let (sub, sup) = (self.argument(depth)?, self.argument(depth)?);
                let body = self.argument(depth)?;
                format!(
                    "<m:sPre><m:sub>{sub}</m:sub><m:sup>{sup}</m:sup><m:e>{body}</m:e></m:sPre>"
                )
            }
            "boxed" => format!(
                "<m:borderBox><m:e>{}</m:e></m:borderBox>",
                self.argument(depth)?
            ),
            "text" | "mbox" | "mathrm" | "mathbf" => {
                let look = match command {
                    "mathrm" => UPRIGHT,
                    "mathbf" => BOLD,
                    _ => WORDS,
                };
                let words = unescaped(self.group()?);
                self.run(&words, look)
            }
            "mathbb" => {
                let sign = names::doubled(self.group()?.trim()).ok_or(BAD)?;
                self.run(sign, "")
            }
            "operatorname" => return Ok(Term::Function(self.group()?.trim())),
            name if named(name) => return Ok(Term::Function(name)),
            _ => return Err(BAD),
        };
        Ok(Term::Built(built, false))
    }
    fn term(&mut self, depth: usize) -> Result<Term<'a>> {
        let raw = self.rest;
        let ch = self.bump()?;
        if ch == '\\' {
            return self.command(depth);
        }
        if ch.is_alphanumeric() {
            while self.rest.starts_with(char::is_alphanumeric) {
                self.bump()?;
            }
        }
        let token = &raw[..raw.len() - self.rest.len()];
        Ok(match token {
            "}" | ")" | "]" | "_" | "^" | "/" | "&" | "@" => return Err(BAD),
            "{" => Term::Built(self.closed(depth, '}')?, false),
            "(" => Term::Built(brackets(&self.closed(depth, ')')?, "(", ")"), false),
            "[" => Term::Built(brackets(&self.closed(depth, ']')?, "[", "]"), false),
            "√" => {
                let degree = self.degree(depth)?;
                Term::Built(root(&degree, &self.argument(depth)?), false)
            }
            "■" => Term::Built(self.table(depth, "matrix", false)?, false),
            "█" => Term::Built(self.table(depth, "eqarray", false)?, false),
            _ if large(token) => Term::Large(token),
            _ if function(token) => Term::Function(token),
            _ => Term::Text(token),
        })
    }
    fn atom(&mut self, depth: usize, with_scripts: bool) -> Result<String> {
        self.skip();
        self.nodes += 1;
        if depth > 20 || self.nodes > 450 {
            return Err(BAD);
        }
        let mut sign = None;
        let mut applied = false;
        let (base, outside) = match self.term(depth)? {
            Term::Nothing => return Ok(String::new()),
            Term::Text(text) => (self.run(text, ""), false),
            Term::Function(name) => {
                applied = true;
                (self.run(name, UPRIGHT), limit(name))
            }
            Term::Large(text) => {
                sign = Some(text);
                (String::new(), false)
            }
            Term::Built(built, outside) => (built, outside),
        };
        let (mut sub, mut sup) = (String::new(), String::new());
        let mut place = "";
        if with_scripts {
            if sign.is_some() {
                if self.word("limits") {
                    place = r#"<m:limLoc m:val="undOvr"/>"#;
                } else if self.word("nolimits") {
                    place = r#"<m:limLoc m:val="subSup"/>"#;
                }
            }
            let mut primes = String::new();
            while self.take("'") {
                primes.push('′');
            }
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
            if !primes.is_empty() {
                sup.insert_str(0, &self.run(&primes, ""));
            }
        }
        if sign.is_none() && !applied {
            return Ok(if outside {
                below_and_above(base, &sub, &sup)
            } else {
                scripts(base, sub, sup)
            });
        }
        self.skip();
        self.take("▒");
        self.skip();
        let ends = ['+', '-', '=', ')', ']', '}', '&', '@', '/'];
        let body = if self.rest.is_empty() || self.rest.starts_with(ends) || self.closes() {
            String::new()
        } else {
            self.atom(depth + 1, true)?
        };
        if let Some(sign) = sign {
            return Ok(format!(
                r#"<m:nary><m:naryPr><m:chr m:val="{sign}"/>{place}<m:subHide m:val="{}"/><m:supHide m:val="{}"/></m:naryPr><m:sub>{sub}</m:sub><m:sup>{sup}</m:sup><m:e>{body}</m:e></m:nary>"#,
                u8::from(sub.is_empty()),
                u8::from(sup.is_empty())
            ));
        }
        let name = if outside {
            below_and_above(base, &sub, &sup)
        } else {
            scripts(base, sub, sup)
        };
        Ok(format!(
            "<m:func><m:fName>{name}</m:fName><m:e>{body}</m:e></m:func>"
        ))
    }
}

pub fn equation_xml(input: &str, rtl: bool, display: bool) -> Result<String> {
    if input.len() > 4096 || input.trim().is_empty() {
        return Err(BAD);
    }
    let mut input = input.trim();
    if input.len() > 1 && input.starts_with('$') && input.ends_with('$') {
        input = input.trim_matches('$');
    }
    let mut parser = Parser {
        rest: input,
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
    if !parser.rest.is_empty() || body.is_empty() || result.len() > 32768 {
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
/// Text as it is typed, so that no sign in it is taken for a command.
fn typed(text: &str, aligned: bool) -> String {
    let count = |c| text.matches::<char>(c).count();
    let round = count('(') == count(')');
    let square = count('[') == count(']');
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\\' => {
                out.push_str("\\backslash ");
                continue;
            }
            '&' if aligned => {}
            '{' | '}' | '_' | '^' | '&' | '@' | '/' | '$' => out.push('\\'),
            '(' | ')' if !round => out.push('\\'),
            '[' | ']' if !square => out.push('\\'),
            _ => {}
        }
        out.push(c);
    }
    out
}
fn grouped(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if matches!(c, '\\' | '{' | '}') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}
/// The parts of an element, without its properties.
fn parts<'a>(n: Node<'a>) -> impl Iterator<Item = Node<'a>> {
    n.children()
        .filter(|c| c.is_element() && !name(*c).ends_with("Pr"))
}
/// The one thing that is in a part.
fn alone<'a>(part: Option<Node<'a>>) -> Option<Node<'a>> {
    let mut all = parts(part?);
    let first = all.next();
    first.filter(|_| all.next().is_none())
}
fn words(n: Node<'_>) -> String {
    let texts = n.descendants().filter(|t| name(*t) == "t");
    texts.filter_map(|t| t.text()).collect()
}
fn value(n: Node<'_>, key: &str, default: &str) -> String {
    n.children()
        .filter(|p| name(*p).ends_with("Pr"))
        .find_map(|p| find(p, key))
        .map_or_else(|| default.to_owned(), |p| attribute(p, "val").to_owned())
}
/// It is in the name of a function, not in what that name is used on.
fn in_name(n: Node<'_>) -> bool {
    n.ancestors()
        .find(|a| matches!(name(*a), "fName" | "lim" | "sub" | "sup" | "deg"))
        .is_some_and(|part| name(part) == "fName")
}
/// Scripts of this go below and above it.
fn takes_limits(n: Node<'_>) -> bool {
    match name(n) {
        "groupChr" => matches!(value(n, "chr", "⏟").as_str(), "⏞" | "⏟"),
        "limLow" | "limUpp" => alone(find(n, "e")).is_some_and(takes_limits),
        // Only a name takes them: the same letters as plain text do not.
        "r" => in_name(n) && limit(&words(n)),
        _ => false,
    }
}
fn delimiter(sign: &str) -> String {
    match sign {
        "" => ".".into(),
        "{" | "}" => format!("\\{sign}"),
        "‖" => "\\|".into(),
        _ => sign.into(),
    }
}
fn linear_run(n: Node<'_>) -> String {
    let text = words(n);
    let looks = n
        .children()
        .find(|c| name(*c) == "rPr" && c.tag_name().namespace() == n.tag_name().namespace());
    let look = |key| looks.and_then(|p| find(p, key));
    // A name before what it is a function of.
    if in_name(n) {
        return match text.as_str() {
            t if named(t) => format!("\\{t}"),
            t if function(t) => t.to_owned(),
            t => format!("\\operatorname{{{t}}}"),
        };
    }
    if look("nor").is_some() {
        return format!("\\text{{{}}}", grouped(&text));
    }
    let letters = text.contains(char::is_alphabetic);
    match look("sty").map_or("", |s| attribute(s, "val")) {
        "p" if letters => format!("\\mathrm{{{}}}", grouped(&text)),
        "b" if letters => format!("\\mathbf{{{}}}", grouped(&text)),
        _ => typed(&text, n.ancestors().any(|a| name(a) == "eqArr")),
    }
}
/// What a script belongs to. It has braces around it unless a script after it
/// is read as one of all of it: `{a+b}^2` is not `a+b^2`.
fn base(n: Node<'_>) -> String {
    let text = linear(n);
    let mut parser = Parser {
        rest: text.trim_end(),
        rtl: false,
        nodes: 0,
    };
    let whole = match parser.term(0) {
        Ok(Term::Text(_) | Term::Built(_, false)) => true,
        Ok(Term::Function(_)) => in_name(n),
        _ => false,
    };
    if whole && parser.rest.is_empty() {
        text
    } else {
        format!("{{{text}}}")
    }
}
/// Parts one after the other. Letters of two parts would be read as one word,
/// so a space keeps them apart.
fn joined<'a>(all: impl Iterator<Item = Node<'a>>) -> String {
    let mut out = String::new();
    for part in all {
        let next = linear(part);
        if out.ends_with(char::is_alphanumeric) && next.starts_with(char::is_alphanumeric) {
            out.push(' ');
        }
        out.push_str(&next);
    }
    out
}
pub(crate) fn linear(n: Node<'_>) -> String {
    let child = |key| find(n, key).map(linear).unwrap_or_default();
    let prop = |key, default: &str| value(n, key, default);
    let all = || joined(parts(n));
    match name(n) {
        "r" => linear_run(n),
        "t" => typed(n.text().unwrap_or_default(), false),
        "f" => match prop("type", "bar").as_str() {
            "noBar" => format!("{{{}}}¦{{{}}}", child("num"), child("den")),
            "lin" => format!("{{{}}}∕{{{}}}", child("num"), child("den")),
            "skw" => format!("\\sfrac{{{}}}{{{}}}", child("num"), child("den")),
            _ => format!("\\frac{{{}}}{{{}}}", child("num"), child("den")),
        },
        "rad" => {
            let d = child("deg");
            let d = if d.is_empty() { d } else { format!("[{d}]") };
            format!("\\sqrt{d}{{{}}}", child("e"))
        }
        "acc" => {
            let mark = prop("chr", "\u{302}");
            let known = ACCENTS.iter().find(|(_, sign)| *sign == mark);
            known.map_or_else(
                || child("e"),
                |(command, _)| format!("\\{command}{{{}}}", child("e")),
            )
        }
        "bar" if prop("pos", "bot") == "top" => format!("\\overline{{{}}}", child("e")),
        "bar" => format!("\\underline{{{}}}", child("e")),
        "groupChr" => {
            let command = match prop("chr", "⏟").as_str() {
                "⏞" => "overbrace",
                "⏟" => "underbrace",
                "→" => "overrightarrow",
                "←" => "overleftarrow",
                _ => return child("e"),
            };
            format!("\\{command}{{{}}}", child("e"))
        }
        "limLow" | "limUpp" => {
            let below = name(n) == "limLow";
            let note = child("lim");
            if alone(find(n, "e")).is_some_and(takes_limits) {
                let op = if below { '_' } else { '^' };
                return format!("{}{op}{{{note}}}", child("e"));
            }
            let command = if below { "underset" } else { "overset" };
            format!("\\{command}{{{note}}}{{{}}}", child("e"))
        }
        "d" => {
            let (open, close) = (prop("begChr", "("), prop("endChr", ")"));
            let bodies: Vec<_> = parts(n).filter(|p| name(*p) == "e").collect();
            let only = bodies.first().filter(|_| bodies.len() == 1);
            let only = alone(only.copied());
            match (open.as_str(), close.as_str(), only) {
                ("(", ")", Some(f)) if name(f) == "f" && value(f, "type", "") == "noBar" => {
                    let part = |key| find(f, key).map(linear).unwrap_or_default();
                    return format!("\\binom{{{}}}{{{}}}", part("num"), part("den"));
                }
                ("{", "", Some(m)) if name(m) == "m" => {
                    return linear(m).replacen('■', "\\cases", 1);
                }
                _ => {}
            }
            if bodies.len() == 1
                && matches!((open.as_str(), close.as_str()), ("(", ")") | ("[", "]"))
            {
                return format!("{open}{}{close}", all());
            }
            let sign = delimiter(&prop("sepChr", "|"));
            let inside: Vec<String> = bodies.into_iter().map(linear).collect();
            format!(
                "\\left{} {} \\right{}",
                delimiter(&open),
                inside.join(&format!(" \\middle{sign} ")),
                delimiter(&close)
            )
        }
        "sPre" => format!(
            "\\pre{{{}}}{{{}}}{{{}}}",
            child("sub"),
            child("sup"),
            child("e")
        ),
        "borderBox" => format!("\\boxed{{{}}}", child("e")),
        "sSub" | "sSup" | "sSubSup" | "nary" => {
            let sums = name(n) == "nary";
            let mut s = if sums {
                prop("chr", "∫")
            } else {
                find(n, "e").map_or_else(|| "{}".into(), base)
            };
            if sums {
                let inner = "∫∬∭∮".contains(s.as_str());
                match (prop("limLoc", "").as_str(), inner) {
                    ("undOvr", true) => s.push_str("\\limits"),
                    ("subSup", false) => s.push_str("\\nolimits"),
                    _ => {}
                }
            }
            for (key, op) in [("sub", "_"), ("sup", "^")] {
                let arg = child(key);
                if !arg.is_empty() {
                    write!(s, "{op}{{{arg}}}").unwrap();
                }
            }
            if sums {
                write!(s, " {{{}}}", child("e")).unwrap();
            }
            s
        }
        "m" | "eqArr" => {
            let row = if name(n) == "m" { "mr" } else { "e" };
            let rows = n.children().filter(|r| name(*r) == row).map(linear);
            let sign = if name(n) == "m" { '■' } else { '█' };
            format!("{sign}({})", rows.collect::<Vec<_>>().join("@"))
        }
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
        let parts = omml.matches("<m:e>").count();
        self.research(|pkg| pkg.inline(pos, omml, true))?;
        // The macro has a function of its own with the name `display`.
        let apart = display;
        tracing::info!(parts, rtl, apart, "wrote an equation");
        Ok(())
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
