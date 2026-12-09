class A { #p = 1; static s = 2; get p() { return this.#p; } m() { return "A"; } } class B extends A { m() { return super.m() + "B"; } }
var b = new B(); B.prototype.m2 = function () { return 3; }; console.log(b.p, A.s, b.m(), b.m2(), b instanceof A);
