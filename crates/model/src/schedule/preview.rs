use super::Payload;

/// What stands in a preview for the changes a run reads when it starts.
pub const CHANGES: &str = "[the changes since its last run]";

/// What stands in a preview for the id a run gets when it is admitted.
pub const RUN: &str = "RUN";

/// The event and match fields `brief` names that the change does not give.
pub fn missing(brief: &str, payload: &Option<Box<Payload>>) -> Vec<String> {
    let mut out = Vec::new();
    for part in brief.split('{').skip(1) {
        let Some((key, _)) = part.split_once('}') else {
            continue;
        };
        if (key.starts_with("event.") || key.starts_with("match."))
            && payload.as_ref().and_then(|p| p.lookup(key)).is_none()
            && !out.iter().any(|seen| seen == key)
        {
            out.push(key.to_owned());
        }
    }
    out
}
