"use strict";
(() => {
  const $ = id => document.getElementById(id);
  function el(tag, text, cls) {
    const node = document.createElement(tag);
    node.textContent = text;
    if (cls) node.className = cls;
    return node;
  }
  function button(text, action) {
    const b = el("button", text);
    b.onclick = action;
    return b;
  }
  function select(group, active) {
    for (const b of group.children) b.setAttribute("aria-pressed", b === active);
  }
  const time = seconds => new Date(seconds * 1000).toLocaleString([], {
    month:"short", day:"numeric", hour:"2-digit", minute:"2-digit"
  });
  const live = $("live");
  let state, assets, boardKey, selected = "Twyn", editing = false, writing = false;
  let epoch = 0, lastSync = 0;
  const stages = ["Todo","Doing","Done"];
  async function save(change) {
    if (writing) return false;
    writing = true;
    epoch++;
    try {
      const response = await fetch("/tasks", {
        method:"POST", headers:{"Content-Type":"application/json"}, body:JSON.stringify(change)
      });
      if (!response.ok) throw new Error(response.status === 409 ?
        "This task changed in another tab. Check the latest version before editing." :
        "Could not save task. Check the local service.");
      const items = await response.json();
      $("warning").textContent = "";
      editing = false;
      boardKey = null;
      board(items);
      return true;
    } catch (e) {
      $("warning").textContent = `Unsaved: ${change.title} · ${e.message}`;
      editing = false;
      boardKey = null;
      return false;
    } finally {
      writing = false;
      epoch++;
    }
  }
  $("add").onsubmit = async e => {
    e.preventDefault();
    const input = $("add").firstElementChild, title = input.value;
    if (title.trim() && await save({title, state:"Todo"}) && input.value === title) input.value = "";
  };
  function board(items) {
    const key = JSON.stringify(items);
    if (editing || boardKey === key) return;
    boardKey = key;
    const done = items.filter(t => t.state === "Done").length;
    $("progress").value = done / Math.max(1,items.length);
    $("count").textContent = `${done} of ${items.length} complete`;
    $("board").replaceChildren(...stages.map(stage => {
      const col = el("article","");
      const group = items.filter(t => t.state === stage);
      col.append(el("h3",`${stage} · ${group.length}`));
      if (!group.length) col.append(el("small","No tasks"));
      for (const task of group) {
        const row = el("div","","task");
        const title = button(task.title, () => {
          if (editing || writing) return;
          editing = true;
          const input = el("input","");
          input.maxLength = 240;
          input.value = task.title;
          input.setAttribute("aria-label","Edit task");
          const cancel = () => { editing = false; row.replaceChildren(title,menu); };
          input.onkeydown = e => {
            if (e.key === "Escape") cancel();
            if (e.key === "Enter" && input.value.trim()) save({...task,title:input.value});
          };
          row.replaceChildren(input,button("Save",()=>save({...task,title:input.value})),button("Cancel",cancel));
          input.select();
        });
        title.title = "Updated " + time(task.updated/1000);
        const menu = el("select","");
        menu.setAttribute("aria-label","Status of "+task.title);
        for (const s of stages) menu.append(new Option(s,s,false,s===stage));
        menu.onchange = () => {
          const value = menu.value;
          menu.value = stage;
          if (!editing) save({...task,state:value});
        };
        row.append(title,menu);
        col.append(row);
      }
      return col;
    }));
  }
  function history() {
    const repo = state.projects[selected];
    const box = $("history");
    if (!repo) return box.replaceChildren("Repository unavailable");
    const details = el("details","");
    details.open = box.querySelector("details")?.open || false;
    details.append(el("summary",`${repo.changes.length} local changes`));
    for (const file of repo.changes) details.append(el("div",file));
    box.replaceChildren(el("code",repo.branch+" / "+repo.head.slice(0,7)),details);
    for (const [hash,at,title] of repo.commits) {
      const row = el("div","","commit");
      row.append(el("code",hash),el("span",title),el("time",time(at)));
      box.append(row);
    }
  }
  function checks(data) {
    const box = $("checks");
    box.replaceChildren();
    $("release").textContent = "Changelog candidate" + (data?.release ? ` · Published ${data.release}` : "");
    if (!data) return box.append("Enable GitHub to check this commit and the latest published release using your local gh sign-in.");
    if (data.error) box.append(el("small","GitHub unavailable. Cached results may be stale.","error"));
    if (!data.checked) {
      if (!data.error) box.append("Checking GitHub…");
      return;
    }
    const build = data.build;
    if (!build) box.append("No platform run for this commit.");
    else {
      for (const [name,status] of build.jobs) {
        const row = el("div","","row");
        row.append(el("span",name.replace(/^native \((.*)\)$/,"$1")),
          el("span",status.replaceAll("_"," "),status==="failure"?"error":status==="success"&&!data.error?"ok":""));
        box.append(row);
      }
      const link = el("a",`GitHub Actions · ${build.status.replaceAll("_"," ")} ↗`);
      link.href = build.url;
      link.target = "_blank";
      link.rel = "noreferrer";
      box.append(link);
    }
    box.append(el("small",`Checked ${time(data.checked)} · committed code only`));
  }
  function render(data) {
    const prev = state;
    state = data;
    assets ??= data.assets;
    $("reload").hidden = assets === data.assets;
    $("reload").firstElementChild.onclick = () => location.reload();
    const git = data.projects.Twyn;
    $("branch").textContent = `${git.branch} / ${git.head.slice(0,7)} · ${git.changes.length ? git.changes.length+" changes":"clean"}`;
    if (JSON.stringify(prev?.projects) !== JSON.stringify(data.projects)) {
      $("repos").replaceChildren(...Object.keys(data.projects).map(name => {
        const b = button(name,()=>{selected=name;select($("repos"),b);history();});
        b.setAttribute("aria-pressed",name===selected);
        return b;
      }));
      history();
    }
    if (prev?.version !== data.version || prev?.notes !== data.notes) {
      $("label").textContent = $("version").textContent = "Twyn "+data.version;
      $("notes").replaceChildren(...data.notes.split("\n").filter(Boolean).map(s=>el("p",s.replace(/^- /,""))));
      loadFilm();
    }
    if (!prev || JSON.stringify(prev.github) !== JSON.stringify(data.github)) checks(data.github);
    board(data.tasks);
  }
  async function refresh() {
    const start = epoch;
    if (document.hidden || writing) return;
    try {
      const response = await fetch("/state",{signal:AbortSignal.timeout(4500),
        headers:{"X-Studio-GitHub":$("online").checked?"on":"off"}});
      if (!response.ok) throw new Error();
      const data = await response.json();
      if (epoch !== start) return;
      render(data);
      lastSync = Date.now();
      live.textContent = "Live · "+new Date().toLocaleTimeString();
      live.className = "ok";
    } catch {
      live.textContent = lastSync ? "Stale · "+new Date(lastSync).toLocaleTimeString() : "Local service offline";
      live.className = "error";
    }
  }
  $("online").checked = localStorage.getItem("github")==="on";
  $("online").onchange = () => {
    localStorage.setItem("github",$("online").checked?"on":"off");
    epoch++;
    refresh();
  };
  document.addEventListener("visibilitychange",refresh);
  setInterval(refresh,5000);
  refresh();

  // Use the shipping renderer and controls, without booting Tauri or any tools.
  stars($("stars"));
  const avatar = glass(document.querySelector(".twyn-glass"));
  const modes = {idle:"Idle",asleep:"Sleep",waking:"Wake",thinking:"Think",web:"Web",read:"Read",write:"Write",command:"Command"};
  let wake;
  for (const [kind,label] of Object.entries(modes)) {
    const b = button(label,()=>{
      select($("modes"),b);
      clearTimeout(wake);
      avatar.engine({status:kind==="asleep"||kind==="waking"?"idle":"ready"});
      avatar.activity(kind);
      if (kind==="waking") wake=setTimeout(()=>{
        avatar.engine({status:"loading",stage:"Loading the model",percent:45});
        wake=setTimeout(()=>$("modes").firstChild.click(),2200);
      },900);
    });
    $("modes").append(b);
  }
  $("modes").firstChild.click();
  window.addEventListener("load",()=>{
    $("renderer").textContent = $("model").querySelector("canvas").getContext("webgl2") && window.twynCharacter ?
      "Glass · drag to spin" : "Lightweight preview";
  });
  const css = getComputedStyle(document.documentElement);
  for (const name of ["bg","faint","dim","silver","text","ice","good","bad"]) {
    const color = css.getPropertyValue("--"+name).trim();
    const b = button(color,async()=>{
      try { await navigator.clipboard.writeText(color); $("copied").textContent=`Copied --${name}: ${color}`; }
      catch { $("copied").textContent=color; }
    });
    b.title = "--"+name;
    const swatch = el("i","");
    swatch.style.background=color;
    b.prepend(swatch);
    $("palette").append(b);
  }
  fetch("/ui/index.html").then(r=>r.text()).then(html=>{
    const source = new DOMParser().parseFromString(html,"text/html");
    for (const id of ["to-choose","ask-yes","ask-no","wake","send-btn","new-chat","tab-debug","tab-abilities","collapse","expand-tools"]) {
      const b = source.getElementById(id);
      if (!b) continue;
      b.removeAttribute("id");
      b.type="button";
      b.title="#"+id;
      b.onclick=()=>{$("inspect").textContent=`#${id} · ${b.className || "default"} · ${b.offsetWidth} × ${b.offsetHeight} px`;};
      $("buttons").append(b);
    }
  }).catch(()=>{$("inspect").textContent="Button source unavailable";});

  let movie, scenes, position=0, frame=0, previousTime=0, poster=false;
  function draw() {
    const i = movie.draw(position);
    $("scene").textContent=`${i+1} / ${scenes.length} · ${scenes[i].title}`;
  }
  function pause() {
    cancelAnimationFrame(frame);
    frame=previousTime=0;
    $("play").textContent="Play film";
  }
  function tick(now) {
    if (previousTime) position+=now-previousTime;
    previousTime=now;
    if (position>=movie.duration) { pause(); showPoster(); return; }
    draw();
    frame=requestAnimationFrame(tick);
  }
  function showPoster() {
    poster=true;
    position=movie.starts[0]+scenes[0].duration_ms*.55;
    draw();
  }
  async function loadFilm() {
    pause();
    movie?.stop();
    movie=null;
    $("play").disabled=$("next").disabled=true;
    try {
      const res=await fetch("/film");
      if (!res.ok) throw new Error();
      scenes=await res.json();
      if (!scenes.length) throw new Error();
      movie=updateFilm($("film"),scenes,state.version);
      showPoster();
      $("play").disabled=$("next").disabled=false;
    } catch { $("scene").textContent="Film unavailable. Build the tour example with cargo build --example tour."; }
  }
  $("play").onclick=()=>{
    if (frame) return pause();
    if (poster) position=0;
    poster=false;
    $("play").textContent="Pause";
    frame=requestAnimationFrame(tick);
  };
  $("film").onclick=$("next").onclick=()=>{
    if (!movie) return;
    poster=false;
    const index=movie.starts.findIndex(start=>start>position);
    const i=index<0?0:index;
    position=movie.starts[i]+(frame?0:scenes[i].duration_ms*.55);
    draw();
  };
  window.addEventListener("resize",()=>{if(movie){movie.resize();draw();}});
  document.addEventListener("visibilitychange",()=>{if(document.hidden)pause();});
})();
