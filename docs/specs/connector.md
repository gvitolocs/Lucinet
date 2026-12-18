# Spec: the connector — connections, names, TLS sessions, preconnect (Servo fork `components/net`)

Servo fork branch `connector-storm` (patches 0058-0060 in `patches/servo`). Pure rules: `components/net_policy` in the fork
(crate `lucinanet-net-policy`, Verus-checked, `verify.sh`, `mutants.sh`). Measured against: LucinaNet navigation timing,
2026-11-11 (vertical-integration plan, lever C).

## Why

bbc.com opened 138 connections to 9 hosts (84 to one host), github.com 112 to 5, YouTube 17-91, although all speak HTTP/2.
Cause, read from hyper-util 0.1.21 (`client/legacy/client.rs`, `pool.rs`): the legacy client in `Ver::Auto` takes the HTTP/2
"connecting lock" only *after* a connect has finished and ALPN said `h2`. Every request that finds no idle connection starts
its own TCP+TLS connect; all but one are thrown away at `alpn_h2` ("Another connection has already upgraded").
`pool_max_idle_per_host(6)` only caps idle connections. Names went to `getaddrinfo` every time, with no cache and no sharing
between simultaneous lookups; `rel=preconnect` and `rel=dns-prefetch` were parsed and ignored.

## Upstream check (before writing anything)

Servo `main` (our pin is a depth-1 clone: no history locally; web search 2026-11-11 and a read of `components/net/connector.rs`):
no DNS cache, no per-origin connect single-flight, no preconnect or dns-prefetch handling, rustls' default session store
(256). The only related upstream work found is `rel=prefetch` (servo/servo#33345). Nothing to adopt. The patch touches
`connector.rs`, adds files, keeps the MPL-2.0 header.

## Constants, read from the originals (not memory)

Files fetched raw on 2026-11-11 into the build host `~/scratch/lucinanet/connector/upstream/`.
Chromium revision `c75b41dc339e027c017f7f2944817f58520015ea` (chromium/chromium main, 2026-11-11T13:49Z).
Firefox revision `5836a062726f715fda621338a17b51aff30d0a8c` (mozilla/gecko-dev master, 2025-07-08: the mirror is months behind
mozilla-central, so re-read searchfox before relying on a number that matters). Pins: `docs/upstreams.toml`.

| Constant | Source file (line) | Revision | Value there | Our value | Verdict |
| --- | --- | --- | --- | --- | --- |
| DNS positive lifetime, system resolver | Chromium `net/dns/host_resolver_manager_job.cc:56` `kCacheEntryTTLSeconds` | c75b41dc | 60 s | 60 s (`POSITIVE_TTL_MS`) | adopt |
| DNS positive lifetime | Firefox `modules/libpref/init/StaticPrefList.yaml:14165` `network.dnsCacheExpiration` ("in the absence of OS TTLs") | 5836a062 | 60 s | 60 s | adopt |
| DNS failure lifetime | Chromium `host_resolver_manager_job.cc:59` `kNegativeCacheEntryTTLSeconds`; `host_resolver_manager.cc:1289` "Don't cache an error unless it has a positive TTL" | c75b41dc | 0 s (not cached) | 5 s (`NEGATIVE_TTL_MS`) | **ours** |
| DNS failure lifetime | Firefox `netwerk/dns/nsHostResolver.cpp:68` `NEGATIVE_RECORD_LIFETIME` | 5836a062 | 60 s | 5 s | **ours** |
| DNS entries kept | Firefox `StaticPrefList.yaml:14159` `network.dnsCacheEntries` | 5836a062 | 800 | 800 (`MAX_ENTRIES`) | adopt |
| DNS entries kept | Chromium `net/dns/host_cache.cc` (`HostCache(max_entries)`, eviction in `Set()`, line ~1109) | c75b41dc | set by the embedder, no default in the files read | 800 | reference |
| DNS stale use while revalidating | Firefox `network.dnsCacheExpirationGracePeriod` (`StaticPrefList.yaml:14189`) | 5836a062 | 60 s | none | reject for now (follow-up) |
| Connections per origin (HTTP/1.1) | Chromium `net/socket/client_socket_pool_manager.cc` `g_max_sockets_per_group` (normal) | c75b41dc | 6 (WebSocket 255) | 6 (`MAX_PER_ORIGIN`) | adopt |
| Connections per origin | Firefox `modules/libpref/init/all.js:1147` `network.http.max-persistent-connections-per-server`, clamped 1..255 in `nsHttpHandler.cpp:1312` | 5836a062 | 6 | 6 | adopt |
| Connections per proxy / pool | Chromium `client_socket_pool_manager.cc` `g_max_sockets_per_proxy_chain`, `g_socket_soft_cap_per_pool` | c75b41dc | 128, 256 | none (the origin limit only) | reject for now |
| Idle life of a connection nobody used (preconnect) | Chromium `client_socket_pool_manager.cc:208-211` `unused_idle_socket_timeout`, `kPreconnectIntervalSec` | c75b41dc | 60 s | 60 s (`PRECONNECT_IDLE`) | adopt (the first draft said 10 s, from memory: wrong) |
| Idle life of a used connection | Chromium `net/socket/client_socket_pool.cc:43` `g_used_idle_socket_timeout_s` | c75b41dc | 300 s | hyper's pool default (90 s) | reference |
| Preconnects at once | Firefox `all.js:1220` `network.http.speculative-parallel-limit` | 5836a062 | 20 | 1 per origin | adapt |
| HTTP keep-alive | Firefox `all.js:1130` `network.http.keep-alive.timeout` | 5836a062 | 115 s | hyper's pool | reference |
| TLS session cache size | Chromium `net/ssl/ssl_client_session_cache.h:40` `Config::max_entries` (used by `http_network_session.cc:140`) | c75b41dc | 1024 | 1024 (`TLS_SESSIONS_KEPT`; rustls default is 256) | adopt |
| h2 coalescing across hosts | Chromium `net/spdy/spdy_session_pool.cc` (`FindAvailableSession`, `CanPool`); Firefox `nsHttpConnectionMgr` | c75b41dc | exists | none | reject for now (follow-up) |
| One job per origin until the protocol is known | Chromium `net/http/http_stream_factory_job_controller.cc` | c75b41dc | exists | `OriginGate` probe | adapt |

**"Failures kept 5 s" is our own number.** The two originals disagree (Chromium keeps no failure, Firefox keeps it for a
minute), neither exposes a TTL for a failed system lookup, and a page that asks 40 times for a dead name should ask the
system once while a network that comes back is used again within seconds. It is `NEGATIVE_TTL_MS` in one place, with its
reason in the comment.

Corrections made from reading the sources (the first draft used memory): preconnect idle 10 s was 60 s; Firefox's DNS cache
holds 800 entries, not 400/1000; Chromium's per-group constant is `g_max_sockets_per_group`, not `kDefaultMaxSocketsPerGroup`;
Chromium keeps no failed lookups.

## Behaviour

- **One HTTP/2 connection per origin.** `OriginGate` (glue in `origin_gate.rs`): the first request to an origin with no
  connection is the probe; the others wait until its response headers are in and take the pooled connection. An HTTP/1.1
  origin is released at the connect. The rule is one pure function (`next_step`).
- **At most 6 connections per origin**, first come first served. A waiter takes a slot only from the front of its origin's
  queue and only with room (`slots::may_take`); a waiter that is dropped leaves the queue (`position_after_leave`); a slot is
  given back when its stream drops, on success, error or cancel (`slots::released`).
- **Name cache with one lookup per name** (`dns::decide`): absent or expired starts a lookup; while one runs every ask
  attaches to it; fresh answers hit. `getaddrinfo` runs on the blocking pool.
- **TLS resumption.** rustls resumes by default; the store now holds 1024 sessions, is replaceable
  (`create_tls_config_with_sessions`), and `TlsHandshakeInfo::resumed` reports it.
- **Preconnect / dns-prefetch.** `<link rel=preconnect|dns-prefetch href>` (http/https) sends `CoreResourceMsg::Preconnect` /
  `DnsPrefetch`; preconnect opens name, TCP and TLS and keeps the stream 60 s for the first connect to that origin.
  `crossorigin` is not split (Chromium separates sockets by privacy mode; one profile here).

## Proof units

| Unit | What | Command (the build host, from the Servo checkout `/home/user/Projects/.worktrees/LucinaNet-servo/connector-storm`) |
| --- | --- | --- |
| Verus: name cache rules | `net_policy/src/dns.rs`: lifetimes, `is_fresh`, single-flight `decide`, `evict_count` | `verify-gate -- components/net_policy/verify.sh` |
| Verus: slots and queue | `net_policy/src/slots.rs`: limit, front-of-queue, release never below 0, order kept on leave | same script |
| Mutants | every planted bug must be refused (13 refused; 1 equivalent mutant noted in the script) | `verify-gate -- components/net_policy/mutants.sh` |
| Property tests | exhaustive ages, single-flight for 1..1000 askers, FIFO + no leak over 200 seeds | `cargo test -p lucinanet-net-policy` |
| Glue tests | name cache (fake clock, 32 askers, 1 lookup), gate (40 requests, 1 connect; cancel; error), end to end against a counting HTTPS server (1 connection, 1 lookup for 20 requests; h1 2-6; resumption; preconnect; dns-prefetch) | `cargo test -p servo-net --lib -- dns_cache origin_gate` and `cargo test -p servo-net --test main -- connector::` |

## Name lookup is `libc::getaddrinfo` (unsafe, no TTL): the options

`connector.rs::lookup_host` calls `getaddrinfo` through `unsafe`. It returns no TTL, which is why both browsers use a fixed 60 s
for the system path and why the cache here invents a lifetime.

- **(a) Keep `getaddrinfo` behind `dns_cache::Resolver` for now.** Works on every platform we run, honours `/etc/hosts` and
  the system's search domains, no new dependencies. Costs: one `unsafe` block, fixed lifetimes. On Juno the C library is not
  available (Eyra, `LUCINA_LIBC=eyra`): whatever `getaddrinfo` there is must exist or this path fails; today `AI_ADDRCONFIG`
  and the musl 2.5 s retry quirk are already special cases in the doc comment.
- **(b) A Rust resolver that reads real TTLs: `hickory-resolver` 0.25.2** (crate source on the build host: 0.5 MB, plus
  `hickory-proto` 2.5 MB / about 22k lines; licence MIT OR Apache-2.0; needs tokio, `moka`, `rand` 0.9, `resolv-conf`,
  optional rustls/quinn for DoT/DoH/DoQ; it parses `/etc/resolv.conf`, has its own cache that honours TTL and negative
  caching from SOA, and answers `lookup_ip`). Pure Rust, no `unsafe` in our tree, real TTLs. Costs: dependencies and build
  time; it does not read `/etc/hosts` the same way (it has a `Hosts` helper), has no `AI_ADDRCONFIG`; on Juno it would need
  `/etc/resolv.conf` (the DHCP client in `docs` "lucinaos-net-ssh-reload" would have to write it) and UDP sockets from
  the Asterinas stack through tokio, **not yet checked on Juno**.

**Recommendation:** (a) in the browser now (this patch), and put (b) in the Juno **system DNS service** (lever C), where it
belongs anyway: one process with real TTLs, `/etc/hosts` and the DHCP-provided servers, behind the same `Resolver` trait
(`resolve`, `prefetch`); the browser then holds no `unsafe` lookup at all. Before that, check on Juno that tokio UDP and the
Asterinas network stack run `hickory-resolver` (a small test binary), and that the answer set carries a TTL field (add it to
`DnsAnswer`; the policy then takes `min(ttl, 60 s)` as Chromium's DnsTask path does with `kMinimumTTLSeconds`).

## TLS provider: what the browser links

`components/net/Cargo.toml` uses `rustls-graviola`; `aws-lc-sys` and `ring` appear in the Servo checkout's `Cargo.lock`.
`cargo tree --offline -i <crate> -p lucinanet-servo --features desktop,media -e normal,build` (and `--workspace -e all
--target all`), run on the build host 2026-11-11 in the LucinaNet workspace: **`aws-lc-sys`, `aws-lc-rs` and `ring` are not in the
browser's dependency graph**; `rustls-graviola 0.4.0` is, pulled in by `lucinanet-servo` and `servo-net`. The aws-lc entries in
the Servo lock come from `servo-net`'s dev-dependency (`rustls` with `aws-lc-rs`, used only by the net crate's tests) and
other Servo ports.

## Which layer should own each piece in the end (vertical integration, lever C)

`docs/design/juno-vertical-integration.md` (LucinaOS, `15ba51fac`) gives lever C: one OS-wide HTTP, DNS and TLS service
(resolver cache, connection single-flight, TLS resumption, persistent HTTP cache) used by LucinaNet and every app; target:
a warm second page load within 1.2x of Firefox, Wikipedia on Juno at most 1.5x the build host. Each piece sits behind a trait or a
plain `serde` key now, with the in-process implementation as the default.

| Piece | Interface now | Owner at the end | Why |
| --- | --- | --- | --- |
| Name resolution and cache | `dns_cache::Resolver`; `DnsKey`, `DnsAnswer` | **Juno system service** | Every app asks the same names; one cache and real TTLs (option b). Not the kernel: DNS is parsing and policy. |
| TLS session tickets | rustls `ClientSessionStore` behind `create_tls_config_with_sessions` | **Juno system service** (later the TLS client itself) | A ticket helps any app connecting to the same host; tickets are single use, one store hands each out once. |
| Connection gate, limits, h2 sessions, coalescing | `origin_gate::OriginKey`; `net_policy::slots`; `ServoClient::request` is the seam | **Juno system service** for sockets and sessions; **browser** keeps request policy (CORS, cookies, cache rules) | One h2 connection per origin for the whole system; coalescing needs every app's view. |
| Preconnect and dns-prefetch decisions | `CoreResourceMsg::Preconnect` / `DnsPrefetch` | **Browser** (it parses the page) calling the service | Only the page knows its hints; the service executes them. |
| HTTP cache (disk) | `http_cache.rs` / `disk_cache.rs`; pref `network_http_disk_cache` (set by the engine chat A, not here) | **Juno system service**, browser decides freshness and partitioning | Shared images and scripts; keys must carry the top-frame site. Warm loads (Firefox wins 2-8x) cannot improve without it. |
| Zero-copy receive to the page | none yet (hyper reads into `Bytes`) | **Kernel** (mapped socket buffers) with the browser reading the mapping | The one copy that crosses a boundary is kernel to user. Needs a read interface in Asterinas and a body type holding the mapping. |

What the interfaces need from the service: `Resolver` (async `resolve`, `prefetch`, a TTL on the answer); the rustls session
store trait keyed by `ServerName` (each TLS 1.3 ticket handed out once); a connection manager keyed by
`OriginKey { secure, host, port }` returning an h2 stream or an h1 connection with the 6-per-origin queue moved in unchanged
(`slots` is already pure); an HTTP cache `get/put/delete` keyed by URL + vary + top-frame site. The disk-cache pref is the
engine chat's: this patch only states the need.

### Questions for juno-perf-program (not sent yet)

1. Is the network service one process for DNS + TLS tickets + connection manager + HTTP cache, or one per concern? The
   `Resolver` and session-store seams assume they can be split.
2. IPC: what carries a stream from the service to the app (a socket pair, a shared ring, an fd)? `hyper` needs `Read + Write`;
   zero-copy needs a mapped ring and a new body type.
3. Who owns TLS: the service terminates it (apps get plaintext streams) or only holds tickets while apps do TLS? The first
   makes certificate overrides (self-signed test servers, `CertificateErrorOverrideManager`) a service API.
4. Does Asterinas provide `/etc/resolv.conf`, UDP via tokio and monotonic time as hickory expects, and can the DHCP client
   hand DNS servers to the resolver process?
5. Partitioning: should the service key connections and the HTTP cache by top-frame site (private browsing, incognito)?
   Today the public and private browser profiles have separate clients and caches.
6. Power: preconnect keeps a radio and a socket busy for 60 s; should the service apply a budget on battery?

## Next (not in this patch)

1. h2 coalescing across hosts (own pool replacing hyper's for h2). 2. Real TTLs once the resolver is a service. 3. Stale use
for 60 s while revalidating (Firefox grace period). 4. Disk cache on (engine chat A). 5. Zero-copy receive (kernel).
