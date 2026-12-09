var u = new Uint8Array(8); var dv = new DataView(u.buffer); dv.setUint32(0, 0xdeadbeef); console.log(Array.from(u.subarray(0, 4)).join(","), new Float64Array([1.5])[0]);
