async function f() { await null; return 42; } f().then(function (v) { console.log("async", v); });
Promise.resolve(1).then(function () { console.log("micro"); }); setTimeout(function () { console.log("timeout"); }, 0); console.log("sync");
