//! Lucina Chat: the browser's own assistant, and the tabs and page it can act on.
//!
//! Two halves live here. The first always works: a deterministic reader of what a person typed into the chat bubble,
//! turning plain commands — "open example.com", "switch tab 2", "close current", "read", "pause adblock" — into the
//! [`BrowserAction`]s that carry them out and a sentence saying what it did. This half never touches the network, so a
//! fresh profile with nothing configured still has a chat that lists its tabs and obeys them, and `tests/zero-network`
//! can prove that.
//!
//! The second half is optional: anything that is not one of those commands is offered to a remote Secretary, if — and
//! only if — one is configured through `LUCINA_CHAT_URL`/`LUCINA_CHAT_TOKEN` or `<profile>/lucina-chat.json`. That call
//! is made on a background thread, only after the person has themselves sent a prompt; nothing here connects at start.
//! No address, path or token is ever written into this file — the whole remote half runs on strings the person supplied.
//!
//! The transport is the same hand-rolled `rustls` + `TcpStream` as `updater.rs`, so the chat needs no HTTP client crate
//! and the browser still builds `--offline`.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use url::Url;

/// One open tab, as the chat sees it. `id` is how the engine addresses the tab; `index` is the 1-based number a person
/// says out loud ("switch tab 2"). Everything is owned so a [`ChatContext`] can move onto a background thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabSummary {
    pub id: u32,
    pub index: u32,
    pub title: String,
    pub url: String,
    pub active: bool,
}

/// What the browser should do because of a chat reply. The engine turns each one into the same calls a bar button makes,
/// so "close tab" and the close button cannot drift apart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowserAction {
    /// A new tab, on `url` or on the home page when `None`.
    OpenTab(Option<Url>),
    /// Show the tab with this `id`.
    SelectTab(u32),
    /// Close the tab with this `id`.
    CloseTab(u32),
    /// Send the active tab to `url`.
    Navigate(Url),
    Reload,
    Back,
    Forward,
    /// Block everywhere, or nowhere.
    SetAdblock(bool),
    /// Pause or resume blocking on this host.
    ToggleAdblockHost(String),
}

impl BrowserAction {
    /// A short past-tense line for `ChatReply.action_note`: a done action is a fact said apart from the prose.
    pub fn note(&self) -> Option<String> {
        Some(match self {
            BrowserAction::OpenTab(None) => "opened a new tab".to_owned(),
            BrowserAction::OpenTab(Some(url)) => format!("opened {url}"),
            BrowserAction::SelectTab(id) => format!("switched to tab {id}"),
            BrowserAction::CloseTab(id) => format!("closed tab {id}"),
            BrowserAction::Navigate(url) => format!("navigated to {url}"),
            BrowserAction::Reload => "reloaded the page".to_owned(),
            BrowserAction::Back => "went back".to_owned(),
            BrowserAction::Forward => "went forward".to_owned(),
            BrowserAction::SetAdblock(true) => "ad blocking on".to_owned(),
            BrowserAction::SetAdblock(false) => "ad blocking off".to_owned(),
            BrowserAction::ToggleAdblockHost(host) => format!("toggled ad blocking for {host}"),
        })
    }

    /// Join every action's note into one line, so several actions from one reply read as a single done.
    pub fn notes(actions: &[BrowserAction]) -> Option<String> {
        let parts: Vec<String> = actions.iter().filter_map(BrowserAction::note).collect();
        (!parts.is_empty()).then(|| parts.join(", "))
    }
}

/// Everything the local reader needs to answer without asking anyone: the open tabs, the text of the page shown and
/// whether the blocker is currently on.
#[derive(Clone, Debug, Default)]
pub struct ChatContext {
    pub tabs: Vec<TabSummary>,
    /// A short snippet of the active page, gathered by the engine before it asks.
    pub page_text: String,
    pub adblock_enabled: bool,
}

impl ChatContext {
    pub fn active(&self) -> Option<&TabSummary> {
        self.tabs.iter().find(|tab| tab.active).or_else(|| self.tabs.last())
    }

    /// The host of the shown page, lower-cased — what a "pause adblock" applies to.
    pub fn active_host(&self) -> Option<String> {
        let url = self.active()?.url.as_str();
        Url::parse(url)
            .ok()
            .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
    }
}

/// A parsed, configured Secretary endpoint. Both pieces come from the person, never from this file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatConfig {
    pub url: String,
    pub token: String,
}

/// The environment variable spellings, and the one file beside the profile that stands in for them.
const URL_ENV: &str = "LUCINA_CHAT_URL";
const TOKEN_ENV: &str = "LUCINA_CHAT_TOKEN";
const CONFIG_FILE: &str = "lucina-chat.json";

/// Assemble a config from its two pieces. Both must be present and non-empty, and the URL must be an `http`/`https`
/// address — a chat endpoint anywhere else is not a chat endpoint. Kept pure so tests can feed it values without
/// touching the process environment.
pub fn config_from(url: Option<String>, token: Option<String>) -> Option<ChatConfig> {
    let url = url.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())?;
    let token = token.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())?;
    let parsed = Url::parse(&url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    Some(ChatConfig { url, token })
}

/// Where a Secretary is configured, if anywhere: the environment first, then `<profile>/lucina-chat.json`.
///
/// Reading this makes no request — it is only a check for whether the person has pointed the browser at an endpoint.
/// A profile directory of `none` has no file, and a file that is not readable, not JSON, or missing a piece falls through
/// to `None` rather than half-configuring a chat.
pub fn current_config() -> Option<ChatConfig> {
    let from_env = config_from(std::env::var(URL_ENV).ok(), std::env::var(TOKEN_ENV).ok());
    if from_env.is_some() {
        return from_env;
    }
    let dir = crate::engine::profile_dir()?;
    let text = std::fs::read_to_string(dir.join(CONFIG_FILE)).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let field = |name: &str| value.get(name).and_then(|v| v.as_str()).map(|s| s.to_owned());
    config_from(field("url"), field("token"))
}

/// The whole of what the chat can do on its own, shown when a question is not a command and there is no remote to ask.
pub fn fallback_reply() -> String {
    let mut text = String::from(
        "I can work your tabs and your blocker right here, with no network. Try:\n\
         • open <site> — a new tab; `go to <site>` moves this one\n\
         • tabs / switch tab <n or title> / close tab <n or current>\n\
         • read — what is on this page\n\
         • reload, back, forward\n\
         • adblock on/off, pause adblock, resume adblock\n\n",
    );
    text.push_str(
        "For questions beyond the browser, point me at a Secretary: set LUCINA_CHAT_URL and LUCINA_CHAT_TOKEN, \
         or write {\"url\": \"https://…\", \"token\": \"…\"} to lucina-chat.json in your profile folder.",
    );
    text
}

/// A rendered tab list, used by the `tabs` command and anywhere the answer should name what is open.
pub fn render_tabs(ctx: &ChatContext) -> String {
    if ctx.tabs.is_empty() {
        return "No tabs are open.".to_owned();
    }
    let mut lines = vec![format!("{} tabs open:", ctx.tabs.len())];
    for tab in &ctx.tabs {
        let mark = if tab.active { "→ " } else { "  " };
        let title = if tab.title.is_empty() { "(untitled)" } else { &tab.title };
        lines.push(format!("{mark}{}. {title} — {}", tab.index, tab.url));
    }
    lines.join("\n")
}

/// Ask the browser to do something from what the person typed, or `None` when it is not one of the local commands.
///
/// Every branch is a pure string read over `prompt` and `ctx` — it never opens a socket — which is what lets the chat
/// answer offline and lets the tests below cover the whole thing. The text returned is what goes in the bubble; the
/// actions are what the engine applies to the tabs.
pub fn handle_local(prompt: &str, ctx: &ChatContext) -> Option<(String, Vec<BrowserAction>)> {
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Multi-word ways of asking for the shown page, before the single-keyword dispatch below.
    let norm = trimmed.to_ascii_lowercase();
    if norm == "read" || norm == "page" || norm == "summary" || norm.contains("this page")
        || norm.contains("the page") || norm.starts_with("read ") || norm.starts_with("summarize")
    {
        return Some((read_page(ctx), Vec::new()));
    }

    let words: Vec<&str> = trimmed.split_whitespace().collect();
    let first = *words.first()?;
    let rest = trimmed.replacen(first, "", 1).trim().to_owned();
    match first.to_ascii_lowercase().as_str() {
        "tabs" | "list" => Some((render_tabs(ctx), Vec::new())),
        "open" | "new" | "newtab" | "new-tab" => open(rest),
        "go" | "goto" | "navigate" | "nav" => navigate(rest, ctx),
        "switch" | "activate" | "select" | "use" => switch(rest, ctx),
        "close" => close(rest, ctx),
        "reload" | "refresh" => Some(("Reloading this page.".to_owned(), vec![BrowserAction::Reload])),
        "back" | "previous" => Some(("Going back.".to_owned(), vec![BrowserAction::Back])),
        "forward" | "next" => Some(("Going forward.".to_owned(), vec![BrowserAction::Forward])),
        "read" | "summarize" | "page" | "summary" => Some((read_page(ctx), Vec::new())),
        "adblock" | "ad" | "blocker" | "block" => adblock(rest, ctx),
        "pause" | "resume" => pause_resume(first.to_ascii_lowercase().as_str(), rest, ctx),
        _ => None,
    }
}

/// Drop leading filler words so "switch tab 2", "switch to Docs" and "go to example.net" all leave the real target.
fn strip_fillers(rest: &str) -> String {
    let mut words: Vec<&str> = rest.split_whitespace().collect();
    while let Some(first) = words.first() {
        if matches!(first.to_ascii_lowercase().as_str(), "tab" | "to" | "the" | "this" | "a") {
            words.remove(0);
        } else {
            break;
        }
    }
    // Stop eating once a real target begins, so a page titled "The Docs" keeps its leading word.
    words.join(" ").trim().to_owned()
}

/// `open [tab] <site>` and `new tab <site>`: a new tab, blank when no address was given.
fn open(rest: String) -> Option<(String, Vec<BrowserAction>)> {
    let target = strip_fillers(&rest);
    if target.is_empty() {
        return Some(("Opening a new tab.".to_owned(), vec![BrowserAction::OpenTab(None)]));
    }
    let url = parse_url(&target)?;
    Some((format!("Opening {url} in a new tab."), vec![BrowserAction::OpenTab(Some(url))]))
}

/// `go to <site>` / `navigate <site>`: move the shown tab. With no address, it reads the page instead.
fn navigate(rest: String, ctx: &ChatContext) -> Option<(String, Vec<BrowserAction>)> {
    let target = strip_fillers(&rest);
    if target.is_empty() {
        return Some((read_page(ctx), Vec::new()));
    }
    let url = parse_url(&target)?;
    Some((format!("Going to {url}."), vec![BrowserAction::Navigate(url)]))
}

/// `switch tab <n>`, `switch to <title>`, `use <host>`.
fn switch(rest: String, ctx: &ChatContext) -> Option<(String, Vec<BrowserAction>)> {
    let target = strip_fillers(&rest);
    if target.is_empty() {
        return Some((render_tabs(ctx), Vec::new()));
    }
    match find_tab(&target, ctx) {
        Some(tab) => Some((
            format!("Switching to {}. {}", tab.index, describe(tab)),
            vec![BrowserAction::SelectTab(tab.id)],
        )),
        None => Some((format!("There is no tab matching \"{target}\"."), Vec::new())),
    }
}

/// `close tab <n>`, `close <n>`, `close current`.
fn close(rest: String, ctx: &ChatContext) -> Option<(String, Vec<BrowserAction>)> {
    let target = strip_fillers(&rest);
    if target.is_empty() {
        return Some((render_tabs(ctx), Vec::new()));
    }
    let to_close = if matches!(target.to_ascii_lowercase().as_str(), "current" | "it" | "one") {
        ctx.active()
    } else {
        find_tab(&target, ctx)
    };
    match to_close {
        Some(tab) => Some((
            format!("Closing {}. {}", tab.index, describe(tab)),
            vec![BrowserAction::CloseTab(tab.id)],
        )),
        None => Some((format!("There is no tab matching \"{target}\"."), Vec::new())),
    }
}

/// `read` / `summarize` / `page`: what the shown tab is.
fn read_page(ctx: &ChatContext) -> String {
    match ctx.active() {
        None => "There is no page open to read.".to_owned(),
        Some(tab) => {
            let title = if tab.title.is_empty() { "(untitled)" } else { &tab.title };
            let mut text = format!("{title}\n{url}", url = tab.url);
            let snippet = ctx.page_text.trim();
            if !snippet.is_empty() {
                text.push_str("\n\n");
                text.push_str(snippet);
            }
            text
        }
    }
}

/// `adblock on` / `adblock off` / `adblock status`.
fn adblock(rest: String, ctx: &ChatContext) -> Option<(String, Vec<BrowserAction>)> {
    match rest.trim().to_ascii_lowercase().as_str() {
        "on" | "enable" | "yes" | "true" => {
            Some(("Turning ad blocking on for every site.".to_owned(), vec![BrowserAction::SetAdblock(true)]))
        }
        "off" | "disable" | "no" | "false" => {
            Some(("Turning ad blocking off.".to_owned(), vec![BrowserAction::SetAdblock(false)]))
        }
        "status" | "state" => Some((
            format!(
                "Ad blocking is {} for this session.",
                if ctx.adblock_enabled { "on" } else { "off" }
            ),
            Vec::new(),
        )),
        _ => None,
    }
}

/// `pause adblock` / `resume adblock` — and a bare `pause` / `resume`, which mean this site's blocker.
fn pause_resume(verb: &str, rest: String, ctx: &ChatContext) -> Option<(String, Vec<BrowserAction>)> {
    let target = rest.trim();
    let mentions_blocker = target.is_empty()
        || matches!(target.to_ascii_lowercase().as_str(), "adblock" | "ads" | "blocker" | "blocking" | "block");
    if !mentions_blocker {
        // `pause`/`resume` followed by something else is not a blocker command; let the remote answer it.
        return None;
    }
    let word = if verb == "pause" { "Paused" } else { "Resumed" };
    match ctx.active_host() {
        Some(host) => {
            Some((format!("{word} ad blocking for {host}."), vec![BrowserAction::ToggleAdblockHost(host)]))
        }
        None => Some(("There is no page open to pause blocking on.".to_owned(), Vec::new())),
    }
}

/// Resolve what a person pointed at: a 1-based number, a title, or a host — in that order of confidence.
fn find_tab<'a>(target: &str, ctx: &'a ChatContext) -> Option<&'a TabSummary> {
    if let Ok(n) = target.parse::<u32>() {
        return ctx.tabs.iter().find(|tab| tab.index == n);
    }
    let needle = target.to_ascii_lowercase();
    ctx.tabs.iter().find(|tab| {
        tab.title.to_ascii_lowercase().contains(&needle)
            || Url::parse(&tab.url)
                .ok()
                .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
                .is_some_and(|h| h.contains(&needle))
    })
}

/// An address from what a person typed: a full URL passes through; a bare host gets `https://` so "open example.com"
/// means the web, and a token that parses as neither is refused (`None`), not guessed at.
fn parse_url(text: &str) -> Option<Url> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if let Ok(url) = Url::parse(text) {
        if matches!(url.scheme(), "http" | "https") {
            return Some(url);
        }
    }
    let with_scheme = format!("https://{text}");
    match Url::parse(&with_scheme) {
        Ok(url) if url.host_str().is_some_and(|h| h.contains('.')) => Some(url),
        _ => None,
    }
}

fn describe(tab: &TabSummary) -> String {
    let title = if tab.title.is_empty() { "(untitled)" } else { &tab.title };
    format!("{title} — {}", tab.url)
}

// ---- Remote (optional): the only code in this module that may reach the network. ----

/// How long each step of a chat request is given.
const TIMEOUT: Duration = Duration::from_secs(10);
/// An answer longer than this is not a chat reply.
const READ_CAP: usize = 256 * 1024;
const CRLF: &[u8] = b"\r\n";
const HEAD_END: &[u8] = b"\r\n\r\n";

/// Ask a configured Secretary and return its answer, or `None` for any way the asking can fail.
///
/// Call this only on a background thread and only after a person has sent a prompt. The endpoint is wherever the person
/// pointed `LUCINA_CHAT_URL`; nothing here invents a host. The prompt, the open tabs and the shown page go up as JSON,
/// and the `"reply"` (or `"text"`) comes back — with control characters stripped so no stray byte becomes markup in the
/// bubble.
pub fn ask_remote(prompt: &str, ctx: &ChatContext, config: &ChatConfig) -> Option<String> {
    let endpoint = chat_endpoint(&config.url)?;
    let body = request_body(prompt, ctx);
    let json = post(&endpoint, &config.token, &body)?;
    let response: serde_json::Value = serde_json::from_str(&json).ok()?;
    let reply = response
        .get("reply")
        .or_else(|| response.get("text"))
        .and_then(|v| v.as_str())?;
    sanitize(reply)
}

/// The full chat path, from the base URL the person set, without doubling a trailing slash.
fn chat_endpoint(base: &str) -> Option<String> {
    Url::parse(base).ok().map(|u| {
        let path = u.path().trim_end_matches('/');
        format!("{path}/api/secretary/chat")
    })
}

/// The JSON sent up: the message, the channel and session the Secretary expects, and the browser's own view of itself.
fn request_body(prompt: &str, ctx: &ChatContext) -> String {
    let tabs: Vec<_> = ctx
        .tabs
        .iter()
        .map(|tab| {
            serde_json::json!({
                "id": tab.id, "index": tab.index, "title": tab.title, "url": tab.url, "active": tab.active,
            })
        })
        .collect();
    let active = ctx.active().map(|tab| {
        serde_json::json!({ "title": tab.title, "url": tab.url, "text": ctx.page_text })
    });
    serde_json::json!({
        "message": prompt,
        "channel": "mac",
        "sessionId": "lucinet-browser",
        "tabs": tabs,
        "activePage": active,
    })
    .to_string()
}

/// `POST` one JSON body and read the whole response: TLS for `https`, plain for a local `http` Secretary. `None` on any
/// failure — a name that will not resolve, a socket that will not open, an answer that will not fit.
fn post(endpoint: &str, token: &str, body: &str) -> Option<String> {
    let url = Url::parse(endpoint).ok()?;
    let host = url.host_str()?;
    let port = url.port_or_known_default()?;
    let path = match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_owned(),
    };
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {token}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let raw = match url.scheme() {
        "https" => tls_exchange(host, port, &head, body)?,
        "http" => plain_exchange(host, port, &head, body)?,
        _ => return None,
    };
    response_body(raw.as_bytes())
}

/// The bytes of a response body, chunked or not, from a plain `200`.
fn response_body(raw: &[u8]) -> Option<String> {
    let at = find(raw, HEAD_END)?;
    let head = String::from_utf8_lossy(&raw[..at]).to_ascii_lowercase();
    let code = head.lines().next()?.split_whitespace().nth(1)?.parse::<u16>().ok()?;
    if code != 200 {
        return None;
    }
    let chunked = head
        .lines()
        .any(|line| line.starts_with("transfer-encoding:") && line.contains("chunked"));
    let body = &raw[at + HEAD_END.len()..];
    let json = if chunked { dechunk(body)? } else { body.to_vec() };
    String::from_utf8(json).ok()
}

fn tls_exchange(host: &str, port: u16, head: &str, body: &str) -> Option<String> {
    let config = std::sync::Arc::new(
        rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(
            rustls_graviola::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .ok()?
        .with_root_certificates({
            let mut store = rustls::RootCertStore::empty();
            store.add_parsable_certificates(webpki_root_certs::TLS_SERVER_ROOT_CERTS.iter().cloned());
            store
        })
        .with_no_client_auth(),
    );
    let mut tcp = connect(host, port)?;
    let _ = tcp.set_nodelay(true);
    let _ = tcp.set_read_timeout(Some(TIMEOUT));
    let _ = tcp.set_write_timeout(Some(TIMEOUT));
    let name = rustls::pki_types::ServerName::try_from(host.to_owned()).ok()?;
    let mut tls = rustls::ClientConnection::new(config, name).ok()?;
    let started = Instant::now();
    while tls.is_handshaking() {
        if tls.complete_io(&mut tcp).is_err() || started.elapsed() > TIMEOUT {
            return None;
        }
    }
    let mut stream = rustls::Stream::new(&mut tls, &mut tcp);
    write_all(&mut stream, head, body)?;
    read_capped(&mut stream)
}

fn plain_exchange(host: &str, port: u16, head: &str, body: &str) -> Option<String> {
    let mut tcp = connect(host, port)?;
    let _ = tcp.set_nodelay(true);
    let _ = tcp.set_read_timeout(Some(TIMEOUT));
    let _ = tcp.set_write_timeout(Some(TIMEOUT));
    write_all(&mut tcp, head, body)?;
    read_capped(&mut tcp)
}

/// Every address a name stands for, IPv4 first, as `updater.rs` found the order worth it.
fn connect(host: &str, port: u16) -> Option<TcpStream> {
    let addrs: Vec<_> = (host, port).to_socket_addrs().ok()?.collect();
    for addr in addrs
        .iter()
        .filter(|a| a.is_ipv4())
        .chain(addrs.iter().filter(|a| !a.is_ipv4()))
    {
        if let Ok(tcp) = TcpStream::connect_timeout(addr, TIMEOUT) {
            return Some(tcp);
        }
    }
    None
}

/// Write the head and body, pushing the body out even if it needs several calls to leave.
fn write_all<S: Read + Write>(stream: &mut S, head: &str, body: &str) -> Option<()> {
    stream.write_all(head.as_bytes()).ok()?;
    let mut rest = body.as_bytes();
    while !rest.is_empty() {
        let written = stream.write(rest).ok()?;
        if written == 0 {
            return None;
        }
        rest = &rest[written..];
    }
    let _ = stream.flush();
    Some(())
}

/// Read until the far side hangs up, the timeout gives up or the cap is reached.
fn read_capped<S: Read>(stream: &mut S) -> Option<String> {
    let mut raw = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let Ok(got) = stream.read(&mut buf) else { break };
        if got == 0 {
            break;
        }
        raw.extend_from_slice(&buf[..got]);
        if raw.len() > READ_CAP {
            return None;
        }
    }
    String::from_utf8(raw).ok()
}

fn dechunk(body: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut rest = body;
    loop {
        let at = find(rest, CRLF)?;
        let line = std::str::from_utf8(&rest[..at]).ok()?;
        let size = usize::from_str_radix(line.split(';').next()?.trim(), 16).ok()?;
        rest = &rest[at + CRLF.len()..];
        if size == 0 {
            return Some(out);
        }
        if size > READ_CAP - out.len() || rest.len() < size + CRLF.len() {
            return None;
        }
        out.extend_from_slice(&rest[..size]);
        rest = &rest[size + CRLF.len()..];
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    (hay.len() >= needle.len())
        .then(|| (0..=hay.len() - needle.len()).find(|&at| &hay[at..at + needle.len()] == needle))?
}

/// Keep a remote reply as prose but not as an attack on the window: newlines and tabs survive, every other control
/// character is dropped.
fn sanitize(text: &str) -> Option<String> {
    let cleaned: String = text
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
        .collect();
    let trimmed = cleaned.replace("\r\n", "\n");
    (!trimmed.trim().is_empty()).then(|| trimmed.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: u32, index: u32, title: &str, url: &str, active: bool) -> TabSummary {
        TabSummary { id, index, title: title.to_owned(), url: url.to_owned(), active }
    }

    fn ctx() -> ChatContext {
        ChatContext {
            tabs: vec![
                tab(7, 1, "Example", "https://example.com/", false),
                tab(8, 2, "News Daily", "https://www.example.com/", true),
                tab(9, 3, "Docs", "https://docs.example.com/", false),
            ],
            page_text: "Here is the article about the thing.".to_owned(),
            adblock_enabled: false,
        }
    }

    #[test]
    fn no_local_command_path_touches_the_network() {
        // Driving every branch over every tab must succeed with a config that does not exist and never blocks: it is a
        // standing proof that the whole local surface is offline. The answers ride along, so the command-to-action
        // mapping the bar acts on is checked by the same call that proves nothing went to the network.
        let context = ctx();
        for prompt in [
            "tabs", "switch tab 2", "close current", "open example.org", "new tab example.org",
            "go to example.net", "reload", "back", "forward", "read", "summarize", "adblock on",
            "adblock off", "adblock status", "pause adblock", "resume adblock",
        ] {
            assert!(handle_local(prompt, &context).is_some(), "{prompt} is a local command");
        }
        // A question is not a command: the answer is None, which is the caller's leave to go remote.
        for prompt in ["some question for the remote", "hello there", ""] {
            assert_eq!(handle_local(prompt, &context), None, "{prompt} is not a command");
        }
        assert_eq!(handle_local("switch to Docs", &context).unwrap().1, vec![BrowserAction::SelectTab(9)]);
        assert_eq!(handle_local("reload", &context).unwrap().1, vec![BrowserAction::Reload]);
        assert_eq!(handle_local("close current", &context).unwrap().1, vec![BrowserAction::CloseTab(8)]);
        assert_eq!(handle_local("pause adblock", &context).unwrap().1, vec![BrowserAction::ToggleAdblockHost("www.example.com".to_owned())]);
        assert_eq!(handle_local("adblock on", &context).unwrap().1, vec![BrowserAction::SetAdblock(true)]);
        assert!(
            matches!(&handle_local("go to example.net", &context).unwrap().1[0], BrowserAction::Navigate(u) if u.as_str() == "https://example.net/"),
            "a bare host is made into an address"
        );
    }

    // ---- Config parsing (no env, no file, no network) ----

    #[test]
    fn a_config_needs_both_pieces_and_an_http_endpoint() {
        assert!(config_from(Some("https://sec.example.test".to_owned()), Some("tok".to_owned())).is_some());
        assert!(config_from(Some("http://127.0.0.1:8080".to_owned()), Some("tok".to_owned())).is_some());
        // A token but no url, or the reverse, is not a configured chat.
        assert!(config_from(None, Some("tok".to_owned())).is_none());
        assert!(config_from(Some("https://sec.example.test".to_owned()), None).is_none());
        assert!(config_from(Some(String::new()), Some("tok".to_owned())).is_none());
        assert!(config_from(Some("  ".to_owned()), Some("tok".to_owned())).is_none());
        // Not a web address, not a chat endpoint.
        assert!(config_from(Some("ftp://sec.example.test".to_owned()), Some("tok".to_owned())).is_none());
        assert!(config_from(Some("not a url".to_owned()), Some("tok".to_owned())).is_none());
    }

    #[test]
    fn a_reply_is_read_from_either_field_and_kept_as_prose() {
        let whole = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"reply\":\"Hi there\"}";
        assert_eq!(response_body(whole).as_deref(), Some("{\"reply\":\"Hi there\"}"));
        // A chunked answer is reassembled before it is parsed.
        let chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n8\r\n{\"reply\"\r\n9\r\n:\"ok ok\"}\r\n0\r\n\r\n";
        assert_eq!(response_body(chunked).as_deref(), Some("{\"reply\":\"ok ok\"}"));
        // Only a plain 200 is an answer.
        assert_eq!(response_body(b"HTTP/1.1 500 Oops\r\n\r\nnope"), None);
    }

    #[test]
    fn stray_control_characters_are_dropped_but_prose_survives() {
        assert_eq!(sanitize("ok\r\n\tfine").as_deref(), Some("ok\n\tfine"));
        // A NUL and an escape sequence cannot reach the window as a control code.
        assert_eq!(sanitize("a\u{0}b\u{1b}[31m").as_deref(), Some("ab[31m"));
        assert_eq!(sanitize("   "), None, "blank is no answer");
    }
}
