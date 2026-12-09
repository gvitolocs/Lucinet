/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

/// What kind of exit a Mysterium connection wants: residential (a real home line) or hosting (a data-centre
/// address). The word travels to `lucinavpn-gw` as `--ip-type`, so the two spellings here are the only ones
/// that ever become an argument, and [`parse`](IpType::parse) is the one place a menu's text is checked before
/// it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IpType {
    /// A residential exit: traffic leaves through somebody's home line.
    Residential,
    /// A hosting exit: traffic leaves from a data-centre address.
    Hosting,
}

impl IpType {
    /// The word the gateway binary takes on `--ip-type`, and the only spelling of it that reaches an argument.
    pub fn as_str(self) -> &'static str {
        match self {
            IpType::Residential => "residential",
            IpType::Hosting => "hosting",
        }
    }

    /// The one place a menu's text becomes an `IpType`: `residential` and `hosting`, case-sensitively, and
    /// nothing else. Anything wider — a pasted word, a flag, a shell metacharacter — is refused here rather
    /// than handed to the remote shell, which is where it would become a command.
    pub fn parse(text: &str) -> Option<IpType> {
        match text {
            "residential" => Some(IpType::Residential),
            "hosting" => Some(IpType::Hosting),
            _ => None,
        }
    }
}

/// Where the residential tunnel stands, as the browser and the strip above it need to know it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VpnState {
    /// Nothing is listening and nothing is being started.
    Off,
    /// A forward was asked for and the port has not answered yet.
    Connecting,
    /// Pages may go out through `proxy`, an HTTP CONNECT proxy on loopback.
    ///
    /// `exit_ip` and `country` are what the exit says about itself. They stay `None` out of here: finding
    /// them out means asking a server through the proxy, and this crate starts the route without ever
    /// sending a request over it. The wiring that does ask fills them in.
    Connected {
        proxy: String,
        exit_ip: Option<String>,
        country: Option<String>,
    },
    /// Every route failed, in as many words as the failures deserve: which port was looked at, and what
    /// each hop said when it was asked to open it.
    Error(String),
}

/// Where the Mysterium gateway on `lubmipc` stands, as the browser's pill and menu need to know it.
///
/// This is a different thing from [`VpnState`]: that one is the loopback forward this crate opens itself, and
/// this one is the state of a binary running on another box, read back over ssh. The two never share a field —
/// a gateway can be `ConnectedVerified` while the local forward is `Off`, because the traffic leaves by
/// Tailscale exit node rather than through a port this process opened.
///
/// The one rule that holds across every variant: [`is_connected_verified`](GatewayState::is_connected_verified)
/// is true in exactly one of them, and it is the only state a pill may light on. A gateway whose process is up
/// but whose exit has not been checked against the public internet is *not* connected, and this enum is built
/// so that nothing can say otherwise.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GatewayState {
    /// The gateway is down: no network namespace, no Mysterium session, nothing to name.
    Off,
    /// `lubmipc` could not be reached at all — ssh refused, timed out, or the box was not on the tailnet. This
    /// is a statement about the transport, not the gateway, and it names which address was tried so a person
    /// can tell a dead box from a wrong one. No token or cookie travels in `detail`: it is ssh's own last line.
    GatewayUnreachable {
        /// The `user@address` that was tried when nothing answered.
        gateway: String,
        /// What ssh said when it gave up, cut to what fits a note.
        detail: String,
    },
    /// Mysterium will not connect until the person approves in a browser. `auth_url`, when present, is the
    /// address to open; when absent there is no url to offer and the note says so. No cookie or token is ever
    /// carried here — the approval happens on the gateway's own screen, not pasted back through this one.
    LoginRequired {
        /// The `user@address` that said it needs approving.
        gateway: String,
        /// Where to approve, when the gateway could extract one from Mysterium's output.
        auth_url: Option<String>,
        /// What the gateway said it was waiting for.
        detail: String,
    },
    /// A connect was asked for and the namespace is coming up; the exit has not been verified yet.
    Connecting {
        /// The `user@address` that is connecting.
        gateway: String,
        /// The two-letter country that was requested.
        country: String,
        /// Residential or hosting, as requested.
        ip_type: IpType,
    },
    /// The exit is up and its public address has been checked against the internet: the only state a pill may
    /// light on. `exit_ip` and `exit_country` are what the check answered, not what was asked for — they can
    /// differ, and when they do that is worth showing rather than hiding.
    ConnectedVerified {
        /// The `user@address` that is connected.
        gateway: String,
        /// The country that was requested.
        requested_country: String,
        /// Residential or hosting, as requested.
        ip_type: IpType,
        /// The public address the check read back.
        exit_ip: String,
        /// The country the check read back.
        exit_country: String,
    },
    /// Connected a moment ago and now re-checking — the WireGuard interface is up but the public-address probe
    /// did not answer this time. Not connected, because the exit has not been seen from the other side.
    Reconnecting {
        /// The `user@address` that is re-checking.
        gateway: String,
        /// The country it was on.
        country: String,
        /// Residential or hosting, as requested.
        ip_type: IpType,
        /// Why the check is running again.
        reason: String,
    },
    /// The gateway said it could not do what it was asked, in its own words.
    Error {
        /// The `user@address` that refused.
        gateway: String,
        /// What it said when it refused.
        detail: String,
    },
}

impl GatewayState {
    /// Whether the pill may light on this state: true in exactly one variant, and only there. A process that is
    /// running but whose exit has not been verified from the public internet is not connected, and no other
    /// variant claims it.
    pub fn is_connected_verified(&self) -> bool {
        matches!(self, GatewayState::ConnectedVerified { .. })
    }

    /// The gateway in one line a person reads: the state's own words plus whatever it names — the exit address
    /// and country when verified, the reason otherwise. This is the note's vocabulary; nothing here is a secret,
    /// because `detail` is ssh's or the gateway's last line and carries no credential.
    pub fn summary_line(&self) -> String {
        match self {
            GatewayState::Off => "gateway off".to_owned(),
            GatewayState::GatewayUnreachable { gateway, detail } => {
                format!("gateway {gateway} unreachable: {detail}")
            },
            GatewayState::LoginRequired { gateway, auth_url, detail } => match auth_url {
                Some(url) => format!("gateway {gateway} needs approval: {url} ({detail})"),
                None => format!("gateway {gateway} needs approval: {detail}"),
            },
            GatewayState::Connecting { gateway, country, ip_type } => {
                format!("gateway {gateway} connecting to {country} ({})", ip_type.as_str())
            },
            GatewayState::ConnectedVerified {
                requested_country,
                ip_type,
                exit_ip,
                exit_country,
                ..
            } => {
                if requested_country.eq_ignore_ascii_case(exit_country) {
                    format!("gateway connected: {exit_ip} ({exit_country}, {})", ip_type.as_str())
                } else {
                    format!(
                        "gateway connected: {exit_ip} ({exit_country}, asked for {requested_country}, {})",
                        ip_type.as_str()
                    )
                }
            },
            GatewayState::Reconnecting { gateway, country, ip_type, reason } => {
                format!("gateway {gateway} re-checking {country} ({}): {reason}", ip_type.as_str())
            },
            GatewayState::Error { gateway, detail } => format!("gateway {gateway}: {detail}"),
        }
    }
}
