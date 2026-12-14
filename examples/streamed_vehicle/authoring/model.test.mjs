// SPDX-License-Identifier: GPL-3.0-or-later
import test from 'node:test';
import assert from 'node:assert/strict';
import { crc32, inflateSync } from 'node:zlib';
import { compile, parseGlb } from './import-glb.mjs';
import { glb } from './glb.mjs';
import { build } from './tern.mjs';

const source=glb(build());
test('authored model round-trips through the GLB importer',()=>{
    const {data,report}=compile(source);
    assert.equal(report.triangles,30874);
    assert.equal(report.vertices,35080);
    assert.equal(report.parts.length,5);
    assert.ok(report.parts.every(n=>n>0));
    assert.equal(report.parts.reduce((a,b)=>a+b),report.triangles);
    assert.equal(data.toString('ascii',0,8),'S6ZIP03\0');
    const raw=inflateSync(data.subarray(16));
    assert.equal(raw.length,data.readUInt32LE(8));
    assert.equal(crc32(raw),data.readUInt32LE(12));
    assert.equal(raw.toString('ascii',0,8),'S6CAR03\0');
    assert.equal(raw.length,64+report.vertices*40+12*report.triangles+48);
    const [fl,fr,rl,rr]=report.pivots;
    assert.ok(fl[0]<fr[0] && rl[0]<rr[0] && fl[1]>rl[1] && fr[1]>rr[1]);
    assert.ok(report.pivots.every(p=>p[2]>.25 && p[2]<.45));
});
test('reject unsupported inputs before publishing a resource',()=>{
    for (const end of [0,12,29,source.length-1]) {
        assert.throws(()=>parseGlb(source.subarray(0,end)));
    }
    assert.throws(()=>compile(source,'unknown'));
    const bad=Buffer.from(source);
    bad.writeUInt32LE(0,16);
    assert.throws(()=>parseGlb(bad));
});
