//! Corpus variants: pieces of what a session's runtime loads (its config
//! folder, its work folder and the stage brief) to add, replace or withhold,
//! declared in the machine file and named by the `variant` setting.

use crate::world::World;
pub use temet_work_model::variants::{
    Do, PASSAGES, Passage, Passages, Piece, PieceUsed, Place, Span, TEXT_LIMIT, VARIANT, Variant,
    VariantUsed, Variants, digest, shaped, spans_refused,
};

/// Refuses a `variant` value that names a variant the machine file does
/// not declare.
pub fn check_variants(world: &World, key: &str, value: &str) -> Result<(), String> {
    if key != VARIANT {
        return Ok(());
    }
    let name = value.trim();
    if name.is_empty() {
        return Err(format!("{key} takes the name of a variant"));
    }
    if world.variants.contains_key(name) {
        return Ok(());
    }
    let declared: Vec<&str> = world.variants.keys().map(String::as_str).collect();
    Err(format!(
        "{key} names variant {name}, which the machine file does not declare; it declares: {}",
        if declared.is_empty() {
            "none".to_string()
        } else {
            declared.join(", ")
        }
    ))
}

#[cfg(test)]
#[path = "variants_tests.rs"]
mod tests;
