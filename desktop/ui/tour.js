"use strict";

function showTour() {
  const {tour, shape, color, tour_preview} = state.boot;
  const version = tour_preview ? "Preview" : state.boot.version;
  if (!tour.length || $("dialog.tour")) return;
  const still = visuals.lite || matchMedia("(prefers-reduced-motion: reduce)").matches;
  const dialog = h("dialog", {class:"tour", "aria-label":`What's new in Twyn ${version}`, tabindex:"-1"});
  const canvas = h("canvas", {"aria-hidden":"true"});
  const stage = h("div", {class:"film-stage"}, canvas);
  const transcript = h("div", {class:"tour-caption", "aria-live":"polite"});
  const hint = h("div", {class:"tour-hint", role:"status"});
  dialog.append(stage, transcript, hint);
  document.body.append(dialog);
  dialog.showModal();
  dialog.focus();

  const movie = updateFilm(canvas,tour,version,{shape,color,still,stage});
  let frame, timer, armedUntil=0, position=0, last, index=-1;
  function disarm(){
    clearTimeout(timer);
    armedUntil=0;
    hint.textContent="";
  }
  function tap(){
    const now=performance.now();
    if(now<armedUntil){
      dialog.close();
      return;
    }
    clearTimeout(timer);
    armedUntil=now+2500;
    hint.textContent="Tap again to skip";
    timer=setTimeout(disarm,2500);
  }
  dialog.addEventListener("click",tap);
  dialog.addEventListener("keydown",e=>{
    e.stopPropagation();
    if([" ","Enter","Escape"].includes(e.key)){
      e.preventDefault();
      if(!e.repeat)tap();
    }
  });
  dialog.addEventListener("cancel",e=>{e.preventDefault();tap();});

  function paint(){
    const i=movie.draw(position);
    if(i===index || position<movie.starts[0])return;
    index=i;
    const heading=tour[i].steps?.join(" → ") || tour[i].title;
    transcript.textContent=`${heading}. ${tour[i].detail}`;
  }
  function tick(now){
    if(!dialog.open || document.hidden)return;
    if(last!==undefined)position+=now-last;
    last=now;
    if(position>=movie.duration){dialog.close();return;}
    if(!still || index<0 || position>=movie.starts[index+1])paint();
    frame=requestAnimationFrame(tick);
  }
  function schedule(){
    cancelAnimationFrame(frame);
    last=undefined;
    disarm();
    if(!document.hidden)frame=requestAnimationFrame(tick);
  }
  function resize(){movie.resize();paint();}
  window.addEventListener("resize",resize);
  document.addEventListener("visibilitychange",schedule);
  dialog.addEventListener("close",()=>{
    window.removeEventListener("resize",resize);
    document.removeEventListener("visibilitychange",schedule);
    disarm();
    cancelAnimationFrame(frame);
    movie.stop();
    dialog.remove();
    if(!tour_preview)invoke("dismiss_tour").catch(e=>toast(String(e)));
  },{once:true});
  schedule();
}
