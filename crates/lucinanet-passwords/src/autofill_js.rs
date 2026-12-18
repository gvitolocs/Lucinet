/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The two scripts the browser injects: the one that asks a page whether it has a login form, and the
//! one that types into it.
//!
//! Both walk the DOM with the *same* helpers, so the field detection reported is the field fill writes
//! to - no selector travels between the two calls to be stale by the time it arrives. The detection
//! script touches no credential and answers with JSON; the fill script is the only place a password is
//! ever turned into script text, and it can only be built with a [`Confirmation`].
//!
//! Filling is not submitting. The fill script sets two values and dispatches the events a page listens
//! for; it never calls `form.submit()`, never clicks the form's button, and never presses Enter. What the
//! person does next is theirs.

use std::fmt;

use serde::Deserialize;

use crate::credential::Credential;
use crate::origin;

/// What one login page looks like to the browser, as the detection script reports it.
///
/// Every field defaults, because the answer comes back from a page that could have replaced `JSON` with
/// anything: a report missing a field is a report about a form that is missing that thing, not a report
/// that cannot be read.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LoginForm {
    /// The page has a visible password input, which is what makes it a login page.
    pub password_form: bool,
    /// A field to put the account in was found next to it.
    pub account_field: bool,
    /// The form's own `action`, empty when it has one. Kept for the panel's text, not for matching: the
    /// address a form posts to is not the address that owns the password.
    pub form_action: String,
    pub has_submit: bool,
    /// A password input with no form around it: fillable, but nothing will send it, so the person has to
    /// press their own button.
    pub submit_outside_form: bool,
    /// The page is https, or http on this machine. A page that is not gets no offer at all.
    pub secure_origin: bool,
    /// `new-password` when the field is asking for a replacement rather than a secret, so the panel offers
    /// to generate instead of to fill.
    pub credential_type: String,
    /// Running inside a frame, where the credential that matches is the frame's origin, not the page's.
    pub in_frame: bool,
}

/// Proof that the person at the keyboard asked for this fill.
///
/// Nothing in this crate can see the dialog, so nothing here can check that you waited for it. The type
/// exists so the call site has to say it did: `fill_script(&c, Confirmation::user_confirmed())` in the
/// handler of a clicked menu item reads differently from a bare `fill_script(&c)` on the way to
/// `evaluate_script`, which is the line we do not want to cross by accident.
#[derive(Clone, Copy)]
pub struct Confirmation {
    _sealed: (),
}

impl Confirmation {
    /// Build this only where the user's own action has already been handled: the menu item, the prompt's
    /// confirm, the fill key. Not from a page load, not from a redirect, not from a timer.
    pub fn user_confirmed() -> Self {
        Confirmation { _sealed: () }
    }
}

impl fmt::Debug for Confirmation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Confirmation")
    }
}

const SCRIPT_OPEN: &str = "(function () {\n  'use strict';\n";
const SCRIPT_CLOSE: &str = "\n})();\n";

/// The shared walk: which field is the password and which one takes the account name.
const FIELD_HELPERS: &str = r##"
  // A field the person can see and we can type in. Anything the page hid is not what they are here to
  // fill, and a hidden password input is a tracker, not a login.
  function lucinaVisible(el) {
    if (el.disabled || el.readOnly || el.getAttribute("aria-hidden") === "true") { return false; }
    var rect = el.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) { return false; }
    var cs = window.getComputedStyle ? window.getComputedStyle(el) : null;
    if (!cs) { return true; }
    if (cs.display === "none" || cs.visibility === "hidden") { return false; }
    return parseFloat(cs.opacity || "1") !== 0;
  }
  function lucinaType(el) {
    return (el.getAttribute("type") || "text").toLowerCase();
  }
  function lucinaAutocomplete(el) {
    return (el.getAttribute("autocomplete") || "").toLowerCase();
  }
  // The page's own origin, checked there rather than trusting the URL we were handed: a frame can be
  // pointed somewhere else than the panel was told about.
  function lucinaOriginIsFillable() {
    var proto = (window.location.protocol || "").toLowerCase();
    if (proto === "https:") { return true; }
    if (proto !== "http:") { return false; }
    return lucinaIsLoopback((window.location.hostname || "").toLowerCase());
  }
  // Loopback is the one place plain http is still only readable by this machine. A name that merely
  // starts with 127. is not loopback - 127.example.com is somebody's website - so what follows has to
  // be an address and nothing else.
  function lucinaIsLoopback(host) {
    if (host === "localhost" || host.slice(-10) === ".localhost" || host === "[::1]") { return true; }
    if (host.indexOf("127.") !== 0) { return false; }
    var rest = host.slice(4);
    for (var i = 0; i < rest.length; i = i + 1) {
      var c = rest.charAt(i);
      if ((c < "0" || c > "9") && c !== ".") { return false; }
    }
    return rest.length > 0;
  }
  function lucinaPasswordField() {
    var inputs = document.querySelectorAll("input");
    for (var i = 0; i < inputs.length; i = i + 1) {
      if (lucinaType(inputs[i]) === "password" && lucinaVisible(inputs[i])) { return inputs[i]; }
    }
    return null;
  }
  // What a field is, by how much it says so: an autocomplete token or an e-mail type is the account,
  // a plain text box might be, and anything else is not ours to guess at.
  function lucinaAccountRank(el) {
    var ac = lucinaAutocomplete(el);
    if (ac === "username" || ac === "email") { return 3; }
    if (ac.indexOf("password") >= 0) { return 0; }
    var t = lucinaType(el);
    if (t === "email") { return 3; }
    if (t === "text") { return 2; }
    if (t === "tel") { return 1; }
    return 0;
  }
  function lucinaTypable(el) {
    var t = lucinaType(el);
    if (t === "password" || t === "hidden" || t === "submit" || t === "button" || t === "reset"
        || t === "checkbox" || t === "radio" || t === "file" || t === "image" || t === "range"
        || t === "color") { return false; }
    return lucinaVisible(el);
  }
  // The account field of this form: the strongest candidate nearest in front of the password input,
  // or the first typable field after it when the form asks for the account later. Fields of the form
  // only - a search box elsewhere on the page is not somebody's username.
  function lucinaAccountField(pass) {
    var scope = pass.form || document;
    var inputs = scope.querySelectorAll("input");
    var before = null;
    var beforeRank = 0;
    var after = null;
    var seenPass = false;
    for (var i = 0; i < inputs.length; i = i + 1) {
      var el = inputs[i];
      if (el === pass) { seenPass = true; continue; }
      if (!lucinaTypable(el)) { continue; }
      var rank = lucinaAccountRank(el);
      if (seenPass) {
        if (after === null && rank > 0) { after = el; }
      } else if (rank > 0 && rank >= beforeRank) {
        beforeRank = rank;
        before = el;
      }
    }
    return before || after;
  }
"##;

const DETECT_BODY: &str = r##"
  var pass = lucinaPasswordField();
  var account = pass ? lucinaAccountField(pass) : null;
  var form = pass && pass.form ? pass.form : null;
  var submit = null;
  if (form) {
    submit = form.querySelector('input[type="submit"], button[type="submit"], button:not([type])');
  }
  return JSON.stringify({
    passwordForm: pass !== null,
    accountField: account !== null,
    formAction: form && form.getAttribute("action") ? String(form.getAttribute("action")) : "",
    hasSubmit: submit !== null,
    submitOutsideForm: pass !== null && form === null,
    secureOrigin: lucinaOriginIsFillable(),
    credentialType: pass ? (lucinaAutocomplete(pass) === "new-password" ? "new-password" : "current-password") : "",
    inFrame: window.self !== window.top
  });
"##;

const FILL_BODY: &str = r##"
  // Types one value into one field and tells the page about it. The native accessor is used when the
  // page has not replaced it, so that a framework reading the value back sees ours; the plain
  // assignment is the fallback, and both are followed by the events a page listens for.
  function lucinaSetValue(el, value) {
    var set = false;
    try {
      var view = el.ownerDocument ? el.ownerDocument.defaultView : null;
      var desc = view && view.HTMLInputElement ? Object.getOwnPropertyDescriptor(view.HTMLInputElement.prototype, "value") : null;
      if (desc && typeof desc.set === "function") {
        desc.set.call(el, value);
        set = true;
      }
    } catch (err) {
      set = false;
    }
    if (!set) { el.value = value; }
    el.setAttribute("data-lucina-autofilled", "1");
    el.dispatchEvent(new Event("input", { bubbles: true }));
    el.dispatchEvent(new Event("change", { bubbles: true }));
  }
  if (!lucinaOriginIsFillable()) {
    return JSON.stringify({ filled: false, reason: "insecure-origin", submitted: false });
  }
  var pass = lucinaPasswordField();
  if (pass === null) {
    return JSON.stringify({ filled: false, reason: "no-password-field", submitted: false });
  }
  var account = lucinaAccountField(pass);
  if (account === null) {
    return JSON.stringify({ filled: false, reason: "no-account-field", submitted: false });
  }
  try { account.focus(); } catch (err) {}
  lucinaSetValue(account, lucinaAccount);
  lucinaSetValue(pass, lucinaSecret);
  // No submit, no click, no Enter key. The person presses their own button.
  return JSON.stringify({ filled: true, accountFilled: account !== null, submitted: false });
"##;

/// A `text` turned into a JS string literal, escaped so that nothing in it can end the literal, close the
/// tag it is wrapped in, or start a line of its own.
fn js_literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            // The two characters that end a JS line as well as being ordinary text elsewhere.
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            // < > & so a password holding `</script>` cannot close the element an embedder wraps this in.
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The script that asks a page whether it is showing a login form.
///
/// It reads, and returns `JSON.stringify` of a [`LoginForm`]. It is handed no credential, so it can be
/// run on every page load without anything to leak; the values it reports are only ever field shape and
/// the page's own origin.
pub fn detection_script() -> String {
    [SCRIPT_OPEN, FIELD_HELPERS, DETECT_BODY, SCRIPT_CLOSE].concat()
}

/// What the detection script answered, `None` when the answer was not a form report at all - a page that
/// overrode `JSON`, or a script that did not run.
///
/// Defaults make an empty object readable as a report about a formless page, and an empty object is what
/// anything reads as, so the password answer is what says a report was written: text that does not give
/// one is not a report, whichever spelling of the field it used.
pub fn parse_detection(answer: &str) -> Option<LoginForm> {
    let text = answer.trim();
    // An embedder that read the JS value back through JSON got a string containing the object.
    let unwrapped = serde_json::from_str::<String>(text).unwrap_or_else(|_| text.to_string());
    let report: serde_json::Value = serde_json::from_str(&unwrapped).ok()?;
    let fields = report.as_object()?;
    if !(fields.contains_key("passwordForm") || fields.contains_key("password_form")) {
        return None;
    }
    serde_json::from_value(report).ok()
}

/// The script that fills `credential` into the page's login form.
///
/// The password is in the returned text, because there is no other way to put it in the page: so this
/// string is a secret. Build it at the moment of the fill, hand it straight to the embedder's script
/// call, and do not log it, keep it or write it to a file. The page itself is not trusted with it beyond
/// the two field values, which is why the fill only ever happens on an origin
/// [`crate::credential_matches`] approved, on a page the script re-checks is https or loopback, and only
/// with a [`Confirmation`] that the person asked.
///
/// A credential with no address this crate can load is never filled: there is no page it belongs on, so
/// the script says so and carries neither the username nor the secret it was handed.
pub fn fill_script(credential: &Credential, confirmation: Confirmation) -> String {
    // The argument is the gate. Nothing here can see the dialog the person answered, so the type having
    // been built is all the check there is - see [`Confirmation`].
    let _ = confirmation;
    if origin::normalized_host(&credential.url).is_none() {
        let refusal = format!(
            "  return JSON.stringify({{ filled: false, reason: {}, submitted: false }});\n",
            js_literal("this saved login has no loadable address")
        );
        return [SCRIPT_OPEN, FIELD_HELPERS, refusal.as_str(), SCRIPT_CLOSE].concat();
    }
    let values = format!(
        "  var lucinaAccount = {};\n  var lucinaSecret = {};\n",
        js_literal(&credential.username),
        js_literal(&credential.password)
    );
    [SCRIPT_OPEN, FIELD_HELPERS, values.as_str(), FILL_BODY, SCRIPT_CLOSE].concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn confirmed() -> Confirmation {
        Confirmation::user_confirmed()
    }

    /// The two scripts find the fields the same way, the detection one only reads, and the fill one types the
    /// values and fires the events a site listens for — and neither of them reaches the page's own submit button.
    #[test]
    fn the_scripts_read_the_fields_and_never_reach_the_page_s_button() {
        let detect = detection_script();
        assert!(detect.contains("input"));
        assert!(detect.contains("\"password\""));
        assert!(detect.contains("passwordForm"));
        assert!(detect.contains("JSON.stringify"));
        assert!(detect.contains("lucinaVisible"));
        // Reading only: it cannot write a value or send a form.
        for forbidden in ["lucinaSetValue", ".value =", "submit(", ".click(", "eval(", "innerHTML"] {
            assert!(!detect.contains(forbidden), "{forbidden}");
        }

        let fill = fill_script(&Credential::new("GitHub", "https://github.com/", "octocat", "hunter2", ""), confirmed());
        for helper in ["lucinaPasswordField", "lucinaAccountField", "lucinaOriginIsFillable"] {
            assert!(detect.contains(helper) && fill.contains(helper), "{helper}");
        }
        assert!(fill.contains("hunter2"), "the value has to be in the script to be typed");
        assert!(fill.contains("octocat"));
        assert!(fill.contains("new Event(\"input\", { bubbles: true })"));
        assert!(fill.contains("new Event(\"change\", { bubbles: true })"));
        assert!(fill.contains("lucinaSetValue"));
        // The line this module must not cross.
        for forbidden in ["form.submit()", ".submit(", "click(", "type=\"submit\"", "KeyboardEvent(\"Enter"] {
            assert!(!fill.contains(forbidden), "fill script reaches the page's button via {forbidden}");
        }
        assert!(fill.contains("submitted: false"));
        assert!(fill.contains("lucinaOriginIsFillable()"));
    }

    /// A credential is only put into script text on request. The detection script never sees one, so a page cannot
    /// get a password from the probe, and a login with no loadable address fills nothing and carries neither the
    /// account nor the secret it was handed.
    #[test]
    fn a_credential_is_only_put_into_script_text_on_request() {
        assert!(!detection_script().contains("lucinaSecret"));
        assert!(fill_script(&Credential::new("", "https://x.com/", "", "sekret", ""), confirmed()).contains("sekret"));

        // There is no page this could be offered on, so the script says so.
        let stray = Credential::new("GitHub", "android://com.example/alice", "octocat", "hunter2", "");
        let js = fill_script(&stray, confirmed());
        assert!(js.contains("no loadable address"), "{js}");
        assert!(js.contains("submitted: false"), "{js}");
        assert!(!js.contains("octocat"), "{js}");
        assert!(!js.contains("hunter2"), "{js}");
        assert!(!js.contains("android"), "{js}");
        // The same entry with a real address is filled, so it was the address that stopped it.
        let real = Credential::new("GitHub", "github.com", "octocat", "hunter2", "");
        assert!(fill_script(&real, confirmed()).contains("hunter2"));
    }

    /// A password cannot escape the literal it is written into. Script and line-breaking characters are
    /// neutralised, a hostile value arrives as exactly one assignment line, and nothing was broken out of.
    #[test]
    fn a_password_cannot_escape_the_literal_it_is_written_into() {
        let hostile = "\"};alert(1);var x = {\"";
        let js = fill_script(&Credential::new("", "https://x.com/", "a", hostile, ""), confirmed());
        // The body of the literal, quotes and all, is escaped rather than ended by them.
        assert!(js.contains("\\\"};alert(1);var x = {\\\""), "{js}");
        let lit = js_literal(hostile);
        assert!(lit.starts_with('"') && lit.ends_with('"'));
        // Two delimiters and nothing else unquoted: the escaped quotes are each preceded by a backslash.
        let bare = lit.replace("\\\"", "");
        assert_eq!(bare.matches('"').count(), 2, "{lit}");
        assert!(bare.starts_with('"') && bare.ends_with('"'), "{bare}");

        let nasty = "</script>\n\r\t\u{2028}\u{2029}&<>a";
        let lit = js_literal(nasty);
        assert!(!lit.contains('\n'), "{lit}");
        assert!(!lit.contains("</script>"), "{lit}");
        assert!(!lit.contains('<') && !lit.contains('>') && !lit.contains('&'), "{lit}");
        assert!(!lit.chars().any(|c| (c as u32) < 0x20), "{lit}");
        assert!(lit.contains("\\u2028") && lit.contains("\\u2029"));
        assert!(lit.contains("\\u003c"));
        // A control character below the printable range is a number, not a byte of script.
        assert!(js_literal("a\u{1}b").contains("\\u0001"));
        assert!(js_literal("back\\slash").contains("\\\\"));
        assert_eq!(js_literal("plain"), "\"plain\"");
        assert_eq!(js_literal("unicode ✓"), "\"unicode ✓\"");

        let username = "\");alert(document.domain);//";
        let password = "x\"+\"y";
        let js = fill_script(&Credential::new("n", "https://x.com/", username, password, ""), confirmed());
        // Each value occupies exactly one assignment line, ending in the statement's own `";`, and the
        // text on it is the literal this module's own escaper produced - nothing was broken out of.
        let lines: Vec<&str> = js.lines().map(str::trim).filter(|l| l.starts_with("var lucina")).collect();
        assert_eq!(
            lines,
            vec![
                format!("var lucinaAccount = {};", js_literal(username)),
                format!("var lucinaSecret = {};", js_literal(password)),
            ]
        );
        assert!(js_literal(username).ends_with("//\"") && js_literal(password).ends_with('\"'));
    }

    /// A form report reads from both shapes of answer the page can give — a raw object and the same object
    /// wrapped as a JSON string — and anything that is not one is not a login page. A missing field is absent,
    /// never assumed.
    #[test]
    fn a_form_report_reads_from_both_shapes_of_answer() {
        let raw = r#"{"passwordForm":true,"accountField":true,"formAction":"/login","hasSubmit":true,"submitOutsideForm":false,"secureOrigin":true,"credentialType":"current-password","inFrame":false}"#;
        let parsed = parse_detection(raw).expect("raw object");
        assert!(parsed.password_form && parsed.account_field && parsed.secure_origin);
        assert_eq!(parsed.form_action, "/login");
        assert_eq!(parsed.credential_type, "current-password");
        assert!(!parsed.in_frame);

        // The same report read back through JS, which wraps it as a JSON string.
        let wrapped = serde_json::to_string(raw).unwrap();
        assert_eq!(parse_detection(&wrapped), Some(parsed));

        for garbage in ["", "null", "undefined", "\"\"", "{}", "[]", "42", "{not json"] {
            assert_eq!(parse_detection(garbage), None, "{garbage}");
        }

        let f = parse_detection(r#"{"passwordForm":true}"#).expect("minimal");
        assert!(f.password_form);
        assert!(!f.account_field);
        assert_eq!(f.form_action, "");
    }
}
