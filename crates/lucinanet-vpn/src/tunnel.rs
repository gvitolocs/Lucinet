/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::net::SocketAddr;
use std::net::TcpStream;
use std::process::Child;
use std::process::Command;
use std::process::Stdio;
use std::thread;
use std::time::Duration;
use std::time::Instant;

use crate::config::LubmiConfig;
use crate::config::PROXY_HOST;
use crate::config::REMOTE_PROXY_PORT;
use crate::state::VpnState;

/// How long the first look at the loopback port waits. Something that is up answers as soon as the
/// connect lands, so this is only the patience of a machine under load: 250 ms, and no route is refused
/// because a busy box took longer to answer a loopback SYN.
const PRECHECK: Duration = Duration::from_millis(250);

/// How long one route is given to make the port answer, which is also ssh's own `ConnectTimeout`: waiting
/// past it would be waiting on a hop that has already decided not to answer.
const CONNECT_WAIT: Duration = Duration::from_secs(4);

/// The gap between probes while a forward comes up.
const POLL: Duration = Duration::from_millis(50);

/// The machine `~/bin/lubmi-resi` lives on. Rotation is the build host's business: it is the host that talks to
/// the residential service, not this one.
const ROTATE_HOST: &str = "the build host";

/// How much of ssh's last complaint is kept for an error message, in characters: enough to name the
/// reason, not enough for a banner to push the reason out of view.
const REASON_MAX: usize = 200;

/// The options every forward carries, before its `-L`.
///
/// `BatchMode` so a missing key fails instead of asking for a password on a thread that owns a window;
/// `ExitOnForwardFailure` so an ssh that could not open the port says so by leaving, which is what lets
/// [`connect`](LubmiTunnel::connect) try the next hop early instead of waiting out the whole 4 s; and
/// `ServerAliveInterval` so a route that dies quietly is noticed by the tunnel rather than by a page.
fn ssh_forward_options() -> Vec<String> {
    [
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=4",
        "-o",
        "ServerAliveInterval=30",
        "-o",
        "ExitOnForwardFailure=yes",
        "-N",
    ]
    .map(String::from)
    .to_vec()
}

/// The direct forward: `ssh -N -L <port>:<remote_target> <lubmi_host>`, i.e. the Lubmi box under one of the
/// names it answers to — its LAN address, or its tailnet name — and through it `cmvpn-proxy.service` on lubmipc.
///
/// A vector of arguments and not a command line, so that nothing here is ever handed to a shell — and
/// built where it can be read, so the wiring does not have to guess what a tunnel ran.
pub fn ssh_args_direct(port: u16, remote_target: &str, lubmi_host: &str) -> Vec<String> {
    let mut args = ssh_forward_options();
    args.extend([
        "-L".to_string(),
        format!("{port}:{remote_target}"),
        lubmi_host.to_string(),
    ]);
    args
}

/// The fallback forward: `ssh -N -L <port>:127.0.0.1:18888 <jump_host>`. Nezopt runs `lubmi-resi up`, so
/// its own loopback already is the residential proxy; this only carries that across.
pub fn ssh_args_jump(port: u16, jump_host: &str) -> Vec<String> {
    let mut args = ssh_forward_options();
    args.extend([
        "-L".to_string(),
        format!("{port}:{PROXY_HOST}:{REMOTE_PROXY_PORT}"),
        jump_host.to_string(),
    ]);
    args
}

/// The rotation command, with the country vetted by [`normalize_country`] before it appears.
///
/// `ssh` joins whatever comes after the host back into a single string for the remote shell, so this is
/// the one place in the crate where an argument could become a command. It is the reason
/// [`normalize_country`] exists, and the reason it is called here rather than by whoever passes a country
/// in.
pub fn ssh_args_rotate(country: Option<&str>) -> Result<Vec<String>, String> {
    let mut args = [
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=5",
        ROTATE_HOST,
        "~/bin/lubmi-resi",
        "rotate",
    ]
    .map(String::from)
    .to_vec();
    if let Some(country) = country {
        args.push(normalize_country(country)?);
    }
    Ok(args)
}

/// A Mysterium country selector: two ASCII letters, lower-cased, and nothing else.
///
/// `"it"`, `"fr"`, `"de"` and `"IT"` pass. `""`, `"usa"` and `"; rm -rf"` do not, and get an error rather
/// than a quote: length and alphabet are checked because the value that passes here is a value some other
/// program will put in front of a shell.
pub fn normalize_country(country: &str) -> Result<String, String> {
    let letters = country.as_bytes();
    if letters.len() != 2 || !letters.iter().all(|letter| letter.is_ascii_alphabetic()) {
        return Err(format!("'{country}' is not a two-letter country code"));
    }
    Ok(country.to_ascii_lowercase())
}

/// A two-letter country, upper-cased — the spelling [`crate::gateway`] hands to `lucinavpn-gw --country`, which
/// expects it that way. Same length-and-alphabet check as [`normalize_country`], because the value that passes
/// here is a value some other program will put in front of a shell, and this is the one place a menu's text is
/// vetted before it does.
pub(crate) fn validate_country_upper(country: &str) -> Result<String, String> {
    let letters = country.as_bytes();
    if letters.len() != 2 || !letters.iter().all(|letter| letter.is_ascii_alphabetic()) {
        return Err(format!("'{country}' is not a two-letter country code"));
    }
    Ok(country.to_ascii_uppercase())
}

/// The residential tunnel: the port it is supposed to be on, the `ssh` that may have put it there, and the
/// state that says which of the two it thinks it is.
///
/// It owns only what it started. A forward that was already up when [`LubmiTunnel::connect`] ran is
/// adopted without a handle, and [`LubmiTunnel::disconnect`] leaves it alone — the tunnel somebody else
/// keeps up is theirs to stop. There is no `pkill` anywhere in this crate: a browser that kills processes
/// by name kills the user's own sessions with them.
pub struct LubmiTunnel {
    config: LubmiConfig,
    state: VpnState,
    pub(crate) managed_child: Option<Child>,
}

impl LubmiTunnel {
    pub fn new(config: LubmiConfig) -> Self {
        LubmiTunnel {
            config,
            state: VpnState::Off,
            managed_child: None,
        }
    }

    /// The state, so the strip can show what a failed [`connect`](LubmiTunnel::connect) said.
    pub fn state(&self) -> &VpnState {
        &self.state
    }

    /// The proxy to point pages at, and only while one stands up.
    ///
    /// `None` in every other state is the whole point: wiring that asks this question cannot send a page
    /// out through a route it believes is up when the tunnel says it is not.
    pub fn proxy_url(&self) -> Option<&str> {
        match &self.state {
            VpnState::Connected { proxy, .. } => Some(proxy.as_str()),
            _ => None,
        }
    }

    /// Bring the residential proxy up on `127.0.0.1:<local_port>` and say where it is.
    ///
    /// 1. If the port already answers, the tunnel is not needed: `lubmi-resi up` on the build host, a forward
    ///    started before this window opened, or this same tunnel asked twice. It is adopted as
    ///    `Connected`, and no second `ssh` is started for a port that is already open.
    /// 2. Otherwise the routes are tried in order — the Lubmi box by its LAN address, then by its tailnet
    ///    name, then each jump host — one managed `ssh -N -L` at a time, each given [`CONNECT_WAIT`] to
    ///    make the port answer.
    ///
    /// A route that comes up leaves its child in `managed_child`, so [`disconnect`](LubmiTunnel::disconnect)
    /// can stop it. A route that fails has its child killed and reaped here, before the next one starts:
    /// the failed hops of a reconnect are the easiest way to litter a machine with ssh processes.
    pub fn connect(&mut self) -> Result<VpnState, String> {
        self.state = VpnState::Connecting;
        let addr = self.config.proxy_addr();

        if port_open(&addr, PRECHECK) {
            // Ours and still running: the handle stays, because dropping it would leave a child nobody
            // can wait for. Ours and dead, or not ours at all: there is nothing to keep.
            if !self.child_runs() {
                self.reap_child();
            }
            self.state = connected(&self.config);
            return Ok(self.state.clone());
        }

        // Nothing answers, so anything we started earlier is useless. It goes before another is put in its
        // place, which is also what makes calling this twice safe.
        self.reap_child();

        let routes = self.routes();
        let mut failures = Vec::new();
        for (route, args) in routes {
            match open_forward(&args, &addr) {
                Ok(child) => {
                    self.managed_child = Some(child);
                    self.state = connected(&self.config);
                    return Ok(self.state.clone());
                }
                Err(why) => failures.push(format!("{route}: {why}")),
            }
        }

        let message = format!(
            "no residential proxy answering on {addr} ({} routes tried; {})",
            failures.len(),
            failures.join("; ")
        );
        self.state = VpnState::Error(message.clone());
        Err(message)
    }

    /// Stop the tunnel. The child this crate started is killed and waited; a forward adopted from elsewhere
    /// is left exactly as it was found, and the state goes to `Off` either way.
    pub fn disconnect(&mut self) {
        self.reap_child();
        self.state = VpnState::Off;
    }

    /// Ask the residential service for a different exit: `country`, or wherever it picks next without one.
    ///
    /// The country is vetted by [`normalize_country`] before any process starts, so a caller that passes
    /// through whatever a menu said cannot reach the remote shell; the command itself is argv, so the local
    /// half never sees a shell either. The answer is `lubmi-resi`'s own stdout, trimmed.
    ///
    /// Note this does not need a tunnel of its own: the rotation runs on the build host, which is where the
    /// residential service is whether or not `127.0.0.1:<local_port>` was opened by [`connect`](LubmiTunnel::connect).
    pub fn rotate_country(&self, country: Option<&str>) -> Result<String, String> {
        let args = ssh_args_rotate(country)?;
        let output = Command::new("ssh")
            .args(&args)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("the rotation could not be sent to {ROTATE_HOST}: {error}"))?;
        if !output.status.success() {
            let reason = last_line(&output.stderr);
            return Err(if reason.is_empty() {
                format!("lubmi-resi rotate exited with {}", output.status)
            } else {
                format!("lubmi-resi rotate: {reason}")
            });
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }

    /// The routes to try, in the order that costs least: the Lubmi box by each of its own names — the LAN
    /// address, then the tailnet name that reaches the same box from outside it — and only then the jump
    /// hosts, which go the long way round.
    pub(crate) fn routes(&self) -> Vec<(String, Vec<String>)> {
        let mut routes: Vec<_> = self
            .config
            .lubmi_hosts
            .iter()
            .map(|host| {
                (
                    format!("direct to {host}"),
                    ssh_args_direct(self.config.local_port, &self.config.remote_target, host),
                )
            })
            .collect();
        routes.extend(self.config.jump_hosts.iter().map(|host| {
            (
                format!("via {host}"),
                ssh_args_jump(self.config.local_port, host),
            )
        }));
        routes
    }

    /// Whether the `ssh` we started is still running: `try_wait` answers `None` while it is, and an error
    /// means the child was lost rather than that it stopped.
    fn child_runs(&mut self) -> bool {
        match &mut self.managed_child {
            None => false,
            Some(child) => running(child),
        }
    }

    /// Kill and wait the child we started, then forget it. Ours, always: this is called only on the handle
    /// `connect` took from `open_forward`, and it is what keeps a stopped tunnel from being a zombie.
    fn reap_child(&mut self) {
        if let Some(mut child) = self.managed_child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// No orphan tunnel: a `LubmiTunnel` that goes out of scope takes the `ssh` it started with it, which is
/// the difference between a browser that closes and a machine left with a forward to a residential exit
/// nobody is using. A forward it merely adopted is untouched, as it never was ours to stop.
impl Drop for LubmiTunnel {
    fn drop(&mut self) {
        self.disconnect();
    }
}

/// Whether something accepts TCP on `addr` within `wait`. A proxy that is up answers at once and a closed
/// port is refused at once, so this only ever waits on a machine too busy to answer a loopback connect.
fn port_open(addr: &SocketAddr, wait: Duration) -> bool {
    TcpStream::connect_timeout(addr, wait).is_ok()
}

/// The state of a proxy answering on the configured port. The exit's own identity is not asked and not
/// guessed; see [`VpnState::Connected`].
fn connected(config: &LubmiConfig) -> VpnState {
    VpnState::Connected {
        proxy: config.proxy_url(),
        exit_ip: None,
        country: None,
    }
}

/// Start one `ssh -N -L` and give it [`CONNECT_WAIT`] to make `addr` answer. Either a running child comes
/// back or no child does — a route that failed is killed and reaped here, so the next route starts clean.
fn open_forward(args: &[String], addr: &SocketAddr) -> Result<Child, String> {
    let mut child = Command::new("ssh")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        // Piped, because the reason a hop refused is in what ssh writes and a browser has to say it.
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("ssh could not be started: {error}"))?;

    if forward_came_up(&mut child, addr) {
        return Ok(child);
    }

    // Ours, and it failed: `kill` on a process that already exited is an error and is ignored, and
    // `wait_with_output` then collects the stderr it left behind. The child goes with it — this route has
    // no handle to keep.
    let _ = child.kill();
    let reason = child
        .wait_with_output()
        .map(|output| last_line(&output.stderr))
        .unwrap_or_default();
    Err(format!(
        "no proxy answering {addr} within {}s{}",
        CONNECT_WAIT.as_secs(),
        if reason.is_empty() {
            String::new()
        } else {
            format!(": {reason}")
        }
    ))
}

/// Poll the port until it answers, the child gives up or the wait runs out.
fn forward_came_up(child: &mut Child, addr: &SocketAddr) -> bool {
    let deadline = Instant::now() + CONNECT_WAIT;
    loop {
        if port_open(addr, PRECHECK) {
            return true;
        }
        // `BatchMode` and `ExitOnForwardFailure` mean a hop that will not answer has already left; waiting
        // the rest of the 4 s on a process that is gone would only delay the next route.
        if !running(child) {
            return false;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(POLL);
    }
}

/// Whether the process is still there.
fn running(child: &mut Child) -> bool {
    child
        .try_wait()
        .map(|status| status.is_none())
        .unwrap_or(true)
}

/// The last non-empty line of what ssh wrote: its first lines are banners and warnings, and the reason it
/// gave up comes last. Cut to [`REASON_MAX`] characters, by `char` and not by byte, so a banner in a
/// language the terminal has opinions about cannot panic the browser on the way to an error message.
/// `tailscale`'s complaints are read the same way ([`crate::tailscale`]).
pub(crate) fn last_line(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let line = text
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    line.chars().take(REASON_MAX).collect()
}
