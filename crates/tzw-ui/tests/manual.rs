// SPDX-License-Identifier: GPL-3.0-or-later

//! The committed manuals have a place for every help topic, and the German
//! and the English manual have the same structure.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::PathBuf;

use tzw_core::app::HelpTopic;
use tzw_ui::manual::{self, Language};

const PDF: &[u8] = include_bytes!("../../../docs/handbuch/TZreeWin-Handbuch.pdf");
const PDF_EN: &[u8] = include_bytes!("../../../docs/handbuch/TZreeWin-Manual.pdf");
const SOURCE: &str = include_str!("../../../docs/handbuch/TZreeWin-Handbuch.fodt");
const SOURCE_EN: &str = include_str!("../../../docs/handbuch/TZreeWin-Manual.fodt");

fn missing_topics(pdf: &[u8]) -> Vec<&'static str> {
    HelpTopic::ALL
        .iter()
        .map(|topic| topic.anchor())
        .filter(|anchor| {
            // The `[` ends the name: `ctx-dir` is not `ctx-dir-rename`.
            let destination = format!("/{anchor}[");
            !pdf.windows(destination.len())
                .any(|bytes| bytes == destination.as_bytes())
        })
        .collect()
}

#[test]
fn every_help_topic_has_a_destination_in_the_pdf() {
    let missing = missing_topics(PDF);
    assert!(
        missing.is_empty(),
        "no destination in the manual (packaging/handbuch.sh run?): {missing:?}"
    );
}

#[test]
fn every_help_topic_has_a_destination_in_the_english_pdf() {
    let missing = missing_topics(PDF_EN);
    assert!(
        missing.is_empty(),
        "no destination in the English manual (packaging/handbuch.sh run?): {missing:?}"
    );
}

/// The document language of the catalog, not that of the text spans.
fn catalog_language(pdf: &[u8]) -> Option<&[u8]> {
    let after = |bytes: &'static [u8], rest: &[u8]| {
        rest.windows(bytes.len())
            .position(|window| window == bytes)
            .map(|at| at + bytes.len())
    };
    let catalog = &pdf[after(b"/Type/Catalog", pdf)?..];
    let language = &catalog[after(b"/Lang(", catalog)?..];
    language.split(|&b| b == b')').next()
}

#[test]
fn each_pdf_declares_its_language() {
    assert_eq!(catalog_language(PDF), Some(&b"de-DE"[..]));
    assert_eq!(catalog_language(PDF_EN), Some(&b"en-GB"[..]));
}

/// The named destinations `/ctx-…[` of a PDF.
fn pdf_anchors(pdf: &[u8]) -> BTreeSet<String> {
    let mut anchors = BTreeSet::new();
    let mut rest = pdf;
    while let Some(at) = rest.windows(5).position(|bytes| bytes == b"/ctx-") {
        let name = &rest[at + 1..];
        let end = name
            .iter()
            .position(|&b| !(b.is_ascii_alphanumeric() || b == b'-'))
            .unwrap_or(name.len());
        if name.get(end) == Some(&b'[') {
            anchors.insert(String::from_utf8_lossy(&name[..end]).into_owned());
        }
        rest = &name[end..];
    }
    anchors
}

#[test]
fn both_pdfs_have_the_same_anchors() {
    let german = pdf_anchors(PDF);
    let english = pdf_anchors(PDF_EN);
    assert!(!german.is_empty());
    assert_eq!(
        german, english,
        "the two manuals have different ctx- destinations"
    );
}

/// The values of `attribute="…"` in every tag that begins with `tag`, in order.
fn attributes<'a>(source: &'a str, tag: &str, attribute: &str) -> Vec<&'a str> {
    let key = format!("{attribute}=\"");
    source
        .split(tag)
        .skip(1)
        .map(|after| {
            let tag_text = &after[..after.find('>').expect("unclosed tag")];
            let value = &tag_text[tag_text.find(&key).map_or(0, |at| at + key.len())..];
            &value[..value.find('"').unwrap_or(0)]
        })
        .collect()
}

#[test]
fn both_sources_have_the_same_headings() {
    let german = attributes(SOURCE, "<text:h ", "text:outline-level");
    let english = attributes(SOURCE_EN, "<text:h ", "text:outline-level");
    assert_eq!(german.len(), 76);
    assert_eq!(german, english, "heading levels differ");
}

#[test]
fn both_sources_have_the_same_bookmarks() {
    let german = attributes(SOURCE, "<text:bookmark ", "text:name");
    let english = attributes(SOURCE_EN, "<text:bookmark ", "text:name");
    assert!(german.iter().any(|name| name.starts_with("ctx-")));
    assert_eq!(german, english, "bookmarks differ");
}

/// The number of rows of every table, in order.
fn table_rows(source: &str) -> Vec<usize> {
    source
        .split("<table:table ")
        .skip(1)
        .map(|table| {
            let table = &table[..table.find("</table:table>").expect("unclosed table")];
            table.matches("<table:table-row ").count() + table.matches("<table:table-row>").count()
        })
        .collect()
}

#[test]
fn both_sources_have_the_same_tables() {
    let german = table_rows(SOURCE);
    let english = table_rows(SOURCE_EN);
    assert!(!german.is_empty());
    assert_eq!(german, english, "tables or their rows differ");
}

fn choose(config: Option<Language>, env: [Option<&str>; 3]) -> Language {
    let [lc_all, lc_messages, lang] = env.map(|v| v.map(OsString::from));
    manual::language(config, lc_all, lc_messages, lang)
}

#[test]
fn the_configuration_wins_over_the_locale() {
    use Language::{English, German};
    let de = Some("de_DE.UTF-8");
    let en = Some("en_US.UTF-8");
    assert_eq!(choose(Some(English), [de, de, de]), English);
    assert_eq!(choose(Some(German), [en, en, en]), German);
}

#[test]
fn the_first_non_empty_locale_variable_decides() {
    use Language::{English, German};
    let de = Some("de_AT.UTF-8");
    let en = Some("en_US.UTF-8");
    for (env, want) in [
        ([de, en, en], German),
        ([en, de, de], English),
        ([Some(""), de, en], German),
        ([None, en, de], English),
        ([Some(""), Some(""), de], German),
        ([None, None, Some("de")], German),
        ([None, None, Some("fr_FR.UTF-8")], English),
        ([Some("C"), de, de], English),
        ([None, None, Some("POSIX")], English),
        ([None, None, None], English),
        ([Some(""), Some(""), Some("")], English),
    ] {
        assert_eq!(choose(None, env), want, "{env:?}");
    }
}

#[test]
fn each_language_has_its_own_cache_file_and_content() {
    let dir = manual::cache_dir(None, Some(OsString::from("/h"))).unwrap();
    assert_eq!(dir, PathBuf::from("/h/.cache/tzreewin"));
    assert_eq!(Language::German.file_name(), "TZreeWin-Handbuch.pdf");
    assert_eq!(Language::English.file_name(), "TZreeWin-Manual.pdf");
    let t = tempfile::tempdir().unwrap();
    // A stale file of the same name is replaced.
    let file = t.path().join("sub/manual.pdf");
    for (language, pdf) in [(Language::German, PDF), (Language::English, PDF_EN)] {
        manual::put(&file, language).unwrap();
        assert!(std::fs::read(&file).unwrap() == pdf, "{language:?}");
    }
}
