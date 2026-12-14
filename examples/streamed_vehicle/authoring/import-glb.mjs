// Local authoring tool. Reads embedded GLB 2.0 mesh data without executing any asset code.
// A v3 model preserves float32 positions, authored normals, UVs and full RGB8 base textures.
import fs from 'node:fs';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import assert from 'node:assert/strict';
import {inflateSync,deflateSync,crc32} from 'node:zlib';
import {unit,clamp,dot,cross,minus,max,min,abs,hypot} from './mesh.mjs';
import {createHash} from 'node:crypto';
const sha=bytes=>createHash('sha256').update(bytes).digest('hex');
const MAX_RAW=48<<20;
const get=(arr,i)=>{assert(Number.isInteger(i)&&i>=0&&i<arr.length,'index outside table');return arr[i];};
const u32=n=>{const b=Buffer.alloc(4);b.writeUInt32LE(n);return b};
const f32=x=>{const b=Buffer.alloc(4);b.writeFloatLE(x);return b};
const colourByte=x=>Math.round(255*clamp(x<=.0031308?12.92*x:1.055*x**(1/2.4)-.055));
const nospec={metallicFactor:0,roughnessFactor:.55};
const identity=[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1];
const range=n=>Array.from({length:n},(_,i)=>i);
const times=(a,b)=>range(16).map(i=>range(4).reduce((x,k)=>x+a[i%4+4*k]*b[k+i-i%4],0));
const point=(a,[x,y,z])=>[a[0]*x+a[4]*y+a[8]*z+a[12],a[1]*x+a[5]*y+a[9]*z+a[13],a[2]*x+a[6]*y+a[10]*z+a[14]];
function transform(node){
  if(node.matrix){assert(node.matrix.length===16&&node.matrix.every(Number.isFinite));return node.matrix}
  const [x,y,z,w]=node.rotation??[0,0,0,1], [a,b,c]=node.scale??[1,1,1];
  const t=node.translation??[0,0,0];
  assert(abs(hypot(x,y,z,w)-1)<.0005);
  return [a*(1-2*y*y-2*z*z),a*2*(x*y+w*z),a*2*(x*z-w*y),0,
    b*2*(x*y-w*z),b*(1-2*x*x-2*z*z),b*2*(y*z+w*x),0,
    c*2*(x*z+w*y),c*2*(y*z-w*x),c*(1-2*x*x-2*y*y),0,...t,1];
}
function normalBasis(m) {
  const a=m.slice(0,3),b=m.slice(4,7),c=m.slice(8,11),u=cross(b,c),v=cross(c,a),w=cross(a,b),d=dot(a,u);
  assert(Math.abs(d)>1e-13,'noninvertible scale');
  return {flip:d<0,map:([x,y,z])=>unit([0,1,2].map(i=>(u[i]*x+v[i]*y+w[i]*z)/d))};
}
export function parseGlb(b) {
  assert(b.length>=28 && b.length<=96<<20 && b.toString('ascii',0,4)==='glTF' && b.readUInt32LE(4)===2 && b.readUInt32LE(8)===b.length,'GLB header');
  const jsonEnd=20+b.readUInt32LE(12);
  assert(jsonEnd<=b.length-8 && b.readUInt32LE(16)===0x4e4f534a && b.readUInt32LE(jsonEnd+4)===0x004e4942,'GLB chunks');
  const gltf=JSON.parse(b.toString('utf8',20,jsonEnd)),bin=b.subarray(jsonEnd+8);
  assert(bin.length===b.readUInt32LE(jsonEnd)&&gltf.asset.version==='2.0'&&gltf.buffers.length===1&&!gltf.buffers[0].uri);
  assert(bin.length>=gltf.buffers[0].byteLength && bin.length-gltf.buffers[0].byteLength<4);
  const view=i=>{
    const v=get(gltf.bufferViews,i),l=v.byteOffset??0,h=l+v.byteLength;
    assert(v.buffer===0&&Number.isSafeInteger(l)&&Number.isSafeInteger(h)&&l>=0&&h>l&&h<=bin.length);
    return [bin.subarray(l,h),v.byteStride];
  };
  const accessor=(id,type)=>{
    const a=get(gltf.accessors,id),[buf,stride]=view(a.bufferView);
    assert(a.type===type&&!a.sparse&&!a.normalized&&Number.isInteger(a.count)&&a.count>0&&a.count<=1_500_000);
    const n={SCALAR:1,VEC2:2,VEC3:3}[a.type];
    const [step,reader]=({5121:[1,'readUInt8'],5123:[2,'readUInt16LE'],5125:[4,'readUInt32LE'],5126:[4,'readFloatLE']})[a.componentType];
    assert((type!=='SCALAR')===(a.componentType===5126));
    const at=a.byteOffset??0,row=stride??step*n;
    assert(Number.isInteger(at)&&at>=0&&Number.isInteger(row)&&row>=step*n&&at+row*(a.count-1)+step*n<=buf.length,'accessor range');
    return {length:a.count,get:i=>{
      assert(Number.isInteger(i)&&i>=0&&i<a.count);
      const p=at+row*i;
      return n===1?buf[reader](p):n===3?[buf[reader](p),buf[reader](p+4),buf[reader](p+8)]:[buf[reader](p),buf[reader](p+4)];
    }};
  };
  return {gltf,accessor,view};
}
function paeth(a,b,c) {
  const p=a+b-c,da=abs(p-a),db=abs(p-b),dc=abs(p-c);
  return da<=db&&da<=dc?a:db<=dc?b:c;
}
// Decode the authored colour samples, in the same order as GLTF TEXCOORD_0.
// The compiler currently accepts noninterlaced opaque 8-bit truecolour PNG.
export function textureRGB(b) {
  assert(b.subarray(0,8).equals(Buffer.from('89504e470d0a1a0a','hex')));
  const chunks=[];
  let width=0,height=0,channels=0,end=false;
  for(let i=8;i<b.length;){
    const len=b.readUInt32BE(i),type=b.toString('ascii',i+4,i+8),a=i+8;
    assert(a+len+4<=b.length && crc32(b.subarray(i+4,a+len))===b.readUInt32BE(a+len),'PNG CRC');
    if(type==='IHDR'){
      assert(i===8&&len===13&&b[a+8]===8&&b[a+10]===0&&b[a+11]===0&&b[a+12]===0);
      width=b.readUInt32BE(a);height=b.readUInt32BE(a+4);channels=({2:3,6:4})[b[a+9]];
      assert(channels&&width>0&&height>0&&width<=4096&&height<=4096);
    }
    if(type==='IDAT')chunks.push(b.subarray(a,a+len));
    if(type==='IEND'){end=true;break}
    i=a+len+4;
  }
  assert(end && chunks.length && channels);
  const pitch=width*channels, n=height*(pitch+1);
  const raw=inflateSync(Buffer.concat(chunks),{maxOutputLength:n});
  assert(raw.length===n);
  const pix=Buffer.alloc(pitch*height);
  for(let y=0;y<height;y++){
    const filter=raw[y*(pitch+1)];assert(filter<=4);
    for(let x=0;x<pitch;x++){
      const a=y*pitch+x,left=x<channels?0:pix[a-channels],top=y?pix[a-pitch]:0,diag=y&&x>=channels?pix[a-pitch-channels]:0;
      const pred=filter===0?0:filter===1?left:filter===2?top:filter===3?(left+top)>>1:paeth(left,top,diag);
      pix[a]=(raw[a+y+1]+pred)&255;
    }
  }
  if(channels===3)return {width,height,pix};
  const rgb=Buffer.alloc(width*height*3);
  for(let i=0;i<width*height;i++){
    assert(pix[4*i+3]===255,'translucent maps require a different shader');
    rgb[3*i]=pix[4*i];rgb[3*i+1]=pix[4*i+1];rgb[3*i+2]=pix[4*i+2];
  }
  return {width,height,pix:rgb};
}

const axes={
  gt3rs:[-1,0,0,0, 0,0,1,0, 0,1,0,0, 0,0,0,1], // +Z forward and +Y up means -X is the driver's right
  spectral:[0,1,0,0, 0,0,1,0, -1,0,0,0, 0,0,0,1],
  gltf:[1,0,0,0, 0,0,1,0, 0,-1,0,0, 0,0,0,1] // GLTF -Z forward
};
function choosePart(name,from) {
  const wheelNames=[/^(?:wheel_front_L|Front_Left_(?:Tire|Rim|Spoke|Hub|Brake_(?:Disc|Hat))|Front L$)/i,
    /^(?:wheel_front_R|Front_Right_(?:Tire|Rim|Spoke|Hub|Brake_(?:Disc|Hat))|Front R$)/i,
    /^(?:wheel_rear_L|Rear_Left_(?:Tire|Rim|Spoke|Hub|Brake_(?:Disc|Hat))|Rear L$)/i,
    /^(?:wheel_rear_R|Rear_Right_(?:Tire|Rim|Spoke|Hub|Brake_(?:Disc|Hat))|Rear R$)/i];
  const found=wheelNames.findIndex(p=>p.test(name));
  return found===-1?from:found+1;
}
function surface(m,profile) {
  const p=m.pbrMetallicRoughness??nospec,name=(m.name??'').toLowerCase();
  const base=(p.baseColorFactor??[1,1,1,1]).slice(0,3);
  if(profile==='spectral'&&name.includes('carbon fiber'))base.fill(.021);
  const emi=m.emissiveFactor?.some(v=>v>0);
  const metallic=p.metallicFactor??1, rough=p.roughnessFactor??1;
  const clear=m.extensions?.KHR_materials_clearcoat?.clearcoatFactor??0;
  const kind=emi?(/red|amber|tail/.test(name)?6:5):/rubber|leather|soft touch/.test(name)?2:
    /glaz|smoked|windscreen/.test(name)?4:/steel|aluminum|chrome|brass|alloy|machined|graphite|gold/.test(name)?3:
    /aero|carbon|black|trim|mesh|grill|metal|radiator|satin|underbody/.test(name)?1:0;
  return {rgb:base.map(colourByte),kind,texture:(p.baseColorTexture?.index??-1)+1,
    factors:[rough,metallic,clear].map(f=>Math.round(clamp(f)*255))};
}
export function compile(input,profile='gltf'){
  const {gltf:g,view,accessor}=parseGlb(input);
  assert(Object.hasOwn(axes,profile));
  const all=[],groups=range(5).map(()=>[]),seen=new Set(),materials=g.materials.map(m=>surface(m,profile));
  const lower=[Infinity,Infinity,Infinity],upper=lower.map(x=>-x);
  const pivots=range(4).map(()=>null);
  const textures=(g.textures??[]).map(t=>{
    const img=get(g.images,t.source);
    assert(img.mimeType==='image/png'&&!img.uri);
    return textureRGB(view(img.bufferView)[0]);
  });
  assert(textures.length<=16 && textures.reduce((n,x)=>n+x.width*x.height,0)<=10000000);
  const visit=(id,parent,part=0,depth=0)=>{
    assert(depth<96&&!seen.has(id),'cyclic or repeated node');
    seen.add(id);
    const node=get(g.nodes,id),name=node.name??'';
    assert(node.skin===undefined,'bake a rest pose before converting a skinned mesh');
    const a=times(parent,transform(node)),n=normalBasis(a);
    const candidate=choosePart(name,0);
    // This author's scene labels are in the source coordinate system.
    const group=!candidate?part:profile==='gt3rs'?1+((candidate-1)^1):candidate;
    if(group>0&&(!pivots[group-1]||/(_Tire$|^wheel_(front|rear)_[LR]$)/i.test(name)))pivots[group-1]=point(a,[0,0,0]);
    if(node.mesh!==undefined)for(const p of get(g.meshes,node.mesh).primitives){
      assert((p.mode??4)===4&&p.indices!==undefined,'expected indexed triangles');
      const mat=get(materials,p.material);
      const pos=accessor(p.attributes.POSITION,'VEC3'),norm=accessor(p.attributes.NORMAL,'VEC3');
      const uv=p.attributes.TEXCOORD_0===undefined?null:accessor(p.attributes.TEXCOORD_0,'VEC2');
      assert(norm.length===pos.length && (!uv||uv.length===pos.length) && (!mat.texture||uv));
      assert(mat.texture<=textures.length);
      const off=all.length;
      assert(pos.length+off<=400000);
      for(let j=0;j<pos.length;j++){
        const xyz=point(a,pos.get(j)),normal=n.map(norm.get(j)),st=uv?.get(j)??[0,0];
        assert([...xyz,...normal,...st].every(Number.isFinite)&&hypot(...normal)>.99);
        for(let k=0;k<3;k++){lower[k]=min(lower[k],xyz[k]);upper[k]=max(upper[k],xyz[k]);}
        all.push([...xyz,...normal,...mat.rgb,mat.kind+32*group,...st,...mat.factors,mat.texture]);
      }
      const ix=accessor(p.indices,'SCALAR');
      assert(ix.length%3===0);
      for(let j=0;j<ix.length;j+=3){
        let x=ix.get(j),y=ix.get(j+1),z=ix.get(j+2);
        assert(max(x,y,z)<pos.length);
        if(n.flip)[x,y]=[y,x];
        groups[group].push(off+x,off+y,off+z);
      }
    }
    for(const child of node.children??[])visit(child,a,group,depth+1);
  };
  for(const id of get(g.scenes,g.scene??0).nodes)visit(id,axes[profile]);
  for(const v of all)v[2]-=lower[2];
  for(const p of pivots)if(p)p[2]-=lower[2];
  const idx=groups.flat(),nv=all.length,ni=idx.length;
  assert(ni>0&&ni<=1500000&&nv>=3&&pivots.every(Boolean));
  // Envelope followed by an independent float-position stream, attributes, indices, original RGB8.
  const h=Buffer.alloc(64);
  h.write('S6CAR03');h.writeUInt32LE(nv,8);h.writeUInt32LE(ni,12);
  groups.forEach((g,i)=>h.writeUInt32LE(g.length,16+i*4));
  h.writeUInt32LE(textures.length,36);
  const attrs=Buffer.alloc(nv*28);
  const positions=Buffer.alloc(nv*12);
  all.forEach((v,i)=>{
    const at=28*i;
    for(let k=0;k<3;k++)positions.writeFloatLE(v[k],12*i+4*k);
    for(let k=0;k<3;k++)attrs.writeFloatLE(v[3+k],at+4*k);
    attrs.set(v.slice(6,10),at+12);
    attrs.writeFloatLE(v[10],at+16);attrs.writeFloatLE(v[11],at+20);
    attrs.set(v.slice(12),at+24);
  });
  const indices=Buffer.alloc(ni*4);
  idx.forEach((v,i)=>indices.writeUInt32LE(v,i*4));
  const payload=Buffer.concat([h,positions,attrs,indices,...pivots.flat().map(f32),
    ...textures.flatMap(({width,height,pix})=>[u32(width),u32(height),pix])]);
  assert(payload.length<=MAX_RAW);
  const data=Buffer.concat([Buffer.from('S6ZIP03\0'),u32(payload.length),u32(crc32(payload)),deflateSync(payload,{level:8})]);
  assert(data.length<=(32<<20),'compiled model exceeds 32 MiB');
  assert(inflateSync(data.subarray(16)).equals(payload));
  const report={sourceHash:sha(input),profile,vertices:nv,triangles:ni/3,parts:groups.map(g=>g.length/3),
    dimensions:minus(upper,lower),groundShift:-lower[2],pivots,
    materials:materials.length,tex:textures.map(t=>[t.width,t.height,sha(t.pix)]),bytes:input.length,uncompressed:payload.length,transfer:data.length,sha256:sha(data)};
  return {data,report};
}
if(process.argv[1]===fileURLToPath(import.meta.url)){
  const [src,profile,target]=process.argv.slice(2);
  assert(src&&target&&path.extname(target)==='.s6car','use node import-glb.mjs input.glb gt3rs output.s6car');
  const {data,report}=compile(fs.readFileSync(src),profile);
  fs.writeFileSync(target,data);fs.writeFileSync(target+'.json',JSON.stringify(report,null,2)+'\n');
  console.log(JSON.stringify(report,null,2));
}
