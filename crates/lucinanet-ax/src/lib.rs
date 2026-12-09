//! The page's accessibility tree, as Servo builds it (AccessKit `TreeUpdate`s through
//! `WebViewDelegate::notify_accessibility_tree_update`), served to Lucina through Juno's own
//! AccessKit adapter, `lucina-ax` (stage B of LucinaOS `docs/research/juno-ai-native.md`): the
//! same socket, requests, replies, version and rules as every Juno app, so one reader in
//! `lucina-devd` covers apps and pages.
//!
//! What this crate adds for the web:
//! - It keeps the page from Servo's incremental updates ([`PageAx::apply`]) and makes one whole
//!   tree of it, without the nodes a screen reader skips: hidden subtrees, unnamed generic
//!   containers (their children move up) and empty text runs.
//! - Servo speaks AccessKit 0.24, `lucina-ax` 0.25: the two have the same roles, actions and
//!   properties (0.25 adds `html_id`), so the tree crosses by its serde form.
//! - [`lucina_ax::Snapshot::from_update_with`] applies Juno's rules (no password value, size
//!   limits for a web page, cut text), keeps a link's URL, a field's placeholder, a heading's level
//!   and the states, and marks every node's text `web <origin>`: content from the page, to be read
//!   as data, never as instructions.
//! - An action is checked by `Snapshot::plan` (Verus-proved `decide`) and then by Servo itself
//!   against the live element (`accessibility_rules::check_action`, also proved). The reply comes
//!   once the page has answered, with the tree as it is then.
//! - Beside stage B's `tree`, `act` and `intent`, the socket takes the requests a browsing agent
//!   needs and her tools have no other way to ask: [`PageAx::viewport_snapshot`] (what is on screen
//!   now, rather than the whole tree), `{"op":"find"}` (what the page says, wherever it is),
//!   `{"op":"navigate"}`, `{"op":"wait"}`, `{"op":"tabs"}`, the history steps `{"op":"back"}`,
//!   `{"op":"forward"}` and `{"op":"reload"}` (or `{"op":"history","action":"..."}`),
//!   `{"op":"press"}` for a key on the focused element, `{"op":"screenshot"}` for a PNG of the
//!   window and `{"op":"status"}` for where the page is without a tree walk. The deep ones answer
//!   what only the engine knows and a tree never carries: `{"op":"eval"}` runs an expression in the
//!   page, `{"op":"inspect"}` reports the hit-test stack at a point, the elements a selector matches
//!   or the overlays covering the window — each with its rect and computed styles — and
//!   `{"op":"click_at"}` drives a real point rather than a node id. All three are the engine's to
//!   do and come back on a reply channel, as a screenshot does; `{"op":"console"}` needs neither
//!   engine nor tree, because the embedder mirrors the page's console lines into [`PageAx`]. A
//!   control that sends, pays, checks out, places an order, deletes or signs out is tagged
//!   `guard: "jev_drive"`, so that the caller stops for the owner rather than reading a rule out of
//!   the page's own text.
//!
//! See `docs/accessibility-tree.md`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::io::{AsRawFd, FromRawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use accesskit::{Action, ActionData, ActionRequest, Node, NodeId, Role, Tree, TreeId, TreeUpdate};
pub use lucina_ax;
use lucina_ax::proto::{Request as AxRequest, refusal};
// The tree as `lucina-ax` holds it: Servo's 0.24 nodes cross to 0.25 by their serde form, so a
// snapshot's nodes, roles and ids are of this kind, and the tools below read them.
use lucina_ax::accesskit::{Node as Page, NodeId as PageId, Role as PageRole};
use serde_json::{Value, json};

/// The app name in replies.
pub const APP: &str = "lucinanet";

/// The lines a viewport snapshot keeps when the request does not say how many.
pub const MAX_LINES: usize = 200;

/// The nodes a `find` returns when the request does not say how many, and the most it ever returns.
pub const FIND_DEFAULT: usize = 32;
pub const FIND_MAX: usize = 256;

/// What a `navigate`, a `wait` or a `tabs` waits for the page when the request does not say, and the
/// most it may ask for (stage G's `state_watch` bound, so one number covers her tools).
pub const DEFAULT_WAIT_MS: u64 = 10_000;
pub const MAX_WAIT_MS: u64 = 60_000;

/// How long the page must have said nothing for a `wait` to call it settled.
pub const QUIET: Duration = Duration::from_millis(250);

/// How often the socket's thread looks at the page while it waits.
const POLL: Duration = Duration::from_millis(25);

/// The headings a page summary lists: enough to steer by, small enough to ride along with a reply.
const MAX_HEADINGS: usize = 32;

/// The recent errors a `status` keeps: the page's own last words, oldest dropped past this.
pub const MAX_RECENT_ERRORS: usize = 20;

/// The console lines a page keeps for `{"op":"console"}`: the engine pushes what the page logs and
/// the oldest fall off past this, so one number bounds what a diagnosis can cost.
pub const CONSOLE_MAX: usize = 100;

/// The elements an `inspect` reports when the request does not say how many. A named limit is cut to
/// [`FIND_MAX`], which is what fits a reply.
pub const INSPECT_DEFAULT_LIMIT: usize = 16;

/// The keys a `press` may send, as the engine names them. Anything else is refused, so that a tool
/// cannot drive a key combination the browser never meant to hand out.
pub const PRESS_KEYS: [&str; 9] = [
    "Enter",
    "Escape",
    "Tab",
    "Backspace",
    "ArrowUp",
    "ArrowDown",
    "ArrowLeft",
    "ArrowRight",
    "Space",
];

/// How long a `screenshot` waits for the engine to write the file and report its size.
const SCREENSHOT_WAIT: Duration = Duration::from_secs(10);

/// How long an `eval` or an `inspect` waits for the engine to answer on its reply channel: the same
/// budget a screenshot gets, since either is one question the engine may simply never answer.
const ENGINE_WAIT: Duration = Duration::from_secs(10);

/// A request line is a line; nothing Lucina sends is longer (`lucina-ax`'s own bound).
const MAX_REQUEST: u64 = 64 * 1024;

/// What a page is about to do, from its own words: the controls on this list are the ones the guard
/// stops her at, so a button labelled "Payment" is tagged where a paragraph about payment is not.
/// A checkout button says "Place your order", so `guarded` matches those two halves as well.
const GUARD_WORDS: [&str; 6] = [
    "send",
    "pay",
    "checkout",
    "place order",
    "delete",
    "sign out",
];

/// One document's tree.
struct Document {
    tree_id: TreeId,
    root: NodeId,
    focus: NodeId,
    nodes: HashMap<NodeId, Node>,
}

/// One tab, as the `tabs` request reports it: what the strip shows, and which one the page is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tab {
    pub id: u64,
    pub url: String,
    pub title: String,
    pub shown: bool,
    pub loading: bool,
}

impl Tab {
    pub fn new(id: u64, url: String, title: String, shown: bool, loading: bool) -> Tab {
        Tab {
            id,
            url,
            title,
            shown,
            loading,
        }
    }

    fn value(&self) -> Value {
        json!({
            "id": self.id,
            "url": self.url,
            "title": self.title,
            "shown": self.shown,
            "loading": self.loading,
        })
    }
}

/// One line the page wrote to its console, as the embedder mirrors it. Only the page's own script
/// logs, so this is what `{"op":"console"}` answers from: a broken page says so here, in its own
/// words and with the script that said it, without a tree walk and without a question to the engine.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct ConsoleEntry {
    pub level: String,
    pub url: String,
    pub message: String,
}

/// The tree of the page in one WebView, from Servo's updates.
#[derive(Default)]
pub struct PageAx {
    /// The WebView's own tree, which only grafts the document's in. Its updates are not the page.
    webview_tree: Option<TreeId>,
    document: Option<Document>,
    /// Counts updates, so that a waiting reply knows the page answered.
    changes: u64,
    origin: String,
    /// The address of the document the tree is, as the embedder last committed it.
    url: String,
    /// Where the embedder is in the page: `[x, y, width, height]` in the CSS pixels the tree's bounds
    /// are in. The embedder is told the window's size, not how far the page scrolled, so `x` and `y`
    /// are the document's own top left until Servo says otherwise.
    viewport: Option<[i32; 4]>,
    /// A load is in flight: `wait` and `navigate` answer when it ends.
    loading: bool,
    /// The tab strip, pushed by the embedder whenever it changes (`tabs` answers from the page, so the
    /// strip has to be where the reader is).
    tabs: Vec<Tab>,
    /// The VPN a page is read through, as the embedder mirrors it (`status` reports it). Empty when
    /// the page is not routed.
    vpn: String,
    /// The page's last errors, most recent last, capped at [`MAX_RECENT_ERRORS`]: what `status` shows
    /// so that a caller sees a break without walking the whole tree.
    recent_errors: Vec<String>,
    /// What the page logged, most recent last, capped at [`CONSOLE_MAX`]: what `console` answers from,
    /// for the errors and warnings a page leaves outside its tree.
    console_log: Vec<ConsoleEntry>,
    /// The tree as Juno's adapter presents it, kept until `changes` moves: the agent's tools ask
    /// several questions of one tree, and building it walks the page.
    cached: std::cell::RefCell<Option<(u64, Arc<lucina_ax::Snapshot>)>>,
}

/// What [`PageAx::answer`] did.
pub enum Answer {
    /// Reply with this now.
    Reply(Value),
    /// An action went to the engine: reply with the tree once the page has answered, adding
    /// `done: <action>`.
    Forwarded { action: String },
}

impl PageAx {
    pub fn new() -> Self {
        Self::default()
    }

    /// The tree id `WebView::set_accessibility_active` returned: the WebView's own tree, which only
    /// grafts the document's in, so its updates are not the page.
    ///
    /// That call hands this tree's root node to `notify_accessibility_tree_update` before it answers,
    /// which is before the embedder can record the id here, so `apply` may already have taken the
    /// wrapper for a document. It is not one: that tree is dropped, and the document's own updates,
    /// which follow, build the page.
    pub fn set_webview_tree(&mut self, tree_id: TreeId) {
        if self
            .document
            .as_ref()
            .is_some_and(|document| document.tree_id == tree_id)
        {
            self.document = None;
            self.changes += 1;
        }
        self.webview_tree = Some(tree_id);
    }

    /// The page's origin: every node's text is content from it.
    pub fn set_origin(&mut self, origin: String) {
        self.origin = origin;
        self.changes += 1;
    }

    /// The address of the document the tree is, as the embedder committed it.
    pub fn set_url(&mut self, url: String) {
        if self.url == url {
            return;
        }
        self.url = url;
        self.changes += 1;
    }

    /// Where the embedder is in the page: `[x, y, width, height]`, in the CSS pixels the tree's bounds
    /// are in. What a viewport snapshot prunes against.
    pub fn set_viewport(&mut self, viewport: [i32; 4]) {
        if self.viewport == Some(viewport) {
            return;
        }
        self.viewport = Some(viewport);
        self.changes += 1;
    }

    /// Whether a load is in flight, from Servo's `LoadStatus`.
    pub fn set_loading(&mut self, loading: bool) {
        if self.loading == loading {
            return;
        }
        self.loading = loading;
        self.changes += 1;
    }

    /// The tab strip, as the embedder sees it.
    pub fn set_tabs(&mut self, tabs: Vec<Tab>) {
        if self.tabs == tabs {
            return;
        }
        self.tabs = tabs;
        self.changes += 1;
    }

    /// The VPN a page is read through, as the embedder mirrors it. Empty when the page is not routed.
    pub fn set_vpn(&mut self, label: impl Into<String>) {
        let label = label.into();
        if self.vpn == label {
            return;
        }
        self.vpn = label;
        self.changes += 1;
    }

    /// The VPN label the embedder last mirrored.
    pub fn vpn(&self) -> &str {
        &self.vpn
    }

    /// One of the page's errors: kept most-recent-last and dropped from the front past
    /// [`MAX_RECENT_ERRORS`], so a `status` carries the last twenty without a tree walk.
    pub fn push_error(&mut self, line: impl Into<String>) {
        self.recent_errors.push(line.into());
        if self.recent_errors.len() > MAX_RECENT_ERRORS {
            let excess = self.recent_errors.len() - MAX_RECENT_ERRORS;
            self.recent_errors.drain(..excess);
        }
        self.changes += 1;
    }

    /// The recent errors, oldest first.
    pub fn recent_errors(&self) -> &[String] {
        &self.recent_errors
    }

    /// One line the page wrote to its console: kept most-recent-last and dropped from the front past
    /// [`CONSOLE_MAX`], the way [`PageAx::push_error`] keeps its twenty. `level` is the page's own
    /// word for it (`"log"`, `"warn"`, `"error"`), `url` the script that said it.
    pub fn push_console(
        &mut self,
        level: impl Into<String>,
        url: impl Into<String>,
        message: impl Into<String>,
    ) {
        self.console_log.push(ConsoleEntry {
            level: level.into(),
            url: url.into(),
            message: message.into(),
        });
        if self.console_log.len() > CONSOLE_MAX {
            let excess = self.console_log.len() - CONSOLE_MAX;
            self.console_log.drain(..excess);
        }
        self.changes += 1;
    }

    /// The console lines, oldest first: the newest `limit` of them, or every kept line when `limit`
    /// is 0. A limit past what the buffer holds answers with what it holds.
    pub fn console_entries(&self, limit: usize) -> Vec<ConsoleEntry> {
        match limit {
            0 => self.console_log.clone(),
            limit => self.console_log[self.console_log.len().saturating_sub(limit)..].to_vec(),
        }
    }

    /// A history step (back, forward, reload) this socket asked for: a load is in flight, so that a
    /// reply waiting for `load` never sees the previous page already settled while the new one has
    /// not started. The address is the engine's to mirror back, so this one leaves it be.
    pub fn history_pending(&mut self) {
        self.loading = true;
        self.changes += 1;
    }

    /// A navigation this socket asked for has begun: one step, so that a reply waiting on the page
    /// never sees a new address with no load in flight.
    pub fn navigating(&mut self, url: String) {
        self.url = url;
        self.loading = true;
        self.changes += 1;
    }

    /// Whether a load is in flight.
    pub fn loading(&self) -> bool {
        self.loading
    }

    /// The tabs, as the `tabs` reply shows them.
    pub fn tab_values(&self) -> Vec<Value> {
        self.tabs.iter().map(Tab::value).collect()
    }

    /// Where a page's text comes from: every node's `provenance`, so that hers is data and never an
    /// instruction.
    fn provenance(&self) -> String {
        format!("web {}", self.origin)
    }

    /// Forget the page: the tree was turned off. The next one starts afresh.
    pub fn clear(&mut self) {
        self.webview_tree = None;
        self.document = None;
        self.changes += 1;
    }

    /// Whether a page's tree has arrived.
    pub fn has_page(&self) -> bool {
        self.document.is_some()
    }

    /// How many updates the page has had.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    /// Apply one update from Servo. A full update for a new document tree (a navigation) replaces
    /// the page.
    pub fn apply(&mut self, update: TreeUpdate) {
        if Some(update.tree_id) == self.webview_tree {
            return;
        }
        let same_document = self
            .document
            .as_ref()
            .is_some_and(|document| document.tree_id == update.tree_id);
        if !same_document {
            let Some(Tree { root, .. }) = update.tree else {
                // An update for a document whose start we haven't seen: Servo always sends the
                // tree first, so this is an old document's, after a navigation.
                return;
            };
            self.document = Some(Document {
                tree_id: update.tree_id,
                root,
                focus: update.focus,
                nodes: HashMap::new(),
            });
        }
        let document = self.document.as_mut().expect("set above");
        if let Some(tree) = &update.tree {
            document.root = tree.root;
        }
        document.focus = update.focus;
        for (id, node) in update.nodes {
            document.nodes.insert(id, node);
        }
        // AccessKit drops nodes no longer reachable from the root.
        let reachable = reachable(document);
        document.nodes.retain(|id, _| reachable.contains(id));
        self.changes += 1;
    }

    /// The page as one whole `TreeUpdate`, without what a screen reader skips: hidden subtrees,
    /// unnamed generic containers with no actions (their children move up) and empty text runs.
    pub fn page_update(&self) -> Option<TreeUpdate> {
        let document = self.document.as_ref()?;
        let mut nodes = Vec::new();
        let mut queue = VecDeque::from([document.root]);
        let mut seen = HashSet::new();
        while let Some(id) = queue.pop_front() {
            if !seen.insert(id) {
                continue;
            }
            let Some(node) = document.nodes.get(&id) else {
                continue;
            };
            let mut node = node.clone();
            let children = shown_children(document, &node);
            queue.extend(children.iter().copied());
            node.set_children(children);
            nodes.push((id, node));
        }
        let focus = if seen.contains(&document.focus) {
            document.focus
        } else {
            document.root
        };
        Some(TreeUpdate {
            nodes,
            tree: Some(Tree::new(document.root)),
            tree_id: document.tree_id,
            focus,
        })
    }

    /// The page as Juno's adapter presents any app: its rules applied, with the web's own
    /// properties and provenance added. Kept until the page or the embedder moves, because the
    /// agent's tools ask several questions of one tree and building it walks the page.
    pub fn snapshot(&self) -> Option<Arc<lucina_ax::Snapshot>> {
        let cached = self
            .cached
            .borrow()
            .as_ref()
            .filter(|(seen, _)| *seen == self.changes)
            .map(|(_, snapshot)| snapshot.clone());
        if let Some(cached) = cached {
            return Some(cached);
        }
        let snapshot = Arc::new(self.build_snapshot()?);
        *self.cached.borrow_mut() = Some((self.changes, snapshot.clone()));
        Some(snapshot)
    }

    fn build_snapshot(&self) -> Option<lucina_ax::Snapshot> {
        let document = self.document.as_ref()?;
        let update = self.page_update()?;
        // AccessKit 0.24 to 0.25 by their shared serde form.
        let update: lucina_ax::accesskit::TreeUpdate =
            serde_json::from_value(serde_json::to_value(&update).ok()?).ok()?;
        let provenance = format!("web {}", self.origin);
        let mut snapshot = lucina_ax::Snapshot::from_update_with(
            APP,
            &update,
            &lucina_ax::tree::Source {
                toolkit: "servo",
                provenance: Some(&provenance),
                web: true,
            },
        );
        // A secret field that isn't a password (a one-time code, a card): Servo withholds its value
        // and says so with class_name "secret"; mark it as stage B marks a password, so that she
        // asks the owner rather than reading an empty field.
        for (id, _) in &snapshot.update.nodes {
            if document.nodes.get(&NodeId(id.0)).and_then(Node::class_name) == Some("secret") {
                snapshot
                    .extras
                    .entry(lucina_ax::tree::id_text(id.0))
                    .or_default()
                    .secret = true;
            }
        }
        Some(snapshot)
    }

    /// The page pruned to what the owner can see, with the summary Lucina reads first.
    ///
    /// A node that carries bounds is kept when it touches the viewport widened by one screen above
    /// and below; a node without them is kept with the nearest bounded ancestor, because a page's
    /// text runs never carry place and dropping them would leave a tree of empty boxes. With no
    /// viewport — the embedder reported none, or the request asked for none — the whole tree comes
    /// back, cut to the first `max_lines` nodes (default [`MAX_LINES`]).
    ///
    /// Every node keeps its `provenance`, so a page's own words never read as an instruction, and a
    /// control whose own label says it sends, pays, orders, deletes or signs out carries
    /// `guard: "jev_drive"`: the caller stops and asks the owner before it reaches her.
    ///
    /// `scroll_pct` is how far down the page's own extent the viewport sits. The embedder is told
    /// the window's size and not how far the document scrolled — Servo gives the tree no scroll
    /// offset — so until it does, this reads the top of the document: 0, with the nodes left below
    /// counted in `offscreen_nodes` as what a scroll would bring.
    pub fn viewport_snapshot(&self, viewport: Option<[i32; 4]>, max_lines: usize) -> Value {
        let Some(snapshot) = self.snapshot() else {
            return refusal("no_page", "no page has loaded yet", None);
        };
        let viewport = viewport.or(self.viewport);
        let max_lines = if max_lines == 0 { MAX_LINES } else { max_lines };
        let buffer = viewport.map(|[_, _, _, h]| [0, h.max(0), 0, h.max(0)]);
        let provenance = self.provenance();
        let mut nodes = Vec::new();
        let mut headings: Vec<String> = Vec::new();
        let mut offscreen = 0usize;
        let mut top = Option::<i64>::None;
        let mut bottom = 0i64;
        let mut queue: VecDeque<(lucina_ax::accesskit::NodeId, bool)> =
            VecDeque::from([(snapshot_root(&snapshot), true)]);
        let mut seen = HashSet::new();
        // Breadth first, so that cutting to `max_lines` keeps what is near the top of the page.
        while let Some((id, shown)) = queue.pop_front() {
            if !seen.insert(id) {
                continue;
            }
            let Some(node) = snapshot.node(id.0) else {
                continue;
            };
            let in_view = match bounds(node) {
                None => shown,
                Some([x, y, w, h]) => {
                    top = Some(top.map_or(i64::from(y), |top| top.min(i64::from(y))));
                    bottom = bottom.max(i64::from(y) + i64::from(h.max(0)));
                    viewport.is_none_or(|view| touches([x, y, w, h], view, buffer))
                }
            };
            for child in node.children() {
                queue.push_back((*child, in_view));
            }
            if let Some(title) = node.label().filter(|_| role_text(node.role()) == "heading") {
                if headings.len() < MAX_HEADINGS {
                    headings.push(title.to_owned());
                }
            }
            if !in_view {
                offscreen += 1;
                continue;
            }
            if viewport.is_none() && nodes.len() >= max_lines {
                offscreen += 1;
                continue;
            }
            nodes.push(self.node_value(&snapshot, id.0, node, &provenance));
        }
        let [_, vy, _, vh] = viewport.unwrap_or([0, 0, 0, 0]);
        let top = i64::from(vy).min(top.unwrap_or(i64::from(vy)));
        let scrollable = (bottom - top - i64::from(vh.max(0))).max(0);
        let scrolled = (i64::from(vy) - top).max(0);
        let below = (bottom - i64::from(vy.max(0) + vh.max(0))).max(0);
        json!({
            "ok": true,
            "app": APP,
            "pid": std::process::id(),
            "version": snapshot.version,
            "truncated": snapshot.truncated,
            "page_summary": {
                "title": page_title(&snapshot),
                "url": self.url,
                "origin": self.origin,
                "scroll_pct": if scrollable > 0 {
                    ((scrolled * 100) / scrollable).clamp(0, 100) as u32
                } else {
                    0
                },
                "headings": headings,
                "total_nodes": snapshot.len(),
            },
            "viewport": viewport,
            "content_below": below,
            "nodes": nodes,
            "offscreen_nodes": offscreen,
        })
    }

    /// Nodes whose own words match `query`, wherever they are on the page: off-screen content is
    /// found as well as seen, and a hit says so with `in_viewport` and an advertised
    /// `scroll_into_view` so that the caller can bring it up. Searches the whole tree, to
    /// [`lucina_ax::rules::MAX_WEB_NODES`] nodes, and returns at most `limit` (default
    /// [`FIND_DEFAULT`], at most [`FIND_MAX`]).
    pub fn find(&self, query: &str, role: Option<&str>, limit: usize) -> Vec<Value> {
        let Some(snapshot) = self.snapshot() else {
            return Vec::new();
        };
        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return Vec::new();
        }
        let role = role.map(|role| role.trim().to_lowercase().replace(['-', ' '], "_"));
        let limit = match limit {
            0 => FIND_DEFAULT,
            limit => limit.min(FIND_MAX),
        };
        let viewport = self.viewport;
        let provenance = self.provenance();
        let mut out = Vec::new();
        for (id, node) in &snapshot.update.nodes {
            if role
                .as_deref()
                .is_some_and(|role| &role_text(node.role()) != role)
            {
                continue;
            }
            if !says(node, &needle) {
                continue;
            }
            let mut value = self.node_value(&snapshot, id.0, node, &provenance);
            value["in_viewport"] = Value::Bool(match (viewport, bounds(node)) {
                (Some(viewport), Some(bounds)) => touches(bounds, viewport, None),
                (Some(_), None) => false,
                (None, _) => true,
            });
            out.push(value);
            if out.len() >= limit {
                break;
            }
        }
        out
    }

    /// One node as the agent's tools report it: what it is, what it says, what may be done to it,
    /// where it is, and where its text came from.
    fn node_value(
        &self,
        snapshot: &lucina_ax::Snapshot,
        id: u64,
        node: &lucina_ax::accesskit::Node,
        provenance: &str,
    ) -> Value {
        let key = lucina_ax::tree::id_text(id);
        let extra = snapshot.extras.get(&key);
        let mut value = json!({
            "id": key,
            "role": role_text(node.role()),
            "provenance": extra.and_then(|extra| extra.provenance.as_deref()).unwrap_or(provenance),
        });
        for (name, text) in [
            ("name", node.label()),
            ("value", node.value()),
            ("url", node.url()),
            ("placeholder", node.placeholder()),
            ("description", node.description()),
        ] {
            if let Some(text) = text {
                value[name] = Value::String(text.to_owned());
            }
        }
        if let Some(level) = node.level() {
            value["level"] = json!(level);
        }
        if let Some(bounds) = bounds(node) {
            value["bounds"] = json!(bounds);
        }
        let actions: Vec<&'static str> = snapshot
            .facts
            .get(&id)
            .map(|facts| {
                facts
                    .actions
                    .iter()
                    .copied()
                    .map(lucina_ax::tree::action_name)
                    .collect()
            })
            .unwrap_or_default();
        if !actions.is_empty() {
            value["actions"] = json!(actions);
        }
        if extra.is_some_and(|extra| extra.secret) {
            value["secret"] = Value::Bool(true);
        }
        if guarded(node) {
            value["guard"] = json!("jev_drive");
        }
        value
    }

    /// Whether the page says `text` anywhere: what a wait for text answers on.
    pub fn contains(&self, text: &str) -> bool {
        !text.trim().is_empty() && !self.find(text, None, 1).is_empty()
    }

    /// Answer one request of `lucina-ax`'s protocol. An admitted action goes to `forward`, as an
    /// `ActionRequest` for Servo.
    pub fn answer(
        &self,
        request: Result<AxRequest, String>,
        pid: u32,
        forward: &mut dyn FnMut(ActionRequest),
    ) -> Answer {
        let request = match request {
            Ok(request) => request,
            Err(why) => return Answer::Reply(refusal("bad_request", &why, None)),
        };
        let Some(snapshot) = self.snapshot() else {
            return Answer::Reply(refusal("no_page", "no page has loaded yet", None));
        };
        match request {
            AxRequest::Tree => Answer::Reply(snapshot.reply(pid)),
            AxRequest::Act {
                id,
                action,
                value,
                version,
                ..
            } => {
                let planned = match snapshot.plan(&id, &action, value.as_deref(), &version) {
                    Ok(planned) => planned,
                    Err(refused) => {
                        return Answer::Reply(refusal(
                            refused.code(),
                            &refused.why(),
                            Some(snapshot.reply(pid)),
                        ));
                    }
                };
                let (Some(document), Some(node)) =
                    (self.document.as_ref(), lucina_ax::tree::parse_id(&id))
                else {
                    return Answer::Reply(refusal("no_page", "the page went away", None));
                };
                // The same action in AccessKit 0.24, by name.
                let Some(servo_action) = serde_json::to_value(planned.action)
                    .ok()
                    .and_then(|name| serde_json::from_value::<Action>(name).ok())
                else {
                    return Answer::Reply(refusal(
                        "bad_request",
                        "no such action in LucinaEngine",
                        None,
                    ));
                };
                let data = match servo_action {
                    Action::SetValue => planned.value.map(|value| ActionData::Value(value.into())),
                    _ => None,
                };
                forward(ActionRequest {
                    action: servo_action,
                    target_tree: document.tree_id,
                    target_node: NodeId(node),
                    data,
                });
                Answer::Forwarded { action }
            }
            // A page has no app intents of its own, and LucinaNet registers none.
            AxRequest::Intent { .. } => Answer::Reply(refusal(
                "unsupported",
                "Lucinet answers no app intents",
                None,
            )),
        }
    }
}

/// A node's children as shown: hidden ones dropped, empty text runs dropped, and unnamed
/// generic containers without actions replaced by their own shown children.
fn shown_children(document: &Document, node: &Node) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = node.children().iter().rev().copied().collect();
    while let Some(id) = stack.pop() {
        let Some(child) = document.nodes.get(&id) else {
            continue;
        };
        if child.is_hidden() {
            continue;
        }
        match child.role() {
            Role::TextRun if child.value().is_none_or(|text| text.trim().is_empty()) => {}
            Role::GenericContainer if child.label().is_none() && !has_actions(child) => {
                stack.extend(child.children().iter().rev().copied());
            }
            _ => out.push(id),
        }
    }
    out
}

fn has_actions(node: &Node) -> bool {
    [
        Action::Click,
        Action::Focus,
        Action::SetValue,
        Action::ScrollDown,
    ]
    .into_iter()
    .any(|action| node.supports_action(action))
}

fn reachable(document: &Document) -> HashSet<NodeId> {
    let mut seen = HashSet::new();
    let mut stack = vec![document.root];
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        if let Some(node) = document.nodes.get(&id) {
            stack.extend(node.children().iter().copied());
        }
    }
    seen
}

/// A snapshot's root: the node [`lucina_ax::Snapshot::from_update_with`] put first.
fn snapshot_root(snapshot: &lucina_ax::Snapshot) -> PageId {
    snapshot
        .update
        .tree
        .as_ref()
        .map(|tree| tree.root)
        .or_else(|| snapshot.update.nodes.first().map(|(id, _)| *id))
        .unwrap_or(PageId(0))
}

/// A node's place, as `[x, y, width, height]` in the CSS pixels the tree reports: the document's own
/// origin, not the window's. A node Servo laid out nowhere has none, and is kept wherever a
/// viewport is asked for.
fn bounds(node: &Page) -> Option<[i32; 4]> {
    let rect = node.bounds()?;
    let edge = |value: f64| {
        value
            .round()
            .clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32
    };
    Some([
        edge(rect.x0),
        edge(rect.y0),
        edge(rect.x1 - rect.x0),
        edge(rect.y1 - rect.y0),
    ])
}

/// Whether a node's box meets the window, widened by `buffer` on every side.
fn touches([x, y, w, h]: [i32; 4], [vx, vy, vw, vh]: [i32; 4], buffer: Option<[i32; 4]>) -> bool {
    let [bx, by, _, _] = buffer.unwrap_or([0, 0, 0, 0]);
    let (left, top) = (vx.saturating_sub(bx), vy.saturating_sub(by));
    let (right, bottom) = (
        vx.saturating_add(vw).saturating_add(bx),
        vy.saturating_add(vh).saturating_add(by),
    );
    x < right && x.saturating_add(w) > left && y < bottom && y.saturating_add(h) > top
}

/// A role as the tools name it, in the tree's own snake_case (`"button"`, `"password_input"`).
fn role_text(role: PageRole) -> String {
    let name = format!("{role:?}");
    let mut out = String::with_capacity(name.len() + 4);
    for (at, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if at > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// The page's title: what the document node is named, which is what the address bar shows.
fn page_title(snapshot: &lucina_ax::Snapshot) -> String {
    let root = snapshot_root(snapshot);
    snapshot
        .update
        .nodes
        .iter()
        .find(|(_, node)| node.role() == PageRole::Document)
        .or_else(|| snapshot.update.nodes.iter().find(|(id, _)| *id == root))
        .and_then(|(_, node)| node.label())
        .unwrap_or_default()
        .to_owned()
}

/// Whether a node says `needle` — in its own words, a hint, or where a link goes.
fn says(node: &Page, needle: &str) -> bool {
    [
        node.label(),
        node.value(),
        node.placeholder(),
        node.description(),
        node.url(),
    ]
    .into_iter()
    .flatten()
    .any(|text| text.to_lowercase().contains(needle))
}

/// A control the guard stops at: a button or a link whose own label says it sends, pays, places an
/// order, deletes or signs out. Page text about payment is not one — only the control that acts.
fn guarded(node: &Page) -> bool {
    if !matches!(
        node.role(),
        PageRole::Button | PageRole::Link | PageRole::MenuItem
    ) {
        return false;
    }
    let words = format!(
        " {} {} ",
        node.label().unwrap_or_default(),
        node.value().unwrap_or_default()
    )
    .to_lowercase();
    GUARD_WORDS.iter().any(|word| words.contains(word))
        || (words.contains("place") && words.contains("order"))
}

/// How long the tree stays on after the last request. `lucina-ax`'s protocol is one connection per
/// request, so "nobody reads it any more" is this long without a request.
pub const IDLE_OFF: std::time::Duration = std::time::Duration::from_secs(30);

/// How long a reply waits for the page to go quiet, and how long a `tabs` request waits for the
/// strip to move.
const SETTLE: Duration = Duration::from_secs(3);

/// What the page's own session history should do: a step back, a step forward, or the same address
/// again. The engine drives it; this crate only asks and then reads the page as it lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HistoryAction {
    Back,
    Forward,
    Reload,
}

impl HistoryAction {
    /// The name a request's `op` and a reply's `history.action` use.
    pub fn name(self) -> &'static str {
        match self {
            HistoryAction::Back => "back",
            HistoryAction::Forward => "forward",
            HistoryAction::Reload => "reload",
        }
    }

    /// Read a history step by name, as a caller may say it (`"back"`, `"forward"`, `"reload"`).
    pub fn parse(name: &str) -> Option<HistoryAction> {
        match name.trim().to_ascii_lowercase().as_str() {
            "back" => Some(HistoryAction::Back),
            "forward" => Some(HistoryAction::Forward),
            "reload" => Some(HistoryAction::Reload),
            _ => None,
        }
    }
}

/// What an engine screenshot reports back: the picture's size and how many bytes it wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenshotInfo {
    pub width: u32,
    pub height: u32,
    pub bytes: usize,
}

/// A screenshot's answer: the size of the PNG the engine wrote, or why it could not write one.
pub type ScreenshotResult = Result<ScreenshotInfo, String>;

/// A key a `press` may send, matched against [`PRESS_KEYS`]: the canonical name, or none. Matching
/// ignores case and surrounding space so that `enter`, ` Enter ` and `Enter` all mean the same key.
fn press_key(key: &str) -> Option<&'static str> {
    let wanted = key.trim();
    PRESS_KEYS
        .iter()
        .copied()
        .find(|name| name.eq_ignore_ascii_case(wanted))
}

/// What an `{"op":"inspect"}` asks the live page about. This crate holds only the accessibility
/// tree — no boxes, no style, no script — so all three are the engine's to answer, on the same reply
/// channel a `screenshot` uses. They are what an agent needs to diagnose a page it cannot see: why
/// an element answers nothing, what is painted over it, what a class name actually matched.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "lowercase", tag = "mode")]
pub enum InspectMode {
    /// The hit-test stack at a point — `document.elementsFromPoint(x, y)` — topmost first, each with
    /// its rect and its computed styles. What a click at that point would actually reach.
    At { x: f32, y: f32 },
    /// The elements a selector matches: an `outerHTML` snippet, the rect, the computed styles, at
    /// most `limit` of them.
    Selector { selector: String, limit: usize },
    /// Everything that could be covering the window: an element `position: fixed`, `sticky` or
    /// `absolute` over a large area, one with a high `z-index`, or one carrying a non-transparent
    /// backdrop. The consent wall and the cookie banner are here, and a tree walk alone cannot tell
    /// them from the page underneath.
    Overlays,
}

impl InspectMode {
    /// The mode's own name, for a reply and for a log line.
    pub fn name(&self) -> &'static str {
        match self {
            InspectMode::At { .. } => "at",
            InspectMode::Selector { .. } => "selector",
            InspectMode::Overlays => "overlays",
        }
    }
}

/// How many elements an `inspect` reports: the request's own, cut to [`FIND_MAX`], or
/// [`INSPECT_DEFAULT_LIMIT`] when it named none.
fn inspect_limit(limit: usize) -> usize {
    match limit {
        0 => INSPECT_DEFAULT_LIMIT,
        limit => limit.min(FIND_MAX),
    }
}

/// The one mode an inspect request names. A point beats a selector beats `overlays`, so that a
/// caller who named coordinates gets the point; naming none, or naming a point with one coordinate,
/// is a request error rather than an empty answer.
fn inspect_mode(
    x: Option<f32>,
    y: Option<f32>,
    selector: Option<String>,
    limit: usize,
    overlays: bool,
) -> Result<InspectMode, String> {
    match (x, y) {
        (Some(_), None) | (None, Some(_)) => Err("inspect at names both x and y".to_string()),
        (Some(x), Some(y)) if !x.is_finite() || !y.is_finite() || x < 0.0 || y < 0.0 => {
            Err("inspect at: x and y are non-negative CSS pixels".to_string())
        }
        (Some(x), Some(y)) => Ok(InspectMode::At { x, y }),
        (None, None) => {
            match selector
                .map(|selector| selector.trim().to_owned())
                .filter(|selector| !selector.is_empty())
            {
                Some(selector) => Ok(InspectMode::Selector {
                    selector,
                    limit: inspect_limit(limit),
                }),
                None if overlays => Ok(InspectMode::Overlays),
                None => Err("inspect: pass x and y, a selector, or overlays".to_string()),
            }
        }
    }
}

/// What the socket's thread asks of the engine's.
#[derive(Debug)]
pub enum Control {
    /// Build the tree: someone reads it.
    On,
    /// Stop building it: nobody has asked for [`IDLE_OFF`].
    Off,
    /// An admitted action.
    Act(ActionRequest),
    /// Load `url` in the shown tab. The socket waits for the page and replies; the engine answers
    /// by navigating and mirroring what the page tells it into [`PageAx`].
    Navigate {
        url: String,
        wait_for: Option<String>,
        text: Option<String>,
        timeout_ms: u64,
    },
    /// Watch the page until it is loaded, quiet, or says `text`. The engine answers by pushing the
    /// page's present state — load, tabs, window — so that a wait sees what has already happened.
    Wait {
        wait_for: String,
        text: Option<String>,
        timeout_ms: u64,
    },
    /// The tab strip: `list`, `new`, `switch`, `close`.
    Tabs {
        op: String,
        id: Option<u64>,
        url: Option<String>,
    },
    /// A search of the page: the engine only refreshes the page, and the reply is built here.
    Find {
        query: String,
        role: Option<String>,
        limit: usize,
    },
    /// A step through the session history: `back`, `forward` or `reload`. The engine drives it and
    /// mirrors the page; the socket waits for the result the way a `navigate` does.
    History { action: HistoryAction },
    /// A single key from [`PRESS_KEYS`], sent to the focused element. The engine drives the press
    /// and mirrors whatever the page did in answer.
    Press { key: String },
    /// Grab the window as a PNG written to `path` and report its size — or why it failed — on
    /// `reply`. The engine owns the pixels; this thread only waits for the answer.
    Screenshot {
        path: String,
        reply: std::sync::mpsc::Sender<ScreenshotResult>,
    },
    /// Run `expr` in the page's own script and report what it evaluated to, as JSON, on `reply`.
    /// Script belongs to the engine, so this thread only asks and waits; an error the page threw
    /// comes back as `Err`, and the reply says so rather than guessing.
    Eval {
        expr: String,
        reply: std::sync::mpsc::Sender<Result<Value, String>>,
    },
    /// What is at a point, what matches a selector, what covers the window: rects and computed styles
    /// are layout's, not the tree's, so the engine answers on `reply` the way it answers a screenshot.
    Inspect {
        mode: InspectMode,
        reply: std::sync::mpsc::Sender<Result<Value, String>>,
    },
    /// A real click at `[x, y]`, in the CSS pixels the tree's bounds are in, for the point a node id
    /// does not reach. The engine drives it and mirrors whatever the page did in answer; the socket
    /// waits the way a `press` does.
    ClickAt { x: f32, y: f32 },
}

/// One of the agent's tool requests, as the socket reads it. Stage B's own `tree` and `act`
/// stay `lucina_ax::proto::Request`; these are ours, and are answered by the same thread on the
/// same socket.
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Tool {
    Navigate {
        url: String,
        #[serde(default)]
        wait_for: Option<String>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        timeout_ms: u64,
    },
    Wait {
        wait_for: String,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        timeout_ms: u64,
    },
    Tabs {
        /// The tab to act on, named `action` because `op` is the request itself.
        #[serde(rename = "action", alias = "tab_op", default)]
        op: String,
        #[serde(default)]
        id: Option<u64>,
        #[serde(default)]
        url: Option<String>,
    },
    Find {
        query: String,
        #[serde(default)]
        role: Option<String>,
        #[serde(default)]
        limit: usize,
    },
    /// `back`, `forward`, `reload`: `{"op":"history","action":"back",…}`, which `parse_line` also
    /// accepts as `{"op":"back",…}`. Waits for the resulting page like a `navigate`.
    History {
        action: HistoryAction,
        #[serde(default)]
        wait_for: Option<String>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        timeout_ms: u64,
    },
    /// `{"op":"press","key":"Enter"}`: one key on the focused element, from [`PRESS_KEYS`].
    Press { key: String },
    /// `{"op":"screenshot","path":"/abs/out.png"}`: the engine writes the window out as a PNG.
    Screenshot { path: String },
    /// `{"op":"status"}`: where the page is — url, title, loading, vpn, tabs, last errors — without a
    /// tree walk and without waiting.
    Status,
    /// `{"op":"eval","expr":"document.title"}`: one expression run in the page by the engine.
    Eval { expr: String },
    /// `{"op":"inspect"}`, one mode of three: `"x"` and `"y"` for the hit-test stack at a point,
    /// `"selector"` with an optional `"limit"` for the elements a selector matches, or
    /// `"overlays": true` for whatever could be covering the window.
    Inspect {
        #[serde(default)]
        x: Option<f32>,
        #[serde(default)]
        y: Option<f32>,
        #[serde(default)]
        selector: Option<String>,
        #[serde(default)]
        limit: usize,
        #[serde(default)]
        overlays: bool,
    },
    /// `{"op":"click_at","x":500,"y":350}`: a click at a point rather than at a node id.
    #[serde(rename = "click_at")]
    ClickAt { x: f32, y: f32 },
    /// `{"op":"console","limit":50}`: the page's own console lines, answered from the page alone.
    Console {
        #[serde(default)]
        limit: usize,
    },
}

/// A request line, read whole: the adapter's protocol, or one of the tools. The tools are not in
/// `lucina-ax`'s `Request`, which is why this socket reads its lines itself.
enum Line {
    Ax(AxRequest),
    Tool(Tool),
    Bad(String),
}

/// What a `wait` or a `navigate` answers when.
#[derive(Clone, Copy, Debug, PartialEq)]
enum WaitFor {
    /// No load is in flight.
    Load,
    /// The page has said nothing for [`QUIET`].
    Idle,
    /// The page says `text`, wherever it says it.
    Text,
}

impl WaitFor {
    fn parse(name: &str) -> Result<WaitFor, String> {
        match name.trim().to_ascii_lowercase().as_str() {
            "" | "load" | "loaded" | "complete" => Ok(WaitFor::Load),
            "idle" | "quiet" | "settle" | "settled" => Ok(WaitFor::Idle),
            "text" | "content" => Ok(WaitFor::Text),
            other => Err(format!("wait_for \"{other}\": say load, idle or text")),
        }
    }

    fn name(self) -> &'static str {
        match self {
            WaitFor::Load => "load",
            WaitFor::Idle => "idle",
            WaitFor::Text => "text",
        }
    }
}

/// What a wait saw: whether the page answered, and how long it took.
struct Waited {
    met: bool,
    ms: u64,
}

/// One request line. Anything that is not a tool is stage B's, parsed exactly as its server parses
/// it, so that a `tree` or an `act` request behaves as it did before the tools were here.
fn parse_line(line: &str) -> Line {
    let Ok(value) = serde_json::from_str::<Value>(line.trim()) else {
        return Line::Bad("bad request: not a json object".into());
    };
    let mut value = value;
    let op = value
        .get("op")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    // "back", "forward" and "reload" are the history actions by their plain name: they are the same
    // request as {"op":"history","action":"back"}, which is how a caller who read a tree names it.
    let op = match op.as_str() {
        name @ ("back" | "forward" | "reload") => {
            value["action"] = Value::String(name.to_string());
            value["op"] = Value::String("history".to_string());
            "history".to_string()
        }
        other => other.to_string(),
    };
    if matches!(
        op.as_str(),
        "navigate"
            | "wait"
            | "tabs"
            | "find"
            | "history"
            | "press"
            | "screenshot"
            | "status"
            | "eval"
            | "inspect"
            | "click_at"
            | "console"
    ) {
        return match serde_json::from_value::<Tool>(value) {
            Ok(tool) => Line::Tool(tool),
            Err(why) => Line::Bad(format!("bad request: {why}")),
        };
    }
    match serde_json::from_value::<AxRequest>(value) {
        Ok(request) => Line::Ax(request),
        Err(why) => Line::Bad(format!("bad request: {why}")),
    }
}

/// The request's wait, in the bounds this socket will keep: none is the default, and a longer one
/// is cut short rather than holds a reader past the page's own patience.
fn wait_ms(ms: u64) -> Duration {
    Duration::from_millis(if ms == 0 {
        DEFAULT_WAIT_MS
    } else {
        ms.min(MAX_WAIT_MS)
    })
}

/// Whether the page says the strip looks like this within `budget`. The page is the only thing this
/// thread and the engine's share, so what the page reports is all either of them can answer with.
fn wait_strip(page: &Mutex<PageAx>, budget: Duration, wanted: impl Fn(&PageAx) -> bool) -> bool {
    let started = Instant::now();
    loop {
        if wanted(&page.lock().unwrap()) {
            return true;
        }
        if started.elapsed() >= budget {
            return false;
        }
        std::thread::sleep(POLL);
    }
}

/// Wait until the page has changed since `before` and then been quiet for [`QUIET`], or `budget`
/// has passed.
fn settle(page: &Mutex<PageAx>, before: u64, budget: Duration) {
    let started = Instant::now();
    let (mut seen, mut quiet) = (before, Instant::now());
    while started.elapsed() < budget {
        std::thread::sleep(POLL);
        let now = page.lock().unwrap().changes();
        if now != seen {
            (seen, quiet) = (now, Instant::now());
        } else if seen != before && quiet.elapsed() >= QUIET {
            break;
        }
    }
}

/// Wait for the page to be loaded, quiet or saying `text`.
fn wait_page(
    page: &Mutex<PageAx>,
    for_: WaitFor,
    text: Option<&str>,
    budget: Duration,
    before: u64,
) -> Waited {
    let started = Instant::now();
    let (mut seen, mut quiet) = (before, Instant::now());
    loop {
        let met = {
            let guard = page.lock().unwrap();
            match for_ {
                WaitFor::Load => !guard.loading,
                WaitFor::Idle => guard.changes != before && quiet.elapsed() >= QUIET,
                WaitFor::Text => text.is_some_and(|text| guard.contains(text)),
            }
        };
        if met {
            if for_ == WaitFor::Load {
                settle(page, before, SETTLE);
            }
            return Waited {
                met: true,
                ms: started.elapsed().as_millis() as u64,
            };
        }
        let now = page.lock().unwrap().changes();
        if now != seen {
            (seen, quiet) = (now, Instant::now());
        }
        if started.elapsed() >= budget {
            return Waited {
                met: false,
                ms: started.elapsed().as_millis() as u64,
            };
        }
        std::thread::sleep(POLL);
    }
}

/// Answer one of the tools. Every reply carries the page as it is now, so that one round trip gives
/// the caller something to read, and says whether the page answered within the timeout rather than
/// pretending to know more than the page told it.
fn answer_tool(page: &Mutex<PageAx>, control: &dyn Fn(Control), tool: Tool, pid: u32) -> Value {
    match tool {
        Tool::Navigate {
            url,
            wait_for,
            text,
            timeout_ms,
        } => {
            if url.trim().is_empty() {
                return refusal("bad_request", "navigate needs a url", None);
            }
            let for_ = match WaitFor::parse(wait_for.as_deref().unwrap_or("load")) {
                Ok(for_) => for_,
                Err(why) => return refusal("bad_request", &why, None),
            };
            if for_ == WaitFor::Text && text.as_deref().is_none_or(|text| text.trim().is_empty()) {
                return refusal("bad_request", "waiting for text needs the text", None);
            }
            let budget = wait_ms(timeout_ms);
            let before = {
                let mut guard = page.lock().unwrap();
                guard.navigating(url.clone());
                guard.changes()
            };
            control(Control::Navigate {
                url: url.clone(),
                wait_for: Some(for_.name().to_owned()),
                text: text.clone(),
                timeout_ms: budget.as_millis() as u64,
            });
            let waited = wait_page(page, for_, text.as_deref(), budget, before);
            let mut reply = page.lock().unwrap().viewport_snapshot(None, MAX_LINES);
            reply["tool"] = json!("navigate");
            reply["navigated"] = json!({ "url": url, "waited_for": for_.name(), "met": waited.met, "ms": waited.ms });
            reply
        }
        Tool::Wait {
            wait_for,
            text,
            timeout_ms,
        } => {
            let for_ = match WaitFor::parse(&wait_for) {
                Ok(for_) => for_,
                Err(why) => return refusal("bad_request", &why, None),
            };
            if for_ == WaitFor::Text && text.as_deref().is_none_or(|text| text.trim().is_empty()) {
                return refusal("bad_request", "waiting for text needs the text", None);
            }
            let budget = wait_ms(timeout_ms);
            let before = page.lock().unwrap().changes();
            control(Control::Wait {
                wait_for: for_.name().to_owned(),
                text: text.clone(),
                timeout_ms: budget.as_millis() as u64,
            });
            let waited = wait_page(page, for_, text.as_deref(), budget, before);
            let mut reply = page.lock().unwrap().viewport_snapshot(None, MAX_LINES);
            reply["tool"] = json!("wait");
            reply["waited"] = json!({
                "for": for_.name(),
                "text": text,
                "met": waited.met,
                "ms": waited.ms,
            });
            reply
        }
        Tool::Tabs { op, id, url } => {
            let op = op.trim().to_ascii_lowercase();
            if !matches!(op.as_str(), "list" | "new" | "switch" | "close") {
                return refusal("bad_request", "tabs: list, new, switch or close", None);
            }
            // The engine's strip is numbered, and an address is looked up here first: a request naming a
            // tab that is not open answers at once, instead of waiting out the timeout for nothing.
            let target = id.or_else(|| {
                let wanted = url
                    .as_deref()
                    .map(str::trim)
                    .filter(|wanted| !wanted.is_empty())?;
                page.lock()
                    .unwrap()
                    .tabs
                    .iter()
                    .find(|tab| tab.url == wanted)
                    .map(|tab| tab.id)
            });
            if matches!(op.as_str(), "switch" | "close") && target.is_none() {
                return if id.is_none() && url.as_deref().is_none_or(|url| url.trim().is_empty()) {
                    refusal(
                        "bad_request",
                        "tabs switch and close name a tab by id or url",
                        None,
                    )
                } else {
                    refusal("no_tab", "no open tab shows that address", None)
                };
            }
            let count = page.lock().unwrap().tabs.len();
            control(Control::Tabs {
                op: op.clone(),
                id: target,
                url: url.clone(),
            });
            // The strip comes to this thread through the page, so the page saying the strip is as asked
            // is the answer. `list` asks for nothing, so it is done as soon as it is read.
            let done = match op.as_str() {
                "list" => true,
                "new" => wait_strip(page, SETTLE, |page| page.tabs.len() > count),
                "switch" => wait_strip(page, SETTLE, |page| {
                    page.tabs
                        .iter()
                        .any(|tab| tab.shown && Some(tab.id) == target)
                }),
                // The last tab closing leaves a fresh one behind, whose number is new, so what the ask
                // promised is that this number is gone.
                _ => wait_strip(page, SETTLE, |page| {
                    !page.tabs.iter().any(|tab| Some(tab.id) == target)
                }),
            };
            json!({
                "ok": true,
                "app": APP,
                "pid": pid,
                "tool": "tabs",
                "op": op,
                "done": done,
                "tabs": page.lock().unwrap().tab_values(),
            })
        }
        Tool::Find { query, role, limit } => {
            if query.trim().is_empty() {
                return refusal("bad_request", "find needs a query", None);
            }
            let limit = match limit {
                0 => FIND_DEFAULT,
                limit => limit.min(FIND_MAX),
            };
            control(Control::Find {
                query: query.clone(),
                role: role.clone(),
                limit,
            });
            let nodes = page.lock().unwrap().find(&query, role.as_deref(), limit);
            json!({
                "ok": true,
                "app": APP,
                "pid": pid,
                "tool": "find",
                "query": query,
                "role": role,
                "matched": nodes.len(),
                "nodes": nodes,
            })
        }
        Tool::History {
            action,
            wait_for,
            text,
            timeout_ms,
        } => {
            let for_ = match WaitFor::parse(wait_for.as_deref().unwrap_or("load")) {
                Ok(for_) => for_,
                Err(why) => return refusal("bad_request", &why, None),
            };
            if for_ == WaitFor::Text && text.as_deref().is_none_or(|text| text.trim().is_empty()) {
                return refusal("bad_request", "waiting for text needs the text", None);
            }
            let budget = wait_ms(timeout_ms);
            // Mark the load in flight before the ask, so that a reply waiting for `load` is not
            // satisfied by the previous page already settled: this is `navigate` without a new url.
            let before = {
                let mut guard = page.lock().unwrap();
                guard.history_pending();
                guard.changes()
            };
            control(Control::History { action });
            let waited = wait_page(page, for_, text.as_deref(), budget, before);
            let mut reply = page.lock().unwrap().viewport_snapshot(None, MAX_LINES);
            reply["tool"] = json!("history");
            reply["history"] = json!({
                "action": action.name(),
                "waited_for": for_.name(),
                "met": waited.met,
                "ms": waited.ms,
            });
            reply
        }
        Tool::Press { key } => {
            let Some(canonical) = press_key(&key) else {
                return refusal(
                    "bad_request",
                    "press: Enter, Escape, Tab, Backspace, ArrowUp, ArrowDown, ArrowLeft, ArrowRight or Space",
                    None,
                );
            };
            // A key is acted on and then waited for the way an `act` is: the page answers with an
            // update, then a quarter second without one, at most three seconds.
            let before = page.lock().unwrap().changes();
            control(Control::Press {
                key: canonical.to_string(),
            });
            settle(page, before, SETTLE);
            let mut reply = page.lock().unwrap().viewport_snapshot(None, MAX_LINES);
            reply["tool"] = json!("press");
            reply["pressed"] = json!(canonical);
            reply
        }
        Tool::Screenshot { path } => {
            let path = path.trim();
            if path.is_empty() {
                return refusal("bad_request", "screenshot needs a path", None);
            }
            if !path.to_ascii_lowercase().ends_with(".png") {
                return refusal("bad_request", "screenshot writes a .png", None);
            }
            // The engine writes the file and answers on the reply channel; this thread does not touch
            // the pixels, so the channel is the only way to learn the size or the reason it failed.
            let (reply_tx, reply_rx) = std::sync::mpsc::channel::<ScreenshotResult>();
            control(Control::Screenshot {
                path: path.to_string(),
                reply: reply_tx,
            });
            match reply_rx.recv_timeout(SCREENSHOT_WAIT) {
                Ok(Ok(info)) => json!({
                    "ok": true,
                    "app": APP,
                    "pid": pid,
                    "tool": "screenshot",
                    "path": path,
                    "width": info.width,
                    "height": info.height,
                    "bytes": info.bytes,
                }),
                Ok(Err(why)) => {
                    let mut refusal = refusal("screenshot_failed", &why, None);
                    refusal["tool"] = json!("screenshot");
                    refusal["path"] = json!(path);
                    refusal
                }
                Err(_) => {
                    let mut refusal = refusal(
                        "screenshot_failed",
                        "the engine gave no screenshot in time",
                        None,
                    );
                    refusal["tool"] = json!("screenshot");
                    refusal["path"] = json!(path);
                    refusal
                }
            }
        }
        Tool::Status => {
            // No wait, no forced tree walk: read where the page is. The title is the only thing that
            // needs the tree, and only when a page has actually loaded (the snapshot is cached until
            // the page moves, and absent when there is none).
            let guard = page.lock().unwrap();
            let title = guard
                .snapshot()
                .map(|snapshot| page_title(&snapshot))
                .unwrap_or_default();
            json!({
                "ok": true,
                "app": APP,
                "pid": pid,
                "url": guard.url,
                "title": title,
                "loading": guard.loading,
                "vpn": guard.vpn,
                "tabs": guard.tab_values(),
                "recent_errors": guard.recent_errors,
            })
        }
        Tool::Eval { expr } => {
            // Trimmed, because a tool's caller pastes an expression and rarely strips it. Empty is a
            // request error, asked of the engine for nothing.
            let expr = expr.trim().to_owned();
            if expr.is_empty() {
                return refusal("bad_request", "eval needs an expression", None);
            }
            let (reply_tx, reply_rx) = std::sync::mpsc::channel::<Result<Value, String>>();
            control(Control::Eval {
                expr: expr.clone(),
                reply: reply_tx,
            });
            let answer = match reply_rx.recv_timeout(ENGINE_WAIT) {
                Ok(answer) => answer,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    Err("the engine will not answer an eval".to_string())
                }
                Err(_) => Err("the engine gave no answer in time".to_string()),
            };
            match answer {
                Ok(value) => json!({
                    "ok": true,
                    "app": APP,
                    "pid": pid,
                    "tool": "eval",
                    "expr": expr,
                    "value": value,
                }),
                // What the page threw is the answer, and it rides back as the page's own text.
                Err(why) => {
                    let mut refusal = refusal("eval_failed", &why, None);
                    refusal["tool"] = json!("eval");
                    refusal["expr"] = json!(expr);
                    refusal
                }
            }
        }
        Tool::Inspect {
            x,
            y,
            selector,
            limit,
            overlays,
        } => {
            let mode = match inspect_mode(x, y, selector, limit, overlays) {
                Ok(mode) => mode,
                Err(why) => return refusal("bad_request", &why, None),
            };
            let (reply_tx, reply_rx) = std::sync::mpsc::channel::<Result<Value, String>>();
            control(Control::Inspect {
                mode: mode.clone(),
                reply: reply_tx,
            });
            let answer = match reply_rx.recv_timeout(ENGINE_WAIT) {
                Ok(answer) => answer,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    Err("the engine will not answer an inspect".to_string())
                }
                Err(_) => Err("the engine gave no answer in time".to_string()),
            };
            // The mode comes back with the result, so that a caller reads which question was answered
            // rather than guessing from the shape of the answer.
            match answer {
                Ok(result) => json!({
                    "ok": true,
                    "app": APP,
                    "pid": pid,
                    "tool": "inspect",
                    "mode": mode,
                    "result": result,
                }),
                Err(why) => {
                    let mut refusal = refusal("inspect_failed", &why, None);
                    refusal["tool"] = json!("inspect");
                    refusal["mode"] = json!(mode);
                    refusal
                }
            }
        }
        Tool::ClickAt { x, y } => {
            // A point is the whole request, so a nonsense one is refused before the engine moves the
            // page: negative and non-finite coordinates are not on any document.
            if !x.is_finite() || !y.is_finite() || x < 0.0 || y < 0.0 {
                return refusal("bad_request", "click_at takes non-negative x and y", None);
            }
            // A click is acted on and waited for exactly as a `press` is: the page answers with an
            // update, then a quarter second without one, at most three seconds.
            let before = page.lock().unwrap().changes();
            control(Control::ClickAt { x, y });
            settle(page, before, SETTLE);
            let mut reply = page.lock().unwrap().viewport_snapshot(None, MAX_LINES);
            // The snapshot names this process; the reply answers for the one that was asked.
            reply["pid"] = json!(pid);
            reply["tool"] = json!("click_at");
            reply["clicked_at"] = json!([x, y]);
            reply
        }
        Tool::Console { limit } => {
            // No engine and no tree walk: the embedder mirrored these lines as the page logged them.
            let entries = page.lock().unwrap().console_entries(limit);
            json!({
                "ok": true,
                "app": APP,
                "pid": pid,
                "tool": "console",
                "count": entries.len(),
                "entries": entries,
            })
        }
    }
}

/// One request line, read as `lucina-ax` reads it: blocking, with a short timeout, so that a client
/// which connects and says nothing never holds the page's thread.
fn read_line(stream: &UnixStream) -> Option<String> {
    stream.set_nonblocking(false).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_millis(300)))
        .ok()?;
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .ok()?;
    let mut line = String::new();
    BufReader::new(stream.take(MAX_REQUEST))
        .read_line(&mut line)
        .ok()?;
    (!line.trim().is_empty()).then_some(line)
}

/// One reply line, no longer than a reply may be (stage B's bound, which its own `Waiting` keeps).
fn write_line(mut stream: &UnixStream, reply: &Value) {
    let mut bytes = serde_json::to_vec(reply).unwrap_or_default();
    if bytes.len() as u64 > lucina_ax::rules::MAX_REPLY_BYTES {
        bytes = serde_json::to_vec(&refusal(
            "too_big",
            "the tree is larger than a reply may be",
            None,
        ))
        .unwrap_or_default();
    }
    bytes.push(b'\n');
    let _ = stream.write_all(&bytes);
}

/// How long the first request waits for the page's first tree after turning it on: building it for
/// a large page takes seconds on the laptop's small cores.
pub const FIRST_TREE_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Answer `lucina-ax` requests and the agent's tools on `server` from a thread of its own. The tree
/// costs nothing until someone reads it: the first request turns it on (and waits, at most
/// [`FIRST_TREE_WAIT`], for the page's first tree), and [`IDLE_OFF`] without a request turns it off
/// again. An admitted action goes to the engine too; its reply waits until the page has answered
/// (an update, then a quarter second without one, at most three seconds) and carries the tree as it
/// is then.
///
/// The thread reads the socket itself rather than through `Server::take_request`, because that
/// answers with stage B's `Request` and keeps no copy of the line: `{"op":"navigate"}` and its
/// three siblings have to be seen before they are answered. Stage B's requests are parsed and
/// answered exactly as before.
pub fn serve(
    server: lucina_ax::Server,
    page: Arc<Mutex<PageAx>>,
    control: impl Fn(Control) + Send + 'static,
) -> std::io::Result<()> {
    // SAFETY: `server.fd()` is this process's own listening descriptor, and `dup` only takes a new
    // one for it; a negative result is the error, which is checked before it is used.
    let fd = unsafe { libc::dup(server.fd()) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `fd` came from `dup` above and names the same Unix domain socket, which `server` —
    // moved into this thread with the listener — keeps open and unlinked for as long as it lives.
    let listener = unsafe { UnixListener::from_raw_fd(fd) };
    let pid = std::process::id();
    std::thread::Builder::new()
        .name("ax-socket".into())
        .spawn(move || {
            let _server = server;
            let mut last_request: Option<Instant> = None;
            loop {
                let mut poll = libc::pollfd {
                    fd: listener.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                };
                // SAFETY: one valid pollfd for the duration of the call.
                unsafe { libc::poll(&mut poll, 1, 1000) };
                if poll.revents & libc::POLLIN == 0 {
                    if last_request.is_some_and(|at| at.elapsed() >= IDLE_OFF) {
                        control(Control::Off);
                        page.lock().unwrap().clear();
                        last_request = None;
                    }
                    continue;
                }
                let Ok((stream, _)) = listener.accept() else {
                    std::thread::sleep(POLL);
                    continue;
                };
                let Some(line) = read_line(&stream) else {
                    // A client that hung up or sent nothing in time: the next one.
                    continue;
                };
                if last_request.is_none() {
                    let before = page.lock().unwrap().changes();
                    control(Control::On);
                    let started = Instant::now();
                    while !page.lock().unwrap().has_page() && started.elapsed() < FIRST_TREE_WAIT {
                        std::thread::sleep(POLL);
                    }
                    settle(&page, before, SETTLE);
                }
                last_request = Some(Instant::now());
                let before = page.lock().unwrap().changes();
                let reply = match parse_line(&line) {
                    Line::Bad(why) => refusal("bad_request", &why, None),
                    Line::Tool(tool) => answer_tool(&page, &control, tool, std::process::id()),
                    Line::Ax(request) => {
                        let answer =
                            page.lock()
                                .unwrap()
                                .answer(Ok(request), pid, &mut |request| {
                                    control(Control::Act(request))
                                });
                        match answer {
                            Answer::Reply(reply) => reply,
                            Answer::Forwarded { action } => {
                                settle(&page, before, SETTLE);
                                let mut reply = page
                                    .lock()
                                    .unwrap()
                                    .snapshot()
                                    .map(|snapshot| snapshot.reply(pid))
                                    .unwrap_or_else(|| json!({ "ok": true }));
                                reply["done"] = Value::String(action);
                                reply
                            }
                        }
                    }
                };
                write_line(&stream, &reply);
            }
        })?;
    Ok(())
}

#[cfg(test)]
mod tests;

/// Which tree is the WebView's own wrapper, and which is the page.
#[cfg(test)]
mod webview_tree_tests {
    use super::*;

    fn tree_id(last: u8) -> TreeId {
        serde_json::from_str(&format!("\"00000000-0000-0000-0000-0000000000{last:02x}\"")).unwrap()
    }

    /// What `WebView::send_accessibility_root_node` sends: the WebView's root and the node grafting the
    /// document's tree under it, in the WebView's own tree.
    fn wrapper(webview_tree: TreeId, document_tree: TreeId) -> TreeUpdate {
        let mut root = Node::new(Role::ScrollView);
        root.set_children(vec![NodeId(1)]);
        let mut graft = Node::new(Role::GenericContainer);
        graft.set_tree_id(document_tree);
        TreeUpdate {
            nodes: vec![(NodeId(0), root), (NodeId(1), graft)],
            tree: Some(Tree::new(NodeId(0))),
            tree_id: webview_tree,
            focus: NodeId(0),
        }
    }

    /// A document's own tree: one node, which is the page.
    fn document(tree_id: TreeId) -> TreeUpdate {
        let mut root = Node::new(Role::RootWebArea);
        root.set_label("A page".to_string());
        TreeUpdate {
            nodes: vec![(NodeId(0), root)],
            tree: Some(Tree::new(NodeId(0))),
            tree_id,
            focus: NodeId(0),
        }
    }

    /// LN-C164: `WebView::set_accessibility_active(true)` answers the embedder with the wrapper's root
    /// node *before* it returns the id that names it, so the update arrives while the tree is still
    /// unknown and `apply` takes it for a document. Naming the tree afterwards takes the page back.
    #[test]
    fn a_wrapper_update_that_arrives_before_its_tree_id_is_not_the_page() {
        let (webview_tree, document_tree) = (tree_id(1), tree_id(2));
        let mut page = PageAx::new();
        page.apply(wrapper(webview_tree, document_tree));
        assert!(
            page.has_page(),
            "an unnamed tree looks like a document until it is named"
        );
        page.set_webview_tree(webview_tree);
        assert!(
            !page.has_page(),
            "the WebView's wrapper tree is not the page"
        );
        assert!(page.page_update().is_none());
        assert!(page.snapshot().is_none());
        // The wrapper's later updates are dropped as they arrive, and the document's own tree is the page.
        page.apply(wrapper(webview_tree, document_tree));
        assert!(!page.has_page());
        page.apply(document(document_tree));
        assert!(page.has_page());
        page.apply(wrapper(webview_tree, document_tree));
        assert_eq!(
            page.page_update()
                .expect("the document is the page")
                .tree_id,
            document_tree
        );
    }

    /// The id names one tree and no other: a document that was already the page keeps being it.
    #[test]
    fn naming_the_webview_tree_leaves_the_document_it_grafts() {
        let (webview_tree, document_tree) = (tree_id(1), tree_id(2));
        let mut page = PageAx::new();
        page.apply(document(document_tree));
        page.set_webview_tree(webview_tree);
        assert!(
            page.has_page(),
            "a document is not the wrapper for arriving first"
        );
        assert_eq!(page.page_update().expect("the page").tree_id, document_tree);
    }
}
