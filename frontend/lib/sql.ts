// Pure SQL helpers: no DOM and no network, so that they can be unit tested with `node --test`.
import type {Column,DbTable,QueryResult} from "./types";

export type Token={kind:"space"|"comment"|"string"|"ident"|"param"|"number"|"word"|"op";text:string;start:number};
const PATTERN=/(?<space>\s+)|(?<comment>--[^\n]*|\/\*[\s\S]*?(?:\*\/|$))|(?<string>'(?:[^']|'')*(?:'|$))|(?<ident>"(?:[^"]|"")*(?:"|$)|`(?:[^`]|``)*(?:`|$))|(?<cast>::)|(?<param>:[\p{L}_][\p{L}\p{N}_]*)|(?<number>\d[\w.]*|\.\d+)|(?<word>[\p{L}_][\p{L}\p{N}_$]*)|(?<op><=|>=|<>|!=|==|\|\||->>|->|[\s\S])/gu;
export function tokenize(sql:string):Token[]{
 return [...sql.matchAll(PATTERN)].map(m=>{const kind=Object.keys(m.groups!).find(k=>m.groups![k]!==undefined)!;return {kind:(kind==="cast"?"op":kind) as Token["kind"],text:m[0],start:m.index}});
}
const blank=(t:Token)=>t.kind==="space"||t.kind==="comment";

export type Statement={text:string;start:number;end:number};
/** Splits at `;` and at lines that hold only `GO` or `/`. Pieces without any code are dropped. */
export function splitStatements(sql:string):Statement[]{
 const out:Statement[]=[];const tokens=tokenize(sql);let start=0,code=false;
 const push=(end:number)=>{if(code)out.push({text:sql.slice(start,end).trim(),start,end});code=false};
 const alone=(t:Token)=>/(^|\n)[ \t]*$/.test(sql.slice(0,t.start))&&/^[ \t\r]*(\n|$)/.test(sql.slice(t.start+t.text.length));
 for(const t of tokens){
  if(t.text===";"||((t.text==="/"||/^go$/i.test(t.text))&&alone(t))){push(t.start);start=t.start+t.text.length}
  else if(!blank(t))code=true;
 }
 push(sql.length);return out;
}
export function statementAt(sql:string,caret:number){const all=splitStatements(sql);return all.find(s=>caret<=s.end)??all.at(-1)}
export function verb(sql:string){return tokenize(sql).find(t=>!blank(t))?.text.toUpperCase()??""}
export const isRead=(sql:string)=>["SELECT","WITH","EXPLAIN"].includes(verb(sql));
export function parameters(sql:string){return [...new Set(tokenize(sql).filter(t=>t.kind==="param").map(t=>t.text.slice(1)))]}
/** Turns typed text into a bind value: NULL, a canonical number, or text. */
export function paramValue(text:string){if(text==="NULL")return null;return text.trim()!==""&&String(Number(text))===text&&Number.isFinite(Number(text))?Number(text):text}

const KEYWORDS="SELECT DISTINCT FROM WHERE AND OR NOT IN IS NULL LIKE BETWEEN EXISTS JOIN LEFT RIGHT FULL INNER OUTER CROSS ON USING GROUP BY ORDER HAVING LIMIT OFFSET UNION ALL INTERSECT EXCEPT AS CASE WHEN THEN ELSE END ASC DESC WITH RECURSIVE INSERT INTO VALUES UPDATE SET DELETE CREATE TABLE VIEW INDEX UNIQUE PRIMARY KEY FOREIGN REFERENCES DEFAULT ALTER DROP ADD COLUMN EXPLAIN RETURNING OVER PARTITION".split(" ");
const KEYWORD=new Set(KEYWORDS);
const FUNCTIONS=["count","sum","avg","min","max","coalesce","nullif","length","lower","upper","substr","replace","trim","round","abs","row_number"];
export const plain=(name:string)=>/^[A-Za-z_][A-Za-z0-9_]*$/.test(name)&&!KEYWORD.has(name.toUpperCase());
export const quoted=(name:string)=>plain(name)?name:`"${name.replaceAll('"','""')}"`;
export const tableRef=(t:Pick<DbTable,"name"|"sql_name">)=>t.sql_name??quoted(t.name);

const CLAUSE=new Set(["SELECT","FROM","WHERE","GROUP","ORDER","HAVING","LIMIT","OFFSET","UNION","INTERSECT","EXCEPT","VALUES","SET","RETURNING","INSERT","UPDATE","DELETE","WITH"]);
const JOIN=new Set(["JOIN","LEFT","RIGHT","FULL","INNER","CROSS"]);
/** Reindents SQL. Only white space and keyword case change. */
export function formatSql(sql:string){
 return splitStatements(sql).map(s=>formatOne(s.text)).join(";\n\n")+(/;\s*$/.test(sql)?";":"");
}
function formatOne(sql:string){
 const tokens=tokenize(sql).filter(t=>t.kind!=="space");let out="",between=false;
 // One frame per open parenthesis; `block` marks a subquery that gets its own lines.
 const frames=[{indent:0,block:true,list:false}];
 const top=()=>frames[frames.length-1];
 const line=(extra=0)=>{out=out.trimEnd();if(out)out+="\n"+"  ".repeat(top().indent+extra)};
 tokens.forEach((t,i)=>{
  const up=t.kind==="word"?t.text.toUpperCase():"";const key=KEYWORD.has(up);const before=tokens[i-1];const prior=before?.kind==="word"?before.text.toUpperCase():"";
  const text=key?up:t.text;const block=top().block;
  if(t.kind==="comment"){if(out&&!/\s$/.test(out))out+=" ";out+=t.text;if(t.text.startsWith("--"))line(1);return}
  if(t.text===")"){const frame=frames.length>1?frames.pop()!:null;if(frame?.block)line();out=frame?.block?out:out.replace(/ +$/,"");out+=")";return}
  if(block&&CLAUSE.has(up)&&!(up==="FROM"&&prior==="DELETE")){
   if(!(prior==="EXPLAIN"))line();top().list=["SELECT","SET","VALUES","WITH"].includes(up);out+=text;return}
  if(block&&JOIN.has(up)&&!JOIN.has(prior)&&prior!=="OUTER"&&tokens[i+1]?.text!=="("){line();out+=text;return}
  if(up==="BETWEEN")between=true;
  if(block&&(up==="AND"||up==="OR")){if(up==="AND"&&between)between=false;else{line(1);out+=text;return}}
  const glued=t.text===","||t.text==="."||t.text==="::"||before?.text==="."||before?.text==="::"||before?.text==="(";
  const call=t.text==="("&&before&&before.start+before.text.length===t.start&&(before.kind==="ident"||(before.kind==="word"&&!KEYWORD.has(prior)));
  const beforeSign=tokens[i-2];
  const unary=(before?.text==="-"||before?.text==="+")&&(!beforeSign||(beforeSign.kind==="op"&&beforeSign.text!==")")||(beforeSign.kind==="word"&&KEYWORD.has(beforeSign.text.toUpperCase())))&&t.text!=="-"&&t.text!=="+";
  if(out&&!/\s$/.test(out)&&!glued&&!call&&!unary)out+=" ";
  out+=text;
  if(t.text==="("){const next=tokens.slice(i+1).find(x=>x.kind!=="comment")?.text.toUpperCase();const sub=next==="SELECT"||next==="WITH";frames.push({indent:top().indent+(sub?1:0),block:sub,list:false})}
  if(t.text===","&&block&&top().list)line(1);
 });
 return out.split("\n").map(l=>l.trimEnd()).join("\n").trim();
}

export type Suggestion={label:string;insert:string;detail:string};
/** Completes the word before the caret: columns after `alias.`, otherwise columns in scope, tables and keywords. */
export function complete(sql:string,caret:number,tables:DbTable[]):{from:number;items:Suggestion[]}{
 const current=splitStatements(sql).find(s=>caret>=s.start&&caret<=s.end);const base=current?.start??0;
 const scope=current?sql.slice(current.start,current.end):"";
 const head=sql.slice(0,caret);
 const at=tokenize(head).at(-1);if(at&&(at.kind==="string"||(at.kind==="comment"&&!/\*\/$/.test(at.text))))return {from:caret,items:[]};
 const word=/[\p{L}_][\p{L}\p{N}_$]*$/u.exec(head)?.[0]??"";const from=caret-word.length;const dot=/("(?:[^"]|"")+"|[\p{L}_][\p{L}\p{N}_$]*)\.$/u.exec(head.slice(base,from))?.[1];
 const bare=(s:string)=>s.startsWith('"')?s.slice(1,-1).replaceAll('""','"'):s;const same=(a:string,b:string)=>a.toLowerCase()===b.toLowerCase();
 // Tables in the statement, with their aliases.
 const used:{alias:string;columns:{name:string;type:string}[];table:string}[]=[];const words=tokenize(scope).filter(t=>!blank(t));
 words.forEach((t,i)=>{
  if(t.kind==="word"&&same(t.text,"with")||(t.text===","&&words[i+2]&&same(words[i+2].text,"as")&&words[i+3]?.text==="(")||(same(t.text,"recursive"))){const name=words[i+1];if(name&&words[i+2]&&same(words[i+2].text,"as"))used.push({alias:bare(name.text),table:"CTE",columns:cteColumns(words,i+3).map(c=>({name:c,type:"CTE"}))})}
  if(!["from","join","update","into",","].some(k=>same(t.text,k)))return;
  let j=i+1;if(!words[j]||(words[j].kind!=="word"&&words[j].kind!=="ident"))return;
  let name=bare(words[j].text);if(words[j+1]?.text==="."&&words[j+2]){name+="."+bare(words[j+2].text);j+=2}
  const table=tables.find(x=>same(x.name,name)||same("public."+x.name,name));const cte=used.find(u=>u.table==="CTE"&&same(u.alias,name));if(!table&&!cte)return;
  if(words[j+1]&&same(words[j+1].text,"as"))j++;
  const next=words[j+1];const alias=next&&(next.kind==="ident"||(next.kind==="word"&&!KEYWORD.has(next.text.toUpperCase())))?bare(next.text):name.split(".").at(-1)!;
  used.push({alias,table:table?.name??name,columns:table?table.columns.map(c=>({name:c.name,type:c.data_type})):cte!.columns});
 });
 const items:Suggestion[]=[];const add=(label:string,insert:string,detail:string)=>{if(label.toLowerCase().startsWith(word.toLowerCase())&&!items.some(x=>x.insert===insert))items.push({label,insert,detail})};
 if(dot){const name=bare(dot);for(const u of used)if(same(u.alias,name)||same(u.table,name))u.columns.forEach(c=>add(c.name,quoted(c.name),c.type));
  for(const t of tables)if(t.name.toLowerCase().startsWith(name.toLowerCase()+"."))add(t.name.slice(name.length+1),quoted(t.name.slice(name.length+1)),"表");
  return {from,items:items.slice(0,50)}}
 for(const u of used)u.columns.forEach(c=>add(c.name,quoted(c.name),`${u.alias} · ${c.type}`));
 for(const u of used)if(u.table==="CTE")add(u.alias,quoted(u.alias),"CTE");
 for(const t of tables)add(t.name,tableRef(t),t.view?"视图":"表");
 if(word){KEYWORDS.forEach(k=>add(k,k,"关键字"));FUNCTIONS.forEach(f=>add(f,f+"(","函数"))}
 return {from,items:items.slice(0,50)};
}
/** Output names of the select list that starts at the parenthesis `words[open]`. */
function cteColumns(words:Token[],open:number){
 if(words[open]?.text!=="(")return [];const names:string[]=[];let depth=0,last:Token|null=null;
 const keep=()=>{if(last&&(last.kind==="word"||last.kind==="ident"))names.push(last.kind==="ident"?last.text.slice(1,-1):last.text)};
 for(let i=open+2;i<words.length;i++){const t=words[i];
  if(t.text==="(")depth++;else if(t.text===")"){if(depth===0){keep();break}depth--}
  else if(depth===0&&t.text===","){keep();last=null;continue}
  else if(depth===0&&/^from$/i.test(t.text)){keep();break}
  last=t}
 return names;
}

export function literal(value:unknown){if(value===null||value===undefined)return "NULL";if(typeof value==="number")return String(value);if(typeof value==="boolean")return value?"TRUE":"FALSE";return `'${String(value).replaceAll("'","''")}'`}
export function insertSql(table:Pick<DbTable,"name"|"sql_name">,columns:string[],rows:unknown[][]){
 return rows.map(r=>`INSERT INTO ${tableRef(table)} (${columns.map(quoted).join(", ")}) VALUES (${r.map(literal).join(", ")});`).join("\n");
}
export function templates(table:DbTable){
 const name=tableRef(table);const cols=table.columns.map(c=>quoted(c.name));const keys=table.columns.filter(c=>c.primary_key);const where=(keys.length?keys:table.columns.slice(0,1)).map(c=>`${quoted(c.name)} = :${bind(c.name)}`).join("\n  AND ");
 const rest=table.columns.filter(c=>!c.primary_key);
 return {
  SELECT:`SELECT\n  ${cols.join(",\n  ")}\nFROM ${name}\nWHERE ${where};`,
  INSERT:`INSERT INTO ${name} (\n  ${cols.join(",\n  ")}\n) VALUES (\n  ${table.columns.map(c=>":"+bind(c.name)).join(",\n  ")}\n);`,
  UPDATE:`UPDATE ${name}\nSET\n  ${(rest.length?rest:table.columns).map(c=>`${quoted(c.name)} = :${bind(c.name)}`).join(",\n  ")}\nWHERE ${where};`,
  DELETE:`DELETE FROM ${name}\nWHERE ${where};`,
 };
}
const bind=(name:string)=>name.replace(/[^\p{L}\p{N}_]/gu,"_").replace(/^(?=\p{N})/u,"_");

export type Dialect="sqlite"|"postgres"|"mysql";
/** Maps common types between databases; unknown types stay as they are. */
export function mapType(type:string,to:Dialect,key:boolean){
 const [,base,args]=/^\s*([^(]*?)\s*(\([^)]*\))?\s*$/.exec(type)??[null,type,""];const t=base.toLowerCase();const pick=(sqlite:string,postgres:string,mysql:string)=>({sqlite,postgres,mysql})[to];
 if(/^(tinyint|smallint|int2)$/.test(t))return pick("INTEGER","smallint","SMALLINT");
 if(/^(int|int4|mediumint)$/.test(t)||(t==="integer"&&to==="mysql"&&!key))return pick("INTEGER","integer","INT");
 if(/^(integer|bigint|int8)$/.test(t))return pick("INTEGER","bigint","BIGINT");
 if(/^(real|double|double precision|float|float8|float4)$/.test(t))return pick("REAL","double precision","DOUBLE");
 if(/^(numeric|decimal)$/.test(t))return pick("NUMERIC","numeric","DECIMAL")+(args??"");
 if(/^(varchar|character varying|nvarchar)$/.test(t))return to==="sqlite"?"TEXT":args?pick("","varchar","VARCHAR")+args:pick("","text",key?"VARCHAR(255)":"TEXT");
 if(/^(text|clob|longtext)$/.test(t)||t==="")return pick("TEXT","text",key?"VARCHAR(255)":"TEXT");
 if(/^(blob|bytea|longblob)$/.test(t))return pick("BLOB","bytea","LONGBLOB");
 if(/^bool(ean)?$/.test(t))return pick("INTEGER","boolean","BOOLEAN");
 if(/^jsonb?$/.test(t))return pick("TEXT","jsonb","JSON");
 if(/^(datetime|timestamp|timestamptz|timestamp with(out)? time zone)$/.test(t))return pick("TEXT",/tz$|with time/.test(t)?"timestamptz":"timestamp","DATETIME");
 return type;
}
/** CREATE TABLE statements for the whole model. Foreign keys come last, so that table order does not matter. */
export function createDdl(all:DbTable[],dialect:Dialect){
 const tables=all.filter(t=>!t.view);const q=(s:string)=>dialect==="mysql"?`\`${s.replaceAll("`","``")}\``:`"${s.replaceAll('"','""')}"`;
 const name=(s:string)=>{const at=dialect==="postgres"&&tables.some(t=>t.name===s&&t.sql_name)?s.indexOf("."):-1;return at<0?q(s):`${q(s.slice(0,at))}.${q(s.slice(at+1))}`};
 const linked=(t:string,c:string)=>tables.some(x=>x.foreign_keys.some(k=>(x.name===t&&k.from===c)||(k.to_table===t&&k.to===c)));
 const keys=(t:DbTable)=>{const groups=new Map<string,DbTable["foreign_keys"]>();t.foreign_keys.forEach((k,i)=>{const id=`${k.group??"i"+i}`;groups.set(id,[...(groups.get(id)??[]),k])});return [...groups.values()].map(g=>`FOREIGN KEY (${g.map(k=>q(k.from)).join(", ")}) REFERENCES ${name(g[0].to_table)} (${g.map(k=>q(k.to)).join(", ")})`)};
 const create=tables.map(t=>{const pk=t.columns.filter(c=>c.primary_key);
  const lines=t.columns.map(c=>`${q(c.name)} ${mapType(c.data_type,dialect,c.primary_key||linked(t.name,c.name))}${c.not_null||c.primary_key?" NOT NULL":""}`);
  if(pk.length)lines.push(`PRIMARY KEY (${pk.map(c=>q(c.name)).join(", ")})`);
  if(dialect==="sqlite")lines.push(...keys(t));
  return `CREATE TABLE ${name(t.name)} (\n  ${lines.join(",\n  ")}\n);`});
 const alter=dialect==="sqlite"?[]:tables.flatMap(t=>keys(t).map(k=>`ALTER TABLE ${name(t.name)} ADD ${k};`));
 return [...create,...alter].join("\n\n");
}

export const toCSV=(columns:string[],rows:unknown[][])=>[columns,...rows].map(r=>r.map(v=>v===null||v===undefined?"":`"${String(v).replaceAll('"','""')}"`).join(",")).join("\r\n");
/** Parses CSV or TSV. An unquoted empty field is null, a quoted one is empty text. */
export function parseCsv(text:string):(string|null)[][]{
 const src=text.replace(/^\ufeff/,"");const first=src.split(/\r?\n/,1)[0];const sep=first.includes("\t")&&!first.includes(",")?"\t":",";
 const rows:(string|null)[][]=[];let row:(string|null)[]=[],field="",wasQuoted=false,inside=false;
 const cell=()=>{row.push(field===""&&!wasQuoted?null:field);field="";wasQuoted=false};const end=()=>{cell();if(row.length>1||row[0]!==null)rows.push(row);row=[]};
 for(let i=0;i<src.length;i++){const c=src[i];
  if(inside){if(c==='"'){if(src[i+1]==='"'){field+='"';i++}else inside=false}else field+=c}
  else if(c==='"'&&field===""&&!wasQuoted){inside=true;wasQuoted=true}
  else if(c===sep)cell();
  else if(c==="\n"){end()}
  else if(c==="\r"&&src[i+1]==="\n"){}
  else field+=c}
 if(inside)throw new Error("CSV 中有未闭合的引号");
 if(field!==""||wasQuoted||row.length)end();
 const bad=rows.findIndex(r=>r.length!==rows[0].length);if(bad>0)throw new Error(`CSV 第 ${bad+1} 条记录有 ${rows[bad].length} 列，表头有 ${rows[0].length} 列`);
 return rows;
}

/** Compares two results as multisets of rows, so that row order does not matter. */
export function diffResults(a:QueryResult,b:QueryResult){
 const columns=JSON.stringify(a.columns)===JSON.stringify(b.columns);const count=new Map<string,number>();
 for(const r of a.rows){const k=JSON.stringify(r);count.set(k,(count.get(k)??0)+1)}
 const added=b.rows.filter(r=>{const k=JSON.stringify(r),n=count.get(k)??0;if(n)count.set(k,n-1);return !n});
 const removed=a.rows.filter(r=>{const k=JSON.stringify(r),n=count.get(k)??0;if(n)count.set(k,n-1);return n>0});
 return {columns,added,removed,same:b.rows.length-added.length};
}

/** Creates plausible test rows. The same seed gives the same rows. `parents` holds usable values per foreign key column. */
export function dummyRows(columns:Column[],count:number,options:{seed?:number;start?:number;parents?:Record<string,unknown[]>;unique?:string[]}={}){
 let state=(options.seed??1)>>>0;const random=()=>{state=(state+0x6d2b79f5)>>>0;let t=state;t=Math.imul(t^(t>>>15),t|1);t^=t+Math.imul(t^(t>>>7),t|61);return ((t^(t>>>14))>>>0)/4294967296};
 const pick=<T,>(list:T[])=>list[Math.floor(random()*list.length)];const start=options.start??1;const pad=(n:number)=>String(n).padStart(2,"0");
 const first=["Ada","Grace","Alan","Linus","Edsger","Barbara","Ken","Margaret"],last=["Chen","Sato","Garcia","Kim","Novak","Silva","Weber","Okafor"],nouns=["Alpha","Beta","Orion","Atlas","Nova","Delta","Vega","Lumen"];
 return Array.from({length:count},(_,i)=>columns.map(c=>{
  const n=start+i,type=c.data_type.toLowerCase(),name=c.name.toLowerCase(),unique=c.primary_key||options.unique?.includes(c.name);const parents=options.parents?.[c.name];
  if(parents)return unique?parents[i]??null:parents.length?pick(parents):null;
  if(!c.not_null&&!unique&&random()<.1)return null;
  if(/bool/.test(type))return random()<.5;
  if(/int/.test(type)&&!/interval/.test(type))return unique?n:/^(is|has)_/.test(name)?Math.floor(random()*2):Math.floor(random()*1000);
  if(/real|double|float|numeric|decimal/.test(type))return unique?n:Math.round(random()*10000)/100;
  const day=`${2020+Math.floor(random()*6)}-${pad(1+Math.floor(random()*12))}-${pad(1+Math.floor(random()*28))}`,time=`${pad(Math.floor(random()*24))}:${pad(Math.floor(random()*60))}:${pad(Math.floor(random()*60))}`;
  if(/timestamp|datetime/.test(type)||/_at$/.test(name))return `${day} ${time}`;
  if(/date/.test(type)||/(^|_)date$/.test(name))return day;
  if(/^time/.test(type))return time;
  if(/json/.test(type))return `{"n": ${n}}`;
  if(/uuid/.test(type))return "00000000-0000-4000-8000-000000000000".replace(/0/g,(z,at)=>at>23?z:Math.floor(random()*16).toString(16)).slice(0,24)+n.toString(16).padStart(12,"0");
  if(/blob|bytea/.test(type))return null;
  let text=/mail/.test(name)?`user${n}@example.com`:/phone|tel/.test(name)?`555-${String(n).padStart(4,"0")}`:/name/.test(name)?`${pick(first)} ${pick(last)}`:/status|state/.test(name)?pick(["todo","in_progress","done"]):`${pick(nouns)} ${n}`;
  if(unique&&!text.includes(String(n)))text+=` ${n}`;
  const size=Number(/\((\d+)\)/.exec(type)?.[1]??Infinity);return text.length<=size?text:unique?String(n).slice(-size):text.slice(0,size);
 }));
}

export type QuerySpec={tables:{table:DbTable;alias:string;join?:"JOIN"|"LEFT JOIN";on?:string}[];columns:{alias:string;name:string;aggregate?:string}[];conditions:{alias:string;name:string;op:string;value:string}[];order?:{alias:string;name:string;desc:boolean};limit?:number;distinct?:boolean};
/** Builds the SQL of the visual query designer. */
export function buildQuery(spec:QuerySpec){
 if(!spec.tables.length)return "";const ref=(c:{alias:string;name:string})=>`${quoted(c.alias)}.${quoted(c.name)}`;const grouped=spec.columns.some(c=>c.aggregate);
 const lines=[`SELECT${spec.distinct?" DISTINCT":""}`,"  "+(spec.columns.length?spec.columns.map(c=>c.aggregate?`${c.aggregate}(${ref(c)}) AS ${quoted(`${c.aggregate}_${c.name}`)}`:ref(c)).join(",\n  "):"*")];
 spec.tables.forEach((t,i)=>lines.push(i?`${t.join??"JOIN"} ${tableRef(t.table)} AS ${quoted(t.alias)} ON ${t.on}`:`FROM ${tableRef(t.table)} AS ${quoted(t.alias)}`));
 if(spec.conditions.length)lines.push("WHERE "+spec.conditions.map(c=>`${ref(c)} ${c.op}${/NULL$/.test(c.op)?"":" "+(c.value.startsWith(":")&&plain(c.value.slice(1))?c.value:literal(paramValue(c.value)))}`).join("\n  AND "));
 const plainColumns=spec.columns.filter(c=>!c.aggregate);if(grouped&&plainColumns.length)lines.push("GROUP BY "+plainColumns.map(ref).join(", "));
 if(spec.order)lines.push(`ORDER BY ${ref(spec.order)}${spec.order.desc?" DESC":""}`);
 if(spec.limit)lines.push(`LIMIT ${spec.limit}`);
 return lines.join("\n")+";";
}
/** Join conditions between a new table and the tables already in the query, from their foreign keys. */
export function joinOn(tables:QuerySpec["tables"],table:DbTable,alias:string){
 const same=(a:string,b:string)=>a.toLowerCase()===b.toLowerCase();
 for(const t of tables)for(const [child,parent,c,p] of [[table,t.table,alias,t.alias],[t.table,table,t.alias,alias]] as const){
  const key=child.foreign_keys.find(k=>same(k.to_table,parent.name));if(!key)continue;
  const parts=key.group===undefined?[key]:child.foreign_keys.filter(k=>k.group===key.group);
  return parts.map(k=>`${quoted(c)}.${quoted(k.from)} = ${quoted(p)}.${quoted(k.to)}`).join(" AND ");
 }
 return null;
}
/** Replaces `:name` parameters by literals. Used for write scripts, whose endpoint takes no parameters. */
export function inlineParameters(sql:string,values:Record<string,unknown>){return tokenize(sql).map(t=>t.kind==="param"?literal(values[t.text.slice(1)]):t.text).join("")}
