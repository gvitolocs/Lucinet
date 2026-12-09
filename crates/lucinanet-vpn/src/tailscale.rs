/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The other way out: any device on the person's own tailnet, used as the exit.
//!
//! Nothing here is a tunnel this crate owns. Tailscale already runs on the machine and already knows how to
//! send a packet through another device; what was missing is the *asking* — which devices are there right
//! now, and which of them will carry traffic — and the *switching*, which is one `tailscale set` away.
//!
//! - [`discover_peers`] reads `tailscale status --json` and returns the peers that are online now, the ones
//!   that offer to be an exit first.
//! - [`set_exit_node`] points the machine at one of them, or — with `None` — back at the tailnet's own
//!   routing.
//!
//! The CLI is a child process and its argument list is built by [`status_args`] and [`exit_node_args`], so
//! what would be run is readable and testable without touching anybody's routing. Nothing is ever handed to
//! a shell, and the one value that comes from outside — the peer's address — passes
//! [`is_safe_target`] before it becomes an argument at all.

use std::ffi::OsStr;
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;

use serde_json::Value;

use crate::tunnel::last_line;

/// The CLI's usual name, and the first thing looked for.
const TAILSCALE: &str = "tailscale";

/// The same binary inside the macOS app bundle, where the GUI install keeps it and where a browser started
/// from a terminal — or from a dock icon, whose `PATH` is the launcher's and not the shell's — will not find
/// it under the name above.
#[cfg(target_os = "macos")]
pub(crate) const TAILSCALE_APP: &str = "/Applications/Tailscale.app/Contents/MacOS/Tailscale";

/// The longest address or name accepted by [`is_safe_target`]: a full DNS name's own limit, so no real
/// MagicDNS name is refused and a pasted paragraph is.
const MAX_TARGET: usize = 253;

/// What a person reads when their tailnet is up and its CLI is not where this process can see it.
const MISSING: &str = "the `tailscale` command was not found on this process's PATH";

/// One device on the tailnet, as the VPN menu needs to know it.
///
/// `ip` is the address `tailscale set --exit-node=` is given, and `hostname` is the word that goes next to
/// it in the menu. Both come from what tailscale reported, never from a guess.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TailscalePeer {
    /// What the owner of that machine called it: `raffa`, `oracle-p2`, `lubmipc`.
    pub hostname: String,
    /// The address to exit through, IPv4 preferred — an IPv6 `fd7a::` address would work too, and would
    /// come back from the same field if it were all the peer had.
    pub ip: String,
    /// What it runs, for the menu's second line: `linux`, `macOS`, `windows`. Empty when tailscale did not
    /// say, which is an answer rather than a failure.
    pub os: String,
    /// Whether it answered the tailnet's last check.
    pub online: bool,
    /// Whether it has been turned on as an exit node. One that has not can still be listed — tailscale
    /// refuses the switch and the refusal is worth reading — but it sorts after those that have.
    pub exit_node_option: bool,
    /// Whether the machine is going out through *this* peer right now.
    pub active_exit: bool,
}

/// The tailnet's online devices, exit-node-capable first and then by name.
///
/// An error means what it says: no CLI, a `tailscale` that could not be run, or a daemon that did not
/// answer — which, on a machine with tailscale installed but signed out, is the ordinary state and has to be
/// readable as such.
pub fn discover_peers() -> Result<Vec<TailscalePeer>, String> {
    let status = run(&status_args())?;
    parse_status(&status)
}

/// Point the machine at an exit, or — with `None` — back at the tailnet's own routing.
///
/// The target is a peer's address or name as [`discover_peers`] reported it, vetted by [`exit_node_args`]
/// before any process starts.
pub fn set_exit_node(peer_ip_or_host: Option<&str>) -> Result<(), String> {
    let args = exit_node_args(peer_ip_or_host)?;
    run_tailscale(&args)
}

/// Carry out these `tailscale` arguments and report only whether they worked: the half the
/// [`VpnController`](crate::VpnController) keeps a handle on, so that a switch can be *planned* and tested
/// without changing the routing of the machine the test runs on.
pub(crate) fn run_tailscale(args: &[String]) -> Result<(), String> {
    run(args).map(|_| ())
}

/// `status --json`, so that the answer is the tailnet's own list of devices rather than one guessed from a
/// `~/.ssh/config`.
pub fn status_args() -> Vec<String> {
    vec!["status".to_string(), "--json".to_string()]
}

/// `set --exit-node=<target>`, or `set --exit-node=` — the flag with nothing after it, which is how the CLI
/// is told to stop using one.
///
/// This is the only place a value that came from a menu can become an argument, and the target has to pass
/// [`is_safe_target`] to get here. The command is argv and never a shell line, so the check is defence in
/// depth rather than the only thing standing between a hostname and `sh -c`.
pub fn exit_node_args(target: Option<&str>) -> Result<Vec<String>, String> {
    let flag = match target {
        None => "--exit-node=".to_string(),
        Some(target) => {
            if !is_safe_target(target) {
                return Err(format!(
                    "'{target}' is not a Tailscale address or hostname, and is not going near the CLI"
                ));
            }
            format!("--exit-node={target}")
        }
    };
    Ok(vec!["set".to_string(), flag])
}

/// A Tailscale address or MagicDNS name, and nothing else: ASCII letters, digits, and the three characters
/// that legitimately sit between them — `.` between labels, `-` inside a hostname, `:` inside an IPv6
/// address.
///
/// Empty, a space, a leading `-` (which the CLI would read as another flag) and every shell metacharacter
/// fail. `100.74.158.126`, `fd7a::1`, `raffa` and `lubmipc.tailnet-abc.ts.net.` pass.
pub fn is_safe_target(target: &str) -> bool {
    !target.is_empty()
        && target.len() <= MAX_TARGET
        && !target.starts_with('-')
        && target
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b':'))
}

/// Where the CLI might be: every directory of `path` in order, then — on macOS — the app bundle.
///
/// `path` is the argument it is because the answer belongs to the process, not to the login shell: a browser
/// started from a dock icon inherits a `PATH` that has no homebrew in it, and the bundle is where that
/// install's binary actually lives.
pub(crate) fn candidates_from(path: &OsStr) -> Vec<PathBuf> {
    let mut candidates: Vec<PathBuf> = std::env::split_paths(path)
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| dir.join(TAILSCALE))
        .collect();
    #[cfg(target_os = "macos")]
    candidates.push(PathBuf::from(TAILSCALE_APP));
    candidates
}

/// Every candidate of this process's own `PATH`, in the order they should be tried.
pub(crate) fn candidates() -> Vec<PathBuf> {
    candidates_from(&std::env::var_os("PATH").unwrap_or_default())
}

/// The CLI to run, or the reason there is none.
///
/// A name on `PATH` is checked by finding the file under each of its directories rather than by asking the
/// shell, because there is no shell: this crate runs its children as argv, and a `command -v` would be the
/// one thing that needed `sh`.
pub(crate) fn program() -> Result<PathBuf, String> {
    candidates()
        .into_iter()
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| MISSING.to_string())
}

/// Run the CLI with these arguments and keep whatever it wrote to stdout.
pub(crate) fn run(args: &[String]) -> Result<String, String> {
    let program = program()?;
    let output = Command::new(&program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("{} could not be run: {error}", program.display()))?;
    if !output.status.success() {
        let verb = args.first().map(String::as_str).unwrap_or("set");
        let reason = last_line(&output.stderr);
        return Err(if reason.is_empty() {
            format!("tailscale {verb} exited with {}", output.status)
        } else {
            // Signed out, or the daemon not running: both are tailscale's own words and both are the
            // person's to act on, so the line is passed whole rather than turned into "it failed".
            format!("tailscale {verb}: {reason}")
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The online peers of a `tailscale status --json` payload, exit-node-capable first and then alphabetically
/// by name.
///
/// Pure, because the payload is the interesting part: what tailscale writes is a map of node keys to
/// devices, and reading it wrong would show a menu of machines that are not there. Nothing is started and
/// nobody's routing is touched here.
pub(crate) fn parse_status(raw: &str) -> Result<Vec<TailscalePeer>, String> {
    let value: Value = serde_json::from_str(raw).map_err(|error| {
        format!("what `tailscale status` wrote is not JSON it recognises: {error}")
    })?;
    let peers = match value.get("Peer") {
        Some(Value::Object(peers)) => peers,
        // No `Peer` at all is a tailnet with nothing on it but this machine, which is a state and not a
        // failure to read.
        Some(Value::Null) | None => return Ok(Vec::new()),
        Some(other) => {
            return Err(format!(
                "`tailscale status` reported its peers as {}, not as a list",
                kind(other)
            ));
        }
    };

    let mut online: Vec<TailscalePeer> = peers
        .iter()
        .filter_map(|(key, peer)| peer_of(key, peer))
        .filter(|peer| peer.online)
        .collect();
    sort_peers(&mut online);
    Ok(online)
}

/// One `Peer` entry, or `None` when it cannot be exited through — no address at all is not a peer to offer.
fn peer_of(key: &str, peer: &Value) -> Option<TailscalePeer> {
    let hostname = peer
        .get("HostName")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .or_else(|| dns_label(peer.get("DNSName").and_then(Value::as_str)))
        .unwrap_or_else(|| key.to_string());
    let ip = peer_ip(peer)?;
    Some(TailscalePeer {
        hostname,
        ip,
        os: peer
            .get("OS")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        online: flag(peer, "Online"),
        exit_node_option: flag(peer, "ExitNodeOption"),
        // tailscale marks the peer it is currently exiting through, which is the menu's check mark.
        active_exit: flag(peer, "ExitNode"),
    })
}

/// The address to exit through: the first IPv4 of the peer's own, since that is what `--exit-node=` is
/// usually given and what the row can show in one line. A peer with only a `fd7a::` address still works, so
/// that is the fallback rather than a reason to drop the device.
fn peer_ip(peer: &Value) -> Option<String> {
    let addrs = peer.get("TailscaleIPs")?.as_array()?;
    let mut first = None;
    for addr in addrs {
        let Some(text) = addr.as_str() else { continue };
        if text.parse::<std::net::Ipv4Addr>().is_ok() {
            return Some(text.to_string());
        }
        first.get_or_insert_with(|| text.to_string());
    }
    first
}

/// A boolean tailscale omits when it means false — `ExitNodeOption` is simply absent on a device that does
/// not offer to be an exit.
fn flag(peer: &Value, key: &str) -> bool {
    peer.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// `raffa` out of `raffa.tailnet-abc.ts.net.`, for the peer that reports no `HostName` at all.
fn dns_label(name: Option<&str>) -> Option<String> {
    let label = name?.split('.').next()?;
    (!label.is_empty()).then(|| label.to_string())
}

/// Exit-node-capable devices first, then by name.
///
/// The name is compared lower-cased so that `raffa` and `Raffa` do not land on either side of `oracle-p2`,
/// and the raw name and address break a tie, so that two devices that differ only by case still come back in
/// one order rather than whichever the node-key map happened to iterate.
pub(crate) fn sort_peers(peers: &mut [TailscalePeer]) {
    peers.sort_by(|a, b| {
        b.exit_node_option
            .cmp(&a.exit_node_option)
            .then_with(|| {
                a.hostname
                    .to_ascii_lowercase()
                    .cmp(&b.hostname.to_ascii_lowercase())
            })
            .then_with(|| a.hostname.cmp(&b.hostname))
            .then_with(|| a.ip.cmp(&b.ip))
    });
}

/// What a JSON value was where a list of peers was expected, in the words of an error message.
fn kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "nothing",
        Value::Bool(_) => "a flag",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "a list",
        Value::Object(_) => "an object",
    }
}
