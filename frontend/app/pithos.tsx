"use client";
import {useCallback,useEffect,useRef,useState} from "react";
import {AlertTriangle,Clock3,Copy,Database,FileClock,HeartPulse,KeyRound,Search,ShieldCheck,TerminalSquare} from "lucide-react";

export type Damage={offset:number;reason:string};
export type StoreInfo={name:string;model:string;path:string;file_bytes:number;modified_ms:number|null;damage:Damage|null;intact_bytes:number;records:number;puts:number;deletes:number;live_keys:number;live_bytes:number;reclaimable_bytes:number;namespaces:{name:string;keys:number;live_bytes:number}[]};
export type Overview={root:string;stores:StoreInfo[]};
type Summary={bytes:number;format:string;preview:string};
type Entry=Summary&{key:string;offset:number};
type EntriesPage={entries:Entry[];next:string|null;total:number};
type LogRecord={offset:number;end:number;op:"put"|"delete";namespace:string;key:string;value:Summary|null};
type EntryDetail={value:{bytes:number;format:string;text:string|null;hex:string;clipped:boolean}|null;versions:LogRecord[];version_count:number};
type LogPage={records:LogRecord[];next:number|null;damage:Damage|null};
export type Call=<T>(path:string,body?:unknown)=>Promise<T>;

const MODEL:Record<string,string>={kv:"键值 KV",document:"文档 Document",unknown:"未知类型"};
export function size(bytes:number){if(bytes<1024)return `${bytes} B`;const units=["KiB","MiB","GiB"];let value=bytes/1024,unit=0;while(value>=1024&&unit<2){value/=1024;unit++}return `${value.toFixed(1)} ${units[unit]}`}

/** Indents JSON by changing whitespace only, so large numbers and duplicate keys stay exactly as stored. */
export function indentJson(text:string){
 let out="",depth=0,quoted=false;
 const line=()=>"\n"+"  ".repeat(depth);
 for(let i=0;i<text.length;i++){const c=text[i];
  if(quoted){out+=c;if(c==="\\")out+=text[++i]??"";else if(c==='"')quoted=false;continue}
  if(/\s/.test(c))continue;
  if(c==='"'){quoted=true;out+=c}
  else if(c==="{"||c==="["){const close=c==="{"?"}":"]";let next=i+1;while(/\s/.test(text[next]??""))next++;if(text[next]===close){out+=c+close;i=next}else{depth++;out+=c+line()}}
  else if(c==="}"||c==="]"){depth--;out+=line()+c}
  else if(c===",")out+=c+line();
  else if(c===":")out+=": ";
  else out+=c;
 }
 return out;
}
function hexDump(hex:string){const bytes=hex.match(/../g)??[];const lines:string[]=[];for(let i=0;i<bytes.length;i+=16){const row=bytes.slice(i,i+16);lines.push(`${i.toString(16).padStart(6,"0")}  ${row.join(" ").padEnd(47)}  ${row.map(b=>{const n=parseInt(b,16);return n>31&&n<127?String.fromCharCode(n):"."}).join("")}`)}return lines.join("\n")}
/** Quotes one PowerShell argument. */
const quote=(text:string)=>`'${text.replaceAll("'","''")}'`;

export default function PithosPanel({overview,call,table,onTable,onError}:{overview:Overview;call:Call;table:string;onTable:(table:string)=>void;onError:(message:string)=>void}){
 const [storeName,setStoreName]=useState("");const [namespace,setNamespace]=useState("");
 const [view,setView]=useState<"keys"|"log"|"backup">("keys");
 const [prefix,setPrefix]=useState("");const [at,setAt]=useState<number|null>(null);
 const [page,setPage]=useState<EntriesPage|null>(null);const [key,setKey]=useState("");const [detail,setDetail]=useState<EntryDetail|null>(null);
 const [log,setLog]=useState<LogPage|null>(null);const [mode,setMode]=useState<"text"|"raw"|"hex">("text");const [copied,setCopied]=useState("");
 // Only the newest request of each kind may update the view.
 const pageRequest=useRef(0),detailRequest=useRef(0),logRequest=useRef(0);
 const store=overview.stores.find(s=>s.name===storeName)??overview.stores[0];
 // A damaged store can only be read up to its last intact frame.
 const point=at??(store?.damage?store.damage.offset:null);

 const choose=useCallback((nextStore:string,nextNamespace:string)=>{setStoreName(nextStore);setNamespace(nextNamespace);setKey("");setDetail(null);setPrefix("");setAt(null)},[]);
 // Follows the table selected in the sidebar, and falls back to the first namespace.
 useEffect(()=>{const slash=table.indexOf("/");const wanted=slash>0?overview.stores.find(s=>s.name===table.slice(0,slash)):undefined;
  if(wanted)choose(wanted.name,table.slice(slash+1));else{const first=overview.stores.find(s=>s.namespaces.length)??overview.stores[0];if(first)choose(first.name,first.namespaces[0]?.name??"")}},[table,overview,choose]);

 useEffect(()=>{const id=++pageRequest.current;if(!store||!namespace){setPage(null);return}
  const timer=setTimeout(()=>call<EntriesPage>("entries",{store:store.name,namespace,prefix,at:point}).then(p=>{if(id===pageRequest.current)setPage(p)}).catch(e=>{if(id===pageRequest.current){setPage(null);onError(String(e))}}),150);
  return ()=>clearTimeout(timer)},[store,namespace,prefix,point,call,onError]);
 useEffect(()=>{const id=++detailRequest.current;if(!store||!key){setDetail(null);return}
  call<EntryDetail>("entry",{store:store.name,namespace,key,at:point}).then(d=>{if(id===detailRequest.current)setDetail(d)}).catch(e=>{if(id===detailRequest.current){setDetail(null);onError(String(e))}})},[store,namespace,key,point,call,onError]);
 useEffect(()=>{const id=++logRequest.current;if(view!=="log"||!store)return;setLog(null);
  call<LogPage>("log",{store:store.name}).then(l=>{if(id===logRequest.current)setLog(l)}).catch(e=>{if(id===logRequest.current)onError(String(e))})},[view,store,call,onError]);

 async function moreKeys(){if(!page?.next)return;const id=pageRequest.current;try{const next=await call<EntriesPage>("entries",{store:store.name,namespace,prefix,at:point,after:page.next});if(id===pageRequest.current)setPage({...next,entries:[...page.entries,...next.entries]})}catch(e){onError(String(e))}}
 async function moreLog(){if(!log?.next)return;const id=logRequest.current;try{const next=await call<LogPage>("log",{store:store.name,before:log.next});if(id===logRequest.current)setLog({...next,records:[...log.records,...next.records]})}catch(e){onError(String(e))}}
 async function copy(text:string){try{await navigator.clipboard.writeText(text);setCopied(text)}catch{onError("浏览器不允许写入剪贴板，请手动复制。")}}
 // The log can leave the sidebar table, so the panel state is set even when the table is unchanged.
 function pick(nextStore:string,nextNamespace:string){choose(nextStore,nextNamespace);if(nextNamespace)onTable(`${nextStore}/${nextNamespace}`)}
 function open(record:LogRecord,offset:number){setNamespace(record.namespace);setPrefix("");setKey(record.key);setAt(offset);setView("keys")}

 if(!store)return <section className="panel"><div className="empty"><Database size={32}/><b>没有找到 WAL 存储</b><p>{overview.root} 中没有 *.wal 文件。</p></div></section>;
 const value=detail?.value;
 const shown=!value?"":mode==="hex"||value.text===null?hexDump(value.hex):mode==="text"&&value.format==="json"&&!value.clipped?indentJson(value.text):value.text;
 const stop=point??store.file_bytes;
 const commands=[
  {title:"创建完整备份",text:`polydb-backup create ${quote(store.path)} '<备份目录>'`},
  {title:"校验备份",text:"polydb-backup verify '<备份目录>' '<备份ID>'"},
  {title:"增量传送 WAL（输出中的 stream= 即流 ID）",text:`polydb-backup ship ${quote(store.path)} '<备份目录>'`},
  {title:`恢复到偏移 ${stop}（写入新目录，不覆盖原库）`,text:`polydb-backup replay '<备份目录>' '<流ID>' '<恢复目录>' --to-offset ${stop}`},
 ];
 return <>
  <div className="store-grid">{overview.stores.map(s=><button key={s.name} aria-pressed={s===store} className={s===store?"store-card active":"store-card"} onClick={()=>pick(s.name,s.namespaces[0]?.name??"")} title={s.path}>
   <span className="store-title"><Database size={16}/><b>{s.name}</b><small>{MODEL[s.model]??s.model}</small>{s.damage?<em className="bad"><AlertTriangle size={12}/>已损坏</em>:<em><ShieldCheck size={12}/>完整</em>}</span>
   <span className="store-stats"><span><b>{s.live_keys}</b>有效键</span><span><b>{s.records}</b>操作记录</span><span><b>{size(s.file_bytes)}</b>文件大小</span><span><b>{s.intact_bytes?Math.round(s.reclaimable_bytes/s.intact_bytes*100):0}%</b>历史数据</span></span>
  </button>)}</div>
  {store.damage&&<div className="error"><HeartPulse size={16}/><span>{store.name}.wal 在字节 {store.damage.offset} 处损坏（{store.damage.reason}）。之前的 {store.records} 条记录完整，下面只显示这部分数据。如果 PITHOS 正在写入，请刷新重试。</span></div>}
  <div className="subtabs">{([["keys","键浏览器",KeyRound],["log","操作日志",FileClock],["backup","备份与恢复",TerminalSquare]] as const).map(([id,label,Icon])=><button key={id} aria-pressed={view===id} className={view===id?"active":""} onClick={()=>setView(id)}><Icon size={14}/>{label}</button>)}</div>
  {at!==null&&view!=="log"&&<div className="time-banner"><Clock3 size={15}/><span>正在查看 WAL 偏移 <b>{at}</b> 时的数据</span><button className="text-btn" onClick={()=>setAt(null)}>回到最新</button></div>}
  {view==="keys"&&<div className="kv-layout"><section className="panel"><div className="kv-filter"><select aria-label="命名空间" value={namespace} onChange={e=>pick(store.name,e.target.value)}>{!store.namespaces.some(n=>n.name===namespace)&&<option value={namespace}>{namespace||"（无命名空间）"}</option>}{store.namespaces.map(n=><option key={n.name} value={n.name}>{n.name} · {n.keys}</option>)}</select><div className="search"><Search size={14}/><input aria-label="键前缀" value={prefix} onChange={e=>setPrefix(e.target.value)} placeholder="按键前缀筛选，如 user:"/></div></div>
   <div className="key-list">{page?.entries.map(e=><button key={e.key} className={e.key===key?"active":""} onClick={()=>setKey(e.key)}><b>{e.key}</b><span>{e.preview||"（空值）"}</span><small>{e.format} · {size(e.bytes)}</small></button>)}{page&&!page.entries.length&&<div className="empty"><p>此时没有匹配的键。</p></div>}{page?.next&&<button className="more" onClick={moreKeys}>加载更多</button>}</div>
   <div className="panel-footer">{page?`已显示 ${page.entries.length} / ${page.total} 个键`:"—"}</div></section>
   <section className="panel"><div className="panel-heading"><h2 className="key-name">{key||"值与历史"}</h2>{value&&<div className="seg">{([...(value.format==="json"&&!value.clipped?[["text","格式化"]]:[]),...(value.text!==null?[["raw","原文"]]:[]),["hex","HEX"]] as [typeof mode,string][]).map(([id,label])=><button key={id} className={mode===id||(id==="hex"&&value.text===null)||(id==="raw"&&mode==="text"&&(value.format!=="json"||value.clipped))?"active":""} onClick={()=>setMode(id)}>{label}</button>)}</div>}</div>
   {!key?<div className="empty"><KeyRound size={30}/><b>选择一个键</b><p>查看完整内容和每次修改。</p></div>:detail&&<>{value?<><pre className="value-view">{shown||"（空值）"}</pre><div className="table-meta">{value.format} · {size(value.bytes)}{value.clipped||(mode==="hex"&&value.hex.length/2<value.bytes)?" · 内容过长，只显示开头部分":""}</div></>:<div className="empty"><p>{detail.version_count?"该键在此时不存在（未写入或已删除）。":"没有找到该键的记录。"}</p></div>}
    <div className="panel-heading"><h2>版本历史</h2><span>{detail.version_count} VERSIONS</span></div><div className="versions">{detail.versions.map((v,i)=><button key={v.offset} className={(at===null?i===0:v.end<=stop&&!detail.versions.some(o=>o.end<=stop&&o.end>v.end))?"active":""} onClick={()=>setAt(i===0&&!store.damage?null:v.end)}><i className={`op ${v.op}`}>{v.op==="put"?"写入":"删除"}</i><span>{v.value?v.value.preview||"（空值）":"—"}</span><small>@{v.end}</small></button>)}</div>
    {detail.version_count>detail.versions.length&&<div className="panel-footer">只显示最近 {detail.versions.length} 个版本</div>}</>}</section></div>}
  {view==="log"&&<section className="panel"><div className="panel-heading"><h2>操作日志</h2><span>{store.puts} PUT · {store.deletes} DELETE</span></div>{log?<div className="result-scroll"><table><thead><tr><th>偏移</th><th>操作</th><th>命名空间</th><th>键</th><th>值</th><th>大小</th><th></th></tr></thead><tbody>{log.records.map(r=><tr key={r.offset}><td><code>{r.offset}</code></td><td><i className={`op ${r.op}`}>{r.op==="put"?"写入":"删除"}</i></td><td>{r.namespace}</td><td><b>{r.key}</b></td><td className="cut">{r.value?.preview??"—"}</td><td>{r.value?size(r.value.bytes):"—"}</td><td><button className="text-btn" onClick={()=>open(r,r.end)}>查看此刻</button></td></tr>)}</tbody></table></div>:<div className="empty"><p>读取中…</p></div>}<div className="panel-footer">{log?.records.length??0} / {store.records} 条，最新在前 {log?.next!=null&&<button className="text-btn" onClick={moreLog}>加载更早的记录</button>}</div></section>}
  {view==="backup"&&<section className="panel"><div className="panel-heading"><h2>备份与恢复命令</h2><span>POWERSHELL · POLYDB-BACKUP</span></div><div className="table-meta">PANTHEON 只读，不会执行这些命令。替换尖括号内容后，在装有 polydb-backup 的终端中运行。要恢复到其他时刻，先在日志或版本历史中选中它。</div><div className="commands">{commands.map(c=><div key={c.title}><b>{c.title}</b><div><code>{c.text}</code><button className="btn secondary" onClick={()=>copy(c.text)}><Copy size={13}/>{copied===c.text?"已复制":"复制"}</button></div></div>)}</div></section>}
 </>;
}
