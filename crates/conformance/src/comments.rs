//! The comments a daemon keeps on an issue or a pull request: added once, found again by
//! a marker and edited in place. Both families that offer them run the same steps.

use temet_work_world::schedule_report::{Comment, has_line};

/// A find of the comments with a marker, or the one with an id.
pub type Find<'a> = &'a dyn Fn(&str, Option<&str>) -> Result<Vec<Comment>, String>;

/// The calls on one issue or pull request, with each error in words.
pub struct Thread<'a> {
    /// Adds a comment and gives its id.
    pub post: &'a dyn Fn(&str) -> Result<String, String>,
    /// The comments with a marker, or the one with an id.
    pub find: Find<'a>,
    /// Replaces the text of the comment with an id.
    pub edit: &'a dyn Fn(&str, &str) -> Result<(), String>,
}

/// Adds a comment, edits it, and reads it back under its first id each time.
pub fn check(on: &Thread) -> Result<(), String> {
    const MARKER: &str = "<!-- temet-work:report project=contract schedule=check -->";
    let ensure = |ok: bool, what: &str| if ok { Ok(()) } else { Err(what.to_string()) };
    let find = |marker: &str, id: Option<&str>| {
        (on.find)(marker, id).map_err(|e| format!("find_comments: {e}"))
    };
    ensure(
        find(MARKER, None)?.is_empty(),
        "no comment carries the contract's marker before it posts one",
    )?;
    let id = (on.post)(&format!("{MARKER}\nThree lamps are lit."))
        .map_err(|e| format!("post_comment: {e}"))?;
    for (text, gone) in [
        ("Three lamps are lit.", None),
        ("Four & \"five\" = <lamps> are lit.", Some("Three lamps")),
    ] {
        if gone.is_some() {
            (on.edit)(&id, &format!("{MARKER}\n{text}"))
                .map_err(|e| format!("edit_comment: {e}"))?;
        }
        for found in [find(MARKER, None)?, find(MARKER, Some(&id))?] {
            ensure(
                matches!(&found[..], [one] if one.id == id
                    && has_line(&one.text, MARKER)
                    && has_line(&one.text, text)
                    && gone.is_none_or(|g| !one.text.contains(g))),
                "a comment posted and then edited is one comment, with its first id and its \
                 last text",
            )?;
        }
    }
    ensure(
        find("<!-- temet-work:report another -->", None)?.is_empty(),
        "a comment is found by its own marker only",
    )?;
    ensure(
        find(MARKER, Some("999999999"))?.is_empty(),
        "a comment that does not exist is not found",
    )?;
    ensure(
        (on.edit)("999999999", "nothing").is_err(),
        "editing a comment that does not exist is an error",
    )
}
