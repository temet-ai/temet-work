//! Resolve a folder outside the listed checkouts with a single origin read.

use super::{Answer, MachineId, Program, ProjectId, Role, Runners, Scope, World};
use std::collections::BTreeSet;
use std::time::Duration;

const ORIGIN: &str = r#"export LC_ALL=C GIT_TERMINAL_PROMPT=0 GIT_OPTIONAL_LOCKS=0
if url=$(git -C "$1" remote get-url origin 2>&1); then
  printf '%s\n' "$url"
  exit 0
fi
case "$url" in
  'fatal: not a git repository'*|'error: No such remote '*|'fatal: No such remote '*) exit 0 ;;
  *) exit 1 ;;
esac"#;

pub(super) fn key(address: &str) -> Option<(String, String)> {
    let address = address.trim().split(['?', '#']).next()?;
    let (host, path) = if let Some((scheme, rest)) = address.split_once("://") {
        let (authority, path) = rest.split_once('/')?;
        let host = authority.rsplit('@').next()?;
        let standard = match scheme.to_ascii_lowercase().as_str() {
            "http" => ":80",
            "https" => ":443",
            "ssh" | "git+ssh" => ":22",
            "git" => ":9418",
            _ => return None,
        };
        (host.strip_suffix(standard).unwrap_or(host), path)
    } else {
        let (authority, path) = address.split_once(':')?;
        (authority.rsplit('@').next()?, path)
    };
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    if host.is_empty()
        || path.is_empty()
        || host.contains('/')
        || host.chars().any(char::is_whitespace)
        || address.contains(['\n', '\r'])
    {
        return None;
    }
    Some((host.to_ascii_lowercase(), path.to_ascii_lowercase()))
}

impl Runners {
    pub(super) fn project_of(
        &self,
        world: &World,
        machine: &MachineId,
        path: &str,
    ) -> Result<Answer, String> {
        let index = self.pick(world, &Scope::Global, Role::Author)?;
        let runner = self.reader(index, "exec")?;
        let machine = world.reached().host(machine)?;
        let known: Vec<_> = world
            .clone_addresses
            .iter()
            .filter(|(id, _)| world.projects.get(*id).is_some_and(|p| !p.leaving))
            .filter_map(|(id, url)| Some((id.clone(), key(url)?)))
            .collect();
        let program = Program {
            argv: vec![
                "sh".into(),
                "-c".into(),
                ORIGIN.into(),
                "project-of".into(),
                path.into(),
            ],
            env: Vec::new(),
        };
        Ok(Answer::Later(Box::new(move || {
            let probe = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                runner.exec_within(machine.as_deref(), &program, Duration::from_secs(10))
            }));
            let Ok(Ok(origin)) = probe else {
                return Err(
                    "could not read the folder's Git origin on the requested machine".into(),
                );
            };
            let Some(origin) = key(&origin) else {
                return Ok("none\n".into());
            };
            let matches: BTreeSet<ProjectId> = known
                .into_iter()
                .filter_map(|(id, address)| (address == origin).then_some(id))
                .collect();
            if matches.len() > 1 {
                let names = matches.into_iter().map(|p| p.0).collect::<Vec<_>>();
                return Err(format!(
                    "more than one project matches this origin: {}",
                    names.join(", ")
                ));
            }
            Ok(matches
                .into_iter()
                .next()
                .map_or_else(|| "none\n".into(), |p| format!("{p}\n")))
        })))
    }
}

#[test]
fn project_of_probes_the_requested_machine_once() {
    use crate::fake::{Call, FakeRunner};
    use temet_work_world::{Command, Event, Part};
    let watch = ProjectId::new("watch");
    let mut w = World::default();
    let register = |w: &mut World, id: ProjectId| {
        w.apply(&Event::ProjectAdded {
            project: id.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        });
        w.clone_addresses
            .insert(id, "https://watch.invalid/ankh-morpork/watch.git".into());
    };
    register(&mut w, watch);
    let path = "/srv/night watch; false";
    for (address, expected) in [
        ("https://watch.invalid/ankh-morpork/watch.git\n", "watch"),
        (
            "ssh://vimes@WATCH.invalid:22/ankh-morpork/watch.git/",
            "watch",
        ),
        ("git@watch.invalid:ankh-morpork/watch.git", "watch"),
        ("https://vimes@watch.invalid/ankh-morpork/watch", "watch"),
        ("https://guild.invalid/ankh-morpork/watch.git", "none"),
        ("", "none"),
        ("unreachable", "failure"),
        ("ambiguous", "ambiguity"),
    ] {
        let fake = match address {
            "unreachable" => FakeRunner::default().exec_fails(super::RunnerError::Other(
                "failed for vimes@watch.invalid".into(),
            )),
            "ambiguous" => {
                register(&mut w, ProjectId::new("night"));
                FakeRunner::default().prints("-c", "git@watch.invalid:ankh-morpork/watch.git")
            }
            _ => FakeRunner::default().prints("-c", address),
        };
        let calls = fake.calls();
        let mut part = Runners::default();
        part.add_acting(Box::new(fake), ["exec".into()].into());
        let command = Command::ProjectOf {
            machine: MachineId::new("pseudopolis"),
            path: path.into(),
        };
        let held = part.read(&w, &command).expect("runner").expect("deferred");
        assert!(matches!(held, Answer::Later(_)));
        let refused = temet_work_world::reading::within(|| part.read(&w, &command));
        assert_eq!(
            refused.expect("runner").expect_err("read only"),
            "the runner fake lists runner.exec in its acts, the calls that change something, and \
             this run is read only"
        );
        let answer = part.read(&w, &command).expect("runner").expect("deferred");
        assert!(matches!(answer, Answer::Later(_)));
        assert!(calls.lock().unwrap().is_empty());
        let result = answer.wait();
        match expected {
            "failure" => {
                let why = result.expect_err("failure");
                assert!(!why.contains("vimes") && !why.contains(".invalid"));
            }
            "ambiguity" => {
                let why = result.expect_err("two matches");
                assert!(
                    why.contains("night") && why.contains("watch") && !why.contains(".invalid")
                );
            }
            _ => assert_eq!(result.expect("answer").trim(), expected, "{address}"),
        }
        let calls = calls.lock().unwrap();
        let [Call::Exec { machine, program }] = calls.as_slice() else {
            panic!("expected one call")
        };
        assert_eq!(machine.as_deref(), Some("pseudopolis"));
        assert_eq!(program.argv.last().map(String::as_str), Some(path));
        assert!(!program.argv[2].contains(path));
    }
}
