//! The contract of each family an adapter serves (tracker, code host, runner,
//! runtime), as checks any adapter can be run against, and the rule that says
//! whether a change to a family's schema is major or minor ([`schema`]).

pub mod codehost;
pub mod comments;

use temet_work_world::repository_change::{CODE, ISSUES, Offers, Source};

pub fn check_changes(offered: Offers, expected: Offers) -> Result<(), String> {
    for (source, kinds) in [
        (Source::Channel, expected.channel),
        (Source::Read, expected.reads),
        (Source::Person, &[][..]),
    ] {
        for kind in CODE.iter().chain(ISSUES) {
            match (kinds.contains(kind), offered.check(source, *kind)) {
                (true, Ok(())) => (),
                (false, Err(why)) if why.contains("not offered") => (),
                _ => {
                    return Err(format!(
                        "unexpected change support for {} from {source:?}",
                        kind.name()
                    ));
                }
            }
        }
    }
    Ok(())
}
pub mod harness;
pub mod runner;
pub mod schema;
pub mod tracker;
