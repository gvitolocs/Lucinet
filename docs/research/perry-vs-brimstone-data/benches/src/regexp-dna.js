// RegExp-DNA style workload on a generated 500 KB sequence: count 3-mer
// variants, then run regex replacements. Whole pass repeated for runtime.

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

var rand = mulberry32(0xD1A);
var bases = 'ACGT';
var parts = [];
for (var i = 0; i < 500 * 1024; i++) {
  parts.push(bases.charAt(Math.floor(rand() * 4)));
}
var seq = parts.join('');

var VARIANTS = ['AAA', 'AAC', 'ACG', 'AGT', 'CAT', 'CGC', 'GAT', 'TTA', 'TTC'];

var counts = [];
for (var pass = 0; pass < 10; pass++) {
  counts = [];
  for (var v = 0; v < VARIANTS.length; v++) {
    var pat = VARIANTS[v];
    var n = 0;
    var idx = seq.indexOf(pat);
    while (idx !== -1) {
      n++;
      idx = seq.indexOf(pat, idx + 1);
    }
    counts.push(n);
  }

  var replaced = seq
    .replace(/A/g, '-')
    .replace(/C/g, '+')
    .replace(/G/g, '*')
    .replace(/T/g, '!');
  counts.push(replaced.length);
  var m = replaced.match(/-/g);
  counts.push(m ? m.length : 0);
}

var ms = Date.now() - t0;
console.log('RESULT regexp-dna ' + counts.join(','));
console.log('TIME regexp-dna ' + ms);
