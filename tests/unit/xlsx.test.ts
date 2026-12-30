import {test} from "node:test";
import assert from "node:assert/strict";
import {crc32 as reference} from "node:zlib";
import {uniqueNames,workbook,zip} from "../../frontend/lib/xlsx.ts";

/** Reads a stored zip through its central directory and checks every checksum. */
function unzip(data:Uint8Array){
 const v=new DataView(data.buffer),end=data.length-22;assert.equal(v.getUint32(end,true),0x06054b50);let at=v.getUint32(end+16,true);const files:Record<string,string>={};
 for(let i=0;i<v.getUint16(end+10,true);i++){assert.equal(v.getUint32(at,true),0x02014b50);const size=v.getUint32(at+24,true),n=v.getUint16(at+28,true),local=v.getUint32(at+42,true);
  const name=new TextDecoder().decode(data.subarray(at+46,at+46+n));assert.equal(v.getUint32(local,true),0x04034b50);const body=data.subarray(local+30+n,local+30+n+size);assert.equal(v.getUint32(at+16,true),reference(body));files[name]=new TextDecoder().decode(body);at+=46+n}
 return files;
}
test("zip stores names and checksums",()=>assert.deepEqual(unzip(zip([{name:"表.csv",text:"é"},{name:"b",text:""}])),{"表.csv":"é",b:""}));
test("workbook escapes text and never writes formulas",()=>{
 const files=unzip(workbook([{name:"a/b",rows:[["h"],["=1+1 <&\u0001>"],[1.5],[null]]},{name:"A_B",rows:[["x"]]}]));
 assert.match(files["xl/workbook.xml"],/name="a_b".*name="A_B_2"/);const sheet=files["xl/worksheets/sheet1.xml"];
 assert.match(sheet,/<c r="A2" t="inlineStr"><is><t xml:space="preserve">=1\+1 &lt;&amp;&gt;<\/t>/);assert.match(sheet,/<c r="A3"><v>1.5<\/v>/);assert.doesNotMatch(sheet,/<f>/);
});
test("names stay unique within the limit",()=>assert.deepEqual(uniqueNames(["abcdef","ABCDEG",""],n=>n,5),["abcde","ABC_2","_"]));
