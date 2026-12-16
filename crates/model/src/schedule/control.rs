/// The answer to `report` once its log was looked for.
pub fn with_log(report: &str, log: Result<Option<String>, String>) -> String {
    match log {
        Ok(Some(text)) => format!("{report}\n{}\n", text.trim_end()),
        Ok(None) => format!("{report}its log is no longer kept\n"),
        Err(why) => format!("{report}its log could not be read: {why}\n"),
    }
}
