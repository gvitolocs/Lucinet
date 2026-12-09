// Verification harness for the generated autofill JS. Not part of the crate: the lane forbids cargo, so
// the script text is extracted from the raw string literals in src/autofill_js.rs and run here against a
// fake DOM.
import { readFileSync } from 'node:fs';

const src = readFileSync(new URL('../src/autofill_js.rs', import.meta.url), 'utf8');

function grab(name) {
  // Rust closes a raw string as `"` + the same hashes it opened with: r##" ... "##
  const re = new RegExp('const ' + name + ': &str = r(#{0,3})"([\\s\\S]*?)"\\1;');
  const m = re.exec(src);
  if (!m) throw new Error('missing constant ' + name);
  return m[2];
}

const OPEN = src.match(/const SCRIPT_OPEN: &str = "([^"]*)";/)[1].replace(/\\n/g, '\n');
const CLOSE = src.match(/const SCRIPT_CLOSE: &str = "([^"]*)";/)[1].replace(/\\n/g, '\n');
const HELP = grab('FIELD_HELPERS');
const DETECT = grab('DETECT_BODY');
const FILL = grab('FILL_BODY');

// Mirrors js_literal in src/autofill_js.rs, so the harness builds what Rust would build.
function jsLit(text) {
  let out = '"';
  for (const c of text) {
    const cp = c.codePointAt(0);
    if (c === '"') out += '\\"';
    else if (c === '\\') out += '\\\\';
    else if (c === '\n') out += '\\n';
    else if (c === '\r') out += '\\r';
    else if (c === '\t') out += '\\t';
    else if (c === '\u2028') out += '\\u2028';
    else if (c === '\u2029') out += '\\u2029';
    else if (c === '<') out += '\\u003c';
    else if (c === '>') out += '\\u003e';
    else if (c === '&') out += '\\u0026';
    else if (cp < 0x20) out += '\\u' + cp.toString(16).padStart(4, '0');
    else out += c;
  }
  return out + '"';
}

const detectScript = OPEN + HELP + DETECT + CLOSE;
const fillScript = (account, secret) =>
  OPEN + HELP + `  var lucinaAccount = ${jsLit(account)};\n  var lucinaSecret = ${jsLit(secret)};\n` + FILL + CLOSE;
const refuseScript = OPEN + HELP +
  `  return JSON.stringify({ filled: false, reason: ${jsLit('this saved login has no loadable address')}, submitted: false });\n` + CLOSE;

function makeEl(tag, attrs = {}, extra = {}) {
  const el = {
    tagName: tag,
    attrs,
    style: extra.style || {},
    rect: extra.rect || { width: 120, height: 24 },
    value: extra.value ?? '',
    events: [],
    focusCalls: 0,
    form: extra.form ?? null,
    _kids: extra.kids || [],
    getAttribute(k) { return k in this.attrs ? String(this.attrs[k]) : null; },
    setAttribute(k, v) { this.attrs[k] = String(v); },
    getBoundingClientRect() { return this.rect; },
    addEventListener() {},
    dispatchEvent(e) { this.events.push(e.type); return true; },
    focus() { this.focusCalls += 1; },
    querySelectorAll: (sel) => select(el._kids, sel),
    querySelector: (sel) => select(el._kids, sel)[0] || null,
  };
  return el;
}

function select(nodes, sel) {
  if (sel === 'input') return nodes.filter((n) => n.tagName === 'INPUT');
  if (sel.includes('submit')) {
    return nodes.filter((n) => n.tagName === 'BUTTON' && !('type' in n.attrs))
      .concat(nodes.filter((n) => n.attrs.type === 'submit'));
  }
  return nodes;
}

function evaluate(script, nodes, opts = {}) {
  const win = {
    location: { protocol: opts.proto || 'https:', hostname: opts.host || 'example.com' },
    getComputedStyle: (el) => el.style,
    HTMLInputElement: opts.nativeAccessor ? InputCtor : undefined,
  };
  win.self = win;
  win.top = opts.inFrame ? {} : win;
  const doc = {
    querySelectorAll: (sel) => select(nodes, sel),
    querySelector: (sel) => select(nodes, sel)[0] || null,
  };
  // A real element reaches its window; the fill script uses that to find the native value accessor.
  for (const n of nodes) n.ownerDocument = { defaultView: win };
  class Event {
    constructor(type, init) { this.type = type; Object.assign(this, init || {}); }
  }
  // The script is an IIFE expression; hand it back as its completion value.
  const fn = new Function('window', 'document', 'Event', 'return ' + script.trim());
  return fn(win, doc, Event);
}

// A stand-in for the browser's own accessor, so the native-setter branch is exercised too.
let nativeWrites = 0;
class InputCtor {}
const InputDesc = {
  set(v) { nativeWrites += 1; this._native = v; },
  get() { return this._native; },
};
Object.defineProperty(InputCtor.prototype, 'value', InputDesc);

let failures = 0;
function check(name, cond, detail) {
  if (cond) console.log('ok   ' + name);
  else { failures += 1; console.log('FAIL ' + name + (detail ? '  -> ' + detail : '')); }
}

// 1. a normal login page
const form1 = makeEl('FORM', { action: '/login' });
const user = makeEl('INPUT', { type: 'text', autocomplete: 'username' }, { form: form1 });
const pass = makeEl('INPUT', { type: 'password', autocomplete: 'current-password' }, { form: form1 });
form1._kids = [user, pass];
let r = JSON.parse(evaluate(detectScript, [user, pass, form1]));
check('detects a login form', r.passwordForm === true && r.accountField === true, JSON.stringify(r));
check('reports the action and the submit', r.formAction === '/login' && r.hasSubmit === false, JSON.stringify(r));
check('current-password is a fill, not a generation', r.credentialType === 'current-password', JSON.stringify(r));
check('top frame is not a frame', r.inFrame === false);

// 2. no password field at all
r = JSON.parse(evaluate(detectScript, [makeEl('INPUT', { type: 'text' })]));
check('a page with no password input is not a login page', r.passwordForm === false && r.accountField === false, JSON.stringify(r));

// 3. hidden password input: a tracker, not a login
const hidden = makeEl('INPUT', { type: 'password' }, { style: { display: 'none' } });
r = JSON.parse(evaluate(detectScript, [hidden]));
check('a display:none password input is ignored', r.passwordForm === false, JSON.stringify(r));
const zero = makeEl('INPUT', { type: 'password' }, { rect: { width: 0, height: 0 } });
r = JSON.parse(evaluate(detectScript, [zero]));
check('a zero-sized password input is ignored', r.passwordForm === false, JSON.stringify(r));
const aria = makeEl('INPUT', { type: 'password', 'aria-hidden': 'true' });
r = JSON.parse(evaluate(detectScript, [aria]));
check('an aria-hidden password input is ignored', r.passwordForm === false, JSON.stringify(r));

// 4. origins
r = JSON.parse(evaluate(detectScript, [user, pass, form1], { proto: 'http:', host: 'example.com' }));
check('a plain http page is not fillable', r.secureOrigin === false, JSON.stringify(r));
r = JSON.parse(evaluate(detectScript, [user, pass], { proto: 'http:', host: 'localhost' }));
check('http on localhost is fillable', r.secureOrigin === true, JSON.stringify(r));
r = JSON.parse(evaluate(detectScript, [user, pass], { proto: 'http:', host: 'app.localhost' }));
check('http on a named dev host is fillable', r.secureOrigin === true, JSON.stringify(r));
r = JSON.parse(evaluate(detectScript, [user, pass], { proto: 'http:', host: '127.0.0.1' }));
check('http on loopback is fillable', r.secureOrigin === true, JSON.stringify(r));
r = JSON.parse(evaluate(detectScript, [user, pass], { proto: 'file:', host: '' }));
check('file: is not fillable', r.secureOrigin === false, JSON.stringify(r));
// A name that merely starts with the loopback prefix is somebody's website, not this machine.
r = JSON.parse(evaluate(detectScript, [user, pass], { proto: 'http:', host: '127.example.com' }));
check('a host name beginning 127. is not loopback', r.secureOrigin === false, JSON.stringify(r));
r = JSON.parse(evaluate(detectScript, [user, pass], { proto: 'http:', host: '127.0.0.53' }));
check('any address in 127/8 is loopback', r.secureOrigin === true, JSON.stringify(r));
r = JSON.parse(evaluate(detectScript, [user, pass], { proto: 'http:', host: 'notlocalhost' }));
check('a name ending in the letters localhost is not localhost', r.secureOrigin === false, JSON.stringify(r));
r = JSON.parse(evaluate(detectScript, [user, pass], { proto: 'http:', host: '[::1]' }));
check('http on the IPv6 loopback is fillable', r.secureOrigin === true, JSON.stringify(r));

// 5. in a frame
r = JSON.parse(evaluate(detectScript, [user, pass, form1], { inFrame: true }));
check('frame is reported', r.inFrame === true, JSON.stringify(r));

// 6. new-password asks to generate
const np = makeEl('INPUT', { type: 'password', autocomplete: 'new-password' });
r = JSON.parse(evaluate(detectScript, [np]));
check('new-password is reported as such', r.credentialType === 'new-password', JSON.stringify(r));

// 7. the fill writes both fields and fires only input/change
user.events = []; pass.events = []; user.value = ''; pass.value = ''; user.focusCalls = 0;
let out = JSON.parse(evaluate(fillScript('octocat', 'hunter2'), [user, pass, form1]));
check('fill reports filled', out.filled === true && out.submitted === false, JSON.stringify(out));
check('fill writes the account and the secret', user.value === 'octocat' && pass.value === 'hunter2', user.value + '/' + pass.value);
check('fill marks the fields', pass.attrs['data-lucina-autofilled'] === '1');
check('fill dispatches input then change only', JSON.stringify(user.events) === '["input","change"]' && JSON.stringify(pass.events) === '["input","change"]', JSON.stringify(pass.events));
check('fill focuses the account field', user.focusCalls === 1);
check('fill never submits', form1.submitted === undefined);

// 8. the native accessor branch
const nu = makeEl('INPUT', { type: 'email', autocomplete: 'username' }, { form: form1 });
const npx = makeEl('INPUT', { type: 'password' }, { form: form1 });
form1._kids = [nu, npx];
nativeWrites = 0;
out = JSON.parse(evaluate(fillScript('a@b.c', 'pw'), [nu, npx, form1], { nativeAccessor: true }));
check('native setter is used when present', nativeWrites === 2 && npx._native === 'pw', 'nativeWrites=' + nativeWrites);

// 9. no account field
const lonely = makeEl('INPUT', { type: 'password' });
out = JSON.parse(evaluate(fillScript('octocat', 'hunter2'), [lonely]));
check('refuses to fill a lone password field', out.filled === false && out.reason === 'no-account-field' && out.submitted === false, JSON.stringify(out));

// 10. insecure origin refuses before anything is written
const u2 = makeEl('INPUT', { type: 'text', autocomplete: 'username' });
const p2 = makeEl('INPUT', { type: 'password' });
out = JSON.parse(evaluate(fillScript('octocat', 'hunter2'), [u2, p2], { proto: 'http:', host: 'example.com' }));
check('refuses on an insecure origin', out.filled === false && out.reason === 'insecure-origin' && out.submitted === false, JSON.stringify(out));
check('nothing was written on an insecure origin', u2.value === '' && p2.value === '');

// 11. the no-address refusal
out = JSON.parse(evaluate(refuseScript, []));
check('a login with no address reports why and submits nothing',
  out.filled === false && out.reason === 'this saved login has no loadable address' && out.submitted === false, JSON.stringify(out));

// 12. hostile values still arrive as exactly themselves
const nasty = 'a"b\\c</script>\n\r\t\u2028\u2029&<>x\u0001';
const hu = makeEl('INPUT', { type: 'text', autocomplete: 'username' });
const hp = makeEl('INPUT', { type: 'password' });
out = JSON.parse(evaluate(fillScript(nasty, nasty), [hu, hp]));
check('a hostile password survives the literal intact', hp.value === nasty, JSON.stringify(hp.value));
check('a hostile username survives the literal intact', hu.value === nasty);
check('the hostile fill still does not submit', out.submitted === false && out.filled === true, JSON.stringify(out));

// 13. structural guarantees about the script text
for (const [name, js] of [['detect', detectScript], ['fill', fillScript('u', 'p')], ['refuse', refuseScript]]) {
  const count = (js.match(/\{/g) || []).length;
  const open = (js.match(/\(/g) || []).length;
  const close = (js.match(/\)/g) || []).length;
  check(name + ': braces balanced', (js.match(/}/g) || []).length === count);
  check(name + ': parens balanced', open === close, open + ' vs ' + close);
  check(name + ': is an IIFE', js.trimStart().startsWith('(function ()') && js.includes('})();'));
  check(name + ": no 'use strict' lost", js.includes("'use strict'"));
  check(name + ': no eval/newFunction/innerHTML', !/eval\(|new Function|innerHTML|outerHTML|insertAdjacent/.test(js), '');
  check(name + ': no form submit or click', !/form\.submit\(|\.submit\(|\.click\(|dispatchEvent\(new (Mouse|Pointer|Keyboard)/.test(js), '');
  check(name + ': returns JSON', js.includes('JSON.stringify'));
}
check('detection holds no credential slot', !detectScript.includes('lucinaSecret') && !detectScript.includes('lucinaSetValue'));
check('the two scripts share the field walk', ['lucinaPasswordField', 'lucinaAccountField', 'lucinaVisible', 'lucinaAccountRank'].every((h) => detectScript.includes('function ' + h) && fillScript('a', 'b').includes('function ' + h)));

console.log(failures === 0 ? '\nALL PASS' : '\n' + failures + ' FAILURES');
process.exit(failures === 0 ? 0 : 1);
