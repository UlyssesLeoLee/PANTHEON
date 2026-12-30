import {test} from "node:test";
import assert from "node:assert/strict";
import {buildQuery,complete,createDdl,diffResults,dummyRows,formatSql,inlineParameters,insertSql,joinOn,mapType,paramValue,parameters,parseCsv,splitStatements,statementAt,templates,toCSV,tokenize} from "../../frontend/lib/sql.ts";

const col=(name:string,data_type="TEXT",primary_key=false,not_null=false)=>({name,data_type,primary_key,not_null});
const users={name:"users",columns:[col("id","INTEGER",true),col("name"),col("order")],foreign_keys:[]};
const tasks={name:"tasks",columns:[col("id","INTEGER",true),col("user_id","INTEGER")],foreign_keys:[{from:"user_id",to_table:"users",to:"id",group:0}]};
const code=(s:string)=>tokenize(s).filter(t=>t.kind!=="space").map(t=>t.kind==="word"?t.text.toUpperCase():t.text).join(" ");

test("statements split outside quotes and comments",()=>{
 const sql="SELECT ';' -- a;b\n; /* ; */ SELECT 2;\nGO\nSELECT 3\n/\n;; -- end";
 assert.deepEqual(splitStatements(sql).map(s=>s.text),["SELECT ';' -- a;b","/* ; */ SELECT 2","SELECT 3"]);
 assert.equal(statementAt("SELECT 1; SELECT 2",12)?.text,"SELECT 2");
 assert.equal(statementAt("SELECT 1; ",10)?.text,"SELECT 1");
 assert.deepEqual(splitStatements("SELECT a / b, go FROM t").length,1);
});
test("parameters ignore casts and strings",()=>{
 assert.deepEqual(parameters("SELECT ':x', a::int, :id, :名字, :id -- :no"),["id","名字"]);
 assert.deepEqual(["1","007","1e999","NULL",""," ","-2.5"].map(paramValue),[1,"007","1e999",null,""," ",-2.5]);
});
test("formatting keeps every token and is stable",()=>{
 assert.equal(formatSql("select a,count(*) from t left join u on t.id=u.id where a between 1 and 2 and b in(select x from y) order by a;"),
  "SELECT a,\n  count(*)\nFROM t\nLEFT JOIN u ON t.id = u.id\nWHERE a BETWEEN 1 AND 2\n  AND b IN (\n  SELECT x\n  FROM y\n)\nORDER BY a;");
 for(const sql of ["select - -1, a- -b, 'x''y' from \"T a\" -- c\nwhere x=:p::int or y->>'k' is null","with a as (select 1), b as (select 2) select * from a,b","insert into t(a,b) values(1,'2'),(3,'4')","update t set a=1,b=2 where c=3","delete from t where a=1","select case when a then b else c end from t union all select 1","select left(a,2) from t cross join u","select 1; select 2"]){
  const once=formatSql(sql);assert.equal(code(once),code(sql),sql);assert.equal(formatSql(once),once,sql);
 }
});
test("completion knows aliases, CTEs and context",()=>{
 const at=(sql:string)=>{const caret=sql.indexOf("|");return complete(sql.replace("|",""),caret,[users,tasks]).items.map(i=>i.insert)};
 assert.deepEqual(at("SELECT u.| FROM users u"),["id","name",'"order"']);
 assert.deepEqual(at("SELECT u.na| FROM users AS u JOIN tasks t ON 1=1"),["name"]);
 assert.ok(at("SELECT us| FROM tasks")[0]==="user_id"&&at("SELECT us| FROM tasks").includes("users"));
 assert.deepEqual(at("WITH c AS (SELECT id, count(*) AS n FROM users) SELECT c.| FROM c"),["id","n"]);
 assert.deepEqual(at("SELECT 'us|"),[]);
 assert.deepEqual(at("SELECT 1 -- us|"),[]);
 assert.ok(at("SEL|").includes("SELECT"));
 assert.deepEqual(complete("SELECT * FROM app.",18,[{...users,name:"app.users",sql_name:'"app"."users"'}]).items.map(i=>i.insert),["users"]);
});
test("generated SQL quotes names and values",()=>{
 assert.equal(insertSql(users,["name","order"],[["O'Hara",null],[true,1]]),"INSERT INTO users (name, \"order\") VALUES ('O''Hara', NULL);\nINSERT INTO users (name, \"order\") VALUES (TRUE, 1);");
 assert.match(templates(users).UPDATE,/SET\n  name = :name,\n  "order" = :order\nWHERE id = :id;/);
});
test("DDL covers three dialects and composite keys",()=>{
 const pair={name:"pair",columns:[col("a","INTEGER",true),col("b","TEXT",true)],foreign_keys:[]};
 const child={name:"child",columns:[col("a","INTEGER"),col("b","TEXT"),col("t","TEXT")],foreign_keys:[{from:"a",to_table:"pair",to:"a",group:1},{from:"b",to_table:"pair",to:"b",group:1}]};
 const view={name:"v",columns:[],foreign_keys:[],view:true};
 const sqlite=createDdl([child,pair,view],"sqlite");assert.match(sqlite,/FOREIGN KEY \("a", "b"\) REFERENCES "pair" \("a", "b"\)/);assert.doesNotMatch(sqlite,/ALTER|"v"/);
 const mysql=createDdl([child,pair],"mysql");assert.match(mysql,/`b` VARCHAR\(255\)/);assert.match(mysql,/`t` TEXT/);assert.match(mysql,/`a` BIGINT/);assert.match(mysql,/ALTER TABLE `child` ADD FOREIGN KEY/);
 assert.match(createDdl([{...pair,name:"app.pair",sql_name:'"app"."pair"'}],"postgres"),/CREATE TABLE "app"\."pair"/);
 assert.equal(mapType("character varying(20)","mysql",false),"VARCHAR(20)");assert.equal(mapType("geometry","postgres",false),"geometry");assert.equal(mapType("numeric(8,2)","mysql",false),"DECIMAL(8,2)");
});
test("MySQL key columns use one integer type",()=>{
 const ddl=createDdl([users,tasks],"mysql");assert.equal(ddl.match(/BIGINT/g)?.length,3);
});
test("CSV survives a round trip",()=>{
 const rows=[["a,b",'q"q',"",null],["line\nbreak","é","=1+1","x"]];
 assert.deepEqual(parseCsv("\ufeff"+toCSV(["1","2","3","4"],rows)),[["1","2","3","4"],...rows]);
 assert.deepEqual(parseCsv("a\tb\n1\t2\n"),[["a","b"],["1","2"]]);
 assert.throws(()=>parseCsv("a,b\n1"),/第 2 条/);assert.throws(()=>parseCsv('a\n"x'),/引号/);
});
test("results compare as multisets",()=>{
 const r=(rows:unknown[][],columns=["a"])=>({columns,rows,truncated:false});
 assert.deepEqual(diffResults(r([[1],[1],[2]]),r([[2],[1],[3]])),{columns:true,added:[[3]],removed:[[1]],same:2});
 assert.equal(diffResults(r([]),r([],["b"])).columns,false);
});
test("test data is repeatable, unique where needed and uses parents",()=>{
 const columns=[col("id","INTEGER",true),col("email","TEXT",false,true),col("owner","INTEGER"),col("code","varchar(3)",false,true),col("created_at","TEXT",false,true)];
 const make=()=>dummyRows(columns,300,{seed:7,start:10,parents:{owner:[4,5]},unique:["email","code"]});
 const rows=make();assert.deepEqual(rows,make());assert.equal(rows[0][0],10);
 assert.equal(new Set(rows.map(r=>r[1])).size,300);assert.equal(new Set(rows.map(r=>r[3])).size,300);
 assert.ok(rows.every(r=>[4,5].includes(r[2] as number)&&String(r[3]).length<=3&&/^\d{4}-\d\d-\d\d \d\d:\d\d:\d\d$/.test(String(r[4]))));
 assert.deepEqual(dummyRows([col("p","INTEGER",true)],3,{parents:{p:[1,2]}}),[[1],[2],[null]]);
});
test("the query designer joins through foreign keys",()=>{
 const base=[{table:users,alias:"u"}];const on=joinOn(base,tasks,"t");assert.equal(on,"t.user_id = u.id");assert.equal(joinOn([{table:tasks,alias:"t"}],users,"u"),on);assert.equal(joinOn(base,users,"u2"),null);
 assert.equal(buildQuery({tables:[...base,{table:tasks,alias:"t",join:"LEFT JOIN",on:on!}],columns:[{alias:"u",name:"order"},{alias:"t",name:"id",aggregate:"count"}],conditions:[{alias:"u",name:"name",op:"=",value:"O'x"},{alias:"t",name:"id",op:"IS NOT NULL",value:""},{alias:"t",name:"id",op:">",value:":min"}],order:{alias:"u",name:"id",desc:true},limit:5}),
  "SELECT\n  u.\"order\",\n  count(t.id) AS count_id\nFROM users AS u\nLEFT JOIN tasks AS t ON t.user_id = u.id\nWHERE u.name = 'O''x'\n  AND t.id IS NOT NULL\n  AND t.id > :min\nGROUP BY u.\"order\"\nORDER BY u.id DESC\nLIMIT 5;");
});
test("inlined parameters stay literals",()=>assert.equal(inlineParameters("UPDATE t SET a=:a, b=':a' WHERE c=:c",{a:"x' OR 1=1 --",c:null}),"UPDATE t SET a='x'' OR 1=1 --', b=':a' WHERE c=NULL"));
