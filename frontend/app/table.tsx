"use client";
import {useCallback,useEffect,useRef,useState} from "react";
import {ArrowDown,ArrowUp,Download,Filter as FilterIcon,FlaskConical,KeyRound,Plus,Save,Table2,Trash2,Undo2,Upload} from "lucide-react";
import {createDdl,dummyRows,insertSql,parseCsv,paramValue,templates,toCSV} from "../lib/sql";
import {workbook} from "../lib/xlsx";
import {BOM,CSV,XLSX,download,fileName} from "../lib/download";
import type {BrowsePage,Call,DbTable,Details,Info,Schema} from "../lib/types";

type Filter={column:string;op:string;value:string};
type Browse={table:string;filters:Filter[];sort?:{column:string;desc:boolean}};
const OPS:[string,string][]=[["contains","包含"],["=","="],["<>","≠"],["<","<"],["<=","≤"],[">",">"],[">=","≥"],["null","为 NULL"],["not_null","非 NULL"]];
const PAGE=100,EXPORT_LIMIT=100_000,WRITE_LIMIT=20_000;
const isBlob=(v:unknown)=>typeof v==="string"&&/^\[BLOB \d+ bytes\]$/.test(v);
const text=(e:unknown)=>e instanceof Error?e.message:String(e);

/** Loads every matching row page by page. The pages are separate reads, not one snapshot. */
export async function loadAll(call:Call,request:Browse){
 const rows:unknown[][]=[];for(;;){const page=await call<BrowsePage>("/api/browse",{...request,limit:1000,offset:rows.length});rows.push(...page.rows);if(!page.truncated||rows.length>=EXPORT_LIMIT)return {columns:page.columns,rows,truncated:page.truncated}}
}

export default function TablePanel({call,schema,table,info,onTable,onSql,onError}:{call:Call;schema:Schema;table:DbTable;info:Info;onTable:(name:string)=>void;onSql:(sql:string)=>void;onError:(message:string)=>void}){
 const [tab,setTab]=useState<"data"|"columns"|"indexes"|"keys"|"ddl"|"import">("data");const [details,setDetails]=useState<Details|null>(null);
 useEffect(()=>{let live=true;setDetails(null);call<Details>("/api/details",{table:table.name}).then(d=>{if(live)setDetails(d)},e=>{if(live)onError(text(e))});return()=>{live=false}},[call,table,onError]);
 const template=templates(table);
 return <><div className="subtabs">{([["data","数据"],["columns","字段"],["indexes","索引"],["keys","外键"],["ddl","DDL 与模板"],...(table.view?[]:[["import","导入与测试数据"]])] as [typeof tab,string][]).map(([id,label])=><button key={id} className={tab===id?"active":""} onClick={()=>setTab(id)}>{label}</button>)}</div>
  {tab==="data"&&<DataGrid key={table.name} call={call} table={table} writable={info.writable&&!table.view} onError={onError}/>}
  {tab==="columns"&&<section className="panel"><div className="panel-heading"><h2>{table.name} · 字段</h2></div><div className="result-scroll"><table><thead><tr><th>字段名</th><th>数据类型</th><th>非空</th><th>主键</th><th>默认值</th></tr></thead><tbody>{table.columns.map((c,i)=><tr key={c.name}><td><b>{c.name}</b></td><td><code>{c.data_type}</code></td><td>{c.not_null?"✓":"—"}</td><td>{c.primary_key?<KeyRound size={15}/>:"—"}</td><td><code>{details?.defaults[i]??"—"}</code></td></tr>)}</tbody></table></div></section>}
  {tab==="indexes"&&<section className="panel"><div className="panel-heading"><h2>{table.name} · 索引</h2></div>{details?.indexes.length?<div className="result-scroll"><table><thead><tr><th>索引名</th><th>唯一</th><th>字段</th></tr></thead><tbody>{details.indexes.map(x=><tr key={x.name}><td><b>{x.name}</b></td><td>{x.unique?"✓":"—"}</td><td>{x.columns.join(", ")}</td></tr>)}</tbody></table></div>:<div className="empty">{details?"没有索引":"读取中..."}</div>}</section>}
  {tab==="keys"&&<div className="two-col"><section className="panel"><div className="panel-heading"><h2>引用的表</h2></div><Links rows={table.foreign_keys.map(k=>({table:k.to_table,label:`${k.from} → ${k.to_table}.${k.to}`}))} onTable={onTable}/></section><section className="panel"><div className="panel-heading"><h2>被这些表引用</h2></div><Links rows={(details?.referenced_by??[]).map(k=>({table:k.table,label:`${k.table}.${k.from} → ${k.to}`}))} onTable={onTable}/></section></div>}
  {tab==="ddl"&&<><section className="panel editor-panel"><div className="panel-heading"><h2>{details?.ddl?"数据库中的 DDL":"由结构生成的 DDL（不含默认值、索引和其他约束）"}</h2><button className="btn secondary" disabled={!details} onClick={()=>download(fileName(table.name)+".sql",details!.ddl??createDdl([table],"postgres"))}><Download size={14}/>下载</button></div><pre className="code">{details?details.ddl??createDdl([table],info.kind==="sqlite"?"sqlite":"postgres"):"读取中..."}</pre></section>
   <section className="panel"><div className="panel-heading"><h2>SQL 模板</h2></div><div className="templates">{Object.entries(template).filter(([k])=>k==="SELECT"||!table.view).map(([k,sql])=><div key={k}><pre className="code">{sql}</pre><button className="btn secondary" onClick={()=>onSql(sql)}>{k} 放入编辑器</button></div>)}</div></section></>}
  {tab==="import"&&<Import key={table.name} call={call} table={table} details={details} schema={schema} writable={info.writable} onError={onError}/>}</>;
}
function Links({rows,onTable}:{rows:{table:string;label:string}[];onTable:(name:string)=>void}){return rows.length?<div className="table-list">{rows.map((r,i)=><button key={i} onClick={()=>onTable(r.table)}><span className="table-icon"><Table2 size={17}/></span><span><b>{r.label}</b></span><span className="chev">›</span></button>)}</div>:<div className="empty">没有外键关系</div>}

type Pending={edits:Record<number,Record<string,unknown>>;deleted:number[];added:Record<string,unknown>[]};
const NOTHING:Pending={edits:{},deleted:[],added:[]};
function DataGrid({call,table,writable,onError}:{call:Call;table:DbTable;writable:boolean;onError:(message:string)=>void}){
 const [page,setPage]=useState<BrowsePage|null>(null);const [filters,setFilters]=useState<Filter[]>([]);const [draft,setDraft]=useState<Filter>({column:table.columns[0]?.name??"",op:"contains",value:""});
 const [sort,setSort]=useState<Browse["sort"]>();const [offset,setOffset]=useState(0);const [pending,setPending]=useState<Pending>(NOTHING);const [cell,setCell]=useState<{row:number;column:string;text:string}|null>(null);const [busy,setBusy]=useState(false);
 const keys=table.columns.filter(c=>c.primary_key).map(c=>c.name);const editable=writable&&keys.length>0;const latest=useRef(0);
 const load=useCallback(async()=>{const id=++latest.current;setBusy(true);try{const next=await call<BrowsePage>("/api/browse",{table:table.name,filters,sort,limit:PAGE,offset});if(id===latest.current){setPage(next);setPending(NOTHING);setCell(null)}}catch(e){if(id===latest.current)onError(text(e))}finally{if(id===latest.current)setBusy(false)}},[call,table.name,filters,sort,offset,onError]);
 useEffect(()=>{load()},[load]);
 const count=Object.keys(pending.edits).length+pending.deleted.length+pending.added.length;
 // Changing the view reloads the rows, which would silently drop unsaved edits.
 const guarded=(change:()=>void)=>{if(count){onError("有未保存的修改，请先保存或放弃");return}onError("");change()};
 const at=(row:unknown[],column:string)=>row[page!.columns.indexOf(column)];
 function commitCell(value:unknown){if(!cell||!page)return;const {row,column}=cell;setCell(null);
  if(row<0){const i=-row-1;setPending(p=>({...p,added:p.added.map((a,k)=>k===i?{...a,[column]:value}:a)}));return}
  setPending(p=>{const edit={...p.edits[row]};if(value===at(page.rows[row],column))delete edit[column];else edit[column]=value;const edits={...p.edits};if(Object.keys(edit).length)edits[row]=edit;else delete edits[row];return {...p,edits}})}
 const typed=(value:string,original:unknown)=>typeof original==="number"?paramValue(value)??value:value;
 async function save(){if(!page)return;setBusy(true);onError("");const key=(i:number)=>Object.fromEntries(keys.map(k=>[k,at(page.rows[i],k)]));
  // Deletes run first, so that a freed key can be used again by an added row.
  const changes=[...pending.deleted.map(i=>({op:"delete",key:key(i)})),...Object.entries(pending.edits).filter(([i])=>!pending.deleted.includes(+i)).map(([i,values])=>({op:"update",key:key(+i),values,original:Object.fromEntries(Object.keys(values).map(c=>[c,at(page.rows[+i],c)]))})),...pending.added.map(values=>({op:"insert",values}))];
  try{await call("/api/edit",{table:table.name,changes});await load()}catch(e){onError(text(e));setBusy(false)}}
 async function exportAll(kind:"csv"|"xlsx"){setBusy(true);onError("");try{const all=await loadAll(call,{table:table.name,filters,sort});if(kind==="csv")download(fileName(table.name)+".csv",BOM+toCSV(all.columns,all.rows),CSV);else download(fileName(table.name)+".xlsx",workbook([{name:table.name,rows:[all.columns,...all.rows]}]),XLSX);if(all.truncated)onError(`只导出了前 ${all.rows.length} 行`)}catch(e){onError(text(e))}finally{setBusy(false)}}
 const input=(original:unknown)=><span className="cell-edit"><input autoFocus aria-label="编辑单元格" value={cell!.text} onChange={e=>setCell({...cell!,text:e.target.value})} onKeyDown={e=>{if(e.key==="Enter")commitCell(typed(cell!.text,original));if(e.key==="Escape")setCell(null)}} onBlur={()=>commitCell(original===null&&cell!.text===""?null:typed(cell!.text,original))}/><button title="设为 NULL" onMouseDown={e=>{e.preventDefault();commitCell(null)}}>NULL</button></span>;
 return <section className="panel"><div className="panel-heading"><h2>{table.name}</h2><div className="tools">
   {editable&&<button className="btn secondary" onClick={()=>setPending({...pending,added:[...pending.added,{}]})}><Plus size={14}/>新增行</button>}
   {count>0&&<><button className="btn secondary" disabled={busy} onClick={()=>{setPending(NOTHING);setCell(null)}}><Undo2 size={14}/>放弃</button><button className="btn danger" disabled={busy} onClick={save}><Save size={14}/>保存 {count} 行修改</button></>}
   <button className="btn secondary" disabled={busy} onClick={()=>exportAll("csv")}><Download size={14}/> CSV</button><button className="btn secondary" disabled={busy} onClick={()=>exportAll("xlsx")}><Download size={14}/> Excel</button></div></div>
  <form className="filters" onSubmit={e=>{e.preventDefault();guarded(()=>{setFilters([...filters,draft]);setOffset(0);setDraft({...draft,value:""})})}}><FilterIcon size={14}/>
   <select aria-label="筛选字段" value={draft.column} onChange={e=>setDraft({...draft,column:e.target.value})}>{table.columns.map(c=><option key={c.name}>{c.name}</option>)}</select>
   <select aria-label="筛选条件" value={draft.op} onChange={e=>setDraft({...draft,op:e.target.value})}>{OPS.map(([v,l])=><option key={v} value={v}>{l}</option>)}</select>
   {!draft.op.includes("null")&&<input aria-label="筛选值" value={draft.value} onChange={e=>setDraft({...draft,value:e.target.value})}/>}<button className="btn secondary">添加筛选</button>
   {filters.map((f,i)=><button type="button" className="chip" key={i} onClick={()=>guarded(()=>{setFilters(filters.filter((_,k)=>k!==i));setOffset(0)})}>{f.column} {OPS.find(o=>o[0]===f.op)![1]} {f.op.includes("null")?"":f.value} ×</button>)}</form>
  {page?<div className="result-scroll tall"><table className="grid"><thead><tr>{editable&&<th/>}{page.columns.map(c=><th key={c}><button onClick={()=>guarded(()=>{setSort(sort?.column!==c?{column:c,desc:false}:sort.desc?undefined:{column:c,desc:true});setOffset(0)})}>{keys.includes(c)&&<KeyRound size={11}/>}{c}{sort?.column===c&&(sort.desc?<ArrowDown size={12}/>:<ArrowUp size={12}/>)}</button></th>)}</tr></thead><tbody>
   {pending.added.map((values,i)=><tr key={"new"+i} className="added"><td><button className="icon" title="移除新行" onClick={()=>{setCell(null);setPending({...pending,added:pending.added.filter((_,k)=>k!==i)})}}><Trash2 size={13}/></button></td>{page.columns.map(c=><td key={c} onDoubleClick={()=>setCell({row:-i-1,column:c,text:String(values[c]??"")})}>{cell?.row===-i-1&&cell.column===c?input(values[c]):c in values?values[c]===null?<i>NULL</i>:String(values[c]):<i>默认</i>}</td>)}</tr>)}
   {page.rows.map((r,i)=><tr key={i} className={pending.deleted.includes(i)?"removed":""}>{editable&&<td><button className="icon" title={pending.deleted.includes(i)?"恢复":"删除行"} onClick={()=>setPending({...pending,deleted:pending.deleted.includes(i)?pending.deleted.filter(k=>k!==i):[...pending.deleted,i]})}>{pending.deleted.includes(i)?<Undo2 size={13}/>:<Trash2 size={13}/>}</button></td>}{page.columns.map((c,j)=>{const changed=pending.edits[i]&&c in pending.edits[i];const v=changed?pending.edits[i][c]:r[j];return <td key={c} className={changed?"changed":""} onDoubleClick={()=>{if(!editable||pending.deleted.includes(i))return;if(isBlob(r[j])){onError("二进制数据不能在表格中编辑");return}setCell({row:i,column:c,text:v===null?"":String(v)})}}>{cell?.row===i&&cell.column===c?input(r[j]):v===null?<i>NULL</i>:String(v)}</td>})}</tr>)}</tbody></table></div>:<div className="empty">读取中...</div>}
  <div className="panel-footer row"><span>{page&&(page.rows.length?`第 ${offset+1}–${offset+page.rows.length} 行`:"没有数据")}{page?.total!=null&&` · 共 ${page.total} 行`}{editable?" · 双击单元格编辑":writable?" · 没有主键，不能编辑":""}</span><button className="btn secondary" disabled={busy||!offset} onClick={()=>guarded(()=>setOffset(Math.max(0,offset-PAGE)))}>上一页</button><button className="btn secondary" disabled={busy||!page?.truncated} onClick={()=>guarded(()=>setOffset(offset+PAGE))}>下一页</button></div></section>;
}

function Import({call,table,details,schema,writable,onError}:{call:Call;table:DbTable;details:Details|null;schema:Schema;writable:boolean;onError:(message:string)=>void}){
 const [data,setData]=useState<{title:string;columns:string[];rows:unknown[][]}|null>(null);const [count,setCount]=useState(100);const [seed,setSeed]=useState(1);const [busy,setBusy]=useState(false);const [done,setDone]=useState("");
 async function work(job:()=>Promise<void>){setBusy(true);onError("");setDone("");try{await job()}catch(e){onError(text(e))}finally{setBusy(false)}}
 const pick=(file:File)=>work(async()=>{const rows=parseCsv(new TextDecoder("utf-8",{fatal:true}).decode(await file.arrayBuffer()));if(rows.length<2)throw new Error("CSV 需要表头和至少一行数据");
  const match=rows[0].map(h=>table.columns.find(c=>c.name.toLowerCase()===(h??"").trim().toLowerCase())?.name);const used=match.flatMap((m,i)=>m?[i]:[]);const names=used.map(i=>match[i]!);if(!used.length)throw new Error("CSV 表头与表的字段没有一个相同");if(new Set(names).size<names.length)throw new Error("CSV 表头有重复的字段");
  const ignored=rows[0].filter((_,i)=>!match[i]);setData({title:`${file.name}${ignored.length?` · 忽略了 ${ignored.length} 列：${ignored.join(", ")}`:""}`,columns:names,rows:rows.slice(1).map(r=>used.map(i=>r[i]))})});
 const generate=()=>work(async()=>{
  const parents:Record<string,unknown[]>={};const groups=new Map<unknown,number>();table.foreign_keys.forEach(k=>groups.set(k.group,(groups.get(k.group)??0)+1));if([...groups].some(([g,n])=>g!==undefined&&n>1))throw new Error("暂不支持为多字段外键生成测试数据");
  for(const k of table.foreign_keys){const parent=schema.tables.find(t=>t.name.toLowerCase()===k.to_table.toLowerCase());if(!parent)continue;const page=await call<BrowsePage>("/api/browse",{table:parent.name,limit:1000});const at=page.columns.indexOf(k.to);parents[k.from]=page.rows.map(r=>r[at]).filter(v=>v!==null);if(!parents[k.from].length&&table.columns.find(c=>c.name===k.from)?.not_null)throw new Error(`请先为父表 ${parent.name} 准备数据`)}
  // Numbers continue after the largest existing integer key.
  let start=1;const id=table.columns.find(c=>c.primary_key&&/int/i.test(c.data_type));if(id){const page=await call<BrowsePage>("/api/browse",{table:table.name,sort:{column:id.name,desc:true},limit:1});const top=Number(page.rows[0]?.[page.columns.indexOf(id.name)]??0);if(!Number.isSafeInteger(top+count))throw new Error("现有主键太大，无法继续编号");start=Math.max(0,top)+1}
  const columns=table.columns;setData({title:`${count} 行测试数据`,columns:columns.map(c=>c.name),rows:dummyRows(columns,count,{seed,start,parents,unique:details?.indexes.filter(x=>x.unique&&x.columns.length===1).map(x=>x.columns[0])})})});
 const insert=()=>work(async()=>{const {columns,rows}=data!;const r=await call<{applied:number}>("/api/edit",{table:table.name,changes:rows.map(row=>({op:"insert",values:Object.fromEntries(columns.map((c,i)=>[c,row[i]]))}))});setData(null);setDone(`已写入 ${r.applied} 行`)});
 return <><div className="two-col"><section className="panel"><div className="panel-heading"><h2>导入 CSV</h2></div><div className="form"><p>UTF-8 编码，第一行是表头，按字段名匹配。未加引号的空值按 NULL 导入。</p><label className="btn secondary"><Upload size={14}/>选择文件<input type="file" aria-label="选择 CSV 文件" accept=".csv,.tsv,text/csv" hidden onChange={e=>{const f=e.target.files?.[0];e.target.value="";if(f)pick(f)}}/></label></div></section>
  <section className="panel"><div className="panel-heading"><h2>生成测试数据</h2></div><form className="form" onSubmit={e=>{e.preventDefault();generate()}}><p>按字段类型和名称生成，外键取自父表的前 1000 行。相同种子得到相同数据。</p><div className="row"><label>行数 <input type="number" min={1} max={WRITE_LIMIT} required value={count} onChange={e=>setCount(+e.target.value)}/></label><label>种子 <input type="number" min={0} required value={seed} onChange={e=>setSeed(+e.target.value)}/></label><button className="btn secondary" disabled={busy}><FlaskConical size={14}/>生成</button></div></form></section></div>
  {done&&<div className="time-banner ok">{done}</div>}
  {data&&<section className="panel"><div className="panel-heading"><h2>{data.title}</h2><div className="tools"><button className="btn secondary" onClick={()=>download(fileName(table.name)+"_insert.sql",insertSql(table,data.columns,data.rows))}><Download size={14}/>INSERT 脚本</button>{writable&&<button className="btn danger" disabled={busy||data.rows.length>WRITE_LIMIT} onClick={insert}>写入 {data.rows.length} 行</button>}</div></div>
   <div className="result-scroll"><table><thead><tr>{data.columns.map(c=><th key={c}>{c}</th>)}</tr></thead><tbody>{data.rows.slice(0,20).map((r,i)=><tr key={i}>{r.map((v,j)=><td key={j}>{v===null?<i>NULL</i>:String(v)}</td>)}</tr>)}</tbody></table></div><div className="panel-footer">共 {data.rows.length} 行，预览前 20 行。{data.rows.length>WRITE_LIMIT?`一次最多写入 ${WRITE_LIMIT} 行，请拆分文件。`:writable?"全部成功才会保存。":"当前连接只读，可以下载脚本后自行执行。"}</div></section>}</>;
}
