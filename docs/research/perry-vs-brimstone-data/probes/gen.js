function* g() { var x = yield 1; yield x * 2; } var it = g(); it.next(); console.log(it.next(21).value, [...(function*(){yield 1; yield 2;})()].join(","));
