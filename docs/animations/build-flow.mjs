/** Rebuild compositions/flow.html, the clip of TemeT's flow over one working day, from the
 * checked-in flow-evidence.json (made by flow-evidence.mjs). No data is fetched at runtime.
 * Geometry and presentation live here; flow.html is the HyperFrames composition this writes.
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
const dir = path.dirname(fileURLToPath(import.meta.url));
const evidence = JSON.parse(fs.readFileSync(path.join(dir, 'flow-evidence.json'), 'utf8'));
const ACTIVE_S = 26, JUMP_S = 1, HOLD = 2;
const RUN = ACTIVE_S + JUMP_S * evidence.cuts.length;
const MAP_SRC = String.raw`function makeMap(D){
 const segs=[];let r=D.start_ms;
 const total=D.end_ms-D.start_ms-D.cuts.reduce((a,c)=>a+c.to_ms-c.from_ms,0);
 const K=D.active_s/total;let c=0;
 for(const cut of D.cuts){segs.push({jump:false,r0:r,r1:cut.from_ms,c0:c,c1:c+(cut.from_ms-r)*K});c=segs.at(-1).c1;segs.push({jump:true,r0:cut.from_ms,r1:cut.to_ms,c0:c,c1:c+D.jump_s});c=segs.at(-1).c1;r=cut.to_ms;}
 segs.push({jump:false,r0:r,r1:D.end_ms,c0:c,c1:c+(D.end_ms-r)*K});
 const run=segs.at(-1).c1;
 const tc=ms=>{for(const s of segs){if(ms<=s.r1+1e-9&&ms>=s.r0-1e-9)return s.jump?s.c1:s.c0+(ms-s.r0)*K;}return ms<D.start_ms?0:run;};
 const jumpAt=t=>segs.find(s=>s.jump&&t>=s.c0-1e-9&&t<s.c1-1e-9)||null;
 const realAt=t=>{t=Math.min(Math.max(t,0),run);for(const s of segs){if(t<=s.c1+1e-9){if(s.jump)return t-s.c0<0.15?s.r0:s.r1;return s.r0+(t-s.c0)/K;}}return D.end_ms;};
 return {tc,realAt,jumpAt,run,segs};
}`;
// mike-keep: ts-eval MAP_SRC is a string constant written in this file, evaluated here and copied verbatim into the page so both use one time map; no outside value reaches it.
const makeMap = new Function(`${MAP_SRC}; return makeMap;`)();
const data = {
  run_s: RUN,
  active_s: ACTIVE_S,
  jump_s: JUMP_S,
  cuts: evidence.cuts,
  hold_s: HOLD,
  start_ms: evidence.start_ms,
  end_ms: evidence.end_ms,
  date: evidence.date,
  issues: evidence.issues,
  steps: evidence.steps.map(({ issue, step, stage, column, kind, role, program, machine, started_ms, ended_ms }) => ({ issue, step, stage, column, kind, role, program, machine, started_ms, ended_ms })),
};

const css = String.raw`
html,body{margin:0;width:960px;height:600px;overflow:hidden;background:var(--bp-palette-black)}
#root{position:absolute;inset:0;width:960px;height:600px;overflow:hidden;background:var(--bp-palette-black);font-family:var(--tm-font-text);font-size:16px;line-height:20px;color:var(--bp-typography-color-default-rest)}
#root .topline{position:absolute;left:30px;right:30px;top:12px;height:28px;display:flex;justify-content:space-between;align-items:baseline;white-space:nowrap;font-size:18px;font-weight:600;line-height:28px}
#root .totals{font-weight:400;color:var(--bp-typography-color-muted)}
#root .totals b{font-family:var(--tm-font-code);font-weight:600;color:var(--bp-typography-color-default-rest);font-variant-numeric:tabular-nums}
#root .clock{font-family:var(--tm-font-code);font-size:22px;font-weight:600;font-variant-numeric:tabular-nums}
#root .clock span{font-size:16px;font-weight:400;color:var(--bp-typography-color-muted);margin-left:8px}
#root .jump{position:absolute;left:30px;right:30px;top:372px;text-align:center;font-size:20px;line-height:28px;color:var(--bp-typography-color-muted);visibility:hidden}
#root .hr{position:absolute;left:30px;right:30px;height:1px;background:var(--tm-edge)}
#root .col-head{position:absolute;top:54px;width:140px;height:22px;display:flex;align-items:center;gap:8px;font-size:16px;font-weight:600;line-height:22px;white-space:nowrap}
#root .col-head .count{margin-left:auto;font-family:var(--tm-font-code);font-weight:600;font-variant-numeric:tabular-nums;color:var(--bp-typography-color-muted)}
#root .col-head.done-head .count{color:var(--tm-done)}
#root .head-mark,#root .card-mark{display:block;width:14px;height:14px;flex:none}
#root .mark{position:relative;display:block;width:14px;height:14px;flex:none;overflow:hidden}
#root .mark i{position:absolute;display:block;left:0;top:0;width:0;height:0}
#root .card{position:absolute;left:0;top:0;width:140px;height:60px;padding:1px;background:var(--tm-edge);overflow:hidden;clip-path:polygon(var(--tm-cut) 0,100% 0,100% calc(100% - var(--tm-cut)),calc(100% - var(--tm-cut)) 100%,0 100%,0 var(--tm-cut));visibility:hidden}
#root .face{position:relative;width:138px;height:100%;padding:3px 5px 0 7px;background:var(--bp-surface-background-color-default-rest);overflow:hidden;clip-path:polygon(var(--tm-cut) 0,100% 0,100% calc(100% - var(--tm-cut)),calc(100% - var(--tm-cut)) 100%,0 100%,0 var(--tm-cut))}
#root .card-top{display:flex;align-items:center;justify-content:space-between;height:20px;margin-right:2px}
#root .card-num{font-family:var(--tm-font-code);font-size:16px;font-weight:600;line-height:20px;white-space:nowrap}
#root .card-title{margin-top:0;font-size:16px;line-height:18px;color:var(--bp-typography-color-muted);height:36px;overflow:hidden;display:-webkit-box;-webkit-box-orient:vertical;-webkit-line-clamp:2}
#root .card.is-done .card-title{visibility:hidden}
#root .card.is-done .face{padding-top:2px}
#root .strip-head{position:absolute;left:30px;top:421px;height:22px;display:flex;gap:10px;align-items:baseline;font-size:16px;font-weight:600;line-height:22px}
#root .strip-head b{font-family:var(--tm-font-code);font-weight:600;font-variant-numeric:tabular-nums;color:var(--bp-typography-color-muted)}
#root .row{position:absolute;left:0;top:0;width:900px;height:20px;line-height:20px;white-space:nowrap;visibility:hidden}
#root .row span{position:absolute;top:0;display:block}
#root .row .r-mark{left:30px;top:3px}
#root .row .r-stage{left:54px;font-weight:600}
#root .row .r-role{left:170px}
#root .row .r-prog{left:300px;color:var(--bp-typography-color-muted)}
#root .row .r-machine{left:384px;font-family:var(--tm-font-code);color:var(--bp-typography-color-muted)}
#root .row .r-issue{left:460px;font-family:var(--tm-font-code)}
#root .row .r-time{left:560px;width:62px;text-align:right;font-family:var(--tm-font-code);font-variant-numeric:tabular-nums}
`;

const runtime = MAP_SRC + String.raw`
(()=>{
 const D=FLOW_DATA, root=document.getElementById('root');
 const RUN=D.run_s, HOLD=D.hold_s, W0=D.start_ms, W1=D.end_ms;
 const q=s=>root.querySelector(s);
 const cs=getComputedStyle(root);
 const css=n=>cs.getPropertyValue(n).trim();
 const secs=n=>parseFloat(css(n))/1000;
 const dStage=secs('--tm-d-stage'), dSmall=secs('--tm-d-small'), dStagger=secs('--tm-d-stagger'), dStep=secs('--tm-d-state');
 const bezier=(a,b,c,d)=>p=>{let lo=0,hi=1,t=p;for(let i=0;i<24;i++){const x=3*(1-t)*(1-t)*t*a+3*(1-t)*t*t*c+t*t*t;if(x<p)lo=t;else hi=t;t=(lo+hi)/2;}return 3*(1-t)*(1-t)*t*b+3*(1-t)*t*t*d+t*t*t;};
 const easeOf=n=>bezier(...css(n).match(/-?[\d.]+/g).map(Number));
 const spatial=easeOf('--tm-ease-spatial'), state=easeOf('--tm-ease-state'), easeOut=easeOf('--tm-ease-out');
 const COLS=['plan','plan-review','implement','review','merge','done'];
 const COLX=Object.fromEntries(COLS.map((c,i)=>[c,30+i*152]));
 const COLOR={plan:'var(--tm-stage-refining)','plan-review':'var(--tm-stage-review)',implement:'var(--tm-stage-working)',review:'var(--tm-stage-review)',merge:'var(--tm-stage-merging)',done:'var(--tm-done)'};
 const MARK={plan:'lines','plan-review':'read',implement:'blocks',review:'read',merge:'join'};
 const CYCLE={lines:2.4,blocks:2.4,read:3.6,join:2.4};
 const HELD={lines:0.7,blocks:0.7,read:0.25,join:0.5};
 const CARD_H=60, DONE_H=26, GAP=4, TOP=88, ROW_H=20, ROW_TOP=446, LEAVE=dSmall;
 const M=makeMap(D), tc=M.tc, realAt=M.realAt;
 const num=id=>Number(id.split('#')[1]);
 const label=id=>id.split('#')[0].replace(/^temet-/,'')+'#'+id.split('#')[1];
 const issueIds=Object.keys(D.issues).sort((a,b)=>num(a)-num(b));
 const sessions=D.steps.slice().sort((a,b)=>a.started_ms-b.started_ms||a.issue.localeCompare(b.issue)||a.step-b.step);

 // Column of each issue over time: the latest started step decides; the last install ending means done.
 const timelines={};
 for(const id of issueIds){
   const own=D.steps.filter(s=>s.issue===id).sort((a,b)=>a.started_ms-b.started_ms||a.step-b.step);
   const list=[];
   for(const s of own){if(!list.length||list.at(-1).col!==s.column)list.push({t:tc(s.started_ms),col:s.column});}
   const done=D.issues[id].done_ms;
   if(done)list.push({t:tc(done),col:'done'});
   timelines[id]={enter:list[0].t,list};
 }
 const colAt=(id,t)=>{let c=null;for(const e of timelines[id].list){if(e.t<=t+1e-9)c=e.col;else break;}return c;};

 // Motion segments for cards (x,y,h) and for session rows (y).
 const segs={};
 const valueAt=(id,t)=>{const l=segs[id];if(!l||!l.length)return null;let s=l[0];for(const k of l){if(k.start<=t+1e-9)s=k;else break;}const p=Math.max(0,Math.min(1,(t-s.start)/s.dur));const e=s.ease(p);return {x:s.from.x+(s.to.x-s.from.x)*e,y:s.from.y+(s.to.y-s.from.y)*e,h:s.from.h+(s.to.h-s.from.h)*e};};
 const addSeg=(id,start,dur,ease,to)=>{const l=segs[id]||(segs[id]=[]);const last=l.at(-1);if(last&&last.to.x===to.x&&last.to.y===to.y&&last.to.h===to.h)return;const from=l.length?valueAt(id,start):to;l.push({start,dur,ease,from,to});};

 const cardEvents=[...new Set(issueIds.flatMap(id=>timelines[id].list.map(e=>e.t)))].sort((a,b)=>a-b);
 const prevCol={};
 for(const te of cardEvents){
   const present=issueIds.filter(id=>timelines[id].enter<=te+1e-9);
   const buckets=Object.fromEntries(COLS.map(c=>[c,[]]));
   for(const id of present)buckets[colAt(id,te)].push(id);
   const changed=present.filter(id=>prevCol[id]!==colAt(id,te));
   for(const c of COLS){
     let y=TOP;
     for(const id of buckets[c]){
       const h=c==='done'?DONE_H:CARD_H;
       const moved=changed.includes(id)&&prevCol[id]!==undefined;
       const entering=prevCol[id]===undefined;
       if(entering)addSeg(id,te,0.001,state,{x:COLX[c],y,h});
       else if(moved)addSeg(id,te+changed.filter(k=>prevCol[k]!==undefined).indexOf(id)*dStagger,dStage,spatial,{x:COLX[c],y,h});
       else addSeg(id,te,dSmall,state,{x:COLX[c],y,h});
       y+=h+GAP;
     }
   }
   for(const id of present)prevCol[id]=colAt(id,te);
 }

 const rowEvents=[...new Set(sessions.flatMap(s=>[tc(s.started_ms),tc(s.ended_ms)+LEAVE]))].sort((a,b)=>a-b);
 sessions.forEach((s,i)=>{s.id='s'+i;s.t0=tc(s.started_ms);s.t1=tc(s.ended_ms);});
 const seen=new Set();
 for(const te of rowEvents){
   const occupying=sessions.filter(s=>s.t0<=te+1e-9&&s.t1+LEAVE>te+1e-9);
   occupying.forEach((s,slot)=>{
     const to={x:0,y:ROW_TOP+slot*ROW_H,h:ROW_H};
     if(!seen.has(s.id)){seen.add(s.id);addSeg(s.id,te,0.001,state,to);}
     else addSeg(s.id,te,dSmall,state,to);
   });
 }

 // DOM nodes.
 const cardNode={},rowNode={},markNodes=[];
 const mk=(host,kind,color)=>{const m=document.createElement('span');m.className='mark';m.innerHTML='<i></i><i></i><i></i>';host.appendChild(m);const o={el:m,bars:[...m.children],kind,color};markNodes.push(o);return o;};
 for(const id of issueIds){
   const el=document.createElement('div');el.className='card';el.dataset.issue=id;
   el.innerHTML='<div class="face"><div class="card-top"><span class="card-num">'+label(id)+'</span><span class="card-mark"></span></div><div class="card-title"></div></div>';
   el.querySelector('.card-title').textContent=D.issues[id].title;
   root.appendChild(el);cardNode[id]={el,mark:null,markHost:el.querySelector('.card-mark')};
 }
 for(const s of sessions){
   const el=document.createElement('div');el.className='row';el.dataset.step=s.issue+'/'+s.step;
   el.innerHTML='<span class="r-mark"></span><span class="r-stage"></span><span class="r-role"></span><span class="r-prog"></span><span class="r-machine"></span><span class="r-issue"></span><span class="r-time"></span>';
   el.querySelector('.r-stage').textContent=s.column;el.querySelector('.r-stage').style.color=COLOR[s.column];
   el.querySelector('.r-role').textContent=s.role;el.querySelector('.r-prog').textContent=s.program;el.querySelector('.r-machine').textContent=s.machine;el.querySelector('.r-issue').textContent=label(s.issue);
   rowNode[s.id]={el,time:el.querySelector('.r-time'),mark:mk(el.querySelector('.r-mark'),MARK[s.column],COLOR[s.column])};
   el.style.transform='translate(0px,'+ROW_TOP+'px)';
   root.appendChild(el);
 }
 const headNode={};
 for(const c of COLS){const h=q('[data-head="'+c+'"]');headNode[c]={count:h.querySelector('.count'),mark:c==='done'?null:mk(h.querySelector('.head-mark'),MARK[c],COLOR[c])};}

 const drawMark=(m,t,moving)=>{
   const p=moving?((t%CYCLE[m.kind])/CYCLE[m.kind]):HELD[m.kind];
   const [a,b,c]=m.bars;const set=(el,x,y,w,h)=>{el.style.left=x.toFixed(2)+'px';el.style.top=y.toFixed(2)+'px';el.style.width=Math.max(0,w).toFixed(2)+'px';el.style.height=Math.max(0,h).toFixed(2)+'px';el.style.background=m.color;};
   const cl=v=>Math.max(0,Math.min(1,v));
   if(m.kind==='lines'){[a,b,c].forEach((el,i)=>{const grow=cl((p-i*0.12)/0.4);const shrink=p>0.75?cl((p-0.75)/0.25):0;const w=14*grow;set(el,14*shrink*grow,1+i*5,w*(1-shrink),3);});}
   else if(m.kind==='blocks'){[a,b,c].forEach((el,i)=>{const yEnd=11-i*5;const drop=cl((p-i*0.18)/0.15);const fold=cl((p-0.75)/0.2);const y=(-4+(yEnd+4)*drop)*(1-fold)+11*fold;set(el,1,y,12,p<i*0.18?0:3);});}
   else if(m.kind==='read'){const tri=p<0.5?p*2:2-p*2;set(a,10*tri,0,4,14);set(b,0,0,0,0);set(c,0,0,0,0);}
   else if(m.kind==='join'){const s=p<0.4?cl(p/0.35):p<0.6?1:cl(1-(p-0.6)/0.35);set(a,-7+7*s,3,7,8);set(b,14-7*s,3,7,8);set(c,0,0,0,0);}
 };
 const clockText=ms=>{const d=new Date(ms+2*3600*1000);return String(d.getUTCHours()).padStart(2,'0')+':'+String(d.getUTCMinutes()).padStart(2,'0');};
 const dur=ms=>{const m=Math.floor(ms/60000);if(m<1)return Math.floor(ms/1000)+' s';return m>=60?Math.floor(m/60)+' h '+String(m%60).padStart(2,'0'):m+' min';};

 function renderAt(time){
   const t=Math.max(0,Math.min(RUN+HOLD,time)), tm=Math.min(t,RUN), real=realAt(t);
   q('#clock-time').textContent=clockText(real);
   const jp=M.jumpAt(t);const jn=q('#jump');
   if(jp){jn.style.visibility='visible';jn.textContent='no work '+clockText(jp.r0)+' to '+clockText(jp.r1);}else jn.style.visibility='hidden';
   const counts=Object.fromEntries(COLS.map(c=>[c,0]));let merged=0;
   const live=new Set(sessions.filter(s=>s.t0<=tm+1e-9&&s.t1>tm+1e-9).map(s=>s.issue));
   for(const id of issueIds){
     const n=cardNode[id],te=timelines[id].enter;
     const col=tm+1e-9>=te?colAt(id,tm):null;
     if(D.issues[id].merge_ms&&tc(D.issues[id].merge_ms)<=tm+1e-9)merged++;
     if(!col){n.el.style.visibility='hidden';continue;}
     counts[col]++;
     const v=valueAt(id,tm);
     const enterP=Math.max(0,Math.min(1,(tm-te)/dSmall));const w=140*easeOut(enterP);
     n.el.style.visibility='visible';
     n.el.style.transform='translate('+v.x.toFixed(2)+'px,'+v.y.toFixed(2)+'px)';
     n.el.style.height=v.h.toFixed(2)+'px';n.el.style.width=w.toFixed(2)+'px';
     const textOn=tm-te>=dStagger;
     n.el.firstChild.style.visibility=textOn?'visible':'hidden';
     n.el.classList.toggle('is-done',col==='done');
     n.el.querySelector('.card-num').style.color=COLOR[col];
     if(col!=='done'){
       if(!n.mark)n.mark=mk(n.markHost,MARK[col],COLOR[col]);
       n.mark.kind=MARK[col];n.mark.color=COLOR[col];n.mark.el.style.display='block';drawMark(n.mark,tm,live.has(id)&&t<=RUN);
     }else if(n.mark)n.mark.el.style.display='none';
     n.el.style.zIndex=v.h>0&&(tm<te+0.001||true)?'1':'0';
   }
   for(const c of COLS)headNode[c].count.textContent=counts[c];
   q('#t-merged').textContent=merged;q('#t-done').textContent=counts.done;
   let liveRows=0;
   for(const s of sessions){
     const n=rowNode[s.id];
     const visible=tm>=s.t0-1e-9&&tm<s.t1+LEAVE;
     if(!visible){n.el.style.visibility='hidden';continue;}
     if(tm<s.t1+1e-9)liveRows++;
     const v=valueAt(s.id,tm);
     const enterP=Math.max(0,Math.min(1,(tm-s.t0)/dSmall));
     const leaveP=tm>=s.t1?Math.max(0,Math.min(1,(tm-s.t1)/LEAVE)):0;
     n.el.style.visibility='visible';
     n.el.style.transform='translate(0px,'+v.y.toFixed(2)+'px)';
     const right=900*(1-easeOut(enterP));const bottom=100*leaveP;
     n.el.style.clipPath='inset(0 '+right.toFixed(1)+'px '+bottom.toFixed(1)+'% 0)';
     n.time.textContent=dur(Math.min(real,s.ended_ms)-s.started_ms);
     drawMark(n.mark,tm,tm<s.t1&&t<=RUN);
   }
   q('#live-count').textContent=liveRows;
   for(const c of COLS)if(headNode[c].mark)drawMark(headNode[c].mark,tm,t<=RUN&&counts[c]>0);
 }
 window.__flowSnapshot=time=>{renderAt(time);return {time,clock:q('#clock-time').textContent,cards:issueIds.map(id=>({id,col:timelines[id].enter<=time?colAt(id,Math.min(time,RUN)):null})),live:[...root.querySelectorAll('.row')].filter(r=>r.style.visibility==='visible').length};};
 window.__flowRenderAt=renderAt;
 let current=0;const driver={};Object.defineProperty(driver,'time',{get:()=>current,set:v=>{current=v;renderAt(timeline.time());}});
 const timeline=gsap.timeline({paused:true});timeline.to(driver,{time:RUN+HOLD,duration:RUN+HOLD,ease:'none'},0);
 window.__timelines=window.__timelines||{};window.__timelines.flow=timeline;
 renderAt(0);
})();
`;

const heads = ['plan', 'plan-review', 'implement', 'review', 'merge', 'done'].map((c, i) =>
  `<div class="col-head${c === 'done' ? ' done-head' : ''}" data-head="${c}" style="left:${30 + i * 152}px;color:var(--tm-${{ plan: 'stage-refining', 'plan-review': 'stage-review', implement: 'stage-working', review: 'stage-review', merge: 'stage-merging', done: 'done' }[c]})">${c === 'done' ? '' : '<span class="head-mark"></span>'}<span>${c}</span><span class="count">0</span></div>`).join('\n');

const date = new Date(`${evidence.date}T12:00:00Z`).toLocaleDateString('en-GB', { day: 'numeric', month: 'short', year: 'numeric', timeZone: 'UTC' });
const projects = [...new Set(Object.keys(evidence.issues).map((k) => k.split('#')[0]))].join(', ');
const html = `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=960,height=600"><title>TemeT flow</title>
<link rel="stylesheet" href="../theme.css">
<script src="https://cdn.jsdelivr.net/npm/gsap@3.15.0/dist/gsap.min.js"></script>
<style>${css}</style></head><body>
<div id="root" data-composition-id="flow" data-start="0" data-duration="${RUN + HOLD}" data-fps="15" data-width="960" data-height="600">
<div class="topline"><span>TemeT flow · ${projects} · ${date}</span><span class="totals">reached merge <b id="t-merged">0</b> · done <b id="t-done">0</b></span><span class="clock"><span id="clock-time" style="margin:0;font-size:22px;font-weight:600;color:inherit">00:00</span><span>SAST</span></span></div>
<div class="hr" style="top:46px"></div>
${heads}
<div class="hr" style="top:81px"></div>
<div class="hr" style="top:414px"></div>
<div class="jump" id="jump"></div>
<div class="strip-head"><span>running</span><b id="live-count">0</b></div>
</div>
<script>
const FLOW_DATA=${JSON.stringify(data).replaceAll('<', '\\u003c')};
${runtime}</script>
</body></html>
`;
fs.writeFileSync(path.join(dir, 'compositions/flow.html'), html);

const still = html
  .replace('<style>', '<style>html,body{width:1920px!important;height:1200px!important}#root{width:960px!important;height:600px!important;transform:scale(2);transform-origin:0 0}')
  .replace(`data-width="960" data-height="600"`, `data-width="1920" data-height="1200"`);
fs.writeFileSync(path.join(dir, 'compositions/flow-still.html'), still);

const tcs = makeMap(data).tc;
const sessionsList = evidence.steps;
const changes = [];
for (const s of sessionsList) changes.push(tcs(s.started_ms), tcs(s.ended_ms));
for (const id of Object.keys(evidence.issues)) {
  const own = evidence.steps.filter((s) => s.issue === id).sort((x, y) => x.started_ms - y.started_ms || x.step - y.step);
  let col = null;
  for (const s of own) { if (s.column !== col) changes.push(tcs(s.started_ms)); col = s.column; }
  if (evidence.issues[id].done_ms) changes.push(tcs(evidence.issues[id].done_ms));
}
const marks = [...changes, 0, RUN].sort((a, b) => a - b);
let stall = { from: 0, len: 0 };
for (let i = 1; i < marks.length; i++) if (marks[i] - marks[i - 1] > stall.len) stall = { from: marks[i - 1], len: marks[i] - marks[i - 1] };
console.log(`longest stretch with no change on screen: ${stall.len.toFixed(2)} s from ${stall.from.toFixed(2)} s`);
let best = { t: 0, n: -1 };
for (let t = 1; t <= RUN; t += 0.05) {
  if (changes.some((c) => c > t - 0.4 && c < t + 0.05)) continue;
  const live = sessionsList.filter((s) => tcs(s.started_ms) <= t && tcs(s.ended_ms) > t).length;
  const cards = Object.values(evidence.issues).filter((i) => tcs(i.first_ms) <= t && !(i.done_ms && tcs(i.done_ms) <= t)).length;
  if (live + cards > best.n) best = { t: Number(t.toFixed(2)), n: live + cards };
}
console.log(`busiest settled moment: ${best.t} s of the clip (${best.n} sessions and cards in flight, nothing moving)`);
