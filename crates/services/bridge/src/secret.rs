//! The secrets an extension is given: where each is, read at each call, sent in that
//! call's `_meta` alone, and taken out of whatever the program answers.

use std::fs::Metadata;
use std::io::Read;
use std::path::Path;

use serde_json::{Map, Value};

/// The longest secret or manifest read, in bytes.
const LIMIT: u64 = 64 * 1024;

/// What stands in an answer where the program put a secret's value.
pub const REDACTED: &str = "[secret]";

/// One secret and how a call carries it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Secret {
    /// Its name in the manifest, which carries it as `_meta.secrets.NAME`.
    pub name: Option<String>,
    /// Whether it is the only one the extension asks for, carried as `_meta.secret` too.
    pub alone: bool,
    /// Where it is, `env:NAME` or `file:PATH`; never the secret.
    pub reference: String,
}

/// The secrets' values, read for one call. Its `Debug` form hides them.
#[derive(Default)]
pub struct Values(Vec<(Option<String>, bool, String)>);

impl std::fmt::Debug for Values {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Values({} hidden)", self.0.len())
    }
}

/// The value of each of `secrets`, read now, or why one cannot be, naming where it is.
pub fn read(secrets: &[Secret]) -> Result<Values, String> {
    let values = secrets
        .iter()
        .map(|s| Ok((s.name.clone(), s.alone, resolve(&s.reference)?)));
    Ok(Values(values.collect::<Result<_, String>>()?))
}

impl Values {
    /// Puts them in a request's `_meta`.
    pub fn put(&self, meta: &mut Map<String, Value>) {
        let mut named = Map::new();
        for (name, alone, value) in &self.0 {
            if *alone {
                meta.insert("secret".into(), value.clone().into());
            }
            if let Some(name) = name {
                named.insert(name.clone(), value.clone().into());
            }
        }
        if !named.is_empty() {
            meta.insert("secrets".into(), named.into());
        }
    }

    /// `answer`, a JSON-RPC response, with every value taken out of the strings and keys
    /// of its result and of its error.
    pub fn taken_out(&self, mut answer: Value) -> Value {
        let mut values: Vec<&str> = self.0.iter().map(|(_, _, v)| v.as_str()).collect();
        values.sort_by_key(|v| std::cmp::Reverse(v.len()));
        for part in ["/result", "/error/message", "/error/data"] {
            if let Some(found) = answer.pointer_mut(part) {
                for value in &values {
                    *found = redact(found.take(), value);
                }
            }
        }
        answer
    }
}

/// The secret at `reference`, read now: the daemon's variable for `env:NAME`,
/// the file for `file:PATH`, which only its owner may read or change. Why
/// not names the reference and never a value.
pub fn resolve(reference: &str) -> Result<String, String> {
    let value = if let Some(name) = reference.strip_prefix("env:") {
        std::env::var(name).map_err(|_| format!("the secret {reference} is not set"))?
    } else if let Some(path) = reference.strip_prefix("file:") {
        whole(Path::new(path), private)
            .map_err(|why| format!("the secret {reference} cannot be read: {why}"))?
    } else {
        return Err("the secret is not named as env:NAME or file:PATH".into());
    };
    let value = value.trim();
    if value.is_empty() || value.len() as u64 > LIMIT {
        return Err(format!(
            "the secret {reference} is empty or over {LIMIT} bytes"
        ));
    }
    Ok(value.to_string())
}

/// Refuses a secret's file that others than its owner may read or change.
fn private(meta: &Metadata) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err("others than its owner may read or change it; chmod 600 it".into());
        }
    }
    #[cfg(not(unix))]
    let _ = meta;
    Ok(())
}

/// The text of the file at `path`, of at most [`LIMIT`] bytes, once `check` has passed what
/// was opened. A path that is no plain file is refused before it is opened.
pub(crate) fn whole(
    path: &Path,
    check: impl FnOnce(&Metadata) -> Result<(), String>,
) -> Result<String, String> {
    let kind = |e: std::io::Error| e.kind().to_string();
    if !std::fs::metadata(path).map_err(kind)?.is_file() {
        return Err("it is not a file".into());
    }
    let file = std::fs::File::open(path).map_err(kind)?;
    let opened = file.metadata().map_err(kind)?;
    if !opened.is_file() {
        return Err("it is not a file".into());
    }
    check(&opened)?;
    let mut text = String::new();
    file.take(LIMIT + 1)
        .read_to_string(&mut text)
        .map_err(kind)?;
    if text.len() as u64 > LIMIT {
        return Err(format!("it is over {LIMIT} bytes"));
    }
    Ok(text)
}

/// `value` with every occurrence of `secret` in its strings, keys among them,
/// replaced with [`REDACTED`].
fn redact(value: Value, secret: &str) -> Value {
    let clean = |s: String| {
        if s.contains(secret) {
            s.replace(secret, REDACTED)
        } else {
            s
        }
    };
    match value {
        Value::String(s) => Value::String(clean(s)),
        Value::Array(items) => Value::Array(items.into_iter().map(|v| redact(v, secret)).collect()),
        Value::Object(fields) => Value::Object(
            fields
                .into_iter()
                .map(|(k, v)| (clean(k), redact(v, secret)))
                .collect(),
        ),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_secret_is_taken_out_of_a_result_and_of_an_error() {
        let values = Values(vec![
            (Some("TOKEN".into()), true, "octarine".into()),
            (Some("KEY".into()), false, "octarine-key".into()),
        ]);
        assert!(!format!("{values:?}").contains("octarine"));
        let mut meta = Map::new();
        values.put(&mut meta);
        assert_eq!(
            Value::Object(meta),
            json!({"secret": "octarine", "secrets": {"TOKEN": "octarine", "KEY": "octarine-key"}})
        );
        assert_eq!(
            values.taken_out(json!({"id": 1, "result": {
                "title": "Mend the clock for octarine",
                "octarine": ["octarine-key", 1, null],
            }})),
            json!({"id": 1, "result": {
                "title": "Mend the clock for [secret]",
                "[secret]": ["[secret]", 1, null],
            }})
        );
        assert_eq!(
            values.taken_out(json!({"id": 1, "error": {
                "code": -32000, "message": "octarine refused", "data": {"Denied": "octarine-key"},
            }})),
            json!({"id": 1, "error": {
                "code": -32000, "message": "[secret] refused", "data": {"Denied": "[secret]"},
            }})
        );
    }

    #[test]
    fn a_reference_that_is_not_env_or_file_is_refused_without_its_value() {
        let why = resolve("hunter2").expect_err("refused");
        assert_eq!(why, "the secret is not named as env:NAME or file:PATH");
        let why = resolve("env:TEMET_WORK_NO_SUCH_VARIABLE_SET").expect_err("unset");
        assert_eq!(
            why,
            "the secret env:TEMET_WORK_NO_SUCH_VARIABLE_SET is not set"
        );
    }
}
