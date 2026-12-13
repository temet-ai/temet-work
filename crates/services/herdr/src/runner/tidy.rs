use super::{
    BTreeMap, Duration, Herdr, OWNER, Program, Runner, RunnerError, Value, app_labels, json,
};
use ::runner::tidy::{Action, Item, Terminal, Terminals};

const HELPER: &str = include_str!("tidy.py");

fn invalid() -> RunnerError {
    RunnerError::Other("cannot verify terminal inventory".into())
}

pub(super) fn remote_core(
    list: &Value,
    machine: &str,
    address: &str,
    launch: &str,
) -> Option<String> {
    let mut matches = list["machines"]
        .as_array()?
        .iter()
        .filter(|m| m["name"] == machine);
    let core = matches.next()?;
    if matches.next().is_some()
        || core["state"] != "connected"
        || !address.starts_with(&format!("{machine}/"))
        || !list["terminals"]
            .as_array()?
            .iter()
            .any(|t| t["address"] == address && t["labels"]["launch"] == launch)
    {
        return None;
    }
    core["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .map(String::from)
}

impl Herdr {
    pub(super) fn clean(
        &self,
        on: Option<&str>,
        terminals: &[Terminal],
        preview: bool,
    ) -> Result<Terminals, RunnerError> {
        let mut targets = Vec::new();
        for t in terminals {
            let address = match on {
                Some(machine) => t
                    .terminal
                    .strip_prefix(&format!("{machine}/"))
                    .ok_or_else(invalid)?,
                None => &t.terminal,
            };
            if address.is_empty() || address.contains('/') {
                return Err(invalid());
            }
            let mut labels = BTreeMap::from([
                (OWNER.0.to_string(), OWNER.1.to_string()),
                ("launch".into(), t.launch.clone()),
                ("issue".into(), t.issue.to_string()),
                ("group".into(), t.group.clone()),
                ("agent".into(), t.agent.to_string()),
            ]);
            for (key, value) in app_labels(&labels).ok_or_else(invalid)? {
                labels.insert(key.into(), value);
            }
            targets
                .push(json!({"terminal":address,"closed":t.closed,"labels":labels,"core":t.core}));
        }
        let path = if on.is_some() {
            None
        } else {
            Some(self.path()?)
        };
        let args = json!({"machine":on,"targets":targets,"preview":preview,"path":path});
        let helper = Program {
            argv: vec![
                "python3".into(),
                "-I".into(),
                "-c".into(),
                HELPER.into(),
                args.to_string(),
            ],
            env: vec![],
        };
        let out = self.exec_within(on, &helper, Duration::from_secs(45))?;
        parse(&out, terminals)
    }
}

fn parse(out: &str, terminals: &[Terminal]) -> Result<Terminals, RunnerError> {
    let reply: Value = serde_json::from_str(out).map_err(|_| invalid())?;
    let terminal = |index: &Value| {
        index
            .as_u64()
            .and_then(|i| usize::try_from(i).ok())
            .and_then(|n| terminals.get(n))
            .ok_or_else(invalid)
    };
    let mut result = Terminals::default();
    for row in reply["items"].as_array().ok_or_else(invalid)? {
        let t = terminal(&row[0])?;
        let pid = row[1].as_u64().ok_or_else(invalid)?;
        let target = if pid == 0 {
            format!("tab {} ({})", t.issue, t.terminal)
        } else {
            format!("process {pid} ({})", t.terminal)
        };
        let action = match row[2].as_str() {
            Some("remove") => Action::Remove,
            Some("wrong_core") => {
                Action::Failed("terminal core differs from the recorded launch".into())
            }
            Some("held") => Action::Keep("live, mixed or unverified tab".into()),
            Some("failed") => {
                Action::Failed("check process or terminal state before retrying".into())
            }
            _ => return Err(invalid()),
        };
        result.items.push(Item { target, action });
    }
    for n in reply["done"].as_array().ok_or_else(invalid)? {
        result.finished.push(terminal(n)?.clone());
    }
    Ok(result)
}

#[test]
fn tidy_checks_the_full_inventory_and_waits_once_for_survivors() {
    let list = json!({"machines":[{"name":"lancre","state":"connected","id":"watch"}],
        "terminals":[{"address":"lancre/t1","labels":{"launch":"carrot"}}]});
    assert_eq!(
        remote_core(&list, "lancre", "lancre/t1", "carrot").as_deref(),
        Some("watch")
    );
    assert!(remote_core(&list, "lancre", "lancre/t1", "vimes").is_none());
    let code = format!(
        "{}\n{}",
        HELPER.split_once("if __name__").unwrap().0,
        include_str!("tidy_test.py")
    );
    let run = std::process::Command::new("python3")
        .args(["-I", "-c", &code])
        .env_clear()
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
}
