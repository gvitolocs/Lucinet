//! Unit tests for crates/lucinanet-ax (LucinaNet), one file

use super::*;
use accesskit::{Action, Node, NodeId, Role, Tree, TreeId, TreeUpdate};
use lucina_ax::proto::Request;

#[test]
fn store_basics() {
    let mut page = PageAx::new();
    let tree_id =
        serde_json::from_str::<TreeId>("\"00000000-0000-0000-0000-000000000001\"").unwrap();
    let root_id = NodeId(1);
    let button_id = NodeId(2);
    let text_field_id = NodeId(3);
    let link_id = NodeId(4);
    let heading_id = NodeId(5);

    let mut root = Node::new(Role::RootWebArea);
    root.set_children(vec![button_id, text_field_id, link_id, heading_id]);

    let mut button = Node::new(Role::Button);
    button.set_label("Go".to_string());
    button.add_action(Action::Click);

    let mut text_field = Node::new(Role::TextInput);
    text_field.set_value("milk".to_string());
    text_field.set_placeholder("Find".to_string());
    text_field.add_action(Action::SetValue);

    let mut link = Node::new(Role::Link);
    link.set_label("Docs".to_string());
    link.set_url("https://example.org/docs".to_string());
    link.add_action(Action::Click);

    let mut heading = Node::new(Role::Heading);
    heading.set_label("Title".to_string());
    heading.set_level(2);

    let update = TreeUpdate {
        tree: Some(Tree::new(root_id)),
        tree_id,
        nodes: vec![
            (root_id, root),
            (button_id, button),
            (text_field_id, text_field),
            (link_id, link),
            (heading_id, heading),
        ],
        focus: NodeId(0),
    };

    page.apply(update);
    let snapshot = page.snapshot().unwrap();

    assert_eq!(snapshot.update.nodes.len(), 5);
    assert!(
        snapshot
            .update
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("Go"))
    );
    assert!(
        snapshot
            .update
            .nodes
            .iter()
            .any(|(_, node)| node.value() == Some("milk"))
    );
    assert!(
        snapshot
            .update
            .nodes
            .iter()
            .any(|(_, node)| node.placeholder() == Some("Find"))
    );
    assert!(
        snapshot
            .update
            .nodes
            .iter()
            .any(|(_, node)| node.url() == Some("https://example.org/docs"))
    );
    assert!(
        snapshot
            .update
            .nodes
            .iter()
            .any(|(_, node)| node.level() == Some(2))
    );
}

#[test]
fn webview_tree_ignored() {
    let mut page = PageAx::new();
    let webview_tree_id =
        serde_json::from_str::<TreeId>("\"00000000-0000-0000-0000-000000000002\"").unwrap();
    page.set_webview_tree(webview_tree_id);

    let update = TreeUpdate {
        tree: None,
        tree_id: webview_tree_id,
        nodes: vec![],
        focus: NodeId(0),
    };

    page.apply(update);
    assert!(page.page_update().is_none());
}

#[test]
fn unreachable_nodes_dropped() {
    let mut page = PageAx::new();
    let tree_id =
        serde_json::from_str::<TreeId>("\"00000000-0000-0000-0000-000000000001\"").unwrap();
    let root_id = NodeId(1);
    let button_id = NodeId(2);
    let text_field_id = NodeId(3);

    let mut root = Node::new(Role::RootWebArea);
    root.set_children(vec![button_id, text_field_id]);

    let mut button = Node::new(Role::Button);
    button.set_label("Go".to_string());
    button.add_action(Action::Click);

    let mut text_field = Node::new(Role::TextInput);
    text_field.set_value("milk".to_string());
    text_field.add_action(Action::SetValue);

    let update = TreeUpdate {
        tree: Some(Tree::new(root_id)),
        tree_id,
        nodes: vec![
            (root_id, root),
            (button_id, button),
            (text_field_id, text_field),
        ],
        focus: NodeId(0),
    };

    page.apply(update);
    let page_update = page.page_update().unwrap();
    assert_eq!(page_update.nodes.len(), 3);

    let mut root = Node::new(Role::RootWebArea);
    root.set_children(vec![button_id]);

    let update = TreeUpdate {
        tree: None,
        tree_id,
        nodes: vec![(root_id, root)],
        focus: NodeId(0),
    };

    page.apply(update);
    let page_update = page.page_update().unwrap();
    assert_eq!(page_update.nodes.len(), 2);
}

#[test]
fn navigation_replaces() {
    let mut page = PageAx::new();
    let tree_id_1 =
        serde_json::from_str::<TreeId>("\"00000000-0000-0000-0000-000000000001\"").unwrap();
    let tree_id_2 =
        serde_json::from_str::<TreeId>("\"00000000-0000-0000-0000-000000000002\"").unwrap();
    let root_id_1 = NodeId(1);
    let root_id_2 = NodeId(2);

    let mut root_1 = Node::new(Role::RootWebArea);
    root_1.set_children(vec![NodeId(2)]);

    let mut root_2 = Node::new(Role::RootWebArea);
    root_2.set_children(vec![NodeId(3)]);

    let update_1 = TreeUpdate {
        tree: Some(Tree::new(root_id_1)),
        tree_id: tree_id_1,
        nodes: vec![(root_id_1, root_1)],
        focus: NodeId(0),
    };

    let update_2 = TreeUpdate {
        tree: Some(Tree::new(root_id_2)),
        tree_id: tree_id_2,
        nodes: vec![(root_id_2, root_2)],
        focus: NodeId(0),
    };

    page.apply(update_1);
    page.apply(update_2);
    let page_update = page.page_update().unwrap();
    assert_eq!(page_update.tree_id, tree_id_2);
}

#[test]
fn flattening() {
    let mut page = PageAx::new();
    let tree_id =
        serde_json::from_str::<TreeId>("\"00000000-0000-0000-0000-000000000001\"").unwrap();
    let root_id = NodeId(1);
    let container_id = NodeId(2);
    let button_id = NodeId(3);
    let paragraph_id = NodeId(4);
    let hidden_button_id = NodeId(5);
    let text_run_id = NodeId(6);

    let mut root = Node::new(Role::RootWebArea);
    root.set_children(vec![container_id, paragraph_id, text_run_id]);

    let mut container = Node::new(Role::GenericContainer);
    container.set_children(vec![button_id]);

    let mut button = Node::new(Role::Button);
    button.set_label("Deep".to_string());

    let mut paragraph = Node::new(Role::Paragraph);
    paragraph.set_hidden();
    paragraph.set_children(vec![hidden_button_id]);

    let mut hidden_button = Node::new(Role::Button);
    hidden_button.set_label("Hidden".to_string());

    let mut text_run = Node::new(Role::TextRun);
    text_run.set_value("   ".to_string());

    let update = TreeUpdate {
        tree: Some(Tree::new(root_id)),
        tree_id,
        nodes: vec![
            (root_id, root),
            (container_id, container),
            (button_id, button),
            (paragraph_id, paragraph),
            (hidden_button_id, hidden_button),
            (text_run_id, text_run),
        ],
        focus: NodeId(0),
    };

    page.apply(update);
    let page_update = page.page_update().unwrap();

    // The root and the "Deep" button: the container is lifted, the hidden paragraph and the blank run dropped.
    assert_eq!(page_update.nodes.len(), 2);
    assert!(
        page_update
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("Deep"))
    );
    assert!(
        !page_update
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("Hidden"))
    );
    assert!(
        !page_update
            .nodes
            .iter()
            .any(|(_, node)| node.value() == Some("   "))
    );
}

#[test]
fn provenance() {
    let mut page = PageAx::new();
    page.set_origin("https://example.org".to_string());
    let tree_id =
        serde_json::from_str::<TreeId>("\"00000000-0000-0000-0000-000000000001\"").unwrap();
    let root_id = NodeId(1);
    let button_id = NodeId(2);

    let mut root = Node::new(Role::RootWebArea);
    root.set_children(vec![button_id]);

    let mut button = Node::new(Role::Button);
    button.set_label("Go".to_string());

    let update = TreeUpdate {
        tree: Some(Tree::new(root_id)),
        tree_id,
        nodes: vec![(root_id, root), (button_id, button)],
        focus: NodeId(0),
    };

    page.apply(update);
    let snapshot = page.snapshot().unwrap();

    let reply = snapshot.reply(1);
    assert_eq!(
        reply["juno"][lucina_ax::tree::id_text(button_id.0)]["provenance"],
        "web https://example.org"
    );
}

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

#[test]
fn answer_tree() {
    let mut page = PageAx::new();
    let tree_id =
        serde_json::from_str::<TreeId>("\"00000000-0000-0000-0000-000000000001\"").unwrap();
    let root_id = NodeId(1);

    let root = Node::new(Role::RootWebArea);

    let update = TreeUpdate {
        tree: Some(Tree::new(root_id)),
        tree_id,
        nodes: vec![(root_id, root)],
        focus: NodeId(0),
    };

    page.apply(update);
    let snapshot = page.snapshot().unwrap();
    let version = snapshot.version.clone();

    let answer = page.answer(Ok(Request::Tree), 1, &mut |_| {});
    if let Answer::Reply(reply) = answer {
        assert_eq!(reply["ok"], serde_json::json!(true));
        assert_eq!(reply["app"], "lucinanet");
        assert_eq!(reply["version"], version);
        assert!(!reply["text"].as_str().unwrap().is_empty());
    } else {
        panic!("Expected Reply");
    }
}

#[test]
fn answer_act() {
    let mut page = PageAx::new();
    let tree_id =
        serde_json::from_str::<TreeId>("\"00000000-0000-0000-0000-000000000001\"").unwrap();
    let root_id = NodeId(1);
    let button_id = NodeId(2);
    let text_field_id = NodeId(3);
    let password_id = NodeId(4);

    let mut root = Node::new(Role::RootWebArea);
    root.set_children(vec![button_id, text_field_id, password_id]);

    let mut button = Node::new(Role::Button);
    button.set_label("Go".to_string());
    button.add_action(Action::Click);

    let mut text_field = Node::new(Role::TextInput);
    text_field.set_value("milk".to_string());
    text_field.add_action(Action::SetValue);

    let mut password = Node::new(Role::PasswordInput);
    password.set_value("hunter2".to_string());
    password.add_action(Action::SetValue);

    let update = TreeUpdate {
        tree: Some(Tree::new(root_id)),
        tree_id,
        nodes: vec![
            (root_id, root),
            (button_id, button),
            (text_field_id, text_field),
            (password_id, password),
        ],
        focus: NodeId(0),
    };

    page.apply(update);
    let snapshot = page.snapshot().unwrap();
    let version = snapshot.version.clone();
    let button_id_text = lucina_ax::tree::id_text(button_id.0);
    let text_field_id_text = lucina_ax::tree::id_text(text_field_id.0);
    let password_id_text = lucina_ax::tree::id_text(password_id.0);

    let mut forward_called = false;
    let answer = page.answer(
        Ok(Request::Act {
            id: button_id_text.clone(),
            action: "click".to_string(),
            value: None,
            version: version.clone(),
            source: None,
        }),
        1,
        &mut |request| {
            forward_called = true;
            assert_eq!(request.action, Action::Click);
            assert_eq!(request.target_tree, tree_id);
            assert_eq!(request.target_node, button_id);
            assert!(request.data.is_none());
        },
    );
    assert!(matches!(answer, Answer::Forwarded { .. }));
    assert!(forward_called);

    forward_called = false;
    let answer = page.answer(
        Ok(Request::Act {
            id: text_field_id_text.clone(),
            action: "set_value".to_string(),
            value: Some("eggs".to_string()),
            version: version.clone(),
            source: None,
        }),
        1,
        &mut |request| {
            forward_called = true;
            assert_eq!(request.action, Action::SetValue);
            assert_eq!(request.target_tree, tree_id);
            assert_eq!(request.target_node, text_field_id);
            assert_eq!(
                request.data.unwrap(),
                ActionData::Value("eggs".to_string().into())
            );
        },
    );
    assert!(matches!(answer, Answer::Forwarded { .. }));
    assert!(forward_called);

    let answer = page.answer(
        Ok(Request::Act {
            id: button_id_text.clone(),
            action: "click".to_string(),
            value: None,
            version: "000000000000".to_string(),
            source: None,
        }),
        1,
        &mut |_| {
            panic!("Forward should not be called");
        },
    );
    if let Answer::Reply(reply) = answer {
        assert_eq!(reply["ok"], serde_json::json!(false));
        assert_eq!(reply["error"], "stale");
    } else {
        panic!("Expected Reply");
    }

    let answer = page.answer(
        Ok(Request::Act {
            id: "99".to_string(),
            action: "click".to_string(),
            value: None,
            version: version.clone(),
            source: None,
        }),
        1,
        &mut |_| {
            panic!("Forward should not be called");
        },
    );
    if let Answer::Reply(reply) = answer {
        assert_eq!(reply["ok"], serde_json::json!(false));
        assert_eq!(reply["error"], "no_node");
    } else {
        panic!("Expected Reply");
    }

    let answer = page.answer(
        Ok(Request::Act {
            id: password_id_text.clone(),
            action: "set_value".to_string(),
            value: Some("new_password".to_string()),
            version: version.clone(),
            source: None,
        }),
        1,
        &mut |_| {
            panic!("Forward should not be called");
        },
    );
    if let Answer::Reply(reply) = answer {
        assert_eq!(reply["ok"], serde_json::json!(false));
        assert_eq!(reply["error"], "refused_sensitive");
    } else {
        panic!("Expected Reply");
    }

    let answer = page.answer(
        Ok(Request::Act {
            id: button_id_text.clone(),
            action: "set_value".to_string(),
            value: Some("value".to_string()),
            version: version.clone(),
            source: None,
        }),
        1,
        &mut |_| {
            panic!("Forward should not be called");
        },
    );
    if let Answer::Reply(reply) = answer {
        assert_eq!(reply["ok"], serde_json::json!(false));
        assert_eq!(reply["error"], "not_supported");
    } else {
        panic!("Expected Reply");
    }

    let answer = page.answer(
        Ok(Request::Act {
            id: "xyz".to_string(),
            action: "click".to_string(),
            value: None,
            version: version.clone(),
            source: None,
        }),
        1,
        &mut |_| {
            panic!("Forward should not be called");
        },
    );
    if let Answer::Reply(reply) = answer {
        assert_eq!(reply["ok"], serde_json::json!(false));
        assert_eq!(reply["error"], "bad_request");
    } else {
        panic!("Expected Reply");
    }

    let answer = page.answer(Err("garbage".to_string()), 1, &mut |_| {
        panic!("Forward should not be called");
    });
    if let Answer::Reply(reply) = answer {
        assert_eq!(reply["ok"], serde_json::json!(false));
        assert_eq!(reply["error"], "bad_request");
    } else {
        panic!("Expected Reply");
    }

    let empty_page = PageAx::new();
    let answer = empty_page.answer(
        Ok(Request::Act {
            id: button_id_text.clone(),
            action: "click".to_string(),
            value: None,
            version: version.clone(),
            source: None,
        }),
        1,
        &mut |_| {
            panic!("Forward should not be called");
        },
    );
    if let Answer::Reply(reply) = answer {
        assert_eq!(reply["ok"], serde_json::json!(false));
        assert_eq!(reply["error"], "no_page");
    } else {
        panic!("Expected Reply");
    }
}

#[test]
fn secret_fields_are_marked() {
    let mut page = PageAx::new();
    let tree_id =
        serde_json::from_str::<TreeId>("\"00000000-0000-0000-0000-000000000001\"").unwrap();
    let mut root = Node::new(Role::RootWebArea);
    root.set_children(vec![NodeId(2), NodeId(3), NodeId(4)]);
    let mut password = Node::new(Role::PasswordInput);
    password.set_label("Password");
    // A card number: Servo sends it without a value and marks it secret.
    let mut card = Node::new(Role::TextInput);
    card.set_label("Card");
    card.set_class_name("secret");
    let mut email = Node::new(Role::TextInput);
    email.set_label("Email");
    email.set_value("a@b.c");
    page.apply(TreeUpdate {
        tree: Some(Tree::new(NodeId(1))),
        tree_id,
        nodes: vec![
            (NodeId(1), root),
            (NodeId(2), password),
            (NodeId(3), card),
            (NodeId(4), email),
        ],
        focus: NodeId(1),
    });
    let reply = page.snapshot().unwrap().reply(1);
    let secret = |id: u64| reply["juno"][lucina_ax::tree::id_text(id)]["secret"].clone();
    assert_eq!(secret(2), serde_json::json!(true));
    assert_eq!(secret(3), serde_json::json!(true));
    assert_eq!(secret(4), serde_json::Value::Null);
}

#[test]
fn answer_intent() {
    let mut page = PageAx::new();
    let tree_id =
        serde_json::from_str::<TreeId>("\"00000000-0000-0000-0000-000000000001\"").unwrap();
    page.apply(TreeUpdate {
        tree: Some(Tree::new(NodeId(1))),
        tree_id,
        nodes: vec![(NodeId(1), Node::new(Role::RootWebArea))],
        focus: NodeId(1),
    });

    let answer = page.answer(
        Ok(Request::Intent {
            call: serde_json::json!({"app": "lucinanet", "intent": "open"}),
        }),
        1,
        &mut |_| panic!("Forward should not be called"),
    );
    match answer {
        Answer::Reply(reply) => {
            assert_eq!(reply["ok"], serde_json::json!(false));
            assert_eq!(reply["error"], "unsupported");
            assert_eq!(reply["why"], "Lucinet answers no app intents");
        }
        Answer::Forwarded { .. } => panic!("an intent has nothing to wait for"),
    }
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

/// The names a reply's nodes carry, in order.
fn names(reply: &Value) -> Vec<String> {
    reply["nodes"]
        .as_array()
        .map(|nodes| {
            nodes
                .iter()
                .filter_map(|node| node["name"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn viewport_snapshot_prunes_to_the_window() {
    let page = shop(true);
    let reply = page.viewport_snapshot(None, MAX_LINES);

    assert_eq!(reply["ok"], json!(true));
    assert_eq!(reply["app"], "lucinanet");
    let summary = &reply["page_summary"];
    assert_eq!(summary["title"], "Shop");
    assert_eq!(summary["url"], "https://shop.example/cart");
    assert_eq!(summary["origin"], "https://shop.example");
    assert_eq!(summary["headings"], json!(["Rust books"]));
    assert_eq!(summary["total_nodes"], json!(11));
    assert_eq!(summary["scroll_pct"], json!(0));
    assert_eq!(reply["content_below"], json!(1200));
    assert!(reply["version"].is_string());

    // The window, and one screen below it: the order button is a scroll away, the delete link is two.
    let kept = names(&reply);
    assert_eq!(
        kept,
        vec![
            "Shop",
            "Rust books",
            "Pay now",
            "Payment details are encrypted",
            "Send invoice",
            "Proceed to checkout",
            "Place your order"
        ]
    );
    assert_eq!(reply["offscreen_nodes"], json!(4));
    // A request that names its own window beats the one the embedder reported.
    let top = page.viewport_snapshot(Some([0, 0, 800, 200]), MAX_LINES);
    assert_eq!(
        names(&top),
        vec![
            "Shop",
            "Rust books",
            "Pay now",
            "Payment details are encrypted",
            "Send invoice"
        ]
    );
}

#[test]
fn viewport_snapshot_reports_where_the_page_is() {
    let mut page = shop(true);
    // Scrolled to the bottom of it: the whole way down, with nothing left below.
    page.set_viewport([0, 1200, 800, 600]);
    let reply = page.viewport_snapshot(None, MAX_LINES);
    assert_eq!(reply["page_summary"]["scroll_pct"], json!(100));
    assert_eq!(reply["content_below"], json!(0));
    let kept = names(&reply);
    assert!(kept.contains(&"Delete my account".to_string()));
    assert!(!kept.contains(&"Pay now".to_string()));
}

#[test]
fn viewport_snapshot_respects_max_lines() {
    let page = shop(false);
    let total = page.snapshot().unwrap().len();

    // No window reported and none asked for: the whole tree, up to the default bound.
    let all = page.viewport_snapshot(None, 0);
    assert_eq!(all["nodes"].as_array().unwrap().len(), total);
    assert_eq!(all["offscreen_nodes"], json!(0));
    assert_eq!(all["page_summary"]["total_nodes"], json!(total));

    // A bound is a bound, and the reply says how much it left out.
    let two = page.viewport_snapshot(None, 2);
    assert_eq!(two["nodes"].as_array().unwrap().len(), 2);
    assert_eq!(two["offscreen_nodes"], json!(total - 2));
    assert_eq!(two["page_summary"]["title"], "Shop");

    // With a window, geometry decides and the line count does not.
    let windowed = shop(true).viewport_snapshot(Some([0, 0, 800, 600]), 2);
    assert_eq!(windowed["nodes"].as_array().unwrap().len(), 7);
}

#[test]
fn viewport_nodes_keep_their_provenance() {
    let page = shop(true);
    let reply = page.viewport_snapshot(Some([0, 0, 800, 4000]), MAX_LINES);
    let nodes = reply["nodes"].as_array().unwrap();
    assert!(!nodes.is_empty());
    for node in nodes {
        assert_eq!(node["provenance"], "web https://shop.example");
    }
}

#[test]
fn find_reaches_past_the_viewport() {
    let page = shop(true);
    let hits = page.find("delete", None, 0);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["role"], "link");
    assert_eq!(hits[0]["name"], "Delete my account");
    assert_eq!(hits[0]["in_viewport"], json!(false));
    assert_eq!(hits[0]["actions"], json!(["click"]));
    assert_eq!(hits[0]["provenance"], "web https://shop.example");
    // The id is one she can act on, and the version the reply carries is the tree it came from.
    let id = hits[0]["id"].as_str().unwrap();
    assert!(lucina_ax::tree::parse_id(id).is_some());
    assert_eq!(
        page.snapshot().unwrap().version,
        page.viewport_snapshot(None, MAX_LINES)["version"]
    );

    // Words only a text run carries, on a node two screens down, and a role to narrow it with.
    assert_eq!(page.find("sign out", None, 0).len(), 2);
    assert_eq!(page.find("sign out", Some("link"), 0).len(), 1);
    assert_eq!(page.find("rust", Some("heading"), 0)[0]["level"], json!(2));
    // A hint and a link's target are searched too, and a bound is kept.
    assert_eq!(page.find("encrypted", None, 0)[0]["role"], "paragraph");
    assert_eq!(page.find("e", Some("button"), 1).len(), 1);
    assert!(page.find("nothing on this page", None, 0).is_empty());
    assert!(page.find("   ", None, 0).is_empty());
}

#[test]
fn find_carries_no_secret_value() {
    let page = shop(true);
    // The number itself: the rules drop it before the tools see a tree, so a search cannot ask for it.
    assert!(page.find("4111111111111111", None, 0).is_empty());
    let card = page.find("card number", None, 0);
    assert_eq!(card.len(), 1);
    assert_eq!(card[0]["secret"], json!(true));
    assert_eq!(card[0]["role"], "text_input");
    assert!(card[0].get("value").is_none());
    assert_eq!(card[0]["in_viewport"], json!(false));
    // And no reply of any of them says it either.
    let reply = page.viewport_snapshot(Some([0, 0, 800, 4000]), MAX_LINES);
    assert!(!serde_json::to_string(&reply).unwrap().contains("4111"));
    assert!(
        !serde_json::to_string(&page.find("o", None, FIND_MAX))
            .unwrap()
            .contains("4111")
    );
}

#[test]
fn guard_tags_the_controls_that_act() {
    let page = shop(true);
    // Everything on the page, so that a missing tag is the rules' doing and not the pruning's.
    let reply = page.viewport_snapshot(Some([0, 0, 800, 4000]), MAX_LINES);
    let guard = |name: &str| {
        reply["nodes"]
            .as_array()
            .and_then(|nodes| {
                nodes
                    .iter()
                    .find(|node| node["name"] == json!(name))
                    .map(|node| node["guard"].clone())
            })
            .unwrap_or(Value::Null)
    };
    assert_eq!(guard("Pay now"), json!("jev_drive"));
    assert_eq!(guard("Send invoice"), json!("jev_drive"));
    assert_eq!(guard("Proceed to checkout"), json!("jev_drive"));
    assert_eq!(guard("Place your order"), json!("jev_drive"));
    assert_eq!(guard("Delete my account"), json!("jev_drive"));
    assert_eq!(guard("Sign out"), json!("jev_drive"));
    // Page text about payment, and a run about signing out, are not controls and are not tagged.
    assert_eq!(guard("Payment details are encrypted"), Value::Null);
    assert_eq!(
        page.find("the sign out page", Some("text_run"), 0)[0]["guard"],
        Value::Null
    );
    // The same through find, which is how she looks for one before she scrolls to it.
    assert_eq!(
        page.find("checkout", None, 0)[0]["guard"],
        json!("jev_drive")
    );
}

#[test]
fn tool_requests_parse() {
    // The four tools, with their fields.
    let Line::Tool(Tool::Navigate {
        url,
        wait_for,
        text,
        timeout_ms,
    }) = parse_line(
        r#"{"op":"navigate","url":"https://a/b","wait_for":"text","text":"Hi","timeout_ms":1500}"#,
    )
    else {
        panic!("navigate is a tool");
    };
    assert_eq!(url, "https://a/b");
    assert_eq!(wait_for.as_deref(), Some("text"));
    assert_eq!(text.as_deref(), Some("Hi"));
    assert_eq!(timeout_ms, 1500);

    let Line::Tool(Tool::Wait {
        wait_for,
        timeout_ms,
        ..
    }) = parse_line(r#"{"op":"wait","wait_for":"idle"}"#)
    else {
        panic!("wait is a tool");
    };
    assert_eq!(wait_for, "idle");
    assert_eq!(timeout_ms, 0);

    let Line::Tool(Tool::Tabs { op, id, url }) =
        parse_line(r#"{"op":"tabs","action":"switch","id":3,"url":"https://a/b"}"#)
    else {
        panic!("tabs is a tool");
    };
    assert_eq!(op, "switch");
    assert_eq!(id, Some(3));
    assert_eq!(url.as_deref(), Some("https://a/b"));

    let Line::Tool(Tool::Find { query, role, limit }) =
        parse_line(r#"{"op":"find","query":"milk","role":"button","limit":5}"#)
    else {
        panic!("find is a tool");
    };
    assert_eq!(query, "milk");
    assert_eq!(role.as_deref(), Some("button"));
    assert_eq!(limit, 5);

    // Stage B's own protocol still parses through stage B, and an unknown op is refused the way it
    // always was rather than reaching a tool.
    assert!(matches!(
        parse_line(r#"{"op":"tree"}"#),
        Line::Ax(Request::Tree)
    ));
    assert!(matches!(
        parse_line(
            r#"{"op":"act","id":"0000000000000002","action":"click","version":"000000000000"}"#
        ),
        Line::Ax(Request::Act { .. })
    ));
    assert!(matches!(parse_line("{ not json"), Line::Bad(_)));
    assert!(matches!(parse_line(r#"{"op":"think"}"#), Line::Bad(_)));
    assert!(matches!(
        parse_line(r#"{"op":"navigate"}"#),
        Line::Bad(_) // no url
    ));
    assert!(matches!(
        parse_line(r#"{"op":"find"}"#),
        Line::Bad(_) // no query
    ));
    assert_eq!(WaitFor::parse("LOAD"), Ok(WaitFor::Load));
    assert_eq!(WaitFor::parse(" quiet "), Ok(WaitFor::Idle));
    assert!(WaitFor::parse("whenever").is_err());
    assert_eq!(wait_ms(0), Duration::from_millis(DEFAULT_WAIT_MS));
    assert_eq!(wait_ms(1 << 40), Duration::from_millis(MAX_WAIT_MS));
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
    assert_eq!(
        ask(json!({"op": "tabs", "action": "switch", "id": 9}))["done"],
        json!(false)
    );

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
    assert!(reply["nodes"].as_array().unwrap().contains(&json!({
        "id": lucina_ax::tree::id_text(3),
        "role": "button",
        "provenance": "web https://shop.example",
        "name": "Pay now",
        "bounds": [40, 100, 120, 40],
        "actions": ["click"],
        "guard": "jev_drive",
    })));

    // A wait for words the page already says, and one the page never answers.
    let reply =
        ask(json!({"op": "wait", "wait_for": "text", "text": "Rust books", "timeout_ms": 2000}));
    assert_eq!(reply["tool"], "wait");
    assert_eq!(reply["waited"]["met"], json!(true));
    let reply =
        ask(json!({"op": "wait", "wait_for": "text", "text": "never typed", "timeout_ms": 300}));
    assert_eq!(reply["ok"], json!(true));
    assert_eq!(reply["waited"]["met"], json!(false));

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
fn history_press_screenshot_status_ops_parse() {
    // back/forward/reload are the history tool, with navigate's wait fields.
    let Line::Tool(Tool::History {
        action,
        wait_for,
        text,
        timeout_ms,
    }) = parse_line(r#"{"op":"back","wait_for":"idle","text":"Hi","timeout_ms":800}"#)
    else {
        panic!("back is the history tool");
    };
    assert_eq!(action, HistoryAction::Back);
    assert_eq!(wait_for.as_deref(), Some("idle"));
    assert_eq!(text.as_deref(), Some("Hi"));
    assert_eq!(timeout_ms, 800);

    let Line::Tool(Tool::History { action, .. }) = parse_line(r#"{"op":"forward"}"#) else {
        panic!("forward is the history tool");
    };
    assert_eq!(action, HistoryAction::Forward);

    // ... and the same request by its long form.
    let Line::Tool(Tool::History {
        action, wait_for, ..
    }) = parse_line(r#"{"op":"history","action":"reload"}"#)
    else {
        panic!("history is a tool");
    };
    assert_eq!(action, HistoryAction::Reload);
    assert!(wait_for.is_none());

    let Line::Tool(Tool::Press { key }) = parse_line(r#"{"op":"press","key":"Tab"}"#) else {
        panic!("press is a tool");
    };
    assert_eq!(key, "Tab");

    let Line::Tool(Tool::Screenshot { path }) =
        parse_line(r#"{"op":"screenshot","path":"/var/shots/o.PNG"}"#)
    else {
        panic!("screenshot is a tool");
    };
    assert_eq!(path, "/var/shots/o.PNG");

    assert!(matches!(
        parse_line(r#"{"op":"status"}"#),
        Line::Tool(Tool::Status)
    ));

    // A history step with no action is refused, and stage B's protocol is untouched.
    assert!(matches!(parse_line(r#"{"op":"history"}"#), Line::Bad(_)));
    assert!(matches!(
        parse_line(r#"{"op":"tree"}"#),
        Line::Ax(Request::Tree)
    ));

    // The helpers the tools lean on.
    assert_eq!(
        HistoryAction::parse(" Reload "),
        Some(HistoryAction::Reload)
    );
    assert_eq!(HistoryAction::Forward.name(), "forward");
    assert_eq!(press_key("arrowDown"), Some("ArrowDown"));
    assert_eq!(press_key(" Space "), Some("Space"));
    assert!(press_key("ctrl").is_none());
}

#[test]
fn history_back_reports_the_page_after() {
    let page = Arc::new(Mutex::new(shop(true)));
    let (sent, received) = std::sync::mpsc::channel::<Control>();
    let engine = {
        let page = page.clone();
        move |control: Control| {
            if let Control::History { .. } = control {
                // The engine finished the step: the page is loaded again.
                page.lock().unwrap().set_loading(false);
            }
            let _ = sent.send(control);
        }
    };
    let reply = answer_tool(
        &page,
        &engine,
        Tool::History {
            action: HistoryAction::Back,
            wait_for: Some("load".to_string()),
            text: None,
            timeout_ms: 2000,
        },
        1,
    );
    assert_eq!(reply["ok"], json!(true));
    assert_eq!(reply["tool"], "history");
    assert_eq!(reply["history"]["action"], "back");
    assert_eq!(reply["history"]["waited_for"], "load");
    assert_eq!(reply["history"]["met"], json!(true));
    assert!(
        reply["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["name"] == json!("Pay now"))
    );
    let asked = received.iter().next().unwrap();
    assert!(matches!(
        asked,
        Control::History {
            action: HistoryAction::Back
        }
    ));
}

#[test]
fn press_sends_an_allowlisted_key() {
    let page = Arc::new(Mutex::new(shop(true)));
    let (sent, received) = std::sync::mpsc::channel::<Control>();
    let engine = {
        let page = page.clone();
        move |control: Control| {
            if let Control::Press { .. } = control {
                // The key reached the page and it said something back once.
                page.lock()
                    .unwrap()
                    .set_origin("https://shop.example".to_string());
            }
            let _ = sent.send(control);
        }
    };
    // Case and spacing are forgiven; the engine is asked with the canonical name.
    let reply = answer_tool(
        &page,
        &engine,
        Tool::Press {
            key: "enter".to_string(),
        },
        3,
    );
    assert_eq!(reply["ok"], json!(true));
    assert_eq!(reply["tool"], "press");
    assert_eq!(reply["pressed"], "Enter");
    let asked = received.iter().next().unwrap();
    assert!(matches!(asked, Control::Press { key } if key == "Enter"));
}

#[test]
fn press_refuses_a_key_it_does_not_know() {
    let page = Arc::new(Mutex::new(shop(true)));
    let (sent, received) = std::sync::mpsc::channel::<Control>();
    let engine = move |control: Control| {
        let _ = sent.send(control);
    };
    let reply = answer_tool(
        &page,
        &engine,
        Tool::Press {
            key: "F13".to_string(),
        },
        1,
    );
    assert_eq!(reply["ok"], json!(false));
    assert_eq!(reply["error"], "bad_request");
    assert_eq!(
        reply["why"],
        "press: Enter, Escape, Tab, Backspace, ArrowUp, ArrowDown, ArrowLeft, ArrowRight or Space"
    );
    // The refusal asked for nothing of the engine.
    assert!(received.try_recv().is_err());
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
fn screenshot_refuses_a_non_png_path() {
    let page = Arc::new(Mutex::new(shop(true)));
    let (sent, received) = std::sync::mpsc::channel::<Control>();
    let engine = move |control: Control| {
        let _ = sent.send(control);
    };
    assert_eq!(
        answer_tool(
            &page,
            &engine,
            Tool::Screenshot {
                path: "/var/shots/out.jpg".to_string()
            },
            1,
        )["error"],
        "bad_request"
    );
    assert_eq!(
        answer_tool(
            &page,
            &engine,
            Tool::Screenshot {
                path: "   ".to_string()
            },
            1,
        )["error"],
        "bad_request"
    );
    // Neither refusal reached the engine.
    assert!(received.try_recv().is_err());
}

#[test]
fn screenshot_failed_when_the_engine_is_silent() {
    let page = Arc::new(Mutex::new(shop(true)));
    // A capital .PNG passes the check, so the control reaches the engine; it drops the reply sender
    // without answering, and the failure is reported at once rather than after the full wait.
    let engine = |_control: Control| {};
    let reply = answer_tool(
        &page,
        &engine,
        Tool::Screenshot {
            path: "/var/shots/OUT.PNG".to_string(),
        },
        3,
    );
    assert_eq!(reply["ok"], json!(false));
    assert_eq!(reply["error"], "screenshot_failed");
    assert!(reply["why"].is_string());
    assert_eq!(reply["path"], "/var/shots/OUT.PNG");
}

#[test]
fn status_reports_mirrored_state() {
    let mut page = shop(true);
    page.set_vpn("Lubmi / NL-1");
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
    for index in 0..25 {
        page.push_error(format!("error {index}"));
    }
    let page = Arc::new(Mutex::new(page));
    let (sent, received) = std::sync::mpsc::channel::<Control>();
    let engine = move |control: Control| {
        let _ = sent.send(control);
    };
    let reply = answer_tool(&page, &engine, Tool::Status, 42);
    assert_eq!(reply["ok"], json!(true));
    assert_eq!(reply["app"], "lucinanet");
    assert_eq!(reply["pid"], json!(42));
    assert_eq!(reply["url"], "https://shop.example/cart");
    assert_eq!(reply["title"], "Shop");
    assert_eq!(reply["loading"], json!(false));
    assert_eq!(reply["vpn"], "Lubmi / NL-1");
    assert_eq!(reply["tabs"].as_array().unwrap().len(), 2);
    // Only the twenty most recent errors survive, oldest dropped.
    let errors = reply["recent_errors"].as_array().unwrap();
    assert_eq!(errors.len(), MAX_RECENT_ERRORS);
    assert_eq!(errors.first().unwrap(), &json!("error 5"));
    assert_eq!(errors.last().unwrap(), &json!("error 24"));
    // status asks the engine for nothing.
    assert!(received.try_recv().is_err());
}

#[test]
fn recent_errors_keep_the_twenty_newest() {
    let mut page = PageAx::new();
    assert!(page.recent_errors().is_empty());
    assert!(page.vpn().is_empty());
    for index in 0..MAX_RECENT_ERRORS {
        page.push_error(format!("e{index}"));
    }
    // Exactly at the cap: nothing dropped yet.
    assert_eq!(page.recent_errors().len(), MAX_RECENT_ERRORS);
    // One more falls off the front, not the newest.
    page.push_error("one more".to_string());
    let kept = page.recent_errors();
    assert_eq!(kept.len(), MAX_RECENT_ERRORS);
    assert_eq!(kept.first().map(String::as_str), Some("e1"));
    assert_eq!(kept.last().map(String::as_str), Some("one more"));
    // vpn mirrors through its setter and getter.
    page.set_vpn("Wireguard / DE-2");
    assert_eq!(page.vpn(), "Wireguard / DE-2");
}

#[test]
fn eval_answers_with_what_the_engine_saw() {
    let page = Arc::new(Mutex::new(shop(true)));
    let (sent, received) = std::sync::mpsc::channel::<Control>();
    let engine = move |control: Control| {
        if let Control::Eval { expr, reply } = &control {
            let _ = reply.send(Ok(json!({ "expr": expr, "typeof": "string" })));
        }
        let _ = sent.send(control);
    };
    // Surrounding space is trimmed, the way a screenshot's path is: a caller pastes an expression.
    let reply = answer_tool(
        &page,
        &engine,
        Tool::Eval {
            expr: "  document.title  ".to_string(),
        },
        5,
    );
    assert_eq!(reply["ok"], json!(true));
    assert_eq!(reply["app"], "lucinanet");
    assert_eq!(reply["pid"], json!(5));
    assert_eq!(reply["tool"], "eval");
    assert_eq!(reply["expr"], "document.title");
    assert_eq!(reply["value"]["typeof"], "string");
    let asked = received.iter().next().unwrap();
    assert!(matches!(asked, Control::Eval { expr, .. } if expr == "document.title"));
}

#[test]
fn eval_refuses_an_empty_expression() {
    let page = Arc::new(Mutex::new(shop(true)));
    let (sent, received) = std::sync::mpsc::channel::<Control>();
    let engine = move |control: Control| {
        let _ = sent.send(control);
    };
    for expr in ["", "   ", "\n\t"] {
        let reply = answer_tool(
            &page,
            &engine,
            Tool::Eval {
                expr: expr.to_string(),
            },
            1,
        );
        assert_eq!(reply["ok"], json!(false));
        assert_eq!(reply["error"], "bad_request");
        assert_eq!(reply["why"], "eval needs an expression");
    }
    // Nothing to run, nothing asked of the engine.
    assert!(received.try_recv().is_err());
}

#[test]
fn eval_reports_what_the_page_threw_or_the_engine_never_said() {
    let page = Arc::new(Mutex::new(shop(true)));
    // The page threw: the engine says so on the reply channel, and its words are the answer.
    let engine = |control: Control| {
        if let Control::Eval { reply, .. } = &control {
            let _ = reply.send(Err("ReferenceError: nope is not defined".to_string()));
        }
    };
    let reply = answer_tool(
        &page,
        &engine,
        Tool::Eval {
            expr: "nope".to_string(),
        },
        2,
    );
    assert_eq!(reply["ok"], json!(false));
    assert_eq!(reply["error"], "eval_failed");
    assert_eq!(reply["why"], "ReferenceError: nope is not defined");
    assert_eq!(reply["tool"], "eval");
    assert_eq!(reply["expr"], "nope");
    // A sender dropped without answering is the same refusal at once, not a hang.
    let silent = |_control: Control| {};
    let reply = answer_tool(
        &page,
        &silent,
        Tool::Eval {
            expr: "1 + 1".to_string(),
        },
        2,
    );
    assert_eq!(reply["ok"], json!(false));
    assert_eq!(reply["error"], "eval_failed");
    assert!(reply["why"].is_string());
}

#[test]
fn inspect_ops_parse_into_their_modes() {
    // A point: the hit-test stack.
    let Line::Tool(Tool::Inspect { x, y, .. }) = parse_line(r#"{"op":"inspect","x":500,"y":350}"#)
    else {
        panic!("inspect is a tool");
    };
    assert_eq!(
        inspect_mode(x, y, None, 0, false),
        Ok(InspectMode::At { x: 500.0, y: 350.0 })
    );

    // A selector, with the limit the caller named.
    let Line::Tool(Tool::Inspect {
        selector, limit, ..
    }) = parse_line(r#"{"op":"inspect","selector":"._1ATOC","limit":20}"#)
    else {
        panic!("inspect is a tool");
    };
    assert_eq!(
        inspect_mode(None, None, selector, limit, false),
        Ok(InspectMode::Selector {
            selector: "._1ATOC".to_string(),
            limit: 20,
        })
    );
    // No limit is the default, and a limit too large for a reply is cut to what fits one.
    assert_eq!(
        inspect_mode(
            None,
            None,
            Some(r##"a[href^="https"]"##.to_string()),
            0,
            false
        ),
        Ok(InspectMode::Selector {
            selector: r##"a[href^="https"]"##.to_string(),
            limit: INSPECT_DEFAULT_LIMIT,
        })
    );
    assert_eq!(
        inspect_mode(None, None, Some("div".to_string()), 1 << 20, false),
        Ok(InspectMode::Selector {
            selector: "div".to_string(),
            limit: FIND_MAX,
        })
    );

    // The overlays covering the window, and the name a reply carries for each mode.
    let Line::Tool(Tool::Inspect { overlays, .. }) =
        parse_line(r#"{"op":"inspect","overlays":true}"#)
    else {
        panic!("inspect is a tool");
    };
    assert!(overlays);
    assert_eq!(
        inspect_mode(None, None, None, 0, true),
        Ok(InspectMode::Overlays)
    );
    assert_eq!(InspectMode::At { x: 1.0, y: 2.0 }.name(), "at");
    assert_eq!(
        InspectMode::Selector {
            selector: "p".to_string(),
            limit: 1,
        }
        .name(),
        "selector"
    );
    assert_eq!(InspectMode::Overlays.name(), "overlays");

    // A point wins a selector, and a selector trims: a mode is what the request named first.
    assert_eq!(
        inspect_mode(Some(3.0), Some(4.0), Some("div".to_string()), 0, false),
        Ok(InspectMode::At { x: 3.0, y: 4.0 })
    );

    // The requests that name no mode, or a broken one, are refused at the line or at the mode.
    assert!(matches!(parse_line(r#"{"op":"inspect"}"#), Line::Tool(_)));
    assert!(matches!(
        parse_line(r#"{"op":"inspect","x":"wide","y":350}"#),
        Line::Bad(_)
    ));
    assert!(matches!(
        parse_line(r#"{"op":"inspect","selector":7}"#),
        Line::Bad(_)
    ));
    assert!(matches!(parse_line(r#"{"op":"inspector"}"#), Line::Bad(_)));
}

#[test]
fn click_at_and_console_ops_parse() {
    let Line::Tool(Tool::ClickAt { x, y }) = parse_line(r#"{"op":"click_at","x":500,"y":350}"#)
    else {
        panic!("click_at is a tool, by its own name");
    };
    assert_eq!((x, y), (500.0, 350.0));
    assert!(matches!(
        parse_line(r#"{"op":"click_at","x":500}"#),
        Line::Bad(_)
    ));
    // A point off the page is refused when it is answered, not when it is read.
    assert!(matches!(
        parse_line(r#"{"op":"click_at","x":-5,"y":10}"#),
        Line::Tool(_)
    ));

    let Line::Tool(Tool::Console { limit }) = parse_line(r#"{"op":"console","limit":50}"#) else {
        panic!("console is a tool");
    };
    assert_eq!(limit, 50);
    assert!(matches!(
        parse_line(r#"{"op":"console"}"#),
        Line::Tool(Tool::Console { limit: 0 })
    ));

    let Line::Tool(Tool::Eval { expr }) = parse_line(r#"{"op":"eval","expr":"1+1"}"#) else {
        panic!("eval is a tool");
    };
    assert_eq!(expr, "1+1");
    assert!(matches!(parse_line(r#"{"op":"eval"}"#), Line::Bad(_)));
}

#[test]
fn inspect_answers_for_each_mode_from_the_engine() {
    let page = Arc::new(Mutex::new(shop(true)));
    let (sent, received) = std::sync::mpsc::channel::<Control>();
    let engine = move |control: Control| {
        if let Control::Inspect { mode, reply } = &control {
            let _ = reply.send(Ok(json!({ "mode": mode.name(), "found": 1 })));
        }
        let _ = sent.send(control);
    };
    let modes = [
        InspectMode::At { x: 500.0, y: 350.0 },
        InspectMode::Selector {
            selector: "._1ATOC".to_string(),
            limit: 20,
        },
        InspectMode::Overlays,
    ];
    let mut asked = Vec::new();
    for mode in modes {
        let tool = match mode {
            InspectMode::At { x, y } => Tool::Inspect {
                x: Some(x),
                y: Some(y),
                selector: None,
                limit: 0,
                overlays: false,
            },
            InspectMode::Selector {
                ref selector,
                limit,
            } => Tool::Inspect {
                x: None,
                y: None,
                selector: Some(selector.clone()),
                limit,
                overlays: false,
            },
            InspectMode::Overlays => Tool::Inspect {
                x: None,
                y: None,
                selector: None,
                limit: 0,
                overlays: true,
            },
        };
        let reply = answer_tool(&page, &engine, tool, 9);
        assert_eq!(reply["ok"], json!(true));
        assert_eq!(reply["app"], "lucinanet");
        assert_eq!(reply["pid"], json!(9));
        assert_eq!(reply["tool"], "inspect");
        // The mode rides back with the result, so a caller knows which question was answered.
        assert_eq!(reply["mode"]["mode"], mode.name());
        assert_eq!(reply["result"]["found"], json!(1));
        asked.push(mode);
    }
    let mut controls = Vec::new();
    while let Ok(control) = received.try_recv() {
        controls.push(control);
    }
    for mode in asked {
        assert!(
            controls.iter().any(|control| matches!(
                control,
                Control::Inspect { mode: seen, .. } if *seen == mode
            )),
            "the engine was never asked {mode:?}"
        );
    }
    // A selector's limit travels with it; a point's coordinates arrive as the caller named them.
    assert!(controls.iter().any(|control| matches!(
        control,
        Control::Inspect {
            mode: InspectMode::Selector { limit, .. },
            ..
        } if *limit == 20
    )));
}

#[test]
fn inspect_refuses_a_mode_it_does_not_have() {
    let page = Arc::new(Mutex::new(shop(true)));
    let (sent, received) = std::sync::mpsc::channel::<Control>();
    let engine = move |control: Control| {
        let _ = sent.send(control);
    };
    let refusals = [
        // No mode at all.
        Tool::Inspect {
            x: None,
            y: None,
            selector: None,
            limit: 0,
            overlays: false,
        },
        // A point with one coordinate.
        Tool::Inspect {
            x: Some(1.0),
            y: None,
            selector: None,
            limit: 0,
            overlays: false,
        },
        // A point off the document, and one that is not a point at all.
        Tool::Inspect {
            x: Some(-3.0),
            y: Some(4.0),
            selector: None,
            limit: 0,
            overlays: false,
        },
        Tool::Inspect {
            x: Some(f32::NAN),
            y: Some(4.0),
            selector: None,
            limit: 0,
            overlays: false,
        },
        // A selector that says nothing.
        Tool::Inspect {
            x: None,
            y: None,
            selector: Some("   ".to_string()),
            limit: 0,
            overlays: false,
        },
    ];
    for tool in refusals {
        let reply = answer_tool(&page, &engine, tool, 1);
        assert_eq!(reply["ok"], json!(false));
        assert_eq!(reply["error"], "bad_request");
        assert!(reply["why"].is_string());
    }
    assert!(received.try_recv().is_err());
    // `overlays: false` names no mode either — it is the absence of the flag, not the flag.
    assert_eq!(
        answer_tool(
            &page,
            &engine,
            Tool::Inspect {
                x: None,
                y: None,
                selector: None,
                limit: 0,
                overlays: false,
            },
            1,
        )["error"],
        "bad_request"
    );
    // An engine that never answers is inspect_failed, with the mode still named.
    let silent = |_control: Control| {};
    let reply = answer_tool(
        &page,
        &silent,
        Tool::Inspect {
            x: None,
            y: None,
            selector: None,
            limit: 0,
            overlays: true,
        },
        3,
    );
    assert_eq!(reply["ok"], json!(false));
    assert_eq!(reply["error"], "inspect_failed");
    assert_eq!(reply["tool"], "inspect");
    assert_eq!(reply["mode"]["mode"], "overlays");
    assert!(reply["why"].is_string());
}

#[test]
fn click_at_asks_the_engine_and_reports_the_window() {
    let page = Arc::new(Mutex::new(shop(true)));
    let (sent, received) = std::sync::mpsc::channel::<Control>();
    let engine = {
        let page = page.clone();
        move |control: Control| {
            if let Control::ClickAt { .. } = control {
                // The click landed and the page said something back, the way a press's does.
                page.lock()
                    .unwrap()
                    .set_origin("https://shop.example".to_string());
            }
            let _ = sent.send(control);
        }
    };
    let reply = answer_tool(&page, &engine, Tool::ClickAt { x: 100.0, y: 120.0 }, 11);
    assert_eq!(reply["ok"], json!(true));
    assert_eq!(reply["app"], "lucinanet");
    assert_eq!(reply["pid"], json!(11));
    assert_eq!(reply["tool"], "click_at");
    assert_eq!(reply["clicked_at"], json!([100.0, 120.0]));
    // The window as it is after the click, in the same reply.
    assert_eq!(reply["page_summary"]["url"], "https://shop.example/cart");
    assert!(
        reply["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["name"] == json!("Pay now"))
    );
    let asked = received.iter().next().unwrap();
    assert!(matches!(
        asked,
        Control::ClickAt { x, y } if x == 100.0 && y == 120.0
    ));
    // A point on the very edge is a point: zero is not nothing here.
    assert_eq!(
        answer_tool(&page, &engine, Tool::ClickAt { x: 0.0, y: 0.0 }, 11,)["ok"],
        json!(true)
    );
}

#[test]
fn click_at_refuses_a_point_off_the_page() {
    let page = Arc::new(Mutex::new(shop(true)));
    let (sent, received) = std::sync::mpsc::channel::<Control>();
    let engine = move |control: Control| {
        let _ = sent.send(control);
    };
    for (x, y) in [
        (-1.0f32, 10.0),
        (10.0, -1.0),
        (f32::NAN, 10.0),
        (f32::INFINITY, 10.0),
    ] {
        let reply = answer_tool(&page, &engine, Tool::ClickAt { x, y }, 1);
        assert_eq!(reply["ok"], json!(false));
        assert_eq!(reply["error"], "bad_request");
        assert_eq!(reply["why"], "click_at takes non-negative x and y");
    }
    assert!(received.try_recv().is_err());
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
fn console_answers_from_the_page_alone() {
    let mut page = shop(true);
    let before = page.changes();
    page.push_console("error", "https://shop.example/app.js", "boom");
    page.push_console("log", "https://shop.example/app.js", "ready");
    assert!(page.changes() > before);
    let page = Arc::new(Mutex::new(page));
    let (sent, received) = std::sync::mpsc::channel::<Control>();
    let engine = move |control: Control| {
        let _ = sent.send(control);
    };
    let reply = answer_tool(&page, &engine, Tool::Console { limit: 0 }, 42);
    assert_eq!(reply["ok"], json!(true));
    assert_eq!(reply["app"], "lucinanet");
    assert_eq!(reply["pid"], json!(42));
    assert_eq!(reply["tool"], "console");
    assert_eq!(reply["count"], json!(2));
    let entries = reply["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["level"], "error");
    assert_eq!(entries[0]["message"], "boom");
    assert_eq!(entries[0]["url"], "https://shop.example/app.js");
    assert_eq!(entries[1]["message"], "ready");
    // The limit slices the same buffer, and no part of this asked the engine for anything.
    let reply = answer_tool(&page, &engine, Tool::Console { limit: 1 }, 42);
    assert_eq!(reply["entries"].as_array().unwrap().len(), 1);
    assert_eq!(reply["entries"][0]["message"], "ready");
    assert!(received.try_recv().is_err());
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

    // A click at a point, with the window after it inline, and a point that is refused.
    let reply = ask(json!({ "op": "click_at", "x": 40, "y": 100 }));
    assert_eq!(reply["ok"], json!(true));
    assert_eq!(reply["tool"], "click_at");
    assert_eq!(reply["clicked_at"], json!([40.0, 100.0]));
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
        Control::ClickAt { x, y } if *x == 40.0 && *y == 100.0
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

#[test]
fn socket_answers_the_new_tools() {
    let scratch = Scratch::new("socket-tools");
    let path = scratch.0.join("ax.sock");
    let mut page = shop(true);
    page.set_vpn("Lubmi / NL-1");
    page.push_error("boom".to_string());
    let page = Arc::new(Mutex::new(page));
    let (sent, received) = std::sync::mpsc::channel::<Control>();
    let engine = {
        let page = page.clone();
        move |control: Control| {
            let mut guard = page.lock().unwrap();
            // Any control the engine answers leaves the page loaded and marked changed, so the
            // socket's wait settles instead of waiting out its budget.
            guard.set_loading(false);
            guard.set_origin("https://shop.example".to_string());
            if let Control::Screenshot { reply, .. } = &control {
                let _ = reply.send(Ok(ScreenshotInfo {
                    width: 640,
                    height: 480,
                    bytes: 999,
                }));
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
        lucina_ax::proto::request(&path, &request, Duration::from_secs(20))
            .unwrap_or_else(|why| panic!("{request} got no answer: {why}"))
    };

    // back/forward/reload, with the pruned page riding along.
    let reply = ask(json!({"op": "back", "wait_for": "load", "timeout_ms": 3000}));
    assert_eq!(reply["ok"], json!(true));
    assert_eq!(reply["tool"], "history");
    assert_eq!(reply["history"]["action"], "back");
    assert_eq!(reply["history"]["met"], json!(true));
    assert!(
        reply["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["name"] == json!("Pay now"))
    );
    assert_eq!(
        ask(json!({"op": "history", "action": "reload"}))["history"]["action"],
        "reload"
    );

    // A press, allowed and refused.
    let reply = ask(json!({"op": "press", "key": "Tab"}));
    assert_eq!(reply["tool"], "press");
    assert_eq!(reply["pressed"], "Tab");
    assert_eq!(
        ask(json!({"op": "press", "key": "F13"}))["error"],
        "bad_request"
    );

    // A screenshot the engine answered, and a path that is not a picture.
    let reply = ask(json!({"op": "screenshot", "path": "/var/shots/shot.png"}));
    assert_eq!(reply["ok"], json!(true));
    assert_eq!(reply["width"], json!(640));
    assert_eq!(reply["bytes"], json!(999));
    assert_eq!(
        ask(json!({"op": "screenshot", "path": "/var/shots/shot.txt"}))["error"],
        "bad_request"
    );

    // Status, with the mirrored vpn and the one error, asked of the page alone.
    let reply = ask(json!({"op": "status"}));
    assert_eq!(reply["ok"], json!(true));
    assert_eq!(reply["vpn"], "Lubmi / NL-1");
    assert_eq!(reply["url"], "https://shop.example/cart");
    assert_eq!(reply["recent_errors"].as_array().unwrap().len(), 1);

    // What the engine was asked, and what the refusals were not.
    let mut controls = Vec::new();
    while let Ok(control) = received.try_recv() {
        controls.push(control);
    }
    assert!(controls.iter().any(|control| matches!(
        control,
        Control::History {
            action: HistoryAction::Back
        }
    )));
    assert!(controls.iter().any(|control| matches!(
        control,
        Control::History {
            action: HistoryAction::Reload
        }
    )));
    assert!(controls.iter().any(|control| matches!(
        control,
        Control::Press { key } if key == "Tab"
    )));
    assert!(controls.iter().any(|control| matches!(
        control,
        Control::Screenshot { path, .. } if path == "/var/shots/shot.png"
    )));
    assert!(
        !controls.iter().any(|control| matches!(
            control,
            Control::Screenshot { path, .. } if path == "/var/shots/shot.txt"
        )),
        "a path that is not a png never reaches the engine"
    );
}
