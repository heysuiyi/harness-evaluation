# Harness Evaluation

本地提示词测评工作台，采用 React + TypeScript + Vite、Rust + Axum + Tokio + SQLx、SQLite。默认仅监听本机回环地址。

当前可从优化任务直接启动：通用文章/JSON 输入、数据规则量化、可空初始提示词、多维评估、三个优化算子、分批筛选、重复验证与独立最终测试。沿用 OpenAI OAuth 或私有 HTTP 模型连接，目标与优化模型分池管理。调用预算、版本冻结、取消及安全检查点恢复共用持久账本。Replay 是离线处理，不调用大模型。真实账户效果、费用计价与无人值守发布尚未验收，优选仍须人工激活。运行入口和接口见 [任务优化运行与接口](docs/16-任务优化运行与接口.md)，实际边界见 [实施状态与验收](docs/09-实施状态与验收.md)。

数据集支持批量导入 Word（`.docx`、`.doc`）、Markdown、TXT，保留 JSONL 和字段映射。工作流支持新建独立流程、配置 HTTP 请求、单请求发送测试、多个请求串联及 Rhai 脚本转换；请求和脚本都随运行版本冻结。使用方式及接口见 [文档导入与 HTTP 工作流](docs/12-文档导入与HTTP工作流.md)。

## 环境

- Windows PowerShell 5.1 或 PowerShell 7。
- Node.js 与 npm；当前开发环境为 Node.js 24。
- Rust stable 与 MSVC 构建工具；后端使用 Rust 2024 edition。
- 不依赖 Docker、PostgreSQL 或真实模型密钥即可运行离线链路。

## 运行

在仓库根目录安装前端依赖：

```powershell
npm.cmd --prefix frontend ci
```

开发模式同时启动 Rust 与 Vite，按 `Ctrl+C` 停止两个服务及其子进程：

```powershell
npm.cmd run dev
```

浏览器访问 [http://127.0.0.1:5173](http://127.0.0.1:5173)，API 默认地址为 [http://127.0.0.1:3001/api/v1/health](http://127.0.0.1:3001/api/v1/health)。首次 Cargo 构建会下载和编译依赖。

单服务模式先构建前端，再启动 Rust 托管静态资源：

```powershell
npm.cmd start
```

随后访问 [http://127.0.0.1:3001](http://127.0.0.1:3001)。已有前端构建时可直接执行：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/start.ps1 -SkipFrontendBuild
```

可覆盖后端环境变量。路径建议使用绝对路径；同一个数据目录同时只允许一个后端实例。

| 环境变量 | 默认值 | 用途 |
| --- | --- | --- |
| `HARNESS_BIND` | `127.0.0.1:3001` | 后端监听地址；仅接受回环地址 |
| `HARNESS_DATA_DIR` | 仓库根目录下 `data/` | SQLite、产物及实例锁 |
| `HARNESS_STATIC_DIR` | 仓库根目录下 `frontend/dist/` | 单服务模式前端构建目录 |
| 连接器的 `secret_env` 指定的变量 | 无 | 可选的 HTTP Agent Bearer 凭据；只由后端读取 |
| HTTP 节点的 `secret_env` 指定的变量 | 无 | 可选的请求 Bearer 凭据；只由后端读取 |

例如为单服务启动使用另一个本机端口与独立数据目录：

```powershell
$env:HARNESS_BIND = '127.0.0.1:3101'
$env:HARNESS_DATA_DIR = Join-Path (Get-Location) 'data/local-check'
npm.cmd start
```

## 首次测评

1. 进入数据页，导入 [examples/articles.jsonl](examples/articles.jsonl)，创建快照。
2. 进入运行页，选择该快照、初始流程、提示词版本与 `Replay` 连接器并启动。
3. 打开运行详情，检查节点终态、输出、指标分子和分母，并导出 JSON 报告。
4. 编辑提示词时保存新版本；激活与回滚以服务端当前版本条件更新为准。

处理自己的 Word、Markdown 或 TXT 时，在数据页选择“文档”导入方式并创建快照；文档不会自动生成参考答案。配置 HTTP 串联流程后，在运行页选择快照和流程版本即可启动，无 Agent 节点时无需选择模型连接器和提示词。默认规则需要关键词参考，因此无参考文档的质量分仍可能为 `null`；可在评估套件中选择适合实际数据的规则权重。

样例包含 12 条项目编写数据，优化集、验证集、测试集各 4 条。`article-004` 的目标关键词故意包含文章不支持的内容，用于检查规则扣分，不作为质量真值。其他参考摘要也未经过独立人工校准。此样本规模只适合功能验收。

原生导入格式：

```json
{"id":"article-001","input":{"article":"正文"},"target":{"summary":"参考摘要","keywords":["关键词"]},"split":"optimization","group_key":"source-001","metadata":{"genre":"工艺"}}
```

完整请求、SSE 和 HTTP Agent 协议见 [API 契约](docs/08-API契约.md)。[examples/summary-workflow.json](examples/summary-workflow.json) 可直接作为保存流程版本接口的请求体，内容与初始“清洗 → 摘要”流程一致。通用 HTTP Agent 与离线 Replay 的来源必须在实际连接器配置和报告中区分；未配置真实服务时不产生真实模型结果。

## 模型评分与自动优化

1. 在连接器页通过 OpenAI OAuth 登录并选择模型，或注册提供项目 HTTP 协议的连接器。业务、评分与候选生成均支持这两类模型连接器。
2. 在评估页创建不可变套件，配置规则权重、模型权重、评分量表及分数范围；创建运行时选择该套件。
3. 已完成运行可使用另一套件重新评估。原输出和原报告保持不变，重评不请求业务 Agent。
4. 在优化任务页填写目标、快照、套件、模型、策略和预算，预检后启动；初始提示词可以留空。已有基线仍可通过“从运行创建”使用旧入口。
5. 会话生成上下文只包含优化集；验证集用于选择，最终测试集在停止后单独执行。结果只进入人工复核，激活与回滚仍执行版本条件更新。

评分器返回 `output:{score,reason,evidence}`，生成器返回 `output:{content,change_reason}`。完整字段、状态及边界见 [模型评分与自动优化](docs/10-模型评分与自动优化.md)。接口支持不代表已验证某一厂商的真实质量或计费。

OpenAI OAuth 的登录、模型选择、凭证存储及公开 API 协议见 [OpenAI OAuth](docs/11-OpenAI-OAuth.md)。浏览器授权由使用者完成，自动化测试不会消耗真实模型额度。

### 使用 OpenAI OAuth

更新代码后先停止原服务，再在项目根目录执行 `npm.cmd start`；开发模式使用 `npm.cmd run dev`。仅刷新浏览器不会更新已运行的 Rust 后端。

进入「连接器 → Continue with ChatGPT → 继续登录」，在 OpenAI 页面授权后返回。新建 `OpenAI OAuth` 连接器，选择账户模型目录中的模型，再将该连接器用于运行、评分或候选生成。无需填写 API Key，也不读取现有 Codex 登录凭证。

首次真实联调先使用少量独立样本，验证普通运行和评分证据，再开启有次数预算的自动优化。当前费用仍标记未知，次数预算不代表货币上限；完整验收步骤见 [OAuth 接入文档](docs/11-OpenAI-OAuth.md#真实账户验收)。

## 构建与验证

```powershell
npm.cmd run build
npm.cmd test
npm.cmd run test:e2e
```

`build` 构建前端与后端；`test` 执行 TypeScript/Vite 构建与 Rust 测试；`test:e2e` 在临时数据目录启动独立后端并验证 HTTP 链路，不调用真实模型。具体已验证项目与遗留验收项见 [实施状态与验收](docs/09-实施状态与验收.md)。

后端已构建时，`node scripts/smoke.mjs --preview` 会完成 HTTP 验收后保留临时工作台供人工检查，并输出本机地址；按 `Ctrl+C` 停止服务和清理临时数据。此模式的评分与生成均来自明确标识的本地测试服务。

## 目录

```text
backend/        Rust API、执行器、校验、SQLite 迁移与测试
frontend/       React 页面、API 类型与交互组件
docs/           原始规划、API 契约、实施状态
examples/       可显式导入的 JSONL 样例
scripts/        Windows 启动与端到端验收工具
data/           本机运行数据，排除版本管理
AGENTS.md       界面、复用与实现约束
```

原始规划入口见 [docs/README.md](docs/README.md)。本地版本未实现团队身份、权限和外部部署入口，不作为共享服务交付。
