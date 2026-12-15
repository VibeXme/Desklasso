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
