import {readFileSync} from "node:fs";
import {test,expect,type Page} from "@playwright/test";

const tab=(page:Page,name:string)=>page.locator("nav").getByRole("button",{name}).click();
const editor=(page:Page)=>page.getByLabel("SQL 编辑器");
async function saved(page:Page,click:()=>Promise<void>){const wait=page.waitForEvent("download");await click();const file=await wait;return {name:file.suggestedFilename(),bytes:readFileSync(await file.path())}}

test("ST-UI-007: 查询设计器按外键连接并生成 SQL",async({page})=>{
 await page.goto("/");await tab(page,"查询设计器");
 for(const t of ["tasks","projects"]){await page.getByLabel("选择表").selectOption(t);await page.getByRole("button",{name:"添加表"}).click()}
 await page.getByLabel("title").check();await page.getByRole("button",{name:"添加条件"}).click();await page.getByLabel("条件 1 值").fill("O'x");
 await page.getByRole("button",{name:"放入编辑器"}).click();
 await expect(editor(page)).toHaveValue("SELECT\n  projects.title\nFROM tasks AS tasks\nJOIN projects AS projects ON tasks.project_id = projects.id\nWHERE tasks.id = 'O''x'\nLIMIT 100;");
});
test("ST-UI-008: SQL 补全与格式化",async({page})=>{
 await page.goto("/");await tab(page,"SQL 工作台");await editor(page).fill("");await editor(page).pressSequentially("select * from users u where u.em");
 await expect(page.getByRole("option",{name:"email"})).toBeVisible();await page.keyboard.press("Tab");await page.keyboard.type(" is null");
 await page.getByRole("button",{name:"格式化"}).click();await expect(editor(page)).toHaveValue("SELECT *\nFROM users u\nWHERE u.email IS NULL");
 await editor(page).fill("");await editor(page).pressSequentially("SELECT 1 FROM tasks t\nWHERE t.st");await expect(page.getByRole("option",{name:"status"})).toBeVisible();await page.keyboard.press("ArrowDown");await page.keyboard.press("Enter");await expect(editor(page)).toHaveValue("SELECT 1 FROM tasks t\nWHERE t.status");
});
test("ST-UI-009: ER 拖动、导出与 DDL",async({page})=>{
 await page.goto("/");await tab(page,"ER 关系图");const node=page.locator('[data-table="users"]');const before=await node.getAttribute("transform");const box=(await node.boundingBox())!;
 await page.mouse.move(box.x+40,box.y+15);await page.mouse.down();await page.mouse.move(box.x+120,box.y+75,{steps:4});await page.mouse.up();
 const after=await node.getAttribute("transform");expect(after).not.toBe(before);await page.reload();await tab(page,"ER 关系图");await expect(node).toHaveAttribute("transform",after!);
 expect((await saved(page,()=>page.getByRole("button",{name:"SVG"}).click())).bytes.toString()).toContain("<svg");
 expect((await saved(page,()=>page.getByRole("button",{name:"PNG"}).click())).bytes.subarray(1,4).toString()).toBe("PNG");
 await page.getByLabel("生成 DDL").selectOption("mysql");await expect(page.getByText("ALTER TABLE `tasks` ADD FOREIGN KEY")).toBeVisible();
});
test("ST-UI-010: 导出 Excel 表定义书",async({page})=>{
 await page.goto("/");await tab(page,"表定义书");const file=await saved(page,()=>page.getByRole("button",{name:"导出 Excel"}).click());
 expect(file.name).toMatch(/表定义书\.xlsx$/);expect(file.bytes.subarray(0,2).toString()).toBe("PK");expect(file.bytes.toString()).toContain("owner_id");
});

// The tests below change data. They need a running API that serves a scratch copy of the demo database.
const api=process.env.PANTHEON_E2E_API,token=process.env.PANTHEON_E2E_TOKEN;
test.describe("真实 API",()=>{
 test.describe.configure({mode:"serial"});test.skip(!api||!token,"set PANTHEON_E2E_API and PANTHEON_E2E_TOKEN");
 test.beforeEach(async({page})=>{await page.goto("/");await page.getByRole("button",{name:"连接设置"}).click();await page.getByLabel("API 地址").fill(api!);await page.getByLabel("访问 Token").fill(token!);await page.getByRole("button",{name:"连接并读取 Schema"}).click();await expect(page.getByText("已连接 · 可写")).toBeVisible()});

 test("ST-UI-011: 参数、多语句、执行计划与结果对比",async({page})=>{
  await tab(page,"SQL 工作台");await editor(page).fill("SELECT name FROM users WHERE id = :id; SELECT count(*) AS n FROM tasks;");await page.locator(".params input").fill("1");
  await page.getByRole("button",{name:"运行查询"}).click();await expect(page.getByRole("cell",{name:"Ada Lovelace"})).toBeVisible();await expect(page.getByRole("button",{name:/结果 2/})).toBeVisible();
  await page.getByRole("button",{name:"设为对比基准"}).click();await page.locator(".params input").fill("2");await page.getByRole("button",{name:"运行查询"}).click();
  await expect(page.getByText("与基准相比：新增 1 行，减少 1 行，相同 0 行")).toBeVisible();
  await page.getByRole("button",{name:"执行计划"}).click();await expect(page.locator("pre.code")).toContainText("SCAN");
  await page.getByRole("button",{name:"历史"}).click();await expect(page.locator(".history code").first()).toContainText("WHERE id = :id");
 });
 test("ST-UI-012: 表数据编辑、筛选与冲突保护",async({page,request})=>{
  await tab(page,"表编辑器");await page.locator(".object-list").getByRole("button",{name:/users/}).click();
  const cell=page.getByRole("cell",{name:"grace@example.com"});await cell.dblclick();await page.getByLabel("编辑单元格").fill("g@example.com");await page.keyboard.press("Enter");
  await page.getByRole("button",{name:"新增行"}).click();await page.locator("tr.added td").nth(2).dblclick();await page.getByLabel("编辑单元格").fill("Linus");await page.keyboard.press("Enter");
  await page.getByRole("button",{name:"保存 2 行修改"}).click();await expect(page.getByText("共 3 行")).toBeVisible();await expect(page.getByRole("cell",{name:"g@example.com"})).toBeVisible();
  // Someone else changes the row between loading and saving.
  await page.getByRole("cell",{name:"g@example.com"}).dblclick();await page.getByLabel("编辑单元格").fill("mine");await page.keyboard.press("Enter");
  expect((await request.post(`${api}/api/execute`,{headers:{Authorization:`Bearer ${token}`},data:{sql:"UPDATE users SET email='theirs' WHERE id=2",commit:true}})).ok()).toBe(true);
  await page.getByRole("button",{name:"保存 1 行修改"}).click();await expect(page.locator(".error")).toContainText("nothing was saved");
  await page.getByRole("button",{name:"放弃"}).click();await page.getByLabel("筛选字段").selectOption("name");await page.getByLabel("筛选值").fill("lin");await page.getByRole("button",{name:"添加筛选"}).click();
  await expect(page.getByText("共 1 行")).toBeVisible();await page.locator("tbody .icon").click();await page.getByRole("button",{name:"保存 1 行修改"}).click();await expect(page.getByText("共 0 行")).toBeVisible();
 });
 test("ST-UI-013: 预演不改数据，提交后生效",async({page})=>{
  await tab(page,"SQL 工作台");await editor(page).fill("UPDATE tasks SET status = 'done' WHERE status <> 'done';");await page.getByRole("button",{name:"预演写入"}).click();
  await expect(page.getByText("预演结果（已回滚，数据未改变）")).toBeVisible();await expect(page.getByRole("cell",{name:"2",exact:true})).toBeVisible();
  await page.getByRole("button",{name:"提交到数据库"}).click();await expect(page.getByRole("heading",{name:"已提交"})).toBeVisible();
  await editor(page).fill("SELECT count(*) AS open_tasks FROM tasks WHERE status <> 'done'");await page.getByRole("button",{name:"运行查询"}).click();await expect(page.getByRole("cell",{name:"0",exact:true})).toBeVisible();
 });
 test("ST-UI-014: CSV 导入与测试数据",async({page})=>{
  await tab(page,"表编辑器");await page.locator(".object-list").getByRole("button",{name:/tasks/}).click();await page.getByRole("button",{name:"导入与测试数据"}).click();
  await page.getByLabel("选择 CSV 文件").setInputFiles({name:"t.csv",mimeType:"text/csv",buffer:Buffer.from("PROJECT_ID,status,extra\n1,\"a,b\",x\n2,,y\n")});
  await expect(page.getByText("忽略了 1 列：extra")).toBeVisible();await page.getByRole("button",{name:"写入 2 行"}).click();await expect(page.getByText("已写入 2 行")).toBeVisible();
  await page.getByLabel("行数").fill("250");await page.getByRole("button",{name:"生成",exact:true}).click();await page.getByRole("button",{name:"写入 250 行"}).click();await expect(page.getByText("已写入 250 行")).toBeVisible();
  await page.getByRole("button",{name:"数据",exact:true}).click();await expect(page.getByText("共 255 行")).toBeVisible();await page.getByRole("button",{name:"下一页"}).click();await expect(page.getByText("第 101–200 行")).toBeVisible();
  expect((await saved(page,()=>page.getByRole("button",{name:"CSV"}).click())).bytes.toString().trim().split("\r\n")).toHaveLength(256);
 });
});
