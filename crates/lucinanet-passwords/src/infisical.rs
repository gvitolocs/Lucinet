/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The vault: one Infisical secret per login, and the seam the embedder plugs its broker into.
//!
//! A secret is written to the project this crate owns (`lucina-passwords`, environment `prod`) under
//! `LOGIN_<HOST_SLUG>_<USER_HASH>` - a key made from the normalized host and the lower-cased username, so
//! saving the same login twice replaces one entry instead of adding a second. Nothing here reaches the
//! network: reading and writing go through [`SecretsBroker`], which the embedder implements over its
//! `infisical-broker` sidecar or Infisical's REST API. [`MemoryBroker`] is the same shape with a map
//! behind it, for tests and for a machine that has no vault configured yet, and [`FileBroker`] is the same
//! shape over one JSON file the browser owns, so a login outlives the process. The key and the payload
//! under it are the schema `lucina-passwords` shares with the app that reads the same project.

use std::collections::BTreeMap;
use std::fmt;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::credential::Credential;
use crate::google_csv;
use crate::key;
use crate::origin;
use crate::{Error, REDACTED};

/// The Infisical project these secrets live in.
pub const DEFAULT_PROJECT: &str = "lucina-passwords";

/// The environment within that project.
pub const DEFAULT_ENV: &str = "prod";

/// The Infisical v3 endpoint a REST-backed broker calls; [`InfisicalStore::api_path`] shows the shape
/// with a key and an environment already filled in.
const API_PREFIX: &str = "/api/v3/secrets/raw";

/// The name a [`FileBroker`] falls back to when the path it was given has none to write a sibling temp
/// beside. Every path this crate is handed ends in one.
const VAULT_NAME: &str = "vault.json";

/// The largest vault file a [`FileBroker`] will read. Thousands of logins are a few hundred kilobytes, so
/// a bigger file is not this crate's vault, and reading it would be the first thing the browser did.
const MAX_FILE: u64 = 16 << 20;

/// Where logins are kept. Everything a real vault does - auth, transport, encryption at rest - belongs to
/// the broker, so this crate stays off the network and its tests stay offline.
///
/// A broker's error string is shown to the user verbatim through [`Error::Broker`]. It must therefore
/// carry the reason ("the token expired", "project not found") and never a value it was asked to store.
pub trait SecretsBroker {
    /// The raw JSON text under `key`, or `None` when there is no such secret.
    fn get_secret(&self, key: &str) -> Result<Option<String>, String>;

    /// Write `value` under `key`, creating or replacing.
    fn set_secret(&self, key: &str, value: &str) -> Result<(), String>;

    /// Remove `key`. Removing something that is not there is not an error.
    fn delete_secret(&self, key: &str) -> Result<(), String>;

    /// Every key in scope. A broker may return keys this crate did not write - a project is shared with
    /// the rest of the browser's config - and [`InfisicalStore::all`] ignores them.
    fn list_keys(&self) -> Result<Vec<String>, String>;
}

/// The vault, over any [`SecretsBroker`].
pub struct InfisicalStore<B> {
    broker: B,
    project: String,
    env: String,
}

/// What one login looks like inside a secret: the seven fields the payload is documented to hold, in this
/// order, which is the schema `lucina-passwords` shares with the app that reads the same project.
///
/// The order is not cosmetic - it is the bytes the key is written with, so two runs that save the same
/// login write the same secret. `site` is the normalized host the key was made from, written out so that
/// a reader of the vault knows where a login belongs without parsing a key. It is read with a default
/// because payloads written before the field existed are still in the project: one of those loads, and
/// its site comes back from the key - see [`InfisicalStore::site_for_key`].
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SecretPayload {
    name: String,
    url: String,
    origin: String,
    /// The host the entry is keyed and offered by: `github.com`, no scheme, no `www.`, no trailing dot.
    #[serde(default)]
    site: String,
    username: String,
    password: String,
    /// Google's newer exports have a note column; a row written without one decodes as empty.
    #[serde(default)]
    note: String,
}

impl SecretPayload {
    fn of(credential: &Credential) -> Self {
        Self {
            name: credential.name.clone(),
            url: credential.url.clone(),
            origin: credential.origin().unwrap_or_default(),
            site: origin::normalized_host(&credential.url).unwrap_or_default(),
            username: credential.username.clone(),
            password: credential.password.clone(),
            note: credential.note.clone(),
        }
    }

    fn into_credential(self) -> Credential {
        Credential {
            name: self.name,
            url: self.url,
            username: self.username,
            password: self.password,
            note: self.note,
        }
    }
}

impl fmt::Debug for SecretPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretPayload")
            .field("name", &self.name)
            .field("url", &self.url)
            .field("origin", &self.origin)
            .field("site", &self.site)
            .field("username", &self.username)
            .field("password", &REDACTED)
            .field("note", &self.note)
            .finish()
    }
}

/// What [`InfisicalStore::save_credential`] did with the vault.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveOutcome {
    /// The key was not there.
    Created,
    /// The key held a different password.
    Replaced,
    /// The key held exactly this login already, so nothing was written.
    Unchanged,
}

impl<B: SecretsBroker> InfisicalStore<B> {
    /// The store for the project this crate owns, `lucina-passwords` / `prod`.
    pub fn new(broker: B) -> Self {
        Self::with_scope(broker, DEFAULT_PROJECT, DEFAULT_ENV)
    }

    /// The store pointed at another project or environment, for a deployment that keeps logins elsewhere.
    pub fn with_scope(broker: B, project: &str, env: &str) -> Self {
        Self { broker, project: project.to_string(), env: env.to_string() }
    }

    pub fn broker(&self) -> &B {
        &self.broker
    }

    pub fn project(&self) -> &str {
        &self.project
    }

    pub fn environment(&self) -> &str {
        &self.env
    }

    /// `https://infisical.example.com/api/v3/secrets/raw/LOGIN_EXAMPLE_COM_AB12...?environment=prod&projectId=...`:
    /// the request a REST-backed broker signs for one key. With no key it is the list endpoint.
    pub fn api_path(&self, key: &str) -> String {
        let head = if key.is_empty() { API_PREFIX.to_string() } else { format!("{API_PREFIX}/{key}") };
        format!("{head}?environment={}&projectId={{projectId}}", self.env)
    }

    /// The vault key a login belongs under, and `None` for a credential with no host to key by.
    pub fn key_for(&self, credential: &Credential) -> Option<String> {
        let host = origin::normalized_host(&credential.url)?;
        Some(key::login_key(&host, &credential.username))
    }

    /// The payload the vault holds under one key, or `None` when the key is absent or holds something that is
    /// not a payload this crate writes. A foreign value is a miss, never a panic and never a repair.
    fn read_payload(&self, key: &str) -> Result<Option<SecretPayload>, Error> {
        let raw = self.broker.get_secret(key).map_err(Error::Broker)?;
        let Some(raw) = raw else { return Ok(None) };
        Ok(serde_json::from_str::<SecretPayload>(&raw).ok())
    }

    /// The login under one key, in the shape the rest of the crate hands out.
    fn read(&self, key: &str) -> Result<Option<Credential>, Error> {
        Ok(self.read_payload(key)?.map(SecretPayload::into_credential))
    }

    /// Write one login under its key. An unusable credential - no loadable address, or neither a username
    /// nor a password - is refused rather than stored where nothing could ever find it.
    pub fn save_credential(&self, credential: &Credential) -> Result<SaveOutcome, Error> {
        // No host means no key and no page this login could ever be offered on. A host with neither a
        // username nor a password is a secret worth nothing. Both are refused rather than stored where
        // nothing could find them.
        let Some(key) = self.key_for(credential) else {
            return Err(Error::InvalidUrl(Self::reveal(credential)));
        };
        if !credential.is_usable() {
            return Err(Error::InvalidUrl(Self::reveal(credential)));
        }
        let payload = SecretPayload::of(credential);
        let json = serde_json::to_string(&payload)
            .map_err(|e| Error::Corrupt(format!("payload could not be written: {e}")))?;
        let existing = self.read(&key)?;
        let outcome = match &existing {
            None => SaveOutcome::Created,
            Some(found) if found.password != credential.password => SaveOutcome::Replaced,
            Some(found) if found != credential => SaveOutcome::Replaced,
            Some(_) => SaveOutcome::Unchanged,
        };
        if outcome == SaveOutcome::Unchanged {
            return Ok(outcome);
        }
        self.broker.set_secret(&key, &json).map_err(Error::Broker)?;
        Ok(outcome)
    }

    /// Save the login for the site at `url` and answer with the key it went under - what a browser does at
    /// the moment a person agrees to keep a password, and the reason the key is what it hands back: it is
    /// the name the entry has from then on, and what [`Self::site_for_key`] is asked about later.
    ///
    /// The entry gets no name and no note, only the three things a page actually offered. A `url` that is
    /// not a web address, or a login with neither an account nor a secret to put in it, is refused by
    /// [`Self::save_credential`] and nothing is written.
    pub fn remember_login(&self, url: &str, username: &str, password: &str) -> Result<String, Error> {
        let credential = Credential::new("", url, username, password, "");
        let Some(key) = self.key_for(&credential) else {
            return Err(Error::InvalidUrl(Self::reveal(&credential)));
        };
        self.save_credential(&credential)?;
        Ok(key)
    }

    /// Which site a key belongs to, preferring what was stored: the `site` of its payload, and for a payload
    /// written before the field existed - or for no payload at all - the host the key was made from. `None`
    /// only for a key that is not this shape, since the host in a key is only ever a name to read back.
    pub fn site_for_key(&self, key: &str) -> Option<String> {
        let stored = self.read_payload(key).ok().flatten();
        let site = stored.as_ref().map(|p| p.site.trim().to_owned()).filter(|s| !s.is_empty());
        site.or_else(|| key::site_from_key(key))
    }

    /// Whether the vault holds no login at all: what lets a browser skip asking a page whether it wants one.
    /// A broker that cannot be asked is assumed to hold something, since the answer only costs a script.
    pub fn is_empty(&self) -> bool {
        match self.broker.list_keys() {
            Ok(keys) => keys.iter().filter(|k| k.starts_with(key::KEY_PREFIX)).count() == 0,
            Err(_) => false,
        }
    }

    /// Delete the secret a login is stored under. `true` when something was removed.
    pub fn delete_credential(&self, credential: &Credential) -> Result<bool, Error> {
        let Some(key) = self.key_for(credential) else { return Ok(false) };
        if self.read(&key)?.is_none() {
            return Ok(false);
        }
        self.broker.delete_secret(&key).map_err(Error::Broker)?;
        Ok(true)
    }

    /// Every login this crate wrote, in a stable order: host, then account, then name. Keys the vault
    /// holds for other reasons are not read as credentials, and a value that is not our payload is skipped
    /// rather than making the whole listing fail.
    pub fn all(&self) -> Result<Vec<Credential>, Error> {
        let mut out: Vec<Credential> = Vec::new();
        for key in self.broker.list_keys().map_err(Error::Broker)? {
            if !key.starts_with(key::KEY_PREFIX) {
                continue;
            }
            if let Some(credential) = self.read(&key)? {
                out.push(credential);
            }
        }
        out.sort_by(|a, b| self.sort_key(a).cmp(&self.sort_key(b)));
        Ok(out)
    }

    fn sort_key(&self, credential: &Credential) -> (String, String, String) {
        (
            origin::normalized_host(&credential.url).unwrap_or_default(),
            credential.username.to_lowercase(),
            credential.name.to_lowercase(),
        )
    }

    /// The logins that belong on the page at `page_url`, in the same order as [`Self::all`].
    ///
    /// Matching is [`crate::credential_matches`]: the same host, or another name under the same registrable
    /// domain, and the same origin once either side writes a port. A page that is not https - and not a
    /// local development origin - is offered nothing, so a credential never travels across a site boundary
    /// or onto a network someone else can read.
    pub fn lookup_for_origin(&self, page_url: &str) -> Vec<Credential> {
        self.all().unwrap_or_default().into_iter().filter(|c| c.matches(page_url)).collect()
    }

    /// [`Self::lookup_for_origin`] with the broker's failure surfaced instead of swallowed.
    pub fn try_lookup_for_origin(&self, page_url: &str) -> Result<Vec<Credential>, Error> {
        Ok(self.all()?.into_iter().filter(|c| c.matches(page_url)).collect())
    }

    /// Import a Google Password Manager export, writing every row that is a login.
    ///
    /// The report distinguishes what was refused and deduplicated while reading the file from what the
    /// vault did with the rest: a row whose key was empty is `imported`, one whose key held a different
    /// password is `updated`, and one that the vault already had is a duplicate. Rows are written in file
    /// order, so a file with two accounts on one site leaves the first one standing.
    pub fn import_google_csv(&self, csv: &str) -> Result<crate::ImportReport, Error> {
        let (rows, mut report) = google_csv::parse_google_csv(csv)?;
        for credential in rows {
            match self.save_credential(&credential)? {
                SaveOutcome::Created => report.imported += 1,
                SaveOutcome::Replaced => report.updated += 1,
                SaveOutcome::Unchanged => report.skipped_duplicates += 1,
            }
        }
        Ok(report)
    }

    /// Export the whole vault as a Google Password Manager file, ordered the way [`Self::all`] is, so the
    /// same vault writes the same bytes twice.
    pub fn export_google_csv(&self) -> Result<String, Error> {
        Ok(google_csv::format_google_csv(&self.all()?))
    }

    /// The address to name in an error: the host, or nothing when there is no host. An error goes into a
    /// log and onto a screen, and a url column can hold `https://someone:sekret@host` as easily as a
    /// password column can hold a password.
    fn reveal(credential: &Credential) -> String {
        origin::host_of(&credential.url).unwrap_or_default()
    }
}

impl<B: SecretsBroker> fmt::Debug for InfisicalStore<B> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InfisicalStore")
            .field("project", &self.project)
            .field("env", &self.env)
            .field("broker", &std::any::type_name::<B>())
            .finish_non_exhaustive()
    }
}

/// A [`SecretsBroker`] over a map in memory: what a test gets, and what an embedder with no file to keep a
/// vault in and no service to talk to uses so the settings screen still works. Values are compared and
/// printed by the same redacting [`Debug`] as everywhere else in this crate, and a poisoned lock keeps
/// serving the map instead of panicking.
#[derive(Clone, Default)]
pub struct MemoryBroker {
    secrets: Arc<Mutex<BTreeMap<String, String>>>,
}

impl MemoryBroker {
    pub fn new() -> Self {
        Self::default()
    }

    /// How many secrets are held, of any kind.
    pub fn len(&self) -> usize {
        self.guard().len()
    }

    pub fn is_empty(&self) -> bool {
        self.guard().is_empty()
    }

    /// Every key, in byte order.
    pub fn keys(&self) -> Vec<String> {
        self.guard().keys().cloned().collect()
    }

    /// Put a value in directly, for seeding a vault with something this crate would not have written.
    pub fn seed(&self, key: &str, value: &str) {
        self.guard().insert(key.to_string(), value.to_string());
    }

    fn guard(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, String>> {
        // A panic in one broker call cannot have left a half-written map; the lock is freed and used.
        self.secrets.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl fmt::Debug for MemoryBroker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let secrets = self.guard();
        f.debug_struct("MemoryBroker")
            // Key names only. A key is a host and a hash, which is already what the UI shows.
            .field("count", &secrets.len())
            .field("keys", &secrets.keys().collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

impl SecretsBroker for MemoryBroker {
    fn get_secret(&self, key: &str) -> Result<Option<String>, String> {
        Ok(self.guard().get(key).cloned())
    }

    fn set_secret(&self, key: &str, value: &str) -> Result<(), String> {
        self.guard().insert(key.to_string(), value.to_string());
        Ok(())
    }

    fn delete_secret(&self, key: &str) -> Result<(), String> {
        self.guard().remove(key);
        Ok(())
    }

    fn list_keys(&self) -> Result<Vec<String>, String> {
        Ok(self.guard().keys().cloned().collect())
    }
}

/// A [`SecretsBroker`] over one JSON file, so a login outlives the process: the same map [`MemoryBroker`]
/// holds, with every change landed on disk before the call that made it returns.
///
/// The file maps a key to the payload text exactly as a vault does, which is what makes the two
/// interchangeable: the value read back from disk is the bytes any other broker would have handed back,
/// and the payload's field order - the bytes, not merely the object - is kept because it is what the
/// project's other reader sees. It is created `0o600` on Unix and written as a sibling temp file renamed
/// over the target, so a crash leaves the old vault or the new one and never half of either. Every write
/// is the whole file, which is what an import pays for: the durability of a password outranks a fast
/// import here.
///
/// With no file - [`FileBroker::ephemeral`] - it is the in-memory map and nothing is written, which is an
/// incognito vault: the logins are real for the session and gone with it.
pub struct FileBroker {
    file: Option<PathBuf>,
    secrets: Mutex<BTreeMap<String, String>>,
}

impl FileBroker {
    /// The broker for `file`, holding what the file already has. A file that is not there yet is an empty
    /// vault and is made on the first write; one that cannot be read, or is not this shape, is an error -
    /// and is then left exactly as it was, because a broker that cannot read its own file has no business
    /// replacing it.
    pub fn open(file: impl Into<PathBuf>) -> Result<Self, String> {
        let file: PathBuf = file.into();
        let secrets = read_file(&file)?;
        Ok(Self { file: Some(file), secrets: Mutex::new(secrets) })
    }

    /// A vault that keeps logins for this process and writes nothing anywhere.
    pub fn ephemeral() -> Self {
        Self { file: None, secrets: Mutex::new(BTreeMap::new()) }
    }

    /// The file this broker writes, or `None` for an ephemeral vault.
    pub fn path(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    /// The whole map, written. The lock is held across the write and goes when this does, so two threads
    /// never land on the same sibling temp file.
    fn save(&self) -> Result<(), String> {
        let Some(file) = self.file.clone() else { return Ok(()) };
        let secrets = self.guard();
        let json = serde_json::to_string_pretty(&*secrets)
            .map_err(|why| format!("the vault could not be written out: {why}"))?;
        write_atomic(&file, json.as_bytes())
            .map_err(|why| format!("{} could not be written: {why}", file.display()))
    }

    fn guard(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, String>> {
        // A panic in one broker call cannot have left a half-written map; the lock is freed and used.
        self.secrets.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl fmt::Debug for FileBroker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let secrets = self.guard();
        f.debug_struct("FileBroker")
            .field("file", &self.file)
            // Key names and a count only: the value under a key is the password.
            .field("count", &secrets.len())
            .field("keys", &secrets.keys().collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

impl SecretsBroker for FileBroker {
    fn get_secret(&self, key: &str) -> Result<Option<String>, String> {
        Ok(self.guard().get(key).cloned())
    }

    fn set_secret(&self, key: &str, value: &str) -> Result<(), String> {
        // The guard goes at the semicolon: `save` takes the same lock, which is not reentrant.
        self.guard().insert(key.to_string(), value.to_string());
        self.save()
    }

    fn delete_secret(&self, key: &str) -> Result<(), String> {
        let held = self.guard().remove(key).is_some();
        // Removing what was not there is not an error, and is not a reason to rewrite the file.
        if held { self.save() } else { Ok(()) }
    }

    fn list_keys(&self) -> Result<Vec<String>, String> {
        Ok(self.guard().keys().cloned().collect())
    }
}

/// What a vault file holds, or why it is not one. Absent is the empty vault rather than a failure; text
/// that is not this map is an error, and the caller leaves the file alone.
fn read_file(file: &Path) -> Result<BTreeMap<String, String>, String> {
    if !file.exists() {
        return Ok(BTreeMap::new());
    }
    let size = std::fs::metadata(file).map_err(|why| format!("{} could not be read: {why}", file.display()))?;
    if size.len() > MAX_FILE {
        return Err(format!("{} holds {} bytes, which is not a vault", file.display(), size.len()));
    }
    let text = std::fs::read_to_string(file).map_err(|why| format!("{} could not be read: {why}", file.display()))?;
    serde_json::from_str::<BTreeMap<String, String>>(&text)
        .map_err(|why| format!("{} is not a vault file: {why}", file.display()))
}

/// `path` becomes `bytes`, and nothing in between: the whole file is written to a sibling temp in the same
/// directory, fsynced, renamed over the target, and the directory fsynced after that. The temp is made
/// `0o600` rather than widened afterwards, so there is no window in which another user could read a vault;
/// a rename keeps the mode the temp had, so the file it lands on is private too.
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| VAULT_NAME.into());
    let temp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let result = (|| -> std::io::Result<()> {
        // A temp of this name belongs to this process id, so any one that is already there is a killed
        // run's own leftover rather than someone else's write.
        let _ = std::fs::remove_file(&temp);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp, path)?;
        std::fs::File::open(dir)?.sync_all()
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn github() -> Credential {
        Credential::new("GitHub", "https://github.com/", "octocat", "hunter2", "personal")
    }

    fn store() -> InfisicalStore<MemoryBroker> {
        InfisicalStore::new(MemoryBroker::new())
    }

    #[test]
    fn the_default_scope_is_the_project_this_crate_exists_for() {
        let s = store();
        assert_eq!(s.project(), DEFAULT_PROJECT);
        assert_eq!(s.environment(), DEFAULT_ENV);
        assert_eq!((DEFAULT_PROJECT, DEFAULT_ENV), ("lucina-passwords", "prod"));
    }

    #[test]
    fn a_saved_login_becomes_one_deterministically_keyed_secret() {
        let broker = MemoryBroker::new();
        let s = InfisicalStore::new(broker.clone());
        assert_eq!(s.save_credential(&github()).unwrap(), SaveOutcome::Created);
        assert_eq!(broker.len(), 1);
        // LOGIN_<HOST_SLUG>_<USER_HASH>, with the www and the case already gone from the host.
        assert_eq!(broker.keys(), vec![format!("LOGIN_GITHUB_COM_{}", key::user_hash("octocat"))]);

        // Same site, same account: the same key, so nothing piles up.
        let mut again = github();
        again.name = "gh".into();
        assert_eq!(s.save_credential(&again).unwrap(), SaveOutcome::Replaced);
        assert_eq!(broker.len(), 1);
        assert_eq!(s.save_credential(&again).unwrap(), SaveOutcome::Unchanged);
        assert_eq!(broker.len(), 1);
    }

    #[test]
    fn the_value_is_the_seven_field_payload_in_this_order() {
        let broker = MemoryBroker::new();
        let s = InfisicalStore::new(broker.clone());
        s.save_credential(&github()).unwrap();
        let value = broker.get_secret(&s.key_for(&github()).unwrap()).unwrap().unwrap();
        assert_eq!(
            value,
            r#"{"name":"GitHub","url":"https://github.com/","origin":"https://github.com","site":"github.com","username":"octocat","password":"hunter2","note":"personal"}"#
        );
    }

    #[test]
    fn a_key_is_derived_from_the_host_and_the_account_only() {
        let s = store();
        let mut other = github();
        other.password = "different".into();
        other.note = "different".into();
        assert_eq!(s.key_for(&github()), s.key_for(&other));
        other.username = "someone-else".into();
        assert_ne!(s.key_for(&github()), s.key_for(&other));
        // www is the same site, so it is the same key.
        let www = Credential::new("", "https://www.github.com/", "octocat", "hunter2", "");
        assert_eq!(s.key_for(&www), s.key_for(&github()));
        // An account name is hashed case-folded, because two exports wrote it two ways.
        let shifted = Credential::new("", "https://github.com/", "Octocat", "hunter2", "");
        assert_eq!(s.key_for(&shifted), s.key_for(&github()));
        assert_eq!(s.key_for(&Credential::default()), None);
    }

    #[test]
    fn a_login_with_no_host_is_refused_not_stored() {
        let broker = MemoryBroker::new();
        let s = InfisicalStore::new(broker.clone());
        let err = s.save_credential(&Credential::new("Note", "", "someone", "x", "")).unwrap_err();
        assert_eq!(err, Error::InvalidUrl("".into()));
        assert!(broker.is_empty());
    }

    #[test]
    fn lookup_finds_the_site_and_its_family_and_nothing_else() {
        let broker = MemoryBroker::new();
        let s = InfisicalStore::new(broker.clone());
        s.save_credential(&github()).unwrap();
        s.save_credential(&Credential::new("Bank", "https://accounts.bank.example/", "me", "pin", "")).unwrap();
        s.save_credential(&Credential::new("Dark", "https://darkexample.com/", "me", "no", "")).unwrap();

        let on_github = s.lookup_for_origin("https://gist.github.com/login");
        assert_eq!(on_github.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["GitHub"]);
        assert_eq!(on_github[0].password, "hunter2");

        // Same host, and the apex of a login saved on a subdomain.
        assert_eq!(s.lookup_for_origin("https://accounts.bank.example/").len(), 1);
        assert_eq!(s.lookup_for_origin("https://bank.example/").len(), 1);
        // The substring that looks like a host does not get a password.
        assert!(s.lookup_for_origin("https://github.com.evil.net/").is_empty());
        assert!(s.lookup_for_origin("https://darkexample.org/").is_empty());
        assert!(s.lookup_for_origin("nonsense").is_empty());
        // Two accounts on one site are both offered, ordered by account name.
        s.save_credential(&Credential::new("GitHub work", "github.com", "worker", "pw2", "")).unwrap();
        let names: Vec<String> = s.lookup_for_origin("https://github.com/").into_iter().map(|c| c.username).collect();
        assert_eq!(names, ["octocat", "worker"]);
    }

    #[test]
    fn a_plain_http_page_far_from_here_is_offered_nothing() {
        let broker = MemoryBroker::new();
        let s = InfisicalStore::new(broker.clone());
        s.save_credential(&github()).unwrap();
        assert!(s.lookup_for_origin("http://github.com/").is_empty());
        assert!(s.lookup_for_origin("http://example.com/").is_empty());
    }

    #[test]
    fn a_development_origin_is_matched_with_its_port() {
        let broker = MemoryBroker::new();
        let s = InfisicalStore::new(broker.clone());
        s.save_credential(&Credential::new("Dev", "http://localhost:3000/", "dev", "pw", "")).unwrap();
        assert_eq!(s.lookup_for_origin("http://localhost:3000/login").len(), 1);
        assert!(s.lookup_for_origin("http://localhost:3001/login").is_empty());
    }

    #[test]
    fn secrets_that_are_not_ours_are_neither_read_nor_written() {
        let broker = MemoryBroker::new();
        broker.seed("DATABASE_URL", "postgres://user:pw@host/db");
        broker.seed("LOGIN_not-our-shape", "not json at all");
        broker.seed(
            &format!("LOGIN_GITHUB_COM_{}", key::user_hash("stranger")),
            r#"{"name":"x","url":"https://github.com","origin":"https://github.com","username":"stranger","password":"other"}"#,
        );
        let s = InfisicalStore::new(broker.clone());

        // The foreign key is not read, the corrupt one is skipped rather than fatal, and the payload
        // without a note or a site column still decodes.
        assert_eq!(s.all().unwrap().len(), 1);
        assert_eq!(s.all().unwrap()[0].username, "stranger");
        assert!(broker.get_secret("DATABASE_URL").unwrap().is_some());
        assert!(broker.get_secret("LOGIN_not-our-shape").unwrap().is_some());
        assert!(s.lookup_for_origin("https://gist.github.com/").iter().all(|c| c.username == "stranger"));
    }

    #[test]
    fn a_delete_removes_the_key_it_wrote() {
        let broker = MemoryBroker::new();
        let s = InfisicalStore::new(broker.clone());
        s.save_credential(&github()).unwrap();
        assert!(s.delete_credential(&github()).unwrap());
        assert!(broker.is_empty());
        assert!(!s.delete_credential(&github()).unwrap());
        assert!(!s.delete_credential(&Credential::default()).unwrap());
    }

    #[test]
    fn import_reports_each_row_by_what_the_vault_did_with_it() {
        let broker = MemoryBroker::new();
        let s = InfisicalStore::new(broker.clone());
        let first = concat!(
            "name,url,username,password,note\r\n",
            "GitHub,github.com,octocat,hunter2,\r\n",
            "GitHub,www.github.com,octocat,hunter2,\r\n",
            "Broken,,octocat,hunter2,\r\n",
        );
        let report = s.import_google_csv(first).unwrap();
        assert_eq!(report.total_rows, 3);
        assert_eq!(report.imported, 1);
        assert_eq!(report.skipped_duplicates, 1, "the in-file www duplicate");
        assert_eq!(report.skipped_invalid, 1);
        assert_eq!(report.updated, 0);
        assert_eq!(broker.len(), 1);

        // The same file again: nothing new, nothing rewritten, and both duplicates counted.
        let again = s.import_google_csv(first).unwrap();
        assert_eq!(again.imported, 0);
        assert_eq!(again.updated, 0);
        assert_eq!(again.skipped_duplicates, 2, "one in-file, one already stored");
        assert_eq!(broker.len(), 1);

        // A changed password is an update to the same key, not a second secret.
        let rotated = "name,url,username,password,note\r\nGitHub,github.com,octocat,hunter3,\r\n";
        let rotated = s.import_google_csv(rotated).unwrap();
        assert_eq!(rotated.updated, 1);
        assert_eq!(rotated.imported, 0);
        assert_eq!(broker.len(), 1);
        assert_eq!(s.lookup_for_origin("https://github.com/")[0].password, "hunter3");
    }

    #[test]
    fn a_broken_file_is_an_error_and_leaves_the_vault_alone() {
        let broker = MemoryBroker::new();
        let s = InfisicalStore::new(broker.clone());
        assert_eq!(
            s.import_google_csv("name,url,username,note\nGitHub,x,a,n").unwrap_err(),
            Error::MissingColumn("password".into())
        );
        assert!(s.import_google_csv("a,\"b").is_err());
        assert!(broker.is_empty());
    }

    #[test]
    fn an_export_reads_back_as_an_import_and_as_the_same_logins() {
        let broker = MemoryBroker::new();
        let s = InfisicalStore::new(broker.clone());
        s.import_google_csv(concat!(
            "name,url,username,password,note\r\n",
            "GitHub,github.com,octocat,\"hu,nter2\",\r\n",
            "Bank,https://bank.example/,me,\"p\"\"w\",\"two\nlines\"\r\n",
        ))
        .unwrap();
        let file = s.export_google_csv().unwrap();
        assert!(file.starts_with("name,url,username,password,note\r\n"));
        // Ordered by host and account, so the same vault exports the same bytes twice.
        assert_eq!(file, s.export_google_csv().unwrap());
        // The comma, the quote and the newline inside a note all survived into the file quoted.
        assert!(file.contains("\"hu,nter2\""), "{file}");
        assert!(file.contains("\"p\"\"w\""), "{file}");
        assert!(file.contains("\"two\nlines\""), "{file}");

        let second = InfisicalStore::new(MemoryBroker::new());
        let report = second.import_google_csv(&file).unwrap();
        assert_eq!(report.imported, 2);
        assert_eq!(report.skipped_invalid, 0);
        assert_eq!(second.all().unwrap(), s.all().unwrap());
        assert_eq!(second.lookup_for_origin("https://github.com/")[0].password, "hu,nter2");
    }

    #[test]
    fn nothing_about_a_vault_or_a_broker_prints_a_password() {
        let broker = MemoryBroker::new();
        let s = InfisicalStore::new(broker.clone());
        s.save_credential(&github()).unwrap();
        for shown in [format!("{s:?}"), format!("{broker:?}"), format!("{:?}", s.all().unwrap())] {
            assert!(!shown.contains("hunter2"), "{shown}");
        }
        assert!(format!("{s:?}").contains("lucina-passwords"));
        assert!(format!("{broker:?}").contains("LOGIN_GITHUB_COM_"));
        assert!(format!("{:?}", SecretPayload::of(&github())).contains(REDACTED));
    }

    #[test]
    fn a_broker_failure_is_reported_rather_than_panicked_or_guessed() {
        struct Failing;
        impl SecretsBroker for Failing {
            fn get_secret(&self, _: &str) -> Result<Option<String>, String> {
                Err("unreachable".into())
            }
            fn set_secret(&self, _: &str, _: &str) -> Result<(), String> {
                Err("unreachable".into())
            }
            fn delete_secret(&self, _: &str) -> Result<(), String> {
                Err("unreachable".into())
            }
            fn list_keys(&self) -> Result<Vec<String>, String> {
                Err("unreachable".into())
            }
        }
        let s = InfisicalStore::new(Failing);
        // The lookup door closes quietly, which is the safe answer; every other door says why.
        assert!(s.lookup_for_origin("https://github.com/").is_empty());
        assert_eq!(s.try_lookup_for_origin("https://github.com/").unwrap_err(), Error::Broker("unreachable".into()));
        assert_eq!(s.save_credential(&github()).unwrap_err(), Error::Broker("unreachable".into()));
        assert_eq!(s.delete_credential(&github()).unwrap_err(), Error::Broker("unreachable".into()));
        assert_eq!(s.all().unwrap_err(), Error::Broker("unreachable".into()));
        assert!(s.export_google_csv().is_err());
        assert!(matches!(
            s.import_google_csv("name,url,username,password,note\nGitHub,github.com,octocat,x,\n"),
            Err(Error::Broker(_))
        ));
    }

    #[test]
    fn the_api_path_is_the_shape_a_rest_broker_signs() {
        let s = store();
        assert_eq!(
            s.api_path("LOGIN_GITHUB_COM_deadbeefdeadbeef"),
            "/api/v3/secrets/raw/LOGIN_GITHUB_COM_deadbeefdeadbeef?environment=prod&projectId={projectId}"
        );
        assert_eq!(s.api_path(""), "/api/v3/secrets/raw?environment=prod&projectId={projectId}");
        let other = InfisicalStore::with_scope(MemoryBroker::new(), "vault", "dev");
        assert_eq!(other.api_path("K"), "/api/v3/secrets/raw/K?environment=dev&projectId={projectId}");
    }

    #[test]
    fn the_payload_carries_the_site_and_an_older_one_is_still_read() {
        let broker = MemoryBroker::new();
        let s = InfisicalStore::new(broker.clone());
        s.save_credential(&github()).unwrap();
        let key = s.key_for(&github()).unwrap();
        let payload = serde_json::from_str::<SecretPayload>(&broker.get_secret(&key).unwrap().unwrap()).unwrap();
        assert_eq!(payload.site, "github.com");
        assert_eq!(s.site_for_key(&key).as_deref(), Some("github.com"));
        // The `www.` is gone before both the key and the field, so it stays one site with one answer.
        let www = Credential::new("", "https://www.github.com/", "octocat", "hunter2", "");
        assert_eq!(s.key_for(&www), Some(key.clone()));
        assert_eq!(s.site_for_key(&s.key_for(&www).unwrap()).as_deref(), Some("github.com"));

        // A payload written before the field existed still loads, and its site comes back from its key.
        let legacy = key::login_key("bank.example", "me");
        broker.seed(
            &legacy,
            r#"{"name":"Bank","url":"https://bank.example/","origin":"https://bank.example","username":"me","password":"pin"}"#,
        );
        assert_eq!(s.site_for_key(&legacy).as_deref(), Some("bank.example"));
        // An empty field is the same case, and so is a secret that is not ours to read.
        let blank = key::login_key("blank.example", "me");
        broker.seed(
            &blank,
            r#"{"name":"","url":"https://blank.example/","origin":"","site":"","username":"me","password":"pin","note":""}"#,
        );
        assert_eq!(s.site_for_key(&blank).as_deref(), Some("blank.example"));
        assert_eq!(s.site_for_key("LOGIN_NOT_A_KEY"), None);
        assert_eq!(s.site_for_key("DATABASE_URL"), None);
    }

    #[test]
    fn remembering_a_login_answers_with_the_key_it_went_under() {
        let broker = MemoryBroker::new();
        let s = InfisicalStore::new(broker.clone());
        let key = s.remember_login("https://github.com/login", "octocat", "hunter2").unwrap();
        assert_eq!(key, format!("LOGIN_GITHUB_COM_{}", key::user_hash("octocat")));
        assert_eq!(s.site_for_key(&key).as_deref(), Some("github.com"));
        assert_eq!(s.lookup_for_origin("https://github.com/")[0].password, "hunter2");

        // The same site and the same account, however the page was written: one entry, replaced.
        let again = s.remember_login("https://www.github.com/settings", "Octocat", "hunter3").unwrap();
        assert_eq!(again, key);
        assert_eq!(broker.len(), 1);
        assert_eq!(s.lookup_for_origin("https://github.com/")[0].password, "hunter3");

        // Another name under one domain is another site, so another key - and both are offered on the site.
        let gist = s.remember_login("https://gist.github.com/", "octocat", "g").unwrap();
        assert_ne!(gist, key);
        assert_eq!(s.site_for_key(&gist).as_deref(), Some("gist.github.com"));
        assert_eq!(broker.len(), 2);

        // Nowhere to fill, and nothing to fill: both are refused and nothing is added.
        assert_eq!(s.remember_login("", "me", "x"), Err(Error::InvalidUrl(String::new())));
        assert_eq!(s.remember_login("https://example.org/", "", ""), Err(Error::InvalidUrl("example.org".into())));
        assert_eq!(broker.len(), 2);
    }

    #[test]
    fn a_key_reads_back_as_the_site_it_was_made_from() {
        assert_eq!(key::site_from_key(&key::login_key("github.com", "octocat")).as_deref(), Some("github.com"));
        assert_eq!(key::site_from_key(&key::login_key("accounts.google.com", "me")).as_deref(), Some("accounts.google.com"));
        assert_eq!(key::site_from_key(&key::login_key("127.0.0.1", "me")).as_deref(), Some("127.0.0.1"));
        assert_eq!(key::site_from_key(&key::login_key("localhost", "me")).as_deref(), Some("localhost"));
        // The slug is undone by the rule that made it, so it is a name rather than the truth about a port.
        assert_eq!(key::site_from_key("LOGIN_WWW_GITHUB_COM_AB12CD34EF567890").as_deref(), Some("www.github.com"));
        // Nothing here is a key this crate wrote.
        assert_eq!(key::site_from_key(""), None);
        assert_eq!(key::site_from_key("DATABASE_URL"), None);
        assert_eq!(key::site_from_key("LOGIN_GITHUB_COM"), None);
        assert_eq!(key::site_from_key("LOGIN_GITHUB_COM_DEADBEEF"), None, "the account half is sixteen wide");
        assert_eq!(key::site_from_key("LOGIN__AB12CD34EF567890"), None, "no host to read back");
        assert_eq!(key::site_from_key("LOGIN_AB12CD34EF567890"), None, "a host slug is not a hash");
    }

    #[test]
    fn a_file_broker_hands_the_same_logins_to_the_next_run() {
        let dir = Dir::new("reopen");
        let key;
        {
            let s = InfisicalStore::new(FileBroker::open(dir.file()).unwrap());
            s.save_credential(&github()).unwrap();
            s.save_credential(&Credential::new("Bank", "https://bank.example/", "me", "pin", "")).unwrap();
            key = s.key_for(&github()).unwrap();
            assert_eq!(s.broker().path(), Some(dir.file().as_path()));
        }
        // The same file, read by a store that never held the map the first one wrote.
        let s = InfisicalStore::new(FileBroker::open(dir.file()).unwrap());
        assert_eq!(s.all().unwrap().len(), 2);
        assert_eq!(s.lookup_for_origin("https://github.com/")[0].password, "hunter2");
        assert_eq!(s.site_for_key(&key).as_deref(), Some("github.com"));

        // The file maps a key to the payload text a vault would hold, so the two are interchangeable.
        let vault = MemoryBroker::new();
        InfisicalStore::new(vault.clone()).save_credential(&github()).unwrap();
        let held: BTreeMap<String, String> =
            serde_json::from_str(&std::fs::read_to_string(dir.file()).unwrap()).unwrap();
        assert_eq!(held.get(&key), vault.get_secret(&key).unwrap().as_ref());

        // One file, no sibling left behind, and no password in the debug string.
        assert_eq!(names(&dir.0), ["vault.json".to_string()], "the write is a rename, not a leftover");
        let shown = format!("{:?}", s.broker());
        assert!(shown.contains("LOGIN_GITHUB_COM_") && !shown.contains("hunter2"), "{shown}");

        // A delete is as durable as a save, and a file that is not there yet is an empty vault.
        assert!(s.delete_credential(&github()).unwrap());
        let again = InfisicalStore::new(FileBroker::open(dir.file()).unwrap());
        assert_eq!(again.all().unwrap().len(), 1);
        assert_eq!(again.all().unwrap()[0].username, "me");
        assert!(!again.is_empty());
        assert!(InfisicalStore::new(FileBroker::open(dir.0.join("second.json")).unwrap()).is_empty());
    }

    #[test]
    fn an_import_lands_in_the_file_and_reads_back_from_it() {
        let dir = Dir::new("import");
        let s = InfisicalStore::new(FileBroker::open(dir.file()).unwrap());
        let report = s
            .import_google_csv(concat!(
                "name,url,username,password,note\r\n",
                "GitHub,github.com,octocat,hunter2,\r\n",
                "Bank,https://bank.example/,me,pin,work\r\n",
            ))
            .unwrap();
        assert_eq!((report.imported, report.skipped_invalid), (2, 0));
        // The next run reads the same two logins, offered on the same two sites.
        let next = InfisicalStore::new(FileBroker::open(dir.file()).unwrap());
        assert_eq!(next.all().unwrap().len(), 2);
        assert_eq!(next.lookup_for_origin("https://github.com/")[0].password, "hunter2");
        assert_eq!(next.lookup_for_origin("https://www.bank.example/")[0].username, "me");
        assert_eq!(next.site_for_key(&key::login_key("bank.example", "me")).as_deref(), Some("bank.example"));
    }

    #[test]
    fn an_ephemeral_vault_holds_logins_and_writes_no_file() {
        let dir = Dir::new("ephemeral");
        let s = InfisicalStore::new(FileBroker::ephemeral());
        assert!(s.is_empty());
        s.save_credential(&github()).unwrap();
        assert_eq!(s.all().unwrap().len(), 1);
        assert!(!s.is_empty());
        assert_eq!(s.broker().path(), None);
        // The directory it was not pointed at is still the directory it was not pointed at.
        assert!(names(&dir.0).is_empty());
    }

    #[test]
    fn a_file_that_is_not_a_vault_is_refused_and_left_exactly_as_it_was() {
        let dir = Dir::new("unreadable");
        let before = "this is somebody else's file, not a vault";
        std::fs::write(dir.file(), before).unwrap();
        let why = FileBroker::open(dir.file()).unwrap_err();
        assert!(why.contains("is not a vault file"), "{why}");
        assert_eq!(std::fs::read_to_string(dir.file()).unwrap(), before);
        assert_eq!(names(&dir.0), ["vault.json".to_string()]);
    }

    #[cfg(unix)]
    #[test]
    fn the_vault_file_is_its_owner_s_to_read() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Dir::new("mode");
        let s = InfisicalStore::new(FileBroker::open(dir.file()).unwrap());
        s.remember_login("https://github.com/", "octocat", "hunter2").unwrap();
        let mode = std::fs::metadata(dir.file()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "the file is made private, not widened afterwards");
    }

    /// The names in a directory, sorted, so a test can say what a write left behind.
    fn names(dir: &Path) -> Vec<String> {
        let mut out: Vec<String> =
            std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        out.sort();
        out
    }

    /// A directory of this test's own, taken away again when the test ends.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Dir {
            let path = std::env::temp_dir().join(format!("lucinanet-vault-test-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Dir(path)
        }

        fn file(&self) -> PathBuf {
            self.0.join(VAULT_NAME)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}
