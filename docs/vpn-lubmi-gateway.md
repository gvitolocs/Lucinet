# LucinaVPN Gateway on lubmipc

The `lucinavpn-gw` binary and the `lucinavpn-netns` systemd unit give the LucinaNet browser a residential
or hosting VPN exit on `lubmipc`, driven over Tailscale SSH by the app's gateway client. This document is
the architecture reference: what the traffic path looks like, why each piece exists, and how to recover
when something goes wrong.

## 1. What it is, in one paragraph

`lucinavpn-gw` runs as root on `lubmipc` (reached by the browser at `lubmi@100.115.40.19` over Tailscale
SSH). It builds a network namespace (`lucinavpn`) attached to the host through a veth pair, puts the
Mysterium VPN client (`mystvpn`) inside that namespace, and wires the host's routing so that traffic from
the LucinaNet browser reaches `mystvpn`'s exit while everything else on the machine is untouched. The
unit `lucinavpn-netns.service` is a systemd oneshot with `RemainAfterExit=yes`: `start` runs `up`, `stop`
runs `down`, and in between the service simply *is* the kernel state that was built.

## 2. End-to-end traffic path

```
Browser (on lubmipc, host network)
  |
  |  policy routing: ip rule pref 5190/5191 from browser UID/source -> table 201
  v
table 201: default via 10.201.0.1 dev veth-ln-a   (the host side of the pair)
  |
  v
veth-ln-a (host, 10.201.0.1/30) <--> veth-ln-b (namespace, 10.201.0.2/30)
  |
  v
lucinavpn netns:  default via 10.201.0.1 dev veth-ln-b
  |
  |  kill-switch inside the namespace: FORWARD DROP by default,
  |  only established traffic and traffic out of the WireGuard interface is allowed
  v
mystvpn (inside the netns) -> Mysterium exit node (residential or hosting)
  |
  v
Internet, as seen from the exit's IP and country
```

The browser never sees a proxy address. Its packets are steered into the namespace by policy routing, and
`mystvpn` inside the namespace is what actually sends them out through the Mysterium WireGuard tunnel.

### Why a network namespace at all

- **Isolation from cmvpn.** The existing `cmvpn` service on this machine lives in its own namespace with
  veth `veth-cm-a/b` and subnet `10.200.0.0/30`. LucinaVPN uses `veth-ln-a/b` and `10.201.0.0/30`. The two
  never share an interface, a rule or a state file; neither binary reads the other's configuration.
- **Kill-switch without touching the host.** All FORWARD policy is applied *inside* the namespace, so a
  misbehaving `mystvpn` cannot leak traffic out of the machine through any interface it does not own.
- **DNS and IPv6 containment** (see section 4) are properties of the namespace: the resolver config that
  matters is the one inside it, and the IPv6 REJECT rule sits on its loopback/WireGuard boundary.

### How `up` names what it looks for

Three details of the built state are easy to get wrong and were, on the live box:

- **The tunnel interface is `mvpn-<digits>`.** `mystvpn` 0.3.2 creates its WireGuard link as
  `mvpn-3617292637`, not `myst*` or `wg*`. The detector therefore reads the *name column* of
  `ip netns exec lucinavpn ip -o link show` and accepts the prefixes `mvpn-`, `myst`, `wg` — matching on a
  substring of the whole line reports the wrong link (and misses the tunnel entirely on 0.3.2). A live
  WireGuard interface reports `state UNKNOWN`, so both `UP` and `UNKNOWN` count as up.
- **Loopback is brought up inside the namespace.** `ip netns add` creates `lo` in state DOWN, and `mystvpn`
  binds its control socket to `127.0.0.1`; without `ip netns exec lucinavpn ip link set lo up` every later
  subcommand that talks to the daemon fails. This is why the detector must not treat an up `lo` as a tunnel.
- **The host needs a FORWARD accept in *both* directions.** `up` adds `-i veth-ln-a -j ACCEPT` *and*
  `-o veth-ln-a -j ACCEPT` on the host. With only the inbound rule, requests reach the namespace and every
  reply coming back is dropped by the host's `-P FORWARD DROP`, which looks exactly like a namespace with no
  internet. `down` removes both rules plus the `nat`/`POSTROUTING` MASQUERADE, because deleting a namespace
  does not undo root-namespace iptables.

## 3. Subcommands and their contract

All output is a single JSON object on stdout. Credentials, tokens and cookies never appear in any output;
`auth-start` returns only an approval URL for the person to open elsewhere.

| Command | Effect | JSON `state` on success |
|---|---|---|
| `up` | Create namespace, veth pair, addresses, host policy routing, kill-switch rules. Idempotent: re-running it on an already-up gateway is a no-op that reports the current state. | `"up"` |
| `down` | Remove exactly what `up` created and nothing else: the two LucinaVPN ip rules, table 201's routes, the host `FORWARD` pair and `nat` MASQUERADE rule, the veth pair (which also deletes the namespace), and the kill-switch rules it added. cmvpn, tailscale0 forwarding and any other FORWARD policy are never touched. | `"down"` |
| `connect --country CC [--ip-type residential\|hosting]` | Inside the namespace, ask `mystvpn` to connect to an exit in that country with that IP type; then verify the public IP by fetching `https://ipinfo.io/json` from inside the namespace and reporting what it actually is. | `"connected_verified"` (or `"connected_unverified"` if the verification fetch failed but the tunnel came up) |
| `disconnect` | Ask `mystvpn` to drop the current exit. The namespace stays up; only the VPN leg goes down. | `"disconnected"` |
| `status` | Read `/run/lucinavpn-gw/state.json` (written by `connect`) and, if a tunnel is claimed, re-verify the public IP live so the answer is not stale. | `"off"`, `"up_no_exit"`, `"connected_verified"` or `"connected_unverified"` |
| `countries [--ip-type t]` | Parse `mystvpn countries` output into a list of `{code, name}`. | — (the whole object is the list) |
| `auth-start` | Start Mysterium's device-authentication flow and return the URL the person must open in a normal browser to approve this gateway as a client. No token is printed. | `"login_required"` with `auth_url` |

### Shared single-exit semantics

There is exactly one `mystvpn` process per namespace, so **one exit at a time for every consumer of the
gateway**. If two browser windows ask for different countries, the second `connect` replaces the first and
the first window's traffic now leaves from the new exit without being told. The JSON response carries a
`shared_exit_note` field that says exactly this, so the UI can surface it instead of pretending each window
has its own tunnel. This is a property of the design, not a bug to fix: two WireGuard tunnels in one small
namespace would fight over which one wins per-packet and neither consumer could be sure where their traffic
went.

## 4. Leak prevention

- **IPv6.** A residential exit that only carries IPv4 must not let the browser's IPv6 traffic go out direct
  and give away the machine's real address. `up` installs an `ip6tables` rule in the namespace that REJECTs
  outbound IPv6 except over the WireGuard interface, so an IPv6 request from the browser fails loudly
  instead of silently leaving the VPN.
- **DNS.** The namespace gets its own `resolv.conf` pointing at a resolver reachable *inside* the namespace,
  so DNS queries are encrypted into the exit rather than going to the LAN's or ISP's resolver and revealing
  what the browser is looking up.
- **Kill-switch default-deny.** Inside the namespace, `FORWARD` defaults to DROP; only traffic that is part
  of an established conversation, or traffic explicitly leaving through the WireGuard interface, is allowed.
  A process in the namespace that tries to open a new connection somewhere other than the exit gets
  nothing, which is also how a compromised or misbehaving `mystvpn` is contained.

## 5. Host policy routing

The host must send *only the browser's* traffic into the namespace and leave everything else — SSH sessions,
tailscale0, cmvpn, system updates — on the normal route. That is what table 201 is for:

- `ip rule pref 5190/5191` match the browser's source (its UID or its loopback-local range) and point at
  table 201.
- Table 201 contains a single default route via `veth-ln-a`.
- Everything not matched by those rules uses the main table exactly as before.

The preferences are deliberately in a narrow band (`5190`–`5201`) that sits between tailscale's own rules
and well above the defaults, so enabling LucinaVPN does not reorder how Tailscale routes its own traffic,
and `down` removes exactly those four rule slots by preference number rather than by matching text — which
is also why a half-broken state is recoverable by hand (see the unit file's ROLLBACK block).

### The Tailscale return route inside the namespace

Requests reach the namespace fine, but replies to a Tailscale client were disappearing until the routing
table inside `lucinavpn` was fixed by hand:

- `mystvpn` 0.3.2 installs *split* CIDR routes that together cover `0.0.0.0/0`, and one of them is
  `96.0.0.0/4` — `96.0.0.0` through `111.255.255.255`. The Tailscale CGNAT range `100.64.0.0/10` falls
  inside that block, so a reply destined for a peer was sent into `mvpn-*` instead of back out
  `veth-ln-b`. The Mysterium peer holds no state for it, and the client just sees its connection stall.
- `up`, and `connect` immediately after `mystvpn connect` returns successfully, therefore run
  `ip netns exec lucinavpn ip route replace 100.64.0.0/10 via 10.201.0.1 dev veth-ln-b`. A `/10` is more
  specific than the `/4`, so the kernel prefers it and the reply walks back
  `veth-ln-b` -> `10.201.0.1` -> `tailscale0`.
- It has to be reapplied after every connect, because `mystvpn` rewrites the namespace table each time it
  brings the tunnel up. Client addresses stay in `100.64.0.0/10`; anything a peer happens to have outside
  it still follows the tunnel like any other exit traffic.

## 6. Startup, recovery and rollback

- **Startup.** `systemctl enable --now lucinavpn-netns` runs `up` once at boot (after Tailscale is up, so
  the SSH path to reach the gateway from other machines exists) and then stays active. `connect`/`status`
  etc. are called on demand over SSH by the browser; they do not restart the unit.
- **Recovery after a crash or power loss.** Namespaces and veth pairs do not survive a reboot, so after one
  the unit simply needs starting again: `systemctl start lucinavpn-netns`. `up` is idempotent, so running it
  over an already-built namespace (e.g. after a partial failure) is safe — every rule insert checks whether
  it is already present before adding it.
- **Rollback.** `systemctl stop lucinavpn-netns` runs `down`, which removes only LucinaVPN's own rules,
  table and interfaces. If the binary itself is missing or broken, the unit file's comment block lists the
  exact manual commands; none of them reference cmvpn's subnet, veth names or tailscale0's forwarding, so a
  botched rollback cannot take down the other service on this machine.

## 7. Authentication flow

Mysterium requires the client device to be approved before it will route traffic through an exit. The flow:

1. `auth-start` runs inside the gateway and returns `{"state":"login_required","auth_url":"https://..."}`.
2. The person opens that URL in a normal browser on any machine and approves this device.
3. Subsequent `connect` calls then succeed; if they fail with an authentication error, `status` reports it
   as such rather than as a network failure, so the UI knows to re-offer the approval step instead of
   retrying the tunnel.

No secret material crosses SSH in either direction: the URL is meant to be opened by a human, and the
approval itself happens between that browser and Mysterium's servers, not on `lubmipc`.
