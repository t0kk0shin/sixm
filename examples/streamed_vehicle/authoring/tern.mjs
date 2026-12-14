// TERN 06. An original compact, mid-engined, wedge GT.
// Written directly as body sections. All dimensions are metres.
import {Mesh,paint,seq,sample,X,Y,Z,PI,tau,sin,cos,sqrt,abs,clamp,min,max,mix,lerp,plus,minus,mul,cross,unit} from './mesh.mjs';
const shell=paint('fa4822'),orange=paint('ff7538'),darkRed=paint('a72a19');
const black=paint('12181f',1),slot=paint('080d13',2),rubber=paint('25282e',2),tread=paint('1b1d22',2);
const trim=paint('323d48',1),carbon=paint('1c262f',1),al=paint('dbe0e3',3),steel=paint('82878a',3);
const brass=paint('f4b653',3),brass2=paint('ac6024',3),glass=paint('193245',4),mirrors=paint('7794a4',4);
const white=paint('fff1d2',0),drl=paint('e2faff',5),red=paint('fb201b',6),amber=paint('ff8230',6);
const sides=[-1,1], axle=1.329,hubZ=.341,track=.821,arch=.386;
const stations=[
//  centre Y, half width, shoulder, crown
  [-2.171,.846,.738,.821],[-2.088,.914,.761,.832],[-1.919,.952,.785,.841],
  [-1.639,.973,.801,.864],[-1.329,.977,.807,.885],[-1.08,.958,.801,.888],
  [-.83,.926,.784,.878],[-.39,.907,.761,.864],[.05,.904,.736,.846],
  [.49,.909,.728,.827],[.85,.932,.746,.809],[1.12,.951,.763,.805],
  [1.329,.958,.758,.794],[1.58,.953,.727,.762],[1.80,.926,.667,.705],
  [2.04,.894,.587,.632],[2.161,.836,.526,.577]
];
const rear=stations[0][0],nose=stations.at(-1)[0];
const width=y=>sample(stations,y)[0];
const gap=y=>abs(abs(y)-axle);
const bottom=y=>gap(y)<arch-1e-6?hubZ+sqrt(max(0,arch*arch-gap(y)**2)):.184+.03*clamp((abs(y)-1.6)/.5);
const surface=(x,y,lift=0)=>{
  const [w,h,c]=sample(stations,y), t=abs(x)/w;
  const crown=c-(c-h)*(.52*t*t+.48*t**8);
  const ridge=.031*Math.exp(-((t-.815)**2)/.009)*clamp((y-.72)/.65)*clamp((nose-y)/.46);
  return [x,y,crown+ridge+lift];
};
const sideX=(y,z)=>{
  const [w,h]=sample(stations,y);
  return w-.048*(1-clamp((z-.2)/.24))-.014*Math.exp(-((z-.56)**2)/.002)-.008*clamp((h-z)/.04);
};
function body(m) {
  const ys=new Set(stations.map(v=>v[0]));
  for(const a of sides)for(let i=0;i<=28;i++)ys.add(a*axle+arch*cos(i*PI/28));
  const rows=Array.from(ys).sort((a,b)=>a-b);
  // The edges of all top panels are sampled at shared longitudinal stations.
  for(let j=1;j<rows.length;j++) {
    const l=rows[j-1],r=rows[j],mid=(l+r)*.5;
    const overWheel=gap(mid)<arch;
    const low=y=>overWheel?hubZ+sqrt(max(0,arch*arch-gap(y)**2)):bottom(y);
    const h=y=>sample(stations,y)[1];
    const map=(s,y,z)=>[s*sideX(y,z),y,z];
    for(const s of sides) {
      const edge=[0,.28,.53,.68,.746,.795,.838,.89,.94,.982,1];
      const pt=(y,i)=>surface(s*width(y)*edge[i],y);
      for(let i=0;i<edge.length-1;i++) {
        const points=[pt(l,i),pt(l,i+1),pt(r,i+1),pt(r,i)];
        m.quad(...points,shell,points.map(([x,y])=>{
          const at=k=>surface(s*width(k)*edge[i+(abs(abs(x)/width(y)-edge[i])<1e-5?0:1)],k);
          const du=minus(surface(x+.003,y),surface(x-.003,y)),dv=minus(at(min(nose,y+.043)),at(max(rear,y-.043)));
          return unit(cross(du,dv));
        }));
      }
      // The side steps flow into circular wheel openings.
      const levels=y=>[low(y),...([.248,.36,.535,.56,.584,.648].map(z=>clamp(z,low(y),h(y)))),max(h(y)-.033,clamp(.648,low(y),h(y))),h(y)];
      const L=levels(l),R=levels(r);
      for(let i=0;i<L.length-1;i++) {
        const p=[map(s,l,L[i]),map(s,r,R[i]),map(s,r,R[i+1]),map(s,l,L[i+1])];
        if(i===L.length-2) {p[2][0]=s*width(r);p[3][0]=s*width(l);}
        m.quad(...p,shell,[s,0,0]);
      }
      const a=map(s,l,low(l)),b=map(s,r,low(r));
      m.quad(a,b,[.58*s,r,low(r)],[.58*s,l,low(l)],overWheel?slot:carbon,[0,0,-1]);
      if(overWheel){
        m.quad([.58*s,r,low(r)],[.58*s,l,low(l)],[.58*s,l,.22],[.58*s,r,.22],slot,[s,0,0]);
      }
    }
  }
  m.box([0,0,.207],[1.225,4.16,.08],carbon);
  for(const s of sides) {
    for(const ay of [-axle,axle]){
      // Taper the pressed lip and add a fine dark internal reveal.
      const ring=(u,v)=>{
        const angle=u*PI,r=arch-.007+v*.032,y=ay+r*cos(angle),z=hubZ+r*sin(angle);
        return [(sideX(y,z)+.016-v*.009)*s,y,z];
      };
      m.patch(32,2,ring,shell,[s,0,0]);
      m.line(seq(31,i=>ring(i/30,0)),.008,slot,5);
      for(const d of [-1,1]){
        const p=ring(d===1?0:1,0),q=ring(d===1?0:1,1);
        m.quad(p,q,[q[0]-.035*s,q[1],.195],[p[0]-.03*s,p[1],.195],shell,[s,0,0]);
        m.quad(p,[p[0]-.03*s,p[1],.203],[s*.58,p[1],.204],[s*.58,p[1],hubZ],slot,[0,-d,0]);
      }
    }
    const side=(y,z,extra=.003)=>[s*(sideX(y,z)+extra),y,z];
    const line=(yz,r,col)=>m.line(yz.map(([y,z])=>side(y,z,.005)),r,col,5);
    // Door cut, recessed handle, opening ahead of the rear wheel.
    line([[-.55,.763],[-.56,.617],[-.605,.49],[-.58,.30],[-.436,.254],[.634,.254],[.749,.352],[.773,.622],[.73,.742]],.0037,slot);
    m.box(side(-.373,.679),[.016,.164,.037],black);
    m.box(side(-.364,.685,.012),[.013,.137,.015],al);
    m.quad(side(-.89,.599,.006),side(-.507,.532,.021),side(-.732,.275,.019),side(-.884,.266,.011),slot,[s,0,0]);
    for(let i=0;i<5;i++){
      const z=.307+i*.051;
      m.beam(side(-.882,z,.017),side(-.747+i*.045,z+.016,.027),.011,.011,trim);
    }
    line([[-.898,.618],[-.483,.545],[-.699,.265],[-.885,.243]],.012,orange);
    m.beam([s*.886,-.951,.179],[s*.881,.932,.179],.127,.081,carbon);
    m.beam([s*.953,-.939,.182],[s*.947,.924,.182],.014,.019,orange);
    for(const [a,b] of [[-.904,.933],[-2.11,-1.727],[1.73,2.12]]) {
      const v=seq(16,i=>side(lerp(a,b,i/15),.559,.004));
      m.line(v,.008,black,6);
    }
    // Vertical flank indicator.
    m.box(side(.847,.655,.011),[.012,.079,.017],amber);
    // Hood seam and defroster slots.
    const seam=[[.876,.696],[1.1,.654],[1.55,.638],[1.95,.58],[2.083,.531]];
    m.line(seam.map(([y,x])=>surface(x*s,y,.002)),.004,slot,5);
    for(let j=0;j<5;j++){
      const y=1.115+j*.058;
      m.patch(5,1,(u,v)=>surface(s*(.397+.178*u),y+.025*v,.005),black,Z);
    }
  }
  // Off-centre racing band, with a second narrow pinstripe.
  for(const [x,w] of [[-.333,.165],[-.141,.027]]){
    for(const [a,b] of [[.801,nose],[rear,-1.41]]){
      m.patch(5,28,(u,v)=>surface(x+w*u,lerp(a,b,v),.0032),white,Z);
    }
  }
}

function canopy(m){
  // y, half width at glass base, half width at roof rail, base z, roof rail z, crown z
  const sections=[
    [-1.654,.694,.68,.829,.854,.887],[-1.308,.756,.651,.843,.968,1.006],
    [-.927,.792,.639,.825,1.142,1.186],[-.704,.807,.643,.817,1.224,1.263],
    [-.605,.813,.652,.808,1.244,1.282],[-.367,.819,.657,.802,1.251,1.289],
    [-.078,.826,.661,.788,1.238,1.277],[.046,.829,.676,.779,1.205,1.243],
    [.294,.83,.704,.765,1.088,1.133],[.552,.816,.733,.748,.946,.989],
    [.805,.772,.752,.739,.818,.851],[.889,.731,.728,.741,.769,.817]];
  const roof=(x,y,k=0)=>{
    const [,w,,e,z]=sample(sections,y);
    return [w*x,y,z+(e-z)*x*x+k];
  };
  const side=(s,y,t,k=0)=>{
    const [b,w,z,e]=sample(sections,y);
    return [s*(lerp(b,w,t)+.007*sin(t*PI)+k),y,lerp(z,e,t)];
  };
  for(let j=1;j<sections.length;j++){
    const l=sections[j-1][0],r=sections[j][0],mid=(l+r)*.5;
    const isRoof=mid>=-.704&&mid<.046;
    m.patch(18,2,(u,v)=>roof(2*u-1,lerp(l,r,v)),isRoof?shell:glass,Z);
    if(isRoof)for(const [x,w] of [[-.333,.165],[-.141,.027]]){
      m.patch(4,2,(u,v)=>roof((x+w*u)/sample(sections,lerp(l,r,v))[1],lerp(l,r,v),.0035),white,Z);
    }
    for(const s of sides){
      m.patch(2,3,(u,v)=>side(s,lerp(l,r,u),v),mid<-.927||mid>.805?shell:glass,[s,0,0]);
      m.beam(roof(s,l,.003),roof(s,r,.003),mid<-.704?.083:.052,.038,shell);
      m.beam(side(s,l,.032,.009),side(s,r,.032,.009),.036,.035,black);
      m.beam(side(s,l,.014,.009),side(s,r,.014,.009),.035,.014,shell);
      m.beam(side(s,l,.116,.002),side(s,r,.116,.002),.019,.007,al);
    }
  }
  for(const s of sides) {
    // C pillar, small triangular light near the door and satin black B pillar.
    m.patch(10,3,(u,v)=>side(s,lerp(-.946+.14*v,-.833+.14*v,u),v,.009),shell,[s,0,0]);
    m.patch(3,5,(u,v)=>side(s,lerp(-.486-.075*v,-.439-.075*v,u),v,.005),black,[s,0,0]);
    m.line(seq(8,i=>side(s,.474+.064*i/7,i/7,.008)),.009,black);
    m.line(seq(16,i=>side(s,lerp(.047,.805,i/15),.965,.012)),.013,black,6);
    m.line(seq(15,i=>side(s,lerp(-.823,.621,i/14),.948,.007)),.009,black,6);
    // Two-point low detached mirrors, angular pod and reflective insert.
    m.beam([.79*s,.573,.811],[.949*s,.515,.923],.039,.047,black,Y);
    m.beam([.78*s,.498,.791],[.951*s,.504,.901],.031,.027,black,Y);
    const p=[.998*s,.516,.951],ax=[[s*.991,-.134,0],[s*.134,.991,0],Z];
    m.box(p,[.192,.128,.081],black,ax);
    m.box(plus(p,[s*.003,.007,.027]),[.199,.131,.056],shell,ax);
    m.box(plus(p,[-.011*s,-.066,.004]),[.166,.012,.068],mirrors,ax);
    m.box(plus(p,[s*.01,.07,.01]),[.139,.008,.012],drl,ax);
    // Hood and windscreen boundary.
    m.line(seq(16,i=>roof(s*i/15,.843,.005)),.013,black);
    m.line(seq(16,i=>roof(s*i/15,.047,.004)),.016,black);
    m.line(seq(16,i=>roof(s*i/15,-.701,.009)),.014,black);
    m.beam(roof(s*.846,.728,.022),roof(s*.028,.776,.015),.015,.013,black);
    // Slanted buttress down to the rear shoulder.
    m.quad(side(s,-.782,.994,.031),side(s,-1.527,.986,.037),surface(s*.863,-1.708,.006),surface(s*.861,-.816,.006),shell,[s,0,.4]);
  }
  for(let i=0;i<9;i++){
    const y=-1.625+.098*i;
    m.patch(12,2,(u,v)=>roof((2*u-1)*.965,y+.079*v,.049-.023*v),carbon,Z);
    m.patch(12,1,(u,v)=>roof((2*u-1)*.965,y,.049-.026*v),trim,[0,-1,0]);
  }
}
const glyphs={
  T:['11111','00100','00100','00100','00100','00100','00100'],
  E:['1111','1000','1000','1110','1000','1000','1111'],
  R:['1110','1001','1001','1110','1010','1001','1001'],
  N:['10001','11001','11001','10101','10011','10011','10001'],
  0:['01110','11011','11011','11011','11011','11011','01110'],
  6:['01111','11000','11000','11110','11011','11011','01110']
};
function lettering(m,origin,right,up,h,text,color,out,slant=0) {
  let width=Array.from(text).reduce((n,c)=>n+glyphs[c][0].length+1,-1);
  let pen=-width/2;
  for(const ch of text){
    const mat=glyphs[ch],step=h/7;
    mat.forEach((row,y)=>{
      for(const run of row.matchAll(/1+/g)){
        const x=pen+run.index,w=run[0].length;
        const point=(a,b)=>plus(origin,plus(mul(right,(x+a+slant*(3.5-y-b))*step),mul(up,(3.5-y-b)*step)));
        m.quad(point(0,0),point(w,0),point(w,1),point(0,1),color,out);
      }
    });
    pen+=mat[0].length+1;
  }
}

function ends(m){
  for(const end of sides){
    const front=end>0,y=front?nose:rear,normal=[0,end,0];
    const [w,h,c]=sample(stations,y);
    const pt=(x,z,k=0)=>[x,y+k*end,z];
    const plate=(x,z,k,l,t,col)=>m.box(pt(x,z,k),[l,.012,t],col);
    m.patch(36,3,(u,v)=>{
      const x=w*(2*u-1),top=surface(x,y)[2];
      return pt(x*(.955+v*.045),lerp(.192,top,v));
    },shell,normal);
    m.box(pt(0,.198,.007),[1.723,.135,.091],black);
    m.box(pt(0,.177,.026),[1.764,.162,.024],carbon);
    if(front){
      m.box(pt(0,.404,.003),[1.639,.079,.19],black);
      plate(0,.292,.051,.936,.127,slot);
      for(let i=-4;i<=4;i++)plate(.092*i,.291,.060,.009,.115,trim);
      for(let i=0;i<3;i++)plate(0,.249+i*.039,.065,.939,.009,carbon);
      m.box(pt(0,.378,.044),[1.683,.07,.037],shell);
      plate(0,.439,.048,.672,.078,slot);
      plate(0,.462,.06,.669,.006,steel);
      m.quad(pt(-.049,.478,.065),pt(.049,.478,.065),pt(.014,.425,.065),pt(-.014,.425,.065),brass,normal);
      for(const s of sides){
        const x=.574*s;
        plate(x,.459,.049,.435,.137,trim);
        plate(x,.456,.057,.416,.121,glass);
        for(let i=0;i<3;i++){
          const b=x+s*(.13-i*.131);
          plate(b,.464,.066,.112,.071,steel);
          plate(b,.465,.074,.094,.048,mirrors);
          plate(b,.482,.083,.093,.014,drl);
          plate(b,.454,.083,.094,.012,drl);
        }
        plate(.797*s,.457,.067,.027,.11,amber);
        plate(.657*s,.292,.037,.268,.129,slot);
        for(let i=0;i<3;i++)plate(.657*s,.253+.038*i,.051,.247,.011,trim);
        plate(.657*s,.233,.06,.191,.012,drl);
        m.beam(pt(.803*s,.335,.058),pt(.824*s,.201,.058),.052,.046,shell,Y);
        m.beam(pt(.479*s,.359,.062),pt(.503*s,.201,.058),.056,.05,shell,Y);
        plate(.685*s,.195,.112,.324,.012,orange);
        plate(.276*s,.411,.061,.108,.015,amber);
      }
      for(const [x,r] of [[-.333,.165],[-.141,.027]]){
        m.patch(6,1,(u,v)=>pt(x+r*u,lerp(.499,surface(x+r*u,y)[2],v),.003),white,normal);
        plate(x+r/2,.378,.081,r,.037,white);
      }
    }else{
      // Dark recessed taillight assembly, narrow amber signals, central badge.
      plate(0,.657,.014,1.665,.193,black);
      plate(0,.673,.024,1.604,.124,slot);
      for(const s of sides) {
        plate(.552*s,.663,.031,.466,.127,darkRed);
        for(let i=0;i<3;i++)plate(s*(.705-i*.152),.671,.046,.131,.067,red);
        plate(.551*s,.619,.049,.442,.013,red);
        plate(.798*s,.669,.039,.024,.124,amber);
        plate(.282*s,.641,.044,.046,.028,al);
        plate(.575*s,.453,.021,.437,.145,slot);
        for(let i=0;i<4;i++)plate(.572*s,.399+i*.035,.035,.426,.011,trim);
        m.box(pt(s*.601,.938,-.04),[.053,.124,.209],black);
        for(const d of sides){
          const x=(.621+d*.083)*s;
          m.tube(pt(x,.295,-.122),pt(x,.295,.113),.074,steel,24);
          m.tube(pt(x,.295,.114),pt(x,.295,.116),.061,slot,24);
          m.tube(pt(x,.295,.118),pt(x,.295,.12),.042,black,16);
        }
      }
      lettering(m,pt(0,.673,.043),X,Z,.072,'TERN',al,normal);
      plate(0,.452,.022,.398,.132,slot);
      plate(0,.451,.032,.367,.107,white);
      lettering(m,pt(0,.448,.044),X,Z,.075,'06',black,normal,.18);
      m.box(pt(0,.245,.007),[.883,.141,.178],carbon);
      for(let i=-3;i<=3;i++)m.box(pt(i*.122,.219,.05),[.016,.196,.143],slot);
      // Spoiler with angled end plates.
      m.box(pt(0,1.023,-.047),[1.792,.179,.036],carbon,[X,[0,.993,-.118],[0,.118,.993]]);
      plate(0,1.036,.043,1.768,.013,red);
      for(const s of sides)m.box(pt(.887*s,1.031,-.042),[.021,.253,.122],shell);
    }
  }
  for(const s of sides){
    m.patch(24,10,(u,v)=>{
      const y=.005+.20*cos(u*tau)*v,z=.46+.193*sin(u*tau)*v;
      return [s*(sideX(y,z)+.006),y,z];
    },white,[s,0,0]);
    // A flush graphic. Follow the door crease without burying the numerals.
    lettering(m,[.92*s,.006,.458],[0,s,0],Z,.184,'06',black,[s,0,0],.18);
  }
}

function wheel(m,s,ay) {
  const origin=[s*track,ay,hubZ],out=[s,0,0];
  const pt=(d,r=0,a=0)=>plus(origin,[d*s,r*cos(a),r*sin(a)]);
  const turn=(d1,r1,d2,r2,col,n=48)=>{
    const normal=a=>unit([s*(r2-r1),(d1-d2)*cos(a),(d1-d2)*sin(a)]);
    for(let j=0;j<n;j++){
      const a=tau*j/n,b=tau*(j+1)/n;
      m.quad(pt(d1,r1,a),pt(d2,r2,a),pt(d2,r2,b),pt(d1,r1,b),col,[normal(a),normal(a),normal(b),normal(b)]);
    }
  };
  const profile=(cols,ring,n=48)=>{for(let i=1;i<ring.length;i++)turn(...ring[i-1],...ring[i],Array.isArray(cols[0])?cols[i-1]:cols,n);};
  profile(rubber,[[.118,.24],[.131,.249],[.135,.277],[.13,.305],[.117,.327],[.095,.34],[.082,.342]]);
  const treadBand=[[.082,.342],[.047,.342],[.041,.335],[.035,.342],[-.025,.342],[-.031,.334],[-.037,.342],[-.091,.342],[-.122,.325],[-.132,.299],[-.125,.231]];
  profile(tread,treadBand,36);
  turn(-.125,.231,-.125,.005,slot,24);
  for(let j=0;j<42;j++){
    const t=tau*j/42;
    for(const a of sides)m.quad(pt(.119*a,.327,t),pt(.04*a,.343,t+.047),pt(.04*a,.343,t+.069),pt(.119*a,.327,t+.02),slot,[0,cos(t),sin(t)]);
  }
  profile([steel,al,al,steel,brass2,carbon],[[.075,.23],[.122,.236],[.13,.24],[.129,.25],[.126,.253],[.116,.244],[.111,.239]]);
  turn(.075,.23,-.12,.231,black,36);
  turn(.134,.285,.134,.291,trim);
  turn(.135,.262,.136,.265,black);
  // Disc, cut-outs, calliper, cap and studs.
  turn(.047,.035,.047,.204,steel,36);
  turn(.049,.092,.049,.108,trim,28);
  turn(.048,.184,.048,.188,trim,36);
  m.box(plus(origin,[s*.064,-.152,.015]),[.049,.079,.192],shell);
  for(let j=0;j<24;j++){
    const p=pt(.05,.165,tau*j/24);
    m.tri(plus(p,[0,.008,.004]),plus(p,[0,-.008,.004]),plus(p,[0,0,-.009]),slot,out);
  }
  for(let j=0;j<5;j++){
    const a=tau*j/5+.09;
    const radii=[.047,.089,.189,.227,.236],sweep=[0,0,.066,.121,.121],halfAngle=[.44,.287,.13,.175,.21],offset=[.133,.123,.102,.119,.122];
    for(let i=1;i<radii.length;i++){
      const b=(k,h,z)=>pt(offset[k]+z,radii[k],a+sweep[k]+h*halfAngle[k]);
      m.quad(b(i-1,-1,0),b(i,-1,0),b(i,1,0),b(i-1,1,0),brass,out);
      for(const l of sides){
        m.quad(b(i-1,l,0),b(i,l,0),b(i,l,-.029),b(i-1,l,-.029),brass2,[0,-sin(a)*l,cos(a)*l]);
        m.quad(b(i-1,l*.94,.001),b(i,l*.94,.001),b(i,l,.001),b(i-1,l,.001),al,out);
      }
    }
    m.tube(pt(.124,.047,a),pt(.143,.047,a),.01,steel,6);
  }
  m.tube(pt(.045),pt(.13),.065,brass,20);
  m.tube(pt(.129),pt(.14),.036,black,20);
  m.tube(pt(.14),pt(.143),.022,brass,12);
}
export function build() {
  const m=new Mesh();
  body(m); canopy(m); ends(m);
  for(const ay of [axle,-axle])for(const s of sides){m.group++;wheel(m,s,ay);}
  return m;
}
