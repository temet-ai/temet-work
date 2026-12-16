//! A person's refine (`temet-work refine`): an issue's title, the checks the
//! person holds it to, and a send to a refiner. `docs/commands.md` says what a
//! send does at each stage; [`World::apply`] carries it out.

use crate::text::clean;

/// A title as it is stored: control characters dropped, and each run of spaces
/// and line breaks one space, with none at either end.
pub fn title(text: &str) -> String {
    clean(text).split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::title;

    #[test]
    fn a_title_keeps_one_space_for_each_run_of_spaces_and_line_breaks() {
        assert_eq!(
            title("  The gate\r\n shuts \u{1b}[31mat\t\tdusk  "),
            "The gate shuts [31mat dusk"
        );
        assert_eq!(title(" \n\t "), "");
    }
}
