/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::net::Ipv4Addr;
use std::net::SocketAddr;
use std::net::SocketAddrV4;

/// The host every route ends on. The browser is told one address whatever brought it up, so a forward
/// started by `lubmi-resi` and one started here are the same thing to an engine.
pub(crate) const PROXY_HOST: &str = "127.0.0.1";

/// The port `cmvpn-proxy.service` on `lubmipc` (`10.200.0.2:18999`) reaches the build host's own loopback on:
/// the far end of a jump forward, where `lubmi-resi up` has already put the residential proxy.
pub(crate) const REMOTE_PROXY_PORT: u16 = 18888;

/// The machine's own proxy port, the one `about:config`-style wiring and every `-L` agree on.
const DEFAULT_LOCAL_PORT: u16 = 18888;

/// Lubmi's box on the LAN, as `user@address`.
const DEFAULT_LUBMI_HOST: &str = "lubmi@192.168.1.32";

/// The same box by its tailnet name, as `lubmipc` answers to it under MagicDNS. The LAN address above only
/// answers on the LAN, and this is what makes the residential exit reachable from anywhere the tailnet is.
const DEFAULT_LUBMI_TAILSCALE_HOST: &str = "lubmi@lubmipc";

/// `cmvpn-proxy.service` on `lubmipc`, as the Lubmi box sees it.
const DEFAULT_REMOTE_TARGET: &str = "10.200.0.2:18999";

/// Where the residential proxy is, and the ways to it. Nothing here is discovered at run time: the
/// hosts are names in `~/.ssh/config`, addresses on the LAN or names MagicDNS resolves on the tailnet, and
/// all of them are given, because a browser that guesses where its traffic exits is a browser nobody can
/// trust.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LubmiConfig {
    /// The loopback port to hand the engine as its proxy, and to open if it is not open.
    pub local_port: u16,
    /// The Lubmi box under every name this machine may reach it by, tried in order for the direct forward:
    /// the LAN address first, then the tailnet name, so the residential exit works away from the LAN too.
    pub lubmi_hosts: Vec<String>,
    /// `address:port` of the proxy on lubmipc, as the Lubmi box reaches it.
    pub remote_target: String,
    /// Tried in order when no Lubmi name answers from here. These are ssh config aliases, so
    /// the port and the key stay in the config instead of being repeated into every argument list.
    pub jump_hosts: Vec<String>,
}

impl Default for LubmiConfig {
    fn default() -> Self {
        LubmiConfig {
            local_port: DEFAULT_LOCAL_PORT,
            lubmi_hosts: vec![
                DEFAULT_LUBMI_HOST.into(),
                DEFAULT_LUBMI_TAILSCALE_HOST.into(),
            ],
            remote_target: DEFAULT_REMOTE_TARGET.into(),
            jump_hosts: vec!["the build host".into(), "buildhost-remote".into()],
        }
    }
}

impl LubmiConfig {
    /// The proxy string for an engine: HTTP CONNECT over loopback, never a SOCKS half-configuration and
    /// never a name that could resolve somewhere else.
    pub fn proxy_url(&self) -> String {
        format!("http://{PROXY_HOST}:{}", self.local_port)
    }

    /// The same endpoint in the form a socket takes. [`PROXY_HOST`] is the dotted spelling of the
    /// `LOCALHOST` below, and the two stay that way: a proxy at a name is a proxy at whatever the
    /// resolver says today.
    pub(crate) fn proxy_addr(&self) -> SocketAddr {
        SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.local_port))
    }
}
