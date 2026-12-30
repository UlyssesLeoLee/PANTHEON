"use client";
import {useEffect,useMemo,useRef,useState} from "react";
import {Download,LayoutGrid,ZoomIn,ZoomOut} from "lucide-react";
import {createDdl,type Dialect} from "../lib/sql";
import {download,fileName} from "../lib/download";
import type {DbTable,Schema} from "../lib/types";

type Point={x:number;y:number};
const W=230,HEAD=34,ROW=24,MAX=12;
const shown=(t:DbTable)=>Math.min(t.columns.length,MAX);const height=(t:DbTable)=>HEAD+shown(t)*ROW+(t.columns.length>MAX?ROW:0)+6;
const clip=(s:string,n:number)=>s.length>n?s.slice(0,n-1)+"…":s;
const same=(a:string,b:string)=>a.toLowerCase()===b.toLowerCase();

/** Places referenced tables left of the tables that use them; tables without relations go below. */
export function layout(tables:DbTable[]):Record<string,Point>{
 const level=new Map<string,number>();const visit=(t:DbTable,path:Set<string>):number=>{const known=level.get(t.name);if(known!==undefined)return known;if(path.has(t.name))return 0;path.add(t.name);
  const n=Math.max(0,...t.foreign_keys.map(k=>tables.find(x=>same(x.name,k.to_table))).filter(p=>p&&p!==t).map(p=>visit(p!,path)+1));path.delete(t.name);level.set(t.name,n);return n};
 tables.forEach(t=>visit(t,new Set()));const linked=(t:DbTable)=>t.foreign_keys.length>0||tables.some(x=>x.foreign_keys.some(k=>same(k.to_table,t.name)));
 const out:Record<string,Point>={};const bottom:number[]=[];
 for(const t of tables.filter(linked)){const c=level.get(t.name)!;const y=bottom[c]??40;out[t.name]={x:40+c*(W+110),y};bottom[c]=y+height(t)+44}
 let x=40,y=Math.max(0,...bottom.filter(Boolean))+(bottom.length?20:40),tall=0;for(const t of tables.filter(t=>!linked(t))){out[t.name]={x,y};tall=Math.max(tall,height(t));x+=W+50;if(x>1100){x=40;y+=tall+44;tall=0}}
 return out;
}

export default function ErPanel({schema,onTable}:{schema:Schema;onTable:(name:string)=>void}){
 const store="pantheon.er."+schema.database;const automatic=useMemo(()=>layout(schema.tables),[schema]);const [moved,setMoved]=useState<Record<string,Point>>({});const [zoom,setZoom]=useState(1);const [dialect,setDialect]=useState<Dialect|"">("");
 const svg=useRef<SVGSVGElement>(null);const drag=useRef<{name:string;dx:number;dy:number}|null>(null);
 useEffect(()=>{try{setMoved(JSON.parse(localStorage.getItem(store)??"{}"))}catch{setMoved({})}},[store]);
 const at=(name:string)=>moved[name]??automatic[name];const width=Math.max(900,...schema.tables.map(t=>at(t.name).x+W+40)),tall=Math.max(560,...schema.tables.map(t=>at(t.name).y+height(t)+40));
 const save=(next:Record<string,Point>)=>{setMoved(next);try{localStorage.setItem(store,JSON.stringify(next))}catch{/* The layout still works for this visit. */}};
 const point=(e:React.PointerEvent)=>{const r=svg.current!.getBoundingClientRect();return {x:(e.clientX-r.left)/zoom,y:(e.clientY-r.top)/zoom}};
 const edges=schema.tables.flatMap(t=>t.foreign_keys.map((k,i)=>{const p=schema.tables.find(x=>same(x.name,k.to_table));if(!p)return null;const a=at(t.name),b=at(p.name);const row=(x:DbTable,c:string)=>{const n=x.columns.findIndex(y=>same(y.name,c));return HEAD+(n<0||n>=shown(x)?shown(x):n+.5)*ROW};
  const y1=a.y+row(t,k.from),y2=b.y+row(p,k.to);if(p===t)return {id:t.name+i,d:`M ${a.x+W} ${y1} C ${a.x+W+60} ${y1}, ${a.x+W+60} ${y2}, ${a.x+W} ${y2}`};
  const right=b.x>a.x+W/2;const x1=right?a.x+W:a.x,x2=right?b.x:b.x+W,bend=Math.max(40,Math.abs(x1-x2)/2)*(right?1:-1);return {id:t.name+i,d:`M ${x1} ${y1} C ${x1+bend} ${y1}, ${x2-bend} ${y2}, ${x2} ${y2}`}})).filter(e=>e!==null);
 function exportAs(kind:"svg"|"png"){const copy=svg.current!.cloneNode(true) as SVGSVGElement;copy.setAttribute("xmlns","http://www.w3.org/2000/svg");copy.setAttribute("width",String(width));copy.setAttribute("height",String(tall));const source=new XMLSerializer().serializeToString(copy);const name=fileName(schema.database)+"_ER";
  if(kind==="svg"){download(name+".svg",source,"image/svg+xml");return}
  const image=new Image();image.onload=()=>{const scale=Math.min(2,8000/width,8000/tall);const canvas=document.createElement("canvas");canvas.width=width*scale;canvas.height=tall*scale;const c=canvas.getContext("2d")!;c.scale(scale,scale);c.drawImage(image,0,0);canvas.toBlob(async b=>{if(b)download(name+".png",new Uint8Array(await b.arrayBuffer()),"image/png")})};image.src="data:image/svg+xml;charset=utf-8,"+encodeURIComponent(source)}
 const ddl=dialect?createDdl(schema.tables,dialect):"";
 return <><section className="panel er-panel"><div className="panel-heading"><h2>关系视图</h2><div className="tools">
   <button className="btn secondary" aria-label="缩小" onClick={()=>setZoom(Math.max(.3,zoom-.1))}><ZoomOut size={14}/></button><small>{Math.round(zoom*100)}%</small><button className="btn secondary" aria-label="放大" onClick={()=>setZoom(Math.min(2,zoom+.1))}><ZoomIn size={14}/></button>
   <button className="btn secondary" onClick={()=>save({})}><LayoutGrid size={14}/>自动布局</button><button className="btn secondary" onClick={()=>exportAs("svg")}><Download size={14}/> SVG</button><button className="btn secondary" onClick={()=>exportAs("png")}><Download size={14}/> PNG</button>
   <select aria-label="生成 DDL" value={dialect} onChange={e=>setDialect(e.target.value as Dialect|"")}><option value="">生成 DDL...</option><option value="sqlite">SQLite</option><option value="postgres">PostgreSQL</option><option value="mysql">MySQL</option></select></div></div>
  <div className="er-canvas"><svg ref={svg} width={width*zoom} height={tall*zoom} viewBox={`0 0 ${width} ${tall}`} fontFamily="Segoe UI, Noto Sans SC, Arial, sans-serif" onPointerMove={e=>{const d=drag.current;if(!d)return;const p=point(e);setMoved(m=>({...m,[d.name]:{x:Math.max(0,p.x-d.dx),y:Math.max(0,p.y-d.dy)}}))}} onPointerUp={()=>{if(drag.current){drag.current=null;save(moved)}}}>
   {schema.tables.map(t=>{const p=at(t.name);return <g key={t.name} data-table={t.name} transform={`translate(${p.x} ${p.y})`} style={{cursor:"move",touchAction:"none",userSelect:"none"}} onPointerDown={e=>{const q=point(e);drag.current={name:t.name,dx:q.x-p.x,dy:q.y-p.y};svg.current!.setPointerCapture(e.pointerId)}} onDoubleClick={()=>onTable(t.name)}>
    <rect width={W} height={height(t)} rx="8" fill="#ffffff" stroke="#d9dbee"/><path d={`M0 ${HEAD} V8 a8 8 0 0 1 8 -8 H${W-8} a8 8 0 0 1 8 8 V${HEAD} Z`} fill={t.view?"#7b8197":"#4e49c4"}/><text x="12" y="22" fontSize="12" fontWeight="700" fill="#ffffff">{clip(t.name,26)}</text>
    {t.columns.slice(0,MAX).map((c,i)=>{const y=HEAD+i*ROW+17;const fk=t.foreign_keys.some(k=>k.from===c.name);return <g key={c.name} fontSize="11"><text x="12" y={y} fontSize="9" fontWeight="700" fill={c.primary_key?"#c78a16":"#7a76e0"}>{c.primary_key?"PK":fk?"FK":""}</text><text x="34" y={y} fill="#3d4460">{clip(c.name,18)}</text><text x={W-10} y={y} textAnchor="end" fontSize="10" fill="#9a9fb3">{clip(c.data_type,12)}</text></g>})}
    {t.columns.length>MAX&&<text x="34" y={HEAD+MAX*ROW+17} fontSize="11" fill="#9a9fb3">还有 {t.columns.length-MAX} 个字段</text>}</g>})}
   {edges.map(e=><path key={e.id} d={e.d} fill="none" stroke="#8c90e7" strokeWidth="1.6" pointerEvents="none"/>)}</svg></div><div className="panel-footer">拖动表可调整位置，双击打开表。布局保存在本浏览器。</div></section>
  {dialect&&<section className="panel ddl-panel"><div className="panel-heading"><h2>DDL 草稿 · {dialect}</h2><button className="btn secondary" onClick={()=>download(`${fileName(schema.database)}_${dialect}.sql`,ddl)}><Download size={14}/>下载</button></div><pre className="code">{ddl||"没有表"}</pre><div className="panel-footer">只含表、字段、主键和外键，不含默认值、索引、检查约束和视图。类型是常用映射，执行前请检查。</div></section>}</>;
}
