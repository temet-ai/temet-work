//! Corpus variants: pieces of what a session's runtime loads (its config
//! folder, its work folder and the stage brief) to add, replace or withhold,
//! declared in the machine file and named by the `variant` setting.

use std::collections::BTreeMap;

use crate::ids::ProjectId;
use crate::model::Role;
use crate::settings::Scope;
use crate::world::World;

/// The setting that names the variant a role's agents run.
pub const VARIANT: &str = "variant";

/// The most text a variant holds in all, in bytes. A variant's pieces travel
/// to the machine it runs on in one value of the program that builds its
/// folder, which the operating system limits.
pub const TEXT_LIMIT: usize = 100 * 1024;

/// Where a piece applies.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    /// A file in the session's config folder.
    Config,
    /// A file in the work folder.
    Work,
    /// A passage of the stage brief.
    Brief,
}

impl Place {
    /// The word the machine file uses.
    pub fn word(self) -> &'static str {
        match self {
            Self::Config => "config",
            Self::Work => "work",
            Self::Brief => "brief",
        }
    }
}

/// What a piece does.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Do {
    /// Adds text, or a file the corpus lacks.
    Add,
    /// Puts text in place of what is there.
    Replace,
    /// Takes what is there out.
    Withhold,
}

impl Do {
    /// The word the machine file uses.
    pub fn word(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Replace => "replace",
            Self::Withhold => "withhold",
        }
    }
}

/// One change to a session's corpus.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct Piece {
    /// Where it applies.
    #[serde(rename = "in")]
    pub place: Place,
    /// A path relative to the config folder or the work folder, or, for the
    /// brief, a passage's name ([`Passage`]).
    pub path: String,
    /// What it does.
    #[serde(rename = "do")]
    pub action: Do,
    /// The text to add or put in place; none for a withhold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// A variant the machine file declares: a name and its pieces.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct Variant {
    /// Its name, as the `variant` setting gives it.
    pub id: String,
    /// What it changes.
    pub pieces: Vec<Piece>,
}

impl Variant {
    /// Whether it changes the config folder or the work folder, which is what
    /// makes a folder for the session to run under. A variant with brief
    /// pieces only builds none.
    pub fn takes_folder(&self) -> bool {
        self.pieces.iter().any(|p| p.place != Place::Brief)
    }

    /// The pieces that apply at `place`.
    pub fn at(&self, place: Place) -> impl Iterator<Item = &Piece> {
        self.pieces.iter().filter(move |p| p.place == place)
    }

    /// Refuses a variant that cannot be run as it stands, naming the piece and
    /// why: missing or unwanted text, a path that is absolute, climbs out or
    /// names credentials or transcripts, an unknown passage, or too much text.
    pub fn check(&self) -> Result<(), String> {
        let mut total = 0usize;
        let mut paths = std::collections::BTreeSet::new();
        for (n, p) in self.pieces.iter().enumerate() {
            let at = format!(
                "variant {}, piece {} ({} {} {})",
                self.id,
                n + 1,
                p.place.word(),
                p.action.word(),
                p.path
            );
            let one_rule = p.place == Place::Brief && p.path.starts_with("rule:");
            match (p.action, &p.text) {
                (Do::Replace, _) if one_rule => {
                    return Err(format!("{at}: one rule is withheld or added, not replaced"));
                }
                (Do::Withhold, None) if one_rule => {
                    return Err(format!("{at}: a rule's withhold takes the rule's text"));
                }
                (Do::Withhold, Some(_)) if one_rule => {}
                (Do::Withhold, Some(_)) => {
                    return Err(format!("{at}: a withhold takes no text"));
                }
                (Do::Add | Do::Replace, None) => {
                    return Err(format!(
                        "{at}: {} takes text, inline or from a file",
                        p.action.word()
                    ));
                }
                _ => {}
            }
            let path = p
                .path
                .split('/')
                .filter(|s| !s.is_empty() && *s != ".")
                .collect::<Vec<_>>()
                .join("/");
            if !paths.insert((p.place, path)) {
                return Err(format!(
                    "{at}: a variant takes one change per path; combine its text in one piece"
                ));
            }
            total += p.text.as_deref().map_or(0, str::len);
            match p.place {
                Place::Brief => {
                    Passage::parse(&p.path).map_err(|why| format!("{at}: {why}"))?;
                    if p.path == "end" && p.action != Do::Add {
                        return Err(format!("{at}: the end passage can only be added to"));
                    }
                }
                Place::Config | Place::Work => {
                    path_refused(&p.path, p.place).map_err(|why| format!("{at}: {why}"))?;
                }
            }
        }
        if total > TEXT_LIMIT {
            return Err(format!(
                "variant {}: its pieces hold {total} bytes of text, over the {TEXT_LIMIT} a \
                 variant holds",
                self.id
            ));
        }
        Ok(())
    }

    /// The brief passages the variant changes.
    pub fn passages(&self) -> Passages {
        Passages(
            self.at(Place::Brief)
                .filter_map(|p| {
                    Passage::parse(&p.path)
                        .ok()
                        .map(|which| (which, p.action, p.text.clone().unwrap_or_default()))
                })
                .collect(),
        )
    }
}

/// The files a runtime keeps its sign-in in: no piece names one, since a
/// variant folder never holds a copy.
const CREDENTIALS: [&str; 2] = [".credentials.json", "auth.json"];

/// The folders a runtime keeps its sessions in, under its config folder: a
/// variant never moves them, since the readers of usage, limits and resumes
/// look for the session's transcripts there.
const SESSION_FOLDERS: [&str; 2] = ["projects", "sessions"];

/// Why `path` cannot be a piece's path, when it cannot.
fn path_refused(path: &str, place: Place) -> Result<(), String> {
    if path.trim().is_empty() {
        return Err("its path is empty".into());
    }
    if path.starts_with('/') || path.starts_with('~') || path.contains('\\') {
        return Err(format!("the path {path} is not relative"));
    }
    let parts: Vec<&str> = path
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    if parts.is_empty() {
        return Err("its path names no file".into());
    }
    if parts.contains(&"..") {
        return Err(format!("the path {path} climbs out of its folder with .."));
    }
    if place == Place::Config {
        if let Some(name) = parts.iter().find(|s| CREDENTIALS.contains(s)) {
            return Err(format!(
                "{name} holds a sign-in, which a variant never copies or changes"
            ));
        }
        if SESSION_FOLDERS.contains(&parts[0]) {
            return Err(format!(
                "{} is a session folder, where the session's transcripts live; a variant must \
                 not move them out of the reach of the usage, limit and resume readers",
                parts[0]
            ));
        }
    }
    Ok(())
}

/// A passage of the stage brief that a variant can withhold, replace or add to. Not passages: the
/// line naming the issue and its pull requests, the lists of checks, points and fixes, the
/// commands an agent reports its step with, and the STOP paragraph.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Passage {
    /// How to record a choice.
    Choices,
    /// How to record notes.
    Notes,
    /// How a reviewer reads the change.
    Review,
    /// The notes heard on the issue.
    Heard,
    /// A project's own text for the role, from its `[briefs]`.
    Project(ProjectId),
    /// The kept rules.
    Rules,
    /// One rule of the kept rules, `rule:N`: a withhold takes it out, an add puts it in;
    /// each carries the rule's text. A gate's variant names it ([`crate::gate`]).
    Rule(crate::ids::RuleId),
    /// A paragraph before STOP: add only.
    End,
}

/// The names of the passages, as docs/configuration.md lists them.
pub const PASSAGES: [&str; 7] = [
    "choices",
    "notes",
    "review",
    "heard",
    "project:ID",
    "rules",
    "end",
];

impl Passage {
    /// The passage a name stands for, or why it stands for none.
    pub fn parse(name: &str) -> Result<Self, String> {
        let list = || PASSAGES.join(", ");
        match name {
            "choices" => Ok(Self::Choices),
            "notes" => Ok(Self::Notes),
            "review" => Ok(Self::Review),
            "heard" => Ok(Self::Heard),
            "rules" => Ok(Self::Rules),
            "end" => Ok(Self::End),
            "issue" | "opening" => Err(format!(
                "{name} is the line that names the issue and its pull requests, which the \
                 loop's steps depend on and a variant never changes; the passages are {}",
                list()
            )),
            "checks" | "points" | "fixes" => Err(format!(
                "{name} is a list the agent acts on, which a variant never changes; the \
                 passages are {}",
                list()
            )),
            "command" | "commands" | "ready" | "report" => Err(format!(
                "{name} is a command an agent reports its step with, which a variant never \
                 changes; the passages are {}",
                list()
            )),
            "stop" | "STOP" => Err(format!(
                "STOP is a person's way to halt an agent, which a variant never changes; the \
                 passages are {}",
                list()
            )),
            other if other.starts_with("rule:") => other["rule:".len()..]
                .parse()
                .map(|n| Self::Rule(crate::ids::RuleId(n)))
                .map_err(|_| format!("{other} names no rule by its number, as rule:N")),
            other => match other.strip_prefix("project:") {
                Some(id) if !id.is_empty() && !id.contains(char::is_whitespace) => {
                    Ok(Self::Project(ProjectId::new(id)))
                }
                _ => Err(format!(
                    "{other} is not a passage of the brief; the passages are {}",
                    list()
                )),
            },
        }
    }
}

/// The brief passages a variant changes, each with what it does and its text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Passages(Vec<(Passage, Do, String)>);

impl Passages {
    /// The passages `pieces` change at the brief, as [`Variant::passages`] reads them.
    pub fn of(pieces: &[Piece]) -> Self {
        Variant {
            id: String::new(),
            pieces: pieces.to_vec(),
        }
        .passages()
    }
}

impl Passages {
    /// Whether none is changed.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The text of `which`, `original` in the brief as it stands, after the
    /// variant withholds, replaces or adds to it. `{issue}` in added or replaced
    /// text stands for the issue's id.
    pub fn shape(&self, which: &Passage, original: String, issue: Option<&str>) -> String {
        let mut text = original;
        for (how, new) in self.changes(which, issue) {
            text = match how {
                Do::Withhold => String::new(),
                Do::Replace => paragraph(&new),
                Do::Add => format!("{text}{}", paragraph(&new)),
            };
        }
        text
    }

    /// What the variant does to `which`, in order, each with its text where
    /// `{issue}` stands for the issue's id.
    pub fn changes(&self, which: &Passage, issue: Option<&str>) -> Vec<(Do, String)> {
        self.0
            .iter()
            .filter(|(p, _, _)| p == which)
            .map(|(_, how, new)| {
                let new = match issue {
                    Some(id) => new.replace("{issue}", id),
                    None => new.clone(),
                };
                (*how, new)
            })
            .collect()
    }

    /// Each rule the variant withholds or adds, with the rule's text, in order.
    pub fn rules(&self) -> Vec<(crate::ids::RuleId, Do, String)> {
        self.0
            .iter()
            .filter_map(|(p, how, text)| match p {
                Passage::Rule(id) => Some((*id, *how, text.clone())),
                _ => None,
            })
            .collect()
    }

    /// `rules`, the kept rules' texts, with each rule the variant names taken out or put
    /// in.
    pub fn rules_shaped(&self, mut rules: Vec<String>) -> Vec<String> {
        for (_, how, text) in self.rules() {
            match how {
                Do::Withhold => rules.retain(|r| *r != text),
                Do::Add if !rules.contains(&text) => rules.push(text),
                _ => {}
            }
        }
        rules
    }

    /// The paragraph a variant adds before STOP, if any.
    pub fn end(&self, issue: Option<&str>) -> String {
        self.shape(&Passage::End, String::new(), issue)
    }

    /// Each passage the variant changes, once, in the order it first names it.
    pub fn changed(&self) -> Vec<&Passage> {
        let mut out: Vec<&Passage> = Vec::new();
        for (p, _, _) in &self.0 {
            if !out.contains(&p) {
                out.push(p);
            }
        }
        out
    }
}

/// Where one passage of a brief sits in the brief's text, in bytes.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct Span {
    /// The passage's name, as a piece names it ([`PASSAGES`]).
    pub passage: String,
    /// Its first byte.
    pub start: usize,
    /// The byte after its last.
    pub end: usize,
}

impl Passage {
    /// The name a piece gives it ([`PASSAGES`]).
    pub fn name(&self) -> String {
        match self {
            Self::Choices => "choices".into(),
            Self::Notes => "notes".into(),
            Self::Review => "review".into(),
            Self::Heard => "heard".into(),
            Self::Project(id) => format!("project:{id}"),
            Self::Rules => "rules".into(),
            Self::Rule(id) => format!("rule:{}", id.0),
            Self::End => "end".into(),
        }
    }
}

/// Why `spans` do not mark passages of `text`, if they do not: each names a
/// passage and lies within it on character boundaries, after the one before.
pub fn spans_refused(text: &str, spans: &[Span]) -> Result<(), String> {
    let mut at = 0;
    for s in spans {
        Passage::parse(&s.passage).map_err(|why| format!("span {}: {why}", s.passage))?;
        if s.start < at || s.end < s.start || text.get(s.start..s.end).is_none() {
            return Err(format!(
                "span {} ({}..{}) is not within the brief's {} bytes on character boundaries, \
                 after the span before it",
                s.passage,
                s.start,
                s.end,
                text.len()
            ));
        }
        at = s.end;
    }
    Ok(())
}

/// `brief` with each span `passages` changes shaped as [`Passages::shape`]
/// shapes that passage at launch, and the spans moved to match; or why not:
/// the spans do not fit the brief, or a changed passage has none.
pub fn shaped(
    brief: &str,
    spans: &[Span],
    passages: &Passages,
    issue: Option<&str>,
) -> Result<(String, Vec<Span>), String> {
    spans_refused(brief, spans)?;
    for which in passages.changed() {
        if matches!(which, Passage::Rule(_)) {
            continue;
        }
        let name = which.name();
        if !spans.iter().any(|s| s.passage == name) {
            return Err(format!(
                "the recorded brief marks no passage {name}, so a piece cannot be put in it"
            ));
        }
    }
    let mut out = String::with_capacity(brief.len());
    let mut moved = Vec::with_capacity(spans.len());
    let mut at = 0;
    for s in spans {
        out.push_str(&brief[at..s.start]);
        let old = &brief[s.start..s.end];
        let which = Passage::parse(&s.passage)?;
        let start = out.len();
        let text = if passages.changes(&which, issue).is_empty() {
            old.to_string()
        } else {
            passages.shape(&which, old.to_string(), issue)
        };
        out.push_str(&if which == Passage::Rules {
            rules_lines(&text, passages)
        } else {
            text
        });
        moved.push(Span {
            passage: s.passage.clone(),
            start,
            end: out.len(),
        });
        at = s.end;
    }
    out.push_str(&brief[at..]);
    if !spans.iter().any(|s| s.passage == "rules") {
        let added: Vec<String> = passages
            .rules()
            .into_iter()
            .filter(|(_, how, _)| *how == Do::Add)
            .map(|(_, _, text)| format!("- {text}\n"))
            .collect();
        if !added.is_empty() {
            out.push_str("\n\nRules from overturned decisions:\n");
            out.push_str(&added.concat());
        }
    }
    Ok((out, moved))
}

/// The kept rules' passage `text` with each rule the variant withholds taken out and each
/// it adds put at its end, one `- RULE` line each.
fn rules_lines(text: &str, passages: &Passages) -> String {
    let mut out = text.to_string();
    for (_, how, rule) in passages.rules() {
        let line = format!("- {rule}\n");
        match how {
            Do::Withhold => out = out.replacen(&line, "", 1),
            Do::Add if !out.contains(&line) => out.push_str(&line),
            _ => {}
        }
    }
    out
}

/// `text` as a paragraph that ends with a blank line.
pub(crate) fn paragraph(text: &str) -> String {
    let t = text.trim_end();
    if t.is_empty() {
        String::new()
    } else {
        format!("{t}\n\n")
    }
}

/// A variant as an agent started under it, for the record: the variant's id
/// and, for each piece, where, what and the SHA-256 of its text, never the
/// text. A session's corpus record names it ([`crate::model::Agent::variant`]).
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct VariantUsed {
    /// The variant's id.
    pub id: String,
    /// Its pieces.
    pub pieces: Vec<PieceUsed>,
}

/// One piece of a variant an agent started under.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct PieceUsed {
    /// Where it applied.
    #[serde(rename = "in")]
    pub place: Place,
    /// Its path or passage.
    pub path: String,
    /// What it did.
    #[serde(rename = "do")]
    pub action: Do,
    /// The SHA-256 of its text, in hex; none for a withhold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

impl VariantUsed {
    /// The record of `variant`.
    pub fn of(variant: &Variant) -> Self {
        Self {
            id: variant.id.clone(),
            pieces: variant
                .pieces
                .iter()
                .map(|p| PieceUsed {
                    place: p.place,
                    path: p.path.clone(),
                    action: p.action,
                    digest: p.text.as_deref().map(digest),
                })
                .collect(),
        }
    }
}

/// The SHA-256 of `text`, in hex.
pub fn digest(text: &str) -> String {
    sha256(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// SHA-256 (FIPS 180-4), written out so the core, which the desktop app also
/// depends on, takes no hashing library for the one digest it needs.
fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut padded = data.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in padded.chunks(64) {
        let mut w = [0u32; 64];
        for (i, word) in block.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7]
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [
                t1.wrapping_add(t2),
                v[0],
                v[1],
                v[2],
                v[3].wrapping_add(t1),
                v[4],
                v[5],
                v[6],
            ];
        }
        for (a, b) in h.iter_mut().zip(v) {
            *a = a.wrapping_add(b);
        }
    }
    let mut out = [0u8; 32];
    for (chunk, word) in out.chunks_mut(4).zip(h) {
        chunk.copy_from_slice(&word.to_be_bytes());
    }
    out
}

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

    /// The variant `name` names: an offering's pieces for `offering-N`, a gate's change for
    /// `gate-N`, else the one the machine file declares under it.
    pub fn variant_named(&self, name: &str) -> Option<Variant> {
        name.strip_prefix("offering-")
            .and_then(|n| n.parse().ok())
            .and_then(|n| self.offerings.get(&crate::ids::OfferingId(n)))
            .and_then(crate::offering::Offering::as_variant)
            .or_else(|| {
                name.strip_prefix("gate-")
                    .and_then(|n| n.parse().ok())
                    .and_then(|n| self.gate_variant(crate::ids::GateId(n)))
            })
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

/// The declared variants, by id, as the world keeps them.
pub type Variants = BTreeMap<String, Variant>;

#[cfg(test)]
#[path = "variants_tests.rs"]
mod tests;
