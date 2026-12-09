var o = { _v: 1, get v() { return this._v * 2; }, set v(x) { this._v = x; } };
o.v = 21; Object.defineProperty(o, "w", { get: function () { return 99; }, enumerable: false });
console.log(o.v, o.w, Object.keys(o).join(","));
