/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! LN-C018: the logins the browser keeps, and the two things it does with them - read a Google Password Manager
//! export into the vault, and write one account into the page the person pressed Fill on.
//!
//! The vault is `lucinanet-passwords`' [`InfisicalStore`] over its [`FileBroker`]: the profile's
//! `vault/lucina-passwords.json`, mode `0o600`, written through a sibling temp file. A login imported or saved in
//! one run is offered on its site in the next, which is the whole point of keeping one. A session with nowhere to
//! keep it - incognito, or `LUCINANET_PROFILE_DIR=none` - gets the broker's ephemeral form instead: the same
//! commands work, and the logins go when the process does. A vault file that cannot be read is left exactly as it
//! is and the session keeps its logins in memory, because a browser that cannot read a vault has no business
//! replacing it. The store itself is Infisical-shaped, so pointing it at the `lucina-passwords` project is a
//! different broker under the same calls.
//!
//! # What this module may print
//!
//! Counts, usernames and the site they belong to. A password is in exactly two places - the vault file and the page
//! being filled - so the one string here that can carry one is the fill script, which goes from this module to the
//! engine's script call and is never logged, kept or written. The import report is the crate's own redacted counts
//! and a credential prints `***` for its password, so the plain paths of this module cannot leak by accident.

use std::path::Path;
use std::rc::Rc;

use servo::{JSValue, WebView};

use lucinanet_passwords::{
    Confirmation, Credential, FileBroker, ImportReport, InfisicalStore, detection_script, fill_script, host_of,
    parse_detection,
};
use lucinanet_ui::News;

/// The file under the profile directory that holds the vault. In a directory of its own, so that the one `ls` of a
/// profile shows a thing called `vault` rather than a password file among the caches.
const FILE: &str = "vault/lucina-passwords.json";

/// Where the logins are, and who is told about them. Held by the engine thread, which is the only thread that reads
/// a page's address or runs a script in it; the [`Rc`] is for the look's callback, which outlives the call that
/// asked for it.
pub(crate) struct Vault {
    store: InfisicalStore<FileBroker>,
    news: Rc<dyn Fn(News)>,
}

impl Vault {
    /// The vault of a session whose profile is `dir`. `None` is the session that keeps nothing: the directory is
    /// made with the first login saved rather than at startup, so a browser that never saves one writes no file.
    pub(crate) fn new(news: Rc<dyn Fn(News)>, dir: Option<&Path>) -> Rc<Self> {
        let broker = match dir.map(|dir| dir.join(FILE)) {
            Some(path) => match FileBroker::open(path) {
                Ok(broker) => broker,
                Err(why) => {
                    eprintln!(
                        "lucinanet: passwords: {why}; the file is left alone and this session's logins stay in memory"
                    );
                    FileBroker::ephemeral()
                },
            },
            None => FileBroker::ephemeral(),
        };
        Rc::new(Vault { store: InfisicalStore::new(broker), news })
    }

    /// `--import-passwords <csv>`: read the export, put its rows in the vault, and say what came in. The export is
    /// read here rather than in the crate, which reaches only its own vault file. What is printed is the report's
    /// five counts, so a log of an import names neither an account nor a secret; a file that cannot be read, or a
    /// text that is not a Google export, is said as itself and leaves the vault holding whatever it held.
    pub(crate) fn import(self: &Rc<Self>, path: &Path) {
        let said = match std::fs::read_to_string(path) {
            Err(why) => format!("{} could not be read: {why}", path.display()),
            Ok(csv) => match self.store.import_google_csv(&csv) {
                Ok(report) => said(&report),
                Err(why) => format!("the import stopped: {why:?}"),
            },
        };
        eprintln!("lucinanet: passwords: {said}; {}", self.kept());
        (self.news)(News::Note(said));
    }

    /// Where a login now is, in the one line said when the vault changes: the file it will be read back from, or
    /// the fact that it dies with the process.
    fn kept(&self) -> String {
        match self.store.broker().path() {
            Some(file) => format!("{} keeps them until the next run", file.display()),
            None => "this vault is kept in memory, for this session only".to_string(),
        }
    }

    /// A page finished loading: ask it whether it is a login form, and when it is and the vault knows the site,
    /// tell the window whose accounts are there. The ask reads the page and does nothing else - the crate's
    /// detection script writes no value and sends no form - and an answer that is not a report is a page that
    /// overrode `JSON`, which is a page the browser offers nothing to.
    pub(crate) fn detected(self: &Rc<Self>, webview: &WebView, url: String) {
        // A vault holding nothing has nothing to offer on any page, so no script is run to find out: the look is
        // for the sessions that have a login saved anywhere, from whatever run saved it.
        if self.store.is_empty() {
            return;
        }
        let vault = self.clone();
        let script = detection_script();
        webview.evaluate_javascript(&script, move |answer| {
            let Ok(JSValue::String(text)) = answer else {
                eprintln!("lucinanet: passwords: the page did not answer the look");
                return;
            };
            let Some(form) = parse_detection(&text) else { return };
            if !form.password_form || !form.account_field || !form.secure_origin {
                return;
            }
            // A field asking for a new password is a person replacing a secret, not the browser offering an old
            // one, which is what `credential_type` says.
            if form.credential_type == "new-password" {
                return;
            }
            vault.offered(&url);
        });
    }

    /// The accounts this page's site has, as usernames: what puts the row's Fill pill up, and the only form in
    /// which an account leaves the vault on its way to a screen.
    fn offered(&self, url: &str) {
        let names: Vec<String> = self.store.lookup_for_origin(url).into_iter().map(|c| c.username).collect();
        if names.is_empty() {
            return;
        }
        // The host the match was made on, not the whole address: a query string is a person's business, and the
        // site is the fact that says why a pill appeared.
        let site = host_of(url).unwrap_or_else(|| url.to_owned());
        eprintln!("lucinanet: passwords: {} account(s) for {site}", names.len());
        (self.news)(News::PasswordMatch { url: url.to_owned(), usernames: names });
    }

    /// The Fill pill: this account, into this page. The press is the consent the crate asks for ([`Confirmation`]),
    /// so nobody is asked twice, and what the crate returns fills the fields without ever submitting the form. An
    /// account the vault does not hold for this site says so and runs nothing - which is the one way a pill can
    /// outlive the account it was put up for.
    pub(crate) fn fill(&self, webview: &WebView, url: &str, username: &str) {
        let Some(cred) = self.lookup(url, username) else {
            eprintln!("lucinanet: passwords: the vault has no {username} for {url}");
            (self.news)(News::Note(format!("The vault has no {username} for this site")));
            return;
        };
        let script = fill_script(&cred, Confirmation::user_confirmed());
        let url = url.to_owned();
        let username = username.to_owned();
        let note = format!("Filled {username}");
        webview.evaluate_javascript(&script, move |answer| match answer {
            // What the script reports is `filled`, a reason and `submitted: false` - never the value it typed.
            Ok(JSValue::String(outcome)) => eprintln!("lucinanet: passwords: {username} on {url}: {outcome}"),
            other => eprintln!("lucinanet: passwords: the page did not take the fill: {other:?}"),
        });
        (self.news)(News::Note(note));
    }

    fn lookup(&self, url: &str, username: &str) -> Option<Credential> {
        self.store.lookup_for_origin(url).into_iter().find(|c| c.username == username)
    }
}

/// The one line an import is worth: the report's counts, in the order the report lists them. No row of the file is
/// quoted back, since a row of it is an account.
fn said(report: &ImportReport) -> String {
    format!(
        "{} rows read: {} in, {} updated, {} already there, {} not usable",
        report.total_rows, report.imported, report.updated, report.skipped_duplicates, report.skipped_invalid
    )
}
