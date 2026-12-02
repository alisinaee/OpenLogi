//! The script widget: a shell command whose first two output lines a tile
//! shows. Also the bounded runner the now-playing sampler asks its player
//! through.

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use openlogi_core::switcher_layout::{Freshness, Reading, ScriptWidget};
use wait_timeout::ChildExt;

/// Longest a command may run before it is killed.
const RUN_LIMIT: Duration = Duration::from_secs(3);
/// Most output bytes kept; the rest is read and thrown away.
const OUTPUT_CAP: usize = 4096;
/// How long to wait for the reader after the command exited, in case a
/// background child of it still holds the pipe open.
const READER_GRACE: Duration = Duration::from_millis(200);
/// Characters of line 1 a tile shows.
const PRIMARY_CHARS: usize = 24;
/// Characters of line 2 a tile shows.
const SECONDARY_CHARS: usize = 40;

/// Run the user's command and read its output as a reading.
pub(super) fn sample(script: &ScriptWidget) -> Reading {
    run_limited("/bin/sh", &["-c", &script.command])
        .map_or_else(Reading::unavailable, |output| parse_output(&output))
}

/// Run `program` with `args`, wait at most [`RUN_LIMIT`] and return the first
/// [`OUTPUT_CAP`] bytes of stdout, lossily decoded. `None` on a failed start,
/// a timeout (the command is killed) or a non-zero exit. stderr is dropped.
pub(super) fn run_limited(program: &str, args: &[&str]) -> Option<String> {
    run_for(program, args, &[], RUN_LIMIT, OUTPUT_CAP)
}

/// [`run_limited`] with its own environment additions, time limit and output cap.
pub(super) fn run_for(
    program: &str,
    args: &[&str],
    envs: &[(&str, &str)],
    limit: Duration,
    cap: usize,
) -> Option<String> {
    let mut command = Command::new(program);
    // A group of its own, so a timeout ends what the command started too.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command
        .args(args)
        .envs(envs.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .inspect_err(|error| tracing::debug!(%error, program, "could not start command"))
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let (sender, receiver) = mpsc::sync_channel(1);
    let reader = std::thread::Builder::new()
        .name("openlogi-switcher-script".to_owned())
        .spawn(move || {
            let mut kept = Vec::new();
            let _ = (&mut stdout).take(cap as u64).read_to_end(&mut kept);
            // Hand the head over now, then drain the rest so the command is
            // never blocked on a full pipe.
            let _ = sender.send(kept);
            let _ = std::io::copy(&mut stdout, &mut std::io::sink());
        });
    if reader.is_err() {
        end(&mut child);
        return None;
    }
    let Ok(Some(status)) = child.wait_timeout(limit) else {
        end(&mut child);
        return None;
    };
    if !status.success() {
        return None;
    }
    let bytes = receiver.recv_timeout(READER_GRACE).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Kill `child` and everything in its process group, and reap it.
fn end(child: &mut Child) {
    // The child is not reaped yet, so its id still names its own group.
    #[cfg(unix)]
    let _ = Command::new("/bin/kill")
        .args(["-KILL", "--", &format!("-{}", child.id())])
        .stderr(Stdio::null())
        .status();
    let _ = child.kill();
    let _ = child.wait();
}

/// The reading `output` makes: line 1 is the value, line 2 the detail. A
/// number from 0 to 100 followed by `%` also sets the bar. Empty output is
/// unavailable.
pub(super) fn parse_output(output: &str) -> Reading {
    let mut lines = output.lines();
    let first = lines.next().map_or("", str::trim);
    if first.is_empty() {
        return Reading::unavailable();
    }
    let second = lines.next().map_or("", str::trim);
    Reading {
        primary: cut(first, PRIMARY_CHARS),
        secondary: cut(second, SECONDARY_CHARS),
        percent: percent_of(first),
        freshness: Freshness::Fresh,
        ..Reading::default()
    }
}

/// `text` cut to at most `max` characters.
fn cut(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// The 0..=100 level `text` names as "37%", if it does.
fn percent_of(text: &str) -> Option<u8> {
    let number = text.strip_suffix('%')?.trim_end();
    if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    number.parse::<u8>().ok().filter(|percent| *percent <= 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh(primary: &str, secondary: &str, percent: Option<u8>) -> Reading {
        Reading {
            primary: primary.to_owned(),
            secondary: secondary.to_owned(),
            percent,
            freshness: Freshness::Fresh,
            ..Reading::default()
        }
    }

    #[test]
    fn parse_output_table() {
        let long_one = "x".repeat(40);
        let long_two = "y".repeat(80);
        let table: Vec<(String, Reading)> = vec![
            ("Home Wi-Fi\n".into(), fresh("Home Wi-Fi", "", None)),
            (
                "3 days\nsince boot\n".into(),
                fresh("3 days", "since boot", None),
            ),
            ("37%\n".into(), fresh("37%", "", Some(37))),
            ("100%".into(), fresh("100%", "", Some(100))),
            ("101%".into(), fresh("101%", "", None)),
            ("-5%".into(), fresh("-5%", "", None)),
            ("12.5%".into(), fresh("12.5%", "", None)),
            (String::new(), Reading::unavailable()),
            ("\n\n".into(), Reading::unavailable()),
            (
                format!("{long_one}\n{long_two}\nthird"),
                fresh(&"x".repeat(24), &"y".repeat(40), None),
            ),
            (
                String::from_utf8_lossy(b"cafe\xff\xfe ok\n").into_owned(),
                fresh("cafe\u{fffd}\u{fffd} ok", "", None),
            ),
        ];
        for (output, expected) in table {
            assert_eq!(parse_output(&output), expected, "{output:?}");
        }
    }

    #[test]
    fn run_limited_reads_output_and_rejects_failure() {
        assert_eq!(
            run_limited("/bin/sh", &["-c", "echo hi"]).as_deref(),
            Some("hi\n")
        );
        assert_eq!(run_limited("/bin/sh", &["-c", "echo hi; exit 3"]), None);
        assert_eq!(run_limited("/nonexistent/program", &[]), None);
    }

    #[test]
    fn run_limited_caps_output_and_drains_the_rest() {
        let output = run_limited("/bin/sh", &["-c", "head -c 200000 /dev/zero | tr '\\0' a"])
            .expect("a command that writes a lot still finishes");
        assert_eq!(output.len(), OUTPUT_CAP);
    }

    #[cfg(unix)]
    #[test]
    fn a_timeout_ends_what_the_command_started() {
        // The shell waits for its own child, which would write the file later.
        let file = std::env::temp_dir().join(format!("openlogi-orphan-{}", std::process::id()));
        let line = format!("(sleep 5; touch '{}') & wait", file.display());
        assert_eq!(run_limited("/bin/sh", &["-c", &line]), None);
        std::thread::sleep(Duration::from_secs(4));
        let survived = file.exists();
        let _ = std::fs::remove_file(&file);
        assert!(!survived, "the background child outlived the timeout");
    }

    #[test]
    fn run_limited_kills_a_slow_command() {
        let started = std::time::Instant::now();
        assert_eq!(run_limited("/bin/sh", &["-c", "exec sleep 30"]), None);
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}
