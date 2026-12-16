//! The program that reads the free space on the disks holding a machine's
//! work folders, and what it printed, read against the machine's
//! `disk_free_min` by [`temet_work_world::World::disk_short`].

use std::time::Duration;

use temet_work_world::launch::Program;
use temet_work_world::work_health::Worktree;

/// How long a read may take before it is given up; a machine that hangs keeps
/// its last reading.
pub const WITHIN: Duration = Duration::from_secs(30);

/// For each path given, `df -Pk` of the nearest folder up from it that
/// exists: one line per path, without the header. The paths are arguments,
/// never part of the script.
const SCRIPT: &str = r#"while [ "$n" -gt 0 ]; do
  p=$1
  shift
  n=$((n-1))
  while [ ! -e "$p" ] && [ "$p" != / ] && [ "$p" != . ]; do p=$(dirname -- "$p"); done
  df -Pk -- "$p" | tail -n +2
done"#;

const TREES: &str = r#"i=0
for p do
  blocks=-
  if [ -d "$p" ] && [ ! -L "$p" ] && size=$(du -skx -- "$p" 2>/dev/null); then
    blocks=${size%%[!0-9]*}
  fi
  printf 'tree-size %s %s\n' "$i" "$blocks"
  i=$((i+1))
done"#;

/// Reads free space first and the allocated space of the selected worktrees afterwards.
pub fn program(paths: &[String], trees: &[Worktree]) -> Program {
    let script = format!(
        "n={}\n{SCRIPT}\n{}",
        paths.len(),
        if trees.is_empty() { "" } else { TREES }
    );
    let mut argv = vec!["sh".to_string(), "-c".to_string(), script, "sh".to_string()];
    argv.extend(paths.iter().cloned());
    argv.extend(trees.iter().map(|tree| tree.path.clone()));
    Program {
        argv,
        env: Vec::new(),
    }
}

/// Allocated bytes by argument position. A failed or absent reading stays unknown.
pub fn sizes(output: &str, count: usize) -> Vec<Option<u64>> {
    let mut sizes = vec![None; count];
    for line in output.lines() {
        let Some(rest) = line.strip_prefix("tree-size ") else {
            continue;
        };
        if let Some((i, n)) = rest.split_once(' ')
            && let Ok(i) = i.parse::<usize>()
            && let Some(bytes) = sizes.get_mut(i)
        {
            *bytes = n.parse::<u64>().ok().and_then(|k| k.checked_mul(1024));
        }
    }
    sizes
}

/// The smallest free figure, in bytes, over the lines `df -Pk` printed, read
/// from the field before the capacity. An output with no such line is an
/// error.
pub fn free_bytes(output: &str) -> Result<u64, String> {
    output
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let capacity = fields.iter().position(|f| {
                f.strip_suffix('%')
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            })?;
            let available = fields.get(capacity.checked_sub(1)?)?.parse::<u64>().ok()?;
            Some(available.saturating_mul(1024))
        })
        .min()
        .ok_or_else(|| {
            let first = output.lines().next().unwrap_or("nothing");
            format!("df printed no free space: {first}")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_paths_are_arguments_after_the_script() {
        let p = program(
            &["/srv/state/worktrees/watch/1".into(), "/srv/a b".into()],
            &[],
        );
        assert_eq!(&p.argv[..2], ["sh", "-c"]);
        assert_eq!(p.argv[3], "sh");
        assert_eq!(&p.argv[4..], ["/srv/state/worktrees/watch/1", "/srv/a b"]);
        assert!(!p.argv[2].contains("/srv"));
    }

    #[test]
    fn linux_and_macos_lines_read_and_the_smallest_wins() {
        let linux = "/dev/sda1        490691512 485789304   4902208      99% /\n";
        let mac = "/dev/disk3s5  971350180 900000000 51234567    95%    /System/Volumes/Data\n";
        assert_eq!(
            sizes(
                "tree-size 1 8\nbad\ntree-size 2 -\ntree-size 99 10\ntree-size 0 0\n",
                4
            ),
            [Some(0), Some(8192), None, None]
        );
        assert_eq!(free_bytes(linux), Ok(4_902_208 * 1024));
        assert_eq!(free_bytes(mac), Ok(51_234_567 * 1024));
        assert_eq!(free_bytes(&format!("{mac}{linux}")), Ok(4_902_208 * 1024));
    }

    #[test]
    fn a_mount_point_with_a_space_reads() {
        let line = "//ankh/clacks 1000 400 600 40% /Volumes/Grand Trunk\n";
        assert_eq!(free_bytes(line), Ok(600 * 1024));
    }

    #[test]
    fn output_with_no_figure_is_an_error() {
        assert!(free_bytes("").is_err());
        assert!(free_bytes("df: /srv/gone: No such file or directory\n").is_err());
    }
}
