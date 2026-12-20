//! Labels: text, icons and tags that name or mark something.

pub mod attention_text;
pub mod copy_text;
pub mod fact;
pub mod heading;
pub mod heading_title;
pub mod icon;
pub mod run_dots;
pub mod run_squares;
pub mod spans;
pub mod stage_square;
pub mod stage_tag;
pub mod state_mark;
pub mod status_icon;
pub mod status_tag;
pub mod tag;
pub mod text;

pub use attention_text::AttentionText;
pub use fact::Fact;
pub use heading::Heading;
pub use heading_title::HeadingTitle;
pub use icon::Icon;
pub use run_dots::RunDots;
pub use run_squares::RunSquares;
pub use stage_square::StageSquare;
pub use stage_tag::StageTag;
pub use state_mark::StateMark;
pub use status_tag::StatusTag;
pub use tag::Tag;
pub use text::{Text, TextRole};
