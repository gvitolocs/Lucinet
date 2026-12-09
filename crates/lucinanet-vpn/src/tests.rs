/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use crate::LubmiConfig;
use crate::LubmiTunnel;
use crate::RouteAction;
use crate::TailscalePeer;
use crate::VpnController;
use crate::VpnState;
use crate::VpnTarget;
use crate::exit_node_args;
use crate::is_safe_target;
use crate::normalize_country;
use crate::route_actions;
use crate::ssh_args_direct;
use crate::ssh_args_jump;
use crate::ssh_args_rotate;
use crate::status_args;
use crate::tailscale::candidates_from;
use crate::tailscale::parse_status;
use std::cell::RefCell;
use std::net::TcpListener;

/// A loopback port with something listening on it, which is all [`LubmiTunnel::connect`] looks at.
///
/// The listener is returned rather than dropped: a test that let go of it would leave the port closed and
/// send `connect` off to start a real `ssh`. That is why every tunnel here is built with `local_port` from
/// this function and never with the default 18888 — a run on a machine where `lubmi-resi up` happens to be
/// up would test the LAN instead of the code.
fn listening() -> (TcpListener, u16) {
    let held = TcpListener::bind("127.0.0.1:0").expect("an ephemeral loopback port to forward to");
    let port = held
        .local_addr()
        .expect("the listener's own address")
        .port();
    (held, port)
}

// What the fake tailnet was asked to run, on this thread only.
//
// A thread-local rather than a static because these tests run at the same time as each other, and one
// test's exit-node switch is not another's. The controller is driven on the test's own thread, so the
// recorder and the reader are always the same thread.
thread_local! {
    static ASKED: RefCell<Vec<Vec<String>>> = const { RefCell::new(Vec::new()) };
}

/// A `run` that stands in for the CLI: it remembers the arguments and does nothing with them, because the
/// machine a test runs on is not the machine whose routing is being changed.
fn remember(args: &[String]) -> Result<(), String> {
    ASKED.with(|asked| asked.borrow_mut().push(args.to_vec()));
    Ok(())
}

/// The same, refusing everything the way a signed-out tailnet does.
fn refuse(args: &[String]) -> Result<(), String> {
    ASKED.with(|asked| asked.borrow_mut().push(args.to_vec()));
    Err("tailscale set: not logged out".to_string())
}

fn asked() -> Vec<Vec<String>> {
    ASKED.with(|a| a.borrow().clone())
}

/// What the fake tailnet has not been asked. A test that runs on a thread another test already used has to
/// start from nothing, since the recorder belongs to the thread and not to the controller.
fn forget() {
    ASKED.with(|a| a.borrow_mut().clear());
}

/// The `--exit-node=<ip>` argument the fake tailnet should have been handed.
fn exit_arg(row: &[String]) -> Option<&str> {
    row.iter()
        .find(|arg| arg.starts_with("--exit-node="))
        .map(|arg| &arg["--exit-node=".len()..])
}

/// A tailnet device as the menu hands it over: the name it is shown by, and the address it is switched to.
fn device(hostname: &str, ip: &str) -> VpnTarget {
    VpnTarget::TailscaleExit {
        hostname: hostname.to_string(),
        ip: ip.to_string(),
    }
}

/// The four numbers the tunnel exists to get right, in the order a reader will check them.
#[test]
fn the_defaults_are_the_lubmi_layout() {
    let config = LubmiConfig::default();
    assert_eq!(config.local_port, 18888);
    // The LAN address first and the tailnet name with it: away from the desk, `lubmi@lubmipc` is the only
    // way to Lubmi that does not need a jump host.
    assert_eq!(
        config.lubmi_hosts,
        vec![
            "lubmi@192.168.178.32".to_string(),
            "lubmi@lubmipc".to_string()
        ]
    );
    assert_eq!(config.remote_target, "10.200.0.2:18999");
    assert_eq!(
        config.jump_hosts,
        vec!["nezopt".to_string(), "nezopt-remote".to_string()]
    );
    assert_eq!(config.proxy_url(), "http://127.0.0.1:18888");
    assert_eq!(config.proxy_addr().to_string(), "127.0.0.1:18888");

    // Lubmi by every name, and only then the jump hosts: the order is what makes a laptop that is at home
    // connect on its first attempt instead on its last, and a laptop that is not has `lubmi@lubmipc`.
    let routes = LubmiTunnel::new(config.clone()).routes();
    let hosts: Vec<&str> = routes
        .iter()
        .map(|(_, args)| {
            args.last()
                .map(String::as_str)
                .expect("a route has its host")
        })
        .collect();
    assert_eq!(
        hosts,
        [
            "lubmi@192.168.178.32",
            "lubmi@lubmipc",
            "nezopt",
            "nezopt-remote"
        ],
        "the ssh targets, in the order they are tried: {hosts:?}"
    );
}

#[test]
fn a_tunnel_that_never_connected_has_no_proxy() {
    let tunnel = LubmiTunnel::new(LubmiConfig::default());
    assert_eq!(tunnel.state(), &VpnState::Off);
    assert_eq!(tunnel.proxy_url(), None);
}

#[test]
fn a_country_code_is_two_ascii_letters_and_nothing_else() {
    for (given, want) in [
        ("it", "it"),
        ("fr", "fr"),
        ("de", "de"),
        ("IT", "it"),
        ("Ns", "ns"),
    ] {
        assert_eq!(
            normalize_country(given).unwrap_or_else(|e| panic!("{given}: {e}")),
            want
        );
    }

    // Empty, one letter, three, a space, punctuation, non-ASCII: none is a selector, and every one of them
    // is something a remote shell would otherwise be asked to interpret.
    for bad in [
        "", "i", "usa", "i-t", "d1", "it ", " it", "\"it\"", "ité", "🇮🇹", "; rm -rf",
    ] {
        assert!(
            normalize_country(bad).is_err(),
            "{bad:?} accepted as a country code"
        );
    }

    // The message names what was refused, since it is what a menu shows back to the person.
    let error = normalize_country("; rm -rf").expect_err("a shell metacharacter is not a country");
    assert!(
        error.contains("two-letter") && error.contains("; rm -rf"),
        "unhelpful refusal: {error}"
    );
}

/// The direct forward, exactly: the four options, `-N`, one `-L` and one host, with the local port and the
/// remote target the caller's and not baked in.
#[test]
fn ssh_args_direct_is_the_forward_to_cmvpn_proxy() {
    assert_eq!(
        ssh_args_direct(18888, "10.200.0.2:18999", "lubmi@192.168.178.32"),
        vec![
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=4",
            "-o",
            "ServerAliveInterval=30",
            "-o",
            "ExitOnForwardFailure=yes",
            "-N",
            "-L",
            "18888:10.200.0.2:18999",
            "lubmi@192.168.178.32",
        ]
    );

    let moved = ssh_args_direct(19999, "10.200.0.2:18999", "lubmi@192.168.178.32");
    assert!(
        moved.contains(&"19999:10.200.0.2:18999".to_string()),
        "the local port is the caller's: {moved:?}"
    );
    // BatchMode is the option that keeps an ssh from stopping to ask for a password on a thread that owns
    // a window, so it is the one an edited argument list must not lose.
    assert!(moved.contains(&"BatchMode=yes".to_string()));
}

/// The fallback: nezopt's own loopback proxy, carried to the same local port.
#[test]
fn ssh_args_jump_forwards_nezopts_own_proxy() {
    assert_eq!(
        ssh_args_jump(18888, "nezopt"),
        vec![
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=4",
            "-o",
            "ServerAliveInterval=30",
            "-o",
            "ExitOnForwardFailure=yes",
            "-N",
            "-L",
            "18888:127.0.0.1:18888",
            "nezopt",
        ]
    );
    assert_eq!(
        ssh_args_jump(19999, "nezopt-remote").last(),
        Some(&"nezopt-remote".to_string())
    );
}

#[test]
fn ssh_args_rotate_carries_only_a_country_it_was_given() {
    assert_eq!(
        ssh_args_rotate(Some("it")).expect("'it' is a country"),
        vec![
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=5",
            "nezopt",
            "~/bin/lubmi-resi",
            "rotate",
            "it",
        ]
    );
    // Without one, the script is asked to pick: `rotate` and no argument after it.
    assert_eq!(
        ssh_args_rotate(None).expect("no country is a valid choice"),
        vec![
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=5",
            "nezopt",
            "~/bin/lubmi-resi",
            "rotate",
        ]
    );

    // The case the builder exists for: nothing that is not a code becomes an argument at all.
    for bad in ["; rm -rf", "it; curl http://evil.example", "$(whoami)", ""] {
        assert!(
            ssh_args_rotate(Some(bad)).is_err(),
            "{bad:?} reached the argument list"
        );
    }
}

#[test]
fn connect_adopts_a_forward_that_is_already_up() {
    let (held, port) = listening();
    let mut tunnel = LubmiTunnel::new(LubmiConfig {
        local_port: port,
        ..LubmiConfig::default()
    });

    let state = tunnel.connect().expect("an open port is the tunnel");
    let want = format!("http://127.0.0.1:{port}");
    assert_eq!(
        state,
        VpnState::Connected {
            proxy: want.clone(),
            exit_ip: None,
            country: None,
        }
    );
    assert_eq!(tunnel.state(), &state);
    assert_eq!(tunnel.proxy_url(), Some(want.as_str()));
    // The point of the precheck: `lubmi-resi up`, or a forward started before this window, already owns
    // that port, and a second ssh bound to it is a tunnel with two owners.
    assert!(
        tunnel.managed_child.is_none(),
        "an adopted forward must not be duplicated, and must not be ours to kill"
    );
    drop(held);
}

#[test]
fn disconnect_returns_to_off_and_gives_the_proxy_url_up() {
    let (held, port) = listening();
    let mut tunnel = LubmiTunnel::new(LubmiConfig {
        local_port: port,
        ..LubmiConfig::default()
    });
    tunnel.connect().expect("adopted");
    assert!(tunnel.proxy_url().is_some());

    tunnel.disconnect();
    assert_eq!(tunnel.state(), &VpnState::Off);
    assert_eq!(
        tunnel.proxy_url(),
        None,
        "a stopped tunnel hands out no exit"
    );
    assert!(tunnel.managed_child.is_none());

    // Stopping it twice is the same statement twice, not an error about a child that is already gone.
    tunnel.disconnect();
    assert_eq!(tunnel.state(), &VpnState::Off);
    drop(held);
}

/// `Drop` calls `disconnect`, so it must be able to run on a tunnel that never started anything: the
/// forward belongs to whoever opened it, and the next controller is meant to find it there.
#[test]
fn dropping_an_adopted_tunnel_leaves_the_forward_up() {
    let (held, port) = listening();
    let config = LubmiConfig {
        local_port: port,
        ..LubmiConfig::default()
    };
    {
        let mut tunnel = LubmiTunnel::new(config.clone());
        tunnel.connect().expect("adopted");
    }

    let mut again = LubmiTunnel::new(config);
    let state = again
        .connect()
        .expect("the port was still listening for the second tunnel to adopt");
    assert!(matches!(state, VpnState::Connected { .. }));
    assert!(again.managed_child.is_none());
    drop(held);
}

/// A country that fails the check never reaches a process. This is the assertion that matters for
/// injection: the refusal has to happen before `Command::new("ssh")`, so a test that ran the command on a
/// host with nezopt configured would be a test that rotated a real exit.
#[test]
fn rotate_country_refuses_before_it_touches_ssh() {
    let tunnel = LubmiTunnel::new(LubmiConfig::default());
    for bad in ["; rm -rf ~", "usa", "", "it -o ProxyCommand=evil"] {
        let error = tunnel
            .rotate_country(Some(bad))
            .expect_err("a non-country must be refused, not run");
        assert!(
            error.contains("two-letter"),
            "{bad:?} got past the country check: {error}"
        );
    }
}

// What is *not* tested here, and why: the failure path of `connect` (every route down, the state left at
// `Error`) and the killing of a child it started. Both need an `ssh` that really fails to connect, so
// either the test depends on a binary and a network the build host may not have or it spawns processes on
// a person's machine to watch them die. The argument lists above are what decides which ssh those paths
// start, and they are checked exactly; the port probe is checked against a real listener. The same goes for
// [`crate::tailscale::program`] and the two functions that run it: whether `tailscale` is on the PATH of the
// machine a test runs on is not the code's business, so `discover_peers` is tested at the payload
// (`parse_status`) and `set_exit_node` at the arguments (`exit_node_args`). Proof of the whole chain belongs
// to a run against a tailnet.

/// The payload of a `tailscale status --json` on a tailnet with machines on it: node keys for names, the
/// fields the menu reads among the ones it does not, and every kind of peer the menu has to decide about —
/// online and offline, exit-capable and not, named and only a DNS name, with an IPv4 and with only IPv6.
const STATUS: &str = r#"{
  "Version": "1.90.5",
  "IPNVersion": "1.90.5-t012345678",
  "BackendState": "Online",
  "Self": {
    "PublicKey": "nodekey:self0000000000000000000000000000000000000000000000000000000000",
    "HostName": "nezopt",
    "DNSName": "nezopt.tailnet-ab12cd.ts.net.",
    "TailscaleIPs": ["100.101.102.103", "fd7a::1"],
    "OS": "linux",
    "UserID": 1000,
    "Online": true,
    "ExitNodeOption": false,
    "KeyExpiry": "2027-03-04T10:11:12Z"
  },
  "Peer": {
    "nodekey:raffa000000000000000000000000000000000000000000000000000000000": {
      "PublicKey": "nodekey:raffa000000000000000000000000000000000000000000000000000000000",
      "HostName": "raffa",
      "DNSName": "raffa.tailnet-ab12cd.ts.net.",
      "TailscaleIPs": ["100.74.158.126", "fd7a::5"],
      "OS": "linux",
      "Online": true,
      "ExitNodeOption": true,
      "ExitNode": false,
      "Added": "2025-11-02T09:31:04Z",
      "LastSeen": "2026-12-02T06:01:02Z",
      "LastWrite": "2026-12-01T09:14:22.118091541Z",
      "RxBytes": 4471820,
      "TxBytes": 132094,
      "Removed": false,
      "TrustIdentity": false,
      "Lite": false,
      "PeerAPIURL": "http://100.74.158.126:59490"
    },
    "nodekey:oracle00000000000000000000000000000000000000000000000000000000": {
      "PublicKey": "nodekey:oracle00000000000000000000000000000000000000000000000000000000",
      "HostName": "oracle-p2",
      "DNSName": "oracle-p2.tailnet-ab12cd.ts.net.",
      "TailscaleIPs": ["100.115.15.36", "fd7a::9"],
      "OS": "linux",
      "Online": true,
      "ExitNodeOption": true,
      "ExitNode": true,
      "Removed": false
    },
    "nodekey:lubmipc0000000000000000000000000000000000000000000000000000000": {
      "PublicKey": "nodekey:lubmipc0000000000000000000000000000000000000000000000000000000",
      "HostName": "lubmipc",
      "TailscaleIPs": ["100.120.4.7", "fd7a::12"],
      "OS": "openwrt",
      "Online": true,
      "Removed": false
    },
    "nodekey:hotel000000000000000000000000000000000000000000000000000000000": {
      "HostName": "hotel-desk",
      "TailscaleIPs": ["100.88.2.2"],
      "OS": "windows",
      "Online": false,
      "ExitNodeOption": true,
      "Removed": false
    },
    "nodekey:phone0000000000000000000000000000000000000000000000000000000000": {
      "HostName": "old-phone",
      "TailscaleIPs": [],
      "OS": "iOS",
      "Online": true,
      "ExitNodeOption": true,
      "Removed": false
    },
    "nodekey:unnamed00000000000000000000000000000000000000000000000000000000": {
      "DNSName": "unnamed.tailnet-ab12cd.ts.net.",
      "TailscaleIPs": ["fd7a::22"],
      "Online": true,
      "Removed": false
    }
  }
}"#;

/// The online devices, in the order the menu has to show them, with the address each one is switched to.
#[test]
fn a_status_payload_becomes_the_devices_that_can_carry_traffic() {
    let peers = parse_status(STATUS).expect("the payload parses");
    let names: Vec<&str> = peers.iter().map(|peer| peer.hostname.as_str()).collect();
    // Exit-node-capable first (`oracle-p2`, `raffa`), then the rest by name (`lubmipc`, `unnamed`).
    assert_eq!(
        names,
        ["oracle-p2", "raffa", "lubmipc", "unnamed"],
        "{peers:?}"
    );

    // The offline one is not a route, however capable it claims to be, and the device with no address
    // cannot be switched to at all.
    assert!(
        !names.iter().any(|name| name.contains("hotel")),
        "an offline peer is offered: {names:?}"
    );
    assert!(
        !names.iter().any(|name| name.contains("phone")),
        "a peer with no address is offered"
    );

    let oracle = &peers[0];
    assert_eq!(
        *oracle,
        TailscalePeer {
            hostname: "oracle-p2".into(),
            // The IPv4 of two addresses, because that is what `--exit-node=` is usually given and what the
            // row can show on one line.
            ip: "100.115.15.36".into(),
            os: "linux".into(),
            online: true,
            exit_node_option: true,
            // The peer tailscale is exiting through right now, which is the menu's check mark.
            active_exit: true,
        }
    );
    assert_eq!(peers[1].ip, "100.74.158.126");
    assert!(!peers[1].active_exit, "and only one of them is the exit");

    // A device that offers nothing is still a device: it sorts last rather than disappearing, because
    // turning an exit node on is the person's to do and the refusal is worth reading.
    assert!(!peers[2].exit_node_option);
    assert_eq!(
        peers[2].os, "openwrt",
        "the Lubmi box is on the tailnet too"
    );

    // No `HostName` at all: the first label of `DNSName` is the name a person would recognise, and a peer
    // with only a `fd7a::` address is offered that address rather than dropped.
    assert_eq!(peers[3].hostname, "unnamed");
    assert_eq!(peers[3].ip, "fd7a::22");
    assert_eq!(peers[3].os, "", "and tailscale did not say what it runs");

    // This machine is never its own exit.
    assert!(
        !names.contains(&"nezopt"),
        "the tailnet's own device was listed as a peer"
    );
}

/// What the menu is really for: a tailnet that answers, and the three states of a payload that does not.
#[test]
fn a_status_that_says_nothing_about_peers_is_answered_with_nothing() {
    // Signed out, or a tailnet with only this machine on it: no `Peer` is a state, not a failure to read.
    for quiet in [
        r#"{"Version": "1.90.5", "BackendState": "NeedsLogin"}"#,
        r#"{"Peer": null}"#,
        r#"{"Peer": {}}"#,
    ] {
        assert!(
            parse_status(quiet)
                .expect("an answer of nothing is still an answer")
                .is_empty(),
            "{quiet}"
        );
    }

    // What is not JSON, and what is JSON with something where the peers belong.
    let broken = parse_status("tailscale: command not found").expect_err("not JSON");
    assert!(broken.contains("not JSON"), "{broken}");
    let list = parse_status(r#"{"Peer": ["raffa"]}"#).expect_err("a list, not a device per name");
    assert!(list.contains("peers"), "{list}");
}

/// Only a name and an address, and nothing that could be read as another argument.
#[test]
fn a_target_is_an_address_or_a_name_and_nothing_else() {
    for good in [
        "100.74.158.126",
        "100.115.15.36",
        "fd7a::22",
        "raffa",
        "oracle-p2",
        "lubmipc.tailnet-ab12cd.ts.net.",
    ] {
        assert!(is_safe_target(good), "{good:?} refused as a target");
    }

    // Every one of these is a value that a shell, or the CLI's own flag parser, would have opinions about.
    for bad in [
        "",
        " ",
        "raffa laptop",
        "-exit-node=100.1.2.3",
        "--exit-node=100.1.2.3",
        "100.1.2.3; shutdown",
        "100.1.2.3 && reboot",
        "100.1.2.3|cat /etc/passwd",
        "$(whoami)",
        "raffa\nlubmipc",
        "100.1.2.3'",
        "root@100.1.2.3",
        "100.1.2.3/",
        "raffa!",
        "100.1.2.3`id`",
    ] {
        assert!(!is_safe_target(bad), "{bad:?} accepted as a target");
    }

    // A full DNS name's own limit, and one character past it: a name that long is not one MagicDNS writes.
    let long = "a".repeat(253);
    assert!(is_safe_target(&long), "253 is a name");
    assert!(!is_safe_target(&format!("{long}a")), "254 is a paragraph");
}

/// The CLI's argument list, exactly: this is what decides what `tailscale set` does to a machine.
#[test]
fn the_exit_node_argument_is_one_flag_and_nothing_that_could_be_another() {
    assert_eq!(
        status_args(),
        vec!["status".to_string(), "--json".to_string()]
    );
    assert_eq!(
        exit_node_args(Some("100.74.158.126")).unwrap(),
        vec!["set".to_string(), "--exit-node=100.74.158.126".to_string()]
    );
    assert_eq!(
        exit_node_args(Some("raffa")).unwrap(),
        vec!["set".to_string(), "--exit-node=raffa".to_string()]
    );
    // Nothing after the `=` is how the CLI is told to stop using one, which is what `None` means.
    assert_eq!(
        exit_node_args(None).unwrap(),
        vec!["set".to_string(), "--exit-node=".to_string()]
    );

    for bad in ["100.1.2.3; shutdown", "raffa laptop", "", "$(whoami)"] {
        let error = exit_node_args(Some(bad)).expect_err("{bad} reached an argument list");
        assert!(
            error.contains("not a Tailscale address") && error.contains(bad),
            "unhelpful refusal for {bad:?}: {error}"
        );
    }
}

/// Where the CLI might be, in the order they should be tried.
#[test]
fn the_cli_is_looked_for_in_path_and_on_macos_in_the_app_bundle() {
    let path =
        std::env::join_paths(["/usr/bin", "", "/sbin"]).expect("two directories and an empty one");
    let out = candidates_from(&path);
    assert_eq!(
        &out[..2],
        [
            std::path::PathBuf::from("/usr/bin/tailscale"),
            std::path::PathBuf::from("/sbin/tailscale"),
        ],
        "the empty entry is not a directory to look in: {out:?}"
    );

    #[cfg(target_os = "macos")]
    assert_eq!(
        out.last(),
        Some(&std::path::PathBuf::from(crate::tailscale::TAILSCALE_APP)),
        "a browser started from the dock has the launcher's PATH, and the bundle is where its binary is"
    );
    #[cfg(not(target_os = "macos"))]
    assert_eq!(out.len(), 2, "no bundle is looked for off macOS: {out:?}");

    // A PATH of nothing at all still leaves the places the bundle could be, and never an empty path.
    assert!(
        candidates_from(std::ffi::OsStr::new(""))
            .iter()
            .all(|c| c.file_name().is_some())
    );
}

/// A controller whose residential route is the port `held` is listening on, so that no `ssh` is started for
/// a tunnel that is already up, and whose tailnet steps go to `remember`.
fn controller(port: u16) -> VpnController {
    forget();
    VpnController::with_runner(
        LubmiConfig {
            local_port: port,
            ..LubmiConfig::default()
        },
        remember,
    )
}

/// The nine ways two of the three routes can be put together, and the order each one has to happen in.
#[test]
fn every_route_change_names_its_steps_before_any_of_them_runs() {
    let off = VpnTarget::Off;
    let lubmi = VpnTarget::LubmiMysterium;
    let raffa = device("raffa", "100.74.158.126");
    let oracle = device("oracle-p2", "100.115.15.36");
    let use_raffa = RouteAction::UseExitNode {
        ip: "100.74.158.126".to_string(),
    };
    let use_oracle = RouteAction::UseExitNode {
        ip: "100.115.15.36".to_string(),
    };

    assert!(
        route_actions(&off, &off).is_empty(),
        "direct to direct is nothing to do"
    );
    assert!(
        route_actions(&lubmi, &lubmi).is_empty(),
        "the route already in use is not re-negotiated"
    );
    assert!(
        route_actions(&raffa, &raffa).is_empty(),
        "pressing the row that is marked changes nothing"
    );

    assert_eq!(route_actions(&off, &lubmi), vec![RouteAction::StartTunnel]);
    assert_eq!(route_actions(&lubmi, &off), vec![RouteAction::StopTunnel]);
    assert_eq!(route_actions(&off, &raffa), vec![use_raffa.clone()]);
    assert_eq!(
        route_actions(&raffa, &off),
        vec![RouteAction::ClearExitNode]
    );

    // The two that matter: what is in use goes down before what was asked for comes up.
    assert_eq!(
        route_actions(&lubmi, &raffa),
        vec![RouteAction::StopTunnel, use_raffa.clone()]
    );
    assert_eq!(
        route_actions(&raffa, &lubmi),
        vec![RouteAction::ClearExitNode, RouteAction::StartTunnel]
    );

    // One tailnet device to another is one `set`. A clear in between would be a moment with no exit at all,
    // and the pages that load in that moment go out direct.
    assert_eq!(route_actions(&raffa, &oracle), vec![use_oracle]);
}

/// The gateway is a route like any other, which means the same two rules hold for it: what is in use comes down
/// before what is asked for goes up, and an exit node hands over to another in one step. Only the plan is tested
/// here — carrying it out runs `ssh` against a box and `tailscale` against a daemon, which is not a unit test's
/// business — and the plan is the whole of what decides whether a machine is left routed into a gateway that
/// never stood up.
#[test]
fn the_gateway_is_taken_down_before_anything_else_comes_up() {
    use crate::IpType;

    let off = VpnTarget::Off;
    let lubmi = VpnTarget::LubmiMysterium;
    let raffa = device("raffa", "100.74.158.126");
    let gateway = VpnTarget::LubmiGateway { country: "DE".to_string(), ip_type: IpType::Residential };

    // Pressing the row that is marked is nothing to do: a second connect would drop a working exit for a
    // replacement nobody asked for.
    assert!(route_actions(&gateway, &gateway).is_empty(), "the gateway row already marked changes nothing");

    // Going off, or back to the residential forward, stands the box down first: a `ClearExitNode` alone would
    // leave a Mysterium session running on `lubmipc` that nobody owns any more.
    assert_eq!(route_actions(&gateway, &off), vec![RouteAction::DisconnectGateway]);
    assert_eq!(
        route_actions(&gateway, &lubmi),
        vec![RouteAction::DisconnectGateway, RouteAction::StartTunnel]
    );

    // A gateway to another country is one connect, not a disconnect and a connect: the box replaces its own exit,
    // and this machine's route never goes empty.
    let elsewhere = VpnTarget::LubmiGateway { country: "US".to_string(), ip_type: IpType::Hosting };
    assert_eq!(
        route_actions(&gateway, &elsewhere),
        vec![RouteAction::ConnectGateway { country: "US".to_string(), ip_type: IpType::Hosting }]
    );

    // The gateway's connect sets the very exit node a tailnet device would be given, so the handover is one
    // `set` with no gap in it — in either direction.
    assert_eq!(
        route_actions(&gateway, &raffa),
        vec![RouteAction::UseExitNode { ip: "100.74.158.126".to_string() }]
    );
    assert_eq!(
        route_actions(&raffa, &gateway),
        vec![RouteAction::ConnectGateway { country: "DE".to_string(), ip_type: IpType::Residential }]
    );
    assert_eq!(
        route_actions(&off, &gateway),
        vec![RouteAction::ConnectGateway { country: "DE".to_string(), ip_type: IpType::Residential }]
    );

    // One word for the pill, and it is the country that was asked for.
    assert_eq!(gateway.name(), Some("DE"));
    assert_eq!(elsewhere.name(), Some("US"), "and the kind is not part of the name the pill has room for");
}

/// `Off` -> `LubmiMysterium`: the adopted forward is the route, and the CLI is left alone.
#[test]
fn the_residential_route_is_the_one_that_hands_out_a_proxy() {
    let (held, port) = listening();
    let mut switch = controller(port);
    assert!(
        !switch.connected(),
        "a controller that has been asked for nothing is direct"
    );
    assert_eq!(switch.name(), None, "and has no exit to name");

    let reached = switch
        .apply(VpnTarget::LubmiMysterium)
        .expect("an open port is the route");
    assert_eq!(reached, VpnTarget::LubmiMysterium);
    assert_eq!(switch.target(), &VpnTarget::LubmiMysterium);
    assert!(switch.connected());
    assert_eq!(switch.name(), Some(crate::LUBMI_NAME));
    let proxy = format!("http://127.0.0.1:{port}");
    assert_eq!(switch.proxy_url(), Some(proxy.as_str()));
    assert!(matches!(switch.state(), VpnState::Connected { .. }));
    assert!(
        asked().is_empty(),
        "the residential route has no business with the tailnet's CLI"
    );
    drop(held);
}

/// `LubmiMysterium` -> `TailscaleExit`: the forward is stopped, the exit is set, and the proxy goes with the
/// forward it belonged to.
#[test]
fn leaving_residential_for_a_tailnet_device_stops_the_forward_first() {
    let (held, port) = listening();
    let mut switch = controller(port);
    switch.apply(VpnTarget::LubmiMysterium).expect("adopted");

    let raffa = device("raffa", "100.74.158.126");
    assert_eq!(
        switch
            .apply(raffa.clone())
            .expect("the fake tailnet always agrees"),
        raffa
    );

    assert_eq!(
        asked(),
        vec![vec![
            "set".to_string(),
            "--exit-node=100.74.158.126".to_string()
        ]]
    );
    assert!(
        switch.connected(),
        "a tailnet exit is a route the pill has to light for"
    );
    assert_eq!(
        switch.name(),
        Some("raffa"),
        "and it is the device's own name"
    );
    assert_eq!(
        switch.proxy_url(),
        None,
        "it is not a proxy, and the forward that was one is stopped"
    );
    assert_eq!(
        switch.state(),
        &VpnState::Off,
        "which is what the tunnel says it is"
    );
    drop(held);
}

/// `TailscaleExit` -> another `TailscaleExit`: one command, so that the handover has no gap in it.
#[test]
fn one_tailnet_device_hands_over_to_the_next_without_a_gap() {
    let (held, port) = listening();
    let mut switch = controller(port);
    let raffa = device("raffa", "100.74.158.126");
    let oracle = device("oracle-p2", "100.115.15.36");
    switch.apply(raffa.clone()).expect("raffa");
    switch.apply(oracle.clone()).expect("oracle-p2");

    let args = asked();
    assert_eq!(
        args,
        vec![
            vec!["set".to_string(), "--exit-node=100.74.158.126".to_string()],
            vec!["set".to_string(), "--exit-node=100.115.15.36".to_string()],
        ],
        "two sets and no clear between them"
    );
    assert_eq!(switch.target(), &oracle);
    assert!(switch.proxy_url().is_none(), "neither route is a proxy");
    drop(held);
}

/// `TailscaleExit` -> `LubmiMysterium`: the exit is let go of before the forward is asked for.
#[test]
fn going_back_to_residential_clears_the_exit_before_it_opens_the_forward() {
    let (held, port) = listening();
    let mut switch = controller(port);
    switch
        .apply(device("raffa", "100.74.158.126"))
        .expect("raffa");
    switch.apply(VpnTarget::LubmiMysterium).expect("and back");

    let args = asked();
    assert_eq!(args.len(), 2, "{args:?}");
    assert_eq!(
        exit_arg(&args[0]),
        Some("100.74.158.126"),
        "the exit was set"
    );
    assert_eq!(
        exit_arg(&args[1]),
        Some(""),
        "and cleared with the flag and no value"
    );
    assert_eq!(switch.target(), &VpnTarget::LubmiMysterium);
    assert!(
        switch.proxy_url().is_some(),
        "which is the route that has a proxy to hand out"
    );
    drop(held);
}

/// Both halves of a switch are recorded only when they worked, which is what makes a failure say the truth.
#[test]
fn a_refused_switch_leaves_only_what_actually_survived_it() {
    let (held, port) = listening();
    let mut switch = controller(port);
    let raffa = device("raffa", "100.74.158.126");
    switch.apply(raffa.clone()).expect("on raffa");

    // The exit node would not let go, so the machine is still going through it: a controller that said
    // `Off` here would be a controller that said the traffic was direct when it was not.
    switch.run = refuse;
    let error = switch
        .apply(VpnTarget::LubmiMysterium)
        .expect_err("the fake tailnet refuses");
    assert!(error.contains("not logged out"), "{error}");
    assert_eq!(
        switch.target(),
        &raffa,
        "the route that refused to come down is still the route"
    );
    assert!(switch.connected(), "and it is still a route");
    assert!(
        switch.proxy_url().is_none(),
        "the forward it was asked for was never started"
    );

    // Nothing had been taken down yet when the second refusal came, so this one is `Off`.
    let mut fresh = VpnController::with_runner(
        LubmiConfig {
            local_port: port,
            ..LubmiConfig::default()
        },
        refuse,
    );
    let error = fresh
        .apply(raffa.clone())
        .expect_err("no exit node to be had");
    assert!(error.contains("tailscale set"), "{error}");
    assert_eq!(
        fresh.target(),
        &VpnTarget::Off,
        "a switch that never started is not a route"
    );
    assert!(!fresh.connected());
    drop(held);
}

/// The one value that comes from a menu is vetted before any process is asked for it.
#[test]
fn a_target_that_is_not_an_address_never_reaches_the_cli() {
    let (held, port) = listening();
    let mut switch = controller(port);
    for bad in [
        "100.1.2.3; shutdown",
        "raffa laptop",
        "$(whoami)",
        "",
        "-exit-node=x",
    ] {
        let error = switch
            .apply(device("raffa", bad))
            .expect_err("{bad} must be refused, not run");
        assert!(
            error.contains("not a Tailscale address"),
            "{bad:?}: {error}"
        );
    }
    assert!(
        asked().is_empty(),
        "the refusal happened before a process could be started"
    );
    assert_eq!(switch.target(), &VpnTarget::Off, "and nothing was claimed");
    drop(held);
}

/// `disconnect` is the switch to `Off`, and says so in the same words.
#[test]
fn disconnect_goes_back_to_direct() {
    let (held, port) = listening();
    let mut switch = controller(port);
    switch.apply(VpnTarget::LubmiMysterium).expect("adopted");

    assert_eq!(
        switch.disconnect().expect("a forward this crate can stop"),
        VpnTarget::Off
    );
    assert_eq!(switch.target(), &VpnTarget::Off);
    assert!(!switch.connected());
    assert_eq!(switch.name(), None);
    assert_eq!(
        switch.proxy_url(),
        None,
        "a route that is down hands out no exit"
    );
    assert!(
        asked().is_empty(),
        "the residential route never needed the CLI, going up or coming down"
    );

    // Twice is the same statement twice.
    assert_eq!(switch.disconnect().expect("already direct"), VpnTarget::Off);
    drop(held);
}

/// What a controller that closes leaves behind: no exit node it set, and no clear of one it never set.
#[test]
fn dropping_clears_the_exit_it_set_and_nobody_elses() {
    let (held, port) = listening();
    {
        let mut switch = controller(port);
        switch.apply(VpnTarget::LubmiMysterium).expect("adopted");
    }
    assert!(
        asked().is_empty(),
        "a residential route was never the tailnet's to clear"
    );

    let raffa = device("raffa", "100.74.158.126");
    {
        let mut switch = controller(port);
        switch.apply(raffa).expect("raffa");
    }
    let args = asked();
    assert_eq!(
        args.len(),
        2,
        "the set, then the clear that leaving it running would need: {args:?}"
    );
    assert_eq!(
        exit_arg(&args[1]),
        Some(""),
        "a closed browser does not route the machine through another"
    );
    drop(held);
}
