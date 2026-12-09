/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The Mysterium gateway on `lubmipc`, driven from here over ssh and read back as [`GatewayState`].
//!
//! This is the third way out, and it is unlike the other two: not a forward this crate opens
//! ([`LubmiTunnel`](crate::LubmiTunnel)) and not an exit node in this machine's own daemon
//! ([`set_exit_node`](crate::set_exit_node)), but a binary that runs on another box —
//! `sudo /usr/local/sbin/lucinavpn-gw` on `lubmipc` — reached by Tailscale ssh. What was missing is the
//! asking of it (connect, disconnect, status), the reading of its answer back into a state the pill can draw
//! ([`parse_gateway_state`]), and the routing of this machine's traffic through it once it says the exit is up:
//! that last half is a client-side `tailscale set --exit-node=`, which is why [`connect_and_route`] runs two
//! halves and only claims success when both have.
//!
//! Two rules hold throughout, and they are the same as the rest of this crate's. Nothing here is ever handed
//! to a shell: ssh is run as argv with `BatchMode` so it can never stop a window's thread asking for a
//! password, and the one value that comes from outside — the country code — passes
//! [`validate_country_upper`](crate::tunnel::validate_country_upper) before it becomes an argument, because
//! ssh joins whatever follows the host back into one string for the *remote* shell. And nothing is ever claimed
//! connected on the strength of a process running: only [`GatewayState::ConnectedVerified`] lights a pill, and
//! that state is built by the gateway from a public-address check, not from `mystvpn` saying it did.

use std::process::Command;
use std::process::Stdio;

use serde_json::Value;

use crate::state::GatewayState;
use crate::state::IpType;
use crate::tailscale::set_exit_node;
use crate::tunnel::last_line;
use crate::tunnel::validate_country_upper;

/// The gateway box by the name it answers to on the tailnet, and the one this machine reaches it by: Tailscale
/// ssh, not the LAN address, because the exit is meant to work away from the network the box sits on.
pub(crate) const GATEWAY_HOST: &str = "lubmi@100.115.40.19";

/// The same box by its LAN address, tried when the tailnet name does not answer — a machine that is on the LAN
/// but whose Tailscale has gone quiet still reaches the gateway the short way round.
pub(crate) const GATEWAY_LAN_HOST: &str = "lubmi@192.168.178.32";

/// The box by the name a person knows it by, which is what the menu's rows say. `GATEWAY_HOST` is what ssh is
/// pointed at; this is the same machine in the word the reader recognises.
pub const GATEWAY_LABEL: &str = "lubmipc";

/// The address this machine points its own Tailscale exit node at: the gateway's tailnet address with the
/// `user@` that ssh needs stripped off it, because `tailscale set --exit-node=` wants an address or a name and
/// nothing else. It is what [`is_safe_target`](crate::is_safe_target) accepts, which `GATEWAY_HOST` is not.
pub const GATEWAY_EXIT_NODE: &str = "100.115.40.19";

/// The binary on `lubmipc` that owns the `lucinavpn` namespace and the Mysterium session inside it. Run as
/// root, because it configures network namespaces and routing; everything this crate sends to it is a fixed
/// subcommand and vetted flags, never free text.
const GATEWAY_BIN: &str = "/usr/local/sbin/lucinavpn-gw";

/// The ssh options every gateway call carries: `BatchMode` so a missing key fails instead of asking for a
/// password on a thread that owns a window, and `ConnectTimeout` so a box that is not answering gives up before
/// a page has waited long enough to notice. No `-N`: these calls want the command's stdout back.
fn ssh_gateway_options() -> Vec<String> {
    ["-o", "BatchMode=yes", "-o", "ConnectTimeout=8"].map(String::from).to_vec()
}

/// The `lucinavpn-gw` subcommand and its vetted flags, before the host: what would be run, readable in one
/// place. The country has already passed [`validate_country_upper`] and the ip-type is an [`IpType`], so the
/// only thing that could have reached a shell here was checked before it did.
pub(crate) fn gateway_args(subcommand: &str, country: Option<&str>, ip_type: Option<IpType>) -> Vec<String> {
    let mut args = vec!["sudo".to_string(), GATEWAY_BIN.to_string(), subcommand.to_string()];
    if let Some(country) = country {
        args.push("--country".to_string());
        args.push(country.to_string());
    }
    if let Some(ip_type) = ip_type {
        args.push("--ip-type".to_string());
        args.push(ip_type.as_str().to_string());
    }
    args
}

/// The full ssh argv for one gateway call: the options, the host, and the command. A vector, never a line, so
/// nothing here is ever parsed by a shell on either side of the connection. Public because it is the whole of
/// what this crate can ask of another box, and a reader (or a test) can see it without a network.
pub fn ssh_gateway_args(
    host: &str,
    subcommand: &str,
    country: Option<&str>,
    ip_type: Option<IpType>,
) -> Vec<String> {
    let mut args = ssh_gateway_options();
    args.push(host.to_string());
    args.extend(gateway_args(subcommand, country, ip_type));
    args
}

/// The gateway's own answer to a call, read back over ssh. A `Result` whose error is a statement about the
/// *transport* — ssh could not run, or it ran and said it could not reach the box — rather than about the
/// gateway, which is what the JSON on success then says.
enum GatewayReply {
    /// ssh ran and the gateway wrote something to stdout; whether that is a state or an error is the parser's.
    Output(String),
    /// The transport failed before a gateway answer existed: no ssh, a refused connection, a timeout. `host`
    /// is the address tried, so the state can name it.
    Unreachable { host: String, detail: String },
}

/// Run one gateway call on `host` and read back what came of it.
///
/// The child's stdout is the gateway's JSON; its stderr is ssh's own words about the transport, which is where
/// a refusal or a timeout lives and is kept as [`GatewayReply::Unreachable`]. A non-zero exit whose stderr
/// names a transport failure (connection refused, timed out, no route) is unreachable; anything else — the
/// gateway ran and wrote an error state — is still `Output`, because the box answered even if it said no.
fn run_gateway(host: &str, subcommand: &str, country: Option<&str>, ip_type: Option<IpType>) -> GatewayReply {
    let args = ssh_gateway_args(host, subcommand, country, ip_type);
    let output = match Command::new("ssh")
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
    {
        Ok(output) => output,
        Err(error) => return GatewayReply::Unreachable { host: host.to_string(), detail: format!("ssh could not be started: {error}") },
    };

    if !output.status.success() {
        let reason = last_line(&output.stderr);
        if transport_failure(&reason) {
            return GatewayReply::Unreachable {
                host: host.to_string(),
                detail: if reason.is_empty() {
                    format!("ssh to {host} exited with {}", output.status)
                } else {
                    reason
                },
            };
        }
    }

    GatewayReply::Output(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Whether ssh's last line says the *transport* failed rather than the command: a connection refused, a timeout,
/// no route to the host, or a name that would not resolve. These are the cases where nothing on `lubmipc` ran,
/// so the state is unreachable and not an error the gateway earned.
fn transport_failure(reason: &str) -> bool {
    let lower = reason.to_lowercase();
    [
        "connection refused",
        "timed out",
        "no route to host",
        "could not resolve hostname",
        "name or service not known",
        "network is unreachable",
        "host is down",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// The gateway's JSON, as the state the pill draws. This is the one place a box's answer becomes a claim about
/// this machine, and it is built so that the claim is never wider than the answer: `connected_verified` is the
/// only word that makes [`GatewayState::ConnectedVerified`], and every other word — including an empty or
/// unparseable one — lands in a state that does not light a pill.
///
/// `host` names the box the state is about, because the same JSON from two addresses is two different states:
/// a gateway unreachable at its tailnet name is not the same answer as one unreachable at its LAN address.
pub(crate) fn parse_gateway_state(host: &str, raw: &str) -> GatewayState {
    let value: Value = match serde_json::from_str(raw.trim()) {
        Ok(value) => value,
        Err(_) => {
            // The box answered but not with JSON it recognises: a state, and not a connected one. The last line
            // of what came back is the reason, cut to what fits a note — never a credential, because the gateway
            // writes states and reasons, not tokens.
            let detail = last_line(raw.as_bytes());
            return GatewayState::Error { gateway: host.to_string(), detail };
        },
    };

    let state = value.get("state").and_then(Value::as_str).unwrap_or("");
    let country = value
        .get("requested_country")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let ip_type = IpType::parse(value.get("requested_ip_type").and_then(Value::as_str).unwrap_or(""))
        .unwrap_or(IpType::Residential);
    match state {
        // The gateway is up with nothing in front of it, or down: either way there is no exit to claim, and
        // the states the gateway's own documentation names for that (`disconnected`, `up`, `up_no_exit`,
        // `down`) read the same as `off` from here.
        "off" | "disconnected" | "up" | "down" | "up_no_exit" => GatewayState::Off,
        "connected_verified" => GatewayState::ConnectedVerified {
            gateway: host.to_string(),
            requested_country: country,
            ip_type,
            exit_ip: value.get("verified_ip").and_then(Value::as_str).unwrap_or("").to_string(),
            exit_country: value
                .get("verified_country")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        },
        "connecting" => GatewayState::Connecting { gateway: host.to_string(), country, ip_type },
        // The tunnel is there and the public-address check is not, which is what the gateway calls
        // `connected_unverified` as well as `reconnecting`: not a connection this machine may claim.
        "reconnecting" | "connected_unverified" => GatewayState::Reconnecting {
            gateway: host.to_string(),
            country,
            ip_type,
            reason: value
                .get("note")
                .and_then(Value::as_str)
                .filter(|note| !note.is_empty())
                .unwrap_or("the public-address check did not answer")
                .to_string(),
        },
        "login_required" => GatewayState::LoginRequired {
            gateway: host.to_string(),
            auth_url: value.get("auth_url").and_then(Value::as_str).map(str::to_string),
            detail: value
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("mystvpn requires authentication")
                .to_string(),
        },
        "error" => GatewayState::Error {
            gateway: host.to_string(),
            detail: value.get("error").and_then(Value::as_str).unwrap_or("").to_string(),
        },
        other => GatewayState::Error {
            gateway: host.to_string(),
            detail: format!("the gateway said '{other}', which is not a state this client knows"),
        },
    }
}

/// A country the gateway offers to exit to: the two-letter code `--country` takes, and the name a person reads
/// next to it. Both come out of `mystvpn countries` as the gateway parsed it, never from a list kept here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GatewayCountry {
    /// The code to ask for: two uppercase ASCII letters.
    pub code: String,
    /// The name the gateway printed beside it, `Germany` for `DE`.
    pub name: String,
}

impl GatewayCountry {
    /// One entry of a countries answer, or `None` when it is not a country this client could ask for: a code
    /// that is not two uppercase letters is a header row or a mangled line, and handing it back would put a
    /// value in front of a menu that `--country` would refuse anyway.
    fn of(entry: &Value) -> Option<GatewayCountry> {
        let code = entry.get("code").and_then(Value::as_str)?;
        let name = entry.get("name").and_then(Value::as_str).unwrap_or("");
        let two_upper = code.len() == 2 && code.bytes().all(|byte| byte.is_ascii_uppercase());
        two_upper.then(|| GatewayCountry { code: code.to_string(), name: name.to_string() })
    }
}

/// The `countries` reply: the list the box can serve for that IP type, or the state it answered with instead —
/// a login to approve, an error, an answer with no list in it.
fn parse_countries(host: &str, raw: &str) -> Result<Vec<GatewayCountry>, GatewayState> {
    let value: Value = match serde_json::from_str(raw.trim()) {
        Ok(value) => value,
        Err(_) => return Err(GatewayState::Error { gateway: host.to_string(), detail: last_line(raw.as_bytes()) }),
    };
    // A `state` field means the box did not answer with countries at all, and said why in the shape the
    // status reader already knows.
    if value.get("state").is_some() {
        return Err(parse_gateway_state(host, raw));
    }
    let entries = value.get("countries").and_then(Value::as_array).ok_or_else(|| GatewayState::Error {
        gateway: host.to_string(),
        detail: "the countries answer carried no list".to_string(),
    })?;
    Ok(entries.iter().filter_map(GatewayCountry::of).collect())
}

/// The Mysterium gateway on `lubmipc`, and the two names it answers to. It owns nothing local — no tunnel, no
/// child — because what it starts is on another box; it only asks, reads back, and routes this machine's traffic
/// through the answer.
pub struct LubmiGateway {
    /// The tailnet name first, then the LAN address: the order a connect is tried in, cheapest hop to widest.
    hosts: Vec<String>,
}

impl Default for LubmiGateway {
    fn default() -> Self {
        LubmiGateway::new()
    }
}

impl LubmiGateway {
    /// The gateway under its two names, tailnet first so the exit works away from the LAN.
    pub fn new() -> Self {
        LubmiGateway { hosts: vec![GATEWAY_HOST.to_string(), GATEWAY_LAN_HOST.to_string()] }
    }

    /// Ask the gateway which states it can be in right now, trying each name until one answers. The first box
    /// that returns a JSON state wins; only when none of them do is the result `GatewayUnreachable`, naming the
    /// last address tried so a person can tell which hop was dead.
    pub fn status(&self) -> GatewayState {
        match self.call("status", None, None) {
            Ok((_, state)) => state,
            Err((host, detail)) => GatewayState::GatewayUnreachable { gateway: host, detail },
        }
    }

    /// Ask the gateway to start Mysterium's device-approval flow and read the address back. The whole point is
    /// that a person opens that address in an ordinary browser and approves the device *there*: nothing is
    /// pasted back into this one, no cookie and no token ever crosses to this machine, and the next
    /// [`connect_and_route`](LubmiGateway::connect_and_route) is the one that finds the session good.
    pub fn auth_start(&self) -> GatewayState {
        match self.call("auth-start", None, None) {
            Ok((_, state)) => state,
            Err((host, detail)) => GatewayState::GatewayUnreachable { gateway: host, detail },
        }
    }

    /// Ask the gateway which countries it can exit to for `ip_type`. The failure half is a [`GatewayState`] on
    /// purpose: a box that needs approving, or that did not answer, says so in the one vocabulary the menu
    /// already draws with rather than in a second kind of error.
    pub fn countries(&self, ip_type: IpType) -> Result<Vec<GatewayCountry>, GatewayState> {
        match self.ask("countries", None, Some(ip_type)) {
            Ok((host, raw)) => parse_countries(&host, &raw),
            Err((host, detail)) => Err(GatewayState::GatewayUnreachable { gateway: host, detail }),
        }
    }

    /// One call, tried under each name in turn: the first box that wrote an answer wins, read as a state and
    /// paired with the address that wrote it — the same JSON from two addresses is two different states. `Err` is
    /// the last address tried and what ssh said about it, reached only when none of them answered at all.
    fn call(
        &self,
        subcommand: &str,
        country: Option<&str>,
        ip_type: Option<IpType>,
    ) -> Result<(String, GatewayState), (String, String)> {
        let (host, raw) = self.ask(subcommand, country, ip_type)?;
        let state = parse_gateway_state(&host, &raw);
        Ok((host, state))
    }

    /// The half every ask shares: run one call under each name until a box writes something back, and hand over
    /// which name did and what it wrote. Nothing answering is the transport's failure and not the gateway's,
    /// which is why it is a `GatewayUnreachable` and never a state that could light a pill.
    fn ask(
        &self,
        subcommand: &str,
        country: Option<&str>,
        ip_type: Option<IpType>,
    ) -> Result<(String, String), (String, String)> {
        let mut last: Option<(String, String)> = None;
        for host in &self.hosts {
            match run_gateway(host, subcommand, country, ip_type) {
                GatewayReply::Output(raw) => return Ok((host.clone(), raw)),
                // This name did not answer; its reason is kept for the state that names it if none of them do.
                GatewayReply::Unreachable { detail, .. } => last = Some((host.clone(), detail)),
            }
        }
        Err(last.unwrap_or_else(|| (GATEWAY_HOST.to_string(), "no gateway address was tried".to_string())))
    }

    /// Ask the gateway to connect to `country` of `ip_type`, and — only when it answers that the exit is up and
    /// verified — point this machine's traffic at it with a client-side Tailscale exit node.
    ///
    /// The order is the point: the remote half first, because a Tailscale exit to a box whose Mysterium session
    /// is not up would route this machine through a gateway that has no exit to send it out. And the client half
    /// only runs on `ConnectedVerified`, and its failure is an error rather than a connected state — a `tailscale`
    /// that refused to take the exit means the traffic is not going where the pill would say it is, so nothing
    /// claims it is.
    pub fn connect_and_route(&self, country: &str, ip_type: IpType) -> GatewayState {
        let cc = match validate_country_upper(country) {
            Ok(cc) => cc,
            Err(why) => return GatewayState::Error { gateway: self.hosts[0].clone(), detail: why },
        };

        let (host, state) = match self.call("connect", Some(&cc), Some(ip_type)) {
            Ok(answered) => answered,
            Err((host, detail)) => return GatewayState::GatewayUnreachable { gateway: host, detail },
        };

        // Only a verified exit earns the client-side routing; every other state is returned as it was read,
        // because a `Connecting`, a `Reconnecting` or a `LoginRequired` is not a route this machine has taken.
        if !state.is_connected_verified() {
            return state;
        }

        // The client half: hand this machine's traffic to the gateway as a Tailscale exit node. Its failure is an
        // error, never a connected claim — the remote box may be up but the traffic is not going through it.
        if let Err(why) = set_exit_node(Some(GATEWAY_EXIT_NODE)) {
            return GatewayState::Error {
                gateway: host,
                detail: format!("the gateway verified its exit but this machine would not take it as an exit node: {why}"),
            };
        }

        state
    }

    /// Ask the gateway to disconnect, and take this machine's traffic off it by clearing the client-side Tailscale
    /// exit node. The client half runs first and its failure does not stop the remote one: a box left connected
    /// behind a machine that has given up its exit node is nobody's traffic, while the reverse is a machine with
    /// no exit at all and a pill that says otherwise.
    pub fn disconnect_and_restore(&self) -> GatewayState {
        // Clear this machine's route first; its refusal is noted, and the box is asked to stand down all the same.
        let client = set_exit_node(None);

        let (host, state) = match self.call("disconnect", None, None) {
            Ok(answered) => answered,
            Err((host, detail)) => {
                return match client {
                    // Nothing on this machine points at the box any more; the transport is the only bad news.
                    Ok(()) => GatewayState::GatewayUnreachable { gateway: host, detail },
                    // Neither half went, which is the state worth reading: still routed, still no exit.
                    Err(why) => GatewayState::Error {
                        gateway: host,
                        detail: format!("{detail}, and this machine would not give up its exit node either: {why}"),
                    },
                };
            },
        };

        // The box answered, so its words are the state — unless this machine is still pointed at it, which is the
        // one thing a person has to be told rather than shown as `gateway off`.
        match client {
            Ok(()) => state,
            Err(why) => GatewayState::Error {
                gateway: host,
                detail: format!("the gateway was asked to stand down but this machine would not give up its exit node: {why}"),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A vetted country — two ASCII letters, already upper-cased by [`validate_country_upper`] — becomes exactly
    /// the argument the gateway takes, in the argv shape that leaves nothing for a shell to interpret.
    #[test]
    fn connect_argv_is_built_from_vetted_values_only() {
        let args = ssh_gateway_args(GATEWAY_HOST, "connect", Some("DE"), Some(IpType::Residential));
        assert_eq!(
            args,
            [
                "-o".to_string(),
                "BatchMode=yes".to_string(),
                "-o".to_string(),
                "ConnectTimeout=8".to_string(),
                GATEWAY_HOST.to_string(),
                "sudo".to_string(),
                GATEWAY_BIN.to_string(),
                "connect".to_string(),
                "--country".to_string(),
                "DE".to_string(),
                "--ip-type".to_string(),
                "residential".to_string(),
            ]
        );
    }

    /// The status and disconnect calls carry no flags: there is nothing from outside to vet, so the argv ends at
    /// the subcommand.
    #[test]
    fn status_and_disconnect_argv_carry_no_flags() {
        let status = ssh_gateway_args(GATEWAY_HOST, "status", None, None);
        assert_eq!(
            status,
            [
                "-o".to_string(),
                "BatchMode=yes".to_string(),
                "-o".to_string(),
                "ConnectTimeout=8".to_string(),
                GATEWAY_HOST.to_string(),
                "sudo".to_string(),
                GATEWAY_BIN.to_string(),
                "status".to_string(),
            ]
        );
        let disconnect = ssh_gateway_args(GATEWAY_LAN_HOST, "disconnect", None, None);
        assert_eq!(
            disconnect.last().map(String::as_str),
            Some("disconnect"),
            "the last argument is the subcommand, nothing after it"
        );
    }

    /// A country that would not pass [`validate_country_upper`] never reaches an argv: `connect_and_route` vetts
    /// before any process starts, so a shell metacharacter or a three-letter word is refused as an error state,
    /// not handed to the remote shell.
    #[test]
    fn connect_refuses_a_country_that_would_not_pass() {
        let gateway = LubmiGateway::new();
        for bad in ["", "d", "usa", "de ", "it; rm -rf", "--exit-node=evil"] {
            let state = gateway.connect_and_route(bad, IpType::Residential);
            assert!(matches!(state, GatewayState::Error { .. }), "'{bad}' must not become an argument");
        }
    }

    /// Every state the gateway can send is read back into the right variant — and only `connected_verified`
    /// lights a pill. The parser is pure, so this is the whole of what a box's answer can claim about this
    /// machine.
    #[test]
    fn every_gateway_state_is_parsed_to_its_variant() {
        let host = GATEWAY_HOST;

        assert_eq!(parse_gateway_state(host, r#"{"state":"off"}"#), GatewayState::Off);

        let unreachable_note = "no gateway address answered";
        let gw_unreachable = GatewayState::GatewayUnreachable { gateway: host.to_string(), detail: unreachable_note.to_string() };
        assert!(!gw_unreachable.is_connected_verified());

        let verified = parse_gateway_state(
            host,
            r#"{"state":"connected_verified","requested_country":"DE","requested_ip_type":"residential","verified_ip":"1.2.3.4","verified_country":"DE"}"#,
        );
        assert_eq!(
            verified,
            GatewayState::ConnectedVerified {
                gateway: host.to_string(),
                requested_country: "DE".to_string(),
                ip_type: IpType::Residential,
                exit_ip: "1.2.3.4".to_string(),
                exit_country: "DE".to_string(),
            }
        );
        assert!(verified.is_connected_verified(), "only connected_verified lights a pill");

        let connecting = parse_gateway_state(
            host,
            r#"{"state":"connecting","requested_country":"US","requested_ip_type":"hosting","note":"..."}"#,
        );
        assert_eq!(
            connecting,
            GatewayState::Connecting { gateway: host.to_string(), country: "US".to_string(), ip_type: IpType::Hosting }
        );
        assert!(!connecting.is_connected_verified());

        let reconnecting = parse_gateway_state(
            host,
            r#"{"state":"reconnecting","requested_country":"NL","requested_ip_type":"residential"}"#,
        );
        assert!(matches!(reconnecting, GatewayState::Reconnecting { .. }));
        assert!(!reconnecting.is_connected_verified());

        let login = parse_gateway_state(
            host,
            r#"{"state":"login_required","auth_url":"https://mysterium.network/approve?id=abc","message":"mystvpn requires authentication"}"#,
        );
        assert_eq!(
            login,
            GatewayState::LoginRequired {
                gateway: host.to_string(),
                auth_url: Some("https://mysterium.network/approve?id=abc".to_string()),
                detail: "mystvpn requires authentication".to_string(),
            }
        );
        assert!(!login.is_connected_verified());

        let error = parse_gateway_state(host, r#"{"state":"error","error":"mystvpn connect failed (exit 1): no"}"#);
        assert_eq!(
            error,
            GatewayState::Error { gateway: host.to_string(), detail: "mystvpn connect failed (exit 1): no".to_string() }
        );
        assert!(!error.is_connected_verified());
    }

    /// A `login_required` with no url to offer keeps the state and drops the url — the note says it needs
    /// approval, and there is simply no address to open.
    #[test]
    fn login_required_without_a_url_keeps_the_state() {
        let host = GATEWAY_HOST;
        let login = parse_gateway_state(host, r#"{"state":"login_required"}"#);
        assert_eq!(
            login,
            GatewayState::LoginRequired {
                gateway: host.to_string(),
                auth_url: None,
                detail: "mystvpn requires authentication".to_string(),
            }
        );
    }

    /// What the box wrote is not JSON it recognises: an error state naming the box, never a connected claim.
    #[test]
    fn unparseable_output_is_an_error_not_a_connection() {
        let host = GATEWAY_HOST;
        for raw in ["", "not json at all", r#"{"state":"something-new"}"#] {
            let state = parse_gateway_state(host, raw);
            assert!(matches!(state, GatewayState::Error { .. }), "'{raw}' must not claim a connection");
            assert!(!state.is_connected_verified());
        }
    }

    /// The transport-failure words that make an ssh stderr line `GatewayUnreachable` rather than a gateway error:
    /// the box did not run, so the state names the address and not a command.
    #[test]
    fn transport_failure_words_are_unreachable() {
        assert!(transport_failure("ssh: connect to host 100.115.40.19 port 22: Connection refused"));
        assert!(transport_failure("ssh: connect to host lubmipc port 22: Operation timed out"));
        assert!(transport_failure("ssh: Could not resolve hostname lubmi@100.115.40.19: Name or service not known"));
        assert!(transport_failure("ssh: connect to host 100.115.40.19 port 22: Network is unreachable"));
        // A non-zero exit whose stderr is the gateway's own words, not a transport failure, is still an answer.
        assert!(!transport_failure("sudo: a password is required"));
        assert!(!transport_failure("mystvpn connect failed (exit 1): no"));
    }

    /// The one line a person reads per state: the verified exit names its address and country, a login names the
    /// url to open when it has one, and nothing here is a credential.
    #[test]
    fn summary_line_names_what_the_state_is() {
        let host = GATEWAY_HOST;
        assert_eq!(GatewayState::Off.summary_line(), "gateway off");

        let verified = parse_gateway_state(
            host,
            r#"{"state":"connected_verified","requested_country":"DE","requested_ip_type":"residential","verified_ip":"1.2.3.4","verified_country":"DE"}"#,
        );
        assert_eq!(verified.summary_line(), "gateway connected: 1.2.3.4 (DE, residential)");

        // A verified exit whose country differs from the one asked for says so rather than hiding it.
        let off_country = parse_gateway_state(
            host,
            r#"{"state":"connected_verified","requested_country":"DE","requested_ip_type":"residential","verified_ip":"1.2.3.4","verified_country":"FR"}"#,
        );
        assert_eq!(off_country.summary_line(), "gateway connected: 1.2.3.4 (FR, asked for DE, residential)");

        let login = parse_gateway_state(
            host,
            r#"{"state":"login_required","auth_url":"https://auth.example.com/x","message":"mystvpn requires authentication"}"#,
        );
        assert_eq!(
            login.summary_line(),
            format!("gateway {host} needs approval: https://auth.example.com/x (mystvpn requires authentication)")
        );

        let no_url = parse_gateway_state(host, r#"{"state":"login_required"}"#);
        assert_eq!(no_url.summary_line(), format!("gateway {host} needs approval: mystvpn requires authentication"));

        let unreachable = GatewayState::GatewayUnreachable { gateway: host.to_string(), detail: "Connection refused".to_string() };
        assert_eq!(unreachable.summary_line(), format!("gateway {host} unreachable: Connection refused"));
    }

    /// `IpType` is the only spelling that reaches `--ip-type`: `residential` and `hosting`, nothing else.
    #[test]
    fn ip_type_round_trips_and_refuses_the_rest() {
        assert_eq!(IpType::Residential.as_str(), "residential");
        assert_eq!(IpType::Hosting.as_str(), "hosting");
        assert_eq!(IpType::parse("residential"), Some(IpType::Residential));
        assert_eq!(IpType::parse("hosting"), Some(IpType::Hosting));
        for bad in ["", "RESIDENTIAL", "datacenter", "residential ", "host; rm -rf"] {
            assert_eq!(IpType::parse(bad), None, "'{bad}' is not an ip-type");
        }
    }

    /// The whole of the vocabulary this crate may ask of `lubmipc`, as argv: five subcommands, the same host and
    /// the same options, and only ever a vetted country and IP type after them. Nothing else can reach the box.
    #[test]
    fn the_five_subcommands_are_the_whole_of_what_is_asked() {
        let status = ssh_gateway_args(GATEWAY_HOST, "status", None, None);
        assert_eq!(
            status,
            [
                "-o".to_string(),
                "BatchMode=yes".to_string(),
                "-o".to_string(),
                "ConnectTimeout=8".to_string(),
                GATEWAY_HOST.to_string(),
                "sudo".to_string(),
                GATEWAY_BIN.to_string(),
                "status".to_string(),
            ]
        );
        assert_eq!(
            ssh_gateway_args(GATEWAY_HOST, "auth-start", None, None).last().map(String::as_str),
            Some("auth-start"),
            "the approval ask carries no argument at all"
        );
        assert_eq!(
            ssh_gateway_args(GATEWAY_HOST, "countries", None, Some(IpType::Hosting)),
            [
                "-o".to_string(),
                "BatchMode=yes".to_string(),
                "-o".to_string(),
                "ConnectTimeout=8".to_string(),
                GATEWAY_HOST.to_string(),
                "sudo".to_string(),
                GATEWAY_BIN.to_string(),
                "countries".to_string(),
                "--ip-type".to_string(),
                "hosting".to_string(),
            ]
        );
        // The five, and only the five: a call is the subcommand the code named, never a word from a page.
        for asked in ["status", "connect", "disconnect", "countries", "auth-start"] {
            let args = ssh_gateway_args(GATEWAY_HOST, asked, None, None);
            assert_eq!(args.get(4).map(String::as_str), Some(GATEWAY_HOST), "{asked}");
            assert_eq!(args.get(5).map(String::as_str), Some("sudo"), "{asked}");
            assert_eq!(args.get(6).map(String::as_str), Some(GATEWAY_BIN), "{asked}");
            assert_eq!(args.get(7).map(String::as_str), Some(asked), "{asked}");
            assert_eq!(args.len(), 8, "{asked} asks for nothing beyond its own name");
        }
    }

    /// The exit node is the box's address, not the `user@address` ssh needs: handed to `tailscale set` as the
    /// one argument it takes, and the ssh host refused by the same check, which is why they are two constants.
    #[test]
    fn the_routed_exit_is_the_address_and_not_the_ssh_host() {
        use crate::tailscale::exit_node_args;
        use crate::tailscale::is_safe_target;

        assert!(is_safe_target(GATEWAY_EXIT_NODE), "the tailnet address must be routable");
        assert!(!is_safe_target(GATEWAY_HOST), "ssh's `user@` is not a Tailscale target");
        assert_eq!(
            exit_node_args(Some(GATEWAY_EXIT_NODE)).unwrap(),
            ["set".to_string(), "--exit-node=100.115.40.19".to_string()]
        );
        // And the way back is the flag with nothing after it.
        assert_eq!(
            exit_node_args(None).unwrap(),
            ["set".to_string(), "--exit-node=".to_string()]
        );
    }

    /// The states the gateway's own documentation names, none of which may light a pill: only
    /// `connected_verified` is a connection, and an exit whose public address was never seen is not one either.
    #[test]
    fn an_unverified_or_down_gateway_is_never_connected() {
        let host = GATEWAY_HOST;
        for down in [
            r#"{"state":"off","shared_exit_note":"x"}"#,
            r#"{"state":"disconnected"}"#,
            r#"{"state":"up"}"#,
            r#"{"state":"down"}"#,
            r#"{"state":"up_no_exit"}"#,
            r#"{"state":"connected_unverified","requested_country":"DE","requested_ip_type":"residential"}"#,
        ] {
            let state = parse_gateway_state(host, down);
            assert!(!state.is_connected_verified(), "'{down}' would light a pill");
        }
        // An exit that came up but could not be checked is re-checking, in the box's own words when it had any.
        let unverified = parse_gateway_state(
            host,
            r#"{"state":"connected_unverified","requested_country":"DE","requested_ip_type":"hosting","note":"ipinfo.io did not answer"}"#,
        );
        assert_eq!(
            unverified,
            GatewayState::Reconnecting {
                gateway: host.to_string(),
                country: "DE".to_string(),
                ip_type: IpType::Hosting,
                reason: "ipinfo.io did not answer".to_string(),
            }
        );
    }

    /// A countries answer becomes the list it names, and every other answer becomes the state it said: a login
    /// to approve is not an empty list, and a header row is not a country.
    #[test]
    fn a_countries_answer_is_the_list_or_the_state_that_replaced_it() {
        let host = GATEWAY_HOST;
        let list = parse_countries(
            host,
            r#"{"ip_type":"residential","countries":[{"code":"DE","name":"Germany"},{"code":"NL","name":"Netherlands"}]}"#,
        )
        .expect("two countries");
        assert_eq!(
            list,
            [
                GatewayCountry { code: "DE".to_string(), name: "Germany".to_string() },
                GatewayCountry { code: "NL".to_string(), name: "Netherlands".to_string() },
            ]
        );

        // A code that is not two uppercase letters is a header or a mangled line, not something to offer a menu.
        let junk = parse_countries(
            host,
            r#"{"ip_type":"residential","countries":[{"code":"code","name":"Country"},{"name":"nameless"},{"code":"DE","name":"Germany"}]}"#,
        )
        .expect("a list with one real entry");
        assert_eq!(junk, [GatewayCountry { code: "DE".to_string(), name: "Germany".to_string() }]);

        // The box needed approving instead, and that is said as the state rather than as no countries at all.
        let login = parse_countries(host, r#"{"state":"login_required","auth_url":"https://auth.example.com/x"}"#)
            .expect_err("a login is not a list");
        assert!(matches!(login, GatewayState::LoginRequired { .. }), "{login:?}");

        for not_a_list in ["", "mystvpn: command not found", r#"{"ip_type":"residential"}"#] {
            let failed = parse_countries(host, not_a_list).expect_err("no list is not a list of countries");
            assert!(!failed.is_connected_verified(), "'{not_a_list}' claimed a connection");
        }
    }
}
