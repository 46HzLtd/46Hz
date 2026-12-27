# 46Hz 慢信箱 (46Hz Letterbox)

[한국어](README.md) | 简体中文

**不留姓名写下心事，回信由另一个真实的人来写。**

[![CI](https://github.com/46HzLtd/46Hz/actions/workflows/ci.yml/badge.svg)](https://github.com/46HzLtd/46Hz/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/46HzLtd/46Hz)](https://github.com/46HzLtd/46Hz/releases/latest)
[![License: AGPL-3.0-or-later](https://img.shields.io/badge/license-AGPL--3.0--or--later-blue.svg)](LICENSE)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/reply-zh-dark.webp">
  <img src="docs/images/reply-zh-light.webp" width="660" alt="打开一封已有回信的信时的网页画面：打开的信封上放着另一个人写的回信，下面还有一个没有拆开的信封。">
</picture>

> 本文件是[韩文 README](README.md) 的简体中文版。两者不一致时，以韩文 README 为准。“文档”一节列出的各篇文档目前只有韩文。

46Hz 是一个不需要账号的匿名信箱软件。服务器、网页、Android 和 Windows 应用都在这个仓库里，任何人都可以在自己的服务器上运营。名字取自舒曼共振的第 7 阶模态（约 45.9Hz）。

## 一封信怎样往来

1. **写信。** 不收集邮箱，也没有密码。换一台设备时，用信箱钥匙（`46HZ-XXXX-XXXX`）打开同一个信箱。
2. **遮蔽。** 文字一到达就封存原文，并遮蔽姓名、联系方式等会透露身份的部分。其他用户和工作人员都只能读到遮蔽后的文字。
3. **先由人来读。** 只有工作人员批准的信，才会在大约 46 分钟后让可能回信的人看到。
4. **收到回信。** 一个人把信留在手里 15 分钟，写下回信。回信也由工作人员先读过再送达。一封信最多收到 7 封回信，写信的人可以增加到 15 封。

时间和回信数量都可以由运营者调整。

## 我们坚持的事

- **只有人才能拒绝一封信。** 没有 AI 也能运行。即使使用 AI，也只发送遮蔽后的文字；AI 没有回应时，由工作人员亲自阅读。
- **自己的文字自己删。** 信、回信、段落评论，乃至整个信箱，都可以自己删除。删除信箱之前，会告诉你哪些记录会保留。
- **封存的内容，服务器也打不开。** 原文和法律要求的连接记录，只能用运营方代表人离线保管的密钥打开（[来源封存与密钥电脑](docs/operations/origin-seal.md)）。
- **先顾及处在危机中的人。** 看起来处于危机的信会立即通知工作人员，并向写信的人显示可以求助的地方（EXIT）。提供韩国的求助电话；运营者启用后，中文界面也会显示中国大陆的求助电话。
- **按年龄区别对待。** 未满 14 岁的人看到的不是信箱，而是可以求助的地方。14~17 岁的人写的信，只由工作人员回信。
- **三种语言。** 界面有韩文、英文和中文。启用翻译后，也能读懂用其他语言写的文字。

46Hz 不是医疗服务，不是诊断工具，也不是实时危机咨询。自动遮蔽和危机语句识别都可能出错。

## 快速开始

在自己的电脑上运行看看。支持 Linux、macOS 和 Windows（x86_64 · Arm64）。

- 需要 Rust stable 1.88 以上、Node.js 24 或 26 以上和 npm。
- 在 Windows 上，Rust 还需要 llvm-mingw 这套 C 工具链（不需要 Visual Studio）。

```bash
npm ci
npm run dev
```

在浏览器打开 `http://localhost:3000/`。全部工具、各平台的准备、开发用的工作人员账号和验证关卡，见[开发环境与验证](docs/development.md)（韩文）。

## 自己运营

服务器和应用的文件在[发布页面](https://github.com/46HzLtd/46Hz/releases/latest)。服务器可以用 [Docker 与 Compose](docs/operations/docker.md) 或 [Windows 服务](docs/operations/windows.md)运行。

- **名称**：本代码的默认名称是“46Hz”。运营服务时，请设定自己的名称（[服务名称](docs/operations/configuration.md#서비스-이름)）。
- **封存密钥**：没有封存密钥，生产模式的服务器不会启动。密钥要在不联网的电脑上生成（[来源封存与密钥电脑](docs/operations/origin-seal.md)）。
- **隐私政策**：软件自带一份默认文本。开放服务之前，请填写运营者信息和生效日期，并核对内容（[记录与个人信息](docs/operations/compliance.md)）。
- **人手**：信和回信要由工作人员读过才会送达，需要有人经常阅读（[安全审核](docs/operations/safety.md)）。
- **源代码**：如果你运营的是修改过的版本，使用者必须能拿到那个版本的源代码（AGPL 第 13 条，[源代码链接](docs/operations/configuration.md#소스-코드-링크)）。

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
| [工作人员账号与登录](docs/operations/staff.md) | 第一位管理员、三个词语加验证器应用登录、自动锁定、角色 |
| [来源封存与密钥电脑](docs/operations/origin-seal.md) | 封存密钥、原文与来源封存、保留等级、密钥电脑应用和套件 |
| [安全审核](docs/operations/safety.md) | 本地个人信息遮蔽、回信自动检查、危机提醒、14~17 岁的人写的信 |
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
- **名称和标志**：使用规则见 [`TRADEMARK.md`](TRADEMARK.md)。

## 许可证

Copyright (C) 2026 46Hz authors

46Hz 核心软件以 **AGPL-3.0-or-later** 许可证（[`LICENSE`](LICENSE)）发布。该许可证不授予把名称和标志用作商标的权利（[`TRADEMARK.md`](TRADEMARK.md)）。直接依赖的库、随附的字体（NanumSquareRound、MaruBuri、Resource Han Rounded SC）、图标（Material Symbols Rounded），以及生成工作人员三词登录短语时使用的 EFF Large Wordlist（CC BY 3.0 US，[`crates/hz-core/src/staff_words.txt`](crates/hz-core/src/staff_words.txt)）的版权和许可证声明，见 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)。
