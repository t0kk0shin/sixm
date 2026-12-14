// Native D3D12 vehicle preview. All rays and hit positions are in model space.
// The same non-normalized camera ray parameterizes scene depth and DXR hits.
cbuffer Camera:register(b0) {
    float4 eyeGain, rightScale, upScale, forwardIndices;
    float4 size, clipABjitter, sunFlags, tuning;
    float4 vertical, motion, tile, spare;
};
RaytracingAccelerationStructure body:register(t0);
ByteAddressBuffer vertices:register(t1);
Texture2D<float> depth:register(t2);
Texture2D<float4> color:register(t3);
RWTexture2D<float4> picture:register(u0);

uint flags(){return asuint(sunFlags.w);}
float3 linearRGB(uint v) {
    float3 c=float3(v&255,(v>>8)&255,(v>>16)&255)/255.;
    return max(c/12.92,pow((c+.055)/1.055,2.4));
}
float3 direction(float2 pixel){
    float2 ndc=(pixel/size.zw-.5)*float2(2,-2);
    return forwardIndices.xyz+rightScale.xyz*(ndc.x/rightScale.w)+upScale.xyz*(ndc.y/upScale.w);
}
float sceneZ(float2 pixel){
    int2 xy=int2(clamp(floor(pixel*size.xy/size.zw+clipABjitter.zw),0,size.xy-1));
    float raw=depth.Load(int3(xy,0));
    float z=clipABjitter.y/(raw+clipABjitter.x);
    return z>0 && z<10000 ? z:10000;
}
float3 atScene(float2 p){
    return color.Load(int3(clamp(p,0,size.xy-1),0)).rgb;
}
bool shadow(float3 p,float3 l,float mx){
    RayDesc rd;
    rd.Origin=p;rd.Direction=l;rd.TMin=.003;rd.TMax=mx;
    RayQuery<RAY_FLAG_FORCE_OPAQUE|RAY_FLAG_ACCEPT_FIRST_HIT_AND_END_SEARCH|RAY_FLAG_SKIP_PROCEDURAL_PRIMITIVES> q;
    q.TraceRayInline(body,RAY_FLAG_NONE,255,rd);
    while(q.Proceed()){}
    return q.CommittedStatus()==COMMITTED_TRIANGLE_HIT;
}
float3 world(float3 r,float3 sky,float3 ground){
    float u=dot(r,vertical.xyz);
    float3 env=lerp(ground*.32,sky,smoothstep(-.18,.08,u));
    float3 col=lerp(env,sky*float3(.34,.51,.74),saturate(u));
    float cloud=smoothstep(.01,.04,u)*(1-smoothstep(.07,.22,u));
    return col+.65*cloud*sky;
}
float3 texel(uint addr,int2 st,uint2 res) {
    // Sampler wrap in both dimensions, including negative UVs.
    int2 w=(st+int2(res))%int2(res);
    uint index=(uint)w.y*res.x+(uint)w.x;
    return linearRGB(vertices.Load(addr+4u*index));
}
float3 bilinear(uint addr,uint2 res,float2 uv) {
    float2 tc=frac(uv)*float2(res)-.5;
    int2 i=int2(floor(tc));float2 f=frac(tc);
    return lerp(lerp(texel(addr,i,res),texel(addr,i+int2(1,0),res),f.x),
                lerp(texel(addr,i+int2(0,1),res),texel(addr,i+1,res),f.x),f.y);
}
float3 mapColor(uint id,uint3 ix,float2 bary,float t,float ndotv) {
    uint4 tab=vertices.Load4(asuint(spare.y)+16u*(id-1));
    float2 a=asfloat(vertices.Load2(ix.x+32));
    float2 du=asfloat(vertices.Load2(ix.y+32))-a;
    float2 dv=asfloat(vertices.Load2(ix.z+32))-a;
    float2 uv=a+du*bary.x+dv*bary.y;
    float3 p=asfloat(vertices.Load3(ix.x));
    float3 dp=asfloat(vertices.Load3(ix.y))-p,dq=asfloat(vertices.Load3(ix.z))-p;
    float density=abs(du.x*dv.y-dv.x*du.y)*tab.y*tab.z/max(1e-10,length(cross(dp,dq)));
    float pixelMetres=2.0*t/(upScale.w*size.w);
    float level=clamp(.5*log2(max(.001,density*pixelMetres*pixelMetres/max(ndotv,.12)))-.28,0.,float(tab.w-1));
    uint at=tab.x;uint2 res=tab.yz;
    [loop] for(uint i=0;i<(uint)level;i++) {at+=4u*(res.x*res.y);res>>=1u;}
    float3 base=bilinear(at,res,uv);
    if(frac(level)<.02 || (uint)level+1>=tab.w)return base;
    return lerp(base,bilinear(at+4u*res.x*res.y,res>>1u,uv),frac(level));
}
float3 brdf(float3 p,float3 n,float3 v,uint argb,float3 sky,float3 ground,float3 base,float3 params){
    uint kind=argb>>24;
    if(kind>=5)return base*(kind==5?3.7:2.15);
    if((flags()&32)!=0)return base;
    float3 L=normalize(sunFlags.xyz),H=normalize(v+L),R=reflect(-v,n);
    float nl=saturate(dot(n,L)),nv=saturate(dot(n,v)),nh=saturate(dot(n,H));
    float ao=lerp(.38,1,smoothstep(.01,.94,p.z));
    float visibility=nl>.0001 && shadow(p+n*.003,L,4.)?.09:1.;
    float up=dot(n,vertical.xyz);
    float3 ambient=lerp(ground*.4,sky*.66,saturate(.45+.55*up))+float3(.06,.062,.07);
    float3 diffuse=base*(ambient*ao+nl*visibility*float3(1.25,1.06,.86));
    float3 env=world(R,sky,ground)*ao;
    float fresnel=pow(1-nv,5.);
    float gloss=(kind==2?.05:(kind==1?.36:1))*saturate(1.3-params.x);
    float power=kind==2?12.:(kind==3?92.:lerp(65.,480.,1.-params.x));
    float3 glint=pow(nh,power)*float3(3.9,3.2,2.55)*visibility*gloss;
    float3 result=diffuse;
    if(kind==0){
        float f=.055+.054*params.z+.81*fresnel;
        result=lerp(diffuse,env,f)+glint+pow(nh,22)*base*visibility*.26;
    }else if(kind==4){
        float f=.145+.83*fresnel;
        result=lerp(base*.34,env,f)+glint*.71;
    }else if(kind==3){
        result=(diffuse*.37+env*base*1.35+glint*base);
    }else{
        result+=env*(.024+params.y*.02+fresnel*.31)*gloss+glint*.12;
    }
    return max(result,0);
}

float4 traceSample(float2 c,float4 original) {
    float3 o=eyeGain.xyz, ray=direction(c);
    // Conservative slab test includes the contact patch.
    float3 lo=float3(-1.92,-3.02,-.41), hi=float3(1.92,3.02,1.86);
    float3 a=(lo-o)/ray,b=(hi-o)/ray, enter=min(a,b),exitv=max(a,b);
    float lower=max(.02,max(enter.x,max(enter.y,enter.z)));
    float upper=min(exitv.x,min(exitv.y,exitv.z));
    if(upper<=lower)return original;
    float z=sceneZ(c);
    float maxZ=(flags()&2)!=0?upper:min(upper,z+.006);
    if(maxZ<=lower)return original;
    RayDesc rd;
    rd.Origin=o;rd.Direction=ray;rd.TMin=lower;rd.TMax=maxZ;
    RayQuery<RAY_FLAG_FORCE_OPAQUE|RAY_FLAG_SKIP_PROCEDURAL_PRIMITIVES> q;
    q.TraceRayInline(body,RAY_FLAG_NONE,255,rd);
    while(q.Proceed()){}
    if(q.CommittedStatus()==COMMITTED_TRIANGLE_HIT){
        float t=q.CommittedRayT();
        uint stride=asuint(spare.x);
        uint3 ix=vertices.Load3(asuint(forwardIndices.w)+(q.CommittedPrimitiveIndex()+q.CommittedInstanceID())*12)*stride;
        float2 uv=q.CommittedTriangleBarycentrics();
        float3 n=normalize(asfloat(vertices.Load3(ix.x+12))*(1-uv.x-uv.y)+
                           asfloat(vertices.Load3(ix.y+12))*uv.x+asfloat(vertices.Load3(ix.z+12))*uv.y);
        n=mul(q.CommittedObjectToWorld3x4(),float4(n,0.));
        if(dot(n,ray)>0)n=-n;
        uint col=vertices.Load(ix.x+24);
        float3 p=o+ray*t;
        float3 sky=float3(.69,.8,.98);
        float3 ground=float3(.26,.205,.166);
        float3 base=linearRGB(col);
        float3 V=-normalize(ray);
        float3 params=float3(.32,.2,.5);
        if(stride==48u){
            uint mat=vertices.Load(ix.x+40);
            params=float3(mat&255,(mat>>8)&255,(mat>>16)&255)/255.;
            if((mat>>24)>0u)base*=mapColor(mat>>24,ix,uv,t,saturate(dot(n,V)));
        }
        float3 l=brdf(p,n,V,col,sky,ground,base,params)*eyeGain.w;
        if((flags()&16)!=0)l=z-t<.2?float3(1,.2,0):float3(.1,.7,1);
        return float4(l,1);
    }else if(ray.z<-.002 && (flags()&128)==0){
        float3 w=o+z*ray;
        float dist=abs(w.z-tuning.x);
        if(dist>.35)return original;
        float2 under=abs(w.xy/float2(1.06,2.31));
        float soft=1-smoothstep(.5,1.2,max(under.x,under.y));
        float3 sun=normalize(sunFlags.xyz);
        float cast=0.;
        if((flags()&64u)==0u){
            float3 start=float3(w.xy,.01);
            cast=(shadow(start,sun,3.0)?.19:0.)+(shadow(start,sun+float3(.052,-.04,0),3.0)?.16:0.)+
                 (shadow(start,sun+float3(-.045,.056,0),3.0)?.15:0.);
        }
        float2 d=(float2(abs(w.x)-.821,w.y-(w.y>=0?spare.z:spare.w)))/float2(.24,.29);
        float contact=1-smoothstep(.1,1.1,length(d));
        float scale=(1-smoothstep(.12,.35,dist))*max(contact*.88,max(cast,.67*soft));
        return float4(original.rgb*(1-scale),original.a);
    }
    return original;
}

[numthreads(8,8,1)]
void main(uint3 dispatch:SV_DispatchThreadID) {
    uint2 pixel=dispatch.xy+(uint2)tile.xy;
    if(any(pixel>=size.zw)||any(dispatch.xy>=tile.zw))return;
    float2 c=pixel+.5;
    float4 src=picture[pixel];
    float4 result;
    if((flags()&256u)!=0u){
        result=traceSample(c,src);
    }else{
        result=traceSample(c+float2(.25,.125),src)+traceSample(c-float2(.25,.125),src);
        if((flags()&512u)!=0u){
            result+=traceSample(c+float2(-.125,.375),src)+traceSample(c-float2(-.125,.375),src);
            result*=.25;
        }else result*=.5;
    }
    picture[pixel]=result;
}
