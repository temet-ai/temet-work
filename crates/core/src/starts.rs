//! The daemon's start records: one line for each time it started and one for
//! each time it stopped with an error, which the daemon appends to a file on its
//! own machine before it opens the database. This module reads and counts them.

/// How far back a reading of the starts looks.
pub const WINDOW_MS: u64 = 10 * 60_000;

/// The most starts in [`WINDOW_MS`] before a daemon counts as restarting over and over.
pub const BUDGET: usize = 3;

/// The most characters a failure's reason keeps.
const WHY_CHARS: usize = 300;

/// One line of the start records.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mark {
    /// The daemon of `build` started at `at_ms`.
    Started { at_ms: u64, build: String },
    /// The daemon stopped at `at_ms` with the error `why`.
    Failed { at_ms: u64, why: String },
}

impl Mark {
    /// When it happened, in milliseconds since 1970.
    pub fn at_ms(&self) -> u64 {
        match self {
            Self::Started { at_ms, .. } | Self::Failed { at_ms, .. } => *at_ms,
        }
    }

    /// The mark as one line of the file, ending in a newline.
    pub fn line(&self) -> String {
        let one_line = |s: &str| -> String {
            s.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(WHY_CHARS)
                .collect()
        };
        match self {
            Self::Started { at_ms, build } => format!("{at_ms}\tstarted\t{}\n", one_line(build)),
            Self::Failed { at_ms, why } => format!("{at_ms}\tfailed\t{}\n", one_line(why)),
        }
    }

    /// The mark a line of the file holds; none for a line it cannot read.
    pub fn parse(line: &str) -> Option<Self> {
        let mut fields = line.trim_end_matches('\n').splitn(3, '\t');
        let at_ms = fields.next()?.parse().ok()?;
        let what = fields.next()?;
        let rest = fields.next().unwrap_or_default().to_string();
        match what {
            "started" => Some(Self::Started { at_ms, build: rest }),
            "failed" => Some(Self::Failed { at_ms, why: rest }),
            _ => None,
        }
    }
}

/// What the start records say about the last [`WINDOW_MS`] before a moment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Restarts {
    /// The starts in the window.
    pub starts: usize,
    /// The failures in the window.
    pub failures: usize,
    /// The newest failure in the window, with when it was.
    pub last_failure: Option<(u64, String)>,
}

impl Restarts {
    /// Counts the marks of `text`, the file's contents, in the window that ends at `now_ms`.
    pub fn of(text: &str, now_ms: u64) -> Self {
        let from = now_ms.saturating_sub(WINDOW_MS);
        let mut out = Self::default();
        for mark in text.lines().filter_map(Mark::parse) {
            if mark.at_ms() < from || mark.at_ms() > now_ms {
                continue;
            }
            match mark {
                Mark::Started { .. } => out.starts += 1,
                Mark::Failed { at_ms, why } => {
                    out.failures += 1;
                    if out.last_failure.as_ref().is_none_or(|(at, _)| *at <= at_ms) {
                        out.last_failure = Some((at_ms, why));
                    }
                }
            }
        }
        out
    }

    /// Whether the daemon started more often than [`BUDGET`] in the window.
    pub fn over(&self) -> bool {
        self.starts > BUDGET
    }

    /// One sentence saying how often it started and why it last stopped.
    pub fn text(&self) -> String {
        let mut line = format!(
            "temet-workd started {} time{} in the last {} minutes (budget {BUDGET})",
            self.starts,
            if self.starts == 1 { "" } else { "s" },
            WINDOW_MS / 60_000
        );
        if let Some((_, why)) = &self.last_failure {
            line.push_str(&format!(
                "; {} start{} failed, the last with: {why}",
                self.failures,
                if self.failures == 1 { "" } else { "s" }
            ));
        }
        line
    }
}

/// The last `keep` lines of `text`, when it holds more than twice that many.
pub fn trimmed(text: &str, keep: usize) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    (lines.len() > keep * 2).then(|| {
        let mut out = lines[lines.len() - keep..].join("\n");
        out.push('\n');
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: u64 = 60_000;

    fn file(marks: &[Mark]) -> String {
        marks.iter().map(Mark::line).collect()
    }

    #[test]
    fn a_line_reads_back_as_the_mark_it_was() {
        let marks = [
            Mark::Started {
                at_ms: 5,
                build: "abc123".into(),
            },
            Mark::Failed {
                at_ms: 6,
                why: "the database lacks the migration 0042_clacks.sql".into(),
            },
        ];
        for mark in marks {
            assert_eq!(Mark::parse(&mark.line()), Some(mark));
        }
    }

    #[test]
    fn a_reason_over_several_lines_is_kept_on_one() {
        let line = Mark::Failed {
            at_ms: 1,
            why: "not true of this machine:\n- the checkout at /srv/watch is missing".into(),
        }
        .line();
        assert_eq!(line.matches('\n').count(), 1);
        assert!(line.contains("machine: - the checkout"));
    }

    #[test]
    fn a_line_it_cannot_read_is_skipped() {
        let text = format!(
            "garbage\n12\tsomething\tx\n{}",
            Mark::Started {
                at_ms: 10 * MIN,
                build: "b".into()
            }
            .line()
        );
        assert_eq!(Restarts::of(&text, 10 * MIN).starts, 1);
    }

    #[test]
    fn a_daemon_that_fails_every_five_seconds_is_over_its_budget() {
        let now = 100 * MIN;
        let mut marks = Vec::new();
        for i in 0..24u64 {
            let at = now - 2 * MIN + i * 5_000;
            marks.push(Mark::Started {
                at_ms: at,
                build: "abc".into(),
            });
            marks.push(Mark::Failed {
                at_ms: at + 100,
                why: format!("the database lacks the migration {i}"),
            });
        }
        let restarts = Restarts::of(&file(&marks), now);
        assert_eq!(restarts.starts, 24);
        assert_eq!(restarts.failures, 24);
        assert!(restarts.over());
        assert!(
            restarts
                .text()
                .contains("the database lacks the migration 23")
        );
    }

    #[test]
    fn starts_before_the_window_do_not_count() {
        let now = 100 * MIN;
        let marks: Vec<Mark> = (0..10u64)
            .map(|i| Mark::Started {
                at_ms: now - WINDOW_MS - 1 - i,
                build: "abc".into(),
            })
            .chain([Mark::Started {
                at_ms: now - MIN,
                build: "abc".into(),
            }])
            .collect();
        let restarts = Restarts::of(&file(&marks), now);
        assert_eq!(restarts.starts, 1);
        assert!(!restarts.over());
        assert_eq!(
            restarts.text(),
            "temet-workd started 1 time in the last 10 minutes (budget 3)"
        );
    }

    #[test]
    fn the_file_is_cut_to_its_last_lines_only_once_it_is_twice_as_long() {
        let text: String = (0..9).map(|i| format!("{i}\tstarted\tb\n")).collect();
        assert_eq!(trimmed(&text, 5), None);
        let text: String = (0..11).map(|i| format!("{i}\tstarted\tb\n")).collect();
        let cut = trimmed(&text, 5).unwrap();
        assert_eq!(cut.lines().count(), 5);
        assert!(cut.starts_with("6\t"));
    }
}
