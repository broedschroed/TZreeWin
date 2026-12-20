// SPDX-License-Identifier: GPL-3.0-or-later

//! TZreeWin core logic (no GUI dependencies).

pub mod app;
pub mod archive_tree;
pub mod attrs;
pub mod casing;
pub mod chmod;
pub mod compare;
pub mod dirops;
pub(crate) mod durable;
pub mod filter;
pub(crate) mod fsutil;
pub mod hidden;
pub mod input;
pub mod keys;
pub(crate) mod listed;
pub mod localtime;
pub mod mounts;
pub mod newdate;
pub mod ops;
pub mod refresh;
pub mod rename;
pub mod rename_template;
pub mod search_tagged;
pub mod tags;
pub mod tree;
pub mod view;
pub mod viewer;
pub mod volumes;
pub mod width;

/// Returns the crate version.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_matches_package() {
        assert_eq!(super::version(), env!("CARGO_PKG_VERSION"));
    }
}
