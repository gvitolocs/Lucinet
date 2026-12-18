/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The Infisical secret key a login is stored under: `LOGIN_<HOST_SLUG>_<USER_HASH>`.
//!
//! One key per (site, account), so saving the same login twice updates it instead of piling up a
//! second copy, and two accounts on one site sit side by side. The key holds the host and no
//! password, but it does carry the account name in its payload under the same key, and the host is
//! itself information about the user, so a key is written to a vault that may be logged: the name is
//! hashed rather than slugged. The hash is FNV-1a, which is a stable, collision-resistant-enough
//! identity for a key and is not a secret - Infisical's own encryption of the payload is what keeps
//! the account name private.

/// Every key this crate owns in the project starts with this; anything else in the project belongs to
/// something else and is left alone.
pub(crate) const KEY_PREFIX: &str = "LOGIN_";

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// How wide [`user_hash`] is, which is what tells a key's account half from a host slug when a key is read
/// back - see [`site_from_key`].
const USER_HASH_LEN: usize = 16;

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = FNV_OFFSET;
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

/// A host as an Infisical key segment: upper case, and every character a key cannot hold - a dot, an
/// IPv6 colon, a punycode or IDNA boundary - turned into `_`, with runs collapsed and the ends trimmed.
/// `accounts.google.com` becomes `ACCOUNTS_GOOGLE_COM`.
///
/// DNS labels cannot hold `_`, so the mapping costs nothing for the hosts that matter; an underscore
/// that does arrive from a malformed URL is folded with the others.
pub fn host_slug(host: &str) -> String {
    let mut out = String::new();
    // Seeded true so a host that opens with a non-key character does not gain a leading underscore.
    let mut after_separator = true;
    for c in host.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_uppercase());
            after_separator = false;
        } else if !after_separator {
            out.push('_');
            after_separator = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() {
        out.push_str("HOST");
    }
    out
}

/// The account half of the key: sixteen upper-case hex characters over the trimmed, case-folded username,
/// so the same account written `Alice`, `alice` or `alice ` lands on one key. An empty username still
/// hashes, to a fixed key, which is what a site with no account name needs. Upper case so that a whole key
/// is the one shape a vault name can be asked to hold: letters, digits and `_`.
pub fn user_hash(username: &str) -> String {
    let normalized = username.trim().to_lowercase();
    format!("{:01$X}", fnv1a64(normalized.as_bytes()), USER_HASH_LEN)
}

/// The whole key for a host and a username. Takes a host, not a URL: [`crate::origin::host_of`] has
/// already settled the scheme, the port and the `www.`.
pub fn login_key(host: &str, username: &str) -> String {
    format!("{KEY_PREFIX}{}_{}", host_slug(host), user_hash(username))
}

/// The site a key was made from, as far as a key can be read back: `LOGIN_GITHUB_COM_AB12CD34EF567890`
/// is `github.com`, so a listing can name the site without opening the secret under it.
///
/// This is the slug undone, not the host recovered: an underscore that came from something other than a
/// dot comes back as a dot, which is why the payload carries the site itself and only the account half is
/// cut from the end (it is fixed width, so a host with dots in it splits in the right place). `None`
/// answers a key that is not this shape, which is a key this crate did not write.
pub fn site_from_key(key: &str) -> Option<String> {
    let (slug, hash) = key.strip_prefix(KEY_PREFIX)?.rsplit_once('_')?;
    if hash.len() != USER_HASH_LEN || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let host = slug.to_lowercase().replace('_', ".");
    (!host.is_empty()).then_some(host)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The host half of the key: upper snake case, separators never repeated and never at an edge, an IP address
    /// still making a key, and a non-ASCII host degrading to separators rather than breaking it.
    #[test]
    fn host_slug_is_upper_snake_case_and_never_repeats_a_separator() {
        assert_eq!(host_slug("accounts.google.com"), "ACCOUNTS_GOOGLE_COM");
        assert_eq!(host_slug("GitHub.com"), "GITHUB_COM");
        assert_eq!(host_slug("example.org:8443"), "EXAMPLE_ORG_8443");
        assert_eq!(host_slug("a..b"), "A_B");
        assert_eq!(host_slug("-x-"), "X");
        assert_eq!(host_slug("..."), "HOST");
        assert_eq!(host_slug(""), "HOST");
        assert_eq!(host_slug("127.0.0.1"), "127_0_0_1");
        assert_eq!(host_slug("[::1]"), "1");
        // Punycode arrives as xn--, so the accent only ever shows as a separator.
        assert_eq!(host_slug("xn--mnchen-3ya.de"), "XN_MNCHEN_3YA_DE");
        assert_eq!(host_slug("münchen.de"), "M_NCHEN_DE");
    }

    /// The user half: stable, case-insensitive, trimmed, sixteen hex digits — and an empty username still hashes
    /// rather than producing a key that collides with a real one.
    #[test]
    fn user_hash_is_stable_and_case_insensitive() {
        assert_eq!(user_hash("alice"), user_hash("Alice"));
        assert_eq!(user_hash("  alice "), user_hash("alice"));
        assert_ne!(user_hash("alice"), user_hash("bob"));
        assert_eq!(user_hash("alice").len(), 16);
        assert!(user_hash("alice").bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(user_hash(""), format!("{:016X}", FNV_OFFSET));
    }

    /// The whole key: deterministic, prefixed, and differing between two accounts on one site and between one
    /// account on two sites.
    #[test]
    fn the_key_is_deterministic_and_prefixed() {
        let a = login_key("github.com", "alice");
        assert_eq!(a, login_key("github.com", "Alice"));
        assert_eq!(a, format!("LOGIN_GITHUB_COM_{}", user_hash("alice")));
        assert!(a.starts_with(KEY_PREFIX));
        assert!(a.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'));
        assert_ne!(login_key("github.com", "alice"), login_key("github.com", "bob"));
        assert_ne!(login_key("github.com", "alice"), login_key("gitlab.com", "alice"));
    }
}
