// Standalone glTF 2.0 export. Re-express the car in right-handed Y-up convention.
// The wheel nodes pivot on their axle centres. Positions retain authoring precision.
import {Buffer} from 'node:buffer';
import {max,min} from './mesh.mjs';
export function glb(m){
  const gl={asset:{version:'2.0',generator:'SixM vehicle lab / TERN 06'},scene:0,scenes:[{name:'TERN 06',nodes:[]}],
    nodes:[],meshes:[],materials:[],bufferViews:[],accessors:[],buffers:[{}]};
  const rgb=u=>u.slice(0,3).map(v=>{const c=v/255;return c<.04045?c/12.92:((c+.055)/1.055)**2.4});
  const parts=['Body','Front L','Front R','Rear L','Rear R'];
  const labels=['Lacquer','Satin','Rubber','Alloy','Glazing','Day lamps','Signal'];
  let n=0,blobs=[],materialIds=new Map();
  function add(view,target,count,type,code,props={}){
    const buf=Buffer.from(view.buffer,view.byteOffset,view.byteLength);
    gl.bufferViews.push({buffer:0,byteOffset:n,byteLength:buf.length,target});
    blobs.push(buf,Buffer.alloc((4-buf.length%4)%4));
    n+=buf.length+blobs.at(-1).length;
    gl.accessors.push({bufferView:gl.bufferViews.length-1,type,componentType:code,count,...props});
    return gl.accessors.length-1;
  }
  const xyz=(p)=>[p[0],p[2],-p[1]];
  function material(a){
    const col=a.slice(6,10),id=col[3]&31,key=[...col.slice(0,3),id].join(':');
    if(materialIds.has(key))return materialIds.get(key);
    const rgbL=rgb(col);
    let mat={name:labels[id]+' '+col.slice(0,3).map(c=>c.toString(16).padStart(2,'0')).join(''),doubleSided:true,
      pbrMetallicRoughness:{baseColorFactor:[...rgbL,1],metallicFactor:[.28,.56,.02,.88,.58,.1,.1][id],roughnessFactor:[.22,.46,.8,.27,.13,.2,.2][id]}};
    if(id>4)mat.emissiveFactor=rgbL;
    if(!id||id===4){
      gl.extensionsUsed=['KHR_materials_clearcoat'];
      mat.extensions={KHR_materials_clearcoat:{clearcoatFactor:.92,clearcoatRoughnessFactor:.115}};
    }
    materialIds.set(key,gl.materials.length);
    gl.materials.push(mat);
    return gl.materials.length-1;
  }
  for(let part=0;part<m.groups.length;part++){
    const mesh={name:parts[part],primitives:[]};
    const pivot=part?xyz([part%2?-.821:.821,part<=2?1.329:-1.329,.341]):[0,0,0];
    const groups=new Map();
    for(const i of m.groups[part]){
      const k=material(m.vertices[i]);
      if(!groups.has(k))groups.set(k,[]);
      groups.get(k).push(i);
    }
    for(const [k,ids] of groups){
      const remap=new Map(),pos=[],norm=[],lo=[Infinity,Infinity,Infinity],hi=lo.map(v=>-v);
      const idx=ids.map(id=>{
        if(!remap.has(id)){
          const a=m.vertices[id],x=xyz(a).map((v,i)=>Math.fround(v-pivot[i]));
          for(let i=0;i<3;i++){lo[i]=min(lo[i],x[i]);hi[i]=max(hi[i],x[i]);}
          remap.set(id,remap.size);pos.push(...x);norm.push(...xyz(a.slice(3)));
        }
        return remap.get(id);
      });
      mesh.primitives.push({attributes:{
        POSITION:add(Float32Array.from(pos),34962,pos.length/3,'VEC3',5126,{min:lo,max:hi}),
        NORMAL:add(Float32Array.from(norm),34962,norm.length/3,'VEC3',5126)
      },indices:add(Uint16Array.from(idx),34963,idx.length,'SCALAR',5123),material:k});
    }
    gl.scenes[0].nodes.push(gl.nodes.length);gl.nodes.push({name:mesh.name,translation:pivot,mesh:gl.meshes.length});gl.meshes.push(mesh);
  }
  gl.buffers[0].byteLength=n;
  const u32=x=>{const b=Buffer.alloc(4);b.writeUInt32LE(x);return b;};
  const json=Buffer.from(JSON.stringify(gl)),txt=Buffer.concat([json,Buffer.alloc((4-json.length%4)%4,32)]);
  return Buffer.concat([Buffer.from('glTF'),u32(2),u32(28+txt.length+n),u32(txt.length),Buffer.from('JSON'),txt,u32(n),Buffer.from('BIN\0'),...blobs]);
}
