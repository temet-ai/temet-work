//! The ordered, typed settings read for a single target.

use temet_work_model::settings::read::{SettingRow, Source};

use super::{ONLY_GLOBAL, ONLY_PROJECT, Scope, Target, specs};
use crate::World;
use crate::ids::GroupId;
use crate::model::{Role, Step};

/// The settings in declaration order, followed by the repository's flow facts.
pub fn settings_read(
    world: &World,
    target: &Target,
    role: Option<Role>,
) -> Result<Vec<SettingRow>, String> {
    let scope = crate::settings::scope_of(world, target)?;
    let chain = world.chain(&scope);
    let project = chain.iter().find_map(|(_, at)| {
        if let Scope::Project(p) = at {
            Some(p)
        } else {
            None
        }
    });
    let picked_role = role.unwrap_or(Role::Author);
    let chosen = if let Scope::Task(id) = &scope {
        let group = world
            .issues
            .get(id)
            .and_then(|i| world.stage_group(i, Step::of(picked_role)))
            .unwrap_or_else(|| GroupId::new(""));
        let selection = world.selection(&group, picked_role, Some(id));
        Some((group, selection))
    } else {
        None
    };
    let mut rows = Vec::new();
    for spec in specs() {
        if spec.key == "setup"
            || !chain.iter().any(|(level, _)| spec.levels.contains(level))
            || (spec.levels == ONLY_GLOBAL && !matches!(scope, Scope::Global))
            || (spec.levels == ONLY_PROJECT && !matches!(scope, Scope::Project(_)))
        {
            continue;
        }
        let effective = match spec.key {
            "runtime" | "model" | "effort" => chosen.as_ref().and_then(|(group, selected)| {
                world.selected_setting(&scope, picked_role, group, selected, spec.key)
            }),
            _ => world.resolve(&scope, role, spec.key).map(Source::resolved),
        };
        rows.push(SettingRow::new(
            spec.key,
            world.setting_default(spec.key),
            effective,
        ));
    }
    if let Some(project) = project {
        world.read_facts(project, &mut rows);
    }
    Ok(rows)
}
