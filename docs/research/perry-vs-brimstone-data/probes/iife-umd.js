(function (root, factory) { if (typeof define === "function" && define.amd) define([], factory); else if (typeof module === "object" && module.exports) module.exports = factory(); else root.Lib = factory(); })(this || globalThis, function () { return { v: 42 }; });
console.log(typeof module === "object" ? module.exports.v : globalThis.Lib.v);
