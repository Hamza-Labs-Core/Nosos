// SPDX-License-Identifier: MPL-2.0
//! The word lists, by words that are right and words that are not.
use nosos_spell::{words, Language, Tags};
use std::time::Instant;

fn all(language: Language, right: &str, wrong: &str) {
    let missed: Vec<_> = right
        .split_whitespace()
        .filter(|w| !language.knows(w))
        .collect();
    assert!(missed.is_empty(), "not known: {missed:?}");
    let passed: Vec<_> = wrong
        .split_whitespace()
        .filter(|w| language.knows(w))
        .collect();
    assert!(passed.is_empty(), "taken for right: {passed:?}");
}

#[test]
fn english_words_and_their_forms() {
    all(
        Language::American,
        "the The THE Paris PARIS created creations creating recreate unhappily mill's mill’s \
         color organize center I'm don't didn’t happiness quickly families",
        "teh colour organise centre recieve hapiness paris familys createing dont unhapily",
    );
    all(
        Language::British,
        "colour organise organize centre travelled",
        "color center recieve traveledd",
    );
    all(
        Language::English,
        "colour color centre center",
        "recieve colorr",
    );
}

#[test]
fn arabic_words_and_their_forms() {
    all(
        Language::Arabic,
        "كتاب الكتاب والكتاب بالكتاب للكتاب كتابه كتابها كتابنا وكتابهم يكتب يكتبون كتبت سيكتب \
         المدرسة مدرسة ومدرسته التقرير تقرير الشركة إلى على هذه التي الذي أن إن في من كِتَابٌ \
         مســـاء السلام عليكم",
        "الكتااب اللغه المدرصة مدرسسة إلا\u{649}ى التقرررير",
    );
}

#[test]
fn the_word_that_was_meant_comes_first() {
    for (language, typed, meant) in [
        (Language::American, "teh", "the"),
        (Language::American, "Teh", "The"),
        (Language::American, "recieve", "receive"),
        (Language::American, "seperate", "separate"),
        (Language::American, "paris", "Paris"),
        (Language::American, "definately", "definitely"),
        (Language::American, "colour", "color"),
        (Language::British, "color", "colour"),
        (Language::Arabic, "التقريير", "التقرير"),
        (Language::Arabic, "اللغه", "اللغة"),
        (Language::Arabic, "المدرصة", "المدرسة"),
    ] {
        let words = language.suggest(typed, 6);
        assert!(words.len() <= 6);
        assert!(
            words.iter().take(3).any(|w| w == meant),
            "{typed}: {words:?}"
        );
        assert!(words.iter().all(|w| language.knows(w) || w.contains(' ')));
    }
}

#[test]
fn text_is_checked_in_its_own_language() {
    let tags = |latin, complex| Tags { latin, complex };
    let of = Language::of;
    assert_eq!(of("word", tags(None, None)), Some(Language::English));
    assert_eq!(
        of("word", tags(Some("en-US"), None)),
        Some(Language::American)
    );
    assert_eq!(
        of("word", tags(Some("EN-gb"), None)),
        Some(Language::British)
    );
    assert_eq!(
        of("word", tags(Some("en-AU"), None)),
        Some(Language::English)
    );
    assert_eq!(of("mot", tags(Some("fr-FR"), None)), None);
    assert_eq!(
        of("كلمة", tags(Some("fr-FR"), Some("ar-SA"))),
        Some(Language::Arabic)
    );
    assert_eq!(of("لفظ", tags(None, Some("ur-PK"))), None);
    assert_eq!(of("слово", tags(None, None)), None);
    assert_eq!(of("12", tags(None, None)), None);
}

/// The lists are read in a moment, and a page is checked in a frame or two,
/// also on a slow computer.
#[test]
fn it_is_quick() {
    let start = Instant::now();
    Language::Arabic.load();
    Language::English.load();
    let loaded = start.elapsed();
    let page = "The looms were repaired and reopened in the northern workshops. \
                أعيد فتح الورشة الشمالية بعد إصلاح الأنوال القديمة في المدينة. "
        .repeat(40);
    let start = Instant::now();
    let count = words(&page)
        .filter_map(|w| Some(Language::of(w.text, Tags::default())?.knows(w.text)))
        .count();
    let checked = start.elapsed();
    let start = Instant::now();
    let none = Language::Arabic.suggest("ضصثقفغعهخ", 6);
    let suggested = start.elapsed();
    println!("loaded {loaded:?}, {count} words {checked:?}, {none:?} {suggested:?}");
    assert!(count > 700);
    assert!(loaded.as_secs() < 5, "{loaded:?}");
    assert!(checked.as_millis() < 1000, "{checked:?}");
    assert!(suggested.as_secs() < 3, "{suggested:?}");
}

#[test]
fn a_loaded_language_says_so() {
    // One after the other: English asks two lists.
    for language in [Language::English, Language::British, Language::Arabic] {
        language.load();
        assert!(language.is_loaded(), "{language:?}");
    }
}

/// Characters nobody sees, and letters in the shapes of old files.
#[test]
fn a_word_is_known_however_its_letters_are_stored() {
    all(
        Language::Arabic,
        "كتاب\u{200f} \u{200e}كتاب كت\u{200d}اب \u{fedb}\u{fe98}\u{fe8e}\u{fe8f} ا\u{654}ن",
        "",
    );
    all(
        Language::American,
        "co\u{ad}lor col\u{200c}or",
        "co\u{ad}lour",
    );
    let words = Language::Arabic.suggest("المد\u{200d}رصة", 5);
    assert!(words.iter().any(|w| w == "المدرسة"), "{words:?}");
}
