//! Unit tests for crates/lucinanet-ax (LucinaNet), one file
//!
//! Kept to the high-signal contracts: the secret-value rule, the socket's protocol for the tools
//! (old and deep), the click/type/screenshot/eval/inspect/console contracts, the refusal table, and
//! the schemeless-navigate regression.

use super::*;
use accesskit::{Action, Node, NodeId, Role, Tree, TreeId, TreeUpdate};

#[test]
fn password_value_never_leaves() {
    let mut page = PageAx::new();
    let tree_id =
        serde_json::from_str::<TreeId>("\"00000000-0000-0000-0000-000000000001\"").unwrap();
    let root_id = NodeId(1);
    let password_id = NodeId(2);

    let mut root = Node::new(Role::RootWebArea);
    root.set_children(vec![password_id]);

    let mut password = Node::new(Role::PasswordInput);
    password.set_value("hunter2".to_string());

    let update = TreeUpdate {
        tree: Some(Tree::new(root_id)),
        tree_id,
        nodes: vec![(root_id, root), (password_id, password)],
        focus: NodeId(0),
    };

    page.apply(update);
    let snapshot = page.snapshot().unwrap();

    assert!(
        snapshot
            .update
            .nodes
            .iter()
            .all(|(_, node)| node.value().is_none())
    );
    let reply = snapshot.reply(1);
    assert!(!serde_json::to_string(&reply).unwrap().contains("hunter2"));
}

/// A node laid out where the page says it is: the tree's bounds are the document's own, in CSS
/// pixels, which is what pruning reads.
fn laid_out(role: Role, name: &str, at: [i32; 4]) -> Node {
    let mut node = Node::new(role);
    if !name.is_empty() {
        node.set_label(name.to_string());
    }
    let [x, y, w, h] = at;
    node.set_bounds(accesskit::Rect {
        x0: f64::from(x),
        y0: f64::from(y),
        x1: f64::from(x + w),
        y1: f64::from(y + h),
    });
    node
}

/// The same, and something she may do something to.
fn actable(role: Role, name: &str, at: [i32; 4], action: Action) -> Node {
    let mut node = laid_out(role, name, at);
    node.add_action(action);
    node
}

/// A shop: a heading, a pay button and a send button in the window, a checkout and an order button
/// just below it, and a delete link, a sign-out link and a card field far down the document — the
/// ones pruning would lose and the tools must not. A paragraph says "payment" without being a
/// control, and a text run says "sign out" without being one either.
fn shop(viewport: bool) -> PageAx {
    let mut page = PageAx::new();
    page.set_origin("https://shop.example".to_string());
    page.set_url("https://shop.example/cart".to_string());
    if viewport {
        page.set_viewport([0, 0, 800, 600]);
    }
    let mut root = laid_out(Role::RootWebArea, "Shop", [0, 0, 800, 1800]);
    root.set_children(vec![
        NodeId(2),
        NodeId(3),
        NodeId(4),
        NodeId(5),
        NodeId(6),
        NodeId(7),
        NodeId(8),
        NodeId(9),
        NodeId(10),
    ]);
    let mut heading = laid_out(Role::Heading, "Rust books", [0, 40, 800, 30]);
    heading.set_level(2);
    let pay = actable(Role::Button, "Pay now", [40, 100, 120, 40], Action::Click);
    let note = laid_out(
        Role::Paragraph,
        "Payment details are encrypted",
        [40, 200, 400, 24],
    );
    let send = actable(
        Role::Button,
        "Send invoice",
        [40, 300, 140, 40],
        Action::Click,
    );
    let checkout = actable(
        Role::Button,
        "Proceed to checkout",
        [40, 700, 260, 40],
        Action::Click,
    );
    let place = actable(
        Role::Button,
        "Place your order",
        [40, 900, 260, 40],
        Action::Click,
    );
    let mut delete = actable(
        Role::Link,
        "Delete my account",
        [40, 1400, 200, 30],
        Action::Click,
    );
    delete.set_children(vec![NodeId(11)]);
    let sign_out = actable(Role::Link, "Sign out", [40, 1500, 100, 30], Action::Click);
    let mut card = actable(
        Role::TextInput,
        "Card number",
        [40, 1600, 200, 30],
        Action::SetValue,
    );
    card.set_value("4111111111111111".to_string());
    card.set_class_name("secret".to_string());
    // A text run, as Servo sends one: the words, and no place of their own.
    let mut words = Node::new(Role::TextRun);
    words.set_value("the sign out page".to_string());

    page.apply(TreeUpdate {
        tree: Some(Tree::new(NodeId(1))),
        tree_id: serde_json::from_str::<TreeId>("\"00000000-0000-0000-0000-000000000001\"")
            .unwrap(),
        nodes: vec![
            (NodeId(1), root),
            (NodeId(2), heading),
            (NodeId(3), pay),
            (NodeId(4), note),
            (NodeId(5), send),
            (NodeId(6), checkout),
            (NodeId(7), place),
            (NodeId(8), delete),
            (NodeId(9), sign_out),
            (NodeId(10), card),
            (NodeId(11), words),
        ],
        focus: NodeId(1),
    });
    page
}

/// What the live page answers a [`Control::Probe`] with when the element is ready to be acted on: one
/// match, painted, enabled, nothing over it, inside the window, and not moved since the look before it.
/// A test that wants a different answer replaces the one field that causes it.
fn probeable(matched: u64, index: u64) -> Value {
    json!({
        "matched": matched,
        "index": index,
        "found": true,
        "attached": true,
        "visible": true,
        "enabled": true,
        "receives": true,
        "in_window": true,
        "focused": false,
        "moved": false,
        "scrolled": false,
        "rect": [40.0, 100.0, 120.0, 40.0],
        "center": [100.0, 120.0],
        "scroll": [0.0, 0.0],
        "window": [800.0, 600.0],
        "tag": "button",
        "id": "pay",
        "class": "cta",
        "described": "button#pay",
        "text": "Pay now",
        "value": "",
    })
}

/// [`probeable`] with one field replaced: `probe_says(probeable(1, 0), "enabled", json!(false))` is the
/// answer of a disabled button, and every refusal the tools report is built by one such change.
fn probe_says(fields: Value, key: &str, value: Value) -> Value {
    let mut fields = fields;
    fields[key] = value;
    fields
}

/// The engine's answer to a real click at a point ([`Control::ClickAt`]): the point in both spaces, what
/// stood there, and that the events went out.
fn clicked() -> Value {
    json!({
        "point": [100.0, 120.0],
        "point_space": "viewport_css",
        "point_device": [130, 156],
        "target": { "tag": "button", "id": "pay", "described": "button#pay" },
        "dispatched": true,
    })
}

/// The same for `type` and `fill`, which report the field they typed into and what the page says it
/// holds afterwards. `clear` is the fill's emptying, and `named` that an element was pointed at rather
/// than whatever the page had already taken.
fn typed(clear: bool, named: bool) -> Value {
    json!({
        "target": { "tag": "input", "id": "card", "described": "input#card" },
        "focus_named": named,
        "chars": 21,
        "cleared": clear,
        "dispatched": true,
        "now": { "tag": "input", "id": "card", "value": "Smørrebrød æøå é ✓ 🇩🇰" },
    })
}

/// A test's engine, for the three tools that ask the page something. The real one answers a `Probe`, a
/// `ClickAt` and a `TypeText` on the channel each carries, and the socket waits on that answer: a stub
/// that only recorded the ask would leave the reply waiting out the engine's own ten seconds.
///
/// `looks` is what the page says about the element, one answer per look at it; once they run out the page
/// says the last of them and stops moving. Each answer that is given also moves the page once, because
/// that is what a page that answers has done — and a page that has moved is a page looked at again. Once
/// they are spent the wait sleeps until its deadline instead of asking the same question again, which is
/// how a wait with no clock at all still bounds itself.
fn page_answers(
    page: Arc<Mutex<PageAx>>,
    sent: std::sync::mpsc::Sender<Control>,
    looks: Vec<ActionOutcome>,
    done: ActionOutcome,
) -> impl Fn(Control) {
    let looked = std::cell::Cell::new(0usize);
    let moved = looks.len();
    let last = looks
        .last()
        .map_or_else(|| probeable(1, 0), |look| look.fields.clone());
    move |control: Control| {
        match &control {
            Control::Probe { reply, .. } => {
                let at = looked.get();
                looked.set(at + 1);
                let _ = reply.send(
                    looks
                        .get(at)
                        .cloned()
                        .unwrap_or_else(|| ActionOutcome::done(last.clone())),
                );
                if at < moved {
                    page.lock().unwrap().set_origin("https://shop.example".to_string());
                }
            }
            Control::ClickAt { reply, .. } | Control::TypeText { reply, .. } => {
                let _ = reply.send(done.clone());
                page.lock().unwrap().set_origin("https://shop.example".to_string());
            }
            // Arming the page's watch moves nothing: this page has no script running, so no change is
            // ever reported back. Bumping here would turn a wait that runs out into a spin.
            Control::Observe => {}
            // Any other control the engine answers moves the page as well, which is what lets a tool's
            // settle end on the page's own quiet.
            _ => {
                page.lock().unwrap().set_origin("https://shop.example".to_string());
            }
        }
        let _ = sent.send(control);
    }
}

/// A directory under `$TMPDIR` that takes itself away, panic included: a test that leaves a socket
/// behind leaves the next one a stale file.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("lucinanet-ax-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn socket_answers_the_tools_and_keeps_the_old_ones() {
    let scratch = Scratch::new("socket");
    let path = scratch.0.join("ax.sock");
    let mut page = shop(true);
    page.set_tabs(vec![
        Tab::new(
            1,
            "https://shop.example/cart".to_string(),
            "Shop".to_string(),
            true,
            false,
        ),
        Tab::new(
            2,
            "https://shop.example/second".to_string(),
            "Second".to_string(),
            false,
            false,
        ),
    ]);
    let page = Arc::new(Mutex::new(page));
    let (sent, received) = std::sync::mpsc::channel::<Control>();
    // The embedder's side of the loop: every request moves the page's state, which is the only
    // thing the two threads share, and then reports what it was asked.
    let engine = {
        let page = page.clone();
        move |control: Control| {
            let mut guard = page.lock().unwrap();
            guard.set_loading(false);
            // What the embedder's own `agent_tabs` does to the page: the strip moves, and is pushed back.
            if let Control::Tabs { op, id, .. } = &control
                && op == "switch"
            {
                let moved = guard
                    .tabs
                    .iter()
                    .map(|tab| Tab {
                        shown: Some(tab.id) == *id,
                        ..tab.clone()
                    })
                    .collect();
                guard.set_tabs(moved);
            }
            drop(guard);
            let _ = sent.send(control);
        }
    };
    serve(
        lucina_ax::Server::bind_at(&path).unwrap(),
        page.clone(),
        engine,
    )
    .unwrap();
    let ask = |request: Value| {
        lucina_ax::proto::request(&path, &request, Duration::from_secs(20)).unwrap_or_else(|why| {
            panic!("{request} got no answer: {why}");
        })
    };

    // The tree, as stage B answers it: the tools did not move it.
    let reply = ask(json!({"op": "tree"}));
    assert_eq!(reply["ok"], json!(true));
    assert_eq!(reply["app"], "lucinanet");
    assert!(reply["text"].as_str().unwrap().contains("Pay now"));
    assert!(reply["version"].is_string());

    // A search that reaches the bottom of the page, and the guard on what it found.
    let reply = ask(json!({"op": "find", "query": "delete"}));
    assert_eq!(reply["ok"], json!(true));
    assert_eq!(reply["tool"], "find");
    assert_eq!(reply["matched"], json!(1));
    assert_eq!(reply["nodes"][0]["guard"], "jev_drive");
    assert_eq!(reply["nodes"][0]["in_viewport"], json!(false));

    // The strip, from the page rather than from a second reply path.
    let reply = ask(json!({"op": "tabs", "action": "list"}));
    assert_eq!(reply["tool"], "tabs");
    assert_eq!(reply["tabs"].as_array().unwrap().len(), 2);
    assert_eq!(reply["tabs"][0]["title"], "Shop");
    assert_eq!(reply["done"], json!(true));

    // A tab named by its address: the number is looked up in the strip first, and the ask is done when
    // the page says the strip shows that one.
    let reply = ask(json!({
        "op": "tabs",
        "action": "switch",
        "url": "https://shop.example/second",
    }));
    assert_eq!(reply["done"], json!(true));
    assert_eq!(reply["tabs"][1]["shown"], json!(true));
    // An address no tab shows is refused without waiting, and so is a number the strip does not hold.
    assert_eq!(
        ask(json!({"op": "tabs", "action": "close", "url": "https://nowhere.example"}))["error"],
        "no_tab"
    );
    // A strip that never moved is refused: `done` stays for a reader that only ever looked at it, and
    // `ok` is what the exit status is taken from.
    let reply = ask(json!({"op": "tabs", "action": "switch", "id": 9}));
    assert_eq!(reply["ok"], json!(false));
    assert_eq!(reply["error"], "tab_unchanged");
    assert_eq!(reply["done"], json!(false));
    assert_eq!(reply["tool"], "tabs");
    assert_eq!(reply["tabs"].as_array().unwrap().len(), 2);

    // A navigation, waited for, with the pruned page inline in the same reply.
    let reply = ask(json!({
        "op": "navigate",
        "url": "https://shop.example/second",
        "wait_for": "load",
        "timeout_ms": 5000,
    }));
    assert_eq!(reply["ok"], json!(true));
    assert_eq!(reply["tool"], "navigate");
    assert_eq!(reply["navigated"]["met"], json!(true));
    assert_eq!(reply["navigated"]["url"], "https://shop.example/second");
    assert_eq!(reply["page_summary"]["url"], "https://shop.example/second");
    // The node as stage B always reported it, plus what LN-C177 added: its states, so that a reader can
    // tell a ticked box from an empty one without a second request.
    assert!(reply["nodes"].as_array().unwrap().contains(&json!({
        "id": lucina_ax::tree::id_text(3),
        "role": "button",
        "provenance": "web https://shop.example",
        "name": "Pay now",
        "bounds": [40, 100, 120, 40],
        "states": {
            "focused": false,
            "checked": false,
            "selected": false,
            "expanded": false,
            "disabled": false,
            "readonly": false,
            "required": false,
            "hidden": false,
        },
        "actions": ["click"],
        "guard": "jev_drive",
        "in_viewport": true,
    })));

    // A wait for words the page already says, and one the page never answers.
    let reply =
        ask(json!({"op": "wait", "wait_for": "text", "text": "Rust books", "timeout_ms": 2000}));
    assert_eq!(reply["tool"], "wait");
    assert_eq!(reply["waited"]["met"], json!(true));
    assert_eq!(reply["ok"], json!(true));
    // A wait that ran out is a refusal, and the tree it timed out on still rides along: what the page
    // says instead is the thing a caller reads next.
    let reply =
        ask(json!({"op": "wait", "wait_for": "text", "text": "never typed", "timeout_ms": 300}));
    assert_eq!(reply["ok"], json!(false));
    assert_eq!(reply["error"], "wait_timeout");
    assert_eq!(reply["waited"]["met"], json!(false));
    assert_eq!(reply["waited"]["for"], "text");
    assert!(reply["why"].as_str().unwrap().contains("300 ms"));
    assert!(reply["nodes"].is_array());

    // Refusals, on both sides of the protocol.
    assert_eq!(
        ask(json!({"op": "wait", "wait_for": "whenever"}))["error"],
        "bad_request"
    );
    assert_eq!(ask(json!({"op": "tabs"}))["error"], "bad_request");
    assert_eq!(
        ask(json!({"op": "tabs", "action": "switch"}))["error"],
        "bad_request"
    );
    assert_eq!(ask(json!({"op": "navigate"}))["error"], "bad_request");
    assert_eq!(
        ask(json!({"op": "act", "action": "click"}))["error"],
        "bad_request"
    );
    assert_eq!(ask(json!({"op": "nonsense"}))["error"], "bad_request");
    // A tree request the tools' fields were added to still answers as stage B answers it.
    assert_eq!(ask(json!({"op": "tree"}))["ok"], json!(true));

    // What the engine was asked, in the order it was asked.
    let mut controls = Vec::new();
    while let Ok(control) = received.try_recv() {
        controls.push(control);
    }
    assert!(matches!(controls.first(), Some(Control::On)));
    assert!(controls.iter().any(|control| matches!(
        control,
        Control::Find { query, limit, .. } if query == "delete" && *limit == FIND_DEFAULT
    )));
    assert!(controls.iter().any(|control| matches!(
        control,
        Control::Tabs { op, .. } if op == "list"
    )));
    assert!(controls.iter().any(|control| matches!(
        control,
        Control::Tabs { op, id: Some(2), .. } if op == "switch"
    )));
    assert!(controls.iter().any(|control| matches!(
        control,
        Control::Navigate { url, timeout_ms, .. }
            if url == "https://shop.example/second" && *timeout_ms == 5000
    )));
    assert!(controls.iter().any(|control| matches!(
        control,
        Control::Wait { wait_for, .. } if wait_for == "text"
    )));
}

#[test]
fn socket_answers_the_deep_tools() {
    let scratch = Scratch::new("socket-deep");
    let path = scratch.0.join("ax.sock");
    let mut page = shop(true);
    page.push_console("log", "https://shop.example/app.js", "ready");
    let page = Arc::new(Mutex::new(page));
    let (sent, received) = std::sync::mpsc::channel::<Control>();
    let engine = {
        let page = page.clone();
        move |control: Control| {
            let mut guard = page.lock().unwrap();
            guard.set_loading(false);
            guard.set_origin("https://shop.example".to_string());
            drop(guard);
            // Script, layout and style are the engine's: it answers on the channel it was given.
            match &control {
                Control::Eval { expr, reply } => {
                    let _ = reply.send(Ok(json!({ "expr": expr, "typeof": "string" })));
                }
                Control::Inspect { mode, reply } => {
                    let _ = reply.send(Ok(json!({
                        "mode": mode.name(),
                        "elements": [{ "tag": "div", "z_index": "1000" }],
                    })));
                }
                Control::ClickAt { reply, .. } => {
                    let _ = reply.send(ActionOutcome::done(clicked()));
                }
                _ => {}
            }
            let _ = sent.send(control);
        }
    };
    serve(
        lucina_ax::Server::bind_at(&path).unwrap(),
        page.clone(),
        engine,
    )
    .unwrap();
    let ask = |request: Value| {
        lucina_ax::proto::request(&path, &request, Duration::from_secs(20))
            .unwrap_or_else(|why| panic!("{request} got no answer: {why}"))
    };

    // An expression, run in the page and answered with what it came to.
    let reply = ask(json!({ "op": "eval", "expr": "document.title" }));
    assert_eq!(reply["ok"], json!(true));
    assert_eq!(reply["tool"], "eval");
    assert_eq!(reply["value"]["typeof"], "string");
    assert_eq!(
        ask(json!({ "op": "eval", "expr": "  " }))["error"],
        "bad_request"
    );

    // All three inspect modes, and the one that names nothing.
    let reply = ask(json!({ "op": "inspect", "x": 500, "y": 350 }));
    assert_eq!(reply["ok"], json!(true));
    assert_eq!(reply["mode"]["mode"], "at");
    assert_eq!(reply["mode"]["x"], json!(500.0));
    assert_eq!(reply["result"]["elements"][0]["z_index"], "1000");
    let reply = ask(json!({ "op": "inspect", "selector": "._1ATOC", "limit": 20 }));
    assert_eq!(reply["mode"]["mode"], "selector");
    assert_eq!(reply["mode"]["selector"], "._1ATOC");
    assert_eq!(reply["mode"]["limit"], json!(20));
    assert_eq!(
        ask(json!({ "op": "inspect", "overlays": true }))["mode"]["mode"],
        "overlays"
    );
    assert_eq!(ask(json!({ "op": "inspect" }))["error"], "bad_request");

    // A click at a point, with the page before and after it inline, and a point that is refused.
    let reply = ask(json!({ "op": "click_at", "x": 40, "y": 100 }));
    assert_eq!(reply["ok"], json!(true));
    assert_eq!(reply["tool"], "click_at");
    assert_eq!(reply["clicked_at"], json!([40.0, 100.0]));
    assert_eq!(reply["dispatched"], json!(true));
    assert_eq!(reply["point_space"], "viewport_css");
    assert!(reply["before"]["url"].is_string());
    assert!(reply["after"]["url"].is_string());
    assert!(
        reply["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["name"] == json!("Pay now"))
    );
    assert_eq!(
        ask(json!({ "op": "click_at", "x": -5, "y": 10 }))["error"],
        "bad_request"
    );

    // The console, read off the page with no engine round trip at all.
    let reply = ask(json!({ "op": "console", "limit": 50 }));
    assert_eq!(reply["ok"], json!(true));
    assert_eq!(reply["entries"].as_array().unwrap().len(), 1);
    assert_eq!(reply["entries"][0]["message"], "ready");

    // The ops that were here before the deep ones still answer, and answer the same.
    assert_eq!(ask(json!({ "op": "tree" }))["ok"], json!(true));
    assert_eq!(
        ask(json!({ "op": "status" }))["url"],
        "https://shop.example/cart"
    );
    assert_eq!(ask(json!({ "op": "nonsense" }))["error"], "bad_request");

    let mut controls = Vec::new();
    while let Ok(control) = received.try_recv() {
        controls.push(control);
    }
    assert!(controls.iter().any(|control| matches!(
        control,
        Control::Eval { expr, .. } if expr == "document.title"
    )));
    assert!(controls.iter().any(|control| matches!(
        control,
        Control::Inspect {
            mode: InspectMode::At { x, y },
            ..
        } if *x == 500.0 && *y == 350.0
    )));
    assert!(controls.iter().any(|control| matches!(
        control,
        Control::Inspect {
            mode: InspectMode::Selector { selector, limit },
            ..
        } if selector == "._1ATOC" && *limit == 20
    )));
    assert!(controls.iter().any(|control| matches!(
        control,
        Control::Inspect {
            mode: InspectMode::Overlays,
            ..
        }
    )));
    assert!(controls.iter().any(|control| matches!(
        control,
        Control::ClickAt { x, y, .. } if *x == 40.0 && *y == 100.0
    )));
    // One eval and three inspects reached the engine: the empty expression, the modeless inspect and
    // the console never asked for anything, and a point off the page never arrived.
    let (mut evals, mut inspects, mut bad_points) = (0, 0, 0);
    for control in &controls {
        match control {
            Control::Eval { .. } => evals += 1,
            Control::Inspect { .. } => inspects += 1,
            Control::ClickAt { x, .. } if *x < 0.0 => bad_points += 1,
            _ => {}
        }
    }
    assert_eq!(evals, 1);
    assert_eq!(inspects, 3);
    assert_eq!(
        bad_points, 0,
        "a point off the page never reaches the engine"
    );
}

/// What a test's engine was asked, in the order it was asked.
fn drained(received: std::sync::mpsc::Receiver<Control>) -> Vec<Control> {
    let mut controls = Vec::new();
    while let Ok(control) = received.try_recv() {
        controls.push(control);
    }
    controls
}

/// The looks a test's engine was asked to make at an element, in order: the selector and the match
/// number each was asked with. This is what a wait's cost is measured in — a page that never changed is
/// not asked twice.
fn looked(controls: &[Control]) -> Vec<(String, Option<usize>)> {
    controls
        .iter()
        .filter_map(|control| match control {
            Control::Probe { selector, nth, .. } => Some((selector.clone(), *nth)),
            _ => None,
        })
        .collect()
}

#[test]
fn click_by_selector_refuses_everything_a_browser_refuses() {
    // Playwright's actionability, one refusal code each: what the page says is what the tool answers, and
    // none of these reach the engine as a click.
    let cases: Vec<(&str, Value, &str)> = vec![
        ("not_visible", probe_says(probeable(1, 0), "visible", json!(false)), "not_visible"),
        ("disabled", probe_says(probeable(1, 0), "enabled", json!(false)), "disabled"),
        (
            "blocked_by",
            probe_says(
                probe_says(probeable(1, 0), "receives", json!(false)),
                "blocked_by",
                json!({ "described": "div#wall", "tag": "div", "id": "wall" }),
            ),
            "blocked_by",
        ),
        ("out_of_viewport", probe_says(probeable(1, 0), "in_window", json!(false)), "out_of_viewport"),
        ("not_stable", probe_says(probeable(1, 0), "moved", json!(true)), "not_stable"),
    ];
    for (_, fields, code) in cases {
        let page = Arc::new(Mutex::new(shop(true)));
        let (sent, received) = std::sync::mpsc::channel::<Control>();
        let engine = page_answers(
            page.clone(),
            sent,
            vec![ActionOutcome::done(fields)],
            ActionOutcome::done(clicked()),
        );
        let reply = answer_tool(
            &page,
            &engine,
            Tool::ClickSelector {
                selector: "#go".to_string(),
                nth: None,
                timeout_ms: 150,
            },
            1,
        );
        assert_eq!(reply["error"], json!(code), "{code}: {reply}");
        assert_eq!(reply["ok"], json!(false), "{code}: {reply}");
        assert_eq!(reply["tool"], "click");
        assert_eq!(reply["selector"], "#go");
        // The page's own words about the element come back with the refusal, so that a caller learns what
        // is in the way rather than only that something is.
        assert!(reply["rect"].is_array(), "{code}: {reply}");
        // A press never happened, and the element was looked at twice — once, then once more at the
        // deadline — rather than a thousand times while the wait ran out.
        let controls = drained(received);
        assert_eq!(looked(&controls).len(), 2, "{code}: looked more than twice");
        assert!(!controls.iter().any(|control| matches!(control, Control::ClickAt { .. })));
    }
    // A blocker is named in the words, in the page's own description of it.
    let page = Arc::new(Mutex::new(shop(true)));
    let (sent, _received) = std::sync::mpsc::channel::<Control>();
    let engine = page_answers(
        page.clone(),
        sent,
        vec![ActionOutcome::done(probe_says(
            probe_says(probeable(1, 0), "receives", json!(false)),
            "blocked_by",
            json!({ "described": "div#wall" }),
        ))],
        ActionOutcome::done(clicked()),
    );
    let reply = answer_tool(
        &page,
        &engine,
        Tool::ClickSelector {
            selector: "#go".to_string(),
            nth: None,
            timeout_ms: 150,
        },
        1,
    );
    assert!(reply["why"].as_str().unwrap().contains("div#wall"), "{reply}");
    assert_eq!(reply["blocked_by"]["described"], "div#wall");
}

#[test]
fn type_sends_keys_to_whatever_the_page_has_taken() {
    let page = Arc::new(Mutex::new(shop(true)));
    let (sent, received) = std::sync::mpsc::channel::<Control>();
    let engine = page_answers(page.clone(), sent, vec![], ActionOutcome::done(typed(false, false)));
    // Danish, accents and a flag: keys, not a `.value`, and every one of them a character the page is
    // asked to take.
    let text = "Smørrebrød æøå é ✓ 🇩🇰".to_string();
    let reply = answer_tool(
        &page,
        &engine,
        Tool::Type {
            text: text.clone(),
            selector: None,
            nth: None,
            timeout_ms: 1000,
        },
        5,
    );
    assert_eq!(reply["ok"], json!(true), "{reply}");
    assert_eq!(reply["tool"], "type");
    assert_eq!(reply["typed"], text);
    assert_eq!(reply["dispatched"], json!(true));
    assert_eq!(reply["cleared"], json!(false));
    assert_eq!(reply["focus_named"], json!(false));
    // What the page says the field holds now, which is the page's word and not the caller's.
    assert_eq!(reply["now"]["value"], text);
    assert!(reply["before"].is_object() && reply["after"].is_object());
    let controls = drained(received);
    assert!(
        looked(&controls).is_empty(),
        "keys with no element named ask about nothing"
    );
    assert!(controls.iter().any(|control| matches!(
        control,
        Control::TypeText { text, selector, nth, clear, .. }
            if text.as_str() == "Smørrebrød æøå é ✓ 🇩🇰"
                && selector.is_none()
                && nth.is_none()
                && !clear
    )));
}

#[test]
fn screenshot_writes_where_asked() {
    let page = Arc::new(Mutex::new(shop(true)));
    let (sent, received) = std::sync::mpsc::channel::<Control>();
    let engine = move |control: Control| {
        if let Control::Screenshot { reply, .. } = &control {
            let _ = reply.send(Ok(ScreenshotInfo {
                width: 1280,
                height: 720,
                bytes: 4242,
            }));
        }
        let _ = sent.send(control);
    };
    // Surrounding space is trimmed; the size the engine reports rides back in the reply.
    let reply = answer_tool(
        &page,
        &engine,
        Tool::Screenshot {
            path: "  /var/shots/frame.png  ".to_string(),
        },
        7,
    );
    assert_eq!(reply["ok"], json!(true));
    assert_eq!(reply["app"], "lucinanet");
    assert_eq!(reply["pid"], json!(7));
    assert_eq!(reply["path"], "/var/shots/frame.png");
    assert_eq!(reply["width"], json!(1280));
    assert_eq!(reply["height"], json!(720));
    assert_eq!(reply["bytes"], json!(4242));
    let asked = received.iter().next().unwrap();
    assert!(matches!(
        asked,
        Control::Screenshot { path, .. } if path == "/var/shots/frame.png"
    ));
}

#[test]
fn console_keeps_the_hundred_newest_lines() {
    let mut page = PageAx::new();
    assert!(page.console_entries(0).is_empty());
    page.push_console("log", "https://shop.example/app.js", "hello");
    let kept = page.console_entries(0);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].level, "log");
    assert_eq!(kept[0].url, "https://shop.example/app.js");
    assert_eq!(kept[0].message, "hello");

    for index in 0..CONSOLE_MAX + 20 {
        page.push_console("warn", "https://shop.example/a.js", format!("line {index}"));
    }
    // Capped, and from the front: the hundred newest survive, oldest first.
    let all = page.console_entries(0);
    assert_eq!(all.len(), CONSOLE_MAX);
    assert_eq!(all.first().unwrap().message, "line 20");
    assert_eq!(
        all.last().unwrap().message,
        format!("line {}", CONSOLE_MAX + 19)
    );
    assert_eq!(all.last().unwrap().level, "warn");
    // A limit takes the newest of them, still oldest first.
    let last = page.console_entries(5);
    assert_eq!(last.len(), 5);
    assert_eq!(
        last.first().unwrap().message,
        format!("line {}", CONSOLE_MAX + 15)
    );
    assert_eq!(
        last.last().unwrap().message,
        format!("line {}", CONSOLE_MAX + 19)
    );
    // A limit past what is kept answers with everything kept, and a page's lines move the tree's
    // version, so a waiting reply sees them.
    assert_eq!(page.console_entries(CONSOLE_MAX * 3).len(), CONSOLE_MAX);
    assert!(page.changes() > 0);
}

#[test]
fn every_refusal_says_so_and_names_a_code() {
    // Gap 7's whole rule in one table: nothing the tools answer with `ok: false` is a success, and
    // nothing a caller branches on is prose. The CLI takes its exit status from `ok`.
    let page = Arc::new(Mutex::new(shop(true)));
    // None of these reach the page: every one is refused on the way in. The single case that does hand
    // the engine a control — a screenshot the engine never answers — fails as soon as that control drops,
    // so an engine that kept the reply channel alive would make this test wait out SCREENSHOT_WAIT.
    let engine = move |_control: Control| {};
    let cases = [
        (
            Tool::Find {
                query: " ".to_string(),
                role: None,
                limit: 0,
            },
            "bad_request",
        ),
        (
            Tool::Tabs {
                op: "shuffle".to_string(),
                id: None,
                url: None,
            },
            "bad_request",
        ),
        (
            Tool::Tabs {
                op: "close".to_string(),
                id: None,
                url: Some("https://nowhere.example".to_string()),
            },
            "no_tab",
        ),
        (
            Tool::Eval {
                expr: "".to_string(),
            },
            "bad_request",
        ),
        (
            Tool::Inspect {
                x: None,
                y: None,
                selector: None,
                limit: 0,
                overlays: false,
            },
            "bad_request",
        ),
        (
            Tool::Screenshot { path: "/x/y.png".to_string() },
            "screenshot_failed",
        ),
        (
            Tool::Press {
                key: "F13".to_string(),
            },
            "bad_request",
        ),
        (
            Tool::ClickAt { x: -1.0, y: 4.0 },
            "bad_request",
        ),
        (
            Tool::ClickAt { x: 400.0, y: 600.0 },
            "out_of_viewport",
        ),
        (
            Tool::ClickSelector {
                selector: "".to_string(),
                nth: None,
                timeout_ms: 100,
            },
            "bad_request",
        ),
        (
            Tool::Wait {
                wait_for: "whenever".to_string(),
                text: None,
                selector: None,
                state: None,
                timeout_ms: 100,
            },
            "bad_request",
        ),
        (
            Tool::History {
                action: HistoryAction::Back,
                wait_for: Some("selector".to_string()),
                text: None,
                timeout_ms: 100,
            },
            "bad_request",
        ),
    ];
    for (tool, code) in cases {
        let reply = answer_tool(&page, &engine, tool, 1);
        assert_eq!(reply["ok"], json!(false), "{code} was answered ok: {reply}");
        assert_eq!(reply["error"], json!(code), "{reply}");
        assert!(
            reply["why"].as_str().is_some_and(|why| !why.is_empty()),
            "a refusal without words: {reply}"
        );
    }
}

#[test]
fn navigate_refuses_url_without_scheme() {
    let page = Arc::new(Mutex::new(shop(true)));
    let (sent, received) = std::sync::mpsc::channel::<Control>();
    let engine = move |control: Control| {
        let _ = sent.send(control);
    };
    for bad in ["example.com", "https://bad host/path", ":missing"] {
        let reply = answer_tool(
            &page,
            &engine,
            Tool::Navigate {
                url: bad.to_string(),
                wait_for: Some("load".to_string()),
                text: None,
                timeout_ms: 500,
            },
            1,
        );
        assert_eq!(reply["ok"], json!(false), "{bad}: {reply}");
        assert_eq!(reply["error"], "bad_request", "{bad}: {reply}");
    }
    assert!(received.try_recv().is_err(), "invalid urls must never reach the engine");
}
