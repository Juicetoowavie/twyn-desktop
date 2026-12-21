"use strict";

// One clock for playback and export, including the sky between shots.
function updateFilm(canvas, scenes, version, options={}) {
  const c=canvas.getContext("2d",{alpha:false});
  const crystal=document.createElement("canvas");
  let body;
  function resize(){
    // Match the final pixel grid so the compositor never resamples glyphs.
    const rect=canvas.getBoundingClientRect();
    canvas.width=Math.round(options.scale ? 1280*options.scale : rect.width*devicePixelRatio);
    canvas.height=Math.round(options.scale ? 720*options.scale : rect.height*devicePixelRatio);
    c.setTransform(canvas.width/1280,0,0,canvas.height/720,0,0);
    const side=Math.min(1024,Math.ceil(canvas.width*.36));
    if(body)body.resizeFilm(side);
    else crystal.width=crystal.height=side;
  }
  resize();
  const white="#f6f9ff", ice="#b5e6ff", silver="#a3abb3";
  const clamp=x=>Math.max(0,Math.min(1,x));
  const ease=(t,a,b)=>{
    const x=clamp((t-a)/(b-a));
    return x*x*x*(10+x*(6*x-15));
  };
  const envelope=(t,a,b,d,e)=>ease(t,a,b)*(1-ease(t,d,e));
  const starts=[];
  let duration=options.still ? 0 : 3900;
  for(const scene of scenes){starts.push(duration);duration+=scene.duration_ms;}
  const end=duration;
  if(!options.still)duration+=3500;
  // Stable positions keep the same sky through cuts, resizing and export.
  let seed=927;
  const random=()=> (seed=seed*16807%2147483647)/2147483647;
  const sky=Array.from({length:128},()=>({
    x:random()*1280, y:random()*720, depth:random(),
    phase:random()*Math.PI*2, tint:random()<.15
  }));
  function starfield(ms){
    const t=options.still ? 0 : ms/1000;
    const light=options.still ? 1 : envelope(ms,0,900,duration-900,duration);
    c.save();
    for(const s of sky){
      const x=(s.x+1280-t*(1+3*s.depth))%1280, y=s.y;
      const margin=Math.min(x,1280-x,y,720-y);
      const distance=Math.hypot(x-640,(y-360)*1.45);
      const pulse=.64+.24*Math.sin(t*(.4+s.depth)+s.phase);
      c.globalAlpha=light*pulse*ease(margin,0,65)*ease(distance,155,440);
      c.fillStyle=s.tint ? "#bee6ff" : white;
      c.beginPath();
      c.arc(x,y,.48+.86*s.depth**3,0,Math.PI*2);
      c.fill();
    }
    c.restore();
  }
  if(!options.still && window.twynCharacter){
    try { body=window.twynCharacter(crystal,{film:true,shape:options.shape,color:options.color}); }
    catch { /* Use the light alone on systems without WebGL. */ }
  }
  const overlay=body && options.stage;
  if(overlay){
    crystal.className="film-glass";
    crystal.setAttribute("aria-hidden","true");
    overlay.append(crystal);
    // Compile the glass shader before starting the animation clock.
    body.frame(0,0,0,0,0);
  }
  function layer(opacity,paint) {
    if(opacity<=0)return;
    c.save();c.globalAlpha*=clamp(opacity);paint();c.restore();
  }
  function gradient(y,h,stops){
    const g=c.createLinearGradient(0,y,0,y+h);
    stops.forEach((color,i)=>g.addColorStop(i/(stops.length-1),color));
    return g;
  }
  function glow(x,y,w,h,color){
    c.save();c.translate(x,y);c.scale(w,h);
    const g=c.createRadialGradient(0,0,0,0,0,1);
    g.addColorStop(0,color);g.addColorStop(1,"rgba(0,0,0,0)");
    c.fillStyle=g;c.fillRect(-1,-1,2,2);c.restore();
  }
  function text(value,y,size,color=white,weight=400,x=640,max=1080){
    c.textAlign="center";c.textBaseline="middle";
    c.font=`${weight} ${size}px "Inter Tight",sans-serif`;
    c.letterSpacing=`${-size*(weight>=600 ? .028 : .006)}px`;
    c.fillStyle=color;c.fillText(value,x,y,max);
  }
  function words(value,y,size,reveal,weight=600){
    layer(reveal,()=>{
      c.translate(640,y+12*(1-reveal));
      const k=.964+.036*reveal;c.scale(k,k);
      c.shadowColor="rgba(160,223,255,.23)";c.shadowBlur=28;
      text(value,0,size,gradient(-size*.55,size*1.1,["#fff","#f4f8fd","#aebbc7"]),weight,0);
    });
  }
  function paragraph(value,y){
    c.font='400 33px "Inter Tight",sans-serif';c.letterSpacing="0px";
    const rows=[""];
    for(const word of value.split(/\s+/)){
      const row=rows.at(-1);
      if(row&&c.measureText(`${row} ${word}`).width>870)rows.push(word);
      else rows[rows.length-1]=(row+" "+word).trim();
    }
    rows.forEach((row,i)=>text(row,y+i*44,33,silver));
  }
  function pill(x,y,w,h,fill,edge){
    c.beginPath();c.roundRect(x,y,w,h,h/2);
    c.fillStyle=fill;c.fill();
    if(edge){c.strokeStyle=edge;c.lineWidth=1.4;c.stroke();}
  }
  function glass(t,form,mix,size,y){
    glow(640,y,size*.68,size*.58,"#102230");
    if(!body){
      glow(640,y,size*.21,size*.21,"#62bde9");
      glow(640,y,size*.09,size*.09,white);
      return;
    }
    body.frame(t,0,form,mix,0);
    if(overlay){
      // Let the compositor combine WebGL and text without copying pixels.
      crystal.style.opacity=c.globalAlpha;
      crystal.style.transform=`translate(-50%,${(y-360)/7.2-50}%) scale(${size/720})`;
    }else c.drawImage(crystal,640-size/2,y-size/2,size,size);
  }
  function opening(t){
    // Light catches the bevels before the whole object comes into focus.
    const reveal=ease(t,0,.56);
    layer(envelope(t,0,.36,.7,1),()=>{
      glass(.54+t*.93,0,0,545-155*reveal,354);
      glow(640,505,173,12,"#152f40");
      layer(ease(t,.22,.48),()=>text(version==="Preview"?"What’s new":`What’s new in ${version}`,557,26,silver));
    });
  }
  function closing(t){
    const f=envelope(t,.01,.4,.73,1);
    layer(f,()=>{
      glow(640,369,306,155,"#101b23");
      c.shadowColor="rgba(196,231,255,.42)";c.shadowBlur=42;
      text("twyn",350,145+6*f,white,700);
    });
  }
  function choose(t,research){
    // The options slide through a fixed focal plane, then settle.
    const values=research?["Quick","Standard","Deep"]:["Off","Ask first","Automatic"];
    const focus=research?1+ease(t,.27,.56):2-ease(t,.24,.55);
    const settled=ease(t,.51,.71);
    text(research?"Settings   /   General   /   Web research":"Abilities   /   Web search",221,26,silver);
    glow(640,361,275,118,"#0b1d29");
    for(let i=0;i<values.length;i++){
      const d=i-focus, sharp=1-clamp(Math.abs(d));
      layer((.27+.73*sharp)*(1-clamp(Math.abs(d)-1))*(1-settled*(1-sharp)),()=>{
        const x=640+d*338;
        c.shadowColor="rgba(139,213,255,.3)";c.shadowBlur=sharp*30;
        text(values[i],351,44+45*sharp,white,600,x,326);
      });
    }
    layer(settled,()=>{
      glow(640,420,106,7,"#255278");
      glow(640,420,67,1.6,ice);
      text(research?"Twyn compares sources and searches again.":"Twyn asks before each search.",501,30,silver);
    });
  }
  function approval(t){
    const done=ease(t,.63,.75),selected=ease(t,.31,.53);
    layer(1-done,()=>{
      text("Worldpapers   /   Permission",207,26,silver);
      words("Check free disk space?",303,58,1);
      text("df -h /",374,30,silver);
      layer(selected,()=>{
        glow(526,478,182,76,"#1d3848");
        pill(426,443,200,70,gradient(443,70,["#fff","#d5e6f1"]));
      });
      text("Decline",478,28,selected>.48?"#080e14":white,600,526);
      text("Allow once",478,28,silver,400,759);
    });
    words("Nothing ran.",360,66,ease(t,.68,.79));
  }
  function toggle(t,lock){
    const on=ease(t,.33,.54),after=ease(t,.5,.67);
    text(lock?"Settings   /   Access":"Settings   /   Sound & display",208,26,silver);
    words(lock?"Lockdown":"Background ambience",295,66,1);
    layer(on,()=>glow(640,413,208,105,"#153b52"));
    pill(544,362,192,102,gradient(362,102,["#080a0c","#191d23"]),"#393f44");
    layer(on,()=>pill(544,362,192,102,gradient(362,102,["#a0dafa","#477799","#2b495e"]),"#c0eaff"));
    const x=596+88*on;
    c.save();c.shadowColor="#000a";c.shadowBlur=13;c.shadowOffsetY=6;
    pill(x-43,370,86,86,gradient(370,86,["#fff","#e7eef2","#aab5be"]),"#ffffffda");
    c.restore();
    layer(after,()=>text(lock?"Keep chatting offline with installed models.":"Background sound is on.",542,30,silver));
  }
  function shot(scene,t){
    const kind=scene.demo;
    if(kind==="highlight"){
      words(scene.title,282,68,1);
      layer(ease(t,.09,.24),()=>paragraph(scene.detail,383));
    }else if(options.still && (kind==="navigate" || kind==="activity")){
      words(scene.steps?.join(" → ") || scene.title,282,54,1);
      paragraph(scene.detail,383);
    }else if(kind==="navigate"){
      const n=scene.steps.length,step=(n-1)*ease(t,.14,.56);
      scene.steps.forEach((label,i)=>{
        const delta=i-step;
        layer(1-clamp(Math.abs(delta)*.91),()=>text(label,331+delta*99,62,white,600));
      });
      layer(ease(t,.58,.72),()=>paragraph(scene.detail,456));
    }else if(kind==="activity"){
      const second=ease(t,.4,.59);
      glass(t*2,second<.5?1:2,Math.abs(1-2*second),405,310);
      layer(Math.abs(1-2*second),()=>text(second<.5?"Searching the web":"Reading a file",506,36,white,500));
    }else if(kind==="debug"){
      words("Ctrl  +  D",300,84,1);
      layer(ease(t,.18,.39),()=>text("See speed, memory and every step in Debug.",430,32,silver));
    }else if(kind==="approval")approval(t);
    else if(kind==="lockdown"||kind==="sound")toggle(t,kind==="lockdown");
    else choose(t,kind==="research");
  }
  function draw(ms){
    if(overlay && crystal.style.opacity!=="0")crystal.style.opacity="0";
    c.fillStyle="#000";c.fillRect(0,0,1280,720);
    starfield(ms);
    if(ms<starts[0]){opening(ms/starts[0]);return 0;}
    if(ms>=end){closing((ms-end)/(duration-end||1));return scenes.length-1;}
    let index=0;
    while(index+1<starts.length&&ms>=starts[index+1])index++;
    const scene=scenes[index];
    const t=options.still ? (scene.demo==="approval" ? .59 : .74) : (ms-starts[index])/scene.duration_ms;
    const opacity=envelope(t,0,.15,.85,1);
    layer(opacity,()=>shot(scene,t));
    return index;
  }
  return {duration,starts,draw,resize,glass:!!body,stop:()=>body?.stop()};
}
