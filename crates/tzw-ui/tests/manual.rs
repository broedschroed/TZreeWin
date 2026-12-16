// SPDX-License-Identifier: GPL-3.0-or-later

//! The committed manual has a place for every help topic.

use tzw_core::app::HelpTopic;

const PDF: &[u8] = include_bytes!("../../../docs/handbuch/TZreeWin-Handbuch.pdf");

#[test]
fn every_help_topic_has_a_destination_in_the_pdf() {
    let missing: Vec<&str> = HelpTopic::ALL
        .iter()
        .map(|topic| topic.anchor())
        .filter(|anchor| {
            // The `[` ends the name: `ctx-dir` is not `ctx-dir-rename`.
            let destination = format!("/{anchor}[");
            !PDF.windows(destination.len())
                .any(|bytes| bytes == destination.as_bytes())
        })
        .collect();
    assert!(
        missing.is_empty(),
        "no destination in the manual (packaging/handbuch.sh run?): {missing:?}"
    );
}
