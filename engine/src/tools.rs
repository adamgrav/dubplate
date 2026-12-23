//! FFmpeg processes used for local decoding and export. No URL inputs or shell interpolation.
use anyhow::{Context, Result, bail, ensure};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);
impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
    pub fn cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
    pub fn check(&self) -> Result<()> {
        ensure!(!self.cancelled(), "Cancelled");
        Ok(())
    }
}

pub fn binary(name: &str) -> PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        let embedded = parent.join("../Helpers").join(name);
        if parent.ends_with("Contents/MacOS") {
            return embedded;
        }
        // A Windows copy keeps its helpers in a folder beside the app.
        let beside = parent.join("Helpers").join(format!("{name}.exe"));
        if cfg!(windows) && beside.is_file() {
            return beside;
        }
    }
    std::env::var_os("DUBPLATE_FFMPEG")
        .map(|dir| Path::new(&dir).join(name))
        .unwrap_or_else(|| name.into())
}

pub fn command(name: &str) -> Command {
    let mut cmd = Command::new(binary(name));
    cmd.args(["-v", "error", "-hide_banner"])
        .stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW. A console tool started by a desktop app opens one.
        cmd.creation_flags(0x0800_0000);
    }
    if name == "ffmpeg" {
        cmd.args(["-nostdin", "-xerror"]);
    }
    cmd
}

pub fn input(cmd: &mut Command, path: &Path) -> Result<()> {
    ensure!(
        path.is_absolute() && path.is_file(),
        "Expected an absolute local file path"
    );
    let demuxer = crate::media::demuxer(path).context("Unsupported audio extension")?;
    cmd.args([
        "-protocol_whitelist",
        "file",
        "-f",
        demuxer,
        "-threads",
        "1",
        "-i",
    ])
    .arg(path);
    Ok(())
}

/// Start decoding just before the requested position, then trim the
/// remaining time by timestamp. A demuxer seek alone can lose the leading
/// portion of an AAC packet, shifting a zoom or loop by hundreds of samples.
/// Whole seconds also keep resampling phase consistent across requests.
pub(crate) fn seek_input(cmd: &mut Command, path: &Path, start: f64) -> Result<()> {
    let base = (start as u64).saturating_sub(1);
    if base > 0 {
        cmd.args(["-ss", &base.to_string()]);
    }
    input(cmd, path)?;
    if start > 0. {
        cmd.args(["-ss", &format!("{:.9}", start - base as f64)]);
    }
    Ok(())
}

// The supervisor owns the child. Even if the reader is blocked on a pipe, cancel or
// timeout can interrupt it. Continue draining stderr beyond the diagnostic cap.
pub fn stream<T>(
    cmd: &mut Command,
    cancel: &Cancel,
    timeout: Duration,
    read: impl FnOnce(BufReader<std::process::ChildStdout>) -> Result<T>,
) -> Result<T> {
    cancel.check()?;
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("Cannot start {}", cmd.get_program().to_string_lossy()))?;
    let stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    thread::scope(|scope| {
        let errors = scope.spawn(move || {
            let mut first = Vec::new();
            let _ = (&mut stderr).take(8192).read_to_end(&mut first);
            let _ = std::io::copy(&mut stderr, &mut std::io::sink());
            String::from_utf8_lossy(&first).trim().to_string()
        });
        let (done, stop) = std::sync::mpsc::channel::<bool>();
        let supervisor = scope.spawn(move || -> Result<_> {
            let started = Instant::now();
            let mut reading = true;
            let mut exit_poll = Duration::from_micros(100);
            loop {
                if let Some(status) = child.try_wait()? {
                    return Ok(status);
                }
                let timed_out = started.elapsed() > timeout;
                let abort = if reading {
                    // Until a tool writes its first output the reader can't
                    // notice a cancellation. Look often while it starts, so
                    // browsing quickly doesn't leave workers waiting.
                    let starting = started.elapsed() < Duration::from_millis(100);
                    let poll = Duration::from_millis(if starting { 1 } else { 20 });
                    match stop.recv_timeout(poll) {
                        Ok(true) => {
                            reading = false;
                            false
                        }
                        Ok(false) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => true,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => false,
                    }
                } else {
                    // EOF can precede exit by only a few microseconds. A full
                    // polling interval here stalls many short seeks. Keep a
                    // bounded backoff for children that close stdout early.
                    thread::sleep(exit_poll);
                    exit_poll = (exit_poll * 2).min(Duration::from_millis(10));
                    false
                };
                if abort || cancel.cancelled() || timed_out {
                    let _ = child.kill();
                    let status = child.wait()?;
                    if timed_out {
                        bail!("Media operation timed out");
                    }
                    return Ok(status);
                }
            }
        });
        let result = read(BufReader::with_capacity(64 * 1024, stdout));
        let _ = done.send(result.is_ok());
        let status = supervisor.join().expect("media supervisor failed")?;
        let message = errors.join().unwrap_or_default();
        cancel.check()?;
        let value = result?;
        if !status.success() {
            bail!(
                "Media tool failed ({status}): {}",
                if message.is_empty() {
                    "no diagnostic"
                } else {
                    &message
                }
            );
        }
        Ok(value)
    })
}

pub fn output(cmd: &mut Command, cancel: &Cancel, limit: u64) -> Result<Vec<u8>> {
    stream(cmd, cancel, Duration::from_secs(30), |reader| {
        let mut bytes = Vec::new();
        reader.take(limit + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= limit,
            "Media output exceeds the size limit"
        );
        Ok(bytes)
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn closing_stdout_does_not_bypass_the_exit_status_or_timeout() {
        for (command, message) in [
            ("exec 1>&-; exit 17", "exit status: 17"),
            ("exec 1>&-; exec sleep 5", "timed out"),
        ] {
            let error = stream(
                Command::new("/bin/sh").args(["-c", command]),
                &Cancel::default(),
                Duration::from_millis(100),
                |mut input| {
                    assert_eq!(input.read(&mut [0])?, 0);
                    Ok(())
                },
            )
            .unwrap_err();
            assert!(error.to_string().contains(message), "{error}");
        }
    }

    #[test]
    fn cancellation_is_prompt_while_a_tool_starts() {
        // The best of several, since a busy machine can delay any one of them.
        let best = (0..10)
            .map(|_| {
                let cancel = Cancel::default();
                let stop = cancel.clone();
                let cancelled = thread::spawn(move || {
                    thread::sleep(Duration::from_millis(5));
                    stop.cancel();
                    Instant::now()
                });
                let error = stream(
                    Command::new("/bin/sleep").arg("5"),
                    &cancel,
                    Duration::from_secs(3),
                    |mut input| Ok(input.read(&mut [0])?),
                )
                .unwrap_err();
                assert_eq!(error.to_string(), "Cancelled");
                cancelled.join().unwrap().elapsed()
            })
            .min()
            .unwrap();
        assert!(best < Duration::from_millis(10), "{best:?}");
    }

    #[test]
    fn cancellation_interrupts_a_child_after_eof() {
        let cancel = Cancel::default();
        let error = stream(
            Command::new("/bin/sh").args(["-c", "exec 1>&-; exec sleep 5"]),
            &cancel,
            Duration::from_secs(3),
            |mut input| {
                assert_eq!(input.read(&mut [0])?, 0);
                cancel.cancel();
                Ok(())
            },
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "Cancelled");
    }
}
