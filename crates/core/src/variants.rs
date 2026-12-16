//! Corpus variants: pieces of what a session's runtime loads (its config
//! folder, its work folder and the stage brief) to add, replace or withhold,
//! declared in the machine file and named by the `variant` setting.

pub use temet_work_model::variants::{
    Do, PASSAGES, Passage, Passages, Piece, PieceUsed, Place, Span, TEXT_LIMIT, VARIANT, Variant,
    VariantUsed, Variants, digest, shaped, spans_refused,
};

use crate::model::Role;
use crate::settings::Scope;
use crate::world::World;

impl World {
    /// The name of the variant the `variant` setting gives an agent of `role`
    /// over `scope`'s chain, nearest level first and the role's own value first,
    /// or an experiment's ([`crate::experiment`]). `None` when nothing sets one.
    pub fn variant_for(&self, scope: &Scope, role: Role) -> Option<String> {
        let at_level = |at: &Scope| {
            self.settings
                .get(&(at.clone(), Some(role), VARIANT.to_string()))
                .or_else(|| self.settings.get(&(at.clone(), None, VARIANT.to_string())))
                .map(|e| e.value.to_string().trim().to_string())
                .filter(|n| !n.is_empty())
        };
        let experiment = || match scope {
            Scope::Task(issue) => self.experiment_value(issue, role, VARIANT).map(|(n, _)| n),
            _ => None,
        };
        let chain = self.chain(scope);
        let (task, rest) = match chain.split_first() {
            Some(((crate::settings::Level::Task, at), rest)) => (Some(at), rest),
            _ => (None, chain.as_slice()),
        };
        task.and_then(at_level)
            .or_else(experiment)
            .or_else(|| rest.iter().find_map(|(_, at)| at_level(at)))
    }

    /// The variant an agent of `role` over `scope` runs: the declared one the
    /// setting names. `None` when none is named or the one named is no longer
    /// declared ([`World::check_variants`]).
    pub fn variant_of(&self, scope: &Scope, role: Role) -> Option<Variant> {
        let name = self.variant_for(scope, role)?;
        self.variant_named(&name)
    }

    /// The variant `name` names: an offering's pieces for `offering-N`, else the one
    /// the machine file declares under it.
    pub fn variant_named(&self, name: &str) -> Option<Variant> {
        name.strip_prefix("offering-")
            .and_then(|n| n.parse().ok())
            .and_then(|n| self.offerings.get(&crate::ids::OfferingId(n)))
            .and_then(crate::offering::Offering::as_variant)
            .or_else(|| self.variants.get(name).cloned())
    }

    /// The folder `variant`'s config folder is built in for `agent`, when it
    /// has config or work pieces and the daemon keeps a folder of them
    /// ([`World::variant_folders`]).
    pub(crate) fn variant_folder_of(
        &self,
        variant: Option<&Variant>,
        agent: &crate::ids::AgentId,
    ) -> Option<std::path::PathBuf> {
        variant
            .filter(|v| v.takes_folder())
            .and(self.variant_folders.as_ref())
            .map(|f| f.join(&agent.0))
    }

    /// Refuses a `variant` value that names a variant the machine file does
    /// not declare.
    pub fn check_variants(&self, key: &str, value: &str) -> Result<(), String> {
        if key != VARIANT {
            return Ok(());
        }
        let name = value.trim();
        if name.is_empty() {
            return Err(format!("{key} takes the name of a variant"));
        }
        if self.variants.contains_key(name) {
            return Ok(());
        }
        let declared: Vec<&str> = self.variants.keys().map(String::as_str).collect();
        Err(format!(
            "{key} names variant {name}, which the machine file does not declare; it declares: {}",
            if declared.is_empty() {
                "none".to_string()
            } else {
                declared.join(", ")
            }
        ))
    }

    /// Whether an agent started under `last` may be resumed by an agent that
    /// would run `now`: the same variant by its id and by the digest of each
    /// piece. A session never carries on under a different corpus.
    pub(crate) fn same_variant(last: Option<&VariantUsed>, now: Option<&Variant>) -> bool {
        match (last, now) {
            (None, None) => true,
            (Some(last), Some(now)) => *last == VariantUsed::of(now),
            _ => false,
        }
    }
}

#[cfg(test)]
#[path = "variants_tests.rs"]
mod tests;
