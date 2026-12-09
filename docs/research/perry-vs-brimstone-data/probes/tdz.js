try { (function () { x; let x = 1; })(); } catch (e) { console.log(e instanceof ReferenceError, e.constructor.name); }
try { null.f(); } catch (e) { console.log(e instanceof TypeError); }
