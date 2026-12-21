"use strict";

async function startCompanion() {
  const info=await invoke("scene");
  if(info.lockdown)return toast("Worldpapers is paused in Lockdown.");
  const ready=info.runtime && info.world;
  const options=[];
  if(ready)options.push([info.enabled?"Minimize Twyn":info.link?"Connect and place":"Place in this world","place"]);
  if(info.enabled)options.push(["Remove from Worldpapers","remove"]);
  if(info.installed&&!ready)options.push(["Open Worldpapers","open"]);
  const message=ready
    ? (info.link?"This enables the Twyn desklet from your Worldpapers installation. ":"")+"Drag your twyn to move it. Tap to talk. Open the HUD chat in Recent to continue on desktop. Delete that chat to start a fresh HUD conversation."
    : !info.installed?"This feature needs Worldpapers on Cinnamon. A public installer isn’t available yet."
    : !info.runtime?"Install the Worldpapers Twyn desklet for Cinnamon first."
    : "Apply a scanned world in Worldpapers, then come back here.";
  const choice=await choices("Twyn in Worldpapers",message,options);
  if(!choice)return;
  try{
    if(choice==="open")await invoke("open_worldpapers");
    else await invoke("set_world",{enable:choice==="place"});
  }catch(e){toast(String(e));}
}

invoke("scene").then(info=>{
  if(!info.preview)return;
  const canvas=h("canvas",{width:70,height:80});
  document.body.append(h("div",{id:"test"},canvas,h("b",{},"TESTING")));
  const c=canvas.getContext("2d");
  function dance(ms){
    const t=ms/260,s=Math.sin(t),b=Math.cos(t);
    c.clearRect(0,0,70,80);
    c.strokeStyle="#b5eeff";c.lineWidth=4;c.lineCap="round";
    function point(x,y,z=0){
      const k=110/(110+x*s+z*b);
      return [35+k*(x*b-z*s),39+k*(y+3*s*s)];
    }
    function line(...points){
      c.beginPath();
      for(const p of points)c.lineTo(...point(...p));
      c.stroke();
    }
    c.beginPath();c.arc(...point(0,-23),6,0,Math.PI*2);c.stroke();
    line([0,-15],[0,6]);
    for(const i of [-1,1]){
      line([0,-11],[12*i,-7+8*s*i],[18*i,-15+14*s*i,5]);
      line([0,6],[8*i,16+5*s*i,6],[12*i,27+5*s*i]);
    }
    requestAnimationFrame(dance);
  }
  requestAnimationFrame(dance);
});
