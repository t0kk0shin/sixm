// SixM vehicle lab • geometry authored in metres, +X right, +Y forward, +Z up.
// No dependencies or imported meshes. Per-vertex sRGB8 + 5 material bits + 3 part bits.
export const { PI, sin, cos, abs, min, max, sqrt, hypot } = Math;
export const tau=2*PI;
export const plus=(a,b)=>a.map((e,i)=>e+b[i]);
export const minus=(a,b)=>a.map((e,i)=>e-b[i]);
export const mul=(a,s)=>a.map(e=>e*s);
export const dot=(a,b)=>a.reduce((n,x,i)=>n+x*b[i],0);
export const cross=([a,b,c],[d,e,f])=>[b*f-c*e,c*d-a*f,a*e-b*d];
export const unit=a=>mul(a,1/Math.max(1e-16,Math.hypot(...a)));
export const lerp=(a,b,t)=>a+(b-a)*t;
export const mix=(a,b,t)=>a.map((v,i)=>lerp(v,b[i],t));
export const clamp=(x,l=0,h=1)=>min(h,max(l,x));
export const X=[1,0,0],Y=[0,1,0],Z=[0,0,1];
export const paint=(hex,id=0)=>[parseInt(hex.slice(0,2),16),parseInt(hex.slice(2,4),16),parseInt(hex.slice(4,6),16),id];
export const seq=(n,fn)=>Array.from({length:n},(_,i)=>fn(i));
export function sample(table,u) {
  let b=table.findIndex(q=>q[0]>=u);
  if(b<0)return table.at(-1).slice(1);
  if(!b)return table[0].slice(1);
  const l=table[b-1],r=table[b];
  return mix(l.slice(1),r.slice(1),clamp((u-l[0])/(r[0]-l[0])));
}
export class Mesh {
  vertices=[]; groups=seq(5,()=>[]); ids=new Map(); group=0;
  vertex(p,n,c) {
    const a=[...p,...n,...c.slice(0,3),c[3]+this.group*32];
    if(!a.every(Number.isFinite))throw Error('Invalid vertex '+a);
    const key=a.map((v,i)=>i<6?Math.round(v*1e6):v).join('/');
    let id=this.ids.get(key);
    if(id===undefined){
      id=this.vertices.length; this.vertices.push(a); this.ids.set(key,id);
    }
    return id;
  }
  // out can be an outward vector for a flat or three per-vertex normals for smooth shading.
  tri(a,b,c,color,out) {
    const d=cross(minus(b,a),minus(c,a));
    if(hypot(...d)<1e-9)return;
    const smooth=Array.isArray(out?.[0]), flip=out&&dot(d,smooth?out[0]:out)<0;
    const n=unit(flip?mul(d,-1):d);
    const ids=[a,b,c].map((p,i)=>this.vertex(p,smooth?unit(out[i]):n,color));
    if(flip)[ids[1],ids[2]]=[ids[2],ids[1]];
    this.groups[this.group].push(...ids);
  }
  quad(a,b,c,d,color,N) {
    const smooth=Array.isArray(N?.[0]);
    this.tri(a,b,c,color,smooth?[N[0],N[1],N[2]]:N);
    this.tri(a,c,d,color,smooth?[N[0],N[2],N[3]]:N);
  }
  // Parametric patch. Smooth normal continuity across the sample grid.
  patch(nu,nv,fn,color,out,flat=false) {
    const vs=seq(nu+1,i=>seq(nv+1,j=>fn(i/nu,j/nv)));
    const normals=flat?null:vs.map((r,i)=>r.map((p,j)=>{
      const d=cross(minus(vs[min(i+1,nu)][j],vs[max(0,i-1)][j]),minus(r[min(j+1,nv)],r[max(0,j-1)]));
      const expected=typeof out==='function'?out(p):out;
      if(hypot(...d)<1e-9)return expected;
      return dot(d,expected)<0?unit(mul(d,-1)):unit(d);
    }));
    for(let i=0;i<nu;i++)for(let j=0;j<nv;j++){
      const q=[[i,j],[i+1,j],[i+1,j+1],[i,j+1]],pts=q.map(([u,v])=>vs[u][v]);
      this.quad(...pts,color,normals?q.map(([u,v])=>normals[u][v]):(typeof out==='function'?out(pts[0]):out));
    }
  }
  box(center,size,color,axes=[X,Y,Z]) {
    const point=signs=>axes.reduce((p,v,i)=>plus(p,mul(v,size[i]*signs[i]*.5)),center);
    for(let i=0;i<3;i++)for(const s of [-1,1]){
      const q=[[-1,-1],[1,-1],[1,1],[-1,1]].map(([u,v])=>{
        const a=[];a[i]=s;a[(i+1)%3]=u;a[(i+2)%3]=v;return point(a);
      });
      this.quad(...q,color,mul(axes[i],s));
    }
  }
  beam(a,b,width,thickness,color,up=Z) {
    const along=unit(minus(b,a)), side=unit(cross(along,abs(dot(along,up))>.99?Y:up));
    this.box(mix(a,b,.5),[width,hypot(...minus(b,a))+.0004,thickness],color,[side,along,unit(cross(side,along))]);
  }
  tube(a,b,r,color,n=8,r2=r,caps=true) {
    const normal=unit(minus(b,a)), u=unit(cross(normal,abs(normal[2])>.94?Y:Z)),v=cross(normal,u);
    const rd=i=>plus(mul(u,cos(i*tau/n)),mul(v,sin(i*tau/n)));
    for(let i=0;i<n;i++){
      const l=rd(i),h=rd(i+1), p=plus(a,mul(l,r)), q=plus(a,mul(h,r)), s=plus(b,mul(h,r2)),t=plus(b,mul(l,r2));
      this.quad(p,q,s,t,color,[l,h,h,l]);
      if(caps) {this.tri(a,p,q,color,mul(normal,-1));this.tri(b,s,t,color,normal);}
    }
  }
  line(pts,r,color,n=6) {
    for(let i=1;i<pts.length;i++)this.tube(pts[i-1],pts[i],r,color,n,r,false);
  }
}
