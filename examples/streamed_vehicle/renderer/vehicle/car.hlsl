// Native D3D12 vehicle preview. All rays and hit positions are in model space.
// The same non-normalized camera ray parameterizes scene depth and DXR hits.
cbuffer Camera:register(b0) {
    float4 eyeGain, rightScale, upScale, forwardIndices;
    float4 size, clipABjitter, sunFlags, tuning;
    float4 vertical, motion, tile, spare;
    float4 condition, vehicle;
};
RaytracingAccelerationStructure body:register(t0);
ByteAddressBuffer vertices:register(t1);
Texture2D<float> depth:register(t2);
Texture2D<float4> color:register(t3);
RWTexture2D<float4> picture:register(u0);
RWByteAddressBuffer illumination:register(u1);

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

// A small meter on the current scene. Samples only valid ground beside the
// car, rejects background/occluders and averages in log space. All 64 lanes
// participate whether or not their own projected sample is valid.
groupshared float4 samples[64];
groupshared float2 moments[64];
float daytime(){return smoothstep(5.4,7.3,tuning.z)*(1.-smoothstep(17.6,19.8,tuning.z));}
float daylight(){return daytime()*(1.-.82*saturate(tuning.w));}
void meter(uint idx){
    float2 q=float2(idx&7,idx>>3)/7.-.5;
    float3 p=float3(q.x*vertical.w*2.,q.y*motion.x*2.,0.);
    float3 d=p-eyeGain.xyz;
    float z=dot(d,forwardIndices.xyz);
    float2 uv=.5+.5*float2(rightScale.w*dot(d,rightScale.xyz),-upScale.w*dot(d,upScale.xyz))/max(.001,z);
    float3 rgb=max(atScene(uv*size.xy+clipABjitter.zw),0.);
    float lum=dot(rgb,float3(.2126,.7152,.0722));
    float tolerance=clamp(.016*z,.20,.48);
    bool ok=z>.3 && all(uv>=.002) && all(uv<.998) && abs(sceneZ(uv*size.zw)-z)<tolerance &&
            lum>.00001 && lum<256. && all(isfinite(rgb));
    float value=ok ? log2(lum):0.;
    samples[idx]=ok?float4(clamp(rgb/lum,.4,1.7),1.):0.;
    moments[idx]=float2(value,value*value);
    GroupMemoryBarrierWithGroupSync();
    [unroll] for(uint jump=32;jump>0;jump>>=1){
        if(idx<jump) {samples[idx]+=samples[idx+jump];moments[idx]+=moments[idx+jump];}
        GroupMemoryBarrierWithGroupSync();
    }
    if(idx==0){
        float count=samples[0].w;
        float4 base=float4(1,1,1,lerp(.004,1.,daytime())*lerp(1.,.52,tuning.w));
        float4 was=base;
        if(tile.z> -1.5)was=asfloat(illumination.Load4(0));
        if(!all(isfinite(was))||was.w<.0001||was.w>5.)was=base;
        float average=moments[0].x/max(1.,count);
        float coherence=rsqrt(1.+max(0.,moments[0].y/max(1.,count)-average*average));
        float light=clamp(exp2(average)/max(.001,eyeGain.w*.15),base.w*.14,base.w*2.);
        float4 measured=float4(lerp(1.,samples[0].rgb/max(1.,count),.42),light);
        float4 target=lerp(was,measured,smoothstep(2.,13.,count)*coherence);
        float4 outLight=lerp(was,target,tile.z< -1.5?1.:.21);
        illumination.Store4(0,asuint(outLight));
    }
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
    if((flags()&32)!=0)return base;
    float wet=saturate(condition.w);
    uint controls=(uint)condition.y, parts=(uint)condition.z;
    float sunStrength=daylight();
    float4 light=asfloat(illumination.Load4(0));
    float3 tint=light.rgb*light.w;
    float dusk=1.-daytime();
    float2 relative=p.xy/max(.01,float2(vertical.w,motion.x));
    float contact=smoothstep(.42,1.08,dot(relative,vehicle.xy));
    float damage=contact*saturate((.990-condition.x)*2.7);
    if(kind>=5){
        bool head=(controls&3u)!=0u;
        bool bright=(controls&2u)!=0u;
        bool brake=(controls&4u)!=0u || vehicle.w>.02;
        bool signal=abs(relative.x)>.58 && (controls&(p.x<0?8u:16u))!=0u;
        float lamp=kind==5?(head?(bright?5.2:3.1):.22*light.w):(brake?3.45:(head?.72:.19*light.w));
        if(signal) {base=float3(1.,.27,.01);lamp=2.5;}
        if((parts&16384u)!=0u)lamp=.03*light.w;
        return base*lamp*(1.-damage*.87)*lerp(1.,.12,dusk);
    }
    // The driver can report health and impact direction but not per-vertex dents.
    // Use them for localized surface wear only. Collision remains in the host game.
    if(damage>.001 && kind==0){
        float scuff=sin(127.*p.z+sin(83.*p.x+17.*p.y))*sin(353.*p.z-17.*p.y);
        base=lerp(base,float3(.24,.215,.20),damage*smoothstep(.03,.7,scuff));
        params.x=saturate(params.x+damage*.4);
    }
    if(kind==4){
        bool side=abs(n.x)>.58;
        uint window=side?((p.x<0?0u:1u)+(p.y<-.25?2u:0u)):(p.y>0?6u:7u);
        if((parts&(1u<<window))!=0u){
            return (.019+.028*ground)*tint;
        }
    }
    float3 L=normalize(sunFlags.xyz),H=normalize(v+L),R=reflect(-v,n);
    float nl=saturate(dot(n,L)),nv=saturate(dot(n,v)),nh=saturate(dot(n,H));
    float ao=lerp(.38,1,smoothstep(.01,.94,p.z));
    float visibility=sunStrength*(nl>.0001 && sunStrength>.02 && shadow(p+n*.003,L,4.)?.09:1.);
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
        float f=saturate(.055+.054*params.z+.81*fresnel+wet*.13);
        result=lerp(diffuse,env,f)+glint+pow(nh,22)*base*visibility*.26;
    }else if(kind==4){
        float f=.145+.83*fresnel;
        result=lerp(base*.34,env,f)+glint*.71;
    }else if(kind==3){
        result=(diffuse*.37+env*base*1.35+glint*base);
    }else{
        result+=env*(.024+params.y*.02+fresnel*.31)*gloss+glint*.12;
    }
    return max(result*tint,0);
}

float4 traceSample(float2 c,float4 original) {
    float3 o=eyeGain.xyz, ray=direction(c);
    // Conservative slab test includes the contact patch.
    float3 hi=float3(vertical.w+.82,motion.x+.86,motion.y+.22),lo=float3(-hi.xy,-.41);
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
        float2 under=abs(w.xy/float2(vertical.w+.05,motion.x+.10));
        float soft=1-smoothstep(.5,1.2,max(under.x,under.y));
        float3 sun=normalize(sunFlags.xyz);
        float cast=0.;
        if((flags()&64u)==0u && daylight()>.02){
            float3 start=float3(w.xy,.01);
            cast=(shadow(start,sun,3.0)?.19:0.)+(shadow(start,sun+float3(.052,-.04,0),3.0)?.16:0.)+
                 (shadow(start,sun+float3(-.045,.056,0),3.0)?.15:0.);
        }
        float2 d=(float2(abs(w.x)-vertical.w*.84,w.y-(w.y>=0?spare.z:spare.w)))/float2(.24,.29);
        float contact=1-smoothstep(.1,1.1,length(d));
        float scale=(1-smoothstep(.12,.35,dist))*max(contact*.88,max(cast*daylight(),.67*soft));
        return float4(original.rgb*(1-scale),original.a);
    }
    return original;
}

[numthreads(8,8,1)]
void main(uint3 dispatch:SV_DispatchThreadID,uint idx:SV_GroupIndex) {
    if(tile.z<0.){meter(idx);return;}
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
