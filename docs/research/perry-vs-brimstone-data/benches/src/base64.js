// Plain-JS base64 (no btoa/atob). Deterministic PRNG-generated 200 KB input,
// encoded and decoded 50 times.

function mulberry32(seed) {
  var a = seed >>> 0;
  return function () {
    a |= 0; a = (a + 0x6D2B79F5) | 0;
    var t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

var B64 = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
var B64_REV = (function () {
  var rev = {};
  for (var i = 0; i < 64; i++) rev[B64.charAt(i)] = i;
  return rev;
})();

function b64encode(bytes) {
  var out = '';
  var i;
  for (i = 0; i + 2 < bytes.length; i += 3) {
    var n = (bytes[i] << 16) | (bytes[i + 1] << 8) | bytes[i + 2];
    out += B64.charAt((n >>> 18) & 63) + B64.charAt((n >>> 12) & 63) +
           B64.charAt((n >>> 6) & 63) + B64.charAt(n & 63);
  }
  var rem = bytes.length - i;
  if (rem === 1) {
    var n1 = bytes[i] << 16;
    out += B64.charAt((n1 >>> 18) & 63) + B64.charAt((n1 >>> 12) & 63) + '==';
  } else if (rem === 2) {
    var n2 = (bytes[i] << 16) | (bytes[i + 1] << 8);
    out += B64.charAt((n2 >>> 18) & 63) + B64.charAt((n2 >>> 12) & 63) +
           B64.charAt((n2 >>> 6) & 63) + '=';
  }
  return out;
}

function b64decode(str) {
  var clean = '';
  for (var i = 0; i < str.length; i++) {
    var ch = str.charAt(i);
    if (ch !== '=') clean += ch;
  }
  var out = [];
  for (i = 0; i + 3 < clean.length; i += 4) {
    var n = (B64_REV[clean.charAt(i)] << 18) | (B64_REV[clean.charAt(i + 1)] << 12) |
            (B64_REV[clean.charAt(i + 2)] << 6) | B64_REV[clean.charAt(i + 3)];
    out.push((n >>> 16) & 255, (n >>> 8) & 255, n & 255);
  }
  var rem = clean.length - i;
  if (rem === 2) {
    var n1 = (B64_REV[clean.charAt(i)] << 18) | (B64_REV[clean.charAt(i + 1)] << 12);
    out.push((n1 >>> 16) & 255);
  } else if (rem === 3) {
    var n2 = (B64_REV[clean.charAt(i)] << 18) | (B64_REV[clean.charAt(i + 1)] << 12) |
             (B64_REV[clean.charAt(i + 2)] << 6);
    out.push((n2 >>> 16) & 255, (n2 >>> 8) & 255);
  }
  return out;
}

var t0 = Date.now();

var rand = mulberry32(0xC0FFEE);
var input = [];
for (var i = 0; i < 200 * 1024; i++) {
  input.push(B64.charCodeAt(Math.floor(rand() * 64)));
}

var encoded = b64encode(input);
var checksum = 0;
for (var round = 0; round < 50; round++) {
  encoded = b64encode(b64decode(encoded));
}
var decoded = b64decode(encoded);
for (i = 0; i < decoded.length; i++) checksum += decoded[i];
checksum += decoded.length;

var ms = Date.now() - t0;
console.log('RESULT base64 ' + checksum);
console.log('TIME base64 ' + ms);
