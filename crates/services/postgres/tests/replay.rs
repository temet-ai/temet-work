//! A replay's own database on the test server: made, listed, held, refused a drop while
//! held, dropped once let go; and a user who may not make a database is told so.

use postgres::replay::{create, drop, hold, left_behind, may_create, name};
use postgres::store::testdb::admin;
use sqlx::Connection;

fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime")
}

#[test]
fn a_held_replay_database_is_not_dropped_and_a_let_go_one_is() {
    let rt = rt();
    let server = admin().expect("the test server");
    let db = name(
        &format!("pg-test-{}", std::process::id()),
        7,
        1_796_000_000_000,
    );
    rt.block_on(create(&server, &db, None)).expect("made");
    let listed = rt.block_on(left_behind(&server)).expect("listed");
    assert!(
        listed.iter().any(|l| l.name == db && l.pid == 7),
        "{listed:?}"
    );
    let held = rt.block_on(hold(&server, &db)).expect("held");
    let refused = rt.block_on(drop(&server, &db)).expect_err("in use");
    assert!(refused.contains("in use"), "{refused}");
    rt.block_on(held.close());
    rt.block_on(drop(&server, &db)).expect("dropped");
    let listed = rt.block_on(left_behind(&server)).expect("listed");
    assert!(listed.iter().all(|l| l.name != db));
    assert!(
        rt.block_on(drop(&server, "tw_t_1")).is_err(),
        "only replay names"
    );
}

#[test]
fn a_user_who_may_not_make_a_database_is_told_so() {
    let rt = rt();
    let server = admin().expect("the test server");
    assert_eq!(rt.block_on(may_create(&server)), Ok(true));
    let role = format!("tw_replay_nocreate_{}", std::process::id());
    let run = |sql: String| {
        rt.block_on(async {
            let mut conn = sqlx::postgres::PgConnection::connect_with(&server)
                .await
                .expect("connected");
            sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
                .execute(&mut conn)
                .await
                .expect("ran");
        });
    };
    run(format!(
        "DROP ROLE IF EXISTS {role}; CREATE ROLE {role} LOGIN NOCREATEDB"
    ));
    let as_role = server.clone().username(&role);
    let may = rt.block_on(may_create(&as_role));
    run(format!("DROP ROLE {role}"));
    assert_eq!(may, Ok(false));
}
