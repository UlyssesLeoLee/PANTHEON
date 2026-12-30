# PANTHEON

**PANTHEON** — 面向数据库开发、结构理解与工程治理的现代化工作台。

版本：`0.1.0`（可运行 MVP 源码；非商业生产版） · 日期：2026-11-03

> 按 IPA 开发过程组织设计/测试文件，但不代表 IPA 官方认证或已通过测试。

## 已实现（可运行）

- **SQL 工作台**：表名、别名、字段、CTE 补全（Ctrl+Space），格式化，`:name` 命名参数，多语句执行，执行计划，历史，结果筛选与两次结果对比，导出 CSV / Excel / INSERT。
- **查询设计器**：选表和字段，按外键自动生成连接条件，支持条件、汇总、排序。
- **表编辑器**：服务端筛选、排序、分页；字段、索引、双向外键、DDL、SQL 模板；CSV 导入与测试数据生成。
- **ER 图**：自动布局、拖动、缩放，导出 SVG / PNG，生成 SQLite / PostgreSQL / MySQL 的 DDL 草稿。
- **表定义书**：导出 Excel / Markdown；全部表数据导出为 CSV 压缩包。
- **PostgreSQL 只读连接**（仅限本机，见下文）。**SQLite 写入**默认关闭，见「开启写入」。
- Rust/Axum API：**SQLite** 实际数据库元数据读取、外键读取、单条只读查询、行数上限 1000、5 秒 SQLite progress 超时、Bearer Token、回环地址默认监听。
- **PITHOS 原生只读支持**：直接读取 PITHOS（PolyDB V1）的 KV / Document WAL 存储，把每个 `<存储>/<命名空间>` 映射为一张表，并提供专用的「PITHOS 数据」页面。见下文「PITHOS 原生支持」。
- Tauri 2 桌面外壳源文件（**未打包验证**）；SQL API **需要单独启动**，桌面安装包/sidecar 未集成。
- Rust UT + Playwright E2E 代码；CI 样例；可复制的 SQLite 示例数据库生成器。

## 尚未实现（仅设计）

MySQL/SQL Server/Oracle 驱动、PostgreSQL 写入与远程加密连接、PITHOS 关系型（实验性 Turso worker）数据、手动事务、存储过程调试、结构对比/迁移审批、AI Provider、GitGit 对接、多人协作、在 ER 图中编辑模型、密钥保险库、严格生产审计日志、原生安装包。上述功能见 `docs/` 及 `docs/10_实现状态与差距分析.md`。禁止以 MVP 作为生产变更执行工具。

## 本地启动（Windows PowerShell）

运行条件：Node.js 22+、npm、Rust stable（需单独安装）、Python 3（仅创建 demo）。

**一键启动（推荐）**：脚本会在两个窗口分别启动 API 和前端，并打印本次随机 Token。数据库路径默认依次取 `E:\PITHOS\data`、`E:\PITHOS`、内置 demo；内存紧张的机器加 `-Lean`。

```powershell
.\scripts\start-dev.ps1
.\scripts\start-dev.ps1 -DbPath E:\PITHOS\data
.\scripts\start-dev.ps1 -PithosDemo              # 生成并打开 PITHOS 示例数据
.\scripts\start-dev.ps1 -DbPath .\data\pantheon-demo.db -AllowWrite   # 允许修改 SQLite 数据
.\scripts\start-dev.ps1 -DbPath postgres://user@localhost:5432/mydb       # 密码放在 PGPASSWORD
.\scripts\start-dev.ps1 -DbPath .\data\pantheon-demo.db -Lean
```

浏览器打开 `http://localhost:3000`，「连接设置」里粘贴脚本打印的 Token 并连接。下面是手动启动的等价步骤。

```powershell
cd PANTHEON_Workspace
python scripts/create_demo.py
$env:PANTHEON_DB_PATH=(Resolve-Path .\data\pantheon-demo.db).Path
$env:PANTHEON_API_TOKEN="replace-this-with-a-random-long-token-32chars"
$env:PANTHEON_UI_ORIGIN="http://localhost:3000"
cd backend
cargo run
```

打开第二个 PowerShell 窗口：

```powershell
cd PANTHEON_Workspace\frontend
npm install
npm run dev
```

浏览 `http://localhost:3000`，点「连接设置」，API 默认 `http://127.0.0.1:8788`，输入与后端环境变量一致的 token，点击连接。API 不支持在 UI 中更改数据库文件：修改 `PANTHEON_DB_PATH` 后重启 API。

**重要：** Token 应由密码管理器或安全随机数生成工具提供，不要使用上述示例字符串处理真实数据。示例数据库包含虚构演示数据。

## 开启写入（仅 SQLite）

默认只读。用 `-AllowWrite` 启动，或设置 `PANTHEON_ALLOW_WRITE=1`，界面顶部会显示 `WRITE ENABLED`。PostgreSQL 和 PITHOS 不支持写入，同时设置会拒绝启动。

- **表格编辑、CSV 导入、写入测试数据**：一次保存是一个事务，任何一行失败就全部不保存。只能修改有主键的表。保存时会核对原值，别人改过的行不会被覆盖。
- **SQL 脚本**：先「预演写入」（执行后回滚，显示每条语句的影响行数），再「提交到数据库」。脚本中不能使用 `ATTACH`、`PRAGMA`、`BEGIN`/`COMMIT`、`VACUUM`。
- 没有撤销功能，重要数据请先备份数据库文件。

## PostgreSQL（只读）

`PANTHEON_DB_PATH` 使用 `postgres://用户@localhost:端口/数据库`，密码建议放在 `PGPASSWORD`。每次请求使用独立的只读事务，语句超时 5 秒。连接未加密，因此只接受本机地址；远程服务器请使用 SSH 隧道。已在 PostgreSQL 18 上测试。`public` 以外的表显示为 `schema.table`。

## PITHOS 原生支持

`PANTHEON_DB_PATH` 按路径类型自动选择后端：目录或 `*.wal` 文件（也包括以 `PDB1` 开头的文件）按 **PITHOS** 读取，其他文件按 **SQLite** 读取。

```powershell
$env:PANTHEON_DB_PATH="E:\PITHOS\data"     # PITHOS 数据目录（含 kv.wal / document.wal）
cd backend; cargo run                        # 启动横幅会显示 backend: pithos
```

连接 PITHOS 后，侧栏会出现「PITHOS 数据」页面：

- **存储健康**：每个存储的有效键数、操作记录数、文件大小和历史数据占比（已被覆盖或删除的部分）；损坏时给出首个坏帧的字节偏移。
- **键浏览器**：按命名空间和键前缀分页浏览，值可按 JSON、原文或 HEX 查看，并列出每次写入和删除。
- **时间回看**：选中任一历史版本或日志记录，查看当时的数据。时间点是 WAL 字节偏移（WAL 不记录时间戳），与 `polydb-backup replay --to-offset` 含义相同。
- **操作日志**：从最新一条开始向前翻阅原始 PUT / DELETE。
- **备份与恢复**：生成可复制的 `polydb-backup` 命令；PANTHEON 不会执行它们。

- **只读且无副作用**：只以只读方式打开 WAL，不创建文件、不追加、不调用 PITHOS 引擎；每次请求重新读取，PITHOS 之后写入的数据无需重启 PANTHEON 即可看到。目录自身没有 `*.wal` 时会回退到其 `data` 子目录（`polydb` 命令行的默认位置）。
- **表映射**：每个存储文件（`kv.wal` → `kv`）的每个有活跃键的命名空间是一张表，名为 `<存储>/<命名空间>`，列为 `key`（TEXT，主键）和 `value`（BLOB；有效 UTF-8 显示为文本，否则显示 `[BLOB n bytes]`）。
- **查询语法**（只读 SQL 子集，表名必须用双引号）：

  ```sql
  SELECT * FROM "kv/app";
  SELECT value FROM "kv/app" WHERE key = 'user:1';
  SELECT key, value FROM "kv/app" WHERE key LIKE 'user:%' LIMIT 50;
  ```

  `LIKE` 只支持末尾单个 `%` 的字面前缀（`_` 按字面处理）；不支持 JOIN、ORDER BY、GROUP BY 和写入语句，不支持的语句会返回错误并附带语法说明。行数上限与 SQLite 相同（默认 200，最多 1000）。
- **失败即停**：WAL 末尾截断、CRC 不一致、魔数错误等一律报错（错误信息包含文件名），不会跳过或修复；「PITHOS 数据」页面仍可查看损坏位置之前的完整记录。PITHOS 正在写入时可能短暂读到截断尾部，重试即可。
- **边界**：不支持 PITHOS 关系型（实验性 Turso worker）数据；单个 WAL 文件上限 256 MiB。PANTHEON 通过黄金夹具（由真实 `polydb` 生成的 WAL）校验与 PITHOS 写入格式的兼容性。

## 运行测试

```powershell
cd backend
cargo test
# 另一个终端
cd frontend
npm install
npx playwright install chromium
npm run lint
npm run test:unit
npm run build
npm run test:e2e
```

Playwright 测试默认不需要 API。会修改数据的几项只在设置 `PANTHEON_E2E_API` 和 `PANTHEON_E2E_TOKEN` 后运行，请指向示例库副本并开启写入。Rust 单测使用临时 SQLite 文件；PostgreSQL 测试需要 `PANTHEON_TEST_PG_URL` 指向可写的测试库，未设置时跳过。

2026-12-30 在 Windows 11 上的结果见 `docs/10_实现状态与差距分析.md`。

## Tauri 桌面壳

`src-tauri/` 是外壳代码，构建时必须从仓库根目录运行 Tauri CLI，确保 `frontend/out` 存在。配置 `PANTHEON_UI_ORIGIN` 匹配部署后 WebView origin，另行启动并管理 Rust API。v0.1 尚未打包 sidecar，故推荐先使用 Web + 本地 API 的开发模式。

## 代码结构

```text
PANTHEON_Workspace/
  frontend/        Next.js UI、样式、E2E 配置
  backend/         Rust Axum API、rusqlite、安全策略和 UT
  src-tauri/       Tauri 2 桌面外壳（未验证）
  scripts/         演示数据创建脚本
  tests/e2e/      Playwright 系统 UI 自动测试
  docs/           IPA 对齐要件定义、基本/详细设计、UT/IT/ST、运维、安全、差异分析
  PANTHEON_IPA_测试管理.xlsx  需求/测试/追踪管理（保留前版数据）
```

## 安全注意

- 仅绑定 `127.0.0.1`；请勿将开发 API 暴露给公网。
- 查询始终通过 SQLite 只读连接及 `PRAGMA query_only=ON` 执行，与写入接口分开，但此 MVP 不提供完整 SQL 沙箱；不要打开不可信 SQLite 数据库或运行不可信 SQL。
- 导出仅在浏览器本地完成；API 无导出接口。SQL 历史保存在浏览器 localStorage（30 天），可能含有敏感数据，可在界面中清空。导入非受信任 CSV 到电子表格软件时应注意公式注入风险。
- 因前端无 Token 持久化，每次刷新页面需重新连接。生产环境需进一步加固日志、CSP、鉴权、数据脱敏和来源校验。

MIT 代码许可证适用于本包新编写的示例实现；第三方依赖遵循各自许可证。已有设计文档为用户项目资料。
