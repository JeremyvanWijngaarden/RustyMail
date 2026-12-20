//! Outlook mail through the signed-in Outlook Web tab: its token reads the Outlook REST API (v2.0).
//! Graph is not granted to the Outlook Web client, so the REST API is the way in.
//! shortcut: REST v2.0 is deprecated by Microsoft; if it stops answering, move these calls to OWA's own service.svc.

use std::thread;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::browser::{self, Cdp, Result};

const START_URL: &str = "https://outlook.cloud.microsoft/mail/";
const OUTLOOK_HOSTS: [&str; 3] = ["outlook.cloud.microsoft", "outlook.office.com", "outlook.office365.com"];
const API: &str = "https://outlook.office.com/api/v2.0/me";
const SIGN_IN_WAIT: Duration = Duration::from_secs(600);
const READY_WAIT: Duration = Duration::from_secs(120);
/// The tab still loads its document; Rusty Teams sees the same and retries.
const LOADING_DOCUMENT_DENIAL: &str = "Access is denied for this document";

const UNSEAL: &str = include_str!("../assets/rusty-teams/unseal.js");
const FETCH: &str = include_str!("../assets/rusty-teams/fetch.js");
const PAGE_FETCH: &str = include_str!("../assets/page_fetch.js");
/// True once the page's MSAL cache holds a token (plain or sealed).
const HAS_TOKEN: &str = "(() => { for (let i = 0; i < localStorage.length; i++) { try { \
    const e = JSON.parse(localStorage.getItem(localStorage.key(i))); \
    if (e && (e.credentialType === 'AccessToken' || e.credentialType === 'RefreshToken' || (e.id && e.nonce && e.data))) return true; \
    } catch (error) {} } return false; })()";

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Mail {
    pub id: String,
    subject: Option<String>,
    from: Option<Sender>,
    #[serde(default)]
    received_date_time: String,
    #[serde(default)]
    pub is_read: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Sender {
    email_address: Address,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Address {
    name: Option<String>,
    address: Option<String>,
}

impl Mail {
    pub fn subject(&self) -> &str {
        self.subject.as_deref().filter(|s| !s.is_empty()).unwrap_or("(geen onderwerp)")
    }

    pub fn sender(&self) -> &str {
        self.from
            .as_ref()
            .and_then(|from| from.email_address.name.as_deref().or(from.email_address.address.as_deref()))
            .unwrap_or("(onbekend)")
    }

    /// shortcut: shows UTC as the API sends it; convert to local time once we add a date crate.
    pub fn received(&self) -> String {
        self.received_date_time.get(..16).unwrap_or(&self.received_date_time).replace('T', " ") + " UTC"
    }
}

#[derive(Debug)]
pub struct Outlook {
    cdp: Cdp,
    session: String,
    fetch_script: String,
}

impl Outlook {
    /// Starts the browser and waits until the user is signed in to Outlook Web.
    pub fn connect() -> Result<Self> {
        let mut cdp = browser::launch(START_URL)?;
        let target = wait_for_mail_tab(&mut cdp)?;
        let attached = cdp.call(None, "Target.attachToTarget", json!({"targetId": target, "flatten": true}))?;
        let session = attached["sessionId"].as_str().ok_or("no DevTools session id")?.to_owned();
        let fetch_script = PAGE_FETCH.replace("__ACQUIRER__", &acquirer_script());
        let mut outlook = Outlook { cdp, session, fetch_script };
        outlook.wait_until_ready()?;
        Ok(outlook)
    }

    fn wait_until_ready(&mut self) -> Result<()> {
        let deadline = Instant::now() + READY_WAIT;
        loop {
            match self.cdp.evaluate(&self.session, HAS_TOKEN) {
                Ok(Value::Bool(true)) => return Ok(()),
                Ok(_) => {}
                Err(error) if error.to_string().contains(LOADING_DOCUMENT_DENIAL) => {}
                Err(error) => return Err(error),
            }
            if Instant::now() > deadline {
                return Err("Outlook Web gave no token within 2 minutes".into());
            }
            thread::sleep(Duration::from_secs(1));
        }
    }

    fn get(&mut self, url: &str, headers: Value) -> Result<Value> {
        // The token may only go to the Outlook API.
        assert!(url.starts_with(API), "not an Outlook API URL: {url}");
        let request = json!({"url": url, "headers": headers}).to_string();
        let mut answer = self.cdp.evaluate(&self.session, &self.fetch_script.replace("__REQUEST__", &request))?;
        if let Some(error) = answer["error"].as_str() {
            return Err(error.into());
        }
        match answer["status"].as_u64() {
            Some(200) => Ok(answer["body"].take()),
            status => {
                let message = answer["body"]["error"]["message"].as_str().unwrap_or("request failed");
                Err(format!("HTTP {}: {message}", status.unwrap_or(0)).into())
            }
        }
    }

    pub fn inbox(&mut self, count: usize) -> Result<Vec<Mail>> {
        #[derive(Deserialize)]
        struct Page {
            value: Vec<Mail>,
        }
        let url = format!(
            "{API}/mailfolders/inbox/messages?$top={count}&$select=Subject,From,ReceivedDateTime,IsRead&$orderby=ReceivedDateTime%20desc"
        );
        Ok(serde_json::from_value::<Page>(self.get(&url, json!({}))?)?.value)
    }

    /// The message body as plain text (the API converts HTML for us).
    pub fn body(&mut self, id: &str) -> Result<String> {
        let url = format!("{API}/messages/{}?$select=Body", encode(id));
        let message = self.get(&url, json!({"Prefer": "outlook.body-content-type=\"text\""}))?;
        Ok(message["Body"]["Content"].as_str().unwrap_or_default().to_owned())
    }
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
    Err("not signed in to Outlook within 10 minutes".into())
}

/// Rusty Teams' token lookup up to its `acquire` function, as a factory: `(factory)(options)` resolves to `acquire`.
fn acquirer_script() -> String {
    const ACQUIRE_CALL: &str = "const {token, refreshError} = await acquire(resource, scope);";
    let call_at = FETCH.find(ACQUIRE_CALL).expect("fetch.js contains the acquire call");
    format!("{}return acquire;}})", &FETCH[..call_at])
        .replace("__UNSEAL__", UNSEAL)
        .replace("__ASKS_FOR_SIGN_IN__", "() => false") // Teams-specific check, not on Outlook
}

/// Percent-encodes a message id for a URL path (ids are base64 and may hold `/`, `+` and `=`).
fn encode(id: &str) -> String {
    id.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (byte as char).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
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

    #[test]
    fn encodes_base64_ids() {
        assert_eq!(encode("AAMk/a+b=="), "AAMk%2Fa%2Bb%3D%3D");
    }

    #[test]
    fn reads_rest_messages() {
        let mail: Mail = serde_json::from_value(json!({
            "Id": "x", "Subject": null, "IsRead": false, "ReceivedDateTime": "2026-12-20T00:00:26Z",
            "From": {"EmailAddress": {"Name": null, "Address": "hans@example.com"}}
        }))
        .unwrap();
        assert_eq!((mail.subject(), mail.sender()), ("(geen onderwerp)", "hans@example.com"));
        assert_eq!(mail.received(), "2026-12-20 00:00 UTC");
    }
}
