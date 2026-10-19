# Harness Evaluation

本地提示词测评工作台，采用 React + TypeScript + Vite、Rust + Axum + Tokio + SQLx、SQLite。默认仅监听本机回环地址。

项目主界面按“数据准备 → 目标与标准 → 优化 → 结果复核”组织。每个阶段围绕当前方案工作，模型连接、优化策略、重复次数和高级工作流集中到设置；草稿与项目设置自动保存。通用文章/JSON 输入、数据规则量化、可空初始提示词、多维评估、分批筛选、重复验证与独立最终测试沿用现有执行能力。

数据准备支持先导入输入，再补充和配对标杆，也支持一次导入已配对数据。Word（`.docx`、`.doc`）、Markdown、TXT 按文档解析；JSON/JSONL 保留命名字段、嵌套对象及字段映射。用户在同一工作区阅读输入与标杆，确认数据时按来源分组划分并生成不可变快照。标杆是否必需由所选质量标准决定，上传文档不会自动生成参考答案。

沿用 OpenAI OAuth 或私有 HTTP 模型连接，目标与优化模型分池管理。调用预算、版本冻结、取消及安全检查点恢复共用持久账本。Replay 是离线处理，不调用大模型。真实账户效果、费用计价与无人值守发布尚未验收，优选仍须人工激活。执行协议见 [任务优化运行与接口](docs/16-任务优化运行与接口.md)，当前实现及验收范围以 [实施状态与验收](docs/09-实施状态与验收.md) 为准。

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

## 准备并优化提示词

1. **数据准备**：导入输入文档或 JSON/JSONL；已有配对标杆时选择“输入与标杆已配对”。导入后可追加输入、补充单条标杆，或将标杆文件显式配对到已有输入。在阅读区检查内容后，选择自动按来源分组划分或保留已有划分，再确认数据。
2. **目标与标准**：填写任务目标，选择非空输出、字符范围、标杆一致性、语义质量等当前支持的标准，或复用已有评估版本。只有引用标杆的指标才检查相应标杆是否齐全；问题项可返回定位样本。初始提示词可自动生成、选择已有版本或直接填写。
3. **优化**：检查数据、质量标准、目标模型和调用上限，开始优化。首次使用先在“设置 → 模型与账户”连接账户或私有 HTTP 服务，配置目标与优化模型；策略、重复次数、停止条件与调用上限在运行设置中调整。界面展示执行阶段与实际调用消耗，允许离开页面后返回。
4. **结果复核**：查看提示词变化、质量维度和逐样本结果。执行完成与改善结论分别显示；证据不足或比较无效不会显示为优化成功。满足复核条件时由用户决定是否采用，版本切换仍使用服务端条件更新。

数据确认至少需要 3 个独立来源组，才能形成优化、验证和测试划分。同源或完全相同输入不会分到不同划分。追加输入或更新标杆后，当前方案需要重新确认数据和标准；已经启动的实验继续使用自己的冻结版本。

顶部显示草稿“保存中／已保存／未保存”。数据选择、目标、质量标准草稿、初始提示词与运行设置随项目保存；页面切换不要求重新选择。多页面同时修改发生冲突时保留本地草稿，提供导出和重新载入入口。尚未提交的文件选择与导入弹窗内容不属于已保存方案。

可显式导入 [文章功能样本](examples/articles.jsonl) 或 [JSON 字段功能样本](examples/json-fields.jsonl)。文章样例包含 12 条项目编写数据，原有划分各 4 条。`article-004` 的目标关键词故意包含文章不支持的内容，用于检查规则扣分，不作为质量真值。其他参考摘要也未经过独立人工校准。此样本规模只适合功能验收。

原生导入格式：

```json
{"id":"article-001","input":{"article":"正文"},"target":{"summary":"参考摘要","keywords":["关键词"]},"split":"optimization","group_key":"source-001","metadata":{"genre":"工艺"}}
```

纯输入 JSON 可只提供命名字段对象，例如 `{"input":{"article":"正文","context":{"language":"zh"}}}`；标杆留空不等于输入缺失。分离的 JSON 标杆通过 `sample_id` 与已有输入关联，文档标杆在界面逐个选择对应输入及写入字段，不按文件顺序猜测关系。

需要离线检查执行器时，可在“设置 → 运行记录”选择已确认快照、初始流程、提示词与 `Replay`，检查节点终态、指标分母和报告。高级工作流位于设置中，支持 HTTP 请求、单请求测试、请求串联与 Rhai 脚本；无 Agent 节点的流程无需选择模型连接器。使用现有默认关键词规则时，缺少关键词参考仍会使对应质量指标不可用。

完整请求、SSE 和 HTTP Agent 协议见 [API 契约](docs/08-API契约.md)，文档与高级流程见 [文档导入与 HTTP 工作流](docs/12-文档导入与HTTP工作流.md)。[examples/summary-workflow.json](examples/summary-workflow.json) 可直接作为保存流程版本接口的请求体。通用 HTTP Agent 与离线 Replay 的来源必须在连接器配置和报告中区分；未配置真实服务时不产生真实模型结果。

## 模型评分与自动优化

1. 在“设置 → 模型与账户”通过 OpenAI OAuth 登录并选择模型，或注册提供项目 HTTP 协议的连接器。业务、评分与候选生成均支持这两类模型连接器。
2. 主工作区在“目标与标准”创建不可变评估版本；需要完整指标、权重或复杂 Schema 时进入设置中的评估配置。
3. 已完成运行可使用另一套件重新评估。原输出和原报告保持不变，重评不请求业务 Agent。
4. 数据与标准确认后，从“优化”页检查并启动；启动前自动预检，失败显示具体原因。初始提示词可以留空。原有基线驱动入口保留在高级实验记录中。
5. 会话生成上下文只包含优化集；验证集用于选择，最终测试集在停止后单独执行。结果只进入人工复核，激活与回滚仍执行版本条件更新。

评分器返回 `output:{score,reason,evidence}`，生成器返回 `output:{content,change_reason}`。完整字段、状态及边界见 [模型评分与自动优化](docs/10-模型评分与自动优化.md)。接口支持不代表已验证某一厂商的真实质量或计费。

OpenAI OAuth 的登录、模型选择、凭证存储及公开 API 协议见 [OpenAI OAuth](docs/11-OpenAI-OAuth.md)。浏览器授权由使用者完成，自动化测试不会消耗真实模型额度。

### 使用 OpenAI OAuth

更新代码后先停止原服务，再在项目根目录执行 `npm.cmd start`；开发模式使用 `npm.cmd run dev`。仅刷新浏览器不会更新已运行的 Rust 后端。

进入「设置 → 模型与账户 → Continue with ChatGPT → 继续登录」，在 OpenAI 页面授权后返回。新建 `OpenAI OAuth` 连接器，选择账户模型目录中的模型，再将该连接器用于运行、评分或候选生成。无需填写 API Key，也不读取现有 Codex 登录凭证。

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

### DeepSeek / Qwen 模型 API

在“设置 → 模型与账户 → 新建模型配置”选择“模型 API”，选择服务商并填写模型 ID。API 地址为完整 Chat Completions 地址；Qwen 默认使用北京区域，可按账户区域修改。在“API 密钥”密码框填写密钥；获取列表时临时使用，点击创建后由后端独立保存，Windows 使用当前用户 DPAPI 加密。配置和历史快照只保存凭据引用，不回显密钥。旧环境变量配置仍兼容。模型 ID 按服务商账户实际可用模型填写，不预设可用性。

协议参考：[DeepSeek](https://api-docs.deepseek.com/api/create-chat-completion/)、[Qwen](https://www.alibabacloud.com/help/en/model-studio/compatibility-of-openai-with-dashscope)。当前适配非流式文本 Chat Completions；评分与提示词生成要求返回纯 JSON 对象。原 `private_http` 配置继续使用自定义 Agent 请求协议，不自动迁移历史配置。

模型 API 配置支持“获取模型列表”：后端将 API 地址末尾的 `/chat/completions` 替换为 `/models`，使用填写的密钥执行 GET 请求，不创建模型配置或发起推理。成功后可从列表选取模型 ID，也可手动输入；目录返回不代表该模型一定支持当前文本调用或具有调用权限。接口不支持、鉴权失败或列表为空时不填充虚构模型。参考 [DeepSeek 模型列表接口](https://api-docs.deepseek.com/zh-cn/api/list-models/)。
