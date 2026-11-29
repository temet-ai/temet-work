/** Rebuild the authored board composition from the public, checked-in event replay.
 * No data is fetched at runtime. Keep geometry and presentation here; board.html is
 * the editable HyperFrames composition produced by this script.
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
const dir=path.dirname(fileURLToPath(import.meta.url));
const evidence=JSON.parse(fs.readFileSync(path.join(dir,'board-evidence.json'),'utf8'));
const esc=s=>String(s).replaceAll('&','&amp;').replaceAll('<','&lt;').replaceAll('>','&gt;').replaceAll('"','&quot;');
const num=id=>id.split('#')[1];
const issueIds=Object.keys(evidence.titles);
const agentIds=[...new Set(evidence.changes.filter(c=>c.agent).map(c=>c.agent))];
const firstTime=(key,id)=>evidence.changes.find(c=>c[key]===id).t_s/evidence.duration_s*24;
const clipTime=t=>`data-start="${t.toFixed(9)}" data-duration="${(26-t).toFixed(9)}"`;
const cols=[['new',30,128],['refining',166,112],['ready',286,196],['working',490,112],['in review',610,132],['fixing',750,100],['done',858,72]];
const headers=cols.map(([key,x,w])=>`<section class="stage-column ${key==='fixing'?'attention':''}" style="left:${x}px;width:${w}px" data-column="${key}"><h2>${key}</h2><span class="column-count" id="count-${key.replaceAll(' ','-')}">0</span><span class="column-rule"></span></section>`).join('\n');
const issues=issueIds.map(id=>`<div id="issue-${num(id)}" class="clip issue-clip" ${clipTime(firstTime('issue',id))} data-track-index="1" data-track-kind="graphics" data-issue="${id}" data-stage="" data-visible="false" aria-label="${esc(id+': '+evidence.titles[id])}"><div class="issue-card" data-layout-allow-overlap><div class="card-face"><span class="issue-number">#${num(id)}</span><span class="issue-agent"></span><span class="issue-detail"></span><span class="issue-elapsed"></span><span class="issue-elapsed"></span></div></div></div>`).join('\n');
const agents=agentIds.map(id=>`<div id="agent-${id}" class="clip agent-clip" ${clipTime(firstTime('agent',id))} data-track-index="2" data-track-kind="graphics" data-agent="${id}" data-state="" data-live="false"><div class="agent-card"><div class="agent-face"><span class="agent-name">${id}</span><span class="agent-issue"></span><span class="agent-status"><svg class="state-icon" viewBox="0 0 16 16" aria-hidden="true"><path class="state-path"/></svg><span class="agent-state"></span><span class="agent-elapsed"></span><span class="agent-elapsed"></span></span></div></div></div>`).join('\n');
const css=String.raw`
#root{position:absolute;inset:0;width:960px;height:600px;background:var(--bp-palette-black);font-family:var(--tm-font-text);font-size:16px;line-height:1.25;color:var(--bp-typography-color-default-rest)}
#root .topline{position:absolute;left:30px;right:30px;top:20px;display:grid;grid-template-columns:300px 1fr 112px;gap:12px;align-items:center;font-size:18px;font-weight:600;white-space:nowrap}
#root .last-change{overflow:hidden;text-overflow:ellipsis;font-size:16px;font-weight:400;color:var(--bp-typography-color-muted)}
#root .day-clock{font-family:var(--tm-font-code);font-size:18px;font-weight:400;font-variant-numeric:tabular-nums}
#root .top-rule{position:absolute;left:30px;right:30px;top:61px;height:1px;background:var(--tm-edge)}
#root .stage-column{position:absolute;top:80px;height:330px}
#root .stage-column h2{font-size:16px;font-weight:600;line-height:18px;letter-spacing:0}
#root .stage-column h2 span{display:block}
#root .column-count{position:absolute;left:0;top:40px;font-family:var(--tm-font-code);font-size:20px;font-weight:600;line-height:1;color:var(--bp-typography-color-muted);font-variant-numeric:tabular-nums}
#root .column-rule{position:absolute;top:77px;left:0;right:0;height:1px;background:var(--tm-edge)}
#root .stage-column:after{content:"";position:absolute;left:-4px;top:93px;bottom:0;width:1px;background:var(--tm-edge-quiet)}
#root [data-column="new"]:after{display:none}
#root [data-column="done"] .column-count{top:94px;font-size:32px;line-height:1;color:var(--bp-typography-color-default-rest)}
#root .attention h2{color:var(--tm-attention)}
#root .issue-clip,#root .agent-clip{inset:auto;left:0;top:0;width:1px;height:1px;pointer-events:none;overflow:visible}
#root .issue-card{position:absolute;left:0;top:0;width:44px;height:28px;padding:1px;background:var(--tm-edge);clip-path:polygon(var(--tm-cut) 0,100% 0,100% calc(100% - var(--tm-cut)),calc(100% - var(--tm-cut)) 100%,0 100%,0 var(--tm-cut));will-change:transform;opacity:0}
#root .card-face{position:relative;width:100%;height:100%;background:var(--bp-surface-background-color-default-rest);clip-path:inherit;padding:4px 3px}
#root .issue-number{display:block;font-family:var(--tm-font-code);font-size:16px;font-weight:400;line-height:18px;white-space:nowrap}
#root .issue-agent,#root .issue-detail,#root .issue-elapsed{display:none;font-size:16px;line-height:20px;white-space:nowrap}
#root .issue-elapsed{color:var(--bp-typography-color-muted)}
#root .agent-elapsed{font-size:16px;color:var(--bp-typography-color-muted)}
#root .issue-card.is-active{height:76px;background:var(--tm-selected-line)}
#root .is-active .card-face{padding:8px 6px;background:var(--bp-surface-background-color-default-rest)}
#root .is-active .issue-number{font-weight:600;color:var(--bp-typography-color-default-rest);margin-bottom:7px}
#root .is-active .issue-agent{display:block;font-weight:600;font-stretch:90%;letter-spacing:-.3px}
#root .is-active .issue-detail,#root .is-active .issue-elapsed{display:block;color:var(--bp-typography-color-muted)}
#root .issue-card.has-detail{height:96px}
#root .issue-card.is-fixing{background:var(--tm-attention)}
#root .is-fixing .issue-detail{color:var(--tm-attention);font-weight:600}
#root .issue-card.is-done{width:70px!important;background:var(--tm-edge)}
#root .is-done .issue-number{color:var(--bp-typography-color-success-rest);font-weight:600}
#root .agent-divider{position:absolute;left:30px;right:30px;top:436px;height:1px;background:var(--tm-edge)}
#root .agent-heading{position:absolute;left:30px;top:449px;display:flex;gap:12px;align-items:baseline;font-size:18px;font-weight:600}
#root #live-count{font-family:var(--tm-font-code);font-size:20px;font-weight:600;color:var(--bp-typography-color-primary-rest)}
#root .agent-card{position:absolute;left:0;top:0;width:174px;height:88px;padding:1px;background:var(--tm-edge);clip-path:polygon(var(--tm-cut) 0,100% 0,100% calc(100% - var(--tm-cut)),calc(100% - var(--tm-cut)) 100%,0 100%,0 var(--tm-cut));opacity:0;will-change:transform}
#root .agent-face{height:100%;padding:9px 11px;background:var(--bp-surface-background-color-default-rest);clip-path:inherit}
#root .agent-name{display:block;font:600 16px/20px var(--tm-font-code);white-space:nowrap}
#root .agent-issue{display:block;font:400 16px/22px var(--tm-font-code);color:var(--bp-typography-color-muted)}
#root .agent-status{display:flex;align-items:center;gap:6px;font-size:16px;line-height:20px}
#root .state-icon{display:block;width:16px;height:16px;stroke:currentColor;fill:none;stroke-width:1.5;stroke-linecap:round;stroke-linejoin:round}
#root .agent-card[data-state="working"] .agent-status{color:var(--bp-typography-color-default-rest);font-weight:600}
#root .agent-card[data-state="idle"] .agent-status{color:var(--bp-typography-color-muted)}
#root .agent-card[data-state="blocked"]{background:var(--tm-attention)}
#root .agent-card[data-state="blocked"] .agent-status{color:var(--tm-attention);font-weight:600}
`;
const runtime=String.raw`
(()=>{
 const root=document.getElementById('board');
 const source=BOARD_DATA;
 const duration=24,hold=2;
 const issueIds=Object.keys(source.titles),agentIds=[...new Set(source.changes.filter(c=>c.agent).map(c=>c.agent))];
 const q=s=>root.querySelector(s);
 const issueNodes=Object.fromEntries(issueIds.map(id=>[id,q('#issue-'+id.split('#')[1])]));
 const agentNodes=Object.fromEntries(agentIds.map(id=>[id,q('#agent-'+id)]));
 const columns=[['new',30,128],['refining',166,112],['ready',286,196],['working',490,112],['in review',610,132],['fixing',750,100],['done',858,72]];
 const columnOf=stage=>stage.startsWith('in review')?'in review':stage.startsWith('fixing')?'fixing':['merging','deploying','verifying'].includes(stage)?'done':stage;
 const tokens=getComputedStyle(root);
 const ms=name=>parseFloat(tokens.getPropertyValue(name))/1000;
 const moveDuration=ms('--tm-d-stage'),smallDuration=ms('--tm-d-small'),stagger=ms('--tm-d-stagger');
 // Evaluate the token cubic exactly. Its slight overshoot belongs to spatial motion.
 const bezier=(a,b,c,d)=>(p)=>{let lo=0,hi=1,t=p;for(let i=0;i<18;i++){let x=3*(1-t)*(1-t)*t*a+3*(1-t)*t*t*c+t*t*t;if(x<p)lo=t;else hi=t;t=(lo+hi)/2;}return 3*(1-t)*(1-t)*t*b+3*(1-t)*t*t*d+t*t*t;};
 const easeFrom=name=>bezier(...tokens.getPropertyValue(name).match(/[\d.]+/g).map(Number));
 const spatial=easeFrom('--tm-ease-spatial'),stateEase=easeFrom('--tm-ease-state');
 const motion={};
 const at=(segments,time)=>{if(!segments?.length)return null;let i=segments.length-1;while(i>0&&segments[i].at>time+1e-7)i--;const s=segments[i];const p=Math.max(0,Math.min(1,(time-s.start)/s.duration));const e=(s.spatial?spatial:stateEase)(p);return {x:s.from.x+(s.to.x-s.from.x)*e,y:s.from.y+(s.to.y-s.from.y)*e,moving:p<1};};
 const addMotion=(id,time,target,delay,stageChange,enter)=>{const list=motion[id]||(motion[id]=[]);const old=at(list,time);const previous=list.at(-1);if(previous&&previous.to.x===target.x&&previous.to.y===target.y)return;const from=old||{x:target.x,y:target.y+8};list.push({at:time,start:time+delay,duration:stageChange?moveDuration:smallDuration,from,to:target,spatial:stageChange});};
 const snapshots=[];let issues={},agents={},order=0;
 const slots=Object.fromEntries(columns.map(([key])=>[key,new Map()]));const agentSlots=new Map();const activeSlots=new Map(),activeRows=new Map();
 const vacant=map=>{let n=0;while([...map.values()].includes(n))n++;return n;};
 const groups=[];for(const change of source.changes){let g=groups.at(-1);if(!g||g.t_s!==change.t_s){g={t_s:change.t_s,changes:[]};groups.push(g);}g.changes.push(change);}
 for(const group of groups){
   const t=group.t_s/source.duration_s*duration;
   const changedIssues=new Set();const newAgents=new Set();
   for(const c of group.changes){
     if(c.stage){changedIssues.add(c.issue);issues[c.issue]={stage:c.stage,entered:c.t_s,order:order++};}
     if(c.agent){const previous=agents[c.agent];if(!previous&&c.state!=='ended')newAgents.add(c.agent);agents[c.agent]={...previous,...c,started:previous?.started??order++};}
   }
   const bucket=Object.fromEntries(columns.map(([key])=>[key,[]]));
   for(const [id,value] of Object.entries(issues))bucket[columnOf(value.stage)].push(id);
   for(const ids of Object.values(bucket))ids.sort((a,b)=>Number(num(a))-Number(num(b)));
   bucket.done.reverse();
   const live=Object.keys(agents).filter(id=>agents[id].state!=='ended').sort((a,b)=>agents[a].started-agents[b].started);
   for(const [key,map] of Object.entries(slots)){map.clear();bucket[key].forEach((id,index)=>map.set(id,index));}
   agentSlots.clear();live.forEach((id,index)=>agentSlots.set(id,index));
   const activeIds=[...bucket.working,...bucket['in review'],...bucket.fixing].sort((a,b)=>issues[a].order-issues[b].order);
   for(const id of activeSlots.keys())if(!activeIds.includes(id))activeSlots.delete(id);for(const id of activeIds)if(!activeSlots.has(id)){const row=vacant(activeSlots);activeSlots.set(id,row);activeRows.set(id,row);}
   const targets={};
   for(const [key,x,w] of columns){
     const ids=key==='done'?bucket[key].slice(0,3):bucket[key];
     ids.forEach((id,index)=>{const i=key==='done'?index:['working','in review','fixing'].includes(key)?(activeRows.get(id)??0):slots[key].get(id);const cols=key==='new'?2:key==='ready'?3:1;const width=key==='new'?60:key==='ready'?60:key==='done'?60:w-6;const tall=['in review','fixing'].includes(key);targets[id]={x:x+(i%cols)*(width+4),y:key==='done'?255+i*34:174+Math.floor(i/cols)*(cols>1?32:(key==='refining'?84:104)),width,column:key,detail:tall};});
   }
   let movedIndex=0;
   for(const [id,target] of Object.entries(targets)){
     const previous=snapshots.at(-1)?.issues[id];
     const changed=changedIssues.has(id)&&previous&&previous.stage!==issues[id].stage;
     const enter=!previous;
     const delay=changedIssues.has(id)?movedIndex++*stagger:0;
     addMotion(id,t,target,delay,changed,enter);
   }
   live.forEach(id=>addMotion(id,t,{x:30+agentSlots.get(id)*180,y:482},newAgents.has(id)?[...newAgents].indexOf(id)*stagger:0,false,!snapshots.at(-1)?.agents[id]));
   snapshots.push({t,t_s:group.t_s,issues:structuredClone(issues),agents:structuredClone(agents),live,targets,counts:Object.fromEntries(Object.entries(bucket).map(([key,ids])=>[key,ids.length]))});
 }
 // GSAP rounds timeline positions to 1e-7 s; match evidence boundaries within that precision.
 const snapshotAt=time=>{const t=Math.max(0,Math.min(duration,time));let lo=0,hi=snapshots.length;while(lo<hi){const mid=(lo+hi)>>1;if(snapshots[mid].t<=t+1e-7)lo=mid+1;else hi=mid;}return snapshots[Math.max(0,lo-1)];};
 const sourceSecondsAt=time=>Math.min(duration,Math.max(0,time))/duration*source.duration_s;
 const elapsed=seconds=>{const m=Math.floor(seconds/60),h=Math.floor(m/60),r=m%60;return (h?h+' h ':'')+r+' min';};
 const clockAt=time=>{const seconds=13*3600+16*60+53+Math.min(duration,Math.max(0,time))/duration*source.duration_s;return String(Math.floor(seconds/3600)).padStart(2,'0')+':'+String(Math.floor(seconds/60)%60).padStart(2,'0')+' SAST';};
 const icons={starting:'M8 1.5v3M8 11.5v3M1.5 8h3M11.5 8h3M3.4 3.4l2.1 2.1M10.5 10.5l2.1 2.1M3.4 12.6l2.1-2.1M10.5 5.5l2.1-2.1',working:'M13.4 6a5.5 5.5 0 0 0-9.8-1.2L2 6.5M2 2.5v4h4M2.6 10a5.5 5.5 0 0 0 9.8 1.2l1.6-1.7M14 13.5v-4h-4',idle:'M5.5 3v10M10.5 3v10',blocked:'M8 1.5l6.5 12h-13zM8 5.5v3.5M8 11v.2'};
 function renderAt(time){
   const s=snapshotAt(time);root.dataset.time=String(time);q('#day-clock').textContent=clockAt(time);
   for(const [key,count] of Object.entries(s.counts))q('#count-'+key.replaceAll(' ','-')).textContent=count;
   q('#live-count').textContent=s.live.length;
   const last=[...source.changes].reverse().find(c=>c.t_s<=sourceSecondsAt(time)&&c.issue);if(last){const stage=s.issues[last.issue]?.stage||last.stage||'';q('#last-change').textContent='#'+num(last.issue)+' '+source.titles[last.issue]+' → '+stage;}else q('#last-change').textContent='';
   for(const id of issueIds){const node=issueNodes[id],card=node.firstElementChild,value=s.issues[id],target=s.targets[id];node.dataset.stage=value?.stage||'';node.dataset.visible=String(!!target);node.dataset.column=value?columnOf(value.stage):'';node.dataset.agent='';card.style.opacity=target?'1':'0';if(!target)continue;
     const p=at(motion[id],time);card.style.transform='translate('+p.x.toFixed(3)+'px,'+p.y.toFixed(3)+'px)';card.style.width=target.width+'px';node.style.zIndex=p.moving?(target.column==='new'||target.column==='ready'?'10':'20'):'2';
     const active=!['new','ready','done'].includes(target.column);card.className='issue-card'+(active?' is-active':'')+(target.detail?' has-detail':'')+(target.column==='fixing'?' is-fixing':'')+(target.column==='done'?' is-done':'');
     const preferred=target.column==='refining'?'refiner':target.column==='in review'?'reviewer':'author';
     const related=s.live.filter(a=>s.agents[a].issue===id);const agent=related.find(a=>s.agents[a].role===preferred)||related[0]||'';
     node.dataset.agent=agent;card.querySelector('.issue-agent').textContent=agent;
     const detail=value.stage.match(/round \d+/)?.[0]||(['merging','deploying','verifying'].includes(value.stage)?value.stage:'');card.querySelector('.issue-detail').textContent=detail;card.querySelector('.issue-elapsed').textContent='· '+elapsed(Math.max(0,sourceSecondsAt(time)-value.entered));
   }
   for(const id of agentIds){const node=agentNodes[id],card=node.firstElementChild,value=s.agents[id],live=!!value&&value.state!=='ended';node.dataset.state=value?.state||'';node.dataset.live=String(live);node.dataset.issue=value?.issue||'';node.dataset.role=value?.role||'';card.style.opacity=live?'1':'0';if(!live)continue;const p=at(motion[id],time);card.style.transform='translate('+p.x.toFixed(3)+'px,'+p.y.toFixed(3)+'px)';card.dataset.state=value.state;card.querySelector('.agent-issue').textContent='#'+value.issue.split('#')[1];card.querySelector('.agent-state').textContent=value.state;card.querySelector('.agent-elapsed').textContent='· '+elapsed(Math.max(0,sourceSecondsAt(time)-(value.t_s??0)));card.querySelector('.state-path').setAttribute('d',icons[value.state]);}
 }
 // A fresh copy permits independent auditing without allowing the replay to be mutated.
 window.__boardSnapshot=(time=Number(root.dataset.time)||0)=>{const s=snapshotAt(time);return structuredClone({time,clock:clockAt(time),sourceSeconds:Math.min(duration,Math.max(0,time))/duration*source.duration_s,issues:s.issues,agents:s.agents,liveAgentIds:s.live,counts:s.counts});};
 window.__boardRenderAt=renderAt;
 // A property setter renders even when a deterministic seek suppresses GSAP callbacks.
 let current=0;const driver={};Object.defineProperty(driver,'time',{get:()=>current,set:t=>{current=t;renderAt(timeline.time());}});
 const timeline=gsap.timeline({paused:true});timeline.to(driver,{time:duration+hold,duration:duration+hold,ease:'none'},0);window.__timelines=window.__timelines||{};window.__timelines.board=timeline;renderAt(0);
})();
`;
const html=`<template>\n<style>${css}</style>\n<div id="root" data-composition-id="board" data-duration="26" data-width="960" data-height="600" data-layout-allow-overlap>\n<div class="topline"><span>temet-work · group core · 27 Nov 2026</span><span id="last-change" class="last-change"></span><span id="day-clock" class="day-clock">13:16 SAST</span></div><div class="top-rule"></div>\n${headers}\n${issues}\n<div class="agent-divider"></div><div class="agent-heading"><span>agents</span><span id="live-count">0</span></div>\n${agents}\n</div>\n<script>\nconst BOARD_DATA=${JSON.stringify(evidence).replaceAll('<','\\u003c')};\n${runtime}</script>\n</template>\n`;
fs.writeFileSync(path.join(dir,'compositions/board.html'),html);
console.log(`board.html: ${issueIds.length} issue nodes, ${agentIds.length} agent nodes, ${evidence.changes.length} evidence records`);
