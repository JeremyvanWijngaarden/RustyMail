//! Spike: sign in to Outlook Web in a managed Chrome and see which tokens and mail APIs it gives us.
//! Same approach as Rusty Teams (ADR 0003/0045): own browser profile, DevTools over a pipe, no tokens on disk.

use std::error::Error;
use std::io::{self, BufRead, BufReader, PipeWriter, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const START_URL: &str = "https://outlook.cloud.microsoft/mail/";
const OUTLOOK_HOSTS: [&str; 3] = ["outlook.cloud.microsoft", "outlook.office.com", "outlook.office365.com"];
const BROWSERS: [&str; 6] = ["google-chrome-stable", "google-chrome", "chromium", "brave", "vivaldi-stable", "microsoft-edge-stable"];
const SIGN_IN_WAIT: Duration = Duration::from_secs(600);
const CACHE_WAIT: Duration = Duration::from_secs(120);
const LOADING_DOCUMENT_DENIAL: &str = "Access is denied for this document";

const UNSEAL: &str = include_str!("../../assets/rusty-teams/unseal.js");
const FETCH: &str = include_str!("../../assets/rusty-teams/fetch.js");
const DISCOVER: &str = include_str!("../../assets/probe/discover.js");
const INBOX: &str = include_str!("../../assets/probe/inbox.js");

/// DevTools protocol over Chrome's `--remote-debugging-pipe`: JSON messages ended by NUL.
struct Cdp {
    writer: PipeWriter,
    messages: mpsc::Receiver<Value>,
    next_id: u64,
}

impl Cdp {
    fn call(&mut self, session: Option<&str>, method: &str, params: Value) -> Result<Value> {
        self.next_id += 1;
        let id = self.next_id;
        let mut message = json!({"id": id, "method": method, "params": params});
        if let Some(session) = session {
            message["sessionId"] = json!(session);
        }
        let mut bytes = serde_json::to_vec(&message)?;
        bytes.push(0);
        self.writer.write_all(&bytes)?;
        let deadline = Instant::now() + Duration::from_secs(90);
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
    fn evaluate(&mut self, session: &str, expression: &str) -> Result<Value> {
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

fn find_browser() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("RUSTYMAIL_BROWSER") {
        return Ok(path.into());
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    BROWSERS
        .iter()
        .flat_map(|name| std::env::split_paths(&path).map(move |dir| dir.join(name)))
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| "no Chromium browser found; set RUSTYMAIL_BROWSER".into())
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

fn launch(browser: &Path, profile: &Path) -> Result<(std::process::Child, Cdp)> {
    std::fs::create_dir_all(profile)?;
    let (browser_reads, we_write) = io::pipe()?;
    let (we_read, browser_writes) = io::pipe()?;
    let fds = [browser_reads.as_raw_fd(), browser_writes.as_raw_fd()];
    let mut command = Command::new(browser);
    command
        .arg(format!("--user-data-dir={}", profile.display()))
        .args(["--remote-debugging-pipe", "--no-first-run", "--no-default-browser-check", START_URL]);
    // SAFETY: place_pipe only calls fcntl and dup2, which are async-signal-safe.
    unsafe { command.pre_exec(move || place_pipe(fds)) };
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
    Ok((child, Cdp { writer: we_write, messages, next_id: 0 }))
}

fn is_outlook_mail(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    OUTLOOK_HOSTS.contains(&host) && path.starts_with("mail")
}

/// Waits until a tab shows Outlook mail, i.e. the user is signed in, and answers its target id.
fn wait_for_mail_tab(cdp: &mut Cdp) -> Result<String> {
    let deadline = Instant::now() + SIGN_IN_WAIT;
    while Instant::now() < deadline {
        let targets = cdp.call(None, "Target.getTargets", json!({}))?;
        let found = targets["targetInfos"].as_array().into_iter().flatten().find(|target| {
            target["type"] == "page" && target["url"].as_str().is_some_and(is_outlook_mail)
        });
        if let Some(target) = found {
            return Ok(target["targetId"].as_str().unwrap_or_default().to_owned());
        }
        thread::sleep(Duration::from_secs(2));
    }
    Err("no Outlook mail page after 10 minutes".into())
}

fn credential_count(discovery: &Value) -> usize {
    ["localStorage", "sessionStorage"]
        .iter()
        .filter_map(|storage| discovery[storage]["credentials"].as_array())
        .map(Vec::len)
        .sum()
}

/// Rusty Teams' token lookup up to its `acquire` function, as a factory: `(factory)(options)` resolves to `acquire`.
fn acquirer_script() -> String {
    const ACQUIRE_CALL: &str = "const {token, refreshError} = await acquire(resource, scope);";
    let call_at = FETCH.find(ACQUIRE_CALL).expect("fetch.js contains the acquire call");
    format!("{}return acquire;}})", &FETCH[..call_at])
        .replace("__UNSEAL__", UNSEAL)
        .replace("__ASKS_FOR_SIGN_IN__", "() => false") // Teams-specific check, not on Outlook
}

fn run() -> Result<()> {
    let browser = find_browser()?;
    let profile = profile_dir()?;
    eprintln!("Starting {} with profile {}", browser.display(), profile.display());
    let (mut child, mut cdp) = launch(&browser, &profile)?;
    eprintln!("Sign in to Outlook in the browser window (waiting up to 10 minutes)...");

    let result = (|| -> Result<()> {
        let target = wait_for_mail_tab(&mut cdp)?;
        let attached = cdp.call(None, "Target.attachToTarget", json!({"targetId": target, "flatten": true}))?;
        let session = attached["sessionId"].as_str().ok_or("no session id")?.to_owned();
        eprintln!("Outlook mail is open; reading its token cache...");

        let discover = DISCOVER.replace("__UNSEAL__", UNSEAL);
        let deadline = Instant::now() + CACHE_WAIT;
        let discovery = loop {
            let discovery = match cdp.evaluate(&session, &discover) {
                Ok(discovery) => Some(discovery),
                // The tab still loads its document (as Rusty Teams sees too): wait and retry.
                Err(error) if error.to_string().contains(LOADING_DOCUMENT_DENIAL) && Instant::now() < deadline => None,
                Err(error) => return Err(error),
            };
            if let Some(discovery) = discovery
                && (credential_count(&discovery) > 0 || Instant::now() > deadline)
            {
                break discovery;
            }
            thread::sleep(Duration::from_secs(3));
        };
        println!("== Token cache (no secrets) ==\n{}", serde_json::to_string_pretty(&discovery)?);

        let inbox = INBOX.replace("__ACQUIRER__", &acquirer_script());
        println!("== Inbox attempts ==\n{}", serde_json::to_string_pretty(&cdp.evaluate(&session, &inbox)?)?);
        Ok(())
    })();

    let _ = cdp.call(None, "Browser.close", json!({}));
    let _ = child.wait();
    result
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_only_outlook_mail_pages() {
        assert!(is_outlook_mail("https://outlook.cloud.microsoft/mail/inbox"));
        assert!(is_outlook_mail("https://outlook.office.com/mail/"));
        assert!(!is_outlook_mail("https://outlook.cloud.microsoft.evil.example/mail/"));
        assert!(!is_outlook_mail("https://login.microsoftonline.com/mail"));
        assert!(!is_outlook_mail("http://outlook.office.com/mail/"));
    }

    #[test]
    fn acquirer_ends_in_a_factory() {
        let script = acquirer_script();
        assert!(script.ends_with("return acquire;})"));
        assert!(!script.contains("__UNSEAL__") && !script.contains("__ASKS_FOR_SIGN_IN__"));
    }
}
