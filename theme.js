/* Loaded in the head so the page is never drawn in the wrong colours first. Nothing chosen means the device's own light or dark setting. */
{
const names=["light","dark","latte","frappe","macchiato","mocha"],device=matchMedia("(prefers-color-scheme:dark)");
let saved=null;try{saved=localStorage.getItem("vmax-theme")}catch{}
const show=()=>{document.documentElement.dataset.theme=names.includes(saved)?saved:device.matches?"dark":"light"};
show();device.addEventListener("change",show);
/* Another open tab changed it. */
addEventListener("storage",e=>{if(e.key==="vmax-theme"){saved=e.newValue;show()}});
window.vmaxTheme={get saved(){return names.includes(saved)?saved:""},pick(t){saved=t;try{localStorage.setItem("vmax-theme",t)}catch{}show()}};
}
