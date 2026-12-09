# Security updates: which CVE is fixed in which version

This is the template of our public security-updates page. It lists, one row per fixed vulnerability, which
version of LucinaEngine fixed it and which app version carried that engine.

Apple requires it for the Web Browser Engine Entitlement: a URL to "a publicly available webpage (or pages)
that provides information on which reported vulnerabilities have been resolved in specific versions of the
browser engine and associated app version if different"
([EU page](https://developer.apple.com/support/alternative-browser-engines/), read 2026-12-05).

**Status: template, not published.** It becomes the live page at `[OWNER: public URL of this page]`. Until
that URL works, no row below is a claim to anyone.

## How to read this page

Find the version you are running, then look for the newest row whose "Fixed in engine" is at or before it. A
CVE named in a row that your version does not reach is a CVE your build still has.

| What you run | Where the version is |
|---|---|
| LucinaNet EU (iPhone, iPad, EU) | The version on the app's App Store page, and its build number. |
| LucinaNet (iPhone, rest of the world) | Same, on that app's page. |
| LucinaNet on the desktop | `lucinanet --version`. A build whose version line says `harness build` is a test build, not a product. |

A page says nothing is fixed here until the row is added. **As of `[OWNER: date]` no vulnerability in
LucinaEngine has been publicly reported as exploited or fixed.** That sentence is part of the page: absence
is stated, not guessed.

## The table

| Published | CVE | What it is, in one line | Component | Severity | Fixed in engine | Fixed in app | Note |
|---|---|---|---|---|---|---|---|
| | | | | | | | |

The table stays in this file until the page is published; the first real row is added by the procedure
below.

## What each column holds

| Column | What goes in it | Where the value comes from |
|---|---|---|
| Published | The date this row became public. Not the date we were told, and not the date the fix was written. | The VDP clocks, `docs/store/ios-eu/VULNERABILITY-DISCLOSURE-POLICY.md`. |
| CVE | The CVE-ID, as a link to `https://www.cve.org/CVERecord?id=<id>`. Before an ID is assigned, the row says `reserved` and names who reserved it. | The reporter, us, or a CNA. |
| What it is | One line a user understands: what a page could do that it should not. No primitive, no offset, no recipe. | The triage note. |
| Component | One of: DOM, CSS, layout, painting, rasterizer, fonts, images, media, JavaScript, network, storage, permissions, extensions, IPC, app. | The code that changed. |
| Severity | Low / Moderate / High / Critical, plus whether it is exploited in the wild (yes / no / unknown). | Our triage; the reporter's view is recorded in Note if it differs. |
| Fixed in engine | The LucinaEngine version, and the commit that fixed it. | The release that carried the fix. |
| Fixed in app | One cell per product: `EU <version> (<build>)`, `world <version> (<build>)`, `desktop <version>`. Blank means that product never had it, and Note says so. | The App Store build we submitted, and the desktop release. |
| Note | Reporter credit (with their agreement), a correction, an "upstream fixed it first", a "not reproducible", the Web API removed if Apple asked for it. | The report and the decision. |

## How a row is added

1. A report arrives and we acknowledge it, within 3 working days.
2. Triage decides it is ours, sets a severity, and finds the earliest version affected.
3. The fix lands, with a test that fails without it. Exploited-in-the-wild work goes before features.
4. The fix is in a build we have actually released, or a release is cut now. **The row is written against a
   released version**, never against a commit on a branch nobody can download.
5. The row is added to this file, in date order, oldest first, and the file is published at the URL above.
   The release notes for that app version link to the row.
6. The reporter is told the row is live, and by what name it credits them.

Rules about the table itself:

- A row is never deleted. A row that was wrong is corrected in place and says it was corrected, with the date.
- A CVE that turns out not to be ours keeps its row, with `not ours` in Note and a link to who owns it.
- If a fix is planned but unreleased, that is not a row. It is a sentence in the release notes, because a
  user must never read "coming" as "safe".
- If a Web API is disabled instead of fixed — Apple asks an engine author to "remove support for such a Web
  API if it is identified to present a vulnerability" (EU page) — the row says the API is off and from which
  version.

## Format example

The row below is an example of the format. It is not a record and no such CVE exists.

| Published | CVE | What it is | Component | Severity | Fixed in engine | Fixed in app | Note |
|---|---|---|---|---|---|---|---|
| 2026-01-01 | CVE-2026-000000 | A page could read another site's storage | storage | High, not exploited | 0.2.0 (abcdef1) | EU 0.2.0 (7); desktop 0.2.0 | Example row; world app unaffected (WebKit) |

* * *

## Not part of the published page: what must exist before this page can work

Written for ourselves. Each item is a gap, not a claim.

1. **There is no released engine version to key rows on.** Every workspace crate is still `0.1.0`
   (`crates/lucinanet-servo/Cargo.toml:3`, `crates/lucinanet-ui/Cargo.toml:3`,
   `crates/lucinanet-ios/Cargo.toml:3`), the iOS app is `MARKETING_VERSION: "0.1.0"` with
   `CURRENT_PROJECT_VERSION: "1"` (`ios/LucinaNet/project.yml:31-32`), and the only git tags are three
   `archive/*` proof tags — no release tag (`git tag -n1`, read 2026-12-05). Work item (code): a version
   scheme that names the engine, a bump at each release, and a tag per release.
2. **The engine version is not recorded in the iOS build today.** Nothing in the app reports which engine it
   carries, because the app runs WebKit (`ios/LucinaNet/Sources/BrowserTab.swift:17`) and the Rust half is
   the stores (`crates/lucinanet-ios/src/lib.rs:6-8`). Work item (code): for the EU build, put the engine
   version where the user and we can read it — the version line already exists for desktop
   (`crates/lucinanet-ui/src/lib.rs:1216`).
3. **Where the page is hosted is undecided.** The repository records no domain of ours for docs: a search of
   `docs/`, `crates/`, `ios/` and `README.md` for our own `https://…lucina…` URL finds only a searchfox
   link (`crates/lucinanet-ui/src/shot.rs:447`). Owner: pick the URL and put both this page and the VDP there.
4. **Who writes the row, and when, is not staffed.** There is no incident runbook, no severity scheme and no
   release-on-demand procedure in the tree — the nearest thing is the desktop release checklist, whose own
   gate is documented as "not yet enforceable, only documented" (`tools/release/README.md:24-27`). Work item:
   add the security-release path to that checklist, including an app-store emergency submission.
5. **Nothing is measured against this page.** Whether a row appears within 30 days of an exploited report is
   checkable only once rows exist. Measurement, later: the published date versus the VDP clocks, per row.
