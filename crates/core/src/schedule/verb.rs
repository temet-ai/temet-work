use crate::repository_change::{Detail, Kind};
use crate::version::Guard;
use serde::{Deserialize, Serialize};

/// What `temet-work schedule PROJECT` asks for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "verb", rename_all = "snake_case")]
pub enum Verb {
    /// Each schedule with its next and last run.
    List,
    /// What a run would do, starting none.
    Test {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        event: Option<Detail>,
    },
    /// Which recent changes a filter accepts.
    Match {
        kind: Kind,
        key: String,
        patterns: Vec<String>,
    },
    /// A person asks for a run now.
    Run { name: String },
    /// One run's outcome and kept log.
    Report { name: String, run: u64 },
    /// A person turns a schedule on or off.
    Switch {
        name: String,
        on: bool,
        #[serde(flatten)]
        guard: Guard,
    },
    /// The schedules temet-work ships.
    Gallery,
    /// A person adds a schedule of their own, from the gallery or from `block`.
    Add {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        block: Option<String>,
    },
    /// A shipped schedule's table for the project's flow file.
    Copy { name: String },
}

impl Verb {
    /// Whether it changes anything.
    pub fn changes(&self) -> bool {
        matches!(
            self,
            Self::Run { .. } | Self::Switch { .. } | Self::Add { .. }
        )
    }

    /// The words after `schedule PROJECT`, with `block` read for `add NAME -`.
    pub fn parse(
        args: &[String],
        block: impl FnOnce() -> Result<String, String>,
    ) -> Result<Self, String> {
        let words: Vec<&str> = args.iter().map(String::as_str).collect();
        let named = |name: &str| -> Result<String, String> {
            if name.is_empty() || name.starts_with('-') {
                return Err(format!("{name:?} is not a schedule name"));
            }
            Ok(name.to_owned())
        };
        Ok(match words.as_slice() {
            [] | ["list"] => Self::List,
            ["gallery"] => Self::Gallery,
            ["test", name] => Self::Test {
                name: named(name)?,
                event: None,
            },
            ["test", name, "--event", kind, ..] => Self::Test {
                name: named(name)?,
                event: Some(Detail::sample(kind, &args[4..])?),
            },
            ["match", kind, key, pattern] => Self::Match {
                kind: Kind::parse(kind)?,
                key: (*key).to_owned(),
                patterns: patterns(pattern),
            },
            ["run", name] => Self::Run { name: named(name)? },
            ["report", name, run] => Self::Report {
                name: named(name)?,
                run: run
                    .parse()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or_else(|| format!("report takes a run number, not {run}"))?,
            },
            [word @ ("on" | "off"), name] => Self::Switch {
                name: named(name)?,
                on: *word == "on",
                guard: Guard::default(),
            },
            ["add", name] => Self::Add {
                name: named(name)?,
                block: None,
            },
            ["add", name, "-"] => Self::Add {
                name: named(name)?,
                block: Some(block()?),
            },
            ["copy", name] => Self::Copy { name: named(name)? },
            _ => return Err(USAGE.into()),
        })
    }
}

/// The spellings of `temet-work schedule`.
pub const USAGE: &str = "usage: temet-work schedule PROJECT [test NAME [--event KIND KEY=VALUE...] \
                         | match KIND KEY PATTERN | run NAME | report NAME RUN | on NAME | off NAME \
                         | gallery | add NAME [-] | copy NAME]";

fn patterns(text: &str) -> Vec<String> {
    let list = text
        .starts_with('[')
        .then(|| format!("list = {text}").parse::<toml::Table>().ok())
        .flatten()
        .and_then(|t| {
            t.get("list")?
                .as_array()?
                .iter()
                .map(|v| v.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()
        });
    list.unwrap_or_else(|| vec![text.to_owned()])
}
