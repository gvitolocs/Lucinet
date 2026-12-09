//! Drive LucinaNet's engine over its accessibility socket, from a shell or an agent, with no GUI and
//! no screen reading: the same requests `lucina-devd` and [`lucinanet_ax::serve`] answer — `tree`,
//! `find`, `act`, `navigate`, `wait`, `tabs`, the history steps, `press`, `screenshot`, `status` and
//! the deep ones (`eval`, `inspect`, `click-at`, `console`).
//!
//! ```text
//! lucinet-ctl [--socket <path>] [--json] <command> [args]
//!
//!   tree                              the page as Lucina reads it (the reply's text)
//!   json                              the whole tree reply
//!   status                            url, title, loading, vpn, tabs, last errors
//!   find <query> [--role r] [--limit n]
//!   act <id> <action> [value]         acts on the current tree (version fetched first)
//!   navigate <url> [--wait load|idle|text] [--text t] [--timeout ms]
//!   back | forward | reload [--wait load|idle|text] [--text t] [--timeout ms]
//!   wait <load|idle|text> [text] [--timeout ms]
//!   tabs list | new [url] | switch <id> | close <id>
//!   press <key>                       Enter|Escape|Tab|Backspace|ArrowUp|ArrowDown|ArrowLeft|ArrowRight|Space
//!   screenshot <path.png>             the engine writes the window out
//!   eval <expr>                       runs the expression in the page, prints what it evaluated to
//!   inspect --at <x>,<y>              the hit-test stack there, with rects and computed styles
//!   inspect --selector <css> [--limit n]
//!   inspect --overlays                everything that could be covering the window
//!   click-at <x> <y>                  a real click at a point, then the window as it is after
//!   console [--limit n]               what the page logged (the newest n lines)
//! ```
//!
//! `<action>` is a node action (`click`, `set_value`, …); `<id>` is the 16-hex node id a `tree` or a
//! `find` reported. `eval` and `inspect` are answered by the engine, which owns script, layout and
//! style, so they say what the tree alone never can: why an element answers nothing, what is painted
//! over it, what a class name actually matched. `<x> <y>` are CSS pixels, the same units a node's
//! `bounds` carries. The exit status is non-zero when the reply is a refusal, so a script can branch
//! on it.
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
    if reply.get("ok").and_then(Value::as_bool) != Some(true) {
        std::process::exit(1);
    }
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
            let for_ = pos
                .first()
                .cloned()
                .ok_or("wait needs load, idle or text")?;
            let mut request = json!({ "op": "wait", "wait_for": for_ });
            if let Some(text) = pos.get(1) {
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
                Duration::from_secs(12),
            ))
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
                println!(
                    "  {}  {}  {}{}",
                    text(node, "id"),
                    text(node, "role"),
                    text(node, "name"),
                    if node["in_viewport"].as_bool() == Some(false) {
                        "  (off screen)"
                    } else {
                        ""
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
                    let label = pick(seen, &["action", "for", "url"]);
                    println!("{key} {label}  met={}", text(seen, "met"));
                }
            }
            if let Some(pressed) = reply.get("pressed").filter(|v| !v.is_null()) {
                println!("pressed  {}", pressed.as_str().unwrap_or(""));
            }
            if let Some(at) = reply.get("clicked_at").filter(|v| v.is_array()) {
                println!("clicked  {at}");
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
         \x20 json                              the whole tree reply\n\
         \x20 status                            url, title, loading, vpn, tabs, last errors\n\
         \x20 find <query> [--role <r>] [--limit <n>]\n\
         \x20 act <id> <action> [value]         acts on the current tree\n\
         \x20 navigate <url> [--wait load|idle|text] [--text <t>] [--timeout <ms>]\n\
         \x20 back | forward | reload [--wait ...] [--text <t>] [--timeout <ms>]\n\
         \x20 wait <load|idle|text> [text] [--timeout <ms>]\n\
         \x20 tabs list | new [url] | switch <id> | close <id>\n\
         \x20 press <key>                       Enter|Escape|Tab|Backspace|Arrow*|Space\n\
         \x20 screenshot <path.png>\n\
         \x20 eval <expr>                       runs the expression in the page\n\
         \x20 inspect --at <x>,<y>              the hit-test stack there, with rects and styles\n\
         \x20 inspect --selector <css> [--limit <n>]\n\
         \x20 inspect --overlays                what could be covering the window\n\
         \x20 click-at <x> <y>                  a real click at a point, then the window after\n\
         \x20 console [--limit <n>]             what the page logged, newest last\n\
         \n\
         <x> <y> are CSS pixels, the units a node's bounds are in. eval, inspect and click-at are\n\
         answered by the engine, which owns script, layout and style: they say what a tree never can.\n\
         \n\
         exit status is non-zero when LucinaNet refuses. See `lucinet-ctl --help` output above for\n\
         the socket search order."
    );
}
