//! The program that reads the free space on the disks that hold a machine's
//! work folders, run on that machine, and what it printed. The daemon holds no
//! agent start on a machine whose free space is below its `disk_free_min`
//! ([`temet_work_core::World::disk_short`]).

use std::time::Duration;

use temet_work_core::launch::Program;

/// How long a read may take before it is given up; a machine that hangs keeps
/// its last reading.
pub const WITHIN: Duration = Duration::from_secs(30);

/// For each path given it, the nearest folder up from it that exists (a
/// worktree not made yet is on its parent's disk), and `df -Pk` of it: one
/// line per path, the header left out. The paths are arguments, never part of
/// the script.
const SCRIPT: &str = r#"for p do
  while [ ! -e "$p" ] && [ "$p" != / ] && [ "$p" != . ]; do p=$(dirname -- "$p"); done
  df -Pk -- "$p" | tail -n +2
done"#;

/// The program that reads the free space under each of `paths`, through
/// `sh -c`.
pub fn program(paths: &[String]) -> Program {
    let mut argv = vec![
        "sh".to_string(),
        "-c".to_string(),
        SCRIPT.to_string(),
        "sh".to_string(),
    ];
    argv.extend(paths.iter().cloned());
    Program {
        argv,
        env: Vec::new(),
    }
}

/// The smallest free figure, in bytes, over the lines `df -Pk` printed: the
/// field before the capacity, which ends in `%`, counted in kibibytes. Found
/// from the capacity so a mount point with a space in it reads as well. An
/// output with no such line is an error.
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
        let p = program(&["/srv/state/worktrees/watch/1".into(), "/srv/a b".into()]);
        assert_eq!(&p.argv[..2], ["sh", "-c"]);
        assert_eq!(p.argv[3], "sh");
        assert_eq!(&p.argv[4..], ["/srv/state/worktrees/watch/1", "/srv/a b"]);
        assert!(!p.argv[2].contains("/srv"));
    }

    #[test]
    fn linux_and_macos_lines_read_and_the_smallest_wins() {
        let linux = "/dev/sda1        490691512 485789304   4902208      99% /\n";
        let mac = "/dev/disk3s5  971350180 900000000 51234567    95%    /System/Volumes/Data\n";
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
