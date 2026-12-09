/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! `lucinavpn-gw`: the Lubmi Mysterium+Tailscale VPN gateway binary.
//!
//! Runs as root via `sudo /usr/local/sbin/lucinavpn-gw <subcommand>` over Tailscale SSH
//! (`lubmi@100.115.40.19`). Manages a dedicated network namespace (`lucinavpn`) with a veth pair
//! connecting to the root namespace, and drives `mystvpn` inside that namespace for Mysterium
//! residential VPN connectivity. Completely isolated from `cmvpn` (`10.200.0.0/30`).

use std::path::Path;
use std::process::Command;
use std::process::Stdio;

use serde::Serialize;
use serde_json::{Value, json};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// The network namespace name.
const NS: &str = "lucinavpn";

/// The veth pair names: `a` side in root ns, `b` side in the netns.
const VETH_A: &str = "veth-ln-a";
const VETH_B: &str = "veth-ln-b";

/// Subnet: /30 with two usable addresses (1 and 2).
const SUBNET: &str = "10.201.0.0/30";
const ROOT_IP: &str = "10.201.0.1/30";
const NS_IP: &str = "10.201.0.2/30";

/// Root-side veth address, the next hop for netns traffic that must return via the host.
const ROOT_ADDR: &str = "10.201.0.1";

/// Routing table number for the netns default route and host policy routing.
const TABLE: u32 = 201;

/// Policy rule preferences for host-side routing.
const PREF_TS_PEERS: u32 = 5190;
const PREF_TS_LAN: u32 = 5191;
const PREF_TS_EXIT: u32 = 5200;
const PREF_TS_UNREACHABLE: u32 = 5201;

/// The physical uplink interface on the Lubmi box.
const UPLINK: &str = "wlp3s0";

/// Where non-secret state metadata lives.
const STATE_DIR: &str = "/run/lucinavpn-gw";
const STATE_FILE: &str = "/run/lucinavpn-gw/state.json";

/// The Tailscale interface name (never touched by this binary).
const TAILSCALE_IF: &str = "tailscale0";

// ---------------------------------------------------------------------------
// JSON output types
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct GwStatus {
    state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    verified_ip: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    verified_country: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    requested_country: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    requested_ip_type: Option<String>,
    shared_exit_note: &'static str,
}

#[derive(Serialize)]
struct CountryEntry {
    code: String,
    name: String,
}

#[derive(Serialize)]
struct CountriesResponse {
    ip_type: String,
    countries: Vec<CountryEntry>,
}

#[derive(Serialize)]
struct LoginRequired {
    state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    auth_url: Option<String>,
}

// ---------------------------------------------------------------------------
// Pure functions (testable without root)
// ---------------------------------------------------------------------------

/// Validates a country code: exactly 2 ASCII letters, returned uppercased.
fn validate_country(cc: &str) -> Result<String, String> {
    let bytes = cc.as_bytes();
    if bytes.len() != 2 || !bytes.iter().all(|b| b.is_ascii_alphabetic()) {
        return Err(format!("'{cc}' is not a valid two-letter country code"));
    }
    Ok(cc.to_uppercase())
}

/// Validates the ip-type argument.
fn validate_ip_type(ip_type: &str) -> Result<&'static str, String> {
    match ip_type {
        "residential" => Ok("residential"),
        "hosting" => Ok("hosting"),
        other => Err(format!("'{other}' is not a valid ip-type (expected 'residential' or 'hosting')")),
    }
}

/// Parses the two-column `mystvpn countries` table output.
///
/// Expected format: lines of `CODE  COUNTRY` where CODE is exactly 2 uppercase ASCII letters.
/// Blank lines and header-like lines are skipped.
fn parse_countries_table(output: &str) -> Vec<CountryEntry> {
    output
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                return None;
            }
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            if parts.len() < 2 {
                return None;
            }
            let code = parts[0];
            if code.len() != 2 || !code.bytes().all(|b| b.is_ascii_uppercase()) {
                return None;
            }
            Some(CountryEntry {
                code: code.to_string(),
                name: parts[1..].join(" "),
            })
        })
        .collect()
}

/// Parses `ipinfo.io/json` response to extract IP and country.
fn parse_ipinfo(raw: &str) -> Option<(String, String)> {
    let v: Value = serde_json::from_str(raw).ok()?;
    let ip = v.get("ip")?.as_str()?.to_string();
    let country = v.get("country")?.as_str()?.to_string();
    Some((ip, country))
}

/// Detects whether `mystvpn` output indicates an authentication/login requirement.
fn is_login_required(output: &str) -> bool {
    let lower = output.to_lowercase();
    lower.contains("401")
        || lower.contains("not authenticated")
        || lower.contains("sign in")
        || lower.contains("login required")
        || lower.contains("unauthorized")
        || lower.contains("authentication required")
}

/// Extracts an `https://...` URL from mystvpn auth output, redacting anything that is not a URL.
fn extract_auth_url(output: &str) -> Option<String> {
    for line in output.lines() {
        let trimmed = line.trim();
        if let Some(pos) = trimmed.find("https://") {
            let url_part = &trimmed[pos..];
            let url: String = url_part
                .chars()
                .take_while(|c| !c.is_whitespace())
                .collect();
            if url.len() > 8 {
                return Some(url);
            }
        }
    }
    None
}

/// Builds the `ip netns exec` command for running a command inside the netns.
fn netns_cmd(ns: &str, cmd: &str, args: &[&str]) -> Vec<String> {
    let mut v = vec!["ip".to_string(), "netns".to_string(), "exec".to_string(), ns.to_string()];
    v.push(cmd.to_string());
    v.extend(args.iter().map(|a| a.to_string()));
    v
}

/// Interface-name prefixes identifying the Mysterium WireGuard tunnel.
///
/// `mystvpn` 0.3.2 creates `mvpn-<digits>` (e.g. `mvpn-3617292637`); older builds used `myst*`,
/// and a manual tunnel would be `wg*`. Matching only `myst`/`wg` misses the 0.3.2 name entirely.
const WG_IFACE_PREFIXES: &[&str] = &["mvpn-", "myst", "wg"];

/// True if an interface name belongs to the Mysterium WireGuard tunnel.
fn is_wg_iface_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    WG_IFACE_PREFIXES.iter().copied().any(|prefix| lower.starts_with(prefix))
}

/// Extracts the interface name from one `ip -o link show` line.
///
/// Lines look like `7: mvpn-3617292637: <POINTOPOINT,MULTICAST,NOARP,UP,LOWER_UP> mtu 1420 ...`;
/// a veth reports its peer link in the same slot (`2: veth-ln-b@if6: <...>`), so the name ends at
/// the first `:` or `@`.
fn link_name(line: &str) -> Option<&str> {
    let (_, after_index) = line.split_once(": ")?;
    let name = after_index
        .split(|c: char| c == ':' || c == '@')
        .next()?
        .trim();
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

/// True if an `ip -o link show` line reports a link able to carry traffic.
///
/// A running WireGuard interface reports `state UNKNOWN`, not `state UP`.
fn link_is_up(line: &str) -> bool {
    line.contains("state UP") || line.contains("state UNKNOWN")
}

/// Finds the Mysterium WireGuard interface in `ip -o link show` output, if one is up.
fn find_wg_iface(output: &str) -> Option<String> {
    output.lines().find_map(|line| {
        let name = link_name(line)?;
        if is_wg_iface_name(name) && link_is_up(line) {
            Some(name.to_string())
        } else {
            None
        }
    })
}

/// Combines captured stdout and stderr into the single string callers report and parse.
///
/// Success returns stdout alone, so `ipinfo.io` JSON and the `mystvpn countries` table stay parseable.
/// Failure appends stderr, because `mystvpn` and `curl` write the reason there: reporting only stdout
/// produced messages like `mystvpn connect failed (exit 1): ` with nothing after the colon.
fn merge_streams(code: i32, stdout: &str, stderr: &str) -> String {
    let stderr = stderr.trim();
    if code == 0 || stderr.is_empty() {
        return stdout.to_string();
    }
    let stdout = stdout.trim();
    if stdout.is_empty() {
        stderr.to_string()
    } else {
        format!("{stdout}\n{stderr}")
    }
}

// ---------------------------------------------------------------------------
// Process execution helpers
// ---------------------------------------------------------------------------

/// Runs a command, returns (status_code, output). Never panics on IO errors; returns (-1, error_msg).
///
/// `output` is stdout on success and stdout+stderr on failure (see [`merge_streams`]).
fn run_cmd(program: &str, args: &[String]) -> (i32, String) {
    let output = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output();

    match output {
        Ok(o) => {
            let code = o.status.code().unwrap_or(-1);
            let stdout = String::from_utf8_lossy(&o.stdout).to_string();
            let stderr = String::from_utf8_lossy(&o.stderr).to_string();
            (code, merge_streams(code, &stdout, &stderr))
        }
        Err(e) => (-1, format!("failed to run {program}: {e}")),
    }
}

/// Runs a command inside the netns. Returns (status_code, stdout+stderr on failure).
fn run_in_ns(ns: &str, program: &str, args: &[&str]) -> (i32, String) {
    let full_args = netns_cmd(ns, program, args);
    // `netns_cmd` returns ["ip", "netns", "exec", ns, program, ...args]; the leading "ip"
    // is the program for Command::new, so pass only the rest to avoid "ip ip netns exec ...".
    run_cmd("ip", &full_args[1..])
}

/// Runs `mystvpn` inside the netns with given subcommand and args.
fn mystvpn_in_ns(subcommand: &str, args: &[&str]) -> (i32, String) {
    let mut all = vec![subcommand];
    all.extend_from_slice(args);
    run_in_ns(NS, "mystvpn", &all)
}

// ---------------------------------------------------------------------------
// iptables helpers (idempotent: check before add)
// ---------------------------------------------------------------------------

/// Builds the argument vector for an `iptables`/`ip6tables` invocation, WITHOUT the binary name.
///
/// Produces:
/// - If `table == Some(t)`: `["-t", t, op, chain, ...rules]`
/// - If `table == None`:    `[op, chain, ...rules]`
///
/// The binary name (`iptables`/`ip6tables`) is intentionally NOT included; the caller passes it
/// separately to `Command::new` (via `run_cmd` / `run_in_ns`).
fn iptables_argv(table: Option<&str>, op: &str, chain: &str, rules: &[&str]) -> Vec<String> {
    let mut argv = Vec::new();
    if let Some(t) = table {
        argv.push("-t".to_string());
        argv.push(t.to_string());
    }
    argv.push(op.to_string());
    argv.push(chain.to_string());
    argv.extend(rules.iter().map(|r| r.to_string()));
    argv
}

/// Adds an iptables rule if it does not already exist (`-C || -A`).
fn iptables_add(table: Option<&str>, chain: &str, rules: &[&str]) {
    let check = iptables_argv(table, "-C", chain, rules);
    let (code, _) = run_cmd("iptables", &check);
    if code != 0 {
        let add = iptables_argv(table, "-A", chain, rules);
        let _ = run_cmd("iptables", &add);
    }
}

/// Removes an iptables rule if it exists.
fn iptables_del(table: Option<&str>, chain: &str, rules: &[&str]) {
    let del = iptables_argv(table, "-D", chain, rules);
    let _ = run_cmd("iptables", &del);
}

/// Inserts an ip6tables rule at position 1 if it does not already exist.
fn ip6tables_insert(chain: &str, rules: &[&str]) {
    let check = iptables_argv(None, "-C", chain, rules);
    let (code, _) = run_cmd("ip6tables", &check);
    if code != 0 {
        let ins = iptables_argv(None, "-I", chain, rules);
        let _ = run_cmd("ip6tables", &ins);
    }
}

/// Removes an ip6tables rule if it exists.
fn ip6tables_del(chain: &str, rules: &[&str]) {
    let del = iptables_argv(None, "-D", chain, rules);
    let _ = run_cmd("ip6tables", &del);
}

// ---------------------------------------------------------------------------
// ip command helpers
// ---------------------------------------------------------------------------

/// Runs an `ip` command in the root namespace.
fn ip_cmd(args: &[&str]) -> (i32, String) {
    let full: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    run_cmd("ip", &full)
}

/// Runs an `ip` command inside the netns.
fn ip_cmd_ns(ns: &str, args: &[&str]) -> (i32, String) {
    let full = netns_cmd(ns, "ip", args);
    // `netns_cmd` returns ["ip", "netns", "exec", ns, "ip", ...args]; drop the leading "ip"
    // (it is the program for Command::new) to avoid "ip ip netns exec ...".
    run_cmd("ip", &full[1..])
}

// ---------------------------------------------------------------------------
// Subcommand implementations
// ---------------------------------------------------------------------------

/// Creates the `lucinavpn` netns + veth pair, configures addresses, DNS, routing, NAT, and kill-switch.
fn do_up() -> Value {
    // Create netns (idempotent: `ip netns add` fails if it exists, which is fine)
    let _ = ip_cmd(&["netns", "add", NS]);

    // Create veth pair
    let _ = ip_cmd(&["link", "add", VETH_A, "type", "veth", "peer", "name", VETH_B]);

    // Move b side into netns
    let _ = ip_cmd(&["link", "set", VETH_B, "netns", NS]);

    // Set addresses
    let _ = ip_cmd(&["addr", "replace", ROOT_IP, "dev", VETH_A]);
    let _ = ip_cmd_ns(NS, &["addr", "replace", NS_IP, "dev", VETH_B]);

    // Bring interfaces up. Loopback must be up inside the netns or `mystvpn` cannot bind the
    // 127.0.0.1 control socket every later subcommand talks to.
    let _ = ip_cmd_ns(NS, &["link", "set", "lo", "up"]);
    let _ = ip_cmd(&["link", "set", VETH_A, "up"]);
    let _ = ip_cmd_ns(NS, &["link", "set", VETH_B, "up"]);

    // Set resolv.conf inside netns
    let ns_resolv = format!("/etc/netns/{NS}/resolv.conf");
    if let Some(parent) = Path::new(&ns_resolv).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(ns_resolv, "nameserver 1.1.1.1\nnameserver 9.9.9.9\n");

    // Default route inside netns via root side
    let _ = ip_cmd_ns(NS, &["route", "replace", "default", "via", ROOT_ADDR, "dev", VETH_B]);

    // `mystvpn` 0.3.2 installs split CIDR routes covering 0.0.0.0/0, and `96.0.0.0/4` sweeps the
    // whole Tailscale CGNAT range into `mvpn-*`. Reply packets for a Tailscale client then leave
    // through the tunnel and never reach it. The /10 is longer than the /4, so it wins.
    let _ = ip_cmd_ns(NS, &["route", "replace", "100.64.0.0/10", "via", ROOT_ADDR, "dev", VETH_B]);

    // Enable IP forwarding inside netns
    let _ = std::fs::write(format!("/proc/sys/net/ipv4/ip_forward"), "1");
    // Also via sysctl for persistence within the ns
    let _ = run_in_ns(NS, "sysctl", &["-w", "net.ipv4.ip_forward=1"]);

    // Host NAT: MASQUERADE for netns subnet going out the uplink
    iptables_add(
        Some("nat"),
        "POSTROUTING",
        &["-s", SUBNET, "-o", UPLINK, "-j", "MASQUERADE"],
    );

    // Host FORWARD accept in both directions. The `-i` rule alone lets requests in but the host's
    // `-P FORWARD DROP` discards every reply on its way back out veth-ln-a, which leaves
    // `lucinavpn` connected to nothing.
    iptables_add(None, "FORWARD", &["-i", VETH_A, "-j", "ACCEPT"]);
    iptables_add(None, "FORWARD", &["-o", VETH_A, "-j", "ACCEPT"]);

    // Kill-switch inside lucinavpn netns:
    // Default DROP on FORWARD (IPv4 and IPv6)
    let _ = run_in_ns(NS, "iptables", &["-P", "FORWARD", "DROP"]);
    let _ = run_in_ns(NS, "ip6tables", &["-P", "FORWARD", "DROP"]);

    // Allow traffic going out the WireGuard interface (NOT back out veth-ln-b)
    iptables_add_in_ns(None, "FORWARD", &["-i", VETH_B, "!", "-o", VETH_B, "-j", "ACCEPT"]);
    ip6tables_add_in_ns("FORWARD", &["-i", VETH_B, "!", "-o", VETH_B, "-j", "ACCEPT"]);

    // Allow established/related connections
    iptables_add_in_ns(None, "FORWARD", &["-m", "conntrack", "--ctstate", "ESTABLISHED,RELATED", "-j", "ACCEPT"]);
    ip6tables_add_in_ns("FORWARD", &["-m", "conntrack", "--ctstate", "ESTABLISHED,RELATED", "-j", "ACCEPT"]);

    // NAT forwarded client traffic out the WireGuard interface (not back out veth-ln-b)
    iptables_add_in_ns(Some("nat"), "POSTROUTING", &["!", "-o", VETH_B, "-j", "MASQUERADE"]);

    json!({
        "state": "up",
        "namespace": NS,
        "subnet": SUBNET,
        "root_ip": ROOT_IP,
        "ns_ip": NS_IP,
    })
}

/// Adds an iptables rule inside the netns (idempotent).
fn iptables_add_in_ns(table: Option<&str>, chain: &str, rules: &[&str]) {
    let check = iptables_argv(table, "-C", chain, rules);
    let check_refs: Vec<&str> = check.iter().map(|s| s.as_str()).collect();
    let (code, _) = run_in_ns(NS, "iptables", &check_refs);
    if code != 0 {
        let add = iptables_argv(table, "-A", chain, rules);
        let add_refs: Vec<&str> = add.iter().map(|s| s.as_str()).collect();
        let _ = run_in_ns(NS, "iptables", &add_refs);
    }
}

/// Adds an ip6tables rule inside the netns (idempotent).
fn ip6tables_add_in_ns(chain: &str, rules: &[&str]) {
    let check = iptables_argv(None, "-C", chain, rules);
    let check_refs: Vec<&str> = check.iter().map(|s| s.as_str()).collect();
    let (code, _) = run_in_ns(NS, "ip6tables", &check_refs);
    if code != 0 {
        let add = iptables_argv(None, "-A", chain, rules);
        let add_refs: Vec<&str> = add.iter().map(|s| s.as_str()).collect();
        let _ = run_in_ns(NS, "ip6tables", &add_refs);
    }
}

/// Tears down the `lucinavpn` netns and veth pair. NEVER touches cmvpn, veth-cm-a, 10.200.0.0/30, or tailscale0.
fn do_down() -> Value {
    // Disconnect mystvpn inside netns (ignore errors if already disconnected)
    let _ = run_in_ns(NS, "mystvpn", &["disconnect"]);

    // Remove host policy routing rules (pref 5190..5201)
    for pref in [PREF_TS_PEERS, PREF_TS_LAN, PREF_TS_EXIT, PREF_TS_UNREACHABLE] {
        let pref_str = pref.to_string();
        let _ = ip_cmd(&["rule", "del", "pref", &pref_str]);
    }

    // Remove host IPv6 forward reject rule
    ip6tables_del("FORWARD", &["-i", TAILSCALE_IF, "!", "-o", TAILSCALE_IF, "-j", "REJECT", "--reject-with", "icmp6-adm-prohibited"]);

    // Remove the host-side rules `do_up` added: deleting the namespace does not undo root-namespace
    // iptables, and a stale MASQUERADE/FORWARD pair would outlive the netns it was built for.
    iptables_del(None, "FORWARD", &["-i", VETH_A, "-j", "ACCEPT"]);
    iptables_del(None, "FORWARD", &["-o", VETH_A, "-j", "ACCEPT"]);
    iptables_del(Some("nat"), "POSTROUTING", &["-s", SUBNET, "-o", UPLINK, "-j", "MASQUERADE"]);

    // Remove veth-ln-a from root ns (this also removes the peer in the netns)
    let _ = ip_cmd(&["link", "del", VETH_A]);

    // Remove the netns
    let _ = ip_cmd(&["netns", "del", NS]);

    json!({
        "state": "down",
        "namespace": NS,
    })
}

/// Enables host policy routing for Tailscale exit-node traffic through `lucinavpn`.
fn enable_host_policy_routing() {
    let table_str = TABLE.to_string();

    // Table 201: default via the netns side
    let _ = ip_cmd(&[
        "route", "replace", "default", "via", "10.201.0.2", "dev", VETH_A, "table", &table_str,
    ]);

    // Policy rules (idempotent: delete then add)

    let p5190 = PREF_TS_PEERS.to_string();
    let _ = ip_cmd(&["rule", "del", "pref", &p5190]);
    let _ = ip_cmd(&[
        "rule", "add", "pref", &p5190,
        "iif", TAILSCALE_IF,
        "to", "100.64.0.0/10",
        "lookup", "main",
    ]);

    let p5191 = PREF_TS_LAN.to_string();
    let _ = ip_cmd(&["rule", "del", "pref", &p5191]);
    let _ = ip_cmd(&[
        "rule", "add", "pref", &p5191,
        "iif", TAILSCALE_IF,
        "to", "192.168.178.0/24",
        "lookup", "main",
    ]);

    let p5200 = PREF_TS_EXIT.to_string();
    let _ = ip_cmd(&["rule", "del", "pref", &p5200]);
    let _ = ip_cmd(&[
        "rule", "add", "pref", &p5200,
        "iif", TAILSCALE_IF,
        "lookup", &table_str,
    ]);

    let p5201 = PREF_TS_UNREACHABLE.to_string();
    let _ = ip_cmd(&["rule", "del", "pref", &p5201]);
    let _ = ip_cmd(&[
        "rule", "add", "pref", &p5201,
        "iif", TAILSCALE_IF,
        "unreachable",
    ]);

    // Host IPv6 leak prevention: reject non-Tailscale forwarded IPv6 from tailscale0
    ip6tables_insert("FORWARD", &["-i", TAILSCALE_IF, "!", "-o", TAILSCALE_IF, "-j", "REJECT", "--reject-with", "icmp6-adm-prohibited"]);
}

/// Disables host policy routing (removes pref 5190..5201 rules and IPv6 reject).
fn disable_host_policy_routing() {
    for pref in [PREF_TS_PEERS, PREF_TS_LAN, PREF_TS_EXIT, PREF_TS_UNREACHABLE] {
        let pref_str = pref.to_string();
        let _ = ip_cmd(&["rule", "del", "pref", &pref_str]);
    }
    ip6tables_del("FORWARD", &["-i", TAILSCALE_IF, "!", "-o", TAILSCALE_IF, "-j", "REJECT", "--reject-with", "icmp6-adm-prohibited"]);
}

/// Writes non-secret state metadata to /run/lucinavpn-gw/state.json.
fn write_state(enabled: bool, country: Option<&str>, ip_type: Option<&str>) {
    let _ = std::fs::create_dir_all(STATE_DIR);
    let state = json!({
        "enabled": enabled,
        "requested_country": country,
        "requested_ip_type": ip_type,
    });
    let _ = std::fs::write(STATE_FILE, serde_json::to_string_pretty(&state).unwrap_or_default());
}

/// Reads state from /run/lucinavpn-gw/state.json.
fn read_state() -> Value {
    match std::fs::read_to_string(STATE_FILE) {
        Ok(s) => serde_json::from_str(&s).unwrap_or(json!({})),
        Err(_) => json!({}),
    }
}

/// Checks if the Mysterium WireGuard interface (`mvpn-<digits>` on mystvpn 0.3.2) is up in the netns.
fn wg_interface_up() -> bool {
    let (code, output) = run_in_ns(NS, "ip", &["-o", "link", "show"]);
    code == 0 && find_wg_iface(&output).is_some()
}

/// Verifies the public exit IP by running curl inside the netns.
fn verify_public_ip(timeout_secs: u64) -> Option<(String, String)> {
    let timeout_str = timeout_secs.to_string();
    let (code, output) = run_in_ns(
        NS,
        "curl",
        &["-4", "-sS", "--max-time", &timeout_str, "https://ipinfo.io/json"],
    );
    if code != 0 {
        return None;
    }
    parse_ipinfo(&output)
}

/// The `connect` subcommand.
fn do_connect(country: &str, ip_type: &str) -> Value {
    let cc = match validate_country(country) {
        Ok(v) => v,
        Err(e) => return json!({ "state": "error", "error": e }),
    };
    let itype = match validate_ip_type(ip_type) {
        Ok(v) => v.to_string(),
        Err(e) => return json!({ "state": "error", "error": e }),
    };

    // Bring up the netns
    let _up = do_up();

    // Enable host policy routing and IPv6 block
    enable_host_policy_routing();

    // Write state
    write_state(true, Some(&cc), Some(&itype));

    // Connect mystvpn inside the netns
    let (code, output) = mystvpn_in_ns("connect", &["--country", &cc, "--ip-type", &itype]);

    // Check for login/auth requirement
    if is_login_required(&output) {
        write_state(false, None, None);
        disable_host_policy_routing();
        return json!({
            "state": "login_required",
            "message": "mystvpn requires authentication",
        });
    }

    if code != 0 {
        write_state(false, None, None);
        disable_host_policy_routing();
        return json!({
            "state": "error",
            "error": format!("mystvpn connect failed (exit {code}): {}", output.trim()),
        });
    }

    // `mystvpn connect` rewrites the routing table, so the CGNAT override from `do_up` is gone and
    // must be reinstalled before any Tailscale client can get a reply.
    let _ = ip_cmd_ns(NS, &["route", "replace", "100.64.0.0/10", "via", ROOT_ADDR, "dev", VETH_B]);

    // Verify: WireGuard interface must be up AND public IP check must succeed
    if !wg_interface_up() {
        write_state(false, None, None);
        disable_host_policy_routing();
        return json!({
            "state": "error",
            "error": "mystvpn reported success but no WireGuard interface (mvpn-<digits>) is up in the netns",
        });
    }

    match verify_public_ip(8) {
        Some((ip, verified_country)) => {
            json!({
                "state": "connected_verified",
                "requested_country": cc,
                "requested_ip_type": itype,
                "verified_ip": ip,
                "verified_country": verified_country,
            })
        }
        None => {
            // WireGuard is up but we couldn't verify the public IP (network hiccup, etc.)
            json!({
                "state": "connecting",
                "requested_country": cc,
                "requested_ip_type": itype,
                "note": "WireGuard interface is up but public IP verification timed out",
            })
        }
    }
}

/// The `disconnect` subcommand.
fn do_disconnect() -> Value {
    // Disconnect mystvpn inside netns
    let _ = run_in_ns(NS, "mystvpn", &["disconnect"]);

    // Remove host policy rules and IPv6 reject
    disable_host_policy_routing();

    // Update state
    write_state(false, None, None);

    json!({
        "state": "off",
    })
}

/// The `status` subcommand.
fn do_status() -> Value {
    let state_file = read_state();
    let requested_country = state_file.get("requested_country").and_then(Value::as_str).map(String::from);
    let requested_ip_type = state_file.get("requested_ip_type").and_then(Value::as_str).map(String::from);

    // Check if netns exists
    let ns_exists = Path::new("/var/run/netns/lucinavpn").exists() || Path::new("/run/netns/lucinavpn").exists();

    if !ns_exists {
        return GwStatus {
            state: "off",
            verified_ip: None,
            verified_country: None,
            requested_country: None,
            requested_ip_type: None,
            shared_exit_note: SHARED_EXIT_NOTE,
        }
        .into_json();
    }

    // Check WireGuard interface (same detector as `connect`, so both agree on the mvpn-<digits> name)
    let wg_up = wg_interface_up();

    // Check mystvpn status
    let (myst_code, myst_output) = run_in_ns(NS, "mystvpn", &["status"]);

    // Determine state
    let (state, verified_ip, verified_country) = if !wg_up {
        if is_login_required(&myst_output) {
            ("login_required", None, None)
        } else if myst_code != 0 && myst_output.contains("not connected") {
            ("off", None, None)
        } else if myst_output.to_lowercase().contains("connecting")
            || myst_output.to_lowercase().contains("handshaking")
        {
            ("connecting", None, None)
        } else if myst_code != 0 {
            ("error", None, None)
        } else {
            ("off", None, None)
        }
    } else {
        // WireGuard is up: verify public IP
        match verify_public_ip(6) {
            Some((ip, country)) => ("connected_verified", Some(ip), Some(country)),
            None => ("reconnecting", None, None),
        }
    };

    GwStatus {
        state,
        verified_ip,
        verified_country,
        requested_country,
        requested_ip_type,
        shared_exit_note: SHARED_EXIT_NOTE,
    }
    .into_json()
}

/// The `countries` subcommand.
fn do_countries(ip_type: Option<&str>) -> Value {
    let itype = match ip_type {
        Some(t) => match validate_ip_type(t) {
            Ok(v) => v.to_string(),
            Err(e) => return json!({ "state": "error", "error": e }),
        },
        None => "residential".to_string(),
    };

    let (code, output) = mystvpn_in_ns("countries", &["--ip-type", &itype]);

    if is_login_required(&output) {
        return LoginRequired {
            state: "login_required",
            auth_url: extract_auth_url(&output),
        }
        .into_json();
    }

    if code != 0 {
        return json!({
            "state": "error",
            "error": format!("mystvpn countries failed (exit {code}): {}", output.trim()),
        });
    }

    let countries = parse_countries_table(&output);
    CountriesResponse {
        ip_type: itype,
        countries,
    }
    .into_json()
}

/// The `auth-start` subcommand.
fn do_auth_start() -> Value {
    // Run mystvpn auth briefly to capture the URL
    let (code, output) = run_in_ns(NS, "mystvpn", &["auth"]);

    let url = extract_auth_url(&output);

    if code != 0 && url.is_none() && !is_login_required(&output) {
        return json!({
            "state": "error",
            "error": format!("mystvpn auth failed (exit {code}): {}", output.trim()),
        });
    }

    LoginRequired {
        state: "login_required",
        auth_url: url,
    }
    .into_json()
}

// ---------------------------------------------------------------------------
// Serialization helpers
// ---------------------------------------------------------------------------

const SHARED_EXIT_NOTE: &str = "All Tailscale clients routed through lubmipc share this single Mysterium exit.";

trait IntoJson {
    fn into_json(self) -> Value;
}

impl IntoJson for GwStatus {
    fn into_json(self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

impl IntoJson for CountriesResponse {
    fn into_json(self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

impl IntoJson for LoginRequired {
    fn into_json(self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

// ---------------------------------------------------------------------------
// CLI entry point
// ---------------------------------------------------------------------------

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.is_empty() {
        eprintln!("usage: lucinavpn-gw <up|down|connect|disconnect|status|countries|auth-start>");
        std::process::exit(2);
    }

    let result = match args[0].as_str() {
        "up" => do_up(),
        "down" => do_down(),
        "connect" => {
            let country = get_flag_value(&args, "--country");
            let ip_type = get_flag_value(&args, "--ip-type");
            match (country, ip_type) {
                (Some(cc), Some(it)) => do_connect(&cc, &it),
                _ => {
                    eprintln!("connect requires --country <CC> and --ip-type <residential|hosting>");
                    std::process::exit(2);
                }
            }
        }
        "disconnect" => do_disconnect(),
        "status" => do_status(),
        "countries" => {
            let ip_type = get_flag_value(&args, "--ip-type");
            do_countries(ip_type.as_deref())
        }
        "auth-start" => do_auth_start(),
        other => {
            eprintln!("unknown subcommand: {other}");
            eprintln!("usage: lucinavpn-gw <up|down|connect|disconnect|status|countries|auth-start>");
            std::process::exit(2);
        }
    };

    println!("{}", serde_json::to_string_pretty(&result).unwrap_or_default());
}

/// Extracts the value following a `--flag` in the argument list.
fn get_flag_value(args: &[String], flag: &str) -> Option<String> {
    let pos = args.iter().position(|a| a == flag)?;
    args.get(pos + 1).cloned()
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn country_code_validation_accepts_valid_codes() {
        assert_eq!(validate_country("DE").unwrap(), "DE");
        assert_eq!(validate_country("de").unwrap(), "DE");
        assert_eq!(validate_country("it").unwrap(), "IT");
        assert_eq!(validate_country("Fr").unwrap(), "FR");
    }

    #[test]
    fn country_code_validation_rejects_invalid() {
        assert!(validate_country("").is_err());
        assert!(validate_country("d").is_err());
        assert!(validate_country("usa").is_err());
        assert!(validate_country("d1").is_err());
        assert!(validate_country("de ").is_err());
        assert!(validate_country(" d").is_err());
        assert!(validate_country("it; rm -rf").is_err());
        assert!(validate_country("\u{1f1e9}\u{1f1f9}").is_err());
    }

    #[test]
    fn ip_type_validation() {
        assert_eq!(validate_ip_type("residential").unwrap(), "residential");
        assert_eq!(validate_ip_type("hosting").unwrap(), "hosting");
        assert!(validate_ip_type("datacenter").is_err());
        assert!(validate_ip_type("").is_err());
        assert!(validate_ip_type("RESIDENTIAL").is_err());
    }

    #[test]
    fn parse_countries_table_basic() {
        let output = "\
DE  Germany
FR  France
IT  Italy
NL  Netherlands
";
        let countries = parse_countries_table(output);
        assert_eq!(countries.len(), 4);
        assert_eq!(countries[0].code, "DE");
        assert_eq!(countries[0].name, "Germany");
        assert_eq!(countries[1].code, "FR");
        assert_eq!(countries[1].name, "France");
        assert_eq!(countries[2].code, "IT");
        assert_eq!(countries[2].name, "Italy");
        assert_eq!(countries[3].code, "NL");
        assert_eq!(countries[3].name, "Netherlands");
    }

    #[test]
    fn parse_countries_table_skips_malformed_lines() {
        let output = "\
CODE  COUNTRY
DE  Germany
x  not two letters
USA  three letters
12  digits
FR  France
";
        let countries = parse_countries_table(output);
        assert_eq!(countries.len(), 2);
        assert_eq!(countries[0].code, "DE");
        assert_eq!(countries[1].code, "FR");
    }

    #[test]
    fn parse_countries_table_handles_extra_spaces() {
        let output = "DE    Germany\n";
        let countries = parse_countries_table(output);
        assert_eq!(countries.len(), 1);
        assert_eq!(countries[0].name, "Germany");
    }

    #[test]
    fn parse_ipinfo_success() {
        let raw = r#"{"ip":"1.2.3.4","country":"DE","city":"Berlin"}"#;
        let (ip, country) = parse_ipinfo(raw).unwrap();
        assert_eq!(ip, "1.2.3.4");
        assert_eq!(country, "DE");
    }

    #[test]
    fn parse_ipinfo_missing_fields() {
        assert!(parse_ipinfo(r#"{"ip":"1.2.3.4"}"#).is_none());
        assert!(parse_ipinfo(r#"{"country":"DE"}"#).is_none());
        assert!(parse_ipinfo("not json").is_none());
        assert!(parse_ipinfo("").is_none());
    }

    #[test]
    fn login_required_detection() {
        assert!(is_login_required("HTTP 401 Unauthorized"));
        assert!(is_login_required("Error: not authenticated, please sign in"));
        assert!(is_login_required("login required to continue"));
        assert!(is_login_required("authentication required"));
        assert!(is_login_required("401"));
        assert!(!is_login_required("connected successfully"));
        assert!(!is_login_required(""));
    }

    #[test]
    fn extract_auth_url_finds_https_url() {
        let output = "Please visit https://auth.mysterium.network/verify?token=abc123 to approve\n";
        assert_eq!(
            extract_auth_url(output).unwrap(),
            "https://auth.mysterium.network/verify?token=abc123"
        );
    }

    #[test]
    fn extract_auth_url_no_url() {
        assert!(extract_auth_url("no url here").is_none());
        assert!(extract_auth_url("").is_none());
    }

    #[test]
    fn status_json_serialization() {
        let status = GwStatus {
            state: "connected_verified",
            verified_ip: Some("1.2.3.4".to_string()),
            verified_country: Some("DE".to_string()),
            requested_country: Some("DE".to_string()),
            requested_ip_type: Some("residential".to_string()),
            shared_exit_note: SHARED_EXIT_NOTE,
        };
        let v = status.into_json();
        assert_eq!(v["state"], "connected_verified");
        assert_eq!(v["verified_ip"], "1.2.3.4");
        assert_eq!(v["verified_country"], "DE");
        assert_eq!(v["requested_country"], "DE");
        assert_eq!(v["requested_ip_type"], "residential");
        assert_eq!(v["shared_exit_note"], SHARED_EXIT_NOTE);
    }

    #[test]
    fn status_json_omits_none_fields() {
        let status = GwStatus {
            state: "off",
            verified_ip: None,
            verified_country: None,
            requested_country: None,
            requested_ip_type: None,
            shared_exit_note: SHARED_EXIT_NOTE,
        };
        let v = status.into_json();
        assert_eq!(v["state"], "off");
        assert!(v.get("verified_ip").is_none());
        assert!(v.get("verified_country").is_none());
        assert!(v.get("requested_country").is_none());
        assert!(v.get("requested_ip_type").is_none());
        assert_eq!(v["shared_exit_note"], SHARED_EXIT_NOTE);
    }

    #[test]
    fn countries_response_serialization() {
        let resp = CountriesResponse {
            ip_type: "residential".to_string(),
            countries: vec![
                CountryEntry { code: "DE".into(), name: "Germany".into() },
                CountryEntry { code: "FR".into(), name: "France".into() },
            ],
        };
        let v = resp.into_json();
        assert_eq!(v["ip_type"], "residential");
        assert_eq!(v["countries"].as_array().unwrap().len(), 2);
        assert_eq!(v["countries"][0]["code"], "DE");
        assert_eq!(v["countries"][0]["name"], "Germany");
    }

    #[test]
    fn login_required_serialization() {
        let lr = LoginRequired {
            state: "login_required",
            auth_url: Some("https://auth.example.com/x".to_string()),
        };
        let v = lr.into_json();
        assert_eq!(v["state"], "login_required");
        assert_eq!(v["auth_url"], "https://auth.example.com/x");

        let no_url = LoginRequired {
            state: "login_required",
            auth_url: None,
        };
        let v2 = no_url.into_json();
        assert!(v2.get("auth_url").is_none());
    }

    #[test]
    fn netns_cmd_builds_correct_argv() {
        let args = netns_cmd(NS, "mystvpn", &["connect", "--country", "DE"]);
        assert_eq!(args, vec![
            "ip", "netns", "exec", NS, "mystvpn", "connect", "--country", "DE"
        ]);
    }

    #[test]
    fn netns_cmd_tail_starts_with_netns() {
        // run_in_ns / ip_cmd_ns pass `&netns_cmd(...)[1..]` to Command::new("ip"), so the tail
        // must start with "netns" (never a duplicated "ip").
        let full = netns_cmd(NS, "mystvpn", &["connect"]);
        assert!(full[0] == "ip");
        assert_eq!(full[1..][0], "netns");

        let ip_full = netns_cmd(NS, "ip", &["-o", "link", "show"]);
        assert_eq!(ip_full[1..][0], "netns");
    }

    #[test]
    fn iptables_argv_with_table() {
        let argv = iptables_argv(
            Some("nat"),
            "-A",
            "POSTROUTING",
            &["-s", SUBNET, "-o", UPLINK, "-j", "MASQUERADE"],
        );
        assert_eq!(
            argv,
            vec![
                "-t", "nat", "-A", "POSTROUTING",
                "-s", SUBNET, "-o", UPLINK, "-j", "MASQUERADE"
            ]
        );
    }

    #[test]
    fn iptables_argv_without_table() {
        let argv = iptables_argv(None, "-C", "FORWARD", &["-i", VETH_A, "-j", "ACCEPT"]);
        assert_eq!(argv, vec!["-C", "FORWARD", "-i", VETH_A, "-j", "ACCEPT"]);
    }

    #[test]
    fn iptables_argv_never_contains_binary_name() {
        // The helper must never embed the binary name; callers pass it to Command::new.
        let with_table = iptables_argv(Some("filter"), "-D", "FORWARD", &[]);
        let without_table = iptables_argv(None, "-I", "FORWARD", &["-j", "REJECT"]);
        assert!(!with_table.iter().any(|s| s == "iptables" || s == "ip6tables"));
        assert!(!without_table.iter().any(|s| s == "iptables" || s == "ip6tables"));
    }

    #[test]
    fn iptables_argv_check_and_add_share_shape() {
        // -C and -A for the same rule differ only in the op position.
        let check = iptables_argv(Some("nat"), "-C", "POSTROUTING", &["-j", "MASQUERADE"]);
        let add = iptables_argv(Some("nat"), "-A", "POSTROUTING", &["-j", "MASQUERADE"]);
        assert_eq!(check, vec!["-t", "nat", "-C", "POSTROUTING", "-j", "MASQUERADE"]);
        assert_eq!(add, vec!["-t", "nat", "-A", "POSTROUTING", "-j", "MASQUERADE"]);
    }

    #[test]
    fn parse_countries_table_empty() {
        assert!(parse_countries_table("").is_empty());
        assert!(parse_countries_table("\n\n  \n").is_empty());
    }

    #[test]
    fn parse_ipinfo_non_string_fields() {
        // ip or country as non-string should fail gracefully
        assert!(parse_ipinfo(r#"{"ip":123,"country":"DE"}"#).is_none());
        assert!(parse_ipinfo(r#"{"ip":"1.2.3.4","country":42}"#).is_none());
    }

    /// Verbatim-shaped `ip netns exec lucinavpn ip -o link show` output from the live box: `mystvpn`
    /// 0.3.2 created `mvpn-3617292637` reporting `state UNKNOWN`, alongside an up loopback and the
    /// namespace end of the veth pair.
    const LIVE_NETNS_LINKS: &str = "\
1: lo: <LOOPBACK,UP,LOWER_UP> mtu 65536 qdisc noqueue state UNKNOWN mode DEFAULT group default qlen 1000 link/loopback 00:00:00:00:00:00 brd 00:00:00:00:00:00
6: veth-ln-b@if7: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 1500 qdisc noqueue state UP mode DEFAULT group default qlen 1000 link/ether 02:1a:2b:3c:4d:5e brd ff:ff:ff:ff:ff:ff link-netnsid 0
7: mvpn-3617292637: <POINTOPOINT,MULTICAST,NOARP,UP,LOWER_UP> mtu 1420 qdisc noqueue state UNKNOWN mode DEFAULT group default qlen 1000 link/none
";

    #[test]
    fn find_wg_iface_detects_the_mystvpn_0_3_2_interface_name() {
        assert_eq!(
            find_wg_iface(LIVE_NETNS_LINKS).as_deref(),
            Some("mvpn-3617292637")
        );
    }

    #[test]
    fn find_wg_iface_ignores_an_up_loopback_and_the_veth() {
        // `up` now brings lo up inside the netns, so an up link that is not the tunnel must not
        // be mistaken for a connected exit.
        let only_lo_and_veth = "\
1: lo: <LOOPBACK,UP,LOWER_UP> mtu 65536 qdisc noqueue state UNKNOWN mode DEFAULT group default qlen 1000 link/loopback 00:00:00:00:00:00 brd 00:00:00:00:00:00
6: veth-ln-b@if7: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 1500 qdisc noqueue state UP mode DEFAULT group default qlen 1000 link/ether 02:1a:2b:3c:4d:5e brd ff:ff:ff:ff:ff:ff link-netnsid 0
";
        assert_eq!(find_wg_iface(only_lo_and_veth), None);
    }

    #[test]
    fn find_wg_iface_skips_a_tunnel_interface_that_is_not_up() {
        let down = "7: mvpn-3617292637: <POINTOPOINT,MULTICAST,NOARP> mtu 1420 qdisc noop state DOWN mode DEFAULT group default qlen 1000 link/none\n";
        assert_eq!(find_wg_iface(down), None);
    }

    #[test]
    fn find_wg_iface_still_accepts_legacy_names() {
        assert_eq!(
            find_wg_iface("8: myst-42: <POINTOPOINT,UP> mtu 1420 state UNKNOWN mode DEFAULT group default\n").as_deref(),
            Some("myst-42")
        );
        assert_eq!(
            find_wg_iface("9: wg0: <POINTOPOINT,NOARP,UP,LOWER_UP> mtu 1420 state UNKNOWN mode DEFAULT group default\n").as_deref(),
            Some("wg0")
        );
    }

    #[test]
    fn find_wg_iface_is_case_insensitive_and_ignores_empty_output() {
        assert_eq!(
            find_wg_iface("7: MVPN-9: <POINTOPOINT,UP> mtu 1420 state UNKNOWN\n").as_deref(),
            Some("MVPN-9")
        );
        assert_eq!(find_wg_iface(""), None);
        assert_eq!(find_wg_iface("\n\n"), None);
    }

    #[test]
    fn is_wg_iface_name_accepts_tunnel_prefixes() {
        assert!(is_wg_iface_name("mvpn-3617292637"));
        assert!(is_wg_iface_name("myst-1"));
        assert!(is_wg_iface_name("wg0"));
    }

    #[test]
    fn is_wg_iface_name_rejects_every_other_interface_on_the_box() {
        for name in ["lo", "veth-ln-a", "veth-ln-b", "veth-cm-b", "tailscale0", "wlp3s0", "br-lan", ""] {
            assert!(!is_wg_iface_name(name), "{name} must not count as the tunnel");
        }
    }

    #[test]
    fn link_name_reads_only_the_interface_name() {
        assert_eq!(link_name(LIVE_NETNS_LINKS.lines().next().unwrap()).as_deref(), Some("lo"));
        // The `@ifN` peer suffix belongs to the kernel, not the name.
        assert_eq!(
            link_name("6: veth-ln-b@if7: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 1500 state UP").as_deref(),
            Some("veth-ln-b")
        );
        assert_eq!(link_name("no colon here"), None);
        assert_eq!(link_name("7: : <UP> state UP"), None);
    }

    #[test]
    fn merge_streams_keeps_stdout_clean_on_success() {
        // A successful `curl https://ipinfo.io/json` must stay parseable even if the tool warned.
        let raw = r#"{"ip":"84.17.55.9","country":"DE"}"#;
        assert_eq!(merge_streams(0, raw, "curl: (28) warning\n"), raw);
    }

    #[test]
    fn merge_streams_appends_stderr_when_the_command_failed() {
        let merged = merge_streams(1, "no session yet", "mystvpn: not authenticated");
        assert_eq!(merged, "no session yet\nmystvpn: not authenticated");
        assert!(merged.contains("not authenticated"));
    }

    #[test]
    fn merge_streams_never_returns_blank_for_a_failure() {
        // The live failure mode: mystvpn/curl exit non-zero and write everything to stderr.
        assert_eq!(merge_streams(1, "", "curl: (7) Failed to connect\n"), "curl: (7) Failed to connect");
        assert_eq!(merge_streams(1, "   \n", "iptables: Chain already exists"), "iptables: Chain already exists");
        assert!(!merge_streams(1, "", "boom").trim().is_empty());
        // Nothing on either stream still cannot invent a message, but it must not panic.
        assert_eq!(merge_streams(1, "", ""), "");
    }
}
