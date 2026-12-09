// Each snippet arrives as runtime data (like a page script would), so it runs on the linked interpreter.
var cases = {
  klass: "class A { constructor(x){ this.x = x; } get d(){ return this.x * 2; } } class B extends A { m(){ return super.d + 1; } } return new B(20).m();",
  gen: "function* g(){ yield 1; yield 2; } var s = 0; for (var v of g()) s += v; return s;",
  asyncfn: "async function f(){ return 1; } return typeof f().then;",
  withstmt: "var o = {a: 41}; with (o) { return a + 1; }",
  arrows: "return [1,2,3].map(x => x * 2).reduce((a, b) => a + b, 0);",
  spread: "var a = [1,2]; var o = {...{p: 1}, q: 2}; return Math.max(...a) + o.p + o.q;",
  template: "var n = 4; return `n=${n * 10}`;",
  optional: "var o = null; return (o?.x ?? 7) + (o?.f?.() ?? 1);",
  regexp: "return 'a1b22'.replace(/\\d+/g, function(m){ return '[' + m + ']'; });",
  tryfin: "var r = []; try { throw new TypeError('t'); } catch (e) { r.push(e.name); } finally { r.push('f'); } return r.join();",
  closures: "var fs = []; for (let i = 0; i < 3; i++) fs.push(() => i); return fs.map(f => f()).join();",
  labelsw: "var r = 0; out: for (var i = 0; i < 5; i++) { switch (i) { case 3: break out; default: r += i; } } return r;",
  destruct: "var {a, b: [c, d = 5]} = {a: 1, b: [2]}; return a + c + d;",
  getter: "var o = Object.defineProperty({}, 'v', {get: function(){ return 9; }}); return o.v;",
  proxy: "var p = new Proxy({}, {get: function(t, k){ return k; }}); return p.hello;",
  evalnested: "return eval('1 + 2 * 3');",
  iife_umd: "var root = {}; (function(r, f){ r.L = f(); })(root, function(){ return {v: 42}; }); return root.L.v;",
  forin: "var o = {a:1, b:2}; var k = []; for (var p in o) k.push(p); return k.join();",
  newtarget: "function F(){ return new.target === F; } return new F() instanceof F;",
  symbols: "var s = Symbol('x'); var o = {}; o[s] = 3; return o[s] + Object.getOwnPropertySymbols(o).length;",
  json: "return JSON.stringify(JSON.parse('{\"a\":[1,{\"b\":null}]}'));",
  importmeta: "return typeof import('x');"
};
var argv = (typeof process !== "undefined" && process.argv) ? process.argv : [];
var keys = Object.keys(cases);
for (var i = 0; i < keys.length; i++) {
  var k = keys[i];
  var src = argv.length > 99 ? "" : cases[k];
  var out;
  try { out = String(new Function(src)()); } catch (e) { out = "THROW " + (e && e.name) + ": " + String(e && e.message).slice(0, 90); }
  console.log(k + " -> " + out);
}
