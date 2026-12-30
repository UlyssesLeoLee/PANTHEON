// Minimal .xlsx and .zip writer (stored, not compressed), so that exports need no dependency.
const TABLE=Uint32Array.from({length:256},(_,n)=>{for(let k=0;k<8;k++)n=n&1?0xedb88320^(n>>>1):n>>>1;return n>>>0});
function crc32(data:Uint8Array){let c=0xffffffff;for(const b of data)c=TABLE[(c^b)&255]^(c>>>8);return (c^0xffffffff)>>>0}

export function zip(files:{name:string;text:string}[]):Uint8Array<ArrayBuffer>{
 const encoder=new TextEncoder();const parts:Uint8Array[]=[],central:Uint8Array[]=[];let offset=0;
 for(const f of files){const name=encoder.encode(f.name),data=encoder.encode(f.text),crc=crc32(data);
  // Bit 11 marks UTF-8 names; the date is 1980-01-01, the zero of the format.
  const common=(v:DataView,at:number)=>{v.setUint16(at,20,true);v.setUint16(at+2,0x800,true);v.setUint16(at+8,0x21,true);v.setUint32(at+10,crc,true);v.setUint32(at+14,data.length,true);v.setUint32(at+18,data.length,true);v.setUint16(at+22,name.length,true)};
  const local=new DataView(new ArrayBuffer(30));local.setUint32(0,0x04034b50,true);common(local,4);
  const entry=new DataView(new ArrayBuffer(46));entry.setUint32(0,0x02014b50,true);entry.setUint16(4,20,true);common(entry,6);entry.setUint32(42,offset,true);
  parts.push(new Uint8Array(local.buffer),name,data);central.push(new Uint8Array(entry.buffer),name);offset+=30+name.length+data.length}
 const size=central.reduce((n,p)=>n+p.length,0);const end=new DataView(new ArrayBuffer(22));end.setUint32(0,0x06054b50,true);end.setUint16(8,files.length,true);end.setUint16(10,files.length,true);end.setUint32(12,size,true);end.setUint32(16,offset,true);
 const out=new Uint8Array(offset+size+22);let at=0;for(const p of [...parts,...central,new Uint8Array(end.buffer)]){out.set(p,at);at+=p.length}
 return out;
}

/** File and sheet names must be unique without regard to case. */
export function uniqueNames(names:string[],clean:(name:string)=>string,max=200){
 const used=new Set<string>();return names.map(n=>{const base=clean(n).slice(0,max)||"_";let name=base;for(let i=2;used.has(name.toLowerCase());i++)name=base.slice(0,max-String(i).length-1)+"_"+i;used.add(name.toLowerCase());return name});
}
const xml=(s:string)=>s.replace(/[\u0000-\u0008\u000b\u000c\u000e-\u001f\ufffe\uffff]/g,"").replaceAll("&","&amp;").replaceAll("<","&lt;").replaceAll(">","&gt;").replaceAll('"',"&quot;");
function column(n:number){let s="";for(n++;n>0;n=Math.floor((n-1)/26))s=String.fromCharCode(65+(n-1)%26)+s;return s}
const MAX_TEXT=32767;

export type Sheet={name:string;rows:unknown[][]};
/** The first row of each sheet is its header. Text is stored as text, so it never becomes a formula. */
export function workbook(sheets:Sheet[]){
 const names=uniqueNames(sheets.map(s=>s.name),n=>n.replace(/[\[\]:*?/\\]/g,"_").replace(/^'+|'+$/g,""),31);
 const head='<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n';const main="http://schemas.openxmlformats.org/spreadsheetml/2006/main",rel="http://schemas.openxmlformats.org/officeDocument/2006/relationships",pack="http://schemas.openxmlformats.org/package/2006";
 const cell=(v:unknown,r:number,c:number)=>{if(v===null||v===undefined)return "";const at=`r="${column(c)}${r+1}"${r?"":' s="1"'}`;return typeof v==="number"&&Number.isFinite(v)?`<c ${at}><v>${v}</v></c>`:`<c ${at} t="inlineStr"><is><t xml:space="preserve">${xml(String(v).slice(0,MAX_TEXT))}</t></is></c>`};
 const width=(s:Sheet,c:number)=>Math.min(60,Math.max(8,...s.rows.slice(0,200).map(r=>[...String(r[c]??"")].reduce((n,x)=>n+(x>"\u2e7f"?2:1),2))));
 const sheet=(s:Sheet)=>{const columns=Math.max(1,...s.rows.slice(0,200).map(r=>r.length));return `${head}<worksheet xmlns="${main}"><sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/></sheetView></sheetViews><cols>${Array.from({length:columns},(_,c)=>`<col min="${c+1}" max="${c+1}" width="${width(s,c)}" customWidth="1"/>`).join("")}</cols><sheetData>${s.rows.map((r,i)=>`<row r="${i+1}">${r.map((v,c)=>cell(v,i,c)).join("")}</row>`).join("")}</sheetData></worksheet>`};
 return zip([
  {name:"[Content_Types].xml",text:`${head}<Types xmlns="${pack}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>${names.map((_,i)=>`<Override PartName="/xl/worksheets/sheet${i+1}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>`).join("")}</Types>`},
  {name:"_rels/.rels",text:`${head}<Relationships xmlns="${pack}/relationships"><Relationship Id="rId1" Type="${rel}/officeDocument" Target="xl/workbook.xml"/></Relationships>`},
  {name:"xl/workbook.xml",text:`${head}<workbook xmlns="${main}" xmlns:r="${rel}"><sheets>${names.map((n,i)=>`<sheet name="${xml(n)}" sheetId="${i+1}" r:id="rId${i+1}"/>`).join("")}</sheets></workbook>`},
  {name:"xl/_rels/workbook.xml.rels",text:`${head}<Relationships xmlns="${pack}/relationships">${names.map((_,i)=>`<Relationship Id="rId${i+1}" Type="${rel}/worksheet" Target="worksheets/sheet${i+1}.xml"/>`).join("")}<Relationship Id="rId${names.length+1}" Type="${rel}/styles" Target="styles.xml"/></Relationships>`},
  {name:"xl/styles.xml",text:`${head}<styleSheet xmlns="${main}"><fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><name val="Calibri"/></font></fonts><fills count="3"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill><fill><patternFill patternType="solid"><fgColor rgb="FFE8E7FB"/><bgColor indexed="64"/></patternFill></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="0" fontId="1" fillId="2" borderId="0" xfId="0" applyFont="1" applyFill="1"/></cellXfs></styleSheet>`},
  ...sheets.map((s,i)=>({name:`xl/worksheets/sheet${i+1}.xml`,text:sheet(s)})),
 ]);
}
