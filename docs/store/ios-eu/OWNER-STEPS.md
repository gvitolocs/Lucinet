# The owner's steps, in order

Only what the owner himself must do: things that need his company, his signature, his accounts, or his
decision. Preparing, measuring and building are not on this list — the code lanes and the measurement work
items carry those.

Durations are our estimates, not Apple's: no Apple page quoted here states a processing time. Dates marked
read 2026-12-05 are what the page said the day this was written.

## 0. Before anything else: two decisions (5 minutes each)

| # | Decision | What it unblocks |
|---|---|---|
| 0a | Confirm the company is "established" in the European Union in the DMA sense — Article 1(2) of Regulation (EU) 2022/1925 — and that he personally holds the authority to bind it. | Everything. If the answer is no, the EU addendum cannot be signed and this branch closes. |
| 0b | Name the two public URLs: the vulnerability-disclosure page and the security-updates (CVE) page, on a domain the company controls. | Step 3. Apple asks for the URLs inside the request, so they must already work. |

Source: the addendum gates who may ask — "You must be 'established' in the European Union"
([web_browser_engine.pdf](https://developer.apple.com/contact/request/download/web_browser_engine.pdf),
LYL232, dated 2025-12-17, read 2026-12-05) — and the EU page asks for both URLs as requirements
([EU page](https://developer.apple.com/support/alternative-browser-engines/)).

## 1. An Apple developer account for the company (estimate: 2-6 weeks, most of it not his time)

- **Where:** [developer.apple.com/programs/enroll](https://developer.apple.com/programs/enroll/) →
  Start your enrollment, enrolling the **organization**, not himself
  ([Enroll](https://developer.apple.com/programs/enroll/), read 2026-12-05).
- **What he needs in hand:**
  - an Apple Account with two-factor authentication on, under his own legal first and last name — Apple says
    an alias or a company name in those fields "will cause a delay in the approval of your enrollment";
  - a **D-U-N-S Number** for the company: "Your organization (excluding government entities) must have a
    D-U-N-S Number", nine digits, "assigned by Dun & Bradstreet"
    ([D-U-N-S support](https://developer.apple.com/support/D-U-N-S/)) — check first whether it already has one;
  - the company's **legal entity name and status**: "We do not accept DBAs, fictitious business names, trade
    names, or branches";
  - proof he is the Account Holder with authority: "must have the legal authority to bind your organization
    to legal agreements";
  - a **work email on the company's own domain**, and a **publicly reachable company website** on that
    domain — a social-media page or a parked domain "won't be accepted";
  - payment: "The Apple Developer Program is 99 USD per membership year."
- **Time:** a D-U-N-S request that starts from nothing is the long part (estimate: weeks). Apple's own
  verification of the entity is usually shorter (estimate: days).
- **Blanks to fill at signing, from `[OWNER: …]`:** company legal name, country of establishment, company
  registration number, D-U-N-S number, the website, the support and security email addresses.

## 2. Make the two security pages public (estimate: half a day once the text is agreed)

- **Where:** the company domain, at the URLs decided in 0b. No Apple page involved.
- **In hand:** the review of `docs/store/ios-eu/VULNERABILITY-DISCLOSURE-POLICY.md` — its contact address,
  the date, and whether we promise an encrypted channel we can actually run — and
  `docs/store/ios-eu/SECURITY-UPDATES.md`, whose table is empty and must say so.
- **Gate:** the VDP must "include contact information for reporting of security vulnerabilities and issues to
  you by third parties (which may include Apple), what information to provide in a report, and when to expect
  status updates" ([EU page](https://developer.apple.com/support/alternative-browser-engines/)). Both pages
  must load without a sign-in, from anywhere.

## 3. Submit the Web Browser Engine Entitlement request (estimate: 1 hour to write, then Apple's clock)

- **Where:** [developer.apple.com/contact/request/web-browser-engine/](https://developer.apple.com/contact/request/web-browser-engine/)
  — Apple's instruction is to "review the requirements below, then submit your request"
  ([EU page](https://developer.apple.com/support/alternative-browser-engines/)). The form is behind a
  sign-in; its exact labels were not read for this pack, so fill
  `docs/store/ios-eu/REQUEST-FORM-ANSWERS.md` against the screen in front of him.
- **In hand:** the team id from step 1; the app name and bundle id of the EU app; both URLs from step 2;
  the test-suite position (90% WPT, 80% Test262, with and without JIT) as it truly stands — see
  `docs/store/ios-eu/REQUIREMENTS.md`, several rows of which are not yet measured; and the TestFlight question
  in the free-text box.
- **Do not** promise a number we have not measured. If a bar is unmet, say what we measure, how, and when.

## 4. Sign the EU addendum (estimate: same sitting as step 3)

- **Where:** Apple sends it with the request. Read it before signing:
  [Web Browser Engine Entitlement Addendum for Apps in the EU](https://developer.apple.com/contact/request/download/web_browser_engine.pdf)
  (LYL232, 2025-12-17).
- **What he is agreeing to, in one line each:** distribution only in the EU (§2.2); the profile is tied to the
  one app he named (§2.5) and to registered test devices (§2.6(b)); Apple may "modify, remove, or reissue" the
  APIs at our cost (§5.1); if we drop the engine we must ship an update removing it (§5.4); Apple may "block
  updates of, hide, or remove" the app if we fall out of compliance (§2.9). All section numbers as quoted in
  `docs/store/IOS-ENGINE-PLAN.md`.
- **In hand:** the company's legal details from step 1.

## 5. Request the default-browser entitlement (estimate: 1 hour; separate form, separate clock)

- **Where:** the "Default browser entitlement request form" at
  [developer.apple.com/contact/request/default-browser-entitlement/](https://developer.apple.com/contact/request/default-browser-entitlement/)
  ([Preparing your app to be the default web browser](https://developer.apple.com/documentation/xcode/preparing-your-app-to-be-the-default-browser),
  read 2026-12-05). The same form is where the app-installation entitlement can be asked for.
- **Why he must ask at all:** the host entitlement requires it — the app must "Have the default web browser
  entitlement" ([EU page](https://developer.apple.com/support/alternative-browser-engines/)). It is a separate
  request from step 3.
- **In hand, and this is the part that costs features:** the app may not declare the keys Apple forbids for
  browsers — photo-library **read**, always-on location, HomeKit, health share/update, background Bluetooth
  (same default-browser page). Our plist declares none of them today; the list and the proof are in
  `docs/store/ios-eu/REQUIREMENTS.md`. He also needs to decide, per his 2026-12-05 call, that we do take this
  entitlement.

## 6. Register the test devices (estimate: 30 minutes, then per device)

- **Where:** Certificates, Identifiers & Profiles on the developer account
  ([developer.apple.com/account/ios/certificate/](https://developer.apple.com/account/ios/certificate/));
  App IDs for the EU app and its three extensions, then the devices.
- **Why now:** Apple first issues the profile "solely for testing and development purposes" (§2.8) and
  licenses it "on Authorized Test Units; Registered Devices" (§2.6(b)) — sections as quoted in
  `docs/store/IOS-ENGINE-PLAN.md`. That is device registration, not a public TestFlight link, and the
  TestFlight question goes to Apple in step 3 rather than being assumed.
- **In hand:** each tester's device UDID, and the decision of who the EU testers are.

## 7. App Store Connect: the EU-only listing (estimate: 1-2 hours, after the build exists)

- **Where:** [appstoreconnect.apple.com](https://appstoreconnect.apple.com/) → My Apps → New App, then
  Pricing and Availability.
- **The setting that matters:** availability is a property of the app record, chosen as "All Countries or
  Regions, Specific Countries or Regions"
  ([manage availability](https://developer.apple.com/help/app-store-connect/manage-your-apps-availability/manage-availability-for-your-app-on-the-app-store/),
  read 2026-12-05). Pick **Specific Countries or Regions** and tick the EU member states only — the engine app
  must "Be distributed solely on iOS and/or iPadOS in the European Union"
  ([EU page](https://developer.apple.com/support/alternative-browser-engines/)).
- **In hand:** the new bundle id for the EU app (the existing app keeps `com.lucina.lucinanet`,
  `ios/LucinaNet/project.yml:34`), the app name, the privacy manifest answers, the support URL, and the
  export-compliance answer.
- **His own check before he ticks anything:** the availability list must match the EU as Apple counts it for
  the addendum, and the rest-of-world app must stay a separate record on WebKit. One record cannot carry both.

## 8. Once the entitlements arrive (estimate: 30 minutes, recurring)

- Add the granted profile to the EU app and its three extensions in Xcode, and keep it out of the
  rest-of-world app — a non-browser app that adds browser entitlements is refused: "App Store Connect won't
  accept your app"
  ([creating-browser-extensions-in-xcode](https://developer.apple.com/documentation/BrowserEngineKit/creating-browser-extensions-in-xcode)).
- Tell the lanes the profile is in hand; the engine work stops being conditional.
- Re-check every year at renewal that the two published URLs still work, still carry the current contact
  address, and still match what we told Apple.

## The order, and what blocks what

```
0 decisions ─→ 1 organisation account ─→ 2 pages public ─→ 3 entitlement request ─→ 4 sign addendum
                                        └→ 5 default-browser request  (can run beside 3)
                                        └→ 6 test devices            (needs 1, useful before 3 is answered)
                                                        7 EU listing  ─→ 8 profiles applied  (needs 3+4+5 granted)
```

Step 2 blocks step 3. Step 3 blocks nothing else, so it goes in early, with honest numbers and the TestFlight
question in the free text.

## Blanks this pack leaves to the owner

`[OWNER: company legal name]`, `[OWNER: country of establishment]`, `[OWNER: company registration number]`,
`[OWNER: D-U-N-S number]`, `[OWNER: Apple Developer team id]`, `[OWNER: security contact address]`,
`[OWNER: public URL of this page]` (VDP), `[OWNER: public URL of the CVE page]`,
`[OWNER: OpenPGP key URL or fingerprint]` if we promise encryption, `[OWNER: EU app bundle id]`,
`[OWNER: app name in the store]`, `[OWNER: date of publication]`.

The plan records none of the company's legal details, and this pack does not guess them
(`docs/store/IOS-ENGINE-PLAN.md`, Q1 decision, CO-R264).
