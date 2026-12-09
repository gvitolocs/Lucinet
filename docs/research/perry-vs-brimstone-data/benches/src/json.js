// Build a ~2 MB JSON text of nested records once, then JSON.parse +
// JSON.stringify it 20 times.

function mulberry32(seed) {
  var a = seed >>> 0;
  return function () {
    a |= 0; a = (a + 0x6D2B79F5) | 0;
    var t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

var t0 = Date.now();

var rand = mulberry32(0xBEEF);
var records = [];
for (var i = 0; i < 4000; i++) {
  var items = [];
  for (var j = 0; j < 8; j++) {
    items.push({
      sku: 'SKU-' + i + '-' + j,
      qty: Math.floor(rand() * 100),
      price: Math.floor(rand() * 100000) / 100,
      tags: ['a' + (j % 3), 'b' + (i % 5)]
    });
  }
  records.push({
    id: i,
    name: 'record-' + i,
    amount: Math.floor(rand() * 1000000),
    currency: 'USD',
    active: rand() > 0.5,
    meta: { created: 1700000000 + i, items: items }
  });
}
var text = JSON.stringify({ records: records });

var totalLen = 0;
var fieldSum = 0;
for (var round = 0; round < 20; round++) {
  var parsed = JSON.parse(text);
  var s = JSON.stringify(parsed);
  totalLen += s.length;
  for (var r = 0; r < parsed.records.length; r++) {
    fieldSum += parsed.records[r].amount + parsed.records[r].meta.items.length;
  }
}

var ms = Date.now() - t0;
console.log('RESULT json ' + (totalLen + fieldSum));
console.log('TIME json ' + ms);
