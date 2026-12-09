/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! One controller for the three ways out, so that choosing a route means choosing one thing.
//!
//! The browser has a pill, and behind the pill there are now three mechanisms that do not look alike at all:
//! an `ssh -N -L` this crate owns ([`LubmiTunnel`]), a switch in somebody else's daemon
//! ([`set_exit_node`](crate::set_exit_node)) and the Mysterium gateway on `lubmipc`
//! ([`LubmiGateway`](crate::LubmiGateway)), which is both of those in one step. What they have in common is
//! that only one of them should be in effect, and that a person pressing a menu row should not have to know
//! which one is in effect now.
//!
//! [`VpnController::apply`] is the whole answer: it takes the route down before it puts the next one up, and
//! the order it will use is [`route_actions`] — a value, so that the handover is readable and testable
//! without touching either a tunnel or a tailnet. [`VpnTarget`] is what the switch ends on, and it is the
//! state the pill is drawn from.
//!
//! The controller owns what it starts, and nothing more: an adopted forward is left up by
//! [`LubmiTunnel`] itself, and an exit node this process never set is never cleared here.

use crate::config::LubmiConfig;
use crate::gateway::LubmiGateway;
use crate::state::GatewayState;
use crate::state::IpType;
use crate::state::VpnState;
use crate::tailscale::exit_node_args;
use crate::tailscale::run_tailscale;
use crate::tunnel::LubmiTunnel;

/// The word the pill and the menu use for the residential route. Short because the row has to hold it next
/// to an address.
pub const LUBMI_NAME: &str = "lubmi";

/// Which way the browser's traffic is leaving.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VpnTarget {
    /// Out as it came: no forward, no exit node.
    Off,
    /// Through the Lubmi Mysterium residential proxy, on the loopback port [`LubmiConfig`] names.
    LubmiMysterium,
    /// Through another device on the tailnet, as a Tailscale exit node. `ip` is what the CLI is given and
    /// `hostname` is what the person is shown, both from the [`TailscalePeer`](crate::TailscalePeer) that
    /// was picked.
    TailscaleExit { hostname: String, ip: String },
    /// Through the Mysterium gateway on `lubmipc`, as a Tailscale exit node to the box itself. `country` is the
    /// two-letter code asked of the gateway and `ip_type` whether it should be residential or hosting; both are
    /// vetted before they become arguments (`[LubmiGateway](crate::LubmiGateway)`). The route is in use only when
    /// the gateway has verified its exit from the public internet — a process running on `lubmipc` is not, by
    /// itself, a connection this machine is going through.
    LubmiGateway { country: String, ip_type: IpType },
}

impl VpnTarget {
    /// The name of the route, for a pill that has room for one word — and `None` when there is no route to
    /// name, which is the difference between a pill that says `VPN` and one that says what it goes through.
    pub fn name(&self) -> Option<&str> {
        match self {
            VpnTarget::Off => None,
            VpnTarget::LubmiMysterium => Some(LUBMI_NAME),
            VpnTarget::TailscaleExit { hostname, .. } => Some(hostname.as_str()),
            // The gateway is named by the country it was asked for: one word a person can read back.
            VpnTarget::LubmiGateway { country, .. } => Some(country.as_str()),
        }
    }
}

/// One step of a switch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RouteAction {
    /// Stop the forward this crate started, and leave the one it only adopted where it is.
    StopTunnel,
    /// Bring the residential proxy up on the loopback port.
    StartTunnel,
    /// `tailscale set --exit-node=`, with nothing after the `=`: back to the tailnet's own routing.
    ClearExitNode,
    /// `tailscale set --exit-node=<ip>`.
    UseExitNode { ip: String },
    /// Ask the Mysterium gateway on `lubmipc` to connect, and — only when it verifies its exit from the public
    /// internet — take this machine's traffic through it as a Tailscale exit node. The two halves are one step
    /// because a pill that lit on the first alone would be claiming a route the traffic is not taking.
    ConnectGateway { country: String, ip_type: IpType },
    /// Ask the gateway to stand down and clear this machine's exit node, in that order of importance: the
    /// routing is this machine's own, and a box left connected behind a machine that gave up its exit is nobody's
    /// traffic. One step for the same reason `ConnectGateway` is one.
    DisconnectGateway,
}

/// The steps that take the machine from one route to another, in the order they have to happen.
///
/// Two rules, both of them about the moment *between* the steps. The route in use is always taken down
/// before the next comes up, because a browser with both a residential forward and a tailnet exit does not
/// have two exits — it has one, chosen by the operating system, and nobody knows which. And one exit node is
/// handed over to another in a single `set`, with no clear in between: the middle of a two-step handover is
/// a moment with no exit at all, and the pages that load in it go out direct.
///
/// Going to the route already in use is no steps at all, so pressing the row that is already marked cannot
/// drop a working route while it re-negotiates.
pub fn route_actions(from: &VpnTarget, to: &VpnTarget) -> Vec<RouteAction> {
    if from == to {
        return Vec::new();
    }
    let mut actions = Vec::with_capacity(2);
    match from {
        VpnTarget::Off => {}
        VpnTarget::LubmiMysterium => actions.push(RouteAction::StopTunnel),
        VpnTarget::TailscaleExit { .. } => {
            // A gateway is an exit node too: the connect's own `set` is the handover, and clearing first would be
            // a moment with no exit at all for the pages that load in it.
            if !matches!(to, VpnTarget::TailscaleExit { .. } | VpnTarget::LubmiGateway { .. }) {
                actions.push(RouteAction::ClearExitNode);
            }
        }
        // The gateway is an exit node too, so the handover to another device is one `set` with no gap in it.
        // Every other way out needs the box stood down and this machine's route given up first, which is the
        // disconnect's own two halves and not two separate steps with a moment of no exit between them.
        VpnTarget::LubmiGateway { .. } => {
            if !matches!(to, VpnTarget::TailscaleExit { .. } | VpnTarget::LubmiGateway { .. }) {
                actions.push(RouteAction::DisconnectGateway);
            }
        }
    }
    match to {
        VpnTarget::Off => {}
        VpnTarget::LubmiMysterium => actions.push(RouteAction::StartTunnel),
        VpnTarget::TailscaleExit { ip, .. } => {
            actions.push(RouteAction::UseExitNode { ip: ip.clone() })
        }
        VpnTarget::LubmiGateway { country, ip_type } => {
            actions.push(RouteAction::ConnectGateway { country: country.clone(), ip_type: *ip_type });
        }
    }
    actions
}

/// The pill, the menu and the two mechanisms behind them.
///
/// The switch is a statement about a machine, so `apply` runs children: on a thread that is not the one that
/// paints, which is how the engine uses it. A step is only ever recorded as done once it has worked — a
/// `tailscale` that refused to let go of its old exit leaves the controller still saying it is on that exit,
/// because that is what the machine is doing.
pub struct VpnController {
    tunnel: LubmiTunnel,
    target: VpnTarget,
    /// How the tailnet half of a switch is carried out. The real one runs the CLI; a test substitutes a
    /// recorder, because a unit test that changed the routing of the machine it ran on would be a unit test
    /// that only passes on a machine with no tailnet. `pub(crate)` so that a test can also put a refusal
    /// where the answer would come from, and see which half of a switch survives it.
    pub(crate) run: fn(&[String]) -> Result<(), String>,
    /// What the gateway box last said, from the switch that asked it something. The menu reads it for the exit's
    /// verified address and country; a switch that asked nothing of `lubmipc` leaves it empty rather than
    /// repeating what an earlier one heard.
    gw: Option<GatewayState>,
}

impl VpnController {
    pub fn new(config: LubmiConfig) -> Self {
        VpnController {
            tunnel: LubmiTunnel::new(config),
            target: VpnTarget::Off,
            run: run_tailscale,
            gw: None,
        }
    }

    /// A controller whose tailnet steps go somewhere other than the CLI. The tests' own way in: nothing outside
    /// this crate has a business in standing where the tailnet's CLI would be run.
    #[cfg(test)]
    pub(crate) fn with_runner(
        config: LubmiConfig,
        run: fn(&[String]) -> Result<(), String>,
    ) -> Self {
        VpnController {
            tunnel: LubmiTunnel::new(config),
            target: VpnTarget::Off,
            run,
            gw: None,
        }
    }

    /// Which route is in use. Only ever one of the four, and never one that was asked for and refused.
    pub fn target(&self) -> &VpnTarget {
        &self.target
    }

    /// What the gateway box answered to the last switch that asked it anything: its verified exit address and
    /// country for the menu's row, the state that refused for the note, or `None` while no switch has gone
    /// through `lubmipc`. Nothing here lights a pill on its own — [`GatewayState::is_connected_verified`] is the
    /// only claim of a route, and the route in use is always [`target`](VpnController::target).
    pub fn gateway_report(&self) -> Option<&GatewayState> {
        self.gw.as_ref()
    }

    /// Whether anything stands between the browser and its own address.
    pub fn connected(&self) -> bool {
        self.target != VpnTarget::Off
    }

    /// The name of the route in use, or `None` when there is no route to name.
    pub fn name(&self) -> Option<&str> {
        self.target.name()
    }

    /// The loopback proxy, and only while the residential route is the one in use.
    ///
    /// A tailnet exit needs no proxy — it moves the packets, and pages are pointed at nothing — so answering
    /// here for that route would send the engine's traffic through a port the controller never opened.
    pub fn proxy_url(&self) -> Option<&str> {
        match self.target {
            VpnTarget::LubmiMysterium => self.tunnel.proxy_url(),
            _ => None,
        }
    }

    /// The tunnel's own state, which is where the words of a refused forward live.
    pub fn state(&self) -> &VpnState {
        self.tunnel.state()
    }

    /// Move to `to`, taking the route in use down first.
    ///
    /// Returns the route the machine is actually on, which is `to` when every step worked and something
    /// else when one did not: a switch that failed part way says what survived it rather than what was
    /// asked for. The error is the reason, in the words of whatever refused.
    pub fn apply(&mut self, to: VpnTarget) -> Result<VpnTarget, String> {
        // What the box said belongs to the switch that asked, so an earlier answer is not repeated as a current
        // one: a route change that never mentions `lubmipc` leaves nothing to report about it.
        self.gw = None;
        for action in route_actions(&self.target, &to) {
            let reached = match action {
                RouteAction::StopTunnel | RouteAction::ClearExitNode | RouteAction::DisconnectGateway => VpnTarget::Off,
                RouteAction::StartTunnel | RouteAction::UseExitNode { .. } | RouteAction::ConnectGateway { .. } => to.clone(),
            };
            if let Err(why) = self.perform(&action) {
                return Err(why);
            }
            self.target = reached;
        }
        Ok(self.target.clone())
    }

    /// Back to the machine's own address, with what it ended on — the same answer [`apply`] gives, since
    /// going nowhere is a switch like any other.
    pub fn disconnect(&mut self) -> Result<VpnTarget, String> {
        self.apply(VpnTarget::Off)
    }

    /// The tunnel is left to its own `Drop` for the `ssh` it started, which is the same rule in both places:
    /// stop what you started, and nothing you did not.
    fn perform(&mut self, action: &RouteAction) -> Result<(), String> {
        match action {
            RouteAction::StopTunnel => {
                self.tunnel.disconnect();
                Ok(())
            }
            RouteAction::StartTunnel => self.tunnel.connect().map(|_| ()),
            RouteAction::ClearExitNode => {
                let args = exit_node_args(None)?;
                (self.run)(&args)
            }
            RouteAction::UseExitNode { ip } => {
                let args = exit_node_args(Some(ip))?;
                (self.run)(&args)
            }
            // The gateway owns its own two halves: ask the box to connect, and only when it verifies its exit
            // take this machine's traffic through it. The answer is kept for the menu — it is the only place the
            // exit's real address and country come from — and only a `ConnectedVerified` is the step working, so
            // a route is never recorded on the strength of a process running.
            RouteAction::ConnectGateway { country, ip_type } => {
                let state = LubmiGateway::new().connect_and_route(country, *ip_type);
                let words = state.summary_line();
                let reached = state.is_connected_verified();
                self.gw = Some(state);
                if reached { Ok(()) } else { Err(words) }
            }
            // The same rule coming back: the box stood down *and* this machine gave up its exit node, or the
            // route is still in use and says so. `Off` is the only answer that means the traffic is home.
            RouteAction::DisconnectGateway => {
                let state = LubmiGateway::new().disconnect_and_restore();
                let words = state.summary_line();
                let reached = matches!(state, GatewayState::Off);
                self.gw = Some(state);
                if reached { Ok(()) } else { Err(words) }
            }
        }
    }
}

/// What a controller that goes out of scope leaves behind: no forward, and no exit node it set.
///
/// The forward is the tunnel's own business. The exit node is not: a browser that closes while its traffic
/// goes through the device three rooms away has changed the routing of the whole machine for everything else
/// running on it, and left nobody holding the handle that would change it back. A route the person set
/// themselves, before this controller existed, is not cleared — this one never claimed it.
///
/// The gateway route sets the same exit node — the box's own tailnet address — so a closed browser must take
/// this machine's routing back with it there too. Only the client half goes: the box keeps its tunnel until
/// [`VpnController::apply`] says otherwise, which is what `disconnect_and_restore` does on an explicit off.
impl Drop for VpnController {
    fn drop(&mut self) {
        if matches!(self.target, VpnTarget::TailscaleExit { .. } | VpnTarget::LubmiGateway { .. }) {
            if let Ok(args) = exit_node_args(None) {
                let _ = (self.run)(&args);
            }
            self.target = VpnTarget::Off;
        }
    }
}
