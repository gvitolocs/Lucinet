var reIsNative = RegExp('^' + Function.prototype.toString.call(Object.prototype.hasOwnProperty).replace(/[\\^$.*+?()[\]{}|]/g, '\\$&').replace(/hasOwnProperty|(function).*?(?=\\\()| for .+?(?=\\\])/g, '$1.*?') + '$');
console.log("native Set", reIsNative.test(Function.prototype.toString.call(Set)), "Map", reIsNative.test(Function.prototype.toString.call(Map)), "create", reIsNative.test(Function.prototype.toString.call(Object.create)));
var arr = []; arr[1] = -0; var st = new Set(arr); var out = []; st.forEach(function (v) { out.push(v); }); console.log("set -0", 1 / out[1]);
var s = new Set(); var n = 0; for (var i = 0; i < 50000; i++) { var k = (i % 97) * 100000 + (i % 50); if (!s.has(k)) { s.add(k); n++; } } console.log("set uniq", n, s.size);
var m = new Map(); for (var j = 0; j < 1000; j++) m.set(j % 7, j); console.log("map", m.size, m.get(3));
var h = Object.create(null); for (var q = 0; q < 1000; q++) h[(q % 7) * 100000 + (q % 5)] = true; console.log("hash keys", Object.keys(h).length, 300002 in h);
var arrc = [1, 2, 3, 2, 1]; var seen = []; var res = []; for (var w = 0; w < arrc.length; w++) { if (seen.indexOf(arrc[w]) === -1) { seen.push(arrc[w]); res.push(arrc[w]); } } console.log("indexOf uniq", res.join());
