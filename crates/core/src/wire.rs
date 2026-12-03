//! The document every family's contract is written as: one JSON Schema made
//! from the family's wire types, its request, its reply and its error, each
//! defined once under `$defs`. Each family crate builds its own with
//! [`document`] (its `wire::schema`), and the conformance crate compares
//! it with the copy committed at `schema/<family>/v<major>.json`.

use schemars::JsonSchema;
use serde_json::{Value, json};

/// The JSON Schema dialect every contract document is written in.
pub const DIALECT: &str = "https://json-schema.org/draft/2020-12/schema";

/// The contract document of `family` at version `major.minor`: its request,
/// reply and error as JSON Schema, and the trait methods that stay in process
/// (`in_process`), which no request names.
pub fn document<Request: JsonSchema, Reply: JsonSchema, Error: JsonSchema>(
    family: &str,
    major: u32,
    minor: u32,
    in_process: &[&str],
) -> Value {
    let mut generator = schemars::generate::SchemaSettings::draft2020_12().into_generator();
    let request = generator.subschema_for::<Request>().to_value();
    let reply = generator.subschema_for::<Reply>().to_value();
    let error = generator.subschema_for::<Error>().to_value();
    let defs = generator.take_definitions(true);
    json!({
        "$schema": DIALECT,
        "title": format!("temet-work {family} contract"),
        "family": family,
        "version": format!("{major}.{minor}"),
        "in_process": in_process,
        "request": request,
        "reply": reply,
        "error": error,
        "$defs": defs,
    })
}
