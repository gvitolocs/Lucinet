//! Drive LucinaNet's engine over its accessibility socket, from a shell or an agent, with no GUI and
//! no screen reading: the same requests `lucina-devd` and [`lucinanet_ax::serve`] answer — `tree`,
//! `find`, `act`, `navigate`, `wait`, `tabs`, the history steps, `press`, `screenshot`, `status` and
//! the deep ones (`eval`, `inspect`, `click-at`, `click`, `type`, `fill`, `console`).
//!
//! ```text
//! lucinet-ctl [--socket <path>] [--json] <command> [args]
//!
//!   tree                              the page as Lucina reads it (the reply's text)
//!   json                              the whole tree reply, with states and coordinate space
//!   status                            url, title, loading, vpn, tabs, last errors
//!   find <query> [--role r] [--limit n]
//!   act <id> <action> [value]         acts on the current tree (version fetched first)
//!   navigate <url> [--wait load|idle|text] [--text t] [--timeout ms]
//!   back | forward | reload [--wait load|idle|text] [--text t] [--timeout ms]
//!   wait <load|idle|text> [text] [--timeout ms]
//!   wait --selector <css> [--state attached|visible|enabled|hidden] [--timeout ms]
//!   tabs list | new [url] | switch <id> | close <id>
//!   press <key>                       a named key, one character, or a chord: Control+a, Shift+Tab
//!   click --selector <css> [--nth n]  the element a selector matches, actionability first, then a click
//!   click-at <x> <y>                  a real click at a point, then the window as it is after
//!   type [--selector <css>] [--nth n] <text>     keys, to the focused element or to that one
//!   fill --selector <css> [--nth n] <text>       the same, after emptying the field by keys
//!   screenshot <path.png>             the engine writes the window out
//!   eval <expr>                       runs the expression in the page, prints what it evaluated to
//!   inspect --at <x>,<y>              the hit-test stack there, with rects and computed styles
//!   inspect --selector <css> [--limit n]
//!   inspect --overlays                everything that could be covering the window
//!   console [--limit n]               what the page logged (the newest n lines)
//! ```
//!
//! Two coordinate spaces, and every reply names which one it is in. A node's `bounds` are in the
//! document's own CSS pixels — the reply says `bounds_coordinate_space: "document_css"` — and
//! subtracting the reply's `scroll` from them gives the same box in the window. `<x> <y>` for
//! `inspect --at`, `click-at` and `type`'s point are the window's CSS pixels, the space a
//! `getBoundingClientRect()` answers in, which is what makes the round trip work: read a rect, click
//! that point, hit that element. The engine maps the point through the page's scroll and the window's
//! scale factor, so a screen at `devicePixelRatio: 1.302` needs nothing said about it.
//!
//! `click`, `type` and `fill` ask the page before they act, the way a browser's own automation does:
//! the element must be attached, visible, enabled, no longer moving, and not painted over by anything
//! that is not its own child. A refusal says which of those it was — `selector_not_found`,
//! `selector_ambiguous`, `selector_out_of_range`, `not_visible`, `disabled`, `blocked_by`,
//! `not_stable`, `out_of_viewport`, `wait_timeout` — and an `--json` reply carries the element it
//! resolved, the point it clicked and what it hit, the url and the focused element before and after.
//! Keys go in as real keyboard events, character by character, so a page's own `input` and `change`
//! handlers run: nothing here writes a `.value`.
//!
//! The exit status is 0 only when the page said yes. It is 2 for a bad command line and 1 for
//! anything the browser refused or never answered, including a `wait` that timed out and a `tabs`
//! switch the strip never carried out, so a script branches on the number and reads `--json` for the
//! reason.
//!
//! The socket is `--socket <path>`, else `$LUCINANET_AX`, else — on macOS — the per-app
//! `~/Library/Application Support/LucinaNet/ax.sock`, else the newest `*.sock` in `/run/lucina/ax`
//! (Juno's directory of every app's adapter socket), else `~/.local/share/lucinanet/ax.sock`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use lucinanet_ax::lucina_ax::proto;
use serde_json::{Value, json};

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut socket: Option<String> = None;
    let mut as_json = false;
    let mut rest: Vec<String> = Vec::new();
    let mut at = 0;
    while at < argv.len() {
        match argv[at].as_str() {
            "--socket" => {
                at += 1;
                socket = Some(argv.get(at).cloned().unwrap_or_default());
                at += 1;
            }
            "--json" => {
                as_json = true;
                at += 1;
            }
            "-h" | "--help" => {
                usage();
                return;
            }
            other => {
                rest.push(other.to_string());
                at += 1;
            }
        }
    }
    let Some(command) = rest.first().map(|c| c.to_ascii_lowercase()) else {
        usage();
        std::process::exit(2);
    };
    if command == "help" {
        usage();
        return;
    }
    let path = socket.map(PathBuf::from).unwrap_or_else(default_socket);
    let (request, wait) = match build(&command, &rest[1..], &path) {
        Ok(pair) => pair,
        Err(why) => {
            eprintln!("{why}");
            std::process::exit(2);
        }
    };
    let reply = ask(&path, &request, wait);
    emit(&command, as_json, &reply);
    if refused(&reply) {
        std::process::exit(1);
    }
}

/// Whether this reply says the page did not do what was asked. `ok` is the whole answer for a refusal
/// from the browser, and a reply that only says it got partway — a strip that never moved, a wait
/// whose condition the page never met — is a refusal too, whatever its `ok` says. A script that trusts
/// the exit status should not have to know which of the two a command answered with.
fn refused(reply: &Value) -> bool {
    if reply.get("ok").and_then(Value::as_bool) != Some(true) {
        return true;
    }
    reply["done"].as_bool() == Some(false)
        || ["navigated", "history", "waited"]
            .iter()
            .any(|key| reply[key]["met"].as_bool() == Some(false))
}

/// The request a command stands for, and how long the socket should wait for its reply. `act` reads
/// the current tree first so that the version it acts against is the one the socket has.
fn build(command: &str, args: &[String], path: &Path) -> Result<(Value, Duration), String> {
    let (pos, opts) = split(args);
    let ms = opts
        .get("timeout")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    match command {
        "tree" | "json" => Ok((json!({ "op": "tree" }), Duration::from_secs(12))),
        "status" => Ok((json!({ "op": "status" }), Duration::from_secs(12))),
        "back" | "forward" | "reload" => {
            let mut request = json!({ "op": command });
            put(&mut request, "wait_for", opts.get("wait"));
            put(&mut request, "text", opts.get("text"));
            request["timeout_ms"] = json!(ms);
            Ok((request, waiting(ms)))
        }
        "navigate" => {
            let url = pos.first().cloned().ok_or("navigate needs a url")?;
            let mut request = json!({ "op": "navigate", "url": url });
            request["wait_for"] = json!(opts.get("wait").cloned().unwrap_or_else(|| "load".into()));
            put(&mut request, "text", opts.get("text"));
            request["timeout_ms"] = json!(ms);
            Ok((request, waiting(ms)))
        }
        "wait" => {
            // `--selector` is the one form that asks the page about an element rather than about
            // itself, and it needs no `load|idle|text` word before it.
            if let Some(selector) = opts
                .get("selector")
                .map(|css| css.trim())
                .filter(|css| !css.is_empty())
            {
                let mut request = json!({ "op": "wait", "wait_for": "selector", "selector": selector });
                put(&mut request, "state", opts.get("state"));
                request["timeout_ms"] = json!(ms);
                return Ok((request, waiting(ms)));
            }
            let for_ = pos
                .first()
                .cloned()
                .ok_or("wait needs load, idle, text or --selector <css>")?;
            let mut request = json!({ "op": "wait", "wait_for": for_ });
            if for_ == "selector" {
                let selector = pos
                    .get(1)
                    .cloned()
                    .ok_or("wait selector needs a css selector")?;
                request["selector"] = json!(selector);
                put(&mut request, "state", opts.get("state"));
            } else if let Some(text) = pos.get(1) {
                request["text"] = json!(text);
            }
            request["timeout_ms"] = json!(ms);
            Ok((request, waiting(ms)))
        }
        "find" => {
            let query = pos.first().cloned().ok_or("find needs a query")?;
            let mut request = json!({ "op": "find", "query": query });
            put(&mut request, "role", opts.get("role"));
            if let Some(limit) = opts.get("limit").and_then(|v| v.parse::<u64>().ok()) {
                request["limit"] = json!(limit);
            }
            Ok((request, Duration::from_secs(12)))
        }
        "act" => {
            let id = pos.first().cloned().ok_or("act needs a node id")?;
            let action = pos.get(1).cloned().ok_or("act needs an action")?;
            let tree = ask(path, &json!({ "op": "tree" }), Duration::from_secs(12));
            let mut request = json!({
                "op": "act",
                "id": id,
                "action": action,
                "version": tree["version"].clone(),
            });
            if let Some(value) = pos.get(2) {
                request["value"] = json!(value);
            }
            Ok((request, Duration::from_secs(12)))
        }
        "tabs" => {
            let op = pos
                .first()
                .map(|op| op.to_ascii_lowercase())
                .unwrap_or_else(|| "list".into());
            if !matches!(op.as_str(), "list" | "new" | "switch" | "close") {
                return Err("tabs: list, new, switch or close".into());
            }
            let mut request = json!({ "op": "tabs", "action": op });
            match op.as_str() {
                "new" => put(&mut request, "url", pos.get(1)),
                "switch" | "close" => {
                    let id = pos.get(1).ok_or("tabs switch and close name a tab id")?;
                    let id = id.parse::<u64>().map_err(|_| "tab id must be a number")?;
                    request["id"] = json!(id);
                }
                _ => {}
            }
            Ok((request, Duration::from_secs(12)))
        }
        "press" => {
            let key = pos.first().cloned().ok_or("press needs a key")?;
            Ok((
                json!({ "op": "press", "key": key }),
                Duration::from_secs(12),
            ))
        }
        "screenshot" => {
            let out = pos.first().cloned().ok_or("screenshot needs a .png path")?;
            Ok((
                json!({ "op": "screenshot", "path": out }),
                Duration::from_secs(20),
            ))
        }
        // The deep tools. `eval` and `inspect` are answered by the engine on a reply channel it
        // keeps open for ten seconds, so the read waits past that the way a screenshot's does.
        "eval" => {
            let expr = pos.join(" ");
            if expr.trim().is_empty() {
                return Err("eval needs an expression".into());
            }
            Ok((
                json!({ "op": "eval", "expr": expr }),
                Duration::from_secs(20),
            ))
        }
        "inspect" => {
            let mut request = json!({ "op": "inspect" });
            if let Some(at) = opts.get("at") {
                let (x, y) = at.split_once(',').ok_or("inspect --at wants <x>,<y>")?;
                request["x"] = json!(number(x, "inspect --at x")?);
                request["y"] = json!(number(y, "inspect --at y")?);
            } else if let Some(selector) = opts
                .get("selector")
                .map(|css| css.trim())
                .filter(|css| !css.is_empty())
            {
                request["selector"] = json!(selector);
                if let Some(limit) = opts.get("limit").and_then(|v| v.parse::<u64>().ok()) {
                    request["limit"] = json!(limit);
                }
            } else if opts.get("overlays").is_some_and(|on| on != "false") {
                request["overlays"] = json!(true);
            } else {
                return Err(
                    "inspect: --at <x>,<y>, --selector <css> [--limit <n>] or --overlays".into(),
                );
            }
            Ok((request, Duration::from_secs(20)))
        }
        "click-at" => {
            let x = pos.first().ok_or("click-at needs an x")?;
            let y = pos.get(1).ok_or("click-at needs a y")?;
            Ok((
                json!({ "op": "click_at", "x": number(x, "click-at x")?, "y": number(y, "click-at y")? }),
                // The engine answers with what it hit, then the page is read: the same budget a
                // screenshot's reply channel gets, plus the tree.
                Duration::from_secs(20),
            ))
        }
        // The three that name an element by its place in the page rather than by a node id: the engine
        // asks the page whether it is clickable, dispatches real input, and answers on a reply channel
        // that stays open for the whole `--timeout`.
        "click" => {
            let selector = match opts.get("selector") {
                Some(css) => css.trim().to_owned(),
                None => pos.first().cloned().unwrap_or_default(),
            };
            if selector.is_empty() {
                return Err("click needs --selector <css> [--nth <n>]".into());
            }
            let mut request = json!({ "op": "click_selector", "selector": selector });
            put_nth(&mut request, &opts)?;
            request["timeout_ms"] = json!(ms);
            Ok((request, element_wait(ms)))
        }
        "type" | "fill" => {
            // The words come after the flags: everything the caller did not name as an option. With no
            // selector they go to whatever the page has focused, which is what a `press` reaches too.
            let text = pos.join(" ");
            if text.trim().is_empty() {
                return Err(format!("{command} needs the text to type"));
            }
            let mut request = json!({ "op": command, "text": text });
            if let Some(selector) = opts
                .get("selector")
                .map(|css| css.trim())
                .filter(|css| !css.is_empty())
            {
                request["selector"] = json!(selector);
            }
            put_nth(&mut request, &opts)?;
            request["timeout_ms"] = json!(ms);
            Ok((request, element_wait(ms)))
        }
        "console" => {
            let mut request = json!({ "op": "console" });
            if let Some(limit) = opts.get("limit").and_then(|v| v.parse::<u64>().ok()) {
                request["limit"] = json!(limit);
            }
            Ok((request, Duration::from_secs(12)))
        }
        other => Err(format!(
            "unknown command: {other}\n(run `lucinet-ctl --help`)"
        )),
    }
}

/// `request["nth"]` for a `--nth` that was given: which of several matches an element selector names.
fn put_nth(request: &mut Value, opts: &HashMap<String, String>) -> Result<(), String> {
    match opts.get("nth") {
        Some(nth) => {
            let nth = nth
                .trim()
                .parse::<usize>()
                .map_err(|_| "--nth must be a match number".to_string())?;
            request["nth"] = json!(nth);
            Ok(())
        }
        None => Ok(()),
    }
}

/// How long a socket read waits for a request whose reply channel stays open until the page has
/// answered: the caller's own timeout, plus the seconds the engine gets for the click and the tree.
fn element_wait(ms: u64) -> Duration {
    waiting(ms) + Duration::from_secs(10)
}

/// A coordinate, in the CSS pixels the tree's own `bounds` are in.
fn number(text: &str, what: &str) -> Result<f64, String> {
    text.trim()
        .parse::<f64>()
        .map_err(|_| format!("{what} must be a number"))
}

/// Ask, and stop if the socket never answers: there is no reply to show, so the number is the whole
/// message.
fn ask(path: &Path, request: &Value, wait: Duration) -> Value {
    match proto::request(path, request, wait) {
        Ok(reply) => reply,
        Err(why) => {
            eprintln!("no answer from {}: {why}", path.display());
            std::process::exit(1);
        }
    }
}

/// Print one reply: the whole thing as JSON, or a short human reading of it. A refusal says why and
/// stops — the caller still has `--json` for the fields.
fn emit(command: &str, as_json: bool, reply: &Value) {
    if as_json || command == "json" {
        println!(
            "{}",
            serde_json::to_string_pretty(reply).unwrap_or_else(|_| reply.to_string())
        );
        return;
    }
    if reply.get("ok").and_then(Value::as_bool) != Some(true) {
        let error = reply["error"].as_str().unwrap_or("error");
        let why = reply["why"].as_str().unwrap_or("");
        eprintln!("{error}: {why}");
        // What the page said about the element it would not act on: a refusal that names the thing
        // painted over it is the difference between closing a banner and clicking again.
        for name in ["blocked_by", "matched", "state", "target"] {
            if let Some(seen) = reply.get(name).filter(|v| !v.is_null()) {
                eprintln!("  {name} {seen}");
            }
        }
        return;
    }
    match command {
        "tree" => print!("{}", reply["text"].as_str().unwrap_or("")),
        "act" => {
            print!("{}", reply["text"].as_str().unwrap_or(""));
            println!("done={}", text(reply, "done"));
        }
        "find" => {
            println!("{} match(es):", text(reply, "matched"));
            for node in children(reply, "nodes") {
                let states = node_states(node);
                println!(
                    "  {}  {}  {}{}{}",
                    text(node, "id"),
                    text(node, "role"),
                    text(node, "name"),
                    if node["in_viewport"].as_bool() == Some(false) {
                        "  (off screen)"
                    } else {
                        ""
                    },
                    if states.is_empty() {
                        String::new()
                    } else {
                        format!("  [{states}]")
                    }
                );
            }
        }
        "tabs" => {
            for tab in children(reply, "tabs") {
                let mark = if tab["shown"].as_bool().unwrap_or(false) {
                    "*"
                } else {
                    " "
                };
                println!(
                    " {mark} {}  {}  {}",
                    text(tab, "id"),
                    text(tab, "title"),
                    text(tab, "url")
                );
            }
            println!("done={}", text(reply, "done"));
        }
        "status" => {
            println!("url      {}", reply["url"].as_str().unwrap_or(""));
            println!("title    {}", reply["title"].as_str().unwrap_or(""));
            println!("loading  {}", text(reply, "loading"));
            println!("vpn      {}", reply["vpn"].as_str().unwrap_or(""));
            println!("tabs     {}", children(reply, "tabs").len());
            for error in children(reply, "recent_errors") {
                println!("error    {}", error.as_str().unwrap_or(""));
            }
        }
        "screenshot" => println!(
            "{}  {}x{}  {} bytes",
            reply["path"].as_str().unwrap_or(""),
            text(reply, "width"),
            text(reply, "height"),
            text(reply, "bytes")
        ),
        // The deep tools: each answered one question, and the answer is the thing to show.
        "eval" => match &reply["value"] {
            // A string is the answer itself; anything else is shown as the JSON it came back as.
            Value::String(line) => println!("{line}"),
            other => println!(
                "{}",
                serde_json::to_string_pretty(other).unwrap_or_else(|_| other.to_string())
            ),
        },
        "inspect" => {
            println!("mode    {}", reply["mode"]["mode"].as_str().unwrap_or(""));
            println!(
                "{}",
                serde_json::to_string_pretty(&reply["result"])
                    .unwrap_or_else(|_| reply["result"].to_string())
            );
        }
        "console" => {
            let entries = children(reply, "entries");
            println!("{} line(s):", entries.len());
            for entry in entries {
                let url = text(entry, "url");
                println!(
                    "  [{}] {}{}",
                    text(entry, "level"),
                    text(entry, "message"),
                    if url.is_empty() {
                        String::new()
                    } else {
                        format!("  ({url})")
                    }
                );
            }
        }
        // The tools that answer with the page inline: a summary is what steers the next ask.
        _ => {
            let summary = &reply["page_summary"];
            println!("url      {}", summary["url"].as_str().unwrap_or(""));
            println!("title    {}", summary["title"].as_str().unwrap_or(""));
            println!("nodes    {}", children(reply, "nodes").len());
            for key in ["navigated", "history", "waited"] {
                if let Some(seen) = reply.get(key).filter(|v| v.is_object()) {
                    let label = pick(seen, &["action", "for", "url", "selector"]);
                    println!("{key} {label}  met={}", text(seen, "met"));
                }
            }
            if let Some(pressed) = reply.get("pressed").filter(|v| !v.is_null()) {
                println!("pressed  {}", pressed.as_str().unwrap_or(""));
            }
            // The element tools: which element the page resolved, the point it was clicked at in the
            // window, and whether the engine really sent the input.
            if let Some(selector) = reply["selector"].as_str() {
                println!(
                    "selector {selector}  matched={} index={}",
                    text(reply, "matched"),
                    text(reply, "index")
                );
            }
            if let Some(target) = reply.get("target").filter(|v| v.is_object()) {
                println!(
                    "target   {} {} {} {}",
                    pick(target, &["tag", "role"]),
                    text(target, "id"),
                    text(target, "name"),
                    text(target, "text").lines().next().unwrap_or("").trim()
                );
            }
            if let Some(point) = reply.get("point").filter(|v| v.is_array()) {
                println!("point    {point}  {}", text(reply, "point_space"));
            }
            if reply.get("dispatched").is_some() {
                println!("dispatched {}", text(reply, "dispatched"));
            }
            if let Some(at) = reply.get("clicked_at").filter(|v| v.is_array()) {
                println!("clicked  {at}");
            }
            if let Some(text) = reply.get("typed").or_else(|| reply.get("filled")).and_then(Value::as_str) {
                println!("typed    {text}");
            }
        }
    }
}

/// `request[name] = value` for an option that was given; absent options stay out of the request.
fn put(request: &mut Value, name: &str, value: Option<&String>) {
    if let Some(value) = value {
        request[name] = json!(value);
    }
}

/// A short rendering of a reply field for the human output.
fn text(value: &Value, name: &str) -> String {
    match &value[name] {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// The first of `keys` that `value` carries non-empty, as text.
fn pick(value: &Value, keys: &[&str]) -> String {
    for key in keys {
        let text = text(value, key);
        if !text.is_empty() {
            return text;
        }
    }
    String::new()
}

/// The states a node is in, as one short bracket for a human line: `disabled, checked` says what a
/// name and a role cannot, and says nothing when there is nothing to say.
fn node_states(node: &Value) -> String {
    ["disabled", "readonly", "required", "checked", "selected", "expanded", "focused", "hidden"]
        .iter()
        .filter(|name| match &node["states"][**name] {
            Value::Bool(on) => *on,
            other => !other.is_null() && other.as_bool() != Some(false),
        })
        .copied()
        .collect::<Vec<_>>()
        .join(", ")
}

/// The array under `name`, or none.
fn children<'a>(reply: &'a Value, name: &str) -> Vec<&'a Value> {
    reply[name]
        .as_array()
        .map(|a| a.iter().collect())
        .unwrap_or_default()
}

/// Split a command's tokens into positionals and `--flag value` options.
fn split(tokens: &[String]) -> (Vec<String>, HashMap<String, String>) {
    let mut pos = Vec::new();
    let mut opts = HashMap::new();
    let mut it = tokens.iter();
    while let Some(tok) = it.next() {
        if let Some(name) = tok.strip_prefix("--") {
            let value = it.next().cloned().unwrap_or_else(|| "true".to_string());
            opts.insert(name.to_lowercase(), value);
        } else {
            pos.push(tok.clone());
        }
    }
    (pos, opts)
}

/// How long a socket read waits for a request whose server side waits up to `ms`.
fn waiting(ms: u64) -> Duration {
    let server_ms = if ms == 0 { 10_000 } else { ms.min(60_000) };
    Duration::from_millis(server_ms + 20_000)
}

/// Where to reach LucinaNet when `--socket` was not given.
fn default_socket() -> PathBuf {
    if let Some(from_env) = std::env::var_os("LUCINANET_AX") {
        let path = PathBuf::from(&from_env);
        if !from_env.is_empty() {
            return path;
        }
    }
    if cfg!(target_os = "macos") {
        if let Some(home) = home() {
            return home
                .join("Library")
                .join("Application Support")
                .join("LucinaNet")
                .join("ax.sock");
        }
    }
    if let Some(newest) = newest_socket(Path::new("/run/lucina/ax")) {
        return newest;
    }
    if let Some(home) = home() {
        return home
            .join(".local")
            .join("share")
            .join("lucinanet")
            .join("ax.sock");
    }
    PathBuf::from("/run/lucina/ax/lucinanet.sock")
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
}

/// The most recently written `*.sock` in `dir`: on Juno every app, LucinaNet among them, has a
/// `<pid>.sock` there, and the newest one is the instance that started last.
fn newest_socket(dir: &Path) -> Option<PathBuf> {
    let mut newest: Option<(std::time::SystemTime, PathBuf)> = None;
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("sock") {
            continue;
        }
        let Ok(modified) = entry.metadata().and_then(|meta| meta.modified()) else {
            continue;
        };
        if newest.as_ref().is_none_or(|(at, _)| modified > *at) {
            newest = Some((modified, path));
        }
    }
    newest.map(|(_, path)| path)
}

fn usage() {
    eprintln!(
        "usage: lucinet-ctl [--socket <path>] [--json] <command> [args]\n\
         \n\
         commands:\n\
         \x20 tree                              the page as Lucina reads it\n\
         \x20 json                              the whole tree reply, with states and coordinate space\n\
         \x20 status                            url, title, loading, vpn, tabs, last errors\n\
         \x20 find <query> [--role <r>] [--limit <n>]\n\
         \x20 act <id> <action> [value]         acts on the current tree\n\
         \x20 navigate <url> [--wait load|idle|text] [--text <t>] [--timeout <ms>]\n\
         \x20 back | forward | reload [--wait ...] [--text <t>] [--timeout <ms>]\n\
         \x20 wait <load|idle|text> [text] [--timeout <ms>]\n\
         \x20 wait --selector <css> [--state attached|visible|enabled|hidden] [--timeout <ms>]\n\
         \x20 tabs list | new [url] | switch <id> | close <id>\n\
         \x20 press <key>                       a named key, one character, or a chord\n\
         \x20 click --selector <css> [--nth <n>] [--timeout <ms>]\n\
         \x20 click-at <x> <y>                  a real click at a point, then the window after\n\
         \x20 type [--selector <css>] [--nth <n>] <text>\n\
         \x20 fill --selector <css> [--nth <n>] <text>\n\
         \x20 screenshot <path.png>\n\
         \x20 eval <expr>                       runs the expression in the page\n\
         \x20 inspect --at <x>,<y>              the hit-test stack there, with rects and styles\n\
         \x20 inspect --selector <css> [--limit <n>]\n\
         \x20 inspect --overlays                what could be covering the window\n\
         \x20 console [--limit <n>]             what the page logged, newest last\n\
         \n\
         keys:  Enter Escape Tab Backspace Delete Home End PageUp PageDown ArrowUp ArrowDown\n\
         \x20\x20\x20\x20\x20 ArrowLeft ArrowRight Space F1..F12, one character (é), or a chord with\n\
         \x20\x20\x20\x20\x20 Control, Alt, Shift or Meta (Control+a, Shift+Tab, Meta+c)\n\
         \n\
         spaces: a node's bounds are in the document's own CSS pixels, and a reply says so with\n\
         \x20 bounds_coordinate_space; its scroll gives the document point in the window's top-left\n\
         \x20 corner. <x> <y> for inspect --at and click-at, and the point a click lands on, are\n\
         \x20 the window's CSS pixels: the space getBoundingClientRect answers in. Subtract scroll\n\
         \x20 to move between the two. The engine scales to the screen's own device pixels.\n\
         \n\
         click, type and fill ask the page first whether the element is there, visible, enabled,\n\
         \x20 no longer moving and not covered; keys go in as real keyboard events, never as a\n\
         \x20 .value written from script, so the page's own input and change handlers run.\n\
         \n\
         eval, inspect and the element tools are answered by the engine, which owns script, layout\n\
         \x20 and style: they say what a tree never can.\n\
         \n\
         exit: 0 when the page said yes, 2 for a bad command line, 1 for any refusal or timeout\n\
         \x20 (see --json for error and why). The socket is --socket, else $LUCINANET_AX, else on\n\
         \x20 macOS ~/Library/Application Support/LucinaNet/ax.sock, else the newest *.sock in\n\
         \x20 /run/lucina/ax, else ~/.local/share/lucinanet/ax.sock."
    );
}
