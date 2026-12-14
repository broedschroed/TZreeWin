// SPDX-License-Identifier: GPL-3.0-or-later

use std::fs;
use tzw_core::filter::Filter;
use tzw_core::tags::TagsOnly;
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};

fn today() -> tzw_core::filter::Date {
    tzw_core::filter::Date {
        y: 2026,
        m: 12,
        d: 12,
    }
}

/// root: a.txt(1) b.bin(10) c.txt(100); sub: d.txt(1000) e.bin(5)
fn sample() -> (tempfile::TempDir, Tree) {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("sub")).unwrap();
    fs::write(t.path().join("a.txt"), vec![0; 1]).unwrap();
    fs::write(t.path().join("b.bin"), vec![0; 10]).unwrap();
    fs::write(t.path().join("c.txt"), vec![0; 100]).unwrap();
    fs::write(t.path().join("sub/d.txt"), vec![0; 1000]).unwrap();
    fs::write(t.path().join("sub/e.bin"), vec![0; 5]).unwrap();
    let mut tree = Tree::new(t.path().to_path_buf());
    let root = tree.root();
    log_dir(
        &mut tree,
        root,
        true,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    (t, tree)
}

fn tags(tree: &Tree, d: tzw_core::tree::DirId) -> Vec<bool> {
    tree.files(d).iter().map(|f| f.tagged_on(0)).collect()
}

fn txt() -> Filter {
    Filter::parse("*.txt", today()).unwrap()
}

#[test]
fn set_tag_sets_and_clears() {
    let (_t, mut tree) = sample();
    let r = tree.root();
    tree.set_tag(r, 1, true);
    assert_eq!(tags(&tree, r), vec![false, true, false]);
    tree.set_tag(r, 1, false);
    assert_eq!(tags(&tree, r), vec![false, false, false]);
}

#[test]
fn tag_matching_in_dir_tags_only_matches() {
    let (_t, mut tree) = sample();
    let r = tree.root();
    assert_eq!(tree.tag_matching_in_dir(r, &txt(), true), 2);
    assert_eq!(tags(&tree, r), vec![true, false, true]);
    // already tagged: nothing changes
    assert_eq!(tree.tag_matching_in_dir(r, &txt(), true), 0);
    assert_eq!(tree.tag_matching_in_dir(r, &txt(), false), 2);
    assert_eq!(tags(&tree, r), vec![false, false, false]);
}

#[test]
fn tag_matching_all_spans_directories() {
    let (_t, mut tree) = sample();
    assert_eq!(tree.tag_matching_all(&txt(), true), 3);
    let r = tree.root();
    let sub = tree.children(r)[0];
    assert_eq!(tags(&tree, r), vec![true, false, true]);
    assert_eq!(tags(&tree, sub), vec![true, false]);
}

#[test]
fn tag_above_below() {
    let (_t, mut tree) = sample();
    let r = tree.root();
    assert_eq!(tree.tag_above_below(r, 1, true, true), 2);
    assert_eq!(tags(&tree, r), vec![true, true, false]);
    assert_eq!(tree.tag_above_below(r, 1, false, true), 1);
    assert_eq!(tags(&tree, r), vec![true, true, true]);
    assert_eq!(tree.tag_above_below(r, 1, false, false), 2);
    assert_eq!(tags(&tree, r), vec![true, false, false]);
}

#[test]
fn invert_tags() {
    let (_t, mut tree) = sample();
    let r = tree.root();
    tree.set_tag(r, 0, true);
    assert_eq!(tree.invert_tags_in_dir(r, &txt()), 2);
    assert_eq!(tags(&tree, r), vec![false, false, true]);
    let sub = tree.children(r)[0];
    assert_eq!(tree.invert_tags_all(&Filter::all()), 5);
    assert_eq!(tags(&tree, r), vec![true, true, false]);
    assert_eq!(tags(&tree, sub), vec![true, true]);
}

#[test]
fn tagged_count_counts_only_matching_tags() {
    let (_t, mut tree) = sample();
    tree.tag_matching_all(&Filter::all(), true);
    assert_eq!(tree.tagged_count(&txt()), (3, 1101));
    assert_eq!(tree.tagged_count(&Filter::all()), (5, 1116));
    tree.tag_matching_all(&Filter::all(), false);
    assert_eq!(tree.tagged_count(&Filter::all()), (0, 0));
}

#[test]
fn tags_only_decision_rules() {
    use TagsOnly::*;
    let d = Tree::tags_only_decision;
    // not in Tags-Only mode
    assert_eq!(d(5, 0, false), NoAction);
    assert_eq!(d(5, 5, false), NoAction);
    assert_eq!(d(5, 2, false), Enter);
    assert_eq!(d(0, 0, false), NoAction);
    // in Tags-Only mode
    assert_eq!(d(5, 2, true), ReduceToTagged);
    assert_eq!(d(5, 5, true), Exit);
    assert_eq!(d(5, 0, true), Exit);
}

#[test]
fn set_tag_ignores_out_of_range_index() {
    let (_t, mut tree) = sample();
    let r = tree.root();
    let len = tree.files(r).len();
    tree.set_tag(r, len, true);
    tree.set_tag(r, usize::MAX, true);
    assert_eq!(tags(&tree, r), vec![false, false, false]);
}

#[test]
fn tag_above_below_ignores_out_of_range_index() {
    let (_t, mut tree) = sample();
    let r = tree.root();
    let len = tree.files(r).len();
    for idx in [len, len + 5, usize::MAX] {
        for up in [true, false] {
            assert_eq!(tree.tag_above_below(r, idx, up, true), 0);
        }
    }
    assert_eq!(tags(&tree, r), vec![false, false, false]);
}

#[test]
fn tag_above_below_on_empty_dir() {
    let t = tempfile::tempdir().unwrap();
    let mut tree = Tree::new(t.path().to_path_buf());
    let r = tree.root();
    assert_eq!(tree.tag_above_below(r, 0, false, true), 0);
    assert_eq!(tree.tag_above_below(r, 0, true, true), 0);
}

#[test]
fn branch_tags_stay_in_the_branch() {
    let (_t, mut tree) = sample();
    let r = tree.root();
    let sub = tree.children(r)[0];
    assert_eq!(tree.tag_matching_branch(sub, &Filter::all(), true), 2);
    assert_eq!(tags(&tree, r), vec![false, false, false]);
    assert_eq!(tags(&tree, sub), vec![true, true]);
    assert_eq!(tree.tag_matching_branch(r, &txt(), true), 2);
    assert_eq!(tree.invert_tags_branch(r, &txt()), 3);
    assert_eq!(tags(&tree, r), vec![false, false, false]);
    assert_eq!(tags(&tree, sub), vec![false, true]);
}

#[test]
fn branch_tags_follow_the_hidden_setting() {
    let (t, mut tree) = sample();
    fs::create_dir(t.path().join(".h")).unwrap();
    fs::write(t.path().join(".h/x.txt"), "x").unwrap();
    let r = tree.root();
    log_dir(
        &mut tree,
        r,
        true,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    tree.set_show_hidden(false);
    assert_eq!(tree.tag_matching_branch(r, &Filter::all(), true), 5);
    tree.set_show_hidden(true);
    assert_eq!(tree.tag_matching_branch(r, &Filter::all(), true), 1);
}
