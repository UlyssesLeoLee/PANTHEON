"use client";
import {useEffect,useMemo,useRef,useState} from "react";
import {AlignLeft,Clock3,Code2,Download,GitCompare,ListTree,Play,ShieldCheck,TriangleAlert,Trash2} from "lucide-react";
import {complete,diffResults,formatSql,inlineParameters,insertSql,isRead,parameters,paramValue,splitStatements,statementAt,toCSV,type Suggestion} from "../lib/sql";
import {workbook} from "../lib/xlsx";
import {BOM,CSV,XLSX,download} from "../lib/download";
import type {Call,Info,QueryResult,Schema} from "../lib/types";

type Outcome={sql:string;ms:number;result:QueryResult};
type Report={statements:{sql:string;affected:number;rows:number}[];committed:boolean};
type HistoryItem={sql:string;at:number};
const HISTORY="pantheon.sql.history",KEEP=100,DAYS=30;
function readHistory():HistoryItem[]{try{const oldest=Date.now()-DAYS*864e5;return (JSON.parse(localStorage.getItem(HISTORY)??"[]") as HistoryItem[]).filter(h=>h.at>oldest)}catch{return []}}
const show=(v:unknown)=>v===null?<i>NULL</i>:String(v);

export function ResultTable({result,filter=""}:{result:QueryResult;filter?:string}){
 const needle=filter.toLowerCase();const rows=needle?result.rows.filter(r=>r.some(v=>String(v??"NULL").toLowerCase().includes(needle))):result.rows;
 return <div className="result-scroll"><table><thead><tr>{result.columns.map((c,i)=><th key={i}>{c}</th>)}</tr></thead><tbody>{rows.map((r,i)=><tr key={i}>{r.map((v,j)=><td key={j}>{show(v)}</td>)}</tr>)}</tbody></table></div>;
}

export default function SqlPanel({connected,call,schema,info,sql,setSql,onError,onChanged}:{connected:boolean;call:Call;schema:Schema;info:Info;sql:string;setSql:(sql:string)=>void;onError:(message:string)=>void;onChanged:()=>void}){
 const area=useRef<HTMLTextAreaElement>(null);const [busy,setBusy]=useState(false);
 const [outcomes,setOutcomes]=useState<Outcome[]>([]);const [active,setActive]=useState(0);const [baseline,setBaseline]=useState<Outcome[]|null>(null);
 const [plan,setPlan]=useState<string[]|null>(null);const [report,setReport]=useState<(Report&{script:string})|null>(null);
 const [filter,setFilter]=useState("");const [values,setValues]=useState<Record<string,string>>({});const [history,setHistory]=useState<HistoryItem[]|null>(null);
 const [popup,setPopup]=useState<{from:number;items:Suggestion[];index:number;moved?:boolean;left:number;top:number}|null>(null);
 const names=useMemo(()=>parameters(sql),[sql]);const statements=useMemo(()=>splitStatements(sql),[sql]);const writes=statements.some(s=>!isRead(s.text));
 const bound=()=>Object.fromEntries(names.map(n=>[n,paramValue(values[n]??"")]));const script=inlineParameters(sql,bound());
 const caret=useRef<number|null>(null);useEffect(()=>{if(caret.current!==null&&area.current){area.current.setSelectionRange(caret.current,caret.current);caret.current=null}},[sql]);

 async function work(job:()=>Promise<void>){setBusy(true);onError("");setPopup(null);try{if(!connected)throw new Error("当前处于预览模式。请先在连接设置中连接本地 Rust API。");await job()}catch(e){onError(e instanceof Error?e.message:String(e))}finally{setBusy(false)}}
 const query=(text:string)=>{const all=bound();return call<QueryResult>("/api/query",{sql:text,limit:500,params:Object.fromEntries(parameters(text).map(n=>[n,all[n]]))})};
 function remember(text:string){const next=[{sql:text,at:Date.now()},...readHistory().filter(h=>h.sql!==text)].slice(0,KEEP);try{localStorage.setItem(HISTORY,JSON.stringify(next))}catch{/* A full or blocked storage must not stop the query. */}if(history)setHistory(next)}
 function selection(){const a=area.current;return a&&a.selectionStart!==a.selectionEnd?sql.slice(a.selectionStart,a.selectionEnd):null}
 const run=(which:"all"|"current")=>work(async()=>{
  const chosen=selection();const list=chosen!==null?splitStatements(chosen):which==="current"?[statementAt(sql,area.current?.selectionStart??0)].filter(s=>s!==undefined):statements;
  if(!list.length)throw new Error("没有可执行的语句");
  const blocked=list.find(s=>!isRead(s.text));if(blocked)throw new Error(info.writable?`“${blocked.text.slice(0,40)}”会修改数据，请使用「预演写入」`:"当前连接只读，只能运行 SELECT、WITH 和 EXPLAIN");
  remember(chosen??(which==="current"?list[0].text:sql));setPlan(null);setReport(null);setOutcomes([]);setActive(0);setFilter("");
  const done:Outcome[]=[];for(const [i,s] of list.entries()){const start=performance.now();try{const result=await query(s.text);done.push({sql:s.text,ms:performance.now()-start,result});setOutcomes([...done])}catch(e){throw new Error(list.length>1?`第 ${i+1} 条语句：${e instanceof Error?e.message:e}`:e instanceof Error?e.message:String(e))}}
 });
 const explain=()=>work(async()=>{const target=statementAt(sql,area.current?.selectionStart??0)?.text;if(!target)throw new Error("没有可分析的语句");if(!isRead(target)||/^\s*explain\b/i.test(target))throw new Error("请把光标放在 SELECT 或 WITH 语句上");
  const r=await query(`${info.kind==="sqlite"?"EXPLAIN QUERY PLAN":"EXPLAIN"} ${target}`);setReport(null);
  if(info.kind!=="sqlite"){setPlan(r.rows.map(x=>String(x[0])));return}
  const depth=new Map<unknown,number>();setPlan(r.rows.map(([id,parent,,detail])=>{const d=depth.has(parent)?depth.get(parent)!+1:0;depth.set(id,d);return "   ".repeat(d)+(d?"└ ":"")+detail}))});
 const write=(commit:boolean)=>work(async()=>{const r=await call<Report>("/api/execute",{sql:script,commit});remember(sql);setPlan(null);setOutcomes([]);setReport({...r,script});if(commit)onChanged()});

 function suggest(text:string,at:number,force:boolean){
  const {from,items}=complete(text,at,schema.tables);if(!items.length||(!force&&from===at&&text[at-1]!==".")||(items.length===1&&items[0].insert===text.slice(from,at))){setPopup(null);return}
  const before=text.slice(0,from).split("\n");setPopup({from,items,index:0,left:before.at(-1)!.length,top:before.length*23-(area.current?.scrollTop??0)});
 }
 function accept(item:Suggestion){const end=area.current?.selectionStart??sql.length;caret.current=popup!.from+item.insert.length;setSql(sql.slice(0,popup!.from)+item.insert+sql.slice(end));setPopup(null);area.current?.focus()}
 function onKey(e:React.KeyboardEvent<HTMLTextAreaElement>){
  if(e.ctrlKey&&e.key==="Enter"){e.preventDefault();run(e.shiftKey?"all":"current");return}
  if(e.ctrlKey&&e.code==="Space"){e.preventDefault();suggest(sql,e.currentTarget.selectionStart,true);return}
  if(!popup)return;
  if(e.key==="ArrowDown"||e.key==="ArrowUp"){e.preventDefault();const n=popup.items.length;setPopup({...popup,moved:true,index:(popup.index+(e.key==="ArrowDown"?1:n-1))%n})}
  // Plain Enter must stay a line break: a short alias often matches a suggestion.
  else if(e.key==="Tab"||(e.key==="Enter"&&popup.moved)){e.preventDefault();accept(popup.items[popup.index])}
  else if(e.key==="Enter"||e.key==="Escape"||e.key==="ArrowLeft"||e.key==="ArrowRight")setPopup(null);
 }
 const current=outcomes[active];const before=baseline?.[active];const diff=current&&before?diffResults(before.result,current.result):null;
 const table=current&&{name:/\bfrom\s+([A-Za-z_]\w*)\s*(?:;|$|where|order|limit)/i.exec(current.sql)?.[1]??"result"};
 return <>
  <section className="panel editor-panel"><div className="panel-heading"><h2>查询编辑器</h2><div className="tools">
   <button className="btn primary" disabled={busy} onClick={()=>run("all")}><Play size={14}/>{busy?"执行中...":"运行查询"}</button>
   <button className="btn secondary" disabled={busy} title="Ctrl+Enter" onClick={()=>run("current")}>运行当前语句</button>
   {info.kind!=="pithos"&&<button className="btn secondary" disabled={busy} onClick={explain}><ListTree size={14}/>执行计划</button>}
   <button className="btn secondary" onClick={()=>setSql(formatSql(sql))}><AlignLeft size={14}/>格式化</button>
   <button className="btn secondary" onClick={()=>setHistory(history?null:readHistory())}><Clock3 size={14}/>历史</button>
   {info.writable&&<button className="btn danger" disabled={busy||!writes} onClick={()=>write(false)}>预演写入</button>}
  </div></div>
  {history&&<div className="history"><div className="row"><b>最近运行的 SQL</b><span>只保存在本浏览器，{DAYS} 天后删除</span><button className="btn secondary" onClick={()=>{localStorage.removeItem(HISTORY);setHistory([])}}><Trash2 size={13}/>清空</button></div>{history.length?history.map(h=><button key={h.at} onClick={()=>{setSql(h.sql);setHistory(null)}}><small>{new Date(h.at).toLocaleString()}</small><code>{h.sql.replace(/\s+/g," ").slice(0,160)}</code></button>):<p>还没有记录</p>}</div>}
  <div className="editor"><div className="line-numbers">{sql.split("\n").map((_,i)=><div key={i}>{i+1}</div>)}</div><div className="editor-area"><textarea ref={area} wrap="off" spellCheck={false} aria-label="SQL 编辑器" value={sql} rows={Math.max(10,sql.split("\n").length)} onChange={e=>{setSql(e.target.value);suggest(e.target.value,e.target.selectionStart,false)}} onKeyDown={onKey} onBlur={()=>setPopup(null)} onClick={()=>setPopup(null)}/>
   {popup&&<div className="completion" role="listbox" aria-label="补全建议" style={{left:`min(${popup.left}ch, calc(100% - 290px))`,top:popup.top}}>{popup.items.map((x,i)=><div role="option" aria-selected={i===popup.index} ref={i===popup.index?el=>el?.scrollIntoView({block:"nearest"}):undefined} key={x.insert} onMouseDown={e=>{e.preventDefault();accept(x)}}><span>{x.label}</span><small>{x.detail}</small></div>)}</div>}</div></div>
  {names.length>0&&<div className="params"><b>参数</b>{names.map(n=><label key={n}>:{n}<input value={values[n]??""} placeholder="输入 NULL 表示空值" onChange={e=>setValues({...values,[n]:e.target.value})}/></label>)}</div>}
  <div className="editor-bottom"><span><ShieldCheck size={13}/> {info.writable?"写入已开启：修改语句先预演，再提交":"只读：禁止写入数据"}</span><span>{info.kind==="pithos"?"支持 SELECT key, value … WHERE key = / LIKE '前缀%' · ":"Ctrl+Space 补全 · Ctrl+Enter 运行当前语句 · "}每条最多返回 500 行</span></div></section>

  {report&&<section className="panel editor-panel"><div className="panel-heading"><h2>{report.committed?"已提交":"预演结果（已回滚，数据未改变）"}</h2>{!report.committed&&<button className="btn danger" disabled={busy||script!==report.script} onClick={()=>write(true)}><TriangleAlert size={14}/>提交到数据库</button>}</div><div className="result-scroll"><table><thead><tr><th>#</th><th>语句</th><th>影响行数</th></tr></thead><tbody>{report.statements.map((s,i)=><tr key={i}><td>{i+1}</td><td><code>{s.sql}</code></td><td>{s.affected}</td></tr>)}</tbody></table></div>{!report.committed&&script!==report.script&&<div className="panel-footer">SQL 已修改，请重新预演。</div>}</section>}
  {plan&&<section className="panel editor-panel"><div className="panel-heading"><h2>执行计划</h2><button className="btn secondary" onClick={()=>setPlan(null)}>关闭</button></div><pre className="code">{plan.join("\n")}</pre></section>}

  {!report&&<section className="panel result-panel"><div className="panel-heading"><h2>查询结果</h2>{current&&<div className="tools"><input className="filter" aria-label="筛选结果" placeholder="筛选结果..." value={filter} onChange={e=>setFilter(e.target.value)}/>
   <button className="btn secondary" onClick={()=>setBaseline(baseline?null:outcomes)}><GitCompare size={14}/>{baseline?"取消对比":"设为对比基准"}</button>
   <button className="btn secondary" onClick={()=>download("PANTHEON_result.csv",BOM+toCSV(current.result.columns,current.result.rows),CSV)}><Download size={14}/> CSV</button>
   <button className="btn secondary" onClick={()=>download("PANTHEON_result.xlsx",workbook([...outcomes.map((o,i)=>({name:`结果${i+1}`,rows:[o.result.columns,...o.result.rows]})),{name:"SQL",rows:[["#","SQL","行数","是否截断"],...outcomes.map((o,i)=>[i+1,o.sql,o.result.rows.length,o.result.truncated?"是":"否"])]}]),XLSX)}><Download size={14}/> Excel</button>
   <button className="btn secondary" onClick={()=>download("PANTHEON_result.sql",insertSql(table!,current.result.columns,current.result.rows))}><Download size={14}/> INSERT</button></div>}</div>
   {outcomes.length>1&&<div className="subtabs inset">{outcomes.map((o,i)=><button key={i} className={i===active?"active":""} onClick={()=>setActive(i)}>结果 {i+1} · {o.result.rows.length} 行</button>)}</div>}
   {current?<>{diff&&<Diff diff={diff} columns={current.result.columns} partial={current.result.truncated||before!.result.truncated}/>}<ResultTable result={current.result} filter={filter}/><div className="panel-footer">{current.result.rows.length} 行 · {Math.round(current.ms)} ms {current.result.truncated?"· 已达到结果上限":"· 查询完成"}</div></>:<div className="empty"><Code2 size={32}/><b>准备就绪</b><p>连接 API 后，运行查询查看数据。</p></div>}</section>}
 </>;
}

function Diff({diff,columns,partial}:{diff:ReturnType<typeof diffResults>;columns:string[];partial:boolean}){
 if(!diff.columns)return <div className="time-banner">两次结果的列不同，无法逐行对比。</div>;
 const changed=[...diff.removed.map(r=>["−",r] as const),...diff.added.map(r=>["+",r] as const)];
 return <div className="diff"><b>{changed.length?`与基准相比：新增 ${diff.added.length} 行，减少 ${diff.removed.length} 行，相同 ${diff.same} 行`:`与基准一致（${diff.same} 行）`}</b>{partial&&<small>结果被截断，只对比了已返回的行。</small>}
  {changed.length>0&&<div className="result-scroll"><table><thead><tr><th/>{columns.map((c,i)=><th key={i}>{c}</th>)}</tr></thead><tbody>{changed.map(([sign,r],i)=><tr key={i} className={sign==="+"?"added":"removed"}><td>{sign}</td>{r.map((v,j)=><td key={j}>{show(v)}</td>)}</tr>)}</tbody></table></div>}</div>;
}
