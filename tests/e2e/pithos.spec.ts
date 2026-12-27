import {test,expect,type Page} from "@playwright/test";
const json=(body:unknown,status=200)=>({status,contentType:"application/json",headers:{"Access-Control-Allow-Origin":"*"},body:JSON.stringify(body)});
const store=(extra={})=>({name:"kv",model:"kv",path:"F:\\data\\kv.wal",file_bytes:120,modified_ms:null,damage:null,intact_bytes:120,records:3,puts:3,deletes:0,live_keys:2,live_bytes:80,reclaimable_bytes:40,namespaces:[{name:"app",keys:2,live_bytes:80}],...extra});
const versions=[{offset:80,end:120,op:"put",namespace:"app",key:"user:1",value:{bytes:13,format:"json",preview:'{"n":12345678901234567890}'}},{offset:0,end:40,op:"put",namespace:"app",key:"user:1",value:{bytes:3,format:"text",preview:"old"}}];
async function connect(page:Page,overview:unknown,schemaStatus=200){
 await page.route("**/api/schema",r=>r.fulfill(schemaStatus===200?json({database:"PITHOS · data",tables:[{name:"kv/app",columns:[],foreign_keys:[]}]}):json({error:"kv.wal: damaged"},schemaStatus)));
 await page.route("**/api/pithos/overview",r=>r.fulfill(json(overview)));
 await page.route("**/api/pithos/entries",r=>r.fulfill(json({entries:[{key:"user:1",offset:80,...versions[0].value}],next:null,total:1})));
 await page.route("**/api/pithos/entry",r=>{const old=r.request().postDataJSON().at===40;const text=old?"old":'{"n":12345678901234567890}';return r.fulfill(json({value:{bytes:text.length,format:old?"text":"json",text,hex:"6f6c64",clipped:false},versions,version_count:2}))});
 await page.goto("/");await page.getByRole("button",{name:"连接设置"}).click();await page.getByLabel("访问 Token").fill("test-token");await page.getByRole("button",{name:"连接并读取 Schema"}).click();
}
test("ST-UI-004: PITHOS 键值、历史版本与恢复命令",async({page})=>{
 await connect(page,{root:"F:\\data",stores:[store()]});
 await page.getByRole("button",{name:/^user:1/}).click();
 await expect(page.locator(".value-view")).toHaveText('{\n  "n": 12345678901234567890\n}');
 await page.locator(".versions button").nth(1).click();
 await expect(page.locator(".value-view")).toHaveText("old");
 await expect(page.locator(".time-banner")).toContainText("40");
 await page.getByRole("button",{name:"备份与恢复"}).click();
 await expect(page.getByText(/--to-offset 40$/)).toBeVisible();
});
test("ST-UI-005: 损坏的 PITHOS 存储仍显示健康报告",async({page})=>{
 await connect(page,{root:"F:\\data",stores:[store({damage:{offset:80,reason:"truncated WAL entry"}})]},400);
 await expect(page.getByText(/在字节 80 处损坏/)).toBeVisible();
 await expect(page.getByRole("button",{name:/^user:1/})).toBeVisible();
});
test("ST-UI-006: SQLite 连接不显示 PITHOS 页面",async({page})=>{
 await connect(page,null);
 await expect(page.getByText("已连接 · 只读")).toBeVisible();
 await expect(page.getByRole("button",{name:"PITHOS 数据"})).toHaveCount(0);
});
