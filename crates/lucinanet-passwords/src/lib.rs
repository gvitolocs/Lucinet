/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Saved logins: the model, the Google Password Manager CSV that moves them in and out, the Infisical
//! secret store that holds them, and the scripts the browser injects to offer autofill.
//!
//! Pure and deterministic: no clock, no sockets, no new dependencies, and the one place a value reaches a
//! disk is [`FileBroker`], which the embedder points at a file of its own. Reading foreign text never
//! panics; it returns an error or is counted as skipped. The store reaches a real Infisical through
//! [`SecretsBroker`], which the embedder implements over its `infisical-broker` sidecar, the REST API
//! directly or [`FileBroker`] over a JSON file - [`MemoryBroker`] covers tests and a machine with no vault
//! configured.
//!
//! # The one rule that matters
//!
//! A password is written to the vault and to the page being filled. Everywhere else -
//! [`std::fmt::Debug`], [`std::fmt::Display`], the JSON of an import report, the detection script - it is
//! absent or [`REDACTED`]. Where the vault is a file, that file is the vault: [`FileBroker`] makes it
//! `0o600`, writes it through a sibling temp file and prints only keys and counts for it. The autofill
//! script is handed to the embedder only together with a [`Confirmation`], and it fills: it never submits.

#![forbid(unsafe_code)]

mod autofill_js;
mod credential;
mod csv;
mod google_csv;
mod infisical;
mod key;
mod origin;

pub use autofill_js::{Confirmation, LoginForm, detection_script, fill_script, parse_detection};
pub use credential::Credential;
pub use csv::{parse as parse_csv, write as write_csv};
pub use google_csv::{GOOGLE_CSV_HEADER, format_google_csv, parse_google_csv};
pub use infisical::{
    DEFAULT_ENV, DEFAULT_PROJECT, FileBroker, InfisicalStore, MemoryBroker, SaveOutcome, SecretsBroker,
};
pub use key::{host_slug, login_key, site_from_key, user_hash};
pub use origin::{credential_matches, host_of, normalized_url, origin_of, registrable_domain};

/// What a password looks like in anything meant to be read by a person or written to a log.
pub const REDACTED: &str = "***";

/// Why an operation was refused. No variant ever carries a password.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// CSV that cannot be read: a quoted field that the file never closes.
    Csv(String),
    /// A Google export whose header does not name the columns an import needs.
    MissingColumn(String),
    /// Text that is not a usable http(s) URL, so nothing can be keyed by its origin.
    InvalidUrl(String),
    /// The broker failed. The message is the broker's, so it is not ours to trust for redaction:
    /// a broker must not put a secret value in it.
    Broker(String),
    /// A stored secret is not the payload this crate writes.
    Corrupt(String),
}

/// What an import did. Every row of the file lands in exactly one of these.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    /// Data rows read, header excluded.
    pub total_rows: usize,
    /// Rows that became a credential and were written to a vault key that was not there.
    pub imported: usize,
    /// Rows written over a key that held a different password.
    pub updated: usize,
    /// Rows already present, in the file or in the vault.
    pub skipped_duplicates: usize,
    /// Rows with no usable origin, or with neither a username nor a password.
    pub skipped_invalid: usize,
}
