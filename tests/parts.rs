//! The boundary rules, checked:
//!
//! - every crate but the core is a part, in `crates/parts/<name>`, a service,
//!   in `crates/services/<name>`, or the conformance crate, in
//!   `crates/conformance`;
//! - the conformance crate depends on the core and the parts, tests the parts
//!   and services, and nothing but the root package, for `temet-work ext
//!   test`, depends on it; no build turns on a service's stand-ins (its
//!   `fixture` feature);
//! - no part depends on another part or on a service, and the core depends on
//!   none;
//! - a service depends on the parts it serves only, and serves each from a
//!   module of the part's name, behind a feature of that name, that names no
//!   other part;
//! - no part names another, and the core names no tool or service;
//! - no UI library is named outside a front end;
//! - the root package registers each part, and each service in each part it
//!   serves, behind its own feature, and takes a service with none of its parts
//!   on;
//! - the desktop app, `app/`, is a workspace of its own and depends on the core
//!   only.
//!
//! A part is one job of the loop, such as the tracker or the harness. A service
//! is one outside tool, serving each part it can: `github` serves the tracker
//! (`github::tracker`) and the code host (`github::codehost`), and its features
//! `tracker` and `codehost` are the parts it serves.

use std::path::{Path, PathBuf};

const APP: &str = env!("CARGO_PKG_NAME");

/// Front ends draw the view data and may name UI libraries. None is a member of
/// this workspace: the desktop app is `app/`, a workspace of its own, checked by
/// `the_app_depends_on_the_core_only`.
const FRONT_ENDS: [&str; 0] = [];

/// Tools and services only parts know. The core names none of them, in code,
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

fn core() -> String {
    format!("{APP}-core")
}

fn conformance() -> String {
    format!("{APP}-conformance")
}

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// The workspace's packages, read from their manifests: the root package and
/// every member the root's `[workspace] members` names, with a `*` standing for
/// each folder inside. A dependency is named by its package, in every table of
/// dependencies, as `cargo metadata` names it.
fn workspace() -> Vec<Krate> {
    let manifest = |dir: &Path| -> toml::Table {
        let path = dir.join("Cargo.toml");
        std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
            .parse()
            .unwrap_or_else(|e| panic!("{} is TOML: {e}", path.display()))
    };
    let top = manifest(root());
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
            let kind = if name == core() {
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
            // A table of dependencies, for every target and for each one.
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

/// Every `.rs` file under `dir/src`, with its text.
fn sources(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    let mut todo = vec![dir.join("src")];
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
        // Lowered once per file, and a file that holds none of the words
        // anywhere is not read line by line.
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

#[test]
fn every_crate_is_the_core_a_part_or_a_service_in_its_folder() {
    let ws = workspace();
    let mut found = Vec::new();
    for k in &ws {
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
        named(&ws, Kind::Part).len() > 1 && named(&ws, Kind::Service).len() > 1,
        "the workspace has parts and services"
    );
    assert!(
        found.is_empty(),
        "a part is crates/parts/<name> and a service crates/services/<name>:\n{}",
        found.join("\n")
    );
}

#[test]
fn no_part_depends_on_another_and_core_depends_on_none() {
    let ws = workspace();
    let ours: Vec<String> = ws.iter().map(|k| k.name.clone()).collect();
    let mut found = Vec::new();
    for k in ws.iter().filter(|k| k.kind == Kind::Part) {
        for d in k.deps.iter().filter(|d| ours.contains(d) && **d != core()) {
            found.push(format!(
                "{} depends on {d}: parts meet only through {}",
                k.name,
                core()
            ));
        }
    }
    let c = ws.iter().find(|k| k.kind == Kind::Core).expect("the core");
    for d in c.deps.iter().filter(|d| ours.contains(d)) {
        found.push(format!("{} depends on {d}", c.name));
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}

#[test]
fn a_service_depends_on_the_parts_it_serves_only() {
    let ws = workspace();
    let parts = named(&ws, Kind::Part);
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
    assert!(found.is_empty(), "{}", found.join("\n"));
}

#[test]
fn a_service_serves_each_part_from_a_module_of_its_name() {
    let ws = workspace();
    let parts = named(&ws, Kind::Part);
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

#[test]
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
        // Each file is read once, not once for each other crate.
        let files = sources(&k.dir);
        for (other, part) in others.iter().filter(|(o, _)| *o != k.name) {
            for (path, text) in &files {
                // A file that holds the name nowhere is not read line by line.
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

#[test]
fn core_names_no_tool_or_service() {
    let ws = workspace();
    let core = ws.iter().find(|k| k.kind == Kind::Core).expect("the core");
    let found = lines_naming(core, &DOMAIN_WORDS, false);
    assert!(
        found.is_empty(),
        "{} names a tool or service:\n{}",
        core.name,
        found.join("\n")
    );
}

#[test]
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

#[test]
fn only_the_postgres_service_uses_a_database_driver() {
    let found = database_drivers_outside_the_service(&workspace());
    assert!(
        found.is_empty(),
        "only {DATABASE_SERVICE} may use a database driver:\n{}",
        found.join("\n")
    );
}

#[test]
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
        krate("ledger", Kind::Part, &[core().as_str(), "sqlx", "serde"]),
        krate(DATABASE_SERVICE, Kind::Service, &["sqlx", "store"]),
        krate("store", Kind::Part, &[core().as_str()]),
    ];
    assert_eq!(
        database_drivers_outside_the_service(&ws),
        ["ledger depends on sqlx"]
    );
}

#[test]
fn the_root_registers_each_part_and_service_behind_its_feature() {
    let ws = workspace();
    let manifest = std::fs::read_to_string(root().join("Cargo.toml")).expect("Cargo.toml");
    let table: toml::Table = manifest.parse().expect("Cargo.toml is TOML");
    let shared = &table["workspace"]["dependencies"];
    let lib = std::fs::read_to_string(root().join("src/lib.rs")).expect("src/lib.rs");
    let mut want: Vec<(String, String)> = named(&ws, Kind::Part)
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

#[test]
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
    // The root package alone may take its checks, for `temet-work ext test`,
    // which runs them through the bridge against an extension.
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

#[test]
fn the_app_depends_on_the_core_only() {
    let text = std::fs::read_to_string(root().join("app/Cargo.toml")).expect("app/Cargo.toml");
    let manifest: toml::Table = text.parse().expect("app/Cargo.toml is TOML");
    assert!(
        manifest.contains_key("workspace"),
        "app/Cargo.toml needs its own [workspace] table, so the main workspace does not build its UI library"
    );
    let members: Vec<String> = workspace().into_iter().map(|k| k.name).collect();
    let allowed = [core()];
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
            // A crate from the registry is not ours, whatever its name: the
            // app's `notify` is the file watcher, not the notify part.
            let registry = spec.is_str() || (path.is_none() && spec.get("version").is_some());
            let ours = !registry
                && (members.iter().any(|m| m == package)
                    || package.starts_with(&format!("{APP}-"))
                    || path.is_some());
            if ours && !allowed.iter().any(|a| a == package) {
                found.push(format!("[{table}] {name}"));
            }
        }
    }
    assert!(
        found.is_empty(),
        "the app may depend on {} only:\n{}",
        allowed.join(" and "),
        found.join("\n")
    );
}
