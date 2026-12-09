# lucinanet-blocklist: porting record

A matcher for the network-filter subset of the Adblock-style syntax, the cosmetic half that hides elements with CSS and the
noop resources a redirect answers with. No list is bundled, fetched or named in tests; every test rule is hand-written and
generic. One ruleset is shipped in the binary ([`Engine::builtin`]) and its text is in this repository, written from host
names; nothing in `builtin` was copied either.

| Source | Licence | Decision | What was taken |
| --- | --- | --- | --- |
| Adblock Plus filter cheatsheet (adblockplus.org/filter-cheatsheet) | documentation | reference | Syntax facts only: `||`, `|`, `^`, `*`, `@@`, option names. |
| uBlock Origin static filter syntax wiki (github.com/gorhill/uBlock/wiki/Static-filter-syntax) | documentation | reference | Syntax facts only: option names and aliases, which options exist, the documented precedence of `important`, `redirect`, `@@`. |
| uBlock Origin Lite / MV3 `declarativeNetRequest` documentation | documentation | reference | The resource-type vocabulary a rule applies to (`main_frame`, `sub_frame`, `popup`, …) and the fact that a rule set has exactly one answer per request. |
| uBlock Origin, uBlock Origin Lite (code) | GPLv3 / MIT-as-noted-per-file, engine is GPLv3 | reject | Nothing read, nothing copied. The behaviour implemented here is the behaviour the syntax documents describe, written from those descriptions. |
| EasyList, EasyPrivacy, Peter Lowe's and any other filter list (list text) | GPL/CC-BY-SA family | reject | Nothing. `builtin` names hosts and says what a host is for; no list line was opened, downloaded or diffed against it. |
| Brave adblock-rust | MPL-2.0 | reference (not read) | Only the idea, given in the spec, of indexing by token. The index here is written from that description. |
| Chromium url_pattern_index, indexed_ruleset | BSD-3-Clause | reference (not read) | Same idea. No table or formula ported, so no NOTICE. |
| Firefox Tracking Protection (built-in zero-network ruleset) | MPL-2.0 | reference (not read) | The *shape* only, which the spec named: a browser that ships a ruleset in its own binary and applies it on a first run with nothing fetched. No Firefox list, no code, no shipped table was read or reproduced. |
| The 43-byte transparent GIF and a small transparent PNG (any "1x1.gif" on the web) | — | reject as files | The payloads in `redirects` are written here: the header, the one-colour table, the LZW block and the trailer are laid out byte by byte in the source and decoded back in a test, so the bytes are this crate's own. |

The pinned Firefox and Chromium sources were not read for this crate: the spec names the syntax documents as the only input.

## Choices and deviations from the spec

### Parsing and types

- `domain::host_of` returns the host as written (a `&str` cannot be lower-cased in place, and the signature forbids allocating). `Engine::check` lower-cases the URL itself before it asks. Scheme matching is case-insensitive.
- `/regex/` is recognised as a pattern that starts and ends with `/` (also with trailing options): unsupported, as ABP treats any such text as a regular expression.
- Options after the last `$`: an empty option list counts as none.
- A negated-only type list (`$~script`) means "every type except Document and script".
- `$domain=`: exclusion wins; with no page host (`source_host` None) an include list never matches and an exclude-only list does.
- Page exemption: an `@@` filter with the `document` type is also tried against `https://<source_host>/`; when its pattern matches (and its `domain=` allows), every request from that page is an exception (type and party options of that filter are not applied to those requests). `important` blocks still win.
- Index: each filter is stored under its rarest key (document frequency over the loaded list). Keys are token runs of at least 3 of `[a-z0-9%]` whose pattern neighbours fix the run boundary (separator, non-token literal, `|` or `||` start, `|` end), plus, for `||` filters, the first label (any length) looked up at every label start of the request host. This also covers the "host suffixes" item of the spec. Filters without a key go in the always-candidate list.
- Matching: segments between `*` are matched leftmost; linear per segment, no backtracking. `^` also matches the end of the URL.
- Invalid lines (reported in `invalid`): empty filter, anchors only, empty or conflicting `domain=` / party / redirect options.
- `ResourceType::Popup` is new: the syntax names the option `$popup` and `declarativeNetRequest` names the resource type `popup`, and a popunder asks for exactly that, so it could not be folded into `Other`. `$all` selects every type including `document`; `$main_frame` and `$sub_frame` are accepted as aliases of `document` and `subdocument`.

### Supported options

`$badfilter`, `$all`, `$empty`, `$redirect=<name>`, `$redirect-rule=<name>`, `$strict1p`, `$strict3p`, `$popup`, `$important`,
`$match-case`, `$doc`/`$document`, `$subdocument`/`$frame`/`$sub_frame`, `$script`, `$image`, `$stylesheet`/`$css`, `$font`,
`$media`, `$xmlhttprequest`/`$xhr`, `$ping`, `$websocket`, `$object`, `$other`, `$1p`/`$3p` with their negations and long
spellings, and `$domain=`.

Still not supported, reported as unsupported: regular expressions, `$removeparam`, `$csp`, `$denyallow`, `$header`, `$to`,
`$from`, `$method`, `$permissions`, `$replace`, `$name`, `$frame-ancestors` —
every option outside the list above. An option this matcher does not know is never read as "no restriction": a line with an
unknown option is dropped whole rather than applied without the option that qualified it.

### What `$badfilter` cancels

The syntax says a `$badfilter` line "disables other filters that have the same pattern". This is read literally: the
comparison is against the pattern part of a filter (no `@@`, no options), so the options cannot save a rule, and the kind
has to match — `||x^$badfilter` cancels block rules whose pattern is `||x^`, `@@||x^$badfilter` cancels the exceptions. The
pass runs after the file is read, so order in the list is irrelevant, which is what a list that ships a rule and its fix in
one file needs. A `$badfilter` line is not itself a rule and never matches a request. Cancelled rules leave no entry, so the
numbers in a verdict follow the order of the rules that survived.

### Redirects

- `$redirect=<name>` wins over a matching `@@` (uBlock Origin calls this a filter that "overrides the exception rules"); `$redirect-rule=<name>` is the same answer that steps aside for it. `$empty` is `$redirect=empty`.
- `Engine::decide` orders the classes `important` → `redirect` → exception → `block`/`redirect-rule`, so where a stub is written for a script an exception also covers, the stub is the answer, and file order never decides it. `Engine::check` keeps its older, simpler shape for callers that only need "filtered or not" (`$redirect` counts as the block it replaces).
- Deviation, in the safe direction: a redirect whose resource name this crate does not have becomes a **block**, not a pass-through. uBlock Origin drops such a rule. Here the list still asked for no network request, and answering that half is safe, whereas answering with the request itself is what the list asked to prevent. A `$redirect` with an empty or negated value is reported `invalid` rather than guessed at.
- Payloads are compile-time constants from `redirects`: an empty script, an empty stylesheet, an empty body, an empty document, `{}`, a real 1x1 GIF and a real 2x2 transparent PNG, plus the alias spellings a list uses (`noop.js`, `no-op.txt`, `noophtml`, `2x2-transparent.png`). `lookup(name, fallback_kind)` answers `""` and `*` with the stub that fits the request type. Nothing is read from disk to serve a redirect.

### Cosmetics

- `##`, `#@#`, and a domain list before them are parsed here; `#?#`, `#$#`, `#%#`, `$$` and `##^` HTML filters are counted in `cosmetic_skipped` and dropped. The marker is cut at its first occurrence, which is what makes `###banner` an id selector and not a domain list.
- A selector is refused, not silently ignored, when it uses an operator no CSS engine reads. `PROCEDURAL` holds stems (`:has`, `:if`, `:remove`, …) rather than exact names, because the operator set grows and an invented one should land on the refusing side. Same for `{`, `}`, `;`, `<`, `@`, `\`, a control character, unbalanced parens or brackets, and a selector with no alnum in it: the answer is a rule that cannot escape its own declaration.
- `#@#` removes a selector from the sheet for the hosts its domain list covers, whichever order the two lines were written in.
- The answer is bounded twice: `SELECTORS_MAX` rules stored, `CSS_BYTES_MAX` bytes per host, and the byte cap stops between rules so every declaration it wrote is complete.

### The built-in ruleset

- `Engine::builtin()` parses the two `const` strings in `builtin.rs` once per process behind a `OnceLock`. `Engine` is `Sync` for that reason: the candidate counter is an `AtomicUsize` rather than a `Cell`, which costs nothing and keeps `forbid(unsafe_code)` true.
- The rules are host names and one fact about each host (ad endpoint, beacon, popunder network, ad-loader script path). That is the whole of the input; no list file was consulted, so there is no licence question to answer.
- The ad-loader paths (`adsbygoogle.js`, `gpt.js`, `ima3.js`, and the equivalents on the other networks) get `$redirect=noopjs` rather than a cancel, because the loader's own failure branch is what paints the rest of the article: a cancel breaks a page, a stub serves an empty script.
- Popunder hosts also get `$document,popup,important`, so an `@@` exception added for a page cannot reopen a window the reader never asked for.
- Deviation from a real list: the set is deliberately small and every entry is one the crate's own tests name. It is a starting position for a fresh profile, not a substitute for a list the person chooses, and it is loaded under theirs rather than instead of it.

## Zero network

Nothing in this crate performs I/O — not at build time, not in `builtin`, not in a test. There is no file read, no socket, no
resolver call and no HTTP client dependency; `builtin.rs` is text in the binary and `redirects.rs` is bytes in the binary.
The whole-workspace claim is proved by `tests/zero-network/run.sh` against the real start of the shipped binary, and a
default-on `privacy.content_blocking` cannot weaken it for exactly this reason: the ruleset a first run applies arrives
with the executable.

## Existing tests that changed here

- `parse::redirect_and_removeparam_unsupported` → `removeparam_and_csp_stay_unsupported`, because `$redirect` is implemented: it must no longer be reported unsupported. The names that stay unsupported are asserted there.
- `parse::unknown_option_is_unsupported_not_blocking_everything` keeps its point and changes its examples: `$popup` and `$all` are now understood, so `$denyallow` and `$specify-header` stand in. The assertion that a line with an unknown option cannot block everything is unchanged.
- `parse::cosmetic_filters_are_counted_not_errors` still counts every cosmetic-family line, and now the `##`/`#@#` ones are additionally live in `Engine::cosmetic_css`, which the new tests in `cosmetic.rs` and `lib.rs` check.
- Every other pre-existing test in this crate is untouched and passing.
