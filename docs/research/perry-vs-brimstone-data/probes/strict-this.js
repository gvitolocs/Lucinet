function f() { return typeof this; } function g() { "use strict"; return typeof this; } console.log(f(), g(), f.call(5), g.call(5));
