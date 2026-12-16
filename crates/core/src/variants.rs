//! Corpus variants: pieces of what a session's runtime loads (its config
//! folder, its work folder and the stage brief) to add, replace or withhold,
//! declared in the machine file and named by the `variant` setting.

pub use temet_work_command::variants::check_variants;

pub use temet_work_model::variants::{
    Do, PASSAGES, Passage, Passages, Piece, PieceUsed, Place, Span, TEXT_LIMIT, VARIANT, Variant,
    VariantUsed, Variants, digest, shaped, spans_refused,
};
