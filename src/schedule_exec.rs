use nix::sys::{
    resource::{UsageWho, getrusage},
    signal::{Signal, killpg},
    time::TimeValLike,
};
use nix::unistd::Pid;
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::{
    fs::OpenOptionsExt,
    net::UnixStream,
    process::{CommandExt, ExitStatusExt},
};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use temet_work_core::schedule_run::Verdict;

const LIMIT: usize = 1_000_000;

trait Process {
    fn exited(&mut self) -> io::Result<Option<i32>>;
    fn terminate(&mut self) -> io::Result<i32>;
}

struct Group(Child);
fn code(status: std::process::ExitStatus) -> i32 {
    status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or_default())
}
impl Process for Group {
    fn exited(&mut self) -> io::Result<Option<i32>> {
        Ok(self.0.try_wait()?.map(code))
    }
    fn terminate(&mut self) -> io::Result<i32> {
        match killpg(Pid::from_raw(self.0.id() as i32), Signal::SIGKILL) {
            Ok(()) | Err(nix::errno::Errno::ESRCH) => {}
            Err(e) => return Err(io::Error::from_raw_os_error(e as i32)),
        }
        self.0.wait().map(code)
    }
}

fn metrics(cpu_us: i64, rss: i64, bytes: bool) -> (Option<u64>, Option<u64>) {
    (
        u64::try_from(cpu_us).ok().map(|v| v / 1000),
        u64::try_from(rss)
            .ok()
            .filter(|&n| n > 0)
            .and_then(|n| n.checked_mul(if bytes { 1 } else { 1024 })),
    )
}

fn usage() -> (Option<u64>, Option<u64>) {
    let Ok(r) = getrusage(UsageWho::RUSAGE_CHILDREN) else {
        return (None, None);
    };
    metrics(
        r.user_time().num_microseconds() + r.system_time().num_microseconds(),
        r.max_rss(),
        cfg!(target_os = "macos"),
    )
}

fn collect(
    reader: &mut impl Read,
    tail: &mut std::collections::VecDeque<u8>,
    truncated: &mut bool,
) -> io::Result<()> {
    let mut chunk = [0; 32768];
    for _ in 0..64 {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                let dropped = (tail.len() + n).saturating_sub(LIMIT);
                *truncated |= dropped > 0;
                tail.drain(..dropped);
                tail.extend(&chunk[..n]);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn monitor(
    child: &mut impl Process,
    reader: &mut impl Read,
    mut expired: impl FnMut() -> bool,
    mut pause: impl FnMut(),
    read_usage: impl FnOnce() -> (Option<u64>, Option<u64>),
) -> io::Result<(Verdict, String)> {
    let mut tail = std::collections::VecDeque::new();
    let mut truncated = false;
    let (status, timed_out) = loop {
        if let Err(e) = collect(reader, &mut tail, &mut truncated) {
            child.terminate()?;
            return Err(e);
        }
        if let Some(status) = child.exited()? {
            break (status, false);
        }
        if expired() {
            if let Some(status) = child.exited()? {
                break (status, false);
            }
            break (child.terminate()?, true);
        }
        pause();
    };
    collect(reader, &mut tail, &mut truncated)?;
    let (cpu_ms, peak_bytes) = read_usage();
    let mut text = String::from_utf8_lossy(tail.make_contiguous()).replace('\0', "�");
    truncated |= text.len() > LIMIT;
    text.drain(..text.ceil_char_boundary(text.len().saturating_sub(LIMIT)));
    Ok((
        Verdict {
            status: Some(status),
            cpu_ms,
            peak_bytes,
            timed_out,
            truncated,
        },
        text,
    ))
}

fn stale(key: &str, allowed: &str) -> bool {
    (key.starts_with("TEMET_WORK_MATCH_") || key.starts_with("TEMET_WORK_EVENT_"))
        && !allowed.split_ascii_whitespace().any(|k| key == k)
}

pub fn execute(args: &[String]) -> io::Result<()> {
    let [path, limit, executable, argv @ ..] = args else {
        return Err(io::Error::other("missing command or result path"));
    };
    let limit = Duration::from_millis(limit.parse().map_err(io::Error::other)?);
    let path = Path::new(path);
    let temp = path.with_extension("writing");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)?;
    let (mut output, write) = UnixStream::pair()?;
    output.set_nonblocking(true)?;
    let start = Instant::now();
    let mut command = Command::new(executable);
    let keys = std::env::var("TEMET_WORK_INPUT_KEYS").unwrap_or_default();
    command.env_remove("TEMET_WORK_INPUT_KEYS");
    for (key, _) in std::env::vars_os() {
        if key.to_str().is_some_and(|k| stale(k, &keys)) {
            command.env_remove(key);
        }
    }
    let mut child = Group(
        command
            .args(argv)
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(OwnedFd::from(write.try_clone()?))
            .stderr(OwnedFd::from(write))
            .spawn()?,
    );
    let result = monitor(
        &mut child,
        &mut output,
        || start.elapsed() >= limit,
        || std::thread::sleep(Duration::from_millis(10)),
        usage,
    )?;
    serde_json::to_writer(&mut file, &result)?;
    file.flush()?;
    file.sync_all()?;
    std::fs::rename(temp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn command_group_usage_timeout_and_exit_race() {
        assert!(stale(
            "TEMET_WORK_EVENT_MILESTONE",
            "TEMET_WORK_EVENT_NUMBER"
        ));
        assert!(stale("TEMET_WORK_MATCH_TICKET", ""));
        assert!(!stale("TEMET_WORK_EVENT_NUMBER", "TEMET_WORK_EVENT_NUMBER"));
        assert!(!stale("PATH", ""));
        struct Fake {
            polls: usize,
            stops: usize,
            exit: usize,
        }
        impl Process for Fake {
            fn exited(&mut self) -> io::Result<Option<i32>> {
                self.polls += 1;
                Ok((self.polls == self.exit).then_some(7))
            }
            fn terminate(&mut self) -> io::Result<i32> {
                self.stops += 1;
                Ok(137)
            }
        }
        for (case, exit, stops, polls) in [("early", 1, 0, 1), ("race", 3, 0, 3), ("hung", 0, 1, 3)]
        {
            let mut child = Fake {
                polls: 0,
                stops: 0,
                exit,
            };
            let mut time = 0;
            let mut waits = 0;
            let mut readings = 0;
            let mut data = vec![b'x'; if case == "race" { 3 } else { LIMIT + 100 }];
            data.extend([0xff, b'!']);
            let (v, log) = monitor(
                &mut child,
                &mut &data[..],
                || {
                    time += 1;
                    time == 2
                },
                || waits += 1,
                || {
                    readings += 1;
                    (None, None)
                },
            )
            .unwrap();
            assert_eq!(
                (child.polls, child.stops, readings, waits),
                (polls, stops, 1, usize::from(exit != 1)),
                "{case}"
            );
            assert_eq!(
                (v.timed_out, v.cpu_ms, v.peak_bytes),
                (stops == 1, None, None),
                "{case}"
            );
            assert_eq!(v.truncated, case != "race", "{case}");
            assert!(log.len() <= LIMIT && log.ends_with("�!"), "{case}");
        }
        assert_eq!(metrics(2500, 8, true), (Some(2), Some(8)));
        assert_eq!(metrics(2500, 8, false), (Some(2), Some(8192)));
    }
}
