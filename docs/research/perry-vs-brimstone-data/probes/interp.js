// Runtime-sourced code goes to the linked AST interpreter; constant source is compiled ahead of time.
var B = "var s = 0; for (var i = 0; i < n; i++) { s = (s + i * 3) % 1000003; } return s;";
var O = "var a=[]; for (var i=0;i<n;i++) a.push({x:i, y:String(i)}); var s=0; for (var j=0;j<a.length;j++) if (a[j].y.length===5) s+=a[j].x; return s;";
var argv = (typeof process !== "undefined" && process.argv) ? process.argv : [];
var body = argv[2] === undefined ? B : argv[2];
var obody = (argv[3] === undefined ? O : argv[3]);
var dyn = new Function("n", body);
var t0 = Date.now(); var r1 = dyn(3e6); var t1 = Date.now();
function aot(n) { var s = 0; for (var i = 0; i < n; i++) { s = (s + i * 3) % 1000003; } return s; }
var r2 = aot(3e6); var t2 = Date.now();
console.log("dyn loop", r1, (t1 - t0) + "ms", "| static loop", r2, (t2 - t1) + "ms");
var o = new Function("n", obody);
var t3 = Date.now(); var r3 = o(2e5); console.log("dyn objects", r3, (Date.now() - t3) + "ms");
function aoto(n) { var a=[]; for (var i=0;i<n;i++) a.push({x:i, y:String(i)}); var s=0; for (var j=0;j<a.length;j++) if (a[j].y.length===5) s+=a[j].x; return s; }
var t4 = Date.now(); var r4 = aoto(2e5); console.log("static objects", r4, (Date.now() - t4) + "ms");
