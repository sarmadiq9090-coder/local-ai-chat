//! tafqit golden cases (WP8): the vendored InstaConvert test file, run unchanged against the
//! vendored crate (`vendor/fk-tafqit`, see its SOURCE). It also checks golden.json's sha256.

// Kept byte-identical to the origin (its sha256 is in SOURCE), so rustfmt must not touch it.
#[rustfmt::skip]
#[path = "../vendor/fk-tafqit/tests/golden.rs"]
mod golden;
