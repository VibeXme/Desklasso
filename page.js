/* Guide pages: fade things in as they scroll into view, copy buttons on commands, and tab groups. */
{
const still=matchMedia("(prefers-reduced-motion:reduce)").matches;
if(!still&&"IntersectionObserver" in window){
 const io=new IntersectionObserver(es=>{for(const e of es)if(e.isIntersecting){e.target.classList.add("seen");io.unobserve(e.target)}},{rootMargin:"0px 0px -8% 0px"});
 for(const sel of ["main .band h2","main .band .lede",".tile",".steps li",".list li",".next a",".note",".band pre"]){let n=0;
  document.querySelectorAll(sel).forEach(el=>{el.classList.add("rv");el.style.setProperty("--i",Math.min(n++,6));io.observe(el)})}
}
for(const pre of document.querySelectorAll("pre")){const b=document.createElement("button");b.type="button";b.className="copy";b.textContent="Copy";
 b.onclick=()=>navigator.clipboard?.writeText(pre.querySelector("code").textContent).then(()=>{b.textContent="Copied";setTimeout(()=>b.textContent="Copy",1500)});pre.append(b)}
for(const box of document.querySelectorAll("[data-tabs]")){const tabs=[...box.querySelectorAll("[role=tab]")],panes=[...box.querySelectorAll("[role=tabpanel]")];
 const show=i=>{tabs.forEach((t,n)=>{t.setAttribute("aria-selected",n===i);t.tabIndex=n===i?0:-1});panes.forEach((p,n)=>p.hidden=n!==i)};
 tabs.forEach((t,i)=>t.onclick=()=>show(i));box.querySelector("[role=tablist]").onkeydown=e=>{const d={ArrowRight:1,ArrowLeft:-1}[e.key];if(!d)return;
  const i=(tabs.findIndex(t=>t.getAttribute("aria-selected")==="true")+d+tabs.length)%tabs.length;show(i);tabs[i].focus()};show(0)}
}
/* Theme picker: the new colours spread out from the button. */
{
const still=matchMedia("(prefers-reduced-motion:reduce)").matches,box=document.getElementById("themes"),det=document.getElementById("theme");
if(box&&window.vmaxTheme){
 const option=([v,n])=>`<label><input type="radio" name="theme" value="${v}">${n}${v?`<i data-theme="${v}"></i>`:""}</label>`;
 box.innerHTML=[["","Match my device"],["light","Light"],["dark","Dark"]].map(option).join("")+"<p>Catppuccin</p>"+[["latte","Latte"],["frappe","Frappé"],["macchiato","Macchiato"],["mocha","Mocha"]].map(option).join("");
 const mark=()=>{const i=[...box.querySelectorAll("input")].find(i=>i.value===vmaxTheme.saved);if(i)i.checked=true};mark();
 new MutationObserver(mark).observe(document.documentElement,{attributeFilter:["data-theme"]});
 box.onchange=e=>{const go=()=>vmaxTheme.pick(e.target.value),r=det.getBoundingClientRect(),at=`at ${r.left+r.width/2}px ${r.top+r.height/2}px`;
  if(still||!document.startViewTransition)return go();
  document.startViewTransition(go).ready.then(()=>document.documentElement.animate({clipPath:[`circle(0 ${at})`,`circle(150vmax ${at})`]},{duration:650,easing:"ease-in-out",pseudoElement:"::view-transition-new(root)"})).catch(()=>{})};
 det.addEventListener("keydown",e=>{if(e.key==="Escape"){det.open=false;det.firstElementChild.focus()}});
 document.addEventListener("click",e=>{if(!det.contains(e.target))det.open=false});
}
/* Tiles and guide cards lean toward the pointer. */
if(!still&&matchMedia("(hover:hover)").matches)for(const el of document.querySelectorAll(".tile,.next a")){
 el.addEventListener("pointermove",e=>{const r=el.getBoundingClientRect(),x=(e.clientX-r.left)/r.width-.5,y=(e.clientY-r.top)/r.height-.5;el.style.transform=`perspective(700px) rotateX(${(-y*7).toFixed(2)}deg) rotateY(${(x*9).toFixed(2)}deg) translateY(-3px)`});
 el.addEventListener("pointerleave",()=>{el.style.transform=""})}
}
