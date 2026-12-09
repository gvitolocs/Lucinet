function f() { arguments[0] = 9; return Array.prototype.slice.call(arguments).join(",") + ":" + arguments.length; } console.log(f(1, 2, 3));
