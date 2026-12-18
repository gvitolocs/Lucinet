/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! LucinaNet's ways out: the Lubmi Mysterium residential tunnel, and any device on the person's own tailnet.
//!
//! The browser's pages should be able to leave through the residential proxy that already runs on this
//! network — Mysterium on `lubmipc` (`10.200.0.2:18999`, `cmvpn-proxy.service`), reached as
//! `http://127.0.0.1:18888`. That proxy is not this crate's business, and neither is Mysterium: what was
//! missing is the deciding of whether the loopback port is up, the opening of it when it is not, and the
//! making sure that a browser which closes does not leave a forward to somebody else's exit running.
//!
//! The second way out is the tailnet, and it is a different kind of thing: no socket to open, because
//! Tailscale already moves the packets. What was missing there is knowing which devices are online now
//! ([`discover_peers`]) and asking for one of them by name ([`set_exit_node`]).
//!
//! - [`LubmiTunnel`] is the residential controller: [`connect`](LubmiTunnel::connect) looks at the port and
//!   only then starts an `ssh -N -L`, [`disconnect`](LubmiTunnel::disconnect) stops the one it started, and
//!   `Drop` calls it, so no orphan tunnel survives the process. [`proxy_url`](LubmiTunnel::proxy_url) is
//!   the door the wiring goes through: an address in `Connected`, and `None` in every other state.
//! - [`LubmiConfig`] is where the proxy is supposed to be: the Lubmi box under each name it answers to (the
//!   LAN address and, away from it, the tailnet name), and the jump hosts (`the build host`, `buildhost-remote`) that
//!   reach it from outside both.
//! - [`VpnController`] decides between the two, and one at a time: [`apply`](VpnController::apply) takes the
//!   route in use down before it puts [`VpnTarget`] up, so the pill can offer Off, the residential proxy and
//!   every device on the tailnet from one menu.
//! - [`VpnState`] is what the strip shows, including the words a failure earned.
//! - [`LubmiGateway`] is the third way out: the Mysterium gateway on `lubmipc`, driven over Tailscale ssh and
//!   read back as [`GatewayState`]. It starts nothing local — it asks the box to connect, reads whether the exit
//!   was verified from the public internet ([`GatewayState::ConnectedVerified`] is the only state a pill may
//!   light on), and only then routes this machine's traffic through it with a client-side Tailscale exit node.
//! - [`ssh_gateway_args`] is the whole of what may be asked of that box — `status`, `connect`, `disconnect`,
//!   `countries`, `auth-start` — as an argument vector against `lubmi@100.115.40.19`, with the country and the
//!   IP type vetted before either becomes an argument and nothing ever handed to a shell. The approval flow is
//!   [`auth_start`](LubmiGateway::auth_start): the box names a page, a person opens it, and no cookie or token
//!   is asked for or carried back.
//! - [`rotate_country`](LubmiTunnel::rotate_country) asks the build host's `~/bin/lubmi-resi` for a different exit
//!   country, and [`normalize_country`] is why it is safe to pass a menu's text to it.
//!
//! Two rules hold throughout. A forward that was already up is *adopted*, not restarted: `lubmi-resi up`
//! on the build host opens the same port, and a tunnel that spawned a second ssh for it would be a tunnel with two
//! owners. And a process is only ever stopped through the handle that started it — there is no `pkill`, so
//! the user's own ssh sessions are nobody's collateral. The same rule covers the tailnet: an exit node this
//! process did not set is not theirs to clear.
//!
//! No request is made and no country is invented here: what the exit's IP and country are is answered by
//! whoever asks the proxy, and until then both are `None`. Which devices are on the tailnet is answered by
//! `tailscale status --json`, and nothing is guessed when the CLI is not there to be asked.
//!
//! ```
//! use lucinanet_vpn::IpType;
//! use lucinanet_vpn::LubmiConfig;
//! use lucinanet_vpn::LubmiTunnel;
//! use lucinanet_vpn::RouteAction;
//! use lucinanet_vpn::VpnController;
//! use lucinanet_vpn::VpnState;
//! use lucinanet_vpn::VpnTarget;
//! use lucinanet_vpn::exit_node_args;
//! use lucinanet_vpn::normalize_country;
//! use lucinanet_vpn::route_actions;
//! use lucinanet_vpn::ssh_args_direct;
//! use lucinanet_vpn::ssh_gateway_args;
//!
//! // The endpoint the engine is pointed at, whatever opened it.
//! assert_eq!(LubmiConfig::default().proxy_url(), "http://127.0.0.1:18888");
//!
//! // Lubmi is looked for on the LAN and on the tailnet, in that order: the residential exit is meant to
//! // work from a hotel as well as from the desk it sits on.
//! assert_eq!(
//!     LubmiConfig::default().lubmi_hosts,
//!     ["lubmi@192.168.1.32", "lubmi@lubmipc"].map(String::from),
//! );
//!
//! // A tunnel that was never connected has no proxy to hand out, so a page cannot be sent through a route
//! // the tunnel does not claim is up.
//! let tunnel = LubmiTunnel::new(LubmiConfig::default());
//! assert_eq!(tunnel.proxy_url(), None);
//! assert_eq!(tunnel.state(), &VpnState::Off);
//!
//! // Two ASCII letters are a country. Anything else is refused before a process is started, because ssh
//! // joins its command back into one string for the *remote* shell.
//! assert_eq!(normalize_country("IT").as_deref(), Ok("it"));
//! assert!(normalize_country("; rm -rf").is_err());
//!
//! // The forward is built where it can be read: -N, one -L, one host, and BatchMode so it can never stop
//! // to ask a browser's thread for a password.
//! let args = ssh_args_direct(18888, "10.200.0.2:18999", "lubmi@192.168.1.32");
//! assert!(args.contains(&"-N".to_string()));
//! assert!(args.last().is_some_and(|host| host == "lubmi@192.168.1.32"));
//!
//! // The tailnet switch is one argument, and a value that is not an address never becomes one.
//! assert_eq!(exit_node_args(Some("100.74.158.126")).unwrap(), ["set", "--exit-node=100.74.158.126"]);
//! assert!(exit_node_args(Some("100.74.158.126; shutdown")).is_err());
//!
//! // The gateway is asked as argv, never as a shell line: the options, the host, then the fixed subcommand.
//! assert_eq!(
//!     ssh_gateway_args("lubmi@100.115.40.19", "status", None, None),
//!     [
//!         "-o".to_string(),
//!         "BatchMode=yes".to_string(),
//!         "-o".to_string(),
//!         "ConnectTimeout=8".to_string(),
//!         "lubmi@100.115.40.19".to_string(),
//!         "sudo".to_string(),
//!         "/usr/local/sbin/lucinavpn-gw".to_string(),
//!         "status".to_string(),
//!     ],
//! );
//!
//! // A country is two ASCII letters — [`normalize_country`] is the tunnel's vetting of it, and the gateway's
//! // `connect_and_route` refuses anything else before a process starts — and an IP type is one of two words.
//! // What follows the host is joined back into one string by ssh, so neither reaches it unchecked.
//! let connect = ssh_gateway_args("lubmi@100.115.40.19", "connect", Some("DE"), Some(IpType::Residential));
//! assert_eq!(connect.last().map(String::as_str), Some("residential"));
//! assert!(connect.contains(&"--country".to_string()) && connect.contains(&"DE".to_string()));
//! assert_eq!(connect.len(), 12, "four option words, one host, `sudo`, the binary, the subcommand, two flags and their values");
//!
//! // A route is taken down before the next is put up. The exception is the handover between two exit
//! // nodes, where one `set` is the switch and a clear in between would be a gap with no exit at all.
//! let to_raffa = VpnTarget::TailscaleExit { hostname: "raffa".into(), ip: "100.74.158.126".into() };
//! assert_eq!(
//!     route_actions(&VpnTarget::LubmiMysterium, &to_raffa),
//!     [RouteAction::StopTunnel, RouteAction::UseExitNode { ip: "100.74.158.126".into() }],
//! );
//!
//! // A controller that has been asked for nothing is direct, and names no exit.
//! let controller = VpnController::new(LubmiConfig::default());
//! assert_eq!(controller.target(), &VpnTarget::Off);
//! assert_eq!(controller.name(), None);
//! ```

#![forbid(unsafe_code)]

mod config;
mod controller;
mod gateway;
mod state;
mod tailscale;
mod tunnel;

#[cfg(test)]
mod tests;

pub use config::LubmiConfig;
pub use controller::LUBMI_NAME;
pub use controller::RouteAction;
pub use controller::VpnController;
pub use controller::VpnTarget;
pub use controller::route_actions;
pub use gateway::GATEWAY_EXIT_NODE;
pub use gateway::GATEWAY_LABEL;
pub use gateway::GatewayCountry;
pub use gateway::LubmiGateway;
pub use gateway::ssh_gateway_args;
pub use state::GatewayState;
pub use state::IpType;
pub use state::VpnState;
pub use tailscale::TailscalePeer;
pub use tailscale::discover_peers;
pub use tailscale::exit_node_args;
pub use tailscale::is_safe_target;
pub use tailscale::set_exit_node;
pub use tailscale::status_args;
pub use tunnel::LubmiTunnel;
pub use tunnel::normalize_country;
pub use tunnel::ssh_args_direct;
pub use tunnel::ssh_args_jump;
pub use tunnel::ssh_args_rotate;
