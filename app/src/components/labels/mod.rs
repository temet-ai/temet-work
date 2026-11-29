//! Labels: text, icons and tags that name or mark something.

pub mod attention_text;
pub mod heading;
pub mod icon;
pub mod spans;
pub mod stage_tag;
pub mod status_tag;
pub mod tag;

pub use attention_text::AttentionText;
pub use heading::Heading;
pub use icon::Icon;
pub use stage_tag::StageTag;
pub use status_tag::StatusTag;
pub use tag::Tag;
