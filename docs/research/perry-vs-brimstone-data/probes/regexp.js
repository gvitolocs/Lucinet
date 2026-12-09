var re = new RegExp("(\\d+)-(?<w>\\w+)", "g"); var s = "12-ab 34-cd"; var m; var out = []; while ((m = re.exec(s))) out.push(m[1] + m.groups.w);
console.log(out.join(","), "aXbX".replace(/x/gi, function (c) { return c.toLowerCase(); }), /(?<=a)b/.test("ab"));
