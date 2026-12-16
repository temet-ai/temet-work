//! Accounts: the `account` setting's list, the first listed account taken for a
//! start whatever an older log recorded on it, and the same state from a replay
//! and from a store's objects.

pub(crate) use temet_work_world::fixture::accounts::declared;
pub use temet_work_world::fixture::accounts::{AT_1640, replayed, world};

use super::*;
use crate::world::LOCAL;

#[test]
fn only_accounts_the_machine_file_declares_may_be_listed_and_the_project_file_refuses_one() {
    let mut events = world();
    events.push((AT_1640, declared("vetinari", "omnian", LOCAL)));
    let w = replayed(&events);
    assert_eq!(
        crate::accounts::check_accounts(&w, ACCOUNT, "work,home"),
        Ok(())
    );
    let undeclared = crate::accounts::check_accounts(&w, ACCOUNT, "work, rincewind").unwrap_err();
    assert!(
        undeclared.contains("rincewind, which the machine file does not declare"),
        "{undeclared}"
    );
    let other = crate::accounts::check_accounts(&w, "account.hex", "vetinari").unwrap_err();
    assert!(other.contains("an account of omnian, not hex"), "{other}");
    assert_eq!(
        crate::accounts::check_accounts(&w, "model", "rincewind"),
        Ok(())
    );

    let table = crate::files::parse_project(
        "[[account]]\nid = \"work\"\nruntime = \"hex\"\nfolder = \"/home/vimes/.hex-work\"\n",
    );
    assert!(table.is_err(), "{table:?}");
    let setting =
        crate::files::parse_project("[settings]\naccount = \"work\"\n").expect_err("refused");
    assert!(setting.contains("machine file"), "{setting}");
}
