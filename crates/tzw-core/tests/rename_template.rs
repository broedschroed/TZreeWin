// SPDX-License-Identifier: GPL-3.0-or-later

//! Rename extras (manual 3.3): colon pairs and chains of operations.

use std::ffi::OsStr;

use tzw_core::rename_template::{apply, Ctx, Stamp};

const WHEN: Stamp = Stamp {
    year: 2027,
    month: 3,
    day: 5,
    yday: 64,
    hour: 7,
    minute: 8,
    second: 9,
    nanos: 450_000_000,
};

fn ctx() -> Ctx {
    let old = Stamp { year: 1999, ..WHEN };
    Ctx {
        index: 0,
        count: 42,
        now: WHEN,
        accessed: old,
        modified: Stamp { year: 2001, ..WHEN },
        created: old,
        dir_name: "photos".into(),
        other_dir_name: "backup".into(),
    }
}

fn nth(mask: &str, index: usize) -> String {
    let c = Ctx { index, ..ctx() };
    apply(OsStr::new("pic.v.jpg"), mask, &c)
        .unwrap_or_else(|e| panic!("{mask}: {e:?}"))
        .into_string()
        .unwrap()
}

#[test]
fn numbers_count_up_and_down_with_a_step() {
    for (mask, first, third) in [
        ("*:001:.*", "pic.v001.jpg", "pic.v003.jpg"),
        (":07:*.*", "07pic.v.jpg", "09pic.v.jpg"),
        ("*.:500:", "pic.v.500", "pic.v.502"),
        ("*:d99:.*", "pic.v99.jpg", "pic.v97.jpg"),
        ("*:5i002:.*", "pic.v002.jpg", "pic.v012.jpg"),
        ("*:4d100:.*", "pic.v100.jpg", "pic.v092.jpg"),
        // The number gets wider when it has to.
        ("*:9:.*", "pic.v9.jpg", "pic.v11.jpg"),
    ] {
        assert_eq!(nth(mask, 0), first, "{mask}");
        assert_eq!(nth(mask, 2), third, "{mask}");
    }
}

#[test]
fn the_number_of_files_can_be_inserted() {
    assert_eq!(nth("*:_01:<_of_>:x:.*", 0), "pic.v_01_of_42.jpg");
    assert_eq!(nth("*:_01:<_of_>:x:.*", 1), "pic.v_02_of_42.jpg");
    assert_eq!(nth("*:_00:<_of_>:0x:.*", 0), "pic.v_00_of_41.jpg");
    assert_eq!(nth("*:_dx:.*", 1), "pic.v_41.jpg");
    assert_eq!(nth("*:_1d0x:.*", 0), "pic.v_41.jpg");
}

#[test]
fn several_counters_start_at_the_last_value_given() {
    assert_eq!(nth(":1-:*:-50:.*", 1), "51-pic.v-51.jpg");
}

#[test]
fn date_time_and_names_of_directories() {
    assert_eq!(nth("*:[yyyy-mm-dd]:.*", 0), "pic.v[2027-03-05].jpg");
    assert_eq!(nth("*:_hh;nn;ss.tt:.*", 0), "pic.v_07;08;09.45.jpg");
    assert_eq!(nth(":yyjjj-:*.*", 0), "27064-pic.v.jpg");
    assert_eq!(nth(":ccyy_:*.*", 0), "2027_pic.v.jpg");
    // A single letter in front chooses the file's own time.
    assert_eq!(nth(":wyyyy-:*.*", 0), "2001-pic.v.jpg");
    assert_eq!(nth(":ayyyy-:*.*", 0), "1999-pic.v.jpg");
    assert_eq!(nth(":cccyy-:*.*", 0), "1999-pic.v.jpg");
    assert_eq!(nth("*:-%6:.*", 0), "pic.v-photos.jpg");
    assert_eq!(nth("*:-%j6:.*", 0), "pic.v-backup.jpg");
}

#[test]
fn wildcards_and_insertions_work_inside_and_around_pairs() {
    assert_eq!(nth("*:(001)????:.*", 0), "p(001)ic.v.jpg");
    assert_eq!(nth("*<.no=:001:>.*", 0), "pic.v.no=001.jpg");
    assert_eq!(nth("*:<.no>=001:.*", 0), "pic.v.no=001.jpg");
}

#[test]
fn operations_are_chained_from_left_to_right() {
    assert_eq!(nth("\"pic\"img\"|*:-01:.*", 1), "img.v-02.jpg");
    assert_eq!(nth("*.png|\"png\"gif\"E", 0), "pic.v.gif");
    // A bar inside a find-and-replace string is a character.
    assert_eq!(nth("\".\"|\"X", 0), "pic|v|jpg");
}

#[test]
fn bad_masks_are_refused() {
    for mask in [
        "*:001.*", "*:00X:.*", "*:00?:.*", "*::.*", "*:abc:.*", "*.*|", "a|\"b\"c", "*:<x:.*",
    ] {
        assert!(apply(OsStr::new("a.b"), mask, &ctx()).is_err(), "{mask}");
    }
}
