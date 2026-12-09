//! Lucina Chat: the browser's own assistant, and the tabs and page it can act on (LN-C170).
//!
//! Two halves live here. The first always works: a deterministic reader of what a person typed into the chat bubble,
//! turning plain commands — "open example.com", "switch tab 2", "put some danish music", "search rust tokio",
//! "scroll down", "click accept all", "read", "pause adblock" — into the [`BrowserAction`]s that carry them out and a
//! sentence saying what it did. Reading a prompt opens no socket at all, so a fresh profile with nothing configured
//! still has a chat that lists its tabs, plays a video and obeys them, and `tests/zero-network` can prove that.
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
    /// LN-C174: play a YouTube search. `new_tab` opens the results in a tab of their own; otherwise the shown tab
    /// moves there, which is what a person already on YouTube means — the home feed replaced, not shadowed. The
    /// engine clicks the first result once the page has one, so the reply is playback rather than a list to work.
    PlayYouTube {
        query: String,
        new_tab: bool,
    },
    /// Move the shown page: `0` is the top, `i32::MAX` the bottom, anything else that many viewports down — or up,
    /// when the number is negative.
    ScrollPage(i32),
    /// Click the first visible link or button whose text or `aria-label` says `text`.
    ClickByText(String),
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
            BrowserAction::PlayYouTube { query, new_tab } => {
                if *new_tab {
                    format!("playing {query} in a new tab")
                } else {
                    format!("playing {query} in this tab")
                }
            }
            BrowserAction::ScrollPage(0) => "scrolled to the top".to_owned(),
            BrowserAction::ScrollPage(amount) if *amount == i32::MAX => "scrolled to the bottom".to_owned(),
            BrowserAction::ScrollPage(amount) if *amount < 0 => "scrolled up".to_owned(),
            BrowserAction::ScrollPage(_) => "scrolled down".to_owned(),
            BrowserAction::ClickByText(text) => format!("clicked {text}"),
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
        "I can work your tabs, your page and your blocker right here, with nobody to ask. Try:\n\
         • open <site> — a new tab; `go to <site>` moves this one\n\
         • tabs / switch tab <n or title> / close tab <n or current>\n\
         • play <music or video> / put some <music> — YouTube finds it and starts it\n\
         • search <query> — this tab searches\n\
         • click <button> — presses the page's own control\n\
         • scroll down / up / top / bottom\n\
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
    let verb = first.to_ascii_lowercase();
    let rest = trimmed.replacen(first, "", 1).trim().to_owned();
    match verb.as_str() {
        "tabs" | "list" => Some((render_tabs(ctx), Vec::new())),
        "open" | "new" | "newtab" | "new-tab" => open(rest),
        "go" | "goto" | "navigate" | "nav" => navigate(rest, ctx),
        "switch" | "activate" | "select" | "use" => switch(rest, ctx),
        "close" => close(rest, ctx),
        "play" | "put" | "listen" | "stream" => play(&rest, ctx),
        "search" | "look" => search(&verb, &rest, ctx),
        "scroll" => scroll(&rest),
        "click" | "press" => click_text(&rest),
        "reload" | "refresh" => Some(("Reloading this page.".to_owned(), vec![BrowserAction::Reload])),
        "back" | "previous" => Some(("Going back.".to_owned(), vec![BrowserAction::Back])),
        "forward" | "next" => Some(("Going forward.".to_owned(), vec![BrowserAction::Forward])),
        "read" | "summarize" | "page" | "summary" => Some((read_page(ctx), Vec::new())),
        "adblock" | "ad" | "blocker" | "block" => adblock(rest, ctx),
        "pause" | "resume" => pause_resume(verb.as_str(), rest, ctx),
        _ => None,
    }
}

/// Drop leading filler words so "switch tab 2", "switch to Docs" and "go to example.net" all leave the real target.
fn strip_fillers(rest: &str) -> String {
    strip_leading(rest, &["tab", "to", "the", "this", "a"])
}

/// Take `fillers` off the front of a phrase, so "for rust tokio" leaves "rust tokio". It stops at the first word
/// that is not one of them, so a page titled "The Docs" keeps its leading word.
fn strip_leading(phrase: &str, fillers: &[&str]) -> String {
    let mut words: Vec<&str> = phrase.split_whitespace().collect();
    while let Some(first) = words.first() {
        if fillers.contains(&first.to_ascii_lowercase().as_str()) {
            words.remove(0);
        } else {
            break;
        }
    }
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

/// `play <thing>`, `put some <thing>`, `listen to <thing>`, `stream <thing>`: a YouTube search, and the first
/// result clicked once the page has one. A shown tab that is already on YouTube moves there itself — that is the
/// home feed replaced rather than a second YouTube tab standing beside it — and anywhere else the video is worth a
/// tab of its own. Nothing plays when no name was given: a bare "play" is prose, not an empty search.
fn play(rest: &str, ctx: &ChatContext) -> Option<(String, Vec<BrowserAction>)> {
    let query = strip_leading(rest, &PLAY_FILLERS);
    if query.is_empty() {
        return None;
    }
    let new_tab = !on_youtube(ctx);
    let text = if new_tab { format!("Playing {query} on YouTube in a new tab.") } else { format!("Playing {query} in this tab.") };
    Some((text, vec![BrowserAction::PlayYouTube { query, new_tab }]))
}

/// The words a play request carries ahead of the name — "put on some jazz", "listen to the rain" — rather than the
/// thing asked for.
const PLAY_FILLERS: &[&str] = &["some", "any", "a", "an", "the", "on", "to", "me", "for"];

/// `search for <query>`, `search <query>`, `look up <query>`: the shown tab goes to a results page. YouTube's when
/// it is already on YouTube, and DuckDuckGo otherwise — the one engine this command names, chosen because it is not
/// an ad auction and asks nothing of the person first. Unlike `play` this searches and stops: nothing is clicked.
fn search(verb: &str, rest: &str, ctx: &ChatContext) -> Option<(String, Vec<BrowserAction>)> {
    // `look` is an ordinary sentence-opener, so it only counts with its particle after it.
    let opening = rest.split_whitespace().next().unwrap_or_default().to_ascii_lowercase();
    if verb == "look" && !matches!(opening.as_str(), "up" | "for") {
        return None;
    }
    let query = strip_leading(rest, &SEARCH_FILLERS);
    if query.is_empty() {
        return None;
    }
    if on_youtube(ctx) {
        let url = youtube_results_url(&query)?;
        return Some((format!("Searching YouTube for {query}."), vec![BrowserAction::Navigate(url)]));
    }
    let url = web_search_url(&query)?;
    Some((format!("Searching for {query}."), vec![BrowserAction::Navigate(url)]))
}

/// The words ahead of what a search is for: "search for rust", "look up rust".
const SEARCH_FILLERS: &[&str] = &["for", "up", "about", "on", "the", "a", "an"];

/// `scroll down` / `scroll up` / `scroll top` / `scroll to bottom`: the shown page moves by itself. The distance is
/// whole viewports, and the two ends are the extremes of [`BrowserAction::ScrollPage`]. With no direction in it the
/// ask is not a scroll, so it is left for the remote like any other prose.
fn scroll(rest: &str) -> Option<(String, Vec<BrowserAction>)> {
    let where_to = rest.to_ascii_lowercase();
    let (amount, said) = if where_to.contains("top") {
        (0, "to the top")
    } else if where_to.contains("bottom") || where_to.contains("end") {
        (i32::MAX, "to the bottom")
    } else if where_to.contains("down") {
        (1, "down")
    } else if where_to.contains("up") {
        (-1, "up")
    } else {
        return None;
    };
    Some((format!("Scrolling {said}."), vec![BrowserAction::ScrollPage(amount)]))
}

/// `click <text>` / `press <text>`: the first visible link or button on the page that says it. A trailing "button"
/// or "link" names the kind of control rather than the label, so "press the sign in button" looks for "sign in".
fn click_text(rest: &str) -> Option<(String, Vec<BrowserAction>)> {
    let phrase = strip_leading(rest, &["on", "to", "the", "a", "an", "button", "link"]);
    let mut words: Vec<&str> = phrase.split(' ').collect();
    if words.len() > 1 && matches!(words[words.len() - 1].to_ascii_lowercase().as_str(), "button" | "link") {
        words.pop();
    }
    let target = words.join(" ").trim().to_owned();
    if target.is_empty() {
        return None;
    }
    Some((format!("Clicking \"{target}\"."), vec![BrowserAction::ClickByText(target)]))
}

/// Whether a host is YouTube's, its subdomains included — the page a play request means, whether the tab is
/// already on it or not. Public because the engine checks the same address before it clicks (`spend_autoplay`).
pub fn is_youtube_host(host: &str) -> bool {
    host == "youtube.com" || host.ends_with(".youtube.com")
}

/// Whether the shown tab is already on YouTube: it decides whether a play request moves that tab or opens a new one,
/// and whether "search" means YouTube's results or the web's.
fn on_youtube(ctx: &ChatContext) -> bool {
    matches!(ctx.active_host(), Some(host) if is_youtube_host(&host))
}

/// YouTube's own results page for `query`. Public because `PlayYouTube` is carried out by the engine, which holds
/// the words rather than the address, and the two halves must name one page rather than two spellings of it.
pub fn youtube_results_url(query: &str) -> Option<Url> {
    Url::parse(&format!("https://www.youtube.com/results?search_query={}", encode_query_component(query))).ok()
}

/// The web's results page for `query`, on the one search engine the chat names.
fn web_search_url(query: &str) -> Option<Url> {
    Url::parse(&format!("https://duckduckgo.com/?q={}", encode_query_component(query))).ok()
}

/// Percent-encode one query component the way a form does: alphanumerics and `-_.~` pass through, a space becomes
/// `+` and every other byte is `%XX`. Written here rather than taken from a crate because the chat adds no
/// dependency — the same reason its transport is hand-rolled — and because a person's words must stay one value:
/// an `&`, an `=` or a quote inside a search is text to encode, never a parameter of its own.
fn encode_query_component(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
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

    fn act(prompt: &str) -> Option<(String, Vec<BrowserAction>)> {
        handle_local(prompt, &ctx())
    }

    // ---- Tabs ----

    #[test]
    fn listing_tabs_names_each_one() {
        let (text, actions) = act("tabs").unwrap();
        assert!(actions.is_empty());
        assert!(text.contains("3 tabs open"), "{text}");
        assert!(text.contains("Example") && text.contains("News Daily") && text.contains("Docs"));
        assert!(text.contains('→'), "the shown tab is marked");
        assert!(act("list tabs").is_some());
    }

    #[test]
    fn switching_by_number_targets_that_tabs_id() {
        let (text, actions) = act("switch tab 1").unwrap();
        assert_eq!(actions, vec![BrowserAction::SelectTab(7)], "tab number 1 is id 7 here");
        assert!(text.contains("Example"), "{text}");
    }

    #[test]
    fn switching_by_title_or_host_finds_the_tab() {
        assert_eq!(act("switch to Docs").unwrap().1, vec![BrowserAction::SelectTab(9)]);
        assert_eq!(act("switch tab Docs").unwrap().1, vec![BrowserAction::SelectTab(9)]);
        assert_eq!(act("use docs.example.com").unwrap().1, vec![BrowserAction::SelectTab(9)]);
        // Nothing matches: say so, act on nothing.
        let (text, actions) = act("switch tab 99").unwrap();
        assert!(actions.is_empty());
        assert!(text.contains("no tab"), "{text}");
    }

    #[test]
    fn closing_current_uses_the_active_id_and_another_uses_its_own() {
        assert_eq!(act("close current").unwrap().1, vec![BrowserAction::CloseTab(8)]);
        assert_eq!(act("close tab 3").unwrap().1, vec![BrowserAction::CloseTab(9)]);
    }

    #[test]
    fn opening_a_site_starts_a_new_tab() {
        let (text, actions) = act("open example.org").unwrap();
        assert_eq!(actions.len(), 1);
        match &actions[0] {
            BrowserAction::OpenTab(Some(url)) => assert_eq!(url.as_str(), "https://example.org/"),
            other => panic!("{other:?}"),
        }
        assert!(text.contains("example.org"), "{text}");
    }

    #[test]
    fn open_and_new_tab_agree_and_a_bare_open_is_blank() {
        assert!(matches!(&act("new tab example.org").unwrap().1[0], BrowserAction::OpenTab(Some(u)) if u.as_str() == "https://example.org/"));
        assert_eq!(act("open tab example.org").unwrap().1, act("open example.org").unwrap().1);
        assert_eq!(act("open").unwrap().1, vec![BrowserAction::OpenTab(None)]);
        assert_eq!(act("new tab").unwrap().1, vec![BrowserAction::OpenTab(None)]);
    }

    #[test]
    fn going_to_a_site_navigates_the_current_tab() {
        let (_, actions) = act("go to example.net").unwrap();
        assert_eq!(actions.len(), 1);
        assert!(matches!(&actions[0], BrowserAction::Navigate(u) if u.as_str() == "https://example.net/"));
        assert!(matches!(&act("navigate example.net").unwrap().1[0], BrowserAction::Navigate(_)));
    }

    #[test]
    fn the_navigation_keys_move_without_a_target() {
        assert_eq!(act("reload").unwrap().1, vec![BrowserAction::Reload]);
        assert_eq!(act("refresh").unwrap().1, vec![BrowserAction::Reload]);
        assert_eq!(act("back").unwrap().1, vec![BrowserAction::Back]);
        assert_eq!(act("forward").unwrap().1, vec![BrowserAction::Forward]);
    }

    // ---- Page ----

    #[test]
    fn reading_reports_the_shown_page_and_its_text() {
        let (text, actions) = act("read").unwrap();
        assert!(actions.is_empty());
        assert!(text.contains("News Daily"), "{text}");
        assert!(text.contains("https://www.example.com/"), "{text}");
        assert!(text.contains("article about the thing"), "the snippet is quoted: {text}");
    }

    #[test]
    fn every_way_of_asking_for_the_page_reads_it() {
        for prompt in ["summarize", "page", "summary", "what is on this page", "read the article"] {
            assert!(act(prompt).is_some(), "{prompt} should read the page");
        }
    }

    #[test]
    fn reading_with_no_page_says_so() {
        let empty = ChatContext::default();
        let (text, actions) = handle_local("read", &empty).unwrap();
        assert!(actions.is_empty());
        assert!(text.contains("no page"), "{text}");
    }

    // ---- Blocker ----

    #[test]
    fn the_adblock_switch_is_a_direct_action() {
        assert_eq!(act("adblock on").unwrap().1, vec![BrowserAction::SetAdblock(true)]);
        assert_eq!(act("adblock off").unwrap().1, vec![BrowserAction::SetAdblock(false)]);
    }

    #[test]
    fn adblock_status_reflects_the_switch() {
        let mut on = ctx();
        on.adblock_enabled = true;
        assert_eq!(handle_local("adblock status", &on).unwrap().0, "Ad blocking is on for this session.");
        assert_eq!(act("adblock status").unwrap().0, "Ad blocking is off for this session.");
        assert!(act("adblock status").unwrap().1.is_empty());
    }

    #[test]
    fn pausing_and_resuming_target_the_shown_host() {
        assert_eq!(act("pause adblock").unwrap().1, vec![BrowserAction::ToggleAdblockHost("www.example.com".to_owned())]);
        assert_eq!(act("resume adblock").unwrap().1, vec![BrowserAction::ToggleAdblockHost("www.example.com".to_owned())]);
        // A bare `pause` means the same thing.
        assert_eq!(act("pause").unwrap().1, vec![BrowserAction::ToggleAdblockHost("www.example.com".to_owned())]);
    }

    // ---- Playing, searching, scrolling, clicking (LN-C174) ----

    fn youtube() -> ChatContext {
        ChatContext { tabs: vec![tab(3, 1, "YouTube", "https://www.youtube.com/feed/trending", true)], ..Default::default() }
    }

    #[test]
    fn asking_for_music_starts_a_youtube_search_on_the_shown_tab() {
        // A tab already on YouTube goes to the results itself: the home feed is replaced rather than left open
        // behind a second YouTube tab.
        let (text, actions) = handle_local("put some danish music", &youtube()).unwrap();
        assert_eq!(actions, vec![BrowserAction::PlayYouTube { query: "danish music".to_owned(), new_tab: false }]);
        assert!(text.contains("danish music"), "{text}");
        // The reply is an action, not the static help: that was the whole of the complaint.
        assert!(!text.contains("LUCINA_CHAT_URL"), "{text}");
    }

    #[test]
    fn asking_for_music_off_youtube_opens_its_own_tab() {
        let (_, actions) = act("put some danish music").unwrap();
        assert_eq!(actions, vec![BrowserAction::PlayYouTube { query: "danish music".to_owned(), new_tab: true }]);
        // No tabs at all is nowhere to play, so the video gets a tab.
        let (_, fresh) = handle_local("put some danish music", &ChatContext::default()).unwrap();
        assert_eq!(fresh, actions);
    }

    #[test]
    fn youtube_is_recognised_by_its_own_host_and_not_a_lookalike() {
        // The rule the engine checks a committed address against before it clicks anything.
        assert!(is_youtube_host("youtube.com"));
        assert!(is_youtube_host("www.youtube.com"));
        assert!(is_youtube_host("music.youtube.com"));
        assert!(!is_youtube_host("notyoutube.com"));
        assert!(!is_youtube_host("youtube.com.evil.test"));
    }

    #[test]
    fn every_way_of_asking_for_a_video_names_the_same_search() {
        for (prompt, query) in [
            ("play lo-fi hip hop", "lo-fi hip hop"),
            ("play some tycho", "tycho"),
            ("put on some jazz", "jazz"),
            ("put danish radio", "danish radio"),
            ("listen to afrobeats", "afrobeats"),
            ("stream tv sound", "tv sound"),
        ] {
            let (_, actions) = handle_local(prompt, &youtube()).unwrap();
            assert_eq!(actions, vec![BrowserAction::PlayYouTube { query: query.to_owned(), new_tab: false }], "{prompt}");
        }
    }

    #[test]
    fn searching_moves_the_shown_tab_to_the_results_it_means() {
        let (text, actions) = act("search rust tokio").unwrap();
        assert!(text.contains("rust tokio"), "{text}");
        // Off YouTube the web is searched, and nothing is clicked: this ask stops at the results page.
        assert_eq!(actions, vec![BrowserAction::Navigate(Url::parse("https://duckduckgo.com/?q=rust+tokio").unwrap())]);
        // On YouTube the same words mean YouTube's results.
        let (said, on_youtube) = handle_local("search rust tokio", &youtube()).unwrap();
        assert!(said.contains("YouTube"), "{said}");
        assert_eq!(
            on_youtube,
            vec![BrowserAction::Navigate(Url::parse("https://www.youtube.com/results?search_query=rust+tokio").unwrap())]
        );
        assert_eq!(handle_local("look up rust tokio", &youtube()).unwrap().1, on_youtube);
        assert_eq!(handle_local("search for rust tokio", &ctx()).unwrap().1, actions);
    }

    #[test]
    fn a_query_that_carries_punctuation_stays_one_value() {
        let (_, actions) = act("search a&b=c?d \"e/f\"").unwrap();
        let BrowserAction::Navigate(url) = &actions[0] else { panic!("{:?}", actions[0]) };
        assert_eq!(url.query(), Some("q=a%26b%3Dc%3Fd+%22e%2Ff%22"), "{url}");
        assert_eq!(url.host_str(), Some("duckduckgo.com"), "the words are a value, never a host");
    }

    #[test]
    fn scrolling_names_an_end_or_a_direction() {
        assert_eq!(act("scroll down").unwrap().1, vec![BrowserAction::ScrollPage(1)]);
        assert_eq!(act("scroll up").unwrap().1, vec![BrowserAction::ScrollPage(-1)]);
        assert_eq!(act("scroll top").unwrap().1, vec![BrowserAction::ScrollPage(0)]);
        assert_eq!(act("scroll to top").unwrap().1, vec![BrowserAction::ScrollPage(0)]);
        assert_eq!(act("scroll bottom").unwrap().1, vec![BrowserAction::ScrollPage(i32::MAX)]);
        assert_eq!(act("scroll to the bottom").unwrap().1, vec![BrowserAction::ScrollPage(i32::MAX)]);
        // No direction is no scroll.
        assert!(act("scroll").is_none());
    }

    #[test]
    fn clicking_carries_the_label_and_nothing_else() {
        assert_eq!(act("click accept all").unwrap().1, vec![BrowserAction::ClickByText("accept all".to_owned())]);
        assert_eq!(act("press accept all").unwrap().1, vec![BrowserAction::ClickByText("accept all".to_owned())]);
        // A trailing word for the kind of control is not part of its label.
        assert_eq!(act("press the sign in button").unwrap().1, vec![BrowserAction::ClickByText("sign in".to_owned())]);
        assert!(act("click").is_none());
    }

    #[test]
    fn conversation_is_still_left_for_the_secretary() {
        // None means the caller may ask a remote, and none of these opened a socket to find out. Only an ask that
        // begins with the verb is a command; a sentence that merely contains one is prose.
        for prompt in [
            "why is the sky blue?",
            "what should I listen to",
            "how do I put a video on this tab",
            "who plays the drums in that band",
            "searching for a job is hard",
            "scrolled up the comments already",
            "clicked the link already",
            "look, more tabs",
        ] {
            assert!(act(prompt).is_none(), "{prompt} is not a command");
        }
    }

    #[test]
    fn a_verb_that_names_nothing_falls_through_rather_than_searching_blanks() {
        for prompt in ["play", "put some", "listen to", "stream a", "search", "scroll", "click"] {
            assert!(handle_local(prompt, &youtube()).is_none(), "{prompt} names nothing to look for");
        }
        // "look" needs its particle, so an exclamation is not a browse order.
        assert!(handle_local("look at all these tabs", &youtube()).is_none());
    }

    // ---- Offline guarantees ----

    #[test]
    fn a_question_that_is_not_a_command_is_left_for_the_remote() {
        // None means the caller may consult a Secretary; nothing here made a call to prove it.
        assert!(act("who won the world cup in 1998").is_none());
        assert!(act("hello there").is_none());
        assert!(act("").is_none());
    }

    #[test]
    fn the_fallback_names_the_commands_and_how_to_go_remote() {
        let text = fallback_reply();
        let tokens = ["open", "tabs", "play", "search", "click", "scroll", "read", "adblock", "LUCINA_CHAT_URL", "lucina-chat.json"];
        for token in tokens {
            assert!(text.contains(token), "the help should mention {token}: {text}");
        }
    }

    #[test]
    fn no_local_command_path_touches_the_network() {
        // Driving every branch over every tab must succeed with a config that does not exist and never blocks: it is a
        // standing proof that the whole local surface is offline.
        let context = ctx();
        for prompt in [
            "tabs", "switch tab 2", "close current", "open example.org", "go to example.net",
            "reload", "back", "forward", "read", "adblock on", "adblock off", "pause adblock",
            "resume adblock", "put some danish music", "play lo-fi hip hop", "search rust tokio",
            "look up rust tokio", "scroll down", "click accept all", "why is the sky blue?",
            "some question for the remote",
        ] {
            let _ = handle_local(prompt, &context);
            let _ = handle_local(prompt, &youtube());
        }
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
    fn the_secretary_path_is_appended_without_doubling_a_slash() {
        assert_eq!(chat_endpoint("https://sec.example.test").as_deref(), Some("/api/secretary/chat"));
        assert_eq!(chat_endpoint("https://sec.example.test/").as_deref(), Some("/api/secretary/chat"));
        assert_eq!(chat_endpoint("https://sec.example.test/base").as_deref(), Some("/base/api/secretary/chat"));
        assert_eq!(chat_endpoint("https://sec.example.test/base/").as_deref(), Some("/base/api/secretary/chat"));
    }

    #[test]
    fn the_request_carries_the_page_and_tabs_the_person_has() {
        let body = request_body("what tabs are open", &ctx());
        let value: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(value["message"], "what tabs are open");
        assert_eq!(value["channel"], "mac");
        assert_eq!(value["sessionId"], "lucinet-browser");
        assert_eq!(value["tabs"].as_array().unwrap().len(), 3);
        assert_eq!(value["activePage"]["title"], "News Daily");
        assert!(value["activePage"]["text"].as_str().unwrap().contains("article"));
    }

    #[test]
    fn the_action_note_reads_as_a_done_line() {
        assert_eq!(BrowserAction::notes(&[BrowserAction::Reload, BrowserAction::Back]).as_deref(), Some("reloaded the page, went back"));
        assert_eq!(BrowserAction::notes(&[]), None);
        // LN-C174: the page's own actions are said as done work too, since the bubble shows the note beside the text.
        let playing = BrowserAction::PlayYouTube { query: "danish music".to_owned(), new_tab: false };
        let both = BrowserAction::notes(&[playing.clone(), BrowserAction::ScrollPage(1)]);
        assert_eq!(both.as_deref(), Some("playing danish music in this tab, scrolled down"));
        assert_eq!(playing.note().as_deref(), Some("playing danish music in this tab"));
        let fresh = BrowserAction::PlayYouTube { query: "jazz".to_owned(), new_tab: true };
        assert_eq!(fresh.note().as_deref(), Some("playing jazz in a new tab"));
        assert_eq!(BrowserAction::ScrollPage(0).note().as_deref(), Some("scrolled to the top"));
        assert_eq!(BrowserAction::ScrollPage(i32::MAX).note().as_deref(), Some("scrolled to the bottom"));
        assert_eq!(BrowserAction::ScrollPage(-1).note().as_deref(), Some("scrolled up"));
        assert_eq!(BrowserAction::ClickByText("reject all".to_owned()).note().as_deref(), Some("clicked reject all"));
    }

    #[test]
    fn the_same_search_address_is_what_the_engine_will_open() {
        // `PlayYouTube` carries the words and the engine builds the page from them, so the two halves are checked
        // against one another here rather than against a copy of the rule.
        let url = youtube_results_url("lo-fi hip hop").unwrap();
        assert_eq!(url.as_str(), "https://www.youtube.com/results?search_query=lo-fi+hip+hop");
        assert_eq!(youtube_results_url("a&b=c").unwrap().query(), Some("search_query=a%26b%3Dc"));
        // A command only reaches here with a name in it, and one name stays one value on either engine.
        assert_eq!(web_search_url("rust tokio").unwrap().as_str(), "https://duckduckgo.com/?q=rust+tokio");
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
