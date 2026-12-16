//! The boundary rules between the core, the parts, the services, the conformance
//! crate and the front ends, checked from the workspace's manifests and sources
//! (`docs/architecture.md`).

mod each;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

const APP: &str = env!("CARGO_PKG_NAME");

/// Front ends draw the view data and may name UI libraries. None is a member of
/// this workspace: the desktop app is `app/`, a workspace of its own, checked by
/// `the_app_depends_on_the_core_only`.
const FRONT_ENDS: [&str; 0] = [];

/// Tools and services only parts know. No core crate names any of them, in code,
/// comments or tests.
const DOMAIN_WORDS: [&str; 10] = [
    "github", "gitlab", "jira", "linear", "herdr", "tmux", "claude", "codex", "mike", "slack",
];

/// UI libraries: only a front end may name one.
const UI_WORDS: [&str; 7] = [
    "gpui",
    "ratatui",
    "crossterm",
    "egui",
    "iced",
    "winit",
    "slint",
];

/// Database drivers and libraries: only [`DATABASE_SERVICE`] may depend on one,
/// so every SQL statement temet-work sends is in that one crate.
const DB_DRIVERS: [&str; 9] = [
    "sqlx",
    "tokio-postgres",
    "postgres-types",
    "deadpool-postgres",
    "bb8-postgres",
    "diesel",
    "rusqlite",
    "libsql",
    "sea-orm",
];

/// The parts whose shipped code still builds with the crate that holds the host: `mirror` for
/// the contract its services run, `store` for the names its services' tests take from it.
const HOST_USERS: [&str; 2] = ["mirror", "store"];

/// The most lines of Rust a core crate may hold, its tests included.
const MOST_LINES: usize = 60_000;

/// The service that serves the store part from a database.
const DATABASE_SERVICE: &str = "postgres";

/// Part names that are everyday words elsewhere: only their crate path counts.
const WORDS: [&str; 6] = ["store", "tracker", "runner", "harness", "notify", "mirror"];

#[derive(PartialEq)]
enum Kind {
    Core,
    Part,
    Service,
    /// The crate that runs each family's contract against every adapter.
    Conformance,
    /// The root package, or a crate in no folder of its own kind.
    Other,
}

struct Krate {
    name: String,
    dir: PathBuf,
    kind: Kind,
    /// Every dependency, of any kind.
    deps: Vec<String>,
    /// The dependencies a build of it links: not its dev or build ones.
    normal_deps: Vec<String>,
    /// Its dev-dependencies, which only its tests link.
    dev_deps: Vec<String>,
    /// For a service, the parts it serves: the features it turns on by default.
    serves: Vec<String>,
}

/// Each core crate with the core crates it may depend on, as
/// `[workspace.metadata.core]` in the root `Cargo.toml` lists them.
type Core = BTreeMap<String, Vec<String>>;

fn core() -> Core {
    let text = std::fs::read_to_string(root().join("Cargo.toml")).expect("Cargo.toml");
    let top: toml::Table = text.parse().expect("Cargo.toml is TOML");
    top["workspace"]["metadata"]["core"]
        .as_table()
        .expect("[workspace.metadata.core] is a table")
        .iter()
        .map(|(name, under)| {
            let under = under.as_array().expect("a core crate's list").iter();
            let name_of = |v: &toml::Value| v.as_str().expect("a crate's name").to_string();
            (name.clone(), under.map(name_of).collect())
        })
        .collect()
}

fn conformance() -> String {
    format!("{APP}-conformance")
}

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// The workspace's packages ([`read_workspace`]), read once.
fn workspace() -> &'static [Krate] {
    static READ: LazyLock<Vec<Krate>> = LazyLock::new(read_workspace);
    &READ
}

/// The workspace's packages, read from their manifests: the root package and every
/// member the root's `[workspace] members` names, each dependency named by its
/// package as `cargo metadata` names it.
fn read_workspace() -> Vec<Krate> {
    let manifest = |dir: &Path| -> toml::Table {
        let path = dir.join("Cargo.toml");
        std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
            .parse()
            .unwrap_or_else(|e| panic!("{} is TOML: {e}", path.display()))
    };
    let top = manifest(root());
    let core = core();
    let shared = top
        .get("workspace")
        .and_then(|w| w.get("dependencies"))
        .and_then(toml::Value::as_table)
        .cloned()
        .unwrap_or_default();
    let mut dirs = vec![root().to_path_buf()];
    for member in top["workspace"]["members"]
        .as_array()
        .expect("workspace members")
    {
        let member = member.as_str().expect("a member is a path");
        match member.strip_suffix("/*") {
            Some(parent) => {
                let mut inside: Vec<PathBuf> = std::fs::read_dir(root().join(parent))
                    .expect("a members folder")
                    .flatten()
                    .map(|e| e.path())
                    .filter(|d| d.join("Cargo.toml").is_file())
                    .collect();
                inside.sort();
                dirs.extend(inside);
            }
            None => dirs.push(root().join(member)),
        }
    }
    let package_of = |name: &str, spec: &toml::Value| -> String {
        let spec = if spec.get("workspace").and_then(toml::Value::as_bool) == Some(true) {
            shared.get(name).unwrap_or(spec)
        } else {
            spec
        };
        spec.get("package")
            .and_then(toml::Value::as_str)
            .unwrap_or(name)
            .to_string()
    };
    dirs.into_iter()
        .map(|dir| {
            let m = manifest(&dir);
            let name = m["package"]["name"]
                .as_str()
                .expect("a package name")
                .to_string();
            let folder = dir.parent().unwrap_or(&dir).to_path_buf();
            let kind = if core.contains_key(&name) {
                Kind::Core
            } else if name == conformance() {
                Kind::Conformance
            } else if folder == root().join("crates/parts") {
                Kind::Part
            } else if folder == root().join("crates/services") {
                Kind::Service
            } else {
                Kind::Other
            };
            let tables_of = |table: &str| -> Vec<&toml::Table> {
                let targets = m.get("target").and_then(toml::Value::as_table);
                std::iter::once(m.get(table))
                    .chain(
                        targets
                            .into_iter()
                            .flat_map(|t| t.values())
                            .map(|target| target.get(table)),
                    )
                    .filter_map(|t| t.and_then(toml::Value::as_table))
                    .collect()
            };
            let deps_of = |table: &str| -> Vec<String> {
                tables_of(table)
                    .into_iter()
                    .flatten()
                    .map(|(n, spec)| package_of(n, spec))
                    .collect()
            };
            let (normal_deps, dev_deps) = (deps_of("dependencies"), deps_of("dev-dependencies"));
            let mut deps = deps_of("build-dependencies");
            deps.extend(normal_deps.iter().chain(&dev_deps).cloned());
            Krate {
                deps,
                normal_deps,
                dev_deps,
                serves: m
                    .get("features")
                    .and_then(|f| f.get("default"))
                    .and_then(toml::Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|s| s.as_str().map(String::from))
                    .collect(),
                name,
                dir,
                kind,
            }
        })
        .collect()
}

/// The names of the workspace's crates of `kind`.
fn named(ws: &[Krate], kind: Kind) -> Vec<String> {
    ws.iter()
        .filter(|k| k.kind == kind)
        .map(|k| k.name.clone())
        .collect()
}

/// Files with their texts.
type Texts = &'static [(PathBuf, String)];

/// Every `.rs` file under `dir/src`, with its text.
fn sources(dir: &Path) -> Texts {
    rust_files(dir.join("src"))
}

/// Every `.rs` file under `folder`, with its text ([`read_rust_files`]), read once.
fn rust_files(folder: PathBuf) -> Texts {
    static READ: Mutex<BTreeMap<PathBuf, Texts>> = Mutex::new(BTreeMap::new());
    let mut read = READ.lock().unwrap_or_else(|e| e.into_inner());
    read.entry(folder)
        .or_insert_with_key(|folder| Vec::leak(read_rust_files(folder.clone())))
}

/// Every `.rs` file under `folder`, with its text.
fn read_rust_files(folder: PathBuf) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    let mut todo = vec![folder];
    while let Some(d) = todo.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            let path = e.path();
            if path.is_dir() {
                todo.push(path);
            } else if path.extension().is_some_and(|x| x == "rs") {
                out.push((
                    path.clone(),
                    std::fs::read_to_string(&path).unwrap_or_default(),
                ));
            }
        }
    }
    out
}

/// How a crate is named in code: its path (`tracker::`), and, for a part, its
/// name as a string unless that is an everyday word. A service's name is also a
/// program's (`claude`), so only its path counts.
fn names_of(krate: &str, part: bool) -> Vec<String> {
    let ident = krate.replace('-', "_");
    let mut names = vec![format!("{ident}::")];
    if part && !WORDS.contains(&krate) {
        names.push(format!("\"{krate}\""));
    }
    names
}

/// Whether `line` names a crate by `name`: a path (`tracker::`) not inside a
/// longer one (`crate::tracker::`, `my_tracker::`), or a quoted string.
fn names(line: &str, name: &str) -> bool {
    let inner = |c: char| c.is_ascii_alphanumeric() || c == '_';
    line.match_indices(name).any(|(at, _)| {
        let before = &line[..at];
        name.starts_with('"')
            || !(before.ends_with(inner)
                || before.ends_with("crate::")
                || before.ends_with("self::")
                || before.ends_with("super::"))
    })
}

/// Whether `text` has `word` with no letter, digit or `_` either side.
fn has_word(text: &str, word: &str) -> bool {
    let inner = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices(word)
        .any(|(at, _)| !text[..at].ends_with(inner) && !text[at + word.len()..].starts_with(inner))
}

/// Lines in `k`'s sources that contain any of `words`, ignoring case: anywhere
/// in the line, or as a whole word when `whole` is set.
fn lines_naming(k: &Krate, words: &[&str], whole: bool) -> Vec<String> {
    let mut found = Vec::new();
    for (path, text) in sources(&k.dir) {
        let lowered = text.to_lowercase();
        if !words.iter().any(|w| lowered.contains(w)) {
            continue;
        }
        for (n, (line, lower)) in text.lines().zip(lowered.lines()).enumerate() {
            for w in words {
                if if whole {
                    has_word(lower, w)
                } else {
                    lower.contains(w)
                } {
                    found.push(format!(
                        "{}:{}: {w}: {}",
                        path.display(),
                        n + 1,
                        line.trim()
                    ));
                }
            }
        }
    }
    found
}

/// What is wrong with the core's list for the crates of `ws`: a name it lists that is no
/// crate there, or not in `crates/<name>`, and a crate it lets one depend on unlisted.
fn core_list_faults(ws: &[Krate], core: &Core) -> Vec<String> {
    let mut found = Vec::new();
    if core.is_empty() {
        found.push("[workspace.metadata.core] lists no crate".to_string());
    }
    for (name, under) in core {
        let folder = name.strip_prefix(&format!("{APP}-")).unwrap_or_default();
        match ws.iter().find(|k| k.name == *name) {
            None => found.push(format!("{name} is no crate of the workspace")),
            Some(k) if k.dir != root().join("crates").join(folder) => {
                found.push(format!(
                    "{name} is in {}, and a core crate {APP}-NAME is in crates/NAME",
                    k.dir.display()
                ));
            }
            Some(_) => {}
        }
        for u in under.iter().filter(|u| !core.contains_key(*u)) {
            found.push(format!("{name} may depend on {u}, which is no core crate"));
        }
    }
    found
}

fn every_crate_is_the_core_a_part_or_a_service_in_its_folder() {
    let ws = workspace();
    let mut found = core_list_faults(ws, &core());
    for k in ws {
        let folder = k
            .dir
            .file_name()
            .and_then(|f| f.to_str())
            .unwrap_or_default();
        match k.kind {
            Kind::Core => {}
            Kind::Part | Kind::Service if folder != k.name => found.push(format!(
                "{} is in the folder {folder}, not {}",
                k.name, k.name
            )),
            Kind::Part | Kind::Service => {}
            Kind::Conformance if k.dir == root().join("crates/conformance") => {}
            Kind::Conformance => found.push(format!(
                "{} is in {}, not in crates/conformance",
                k.name,
                k.dir.display()
            )),
            Kind::Other if k.name == APP => {}
            Kind::Other => found.push(format!(
                "{} is in {}, not in crates/parts or crates/services",
                k.name,
                k.dir.display()
            )),
        }
    }
    assert!(
        named(ws, Kind::Part).len() > 1 && named(ws, Kind::Service).len() > 1,
        "the workspace has parts and services"
    );
    assert!(
        found.is_empty(),
        "a part is crates/parts/<name> and a service crates/services/<name>:\n{}",
        found.join("\n")
    );
}

/// Each dependency between crates of `ws`, of any kind, that a part or a core crate may
/// not have: a part depends on core crates only, and a core crate on the ones `core` lets it.
fn part_and_core_dependency_faults(ws: &[Krate], core: &Core) -> Vec<String> {
    let mut found = Vec::new();
    for k in ws {
        let ours = k.deps.iter().filter(|d| ws.iter().any(|o| o.name == **d));
        match k.kind {
            Kind::Part => found.extend(ours.filter(|d| !core.contains_key(*d)).map(|d| {
                format!(
                    "{} depends on {d}: parts meet only through the core",
                    k.name
                )
            })),
            Kind::Core => found.extend(
                ours.filter(|d| !core.get(&k.name).is_some_and(|under| under.contains(d)))
                    .map(|d| format!("{} depends on {d}", k.name)),
            ),
            _ => {}
        }
    }
    found
}

fn no_part_depends_on_another_and_core_depends_on_none() {
    let found = part_and_core_dependency_faults(workspace(), &core());
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// The core crates a part's shipped code may build with.
const FOR_PARTS: [&str; 2] = ["model", "world"];

/// Each part of `ws`, and the conformance crate, that builds with a core crate above
/// [`FOR_PARTS`] and is not in [`HOST_USERS`], and each name there that no longer does.
fn host_dependency_faults(ws: &[Krate], core: &Core) -> Vec<String> {
    let low = FOR_PARTS.map(|c| format!("{APP}-{c}"));
    let mut found = Vec::new();
    for k in ws
        .iter()
        .filter(|k| matches!(k.kind, Kind::Part | Kind::Conformance))
    {
        let high = k.normal_deps.iter();
        let high: Vec<_> = high
            .filter(|d| core.contains_key(*d) && !low.contains(d))
            .collect();
        let listed = HOST_USERS.contains(&k.name.as_str());
        if !listed {
            found.extend(
                high.iter()
                    .map(|d| format!("{} builds with {d}: only its tests may", k.name)),
            );
        } else if high.is_empty() {
            found.push(format!(
                "{} builds with no crate above the world: take it off HOST_USERS",
                k.name
            ));
        }
    }
    found
}

fn a_parts_shipped_code_builds_without_the_host() {
    let found = host_dependency_faults(workspace(), &core());
    assert!(found.is_empty(), "{}", found.join("\n"));
    let krate = |name: &str, normal: &[&str]| Krate {
        name: name.into(),
        dir: root().join("crates/parts").join(name),
        kind: Kind::Part,
        deps: Vec::new(),
        normal_deps: normal.iter().map(|d| d.to_string()).collect(),
        dev_deps: vec![format!("{APP}-core")],
        serves: Vec::new(),
    };
    let [world, command, host] = ["world", "command", "core"].map(|c| format!("{APP}-{c}"));
    let core: Core = [&world, &command, &host]
        .map(|c| (c.clone(), vec![]))
        .into();
    let ws = [
        krate("clacks", &[&world]),
        krate("post", &[&world, &command, "serde"]),
        krate("mirror", &[&host]),
        krate("store", &[&world]),
    ];
    assert_eq!(
        host_dependency_faults(&ws, &core),
        [
            format!("post builds with {command}: only its tests may"),
            "store builds with no crate above the world: take it off HOST_USERS".into(),
        ]
    );
}

/// Each crate of `lines` that holds more than [`MOST_LINES`].
fn size_faults(lines: &[(String, usize)]) -> Vec<String> {
    let over = lines.iter().filter(|(_, n)| *n > MOST_LINES);
    over.map(|(name, n)| format!("{name} holds {n} lines, over {MOST_LINES}"))
        .collect()
}

fn no_core_crate_grows_past_what_compiles_beside_the_others() {
    let ws = workspace();
    let lines: Vec<(String, usize)> = ws
        .iter()
        .filter(|k| k.kind == Kind::Core)
        .map(|k| {
            let files = rust_files(k.dir.join("src"));
            let tests = rust_files(k.dir.join("tests"));
            let all = files.iter().chain(tests);
            (
                k.name.clone(),
                all.map(|(_, text)| text.lines().count()).sum(),
            )
        })
        .collect();
    assert!(lines.iter().all(|(_, n)| *n > 0), "{lines:?}");
    let found = size_faults(&lines);
    assert!(
        found.is_empty(),
        "divide a core crate before it grows further:\n{}",
        found.join("\n")
    );
    let held = |n| [("clacks".to_string(), n)];
    assert!(size_faults(&held(MOST_LINES)).is_empty());
    assert_eq!(
        size_faults(&held(MOST_LINES + 1)),
        ["clacks holds 60001 lines, over 60000"]
    );
}

fn the_rules_hold_for_every_crate_of_a_core_of_several() {
    let name = |short: &str| format!("{APP}-{short}");
    let krate = |name: String, kind, folder: &str, deps: &[String], serves: &[&str]| Krate {
        dir: root().join(folder),
        name,
        kind,
        deps: deps.to_vec(),
        normal_deps: Vec::new(),
        dev_deps: Vec::new(),
        serves: serves.iter().map(|s| s.to_string()).collect(),
    };
    let (model, world, top) = (name("model"), name("world"), name("core"));
    let core: Core = [
        (model.clone(), vec![]),
        (world.clone(), vec![model.clone()]),
        (top.clone(), vec![model.clone(), world.clone()]),
    ]
    .into();
    let of = |model_deps: &[String], world_deps: &[String], part: &[String], service: &[String]| {
        vec![
            krate(model.clone(), Kind::Core, "crates/model", model_deps, &[]),
            krate(world.clone(), Kind::Core, "crates/world", world_deps, &[]),
            krate(
                top.clone(),
                Kind::Core,
                "crates/core",
                &[model.clone(), world.clone()],
                &[],
            ),
            krate(
                "clacks".into(),
                Kind::Part,
                "crates/parts/clacks",
                part,
                &[],
            ),
            krate("post".into(), Kind::Part, "crates/parts/post", &[], &[]),
            krate(
                "pigeon".into(),
                Kind::Service,
                "crates/services/pigeon",
                service,
                &["clacks"],
            ),
        ]
    };
    let under = [model.clone(), "serde".into()];
    let part = [model.clone(), world.clone(), top.clone()];
    let ws = of(&[], &under, &part, &["clacks".into()]);
    let none: [String; 0] = [];
    assert_eq!(core_list_faults(&ws, &core), none);
    assert_eq!(part_and_core_dependency_faults(&ws, &core), none);
    assert_eq!(service_dependency_faults(&ws), none);

    let ws = of(
        std::slice::from_ref(&world),
        &[top.clone(), "clacks".into(), "pigeon".into()],
        &[model.clone(), "post".into(), "pigeon".into()],
        &["clacks".into(), model.clone(), "post".into()],
    );
    assert_eq!(
        part_and_core_dependency_faults(&ws, &core),
        [
            format!("{model} depends on {world}"),
            format!("{world} depends on {top}"),
            format!("{world} depends on clacks"),
            format!("{world} depends on pigeon"),
            "clacks depends on post: parts meet only through the core".into(),
            "clacks depends on pigeon: parts meet only through the core".into(),
        ]
    );
    assert_eq!(
        service_dependency_faults(&ws),
        [
            format!("pigeon depends on {model}, and serves only [\"clacks\"]"),
            "pigeon depends on post, and serves only [\"clacks\"]".into(),
        ]
    );

    let mut listed = core;
    listed.insert(name("view"), vec![name("lantern")]);
    let mut ws = ws;
    ws[1].dir = root().join("crates/parts/world");
    assert_eq!(
        core_list_faults(&ws, &listed),
        [
            format!("{} is no crate of the workspace", name("view")),
            format!(
                "{} may depend on {}, which is no core crate",
                name("view"),
                name("lantern")
            ),
            format!(
                "{world} is in {}, and a core crate {APP}-NAME is in crates/NAME",
                ws[1].dir.display()
            ),
        ]
    );
    assert_eq!(
        core_list_faults(&ws, &Core::new()),
        ["[workspace.metadata.core] lists no crate"]
    );
}

/// Each service of `ws` that serves no part, or a part there is none of, or depends on a
/// crate of `ws` other than the parts it serves.
fn service_dependency_faults(ws: &[Krate]) -> Vec<String> {
    let parts = named(ws, Kind::Part);
    let ours: Vec<String> = ws.iter().map(|k| k.name.clone()).collect();
    let mut found = Vec::new();
    for k in ws.iter().filter(|k| k.kind == Kind::Service) {
        if k.serves.is_empty() {
            found.push(format!(
                "{} serves no part: its default features are none",
                k.name
            ));
        }
        for p in k.serves.iter().filter(|p| !parts.contains(p)) {
            found.push(format!(
                "{} has the default feature {p}, which is no part",
                k.name
            ));
        }
        for d in k
            .deps
            .iter()
            .filter(|d| ours.contains(d) && !k.serves.contains(d))
        {
            found.push(format!(
                "{} depends on {d}, and serves only {:?}",
                k.name, k.serves
            ));
        }
    }
    found
}

fn a_service_depends_on_the_parts_it_serves_only() {
    let found = service_dependency_faults(workspace());
    assert!(found.is_empty(), "{}", found.join("\n"));
}

fn a_service_serves_each_part_from_a_module_of_its_name() {
    let ws = workspace();
    let parts = named(ws, Kind::Part);
    let mut found = Vec::new();
    for k in ws.iter().filter(|k| k.kind == Kind::Service) {
        let lib = std::fs::read_to_string(k.dir.join("src/lib.rs")).unwrap_or_default();
        for p in &k.serves {
            let module = format!("#[cfg(feature = \"{p}\")]\npub mod {p};");
            if !lib.contains(&module) {
                found.push(format!("{}: src/lib.rs has no `{module}`", k.name));
            }
            let Ok(text) = std::fs::read_to_string(k.dir.join(format!("src/{p}.rs"))) else {
                found.push(format!("{}: it serves {p}, and has no src/{p}.rs", k.name));
                continue;
            };
            for other in parts.iter().filter(|o| *o != p) {
                for (n, line) in text.lines().enumerate() {
                    if names(line, &format!("{other}::")) {
                        found.push(format!("{}: src/{p}.rs:{}: names {other}", k.name, n + 1));
                    }
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "a service serves the part <p> from src/<p>.rs, behind its feature <p>, naming no other part:\n{}",
        found.join("\n")
    );
}

fn no_part_names_another_and_core_names_none() {
    let ws = workspace();
    let others: Vec<(String, bool)> = ws
        .iter()
        .filter(|k| matches!(k.kind, Kind::Part | Kind::Service))
        .map(|k| (k.name.clone(), k.kind == Kind::Part))
        .collect();
    let mut found = Vec::new();
    for k in ws
        .iter()
        .filter(|k| matches!(k.kind, Kind::Part | Kind::Core))
    {
        let files = sources(&k.dir);
        for (other, part) in others.iter().filter(|(o, _)| *o != k.name) {
            for (path, text) in files {
                for name in names_of(other, *part)
                    .into_iter()
                    .filter(|name| text.contains(name.as_str()))
                {
                    for (n, line) in text.lines().enumerate() {
                        if names(line, &name) {
                            found.push(format!(
                                "{}:{}: names {other} ({name})",
                                path.display(),
                                n + 1
                            ));
                        }
                    }
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "parts must not name each other or a service:\n{}",
        found.join("\n")
    );
}

fn core_names_no_tool_or_service() {
    let ws = workspace();
    let mut found = Vec::new();
    for k in ws.iter().filter(|k| k.kind == Kind::Core) {
        assert!(!sources(&k.dir).is_empty(), "{} has sources", k.name);
        found.extend(lines_naming(k, &DOMAIN_WORDS, false));
    }
    assert!(
        found.is_empty(),
        "the core names a tool or service:\n{}",
        found.join("\n")
    );
}

fn no_ui_library_outside_a_front_end() {
    let ws = workspace();
    let mut found = Vec::new();
    for k in ws.iter().filter(|k| !FRONT_ENDS.contains(&k.name.as_str())) {
        if k.name == APP {
            continue;
        }
        found.extend(lines_naming(k, &UI_WORDS, true));
        found.extend(
            k.deps
                .iter()
                .filter(|d| UI_WORDS.iter().any(|w| d.contains(w)))
                .map(|d| format!("{} depends on {d}", k.name)),
        );
    }
    assert!(
        found.is_empty(),
        "only a front end may use a UI library:\n{}",
        found.join("\n")
    );
}

fn only_a_test_takes_a_core_crates_fixtures() {
    let core = core();
    let mut found = Vec::new();
    for k in workspace() {
        let path = k.dir.join("Cargo.toml");
        let text = std::fs::read_to_string(&path).expect("a manifest");
        let manifest: toml::Table = text.parse().expect("a manifest is TOML");
        let table = |name: &str| manifest.get(name).and_then(toml::Value::as_table);
        let on = |spec: &toml::Value| {
            let features = spec.get("features").and_then(toml::Value::as_array);
            features.is_some_and(|f| f.iter().any(|f| f.as_str() == Some("fixture")))
        };
        for (name, spec) in table("dependencies").into_iter().flatten() {
            if core.contains_key(name) && on(spec) {
                found.push(format!("{} builds with {name}'s fixtures", k.name));
            }
        }
        for (feature, list) in table("features").into_iter().flatten() {
            let list = list.as_array().into_iter().flatten();
            for f in list.filter_map(toml::Value::as_str) {
                let of_core = f
                    .strip_suffix("/fixture")
                    .is_some_and(|c| core.contains_key(c));
                if of_core && !(feature == "fixture" && core.contains_key(&k.name)) {
                    found.push(format!("{}'s feature {feature} turns on {f}", k.name));
                }
            }
        }
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}

fn the_scorers_of_every_core_crate_are_kept_from_an_analyst() {
    let hidden = temet_work_core::offering::SCORER_PATHS;
    let mut want = Vec::new();
    for k in workspace().iter().filter(|k| k.kind == Kind::Core) {
        let folder = k
            .dir
            .strip_prefix(root())
            .expect("a crate of this repository");
        for module in [
            "scores",
            "trend",
            "cases",
            "experiment",
            "offering",
            "replay",
        ] {
            let path = folder.join("src").join(module).with_extension("rs");
            if root().join(&path).exists() {
                want.push(path.to_str().expect("a plain path").to_string());
            }
        }
    }
    assert!(want.len() >= 6, "{want:?}");
    for path in &want {
        assert!(hidden.contains(&path.as_str()), "SCORER_PATHS lacks {path}");
    }
    for path in hidden {
        assert!(
            root().join(path).exists(),
            "SCORER_PATHS names {path}, which is gone"
        );
    }
}

/// Each crate of `ws` other than [`DATABASE_SERVICE`] that depends on a
/// database driver, with the driver.
fn database_drivers_outside_the_service(ws: &[Krate]) -> Vec<String> {
    ws.iter()
        .filter(|k| k.name != DATABASE_SERVICE)
        .flat_map(|k| {
            k.deps
                .iter()
                .filter(|d| DB_DRIVERS.contains(&d.as_str()))
                .map(move |d| format!("{} depends on {d}", k.name))
        })
        .collect()
}

fn only_the_postgres_service_uses_a_database_driver() {
    let found = database_drivers_outside_the_service(workspace());
    assert!(
        found.is_empty(),
        "only {DATABASE_SERVICE} may use a database driver:\n{}",
        found.join("\n")
    );
    let manifest = std::fs::read_to_string(root().join("Cargo.toml")).expect("Cargo.toml");
    let table: toml::Table = manifest.parse().expect("Cargo.toml is TOML");
    let features = table["workspace"]["dependencies"]["sqlx"]["features"]
        .as_array()
        .expect("sqlx's features");
    assert!(
        features
            .iter()
            .any(|f| f.as_str() == Some("tls-rustls-ring-webpki")),
        "every build connects to a database over TLS: {features:?}"
    );
}

fn a_part_that_depends_on_a_database_driver_is_found() {
    let krate = |name: &str, kind, deps: &[&str]| Krate {
        name: name.into(),
        dir: root().join("crates/parts").join(name),
        kind,
        deps: deps.iter().map(|d| d.to_string()).collect(),
        normal_deps: Vec::new(),
        dev_deps: Vec::new(),
        serves: Vec::new(),
    };
    let ws = [
        krate("ledger", Kind::Part, &["temet-work-core", "sqlx", "serde"]),
        krate(DATABASE_SERVICE, Kind::Service, &["sqlx", "store"]),
        krate("store", Kind::Part, &["temet-work-core"]),
    ];
    assert_eq!(
        database_drivers_outside_the_service(&ws),
        ["ledger depends on sqlx"]
    );
}

fn the_root_registers_each_part_and_service_behind_its_feature() {
    let ws = workspace();
    let manifest = std::fs::read_to_string(root().join("Cargo.toml")).expect("Cargo.toml");
    let table: toml::Table = manifest.parse().expect("Cargo.toml is TOML");
    let shared = &table["workspace"]["dependencies"];
    let lib = std::fs::read_to_string(root().join("src/lib.rs")).expect("src/lib.rs");
    let mut want: Vec<(String, String)> = named(ws, Kind::Part)
        .into_iter()
        .map(|p| (p.clone(), format!("{p} = [\"dep:{p}\"]")))
        .collect();
    for k in ws.iter().filter(|k| k.kind == Kind::Service) {
        let s = &k.name;
        for p in &k.serves {
            want.push((
                format!("{p}-{s}"),
                format!("{p}-{s} = [\"{p}\", \"{s}/{p}\"]"),
            ));
        }
        assert_eq!(
            shared[s.as_str()]
                .get("default-features")
                .and_then(toml::Value::as_bool),
            Some(false),
            "Cargo.toml: [workspace.dependencies] {s} needs `default-features = false`, \
             or every build has every part it serves"
        );
    }
    for (feature, line) in want {
        assert!(
            manifest.contains(&line),
            "Cargo.toml: the feature `{line}` is missing"
        );
        assert!(
            lib.contains(&format!("#[cfg(feature = \"{feature}\")]")),
            "src/lib.rs: {feature} is not registered behind `#[cfg(feature = \"{feature}\")]`"
        );
    }
}

fn the_conformance_crate_tests_the_parts_and_services_and_nothing_uses_it() {
    let ws = workspace();
    let kind_of = |name: &str| ws.iter().find(|k| k.name == name).map(|k| &k.kind);
    let c = ws
        .iter()
        .find(|k| k.kind == Kind::Conformance)
        .expect("the conformance crate");
    let mut found = Vec::new();
    for d in &c.normal_deps {
        if matches!(kind_of(d), Some(k) if !matches!(k, Kind::Core | Kind::Part)) {
            found.push(format!(
                "{} depends on {d}: its checks use the core and the parts only",
                c.name
            ));
        }
    }
    for d in &c.dev_deps {
        if matches!(kind_of(d), Some(k) if !matches!(k, Kind::Core | Kind::Part | Kind::Service)) {
            found.push(format!(
                "{} dev-depends on {d}: its tests run the parts and services only",
                c.name
            ));
        }
    }
    for k in ws
        .iter()
        .filter(|k| k.deps.contains(&c.name) && k.name != APP)
    {
        found.push(format!("{} depends on {}", k.name, c.name));
    }
    let manifest = std::fs::read_to_string(root().join("Cargo.toml")).expect("Cargo.toml");
    let table: toml::Table = manifest.parse().expect("Cargo.toml is TOML");
    let features = table.get("features").and_then(toml::Value::as_table);
    for (feature, turns_on) in features.into_iter().flatten() {
        for f in turns_on
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| f.as_str())
        {
            if f.ends_with("/fixture") {
                found.push(format!("Cargo.toml: the feature {feature} turns on {f}"));
            }
        }
    }
    let tables = [
        table.get("dependencies"),
        table.get("workspace").and_then(|w| w.get("dependencies")),
    ];
    for deps in tables
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_table)
    {
        for (name, spec) in deps {
            let on = spec.get("features").and_then(toml::Value::as_array);
            if on
                .into_iter()
                .flatten()
                .any(|f| f.as_str() == Some("fixture"))
            {
                found.push(format!(
                    "Cargo.toml: {name} is taken with its fixture feature"
                ));
            }
        }
    }
    assert!(
        found.is_empty(),
        "the conformance crate depends on the core and the parts, tests the parts and \
         services, and no build of temet-work has a stand-in in it:\n{}",
        found.join("\n")
    );
}

fn the_app_depends_on_the_core_only() {
    let text = std::fs::read_to_string(root().join("app/Cargo.toml")).expect("app/Cargo.toml");
    let manifest: toml::Table = text.parse().expect("app/Cargo.toml is TOML");
    assert!(
        manifest.contains_key("workspace"),
        "app/Cargo.toml needs its own [workspace] table, so the main workspace does not build its UI library"
    );
    let members: Vec<String> = workspace().iter().map(|k| k.name.clone()).collect();
    let allowed = core();
    let mut found = Vec::new();
    for table in ["dependencies", "dev-dependencies", "build-dependencies"] {
        let Some(deps) = manifest.get(table).and_then(toml::Value::as_table) else {
            continue;
        };
        for (name, spec) in deps {
            let package = spec
                .get("package")
                .and_then(toml::Value::as_str)
                .unwrap_or(name);
            let path = spec.get("path").and_then(toml::Value::as_str);
            let registry = spec.is_str() || (path.is_none() && spec.get("version").is_some());
            let ours = !registry
                && (members.iter().any(|m| m == package)
                    || package.starts_with(&format!("{APP}-"))
                    || path.is_some());
            if ours && !allowed.contains_key(package) {
                found.push(format!("[{table}] {name}"));
            }
        }
    }
    assert!(
        found.is_empty(),
        "the app may depend on the core's crates only:\n{}",
        found.join("\n")
    );
}

#[test]
fn the_workspace_keeps_the_core_parts_services_and_front_ends_apart() {
    each::cases!(
        every_crate_is_the_core_a_part_or_a_service_in_its_folder,
        no_part_depends_on_another_and_core_depends_on_none,
        a_parts_shipped_code_builds_without_the_host,
        no_core_crate_grows_past_what_compiles_beside_the_others,
        the_rules_hold_for_every_crate_of_a_core_of_several,
        a_service_depends_on_the_parts_it_serves_only,
        a_service_serves_each_part_from_a_module_of_its_name,
        no_part_names_another_and_core_names_none,
        core_names_no_tool_or_service,
        no_ui_library_outside_a_front_end,
        only_a_test_takes_a_core_crates_fixtures,
        the_scorers_of_every_core_crate_are_kept_from_an_analyst,
        only_the_postgres_service_uses_a_database_driver,
        a_part_that_depends_on_a_database_driver_is_found,
        the_root_registers_each_part_and_service_behind_its_feature,
        the_conformance_crate_tests_the_parts_and_services_and_nothing_uses_it,
        the_app_depends_on_the_core_only,
    );
}
