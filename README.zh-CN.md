# 46Hz 慢信箱 (46Hz Letterbox)

[한국어](README.md) | 简体中文

**不留姓名写下心事，回信由另一个真实的人来写。**

[![CI](https://github.com/46HzLtd/46Hz/actions/workflows/ci.yml/badge.svg)](https://github.com/46HzLtd/46Hz/actions/workflows/ci.yml)
[![License: AGPL-3.0-or-later](https://img.shields.io/badge/license-AGPL--3.0--or--later-blue.svg)](LICENSE)

> 本文件是[韩文 README](README.md) 的简体中文版。两者不一致时，以韩文 README 为准。“文档”一节列出的各篇文档目前只有韩文。

## 这是什么

46Hz 是一个不需要账号的匿名信箱软件。名字取自舒曼共振的第 7 阶模态（约 45.9Hz）。

- **没有账号**：只凭设备会话和信箱钥匙（`46HZ-XXXX-XXXX`）使用，不收集邮箱，也没有密码。
- **送达之前先检查**：信、回信和段落评论在收到的瞬间就会封存原文，经离线规则和可选的本地个人信息模型遮蔽后，才交由工作人员和外部 AI 查看。只有工作人员（审核员）审核批准的信和回信才会送达。
- **慢慢送达**：信经过延迟投递后才会让其他人看到；决定回信的人在 15 分钟的保留时间内写回信。
- **没有 AI 时由人来看**：如果没有配置 AI 服务商，或者调用失败，系统不会猜测，而是把所有信和回信都标为 `SENSITIVE` 暂缓，由人审核。本地个人信息模型暂时不可用时，不会调用任何外部 AI，而是把待遮蔽文本加密暂存在队列里。离线的个人信息清除器和危机扫描器始终运行。
- **按年龄区别对待**：未满 14 岁的人不会得到信箱，而是看到援助信息。自己选择 14~17 岁的人写的信只由咨询页面的工作人员（管理员和审核员）回信；他们也不会给同伴的信写回信。
- **语言和运营**：启用翻译后，可对照韩、英、中三种语言的译文和原文。工作人员可下载[不含正文的运营汇总](docs/operations/staff.md)。
- **尽量不留下能读取的个人信息**：第一次创建信箱时，会就敏感信息的处理单独征得同意。信、回信和段落评论的原文以及法律要求的连接记录，在收到时就用代表人的离线纯抗量子密钥封存，服务器和工作人员都无法打开。
- **它不是什么**：不是医疗服务、诊断工具，也不是实时危机咨询聊天。危机援助信息只提供韩国和中国大陆的号码。

## 快速开始

需要 Rust stable 1.88 以上、Node.js 24 或 26 以上和 npm。可以在 Linux、macOS、Windows（x86_64 · Arm64）上开发。在 Windows 上，Rust 还需要 llvm-mingw 这套 C 工具链（不需要 Visual Studio）。

```bash
npm ci
npm run dev
```

在浏览器打开 `http://localhost:3000/`。

全部工具、各平台的准备、开发用的工作人员账号和验证关卡，见[开发环境与验证](docs/development.md)（韩文）。

## 结构

所有数据和业务逻辑都由 Rust 负责。网页和原生应用只调用 `hz-server` 的 REST + SSE API（`/api/v1/*`）。

| 路径 | 职责 |
| :--- | :--- |
| `crates/hz-core` | 领域模型、设置、凭据、保留规则 |
| `crates/hz-storage` | 存储（内置 SQLite WAL · PostgreSQL）和迁移 |
| `crates/hz-ai` | 外部 AI 服务商传输层、可选的第一阶段本地个人信息模型、离线个人信息清除器和危机扫描器 |
| `crates/hz-scheduler` | 延迟投递、保留到期、待遮蔽文本队列处理、清理到期的记录 |
| `crates/hz-server` | REST + SSE API 服务器、工作人员认证、可选的内嵌网页界面 |
| `crates/hz-indexer` | 给原生应用用的签名服务器目录 |
| `crates/hz-platform` | 操作系统集成（私有文件、日志、Windows 服务） |
| `crates/hz-seal` · `crates/hz-unseal` | 来源与原文封存的写入端 · 在离线密钥电脑上打开的一端 |
| `apps/web` | Next.js 网页应用（纯前端） |
| `apps/native` | Android（.NET MAUI）和 Windows（WinUI 3）应用、服务器管理应用、密钥电脑应用 |
| `shared/` | 语言文件、设计令牌、OpenAPI 契约 |

详细内容见[结构](docs/architecture.md)（韩文）。

## 文档

下面的文档目前只有韩文。

| 文档 | 内容 |
| :--- | :--- |
| [开发环境与验证](docs/development.md) | 各平台的准备（x86_64 · Arm64）、开发服务器、开发用账号、验证关卡、CI |
| [结构](docs/architecture.md) | 各个 crate 和应用的职责 |
| [设置与环境变量](docs/operations/configuration.md) | 设置的来源、运营所需的环境变量、服务名称、源代码链接 |
| [工作人员账号与三词登录](docs/operations/staff.md) | 第一位管理员、三词登录与自行更换、角色 |
| [来源封存与密钥电脑](docs/operations/origin-seal.md) | 封存密钥、原文与来源封存、保留等级、密钥电脑应用和套件 |
| [安全审核](docs/operations/safety.md) | 本地个人信息遮蔽、回信自动检查、危机提醒、14~17 岁的咨询师回信 |
| [记录与个人信息](docs/operations/compliance.md) | 工作人员访问记录、执法机关的请求、同意和“我的记录”、隐私政策 |
| [Docker 与 Compose](docs/operations/docker.md) | 用容器运行、备份、迁入 |
| [Windows 服务器运维](docs/operations/windows.md) | Windows 服务、服务器管理应用、服务器管理命令 |
| [备份、升级与数据库迁移](docs/operations/maintenance.md) | 备份、运维检查、版本升级、迁移到 PostgreSQL |
| [可复现构建与来源证明](docs/operations/reproducible-builds.md) | 四段构建版本号、逐位复现验证、SLSA 构建来源证明 |

其他文档：

- [`shared/README.md`](shared/README.md)：契约、语言文件、设计令牌
- [`scripts/wsl/README.md`](scripts/wsl/README.md)：在 WSL2 里做的 Linux 构建
- [`AGENTS.md`](AGENTS.md)：代理和贡献者要遵守的规则（英文）

## 贡献与反馈

- **贡献**：欢迎任何人参与。方法和需要遵守的事项见 [`CONTRIBUTING.md`](CONTRIBUTING.md)。
- **Issue**：我们接收与技术有关的 issue，例如缺陷、构建和安装问题、技术提议和技术疑问。Issue 是公开的，请不要写下心事或个人经历。如果此刻正感到难以承受，请联系当地的急救服务或援助机构（<https://zetin.46hz.kr/support-resources>）。
- **安全漏洞**：请不要用公开的 issue 报告，而是按 [`SECURITY.md`](SECURITY.md) 里的方法私下告知。
- **名称和标志**：使用规则见 [`TRADEMARK.md`](TRADEMARK.md)。本代码的默认名称是“46Hz”；运营服务时，请设定自己的名称（见[服务名称](docs/operations/configuration.md#서비스-이름)）。
- **源代码链接**：如果你运营的是修改过的版本，使用者必须能拿到那个版本的源代码（AGPL 第 13 条，见[源代码链接](docs/operations/configuration.md#소스-코드-링크)）。

## 许可证

Copyright (C) 2026 46Hz authors

46Hz 核心软件以 **AGPL-3.0-or-later** 许可证（[`LICENSE`](LICENSE)）发布。该许可证不授予把名称和标志用作商标的权利（[`TRADEMARK.md`](TRADEMARK.md)）。直接依赖的库、随附的字体（NanumSquareRound、MaruBuri、Resource Han Rounded SC）、图标（Material Symbols Rounded），以及生成工作人员三词登录短语时使用的 EFF Large Wordlist（CC BY 3.0 US，[`crates/hz-core/src/staff_words.txt`](crates/hz-core/src/staff_words.txt)）的版权和许可证声明，见 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)。
