//! The `Money` piece of InstaConvert's `model` crate, vendored for tafqit (see ../SOURCE).
//! Local file: the original lib.rs also holds the document model, which Lemon does not need.

mod money;

pub use money::{Money, MoneyError};
