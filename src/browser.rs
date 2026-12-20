//! A Chrome the app starts with its own profile and drives over DevTools on a pipe.
//! Same approach as Rusty Teams (ADR 0003/0045): the profile holds the session, no tokens on disk,
//! and no debugging port another program on the computer could connect to.

use std::error::Error;
use std::io::{self, BufRead, BufReader, PipeWriter, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use rust_i18n::t;
use serde_json::{Value, json};

pub type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

const BROWSERS: [&str; 6] = [
    "google-chrome-stable",
    "google-chrome",
    "chromium",
    "brave",
    "vivaldi-stable",
    "microsoft-edge-stable",
];
const CALL_TIMEOUT: Duration = Duration::from_secs(90);
const CLOSE_WAIT: Duration = Duration::from_secs(10);

/// DevTools protocol over Chrome's `--remote-debugging-pipe`: JSON messages ended by NUL.
/// Dropping it closes the browser and waits for it, so the profile is free for the next launch.
#[derive(Debug)]
pub struct Cdp {
    child: Child,
    writer: PipeWriter,
    messages: mpsc::Receiver<Value>,
    next_id: u64,
}

impl Cdp {
    pub fn call(&mut self, session: Option<&str>, method: &str, params: Value) -> Result<Value> {
        self.next_id += 1;
        let id = self.next_id;
        let mut message = json!({"id": id, "method": method, "params": params});
        if let Some(session) = session {
            message["sessionId"] = json!(session);
        }
        let mut bytes = serde_json::to_vec(&message)?;
        bytes.push(0);
        self.writer.write_all(&bytes)?;
        let deadline = Instant::now() + CALL_TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let reply = self
                .messages
                .recv_timeout(left)
                .map_err(|_| format!("{method}: no answer from the browser"))?;
            if reply["id"].as_u64() != Some(id) {
                continue; // an event or another reply
            }
            if let Some(error) = reply.get("error") {
                return Err(format!("{method}: {error}").into());
            }
            return Ok(reply["result"].clone());
        }
    }

    /// Runs a JS expression in the tab and answers its (awaited) value.
    pub fn evaluate(&mut self, session: &str, expression: &str) -> Result<Value> {
        let result = self.call(
            Some(session),
            "Runtime.evaluate",
            json!({"expression": expression, "awaitPromise": true, "returnByValue": true}),
        )?;
        if let Some(exception) = result.get("exceptionDetails") {
            return Err(format!("page script failed: {exception}").into());
        }
        Ok(result["result"]["value"].clone())
    }
}

impl Drop for Cdp {
    fn drop(&mut self) {
        let _ = self.call(None, "Browser.close", json!({}));
        let deadline = Instant::now() + CLOSE_WAIT;
        while self.child.try_wait().is_ok_and(|status| status.is_none())
            && Instant::now() < deadline
        {
            thread::sleep(Duration::from_millis(100));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Highest Chromium major in `--version` output; forks print their own version first,
/// e.g. `Helium 0.21.3.1 (Chromium 157.0.8103.78)`.
fn chromium_major(version: &str) -> Option<u32> {
    version
        .split(|c: char| c.is_whitespace() || c == '(' || c == ')')
        .filter(|word| word.contains('.'))
        .filter_map(|word| word.split('.').next()?.parse().ok())
        .max()
}

/// Headless Chrome announces itself in its user agent and Microsoft then refuses the session,
/// so it must look like desktop Chrome of the same version (Rusty Teams ADR 0003).
fn user_agent(browser: &Path) -> Result<String> {
    let output = host_command(browser, false).arg("--version").output()?;
    let major = chromium_major(&String::from_utf8_lossy(&output.stdout))
        .ok_or("could not read the browser version")?;
    Ok(format!(
        "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{major}.0.0.0 Safari/537.36"
    ))
}

pub fn in_flatpak() -> bool {
    Path::new("/.flatpak-info").exists()
}

/// Inside a Flatpak the browser is the host's, so it runs outside the sandbox: bundling Chromium
/// would make the package huge. `--watch-bus` ends it when the app dies; `pipe` hands it fds 3 and 4.
fn host_command(program: &Path, pipe: bool) -> Command {
    if !in_flatpak() {
        return Command::new(program);
    }
    let mut command = Command::new("flatpak-spawn");
    command.args(["--host", "--watch-bus"]);
    if pipe {
        command.args(["--forward-fd=3", "--forward-fd=4"]);
    }
    command.arg(program);
    command
}

fn find_browser() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("RUSTYMAIL_BROWSER") {
        return Ok(path.into());
    }
    if in_flatpak() {
        // The sandbox cannot see the host's PATH, so the host's shell looks.
        let output = Command::new("flatpak-spawn")
            .args([
                "--host",
                "sh",
                "-c",
                r#"for b; do command -v "$b" && exit; done; exit 1"#,
                "sh",
            ])
            .args(BROWSERS)
            .output()?;
        let found = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        return if output.status.success() && !found.is_empty() {
            Ok(found.into())
        } else {
            Err(t!("error.no_browser").into())
        };
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    BROWSERS
        .iter()
        .flat_map(|name| std::env::split_paths(&path).map(move |dir| dir.join(name)))
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| t!("error.no_browser").into())
}

fn profile_dir() -> Result<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".local/share")))
        .ok_or("neither XDG_DATA_HOME nor HOME is set")?;
    Ok(data.join("rustymail/chromium-profile"))
}

/// In the child: puts `fds` on descriptors 3 and 4, where Chrome expects its DevTools pipe.
/// Copies them above 10 first, so one already sitting on 3 or 4 is not overwritten by the other.
fn place_pipe(fds: [RawFd; 2]) -> io::Result<()> {
    let high = fds.map(|fd| unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 10) });
    for (fd, target) in high.into_iter().zip([3, 4]) {
        // dup2 onto another number clears close-on-exec, so the browser inherits it.
        if fd < 0 || unsafe { libc::dup2(fd, target) } < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Starts the browser on `start_url`, without a window when `headless`.
pub fn launch(start_url: &str, headless: bool) -> Result<Cdp> {
    let browser = find_browser()?;
    let profile = profile_dir()?;
    std::fs::create_dir_all(&profile)?;
    let (browser_reads, we_write) = io::pipe()?;
    let (we_read, browser_writes) = io::pipe()?;
    let fds = [browser_reads.as_raw_fd(), browser_writes.as_raw_fd()];
    let mut command = host_command(&browser, true);
    command
        .arg(format!("--user-data-dir={}", profile.display()))
        .args([
            "--remote-debugging-pipe",
            "--no-first-run",
            "--no-default-browser-check",
        ]);
    if headless {
        command.args([
            "--headless=new".to_owned(),
            format!("--user-agent={}", user_agent(&browser)?),
            "--window-size=1400,1000".to_owned(),
        ]);
    }
    command.arg(start_url);
    // SAFETY: place_pipe only calls fcntl and dup2, which are async-signal-safe.
    unsafe { command.pre_exec(move || place_pipe(fds)) };
    // Chrome's own log lines (SSL retries of side requests, GPU notes) are not ours to show.
    command.stdout(Stdio::null()).stderr(Stdio::null());
    let child = command.spawn()?;
    drop((browser_reads, browser_writes)); // only the browser holds these, so we see EOF when it exits

    let (sender, messages) = mpsc::channel();
    thread::spawn(move || {
        let mut reader = BufReader::new(we_read);
        let mut buffer = Vec::new();
        while reader.read_until(0, &mut buffer).is_ok_and(|read| read > 0) {
            buffer.pop_if(|byte| *byte == 0);
            if let Ok(message) = serde_json::from_slice(&buffer)
                && sender.send(message).is_err()
            {
                break;
            }
            buffer.clear();
        }
    });
    Ok(Cdp {
        child,
        writer: we_write,
        messages,
        next_id: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_chromium_major() {
        assert_eq!(chromium_major("Google Chrome 159.0.8154.112\n"), Some(159));
        assert_eq!(
            chromium_major("Helium 0.21.3.1 (Chromium 157.0.8103.78)"),
            Some(157)
        );
        assert_eq!(chromium_major("garbage"), None);
    }
}
