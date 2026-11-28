//! The number normaliser of InstaConvert's `numparse` crate, vendored for tafqit (see ../SOURCE).
//! Local file: the original lib.rs also exports the amount, date and CLDR parsers, which
//! tafqit does not use.

mod normalize;

pub use normalize::{MAX_INTEGER_DIGITS, NormError, Normalized, normalize_number};
