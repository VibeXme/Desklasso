/* 3D scenes for the guide pages. One small WebGL renderer, one scene per canvas (data-scene).
   Drag to turn a scene. With reduced motion, scenes hold still and only move when dragged. */
{
const still=matchMedia("(prefers-reduced-motion:reduce)").matches,D2R=Math.PI/180;
const hex=x=>[1,3,5].map(i=>parseInt(x.slice(i,i+2),16)/255);
const mix=(a,b,t)=>"#"+[1,3,5].map(i=>Math.round(parseInt(a.slice(i,i+2),16)*(1-t)+parseInt(b.slice(i,i+2),16)*t).toString(16).padStart(2,"0")).join("");
const css=n=>{const v=getComputedStyle(document.documentElement).getPropertyValue("--"+n).trim();return /^#[0-9a-f]{6}$/i.test(v)?v:null};
function gl3(c){
 const g=c.getContext("webgl",{antialias:true,alpha:true,premultipliedAlpha:false});if(!g)return null;
 const sh=(t,s)=>{const o=g.createShader(t);g.shaderSource(o,s);g.compileShader(o);return o},p=g.createProgram();
 g.attachShader(p,sh(g.VERTEX_SHADER,`attribute vec3 a,n;uniform mat4 PV,M;uniform vec3 S;varying vec3 N,W;
void main(){vec4 w=M*vec4(a*S,1.);W=w.xyz;N=mat3(M[0].xyz,M[1].xyz,M[2].xyz)*(n/S);gl_Position=PV*w;}`));
 g.attachShader(p,sh(g.FRAGMENT_SHADER,`precision highp float;uniform vec3 A;uniform float shine,glow;varying vec3 N,W;
void main(){vec3 n=normalize(N),v=normalize(-W),l=normalize(vec3(-.45,.8,.55)),r=reflect(-v,n);float e=pow(1.-max(dot(n,v),0.),4.);
vec3 c=A*(.42+.18*n.y+.6*max(dot(n,l),0.))+shine*(smoothstep(.4,.9,r.y)*(.08+.7*e)+.45*pow(max(dot(r,l),0.),48.));
gl_FragColor=vec4(mix(c,A*1.25+.1,glow),1.);}`));
 g.linkProgram(p);g.useProgram(p);g.enable(g.DEPTH_TEST);
 const U={};for(const k of ["PV","M","S","A","shine","glow"])U[k]=g.getUniformLocation(p,k);
 const at=["a","n"].map(k=>g.getAttribLocation(p,k));at.forEach(i=>g.enableVertexAttribArray(i));
 const mesh=f=>{const o=[],N=28;for(let i=0;i<N;i++)for(let j=0;j<N;j++){const q=[f(i/N,j/N),f((i+1)/N,j/N),f((i+1)/N,(j+1)/N),f(i/N,(j+1)/N)];for(const k of [0,1,2,0,2,3])o.push(...q[k])}
  const b=g.createBuffer();g.bindBuffer(g.ARRAY_BUFFER,b);g.bufferData(g.ARRAY_BUFFER,new Float32Array(o),g.STATIC_DRAW);return {b,n:o.length/6}};
 const pw=(v,e)=>Math.sign(v)*Math.abs(v)**e;
 const solid=(e,q)=>mesh((u,v)=>{const w=u*2*Math.PI,t=(v-.5)*Math.PI,C=Math.max(0,Math.cos(t)),s=Math.sin(t),x=Math.cos(w),y=Math.sin(w);
  return [C**e*pw(x,q),C**e*pw(y,q),pw(s,e),C**(2-e)*pw(x,2-q),C**(2-e)*pw(y,2-q),pw(s,2-e)]});
 const M3={ball:solid(1,1),box:solid(.2,.2),slab:solid(.15,.4),disc:solid(.3,1),
  ring:mesh((u,v)=>{const w=u*2*Math.PI,t=v*2*Math.PI,r=.82+.18*Math.cos(t);return [r*Math.cos(w),r*Math.sin(w),.18*Math.sin(t),Math.cos(t)*Math.cos(w),Math.cos(t)*Math.sin(w),Math.sin(t)]})};
 let PV=null;
 return {M3,
  begin(w,h,fov=30){g.viewport(0,0,w,h);g.clearColor(0,0,0,0);g.clear(g.COLOR_BUFFER_BIT|g.DEPTH_BUFFER_BIT);
   const f=1/Math.tan(fov/2*D2R),n=.5,z=200;PV=new DOMMatrix([f*h/w,0,0,0,0,f,0,0,0,0,(z+n)/(n-z),-1,0,0,2*z*n/(n-z),0]);g.uniformMatrix4fv(U.PV,false,PV.toFloat32Array());return PV},
  put(m,M,S,col,shine=.6,glow=0){g.bindBuffer(g.ARRAY_BUFFER,m.b);at.forEach((i,k)=>g.vertexAttribPointer(i,3,g.FLOAT,false,24,k*12));
   g.uniformMatrix4fv(U.M,false,M.toFloat32Array());g.uniform3fv(U.S,S);g.uniform3fv(U.A,hex(col));g.uniform1f(U.shine,shine);g.uniform1f(U.glow,glow);g.drawArrays(g.TRIANGLES,0,m.n)}};
}
const turn=(m,x,y,z,a)=>m.rotateAxisAngle(x,y,z,a);
const onto=(PV,M,p,w,h)=>{const q=PV.multiply(M).transformPoint(new DOMPoint(...p));return q.w>0?[w/2*(1+q.x/q.w),h/2*(1-q.y/q.w)]:null};
const bez=(a,b,c,t)=>a.map((v,i)=>(1-t)**2*v+2*(1-t)*t*b[i]+t*t*c[i]);
const C={cyan:"#19dceb",orange:"#ff7a00",ink:"#0b1720",dark:"#1b222b",steel:"#c9d3dc",white:"#f3f6f9"};

/* Each scene gets the renderer, a 2D overlay context, and returns draw(t, M, size). */
const SCENES={
 /* A monitor and a phone. Your touches fly to the PC in orange, the picture comes back in cyan. Click to send a burst. */
 link(R,ui){
  let burst=[];ui.onpress=t=>{for(let i=0;i<6;i++)burst.push(t+i*70)};
  ui.label("Click to send input",true);
  return (t,M,o)=>{
   const {M3}=R,mon=M.translate(-.75,.15,0),phone=turn(turn(M.translate(.95,-.4,.3),0,1,0,-22),0,0,1,-6);
   R.put(M3.box,mon,[.95,.58,.05],C.dark,.9);R.put(M3.box,mon.translate(0,0,.045),[.88,.51,.01],"#0e3440",.15);
   R.put(M3.box,M.translate(-.75,-.6,-.02),[.08,.25,.04],C.steel,.8);R.put(M3.slab,M.translate(-.75,-.86,0),[.4,.03,.22],C.steel,.8);
   R.put(M3.slab,phone,[.5,.25,.04],C.dark,1);R.put(M3.slab,phone.translate(0,0,.035),[.46,.22,.008],"#0e3440",.15);
   /* a small game on both screens */
   const aim=Math.sin(t/900)*.25;
   for(const [S,k] of [[mon.translate(0,0,.06),1],[phone.translate(0,0,.045),.5]]){R.put(M3.box,S.translate(0,-.36*k,0),[.86*k,.12*k,.004],"#2a929d",.3);
    R.put(M3.ring,S.translate(aim*k*1.2,.08*k,.005),[.1*k,.1*k,.02],C.orange,.6,.4)}
   const a=[.95,-.4,.4],b=[-.75,.15,.12],top=[.15,1.2,.6];
   for(let i=0;i<5;i++){const f=((t/1400+i/5)%1);R.put(M3.ball,M.translate(...bez(a,top,b,f)),[.04,.04,.04],C.orange,.5,.5);
    const g=((t/1400+i/5+.1)%1);R.put(M3.ball,M.translate(...bez(b,[.15,.85,.8],a,g)),[.035,.035,.035],C.cyan,.5,.5)}
   burst=burst.filter(s=>t-s<900);for(const s of burst){const f=Math.max(0,(t-s)/900);R.put(M3.ball,M.translate(...bez(a,top,b,f)),[.07,.07,.07],C.orange,.6,.8)}
  }},
 /* A laptop running the self-test. */
 laptop(R,ui){
  const lines=["$ ./Rigloop-Linux-x86_64.AppImage --self-test","Screen capture ......... ok","Video encoding ......... ok","Video decoding ......... ok","Ready to host and view."];
  let start=performance.now();ui.onpress=t=>{start=t};ui.label("Click to run it again",true);
  return (t,M,o)=>{
   const {M3}=R,lid=turn(M.translate(0,-.45,0),1,0,0,-14);
   R.put(M3.slab,M.translate(0,-.5,.55),[1.35,.05,.6],C.steel,.9);R.put(M3.box,M.translate(0,-.44,.42),[.98,.006,.3],mix(C.steel,"#000000",.2),.3);
   R.put(M3.slab,M.translate(0,-.44,1),[.3,.004,.13],mix(C.steel,"#000000",.12),.6);
   const S=lid.translate(0,.8,0);R.put(M3.slab,S,[1.35,.8,.035],C.steel,.9);R.put(M3.box,S.translate(0,0,.042),[1.26,.72,.006],"#0b1720",.12);
   /* text, drawn on the screen plane with the screen's own skew */
   const p0=onto(o.PV,S,[-1.18,.64,.04],o.w,o.h),p1=onto(o.PV,S,[1.18,.64,.04],o.w,o.h),p2=onto(o.PV,S,[-1.18,-.64,.04],o.w,o.h);
   o.after(g=>{if(!p0||!p1||!p2)return;const W=720,H=396;g.setTransform((p1[0]-p0[0])/W,(p1[1]-p0[1])/W,(p2[0]-p0[0])/H,(p2[1]-p0[1])/H,p0[0],p0[1]);
    g.font="25px ui-monospace,Consolas,monospace";g.textBaseline="top";const n=(t-start)/28;let left=still?1e9:n;
    let cx=18,cy=26;lines.forEach((L,i)=>{const k=Math.max(0,Math.min(L.length,Math.floor(left)));left-=L.length+12;if(!k)return;const s=L.slice(0,k),ok=s.endsWith(" ok"),y=26+i*56;
     g.fillStyle=i===0?"#9fb6c3":i===4?C.cyan:"#e8f4f8";const body=ok?s.slice(0,-2):s;g.fillText(body,18,y);cx=18+g.measureText(body).width;cy=y;
     if(ok){g.fillStyle="#7ee08f";g.fillText("✓ ok",cx,y);cx+=g.measureText("✓ ok").width}});
    if(!still&&(t/450|0)%2){g.fillStyle=C.cyan;g.fillRect(cx+6,cy,12,26)}
    g.setTransform(1,0,0,1,0,0)});
  }},
 /* The globe: your PC and your phone far apart, a direct path and a relay above. Click to cut the direct path. */
 globe(R,ui){
  let cut=false;ui.onpress=()=>{cut=!cut;ui.label(cut?"Direct path cut: the relay takes over. Click to restore.":"Click to cut the direct path",true)};
  ui.label("Click to cut the direct path",true);
  const ll=(la,lo,r=1)=>[r*Math.cos(la*D2R)*Math.sin(lo*D2R),r*Math.sin(la*D2R),r*Math.cos(la*D2R)*Math.cos(lo*D2R)];
  return (t,M,o)=>{
   const {M3}=R,G=turn(M,0,1,0,-20+(still?0:Math.sin(t/3500)*28));
   R.put(M3.ball,G,[.995,.995,.995],"#14526a",1);
   for(let la=-60;la<=60;la+=30)R.put(M3.ring,turn(G.translate(0,Math.sin(la*D2R),0),1,0,0,90),[Math.cos(la*D2R)*1.005,Math.cos(la*D2R)*1.005,.01],"#2a929d",.2);
   for(let lo=0;lo<180;lo+=30)R.put(M3.ring,turn(G,0,1,0,lo),[1.005,1.005,.01],"#2a929d",.2);
   /* land blobs */
   const on=(la,lo,r)=>turn(turn(G,0,1,0,lo),1,0,0,-la).translate(0,0,r);
   for(const [la,lo,a,b] of [[20,-30,.3,.22],[-12,-8,.2,.26],[42,38,.28,.17],[2,82,.25,.19],[-30,130,.2,.15],[52,-100,.26,.18],[-22,-150,.22,.16],[-50,40,.22,.1],[10,150,.24,.18]])R.put(M3.disc,on(la,lo,.985),[a,b,.022],"#2f9f78",.25);
   const home=ll(25,-20,1.02),you=ll(15,60,1.02),relay=ll(42,20,1.45);
   for(const [la,lo,cl] of [[25,-20,C.orange],[15,60,C.cyan]]){const P=on(la,lo,1.01),k=.11+.04*Math.sin(t/300);R.put(M3.ball,P.translate(0,0,.05),[.07,.07,.07],cl,.6,.6);R.put(M3.ring,P,[k,k,.02],cl,.3,.6)}
   R.put(M3.box,G.translate(...relay),[.1,.06,.06],C.white,.9,cut?.5:0);R.put(M3.box,G.translate(...relay).translate(.2,0,0),[.1,.02,.08],C.cyan,.9);R.put(M3.box,G.translate(...relay).translate(-.2,0,0),[.1,.02,.08],C.cyan,.9);
   const mid=ll(22,20,1.35);
   for(let i=0;i<8;i++){const f=((t/1600+i/8)%1);
    if(!cut)R.put(M3.ball,G.translate(...bez(home,mid,you,f)),[.035,.035,.035],C.orange,.5,.6);
    else{const half=f<.5;R.put(M3.ball,G.translate(...(half?bez(home,ll(38,-5,1.4),relay,f*2):bez(relay,ll(33,42,1.4),you,f*2-1))),[.035,.035,.035],C.cyan,.5,.6)}}
   if(cut){const x=G.translate(...bez(home,mid,you,.5));R.put(M3.box,turn(x,0,0,1,45),[.12,.02,.02],"#ff5a5a",.4,.6);R.put(M3.box,turn(x,0,0,1,-45),[.12,.02,.02],"#ff5a5a",.4,.6)}
  }}
};

for(const c of document.querySelectorAll("canvas[data-scene]")){
 const R=gl3(c);if(!R){c.parentElement.hidden=true;continue}
 const box=c.parentElement,over=document.createElement("canvas"),g=over.getContext("2d"),tip=box.querySelector(".tip");over.className="over";over.setAttribute("aria-hidden","true");box.append(over);
 const ui={onpress:null,label:(s)=>{if(tip)tip.textContent=s}};
 const draw=SCENES[c.dataset.scene](R,ui);
 let dist=+(c.dataset.dist||6.2),yaw=-12,tip3=8,vy=0,vt=0,grab=null,on=false,later=[];
 const frame=t=>{
  if(!on)return;const d=Math.min(devicePixelRatio||1,2),w=Math.round(c.clientWidth*d),h=Math.round(c.clientHeight*d);
  if(c.width!==w||c.height!==h){c.width=over.width=w;c.height=over.height=h}
  if(!grab){vy+=(-12-yaw)*.016*8-vy*.016*3;vt+=(8-tip3)*.016*12-vt*.016*4;yaw+=vy*.016;tip3+=vt*.016}
  const bob=still?0:Math.sin(t/1200)*.06,sway=still?0:Math.sin(t/1700)*6,PV=R.begin(w,h,30);
  const M=turn(turn(new DOMMatrix().translate(0,bob,-dist),1,0,0,tip3),0,1,0,yaw+sway);
  later=[];draw(t,M,{PV,w,h,after:f=>later.push(f)});
  g.clearRect(0,0,w,h);for(const f of later)f(g);
  if(!still||grab)requestAnimationFrame(frame);
 };
 const kick=()=>{if(on)requestAnimationFrame(frame)};
 new IntersectionObserver(e=>{const v=e[0].isIntersecting;if(v&&!on){on=true;requestAnimationFrame(frame)}on=v}).observe(c);
 over.onpointerdown=e=>{over.setPointerCapture(e.pointerId);grab={x:e.clientX,y:e.clientY,far:0};kick()};
 over.onpointermove=e=>{if(!grab)return;const x=e.clientX-grab.x,y=e.clientY-grab.y;grab.far+=Math.hypot(x,y);yaw+=x*.4;tip3=Math.max(-30,Math.min(50,tip3+y*.3));vy=x*15;vt=y*8;grab.x=e.clientX;grab.y=e.clientY};
 over.onpointerup=over.onpointercancel=()=>{if(grab&&grab.far<6)ui.onpress?.(performance.now());grab=null;if(still)setTimeout(()=>requestAnimationFrame(frame),0)};
 over.tabIndex=0;over.setAttribute("role","button");over.setAttribute("aria-label",box.dataset.label||"3D scene");
 over.onkeydown=e=>{if(e.key===" "||e.key==="Enter"){e.preventDefault();ui.onpress?.(performance.now());if(still)requestAnimationFrame(frame)}};
}
}
