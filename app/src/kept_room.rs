//! Plumbing that draws nothing: the window's place and the sizes a person gave its parts, kept in
//! one file of this machine's between two runs of the app. The daemon is told none of it.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Where the window was, in pixels, and how it filled the screen.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    /// The screen it was on, which `x` and `y` count from.
    #[serde(default)]
    pub display: Option<String>,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub fills: Fills,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fills {
    #[default]
    Window,
    Maximized,
    Fullscreen,
}

/// The sizes a person dragged, in pixels, each none for the window's own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sizes {
    pub nav: Option<f32>,
    pub nav_collapsed: bool,
    pub pane: Option<f32>,
    pub editor: Option<f32>,
    pub problems: Option<f32>,
}

impl Sizes {
    /// The sizes that read as a length.
    fn usable(self) -> Self {
        let length = |v: Option<f32>| v.filter(|v| v.is_finite() && *v > 0.);
        Self {
            nav: length(self.nav),
            pane: length(self.pane),
            editor: length(self.editor),
            problems: length(self.problems),
            ..self
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    pub place: Option<Place>,
    pub sizes: Sizes,
}

/// The file in temet-work's state folder; none in the sandbox, which keeps nothing.
pub fn file(var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let set = |name| var(name).filter(|v| !v.is_empty());
    if set("TEMET_WORK_SANDBOX").is_some() {
        return None;
    }
    set("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| set("HOME").map(|home| PathBuf::from(home).join(".local/state")))
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join("temet-work").join("app-window.json"))
}

/// What the file at `path` keeps; the window's own place and sizes when it is missing or does
/// not read.
pub fn read(path: &Path) -> Kept {
    let kept: Kept = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let shown = |p: &Place| {
        [p.x, p.y, p.width, p.height].iter().all(|v| v.is_finite())
            && p.width >= 320.
            && p.height >= 240.
    };
    Kept {
        place: kept.place.filter(shown),
        sizes: kept.sizes.usable(),
    }
}

/// Writes the file in one step, readable by its user alone.
pub fn write(path: &Path, kept: &Kept) -> io::Result<()> {
    crate::daemons::write_private(path, kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_does_not_read_gives_the_windows_own_place_and_sizes() {
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("temet-work/app-window.json");
        assert_eq!(read(&path), Kept::default(), "no file yet");
        let kept = Kept {
            place: Some(Place {
                display: Some("screen-2".into()),
                x: -1200.,
                y: 40.,
                width: 1440.,
                height: 900.,
                fills: Fills::Maximized,
            }),
            sizes: Sizes {
                nav: Some(310.),
                nav_collapsed: true,
                ..Sizes::default()
            },
        };
        write(&path, &kept).expect("written");
        assert_eq!(read(&path), kept);
        for (what, text) in [
            ("cut short", r#"{"place":{"x":1"#),
            (
                "a window too small to use",
                r#"{"place":{"x":0,"y":0,"width":4,"height":4},"sizes":{"pane":-20}}"#,
            ),
        ] {
            std::fs::write(&path, text).expect("written");
            assert_eq!(read(&path), Kept::default(), "{what}");
        }
        let at = |name: &str, value: &str| {
            let (name, value) = (name.to_string(), OsString::from(value));
            file(move |n| (n == name).then(|| value.clone()))
        };
        assert_eq!(
            at("HOME", "/home/vimes"),
            Some("/home/vimes/.local/state/temet-work/app-window.json".into())
        );
        assert_eq!(at("TEMET_WORK_SANDBOX", "1"), None);
    }
}
