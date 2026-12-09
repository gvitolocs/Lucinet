/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! One saved login, and the reason it cannot be printed.

use std::fmt;

use crate::REDACTED;
use crate::origin;

/// A login as Google's export holds it: the site, the account, the secret and the two free-text fields
/// a person fills in to remember what it is for.
///
/// `url` is kept in [`crate::normalized_url`] form, so the same site written three ways in an export is
/// one login here. `password` is never trimmed - a password that ends in a space is a password that ends
/// in a space, and a file that quoted it meant that.
///
/// [`Debug`](std::fmt::Debug) and [`Display`](std::fmt::Display) both answer [`REDACTED`] for the
/// password, so a `{:?}` in a log line, an error message or a test failure cannot carry one. The note is
/// shown because it is the user's own text, and because a vault of notes is the thing a person reads to
/// find the entry they mean; a password written into a note is a password written into a note.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Credential {
    /// What the entry is called: "GitHub", a folder name, anything the export had.
    pub name: String,
    /// The login address, absolute. Empty is allowed only on a credential that has never been imported.
    pub url: String,
    pub username: String,
    /// The secret. Written to the vault and to the page, and to nowhere a person can read.
    pub password: String,
    /// Free text from the `note` column.
    pub note: String,
}

impl Default for Credential {
    fn default() -> Self {
        Credential {
            name: String::new(),
            url: String::new(),
            username: String::new(),
            password: String::new(),
            note: String::new(),
        }
    }
}

impl Credential {
    pub fn new(name: &str, url: &str, username: &str, password: &str, note: &str) -> Self {
        Credential {
            name: name.to_string(),
            url: url.to_string(),
            username: username.to_string(),
            password: password.to_string(),
            note: note.to_string(),
        }
    }

    /// `https://example.org`, or `None` when the address is not one a browser can load.
    pub fn origin(&self) -> Option<String> {
        origin::origin_of(&self.url)
    }

    /// The host a login is keyed and matched on, `www.` and a trailing dot already gone.
    pub(crate) fn host_key(&self) -> Option<String> {
        origin::normalized_host(&self.url)
    }

    /// Whether this login belongs on the page at `page_url`.
    pub fn matches(&self, page_url: &str) -> bool {
        origin::credential_matches(&self.url, page_url)
    }

    /// Whether anything here is worth saving: an address a browser can load, and a username or a
    /// password to put in it.
    pub fn is_usable(&self) -> bool {
        self.host_key().is_some() && !(self.username.is_empty() && self.password.is_empty())
    }
}

impl fmt::Debug for Credential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credential")
            .field("name", &self.name)
            .field("url", &self.url)
            .field("origin", &self.origin())
            .field("username", &self.username)
            .field("password", &REDACTED)
            .field("note", &self.note)
            .finish()
    }
}

/// What a menu and a prompt show: the entry, not the secret.
impl fmt::Display for Credential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let site = self.origin().unwrap_or_else(|| self.url.clone());
        let site = if site.is_empty() { "(no address)".to_string() } else { site };
        let who = if self.username.is_empty() { "no username".to_string() } else { self.username.clone() };
        match self.name.trim() {
            "" => write!(f, "{who} @ {site}"),
            name => write!(f, "{name} ({who}) @ {site}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Credential {
        Credential::new("GitHub", "https://github.com/", "octocat", "hunter2 correct horse", "work laptop")
    }

    #[test]
    fn debug_never_shows_the_password() {
        let c = sample();
        let shown = format!("{c:?}");
        assert!(shown.contains(REDACTED), "{shown}");
        assert!(!shown.contains("hunter2"), "{shown}");
        assert!(!shown.contains("correct horse"), "{shown}");
        // Everything a person needs in order to recognise the entry is still there.
        assert!(shown.contains("GitHub") && shown.contains("octocat") && shown.contains("github.com"));
        assert!(shown.contains("work laptop"));
    }

    #[test]
    fn display_names_the_entry_without_naming_the_secret() {
        let c = sample();
        let shown = c.to_string();
        // The origin form has no trailing slash: that is what the payload records and the UI shows.
        assert_eq!(shown, "GitHub (octocat) @ https://github.com");
        assert!(!shown.contains("hunter2"));
    }

    #[test]
    fn display_handles_the_entries_without_a_name_or_a_user() {
        let unnamed = Credential::new("", "https://example.org/", "someone@example.org", "s3cret", "");
        assert_eq!(unnamed.to_string(), "someone@example.org @ https://example.org");
        let no_user = Credential::new("Router", "http://192.168.1.1/", "", "s3cret", "");
        assert!(no_user.to_string().contains("no username"));
        assert!(!no_user.to_string().contains("s3cret"));
        let no_url = Credential::default();
        assert!(no_url.to_string().contains("(no address)"));
    }

    #[test]
    fn an_empty_password_still_prints_as_redacted() {
        let mut c = sample();
        c.password.clear();
        assert!(format!("{c:?}").contains(REDACTED));
    }

    #[test]
    fn equality_and_hashing_do_include_the_secret() {
        let mut other = sample();
        assert_eq!(other, sample());
        other.password = "changed".into();
        assert_ne!(other, sample());
    }

    #[test]
    fn usability_needs_a_site_and_something_to_fill() {
        assert!(sample().is_usable());
        assert!(!Credential::new("", "", "octocat", "x", "").is_usable());
        assert!(!Credential::new("", "https://github.com", "", "", "").is_usable());
        // A password with no username is still a login: the field may only appear on the next step.
        assert!(Credential::new("", "https://github.com", "", "x", "").is_usable());
    }

    #[test]
    fn origin_and_matching_read_through_the_address() {
        let c = Credential::new("", "github.com", "octocat", "x", "");
        assert_eq!(c.origin().as_deref(), Some("https://github.com"));
        assert!(c.matches("https://gist.github.com/login"));
        assert!(!c.matches("https://notgithub.com/login"));
    }
}
