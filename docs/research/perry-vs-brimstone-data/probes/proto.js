function A() {} A.prototype.f = function () { return 1; };
var a = new A(); A.prototype.f = function () { return 42; };
Object.setPrototypeOf(a, { f: function () { return 7; } });
console.log(a.f(), Object.getPrototypeOf(a) !== A.prototype);
