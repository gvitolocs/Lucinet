var o = {}; for (var i = 0; i < 5; i++) o["k" + i] = i; delete o.k2; o[Symbol.iterator] = function* () { yield 9; };
console.log(JSON.stringify(o), [...o].join(","), Object.getOwnPropertyNames(o).length);
