# 46Hz 慢信箱 (46Hz Letterbox)

[한국어](README.md) | 简体中文

**以人为本、温和而安静的匿名情绪支持慢信箱**

[![CI](https://github.com/46HzLtd/46Hz/actions/workflows/ci.yml/badge.svg)](https://github.com/46HzLtd/46Hz/actions/workflows/ci.yml)
[![License: AGPL-3.0-or-later](https://img.shields.io/badge/license-AGPL--3.0--or--later-blue.svg)](LICENSE)

> 本文件是[韩文 README](README.md) 的简体中文版。“这是什么”“快速开始”“结构”“贡献与反馈”“许可证”是完整翻译；“运维部署”和“开发”是概要，完整细节请看韩文 README 的同名章节。两者不一致时，以韩文 README 为准。

## 这是什么

46Hz（名字取自舒曼共振的第 7 阶模态，约 45.9Hz）是一个不需要账号的匿名情绪支持慢信箱：只凭设备会话和 `46HZ-XXXX-XXXX` 迁移码，就能把心事写下来。

- 有人私下写下一封信后，AI 中间件会先抹去个人信息并检查风险信号，再经过审核员的安全审核和延迟投递，由另一位使用者在 15 分钟的保留时间内用心写回信。
- 回信和信一样，会自动遮蔽个人信息、检查危机和威胁信号，并且要经审核员批准后才会送达。
- 如果没有配置 AI 服务商，或者调用失败，系统不会猜测，而是把所有信和回信都标为 `SENSITIVE` 暂缓，由人直接审核；离线的个人信息清除器和危机扫描器始终运行。
- 第一次创建信箱时，会就敏感信息的处理单独征得同意；未满 14 岁的人不会得到信箱，而是看到援助信息。
- 自己选择 14~17 岁的人写的信不会交给同伴回信，而是由担任咨询师（COUNSELOR）的工作人员回信；他们也不会给同伴的信写回信。
- 目标是不留下任何人都能读取的个人信息。不过，由于法律要求，发送信、回信和段落评论时会留下连接记录；这些记录用代表人的离线密钥封存，服务器和工作人员都无法打开。
- 46Hz 不是医疗服务、诊断工具，也不是实时危机咨询聊天；危机援助信息只提供韩国和中国大陆的号码。

## 快速开始

需要 Rust stable 1.88 以上（以 `Cargo.toml` 为准）、Node.js 24 或 26 以上（`package.json` 的 `engines.node`）和 npm。可选：PostgreSQL（默认存储是内置的 SQLite WAL）、.NET 11 SDK（[`global.json`](global.json) 的 `11.0.100`；Android 应用还需要 `maui-android` 工作负载、JDK 21 和 Android SDK）、Docker。

**启动开发服务器**

在 Windows on Arm 上，请先载入开发 Shell 再启动（见 [`scripts/windows-arm64/README.md`](scripts/windows-arm64/README.md)）。在 Linux 和 macOS 上，`npm ci` 之后直接启动即可。

```powershell
# Windows on Arm (PowerShell)
. scripts/windows-arm64/Enter-DevShell.ps1
npm ci
npm run dev
```

```bash
# Linux / macOS
npm ci
npm run dev
```

启动后在浏览器打开 `http://localhost:3000/`，API 服务器在 `http://127.0.0.1:4646` 响应（`GET /api/v1/health`）。工作人员的通行密钥不能在 IP 地址上使用，所以要用 `localhost` 打开，而不是 `http://127.0.0.1:3000`。启动器（[`start.ts`](start.ts)）不读取 `.env` 文件，而是把当前 Shell 里的 `HZ_*`、`DATABASE_URL` 和 AI 环境变量原样传下去（默认绑定 `127.0.0.1`，支持 `--port`、`--server-port`、`--host`、`--server-bin` 选项）。

| 命令 | 执行内容 |
| :--- | :--- |
| `npm run dev`（`node start.ts --dev`） | `hz-server`（调试版二进制或 `cargo run`）+ `next dev` |
| `npm start`（`node start.ts`） | 发布版 `hz-server` + standalone Next.js（需先执行 `npm run build:server`、`npm run build:web`） |
| `npm run start:embedded`（`node start.ts --embedded`） | 内嵌静态网页界面的单个 `hz-server`（需先执行 `npm run build:web:export` 和 `cargo build --release -p hz-server --features embed-web --target-dir target/embed-web`） |
| `node start.ts --verify` | 运行 `scripts/verify_backend.ts`（其余参数原样传入） |

**开发用的工作人员账号和演示数据**

`HZ_ENV` 为空或为 `development` 时，使用内置 SQLite（`./data/46hz.db`），并自动创建 `/admin` 用的开发账号。工作人员只能用通行密钥登录：在 `/admin` 选择创建通行密钥，输入下面公开的注册词语，在这台设备上注册一个通行密钥，然后用它登录。

- `admin`：`local dev admin`
- `moderator`：`local dev moderator`
- `counselor`：`local dev counselor`（给 14~17 岁的信写回信的咨询师，只能打开咨询师页面 `/admin/counsel` 和自己的账号）

开发服务器不会因为用过就删除这些词，每次启动都会恢复它们，但仅凭这些词无法登录。开发服务器的依赖方（RP）ID 是 `localhost`，接受 localhost 的任何端口（在 `HZ_WEBAUTHN_*` 留空的情况下）。这些词是公开的，所以以 `HZ_ENV=production` 启动时，服务器会自动停用这些账号，并删除注册词语和通行密钥。要填入演示用的信和迁移码，请执行下面的命令（它会删除全部已有数据，并打印演示用的迁移码；在生产环境中，没有 `HZ_ALLOW_SEED=1` 就不会执行）。

```bash
cargo run -p hz-server -- seed-demo
```

## 结构

所有数据和业务逻辑都由 Rust 负责；网页和原生应用没有数据库驱动，也没有 SQL，只调用 `hz-server` 的 REST + SSE API（`/api/v1/*`）。crate 之间的依赖只沿下表的方向流动，其他 crate 不会引用 `hz-server`。

| 领域 | 路径 | 职责 |
| :--- | :--- | :--- |
| **Rust crate** | `crates/hz-core` | 领域模型、分层的实时设置（`settings.toml`）、不用邮箱和密码的凭据（迁移码摘要）、回信上限和保留规则 |
| | `crates/hz-storage` | `StorageEngine` trait（内置 SQLite WAL · PostgreSQL），两种引擎各自的 SQL 迁移（`migrations/`） |
| | `crates/hz-ai` | Gemini（Interactions API）和 OpenAI 兼容接口的传输层，离线的个人信息清除器和危机扫描器 |
| | `crates/hz-scheduler` | 延迟投递、回信保留到期、按等级清理来源记录、封存的保留副本、会话和废弃令牌（有保全请求的跳过），以及结束到期的保全请求 |
| | `crates/hz-server` | `axum` REST + SSE API、工作人员认证、限流、MCP 端点（`/api/v1/mcp`）、OpenAPI 生成、可选的内嵌网页界面（`embed-web`） |
| | `crates/hz-indexer` | 给原生客户端用的 Ed25519 签名服务器目录（不保存用户数据，见 [`crates/hz-indexer/README.md`](crates/hz-indexer/README.md)） |
| | `crates/hz-platform` | 操作系统集成（私有文件和文件夹的权限、环境文件、按日日志文件、Windows 服务宿主） |
| | `crates/hz-seal` | 来源记录、删除副本和提供包的封存写入端（服务器签名 + 用代表人的纯抗量子 v4 公钥加密），以及公钥、服务器签名和提供包的校验。它不会打开封存（见 [`crates/hz-seal/README.md`](crates/hz-seal/README.md)） |
| | `crates/hz-unseal` | 只在代表人的离线密钥电脑上使用的统一解封工具 `hz-unseal`：生成封存密钥，并在内存中打开并核对封存值和提供包。它只有二进制，没有任何 crate 依赖它；它不进入服务器 zip、容器镜像或 Linux tarball，只随密钥电脑套件发放（见 [`crates/hz-unseal/README.md`](crates/hz-unseal/README.md)） |
| **网页应用** | `apps/web` | Next.js 纯前端（standalone 代理，或给 `embed-web` 用的静态导出 `apps/web/out`） |
| **原生应用** | `apps/native/core` | `Hz46.Core`：共用的 API/SSE 客户端、目录客户端、用 SQLCipher 加密的本地保存库、离线危机援助、语言环境、视图模型 |
| | `apps/native/tests` | `Hz46.Tests`：`Hz46.Core` 的单元测试和端到端测试、服务器管理应用核心（`Hz46.Mgr.Core`）的单元测试（`Manager/`）、密钥电脑应用核心（`Hz46.Unseal.Core`）的单元测试和集成测试（`Unseal/`） |
| | `apps/native/maui` | `Hz46.Maui`（[`Hz46.Maui.sln`](apps/native/Hz46.Maui.sln)）：.NET MAUI Android 应用（没有 Windows 版；iOS/Mac Catalyst 只能在 macOS 上构建） |
| | `apps/native/winui` | `Hz46.WinUI`（[`Hz46.WinUI.sln`](apps/native/Hz46.WinUI.sln)）：原生 WinUI 3 Windows 应用（`win-arm64` · `win-x64`） |
| | `apps/native/mgr` | `Hz46.Mgr`（[`Hz46.Mgr.sln`](apps/native/Hz46.Mgr.sln)）：服务器电脑上用的 WinUI 3 服务器管理应用 `Hz46.Mgr.exe`（英文界面，需要管理员权限）。逻辑在 `Core/`（`Hz46.Mgr.Core`），只调用 `hz-server` 和 `hz-indexer` 的 `--json` 命令 |
| | `apps/native/unseal` | `Hz46.Unseal`（[`Hz46.Unseal.sln`](apps/native/Hz46.Unseal.sln)）：代表人的离线密钥电脑上用的 WinUI 3 应用 `Hz46.Unseal.exe`（韩文优先，`win-arm64` · `win-x64`）。它引导生成密钥、练习恢复和打开提供包，只调用套件里的 `hz-unseal --json`，没有任何网络代码 |
| **共享契约** | `shared/` | 语言文件（`locales/`）、设计令牌（`tokens/`）、OpenAPI 和兼容基线（`openapi/`）、测试夹具（`fixtures/`），见 [`shared/README.md`](shared/README.md) |

## 运维部署（概要）

这一章只列出要点。每一项的完整说明、命令和注意事项都在[韩文 README](README.md) 的“운영 배포”一章。

- **设置的层次**：默认值 → [`settings.toml`](settings.toml) → `.settings.override.json` → 数据库的 `system_settings` 行（在 `/admin/settings` 编辑），后者覆盖前者。机密只通过环境变量提供。全部变量的说明和默认值在 [`.env.example`](.env.example) 和 Windows 服务用的 [`hz-server.env.example`](hz-server.env.example)。
- **生产模式（`HZ_ENV=production`）的必需变量**：缺少或短于要求时，服务器拒绝启动。
  - `HZ_SESSION_SECRET`：32 字节以上的随机机密。
  - `HZ_WEBAUTHN_RP_ID`、`HZ_WEBAUTHN_ORIGINS`：工作人员通行密钥的依赖方。RP ID 是工作人员打开控制台的域名（不能是 `localhost` 或 IP 地址），来源是该域名或其子域名的 `https://` 地址。
  - `HZ_MIGRATION_CODE_PEPPER`：32 字节以上的随机值（迁移码摘要的密钥；更换后已有的迁移码全部失效）。
  - `HZ_SEAL_SIGNING_KEY`、`HZ_SEAL_PUBLIC_KEYS`：来源封存用的密钥文件路径。
- **第一位管理员和通行密钥**：用 `hz-server staff add <账号> --role admin --name "<显示名>"` 创建账号，服务器会给出三个只显示一次的注册词语；在 `/admin` 用这些词注册第一个通行密钥。角色有 ADMIN、MODERATOR 和 COUNSELOR。工作人员只用通行密钥登录，没有密码，也没有验证器代码。
- **来源封存（`hz-seal` / `hz-unseal`）**：每次确认一封信、提交一封回信或一条段落评论时，都会在同一个事务里写下一条来源记录。连接信息先用服务器的纯抗量子签名密钥（FIPS 204 `ML-DSA-87`）签名，再用代表人的纯抗量子公钥（FIPS 203 `ML-KEM-1024` + FIPS 205 `SLH-DSA-SHAKE-256s`）封存。服务器上从不保存代表人的私钥，服务器也无法打开封存；只有代表人在离线密钥电脑上用 `hz-unseal`（应用 `Hz46.Unseal`）才能打开。
- **回信自动检查和危机提醒**：回信会先做离线检查，再把遮蔽后的文字交给 AI 判断风险。HIGH 的回信不会送达，写的人会看到援助信息；BLOCKED 的回信会被拒绝；工作人员会收到提醒。
- **14~17 岁：咨询师回信**：这些信只交给咨询师，由 COUNSELOR（或 ADMIN）在 `/admin/counsel` 回信。咨询师只看到遮蔽后的文字。
- **工作人员访问记录、执法机关的请求和提供记录、同意和“我的记录”、隐私政策**：见韩文 README 的各节。隐私政策里的每个数字和公司信息都来自服务器的实时设置。
- **Docker 和 Compose**：`docker/Dockerfile.{server,web,indexer}` 和 [`compose.yaml`](compose.yaml)。镜像以非 root 用户运行，带有 `HEALTHCHECK`，不含机密和密钥，支持 `linux/amd64` 和 `linux/arm64`；Compose 只在 `127.0.0.1` 上发布端口。
- **Windows 服务**：`hz-server` 和 `hz-indexer` 可以注册为 Windows 服务（`service install|uninstall`），以各自的虚拟账户运行。`npm run package:windows` 构建 Windows 发布 zip。
- **备份、迁移到 PostgreSQL、服务器管理应用**：`hz-server backup`、一次性的 `hz-server transfer`（内置 SQLite → 空的 PostgreSQL）和 `Hz46.Mgr.exe`，见韩文 README。

## 开发

**检查工具和生成契约代码**

```powershell
npm run doctor                 # 检查必需和可选工具的版本（不做任何更改；给代理用的 JSON：-- --json）
npm run contracts              # 导出 hz-server 的 OpenAPI，并更新全部生成文件
npm run codegen                # 校验 shared/，并重写网页、MAUI、WinUI 的生成文件
npm run codegen:check          # 不写文件，只检查契约是否最新
npm run tokens:m3              # 按品牌基准色重新计算 Android Material 3 的颜色角色
```

用户能看到的文字只写在 `shared/locales/{ko_KR,en_US,zh_CN}.json` 这三个文件里，然后执行 `npm run codegen`（带 `GENERATED` 文件头的文件不要手工修改）。详细规则见 [`shared/README.md`](shared/README.md)。

**验证关卡**

```powershell
npm run gate:changed           # 只运行与改动路径对应的关卡（-- --list 预览，-- --since <ref> 指定范围）
npm run gate:all               # 按顺序运行全部关卡
npm test                       # 单元层面的全部测试（codegen:check、contracts、launcher、scripts、rust、web、native）
```

可以按领域直接运行的主要关卡：

- **Rust**：`cargo fmt --all --check`、`cargo clippy --workspace --all-targets --locked -- -D warnings`、`cargo clippy -p hz-server --all-targets --features embed-web --locked -- -D warnings`、`cargo test --workspace --locked`（要同时运行 PostgreSQL 测试时，用一次性的数据库设置 `HZ_TEST_DATABASE_URL`）。修改 `hz-seal` 或 `hz-unseal` 时，还要运行 OpenSSL 3.5+ 应急路径的测试：`HZ_TEST_OPENSSL=/usr/bin/openssl cargo test -p hz-unseal --test openssl_fallback`。
- **网页**：`npm run lint`、`npm run test:web`、`npm run build:web`、`npm run build:web:export`
- **原生**：`npm run test:native`、`dotnet test apps/native/tests -c Release`、`dotnet build apps/native/Hz46.Maui.sln -c Release`、`dotnet build apps/native/Hz46.WinUI.sln -c Release -p:Platform=ARM64`（以及 `-p:Platform=x64`）；服务器管理应用和密钥电脑应用分别是 `Hz46.Mgr.sln` 和 `Hz46.Unseal.sln`
- **端到端验证**：`npm run verify:backend`、`npm run verify:web`（含 `-- --embedded`）、`npm run verify:maui`、`npm run verify:winui`、`npm run verify:mgr`

**平台环境 · CI · 流程技能**

- **Windows on Arm**：每个 PowerShell 会话都要先用 `. scripts/windows-arm64/Enter-DevShell.ps1` 打开开发 Shell。原生 ARM64 工具链和 PostgreSQL 测试脚本见 [`scripts/windows-arm64/README.md`](scripts/windows-arm64/README.md)。
- **WSL2（Linux 构建 · Docker · 变异测试）**：见 [`scripts/wsl/README.md`](scripts/wsl/README.md)。
- **CI 工作流**：[`ci.yml`](.github/workflows/ci.yml)、[`maui-windows-arm64.yml`](.github/workflows/maui-windows-arm64.yml)、[`winui-windows-arm64.yml`](.github/workflows/winui-windows-arm64.yml)、[`release.yml`](.github/workflows/release.yml)。在这个公开仓库里，它们都在 GitHub 托管的运行器上执行；公开仓库不注册自托管运行器。
- **流程技能（`.agents/skills/`）**：各项工作的详细流程见 [`46hz-windows-shell`](.agents/skills/46hz-windows-shell/SKILL.md)、[`46hz-add-migration`](.agents/skills/46hz-add-migration/SKILL.md)、[`46hz-add-api-route`](.agents/skills/46hz-add-api-route/SKILL.md)、[`46hz-add-locale-key`](.agents/skills/46hz-add-locale-key/SKILL.md)、[`46hz-release`](.agents/skills/46hz-release/SKILL.md)。

## 贡献与反馈

- **贡献**：欢迎任何人参与。方法和需要遵守的事项见 [`CONTRIBUTING.md`](CONTRIBUTING.md)。
- **Issue**：我们接收与技术有关的 issue，例如缺陷、构建和安装问题、技术提议和技术疑问。Issue 是公开的，请不要写下心事或个人经历。如果此刻正感到难以承受，请联系当地的急救服务或援助机构（<https://zetin.46hz.kr/support-resources>）。
- **安全漏洞**：请不要用公开的 issue 报告，而是按 [`SECURITY.md`](SECURITY.md) 里的方法私下告知。
- **名称和标志**：使用规则见 [`TRADEMARK.md`](TRADEMARK.md)。本代码的默认名称是“46Hz”。运营服务时，请在 [`settings.toml`](settings.toml) 的 `[brand]` 或 `/admin/settings` 里设定自己的名称（在 `reading` 里写上韩文读法，它会显示在韩文首页的名称旁边）。界面文字会把这个名称填进 `{brand}` 的位置。如果希望预先生成的页面（标题、描述、页眉）也使用这个名称，请在构建网页时提供 `NEXT_PUBLIC_HZ_BRAND_NAME`、`_TITLE`、`_TAGLINE`、`_READING`（见 [`.env.example`](.env.example)）。
- **源代码链接**：服务页脚的链接指向正在运行的版本的源代码（`Cargo.toml` 的 `repository`；如果是 GitHub，还会指到构建时的提交）。如果你运营的是修改过的版本，请把 `repository` 改成自己的仓库：使用者必须能拿到那个版本的源代码（AGPL 第 13 条）。

## 许可证

Copyright (C) 2026 46Hz authors

46Hz 核心软件以 **AGPL-3.0-or-later** 许可证（[`LICENSE`](LICENSE)）发布。该许可证不授予把名称和标志用作商标的权利（[`TRADEMARK.md`](TRADEMARK.md)）。直接依赖的库、随附的字体（NanumSquareRound、MaruBuri、Resource Han Rounded SC）、图标（Material Symbols Rounded），以及生成工作人员通行密钥注册词语时使用的 EFF Large Wordlist（CC BY 3.0 US，[`crates/hz-core/src/staff_words.txt`](crates/hz-core/src/staff_words.txt)）的版权和许可证声明，见 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)。
