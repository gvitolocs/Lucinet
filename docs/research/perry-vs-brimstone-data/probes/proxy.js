var p = new Proxy({}, { get: function (t, k) { return "got:" + String(k); }, has: function () { return true; } });
console.log(p.foo, "zz" in p);
