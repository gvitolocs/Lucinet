import _ from 'lodash';

var t0 = Date.now();

var records = [];
for (var id = 0; id < 50000; id++) {
  records.push({
    id: id,
    group: id % 97,
    score: (id * 7919) % 1000,
    tags: ['tag' + (id % 13), 'kind' + (id % 7)]
  });
}

var checksum = 0;
for (var it = 0; it < 20; it++) {
  var grouped = _.groupBy(records, 'group');
  var keys = Object.keys(grouped);
  checksum += keys.length;
  for (var k = 0; k < keys.length; k++) checksum += grouped[keys[k]].length;

  var sorted = _.sortBy(records, function (r) { return -r.score; });
  checksum += sorted[0].id + sorted[sorted.length - 1].id;

  var uniq = _.uniqBy(records, function (r) { return r.group * 100000 + (r.id % 50); });
  checksum += uniq.length;

  var chunks = _.chunk(records, 997);
  checksum += chunks.length * 1000 + chunks[0].length;

  var cloned = _.cloneDeep(records.slice(0, 2000));
  checksum += cloned.length + cloned[1999].score + cloned[1999].tags.length;
}

var ms = Date.now() - t0;
console.log('RESULT lodash ' + checksum);
console.log('TIME lodash ' + ms);
