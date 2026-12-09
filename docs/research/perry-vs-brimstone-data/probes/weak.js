var wm = new WeakMap(); var k = {}; wm.set(k, 1); var ws = new WeakRef(k); var fr = new FinalizationRegistry(function () {}); console.log(wm.get(k), ws.deref() === k, typeof fr.register);
