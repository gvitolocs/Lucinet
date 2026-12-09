var src = process.argv[2] || "1+1";
var t0 = Date.now();
console.log(eval(src));
var f = new Function("n", process.argv[3] || "return n");
console.log(f(5));
var s = 0; var g = new Function("n", "var s=0; for (var i=0;i<n;i++) s+=i; return s;");
var t1 = Date.now(); console.log(g(3e7)); console.log("loop ms", Date.now() - t1);
function h(n){ var s=0; for (var i=0;i<n;i++) s+=i; return s;}
var t2 = Date.now(); console.log(h(3e7)); console.log("aot loop ms", Date.now() - t2);
