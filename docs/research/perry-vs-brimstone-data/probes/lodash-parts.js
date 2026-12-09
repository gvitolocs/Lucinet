import _ from "lodash";
var records = [];
for (var id = 0; id < 50000; id++) records.push({ id: id, group: id % 97, score: (id * 7919) % 1000, tags: ["tag" + (id % 13), "kind" + (id % 7)] });
var g = _.groupBy(records, "group"); var keys = Object.keys(g); var gs = keys.length; for (var k = 0; k < keys.length; k++) gs += g[keys[k]].length;
console.log("groupBy", gs);
var s = _.sortBy(records, function (r) { return -r.score; }); console.log("sortBy", s[0].id, s[s.length - 1].id, s.length);
var u = _.uniqBy(records, function (r) { return r.group * 100000 + (r.id % 50); }); console.log("uniqBy", u.length);
var c = _.chunk(records, 997); console.log("chunk", c.length, c[0].length);
var cl = _.cloneDeep(records.slice(0, 2000)); console.log("cloneDeep", cl.length, cl[1999].score, cl[1999].tags.length, cl[1999] !== records[1999]);
