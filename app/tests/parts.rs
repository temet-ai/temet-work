//! The Project page's parts, drawn under GPUI's test support with a fixed clock: a new view from
//! the daemon draws again only the parts whose facts it changed. Run with
//! `cargo test --features shots --test parts`.

#[path = "support/status_page.rs"]
mod status_page;
use gpui::{Entity, VisualTestContext};
use status_page::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use temet_work_app::pages::part::Counts;
use temet_work_app::pages::project::{Project, ProjectView, ViewMode};
use temet_work_app::view_map;
use temet_work_view::View;
use temet_work_view::ids::ProjectId;
/// The page as the window maps `view` at `now`.
fn mapped(view: &View, now: u64) -> ProjectView {
    view_map::project_view(view, Some(&ProjectId::new("watch")), now).expect("watch maps")
}

/// The parts whose facts changed between `before` and `after`.
fn changed(
    before: &BTreeMap<String, Counts>,
    after: &BTreeMap<String, Counts>,
) -> BTreeSet<String> {
    after
        .iter()
        .filter(|(id, c)| before.get(*id).is_none_or(|b| b.changes < c.changes))
        .map(|(id, _)| id.clone())
        .collect()
}

/// What each part drawn from its cache shows, by its id, as the page maps it from `view`.
fn shown(view: &ProjectView) -> BTreeMap<String, String> {
    let mut all = BTreeMap::new();
    all.insert("header".into(), format!("{:?}{:?}", view.title, view.facts));
    all.insert("status".into(), format!("{:?}", view.daemon));
    for lane in &view.lanes {
        for issue in &lane.issues {
            all.insert(format!("card:{}", issue.key), format!("{issue:?}"));
        }
    }
    for p in view
        .areas
        .iter()
        .flat_map(|a| &a.projects)
        .chain(&view.projects)
    {
        for a in p.groups.iter().flat_map(|g| &g.agents) {
            all.insert(format!("agent:{}/{}", p.id, a.id), format!("{a:?}"));
        }
    }
    for issue in view.milestones.iter().flat_map(|m| &m.issues) {
        all.insert(format!("row:{}", issue.key), format!("{issue:?}"));
    }
    all
}

/// The ids whose entries differ between `before` and `after`.
fn differ(before: &BTreeMap<String, String>, after: &BTreeMap<String, String>) -> BTreeSet<String> {
    after
        .iter()
        .filter(|(id, s)| before.get(*id) != Some(*s))
        .map(|(id, _)| id.clone())
        .collect()
}

/// Puts the daemon's view at `now` on the page, as the window does for each view and each minute.
fn show(page: &Entity<Project>, vcx: &mut VisualTestContext, view: &View, now: u64) {
    let view = view.clone();
    vcx.update(|_, cx| {
        page.update(cx, |p, cx| {
            view_map::show(p, Some(&view), None, Path::new(SOCKET), now);
            p.apply(cx);
        })
    });
}

#[test]
fn a_new_view_draws_again_only_the_parts_whose_facts_it_changed() {
    let view = fixture();
    let (page, vcx, notified) = page(&view, ViewMode::Board, true);
    let still = counts(&page, vcx);
    draw(vcx);
    let settled = counts(&page, vcx);
    assert_eq!(
        drawn(&still, &settled),
        BTreeSet::new(),
        "a frame with no change"
    );
    assert!(settled.contains_key("card:watch#3") && settled.contains_key("agent:watch/author-2"));

    let mut moved = view.clone();
    let agent = moved
        .agents
        .iter_mut()
        .find(|a| a.id.0 == "author-2")
        .expect("author-2 runs");
    agent.state_since_ms = agent.state_since_ms.map(|ms| ms - 60_000);
    show(&page, vcx, &moved, NOW);
    draw(vcx);
    let after = counts(&page, vcx);
    let one: BTreeSet<String> = ["agent:watch/author-2", "card:watch#3"]
        .map(String::from)
        .into();
    assert_eq!(
        drawn(&settled, &after),
        one,
        "author-2's row and its issue's card"
    );
    for id in ["nav", "header", "status"] {
        assert!(!changed(&settled, &after).contains(id), "{id} changed");
    }
    assert_eq!(notified.get(), 0, "the page itself was notified");

    for (mode, step) in [(ViewMode::Board, 1), (ViewMode::List, 2)] {
        vcx.update(|_, cx| {
            page.update(cx, |p, cx| {
                p.set_mode(mode);
                p.changed(cx);
            })
        });
        for _ in 0..4 {
            draw(vcx);
        }
        assert!(
            notified.get() > 0,
            "{mode:?}: a person's choice notifies the page"
        );
        notified.set(0);
        let was_at = NOW + (step - 1) * 60_000;
        let now = NOW + step * 60_000;
        let before = counts(&page, vcx);
        show(&page, vcx, &moved, now);
        draw(vcx);
        let after = counts(&page, vcx);
        let expected = differ(
            &shown(&mapped(&moved, was_at)),
            &shown(&mapped(&moved, now)),
        );
        let expected: BTreeSet<String> = expected
            .into_iter()
            .filter(|id| after.contains_key(id))
            .collect();
        assert!(
            expected.iter().any(|id| id.starts_with("agent:")),
            "{mode:?}: a minute changes some time: {expected:?}"
        );
        assert_eq!(
            drawn(&before, &after),
            expected,
            "{mode:?}: the parts that show a changed time"
        );
        let kept = ["nav", "header", "status"]
            .into_iter()
            .map(String::from)
            .chain(after.keys().filter(|id| id.starts_with("panel:")).cloned());
        for id in kept {
            assert!(
                !changed(&before, &after).contains(&id),
                "{mode:?}: {id} changed"
            );
        }
        assert_eq!(notified.get(), 0, "{mode:?}: the page itself was notified");
    }
}
