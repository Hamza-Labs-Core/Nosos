// SPDX-License-Identifier: MPL-2.0
//! The linear form of equations: what it writes into a Word file, and that a
//! file gives back a form that writes the same again.
use nosos_core::{
    edit::{DocPos, EditSession},
    scholar::{equation_preview, equation_xml},
    write::write_docx,
};
use std::io::{Cursor, Read};

fn main_part(edit: &EditSession) -> String {
    let bytes = write_docx(edit.document()).unwrap();
    let mut zip = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut text = String::new();
    zip.by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    text
}
/// The equation as a file has it, without the names of its namespaces.
fn shape(formula: &str) -> String {
    let xml = equation_xml(formula, false, false).unwrap_or_else(|e| panic!("{formula}: {e}"));
    let start = xml.find('>').unwrap() + 1;
    // Signs beside each other may be in one run or in more.
    xml[start..]
        .trim_end_matches("</m:oMath>")
        .replace("</m:t></m:r><m:r><m:t>", "")
}

const ALL: [&str; 44] = [
    r"\begin{pmatrix}a&b\\c&d\end{pmatrix}",
    r"\begin{bmatrix}1&0&0\\0&1&0\end{bmatrix}",
    r"\begin{vmatrix}a&b\\c&d\end{vmatrix}",
    r"\pmatrix(a&b@c&d)",
    "■(1&2@3&4)",
    r"\begin{cases}x&x≥0\\-x&x<0\end{cases}",
    r"\cases(1&x=0@0&x≠0)",
    r"\begin{aligned}a&=b\\c&=d\end{aligned}",
    r"\sqrt[3]{x+1}",
    r"\sqrt[n]{\frac{a}{b}}",
    r"\cbrt{x}",
    "√(x)",
    r"\lim_{x\to 0}\frac{\sin x}{x}",
    r"\max_{i}a_i",
    r"\operatorname{rank}(A)",
    r"\int_0^\infty e^{-x}dx",
    r"\int\limits_a^b f",
    r"\iint_D x",
    r"\oint x",
    r"\sum_{i=1}^{n}i^2",
    r"\sum\nolimits_{i}a_i",
    r"\prod_{k=1}^{n}k",
    r"\bigcup_{i}A_i",
    r"\hat{x}+\bar{y}+\vec{v}+\tilde{z}+\dot{x}+\ddot{x}",
    r"\overline{AB}\underline{CD}",
    r"\overbrace{a+b}^{n}",
    r"\underbrace{a+b}_{m}",
    r"\overrightarrow{AB}",
    r"\left(\frac{a}{b}\right)",
    r"\left[x\right]",
    r"\left|x\right|",
    r"\left\{x\middle|x>0\right\}",
    r"\left\lfloor x\right\rfloor",
    r"\left.\frac{a}{b}\right|",
    r"\binom{n}{k}",
    r"\sfrac{a}{b}",
    "a∕b",
    r"\alpha\beta\Gamma\Omega\pm\times\le\ne\in\mathbb{R}",
    r"\text{for all }x",
    r"\mathrm{d}x",
    r"\mathbf{F}",
    r"f'(x)",
    r"\overset{a}{b}\underset{a}{b}",
    r"\pre{1}{2}{X}\boxed{y}",
];

#[test]
fn every_form_goes_into_a_file_and_comes_back() {
    let mut edit = EditSession::new_blank(false);
    for formula in ALL {
        let wrote = shape(formula);
        edit.set_equation(DocPos::default(), formula, false, false)
            .unwrap();
        let again = EditSession::open(&write_docx(edit.document()).unwrap()).unwrap();
        let (linear, rtl, display) = again.equation_at(DocPos::default()).unwrap();
        assert_eq!((rtl, display), (false, false));
        assert_eq!(shape(&linear), wrote, "{formula} came back as {linear}");
        // The picture of it has a size, and it is said in both languages.
        let page = equation_preview(formula, false).unwrap();
        assert!(!page.items.is_empty(), "{formula}");
        assert!(equation_preview(formula, true).is_ok(), "{formula}");
    }
}

/// The equation as it stands in the main part.
fn written(edit: &EditSession) -> String {
    let main = main_part(edit);
    let start = main.find("<m:oMath").unwrap();
    let end = main.rfind("</m:oMath>").unwrap();
    main[start..end].to_owned()
}

#[test]
fn what_a_script_belongs_to_is_the_same_after_opening_again() {
    for formula in [
        r"{a+b}^{2}",
        r"{a+b}_{i}",
        r"{a+b}_{i}^{2}",
        r"{x^2}^3",
        r"{x_1}^2",
        r"a{b}^2",
        r"a b^2",
        r"{a∕b}^2",
        r"{-1}^n",
        r"{\sin x}^2",
        r"{\sum x}^2",
        r"(a+b)^2",
        r"\left|x\right|^2",
        r"\underset{n}{\text{max}}",
        r"{\overbrace{a}}_{b}",
        r"\overbrace{a}^{b}",
        r"x^{a+b}",
        r"x^{y^2}",
        r"\frac{{a+b}^2}{{c+d}_i}",
        r"\sum_{i=1}^{n}{a+b}",
        r"\$x\$",
    ] {
        for rtl in [false, true] {
            let mut edit = EditSession::new_blank(rtl);
            edit.set_equation(DocPos::default(), formula, rtl, false)
                .unwrap_or_else(|e| panic!("{formula}: {e}"));
            let first = written(&edit);
            let mut again = EditSession::open(&write_docx(edit.document()).unwrap()).unwrap();
            let (linear, own, display) = again.equation_at(DocPos::default()).unwrap();
            assert_eq!((own, display), (rtl, false), "{formula}");
            assert_eq!(
                equation_xml(&linear, rtl, false),
                equation_xml(formula, rtl, false),
                "{formula} came back as {linear}"
            );
            // The dialog writes what it shows, also when nothing was changed.
            again
                .set_equation(DocPos::default(), &linear, rtl, false)
                .unwrap();
            assert_eq!(written(&again), first, "{formula} came back as {linear}");
        }
    }
    // They are two equations.
    assert_ne!(shape("{a+b}^{2}"), shape("a+b^{2}"));
}

#[test]
fn forms_have_the_elements_that_word_knows() {
    let forms: [(&str, &[&str]); 13] = [
        (
            r"\begin{pmatrix}a&b\\c&d\end{pmatrix}",
            &["<m:d>", r#"m:val="(""#, "<m:m>", "<m:mr><m:e>"],
        ),
        (
            r"\begin{cases}a\\b\end{cases}",
            &[r#"<m:endChr m:val=""/>"#],
        ),
        (r"\sqrt[3]{x}", &["<m:rad><m:deg><m:r>"]),
        (r"\sqrt{x}", &[r#"<m:degHide m:val="1"/>"#]),
        (r"\lim_{n}x", &["<m:func><m:fName><m:limLow>"]),
        (
            r"\int_0^1 x",
            &[
                r#"<m:chr m:val="∫"/>"#,
                "<m:sub><m:r>",
                "<m:sup><m:r>",
                "<m:e><m:r>",
            ],
        ),
        (r"\int\limits_0^1 x", &[r#"<m:limLoc m:val="undOvr"/>"#]),
        (r"\hat{x}", &["<m:acc>", "\u{302}"]),
        (
            r"\overline{x}",
            &[r#"<m:bar><m:barPr><m:pos m:val="top"/>"#],
        ),
        (r"\binom{n}{k}", &[r#"<m:type m:val="noBar"/>"#]),
        (
            r"\left\langle x\right\rangle",
            &[r#"m:val="⟨""#, r#"m:val="⟩""#],
        ),
        (r"\text{a b}", &["<m:nor/>", ">a b</m:t>"]),
        ("جا(س)", &["<m:func>", "<w:rtl/>"]),
    ];
    for (formula, parts) in forms {
        let xml = equation_xml(formula, false, false).unwrap();
        for part in parts {
            assert!(xml.contains(part), "{part} is not in {xml}");
        }
    }
}

#[test]
fn what_is_not_an_equation_is_refused() {
    for formula in [
        "",
        r"\frac{a}",
        r"\sqrt[3",
        r"\left(x",
        r"\begin{matrix}a\end{pmatrix}",
        r"\begin{matrix}a",
        "■(a&b@c)",
        r"\nosuchcommand",
        "x^",
        "a}",
    ] {
        assert!(equation_xml(formula, false, false).is_err(), "{formula}");
    }
    // Deep, long and wide ones end soon too.
    let started = std::time::Instant::now();
    for formula in [
        "{".repeat(4000),
        r"\sqrt".repeat(800),
        "a+".repeat(2000),
        format!("■({})", "&".repeat(3000)),
        "(".repeat(2000) + &")".repeat(2000),
    ] {
        assert!(equation_xml(&formula, false, false).is_err());
    }
    assert!(started.elapsed().as_secs() < 10);
}

#[test]
fn an_equation_is_one_step_and_goes_back_into_its_place() {
    for rtl in [false, true] {
        let mut edit = EditSession::new_blank(rtl);
        edit.insert_text(DocPos::default(), "ab", None, false)
            .unwrap();
        let at = DocPos::new(0, 1);
        edit.set_equation(at, r"\binom{n}{k}", rtl, true).unwrap();
        assert_eq!(edit.paragraph_text(0).unwrap(), "a\u{fffc}b");
        let (formula, own, display) = edit.equation_at(at).unwrap();
        assert_eq!(
            (formula.as_str(), own, display),
            (r"\binom{n}{k}", rtl, true)
        );
        edit.set_equation(at, r"\hat{x}", rtl, false).unwrap();
        let main = main_part(&edit);
        assert!(main.contains("<m:acc>") && !main.contains("noBar"));
        assert!(edit.undo());
        assert!(main_part(&edit).contains("noBar"));
        assert!(edit.undo());
        assert_eq!(edit.paragraph_text(0).unwrap(), "ab");
        assert!(edit.redo());
        assert!(main_part(&edit).contains("noBar"));
        if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
            std::fs::create_dir_all(&folder).unwrap();
            let path = std::path::Path::new(&folder).join(format!("equation-{rtl}.docx"));
            std::fs::write(path, write_docx(edit.document()).unwrap()).unwrap();
        }
    }
}
