# OpenAI OAuth

本地工作台通过 OpenAI 官方 Sign in with ChatGPT 公共客户端流程授权，使用 ChatGPT 方案权限调用公开 Responses API。此实现独立于本机 Codex 登录，不读取 Codex 凭证缓存，也不要求 API Key。

## 操作

更新代码后，应在原终端停止旧服务，再从项目根目录启动：

```powershell
npm.cmd start
```

开发模式使用 `npm.cmd run dev`。浏览器默认访问单服务的 `http://127.0.0.1:3001` 或开发模式的 `http://127.0.0.1:5173`。健康接口 `/api/v1/health` 的 `capabilities.openai_oauth` 应为 `true`；若新接口返回 404，先确认访问的是新启动的后端。

1. 启动工作台，进入「连接器」，点击 `Continue with ChatGPT`，再点击「继续登录」。
2. 在 OpenAI 官方页面完成登录与授权，返回工作台查看账户状态。
3. 新建连接器时选择 `OpenAI OAuth`，从该账户实时模型目录选择模型并保存。
4. 运行、模型评分套件及自动优化器均可选择此连接器。运行绑定账户标识和模型，历史配置不会随登录状态变化。当前只支持一个活动注册账户，退出后再次登录复用原注册，不提供多账户切换入口。

授权有效期为 10 分钟。取消或过期后重新发起登录；刷新页面会保留后端待授权状态，但不会恢复原授权链接，此时点击「重新登录」生成新入口，旧尝试作废。

浏览器授权必须由账户使用者完成。自动化验收不登录真实账户、不发送真实模型请求；实际可用模型、额度、业务质量需要登录后验证。

## 协议

| 接口 | 用途 |
| --- | --- |
| `GET /api/v1/openai/oauth` | 公开账户及登录状态，不含令牌或授权 URL |
| `POST /api/v1/openai/oauth/login` | 启动登录；返回 `login_id`、`auth_url`、状态及截止时间 |
| `POST /api/v1/openai/oauth/login/{id}/cancel` | 取消该次授权 |
| `POST /api/v1/openai/oauth/logout` | 清除本地凭证并尝试撤销远端可续期授权 |
| `GET /api/v1/openai/models?account_id=…` | 请求当前账户模型目录，返回 `[{id,display_name}]` |

所有 POST 使用 `Content-Type: application/json` 和 JSON 请求体；登录、取消、退出使用 `{}`。

状态接口示例（未登录）：

```json
{"status":"disconnected","account":null,"login":null,"error":null}
```

顶层 `status` 为 `disconnected`、`pending`、`connected` 或 `error`。`login.status` 还可能为 `verifying`、`completed`、`cancelled`、`expired` 或 `error`。`expires_at` 使用 RFC 3339 时间；`account.id` 是工作台生成的绑定标识，不是邮箱。重新授权尚未验证完成时，原有效账户可以保留在 `account` 中；退出后该字段为 `null`。这些接口的成功响应设置 `Cache-Control: no-store`。

新建连接器使用现有 `POST /api/v1/projects/local/connectors`：

```json
{"type":"openai_oauth","name":"ChatGPT","account_id":"已登录账户标识","model":"模型目录返回的 id","timeout_ms":120000}
```

端点、访问令牌、刷新令牌及 API Key 不能通过此配置提交。业务执行、评分与候选生成共用模型调用入口，继续使用既有尝试、产物、控制调用及次数预算记录。

## 授权与存储

首次授权使用官方动态客户端注册。每次登录生成独立的 state、OIDC nonce 和 PKCE verifier，回调监听 `127.0.0.1` 随机端口的 `/auth/callback`，授权与换码保持同一个精确 URI。换码后校验 ID Token 签名、发行者、受众、有效期、nonce 和账户身份，再验证 ChatGPT 方案所需授权范围。

凭证只由后端管理，放在数据目录 `.credentials/` 下的独立文件，不进入 SQLite、运行配置、报告、前端存储或日志。Windows 使用当前用户 DPAPI 加密；Unix 使用目录与文件权限限制。已验证账户保存其 issued client ID，用于再次登录。访问令牌临近过期时串行刷新并保存替换凭证。

具体文件为 `<HARNESS_DATA_DIR>/.credentials/openai-oauth.bin`。Windows 凭证绑定当前系统用户，不应通过复制该文件为另一用户配置登录。该目录已加入忽略规则，不应提交到版本库。Unix 文件采用权限保护，不等同于磁盘加密。

刷新请求在发送前记录持久状态，调用方超时或取消不会中止已发出的令牌轮换与保存。刷新结果未知、服务在轮换期间重启或保存失败时，停止复用旧刷新令牌并要求重新登录。推理在取得令牌后再次核对账户和任务状态，已取消的运行、评分或优化会话不再发出新推理请求。

退出会停止后续使用凭证。若远端撤销未确认，接口返回 `revocation_confirmed:false`；使用者可在 ChatGPT 设置中断开该应用。

## 推理边界

- 固定使用 `https://api.openai.com/v1/models` 和 `https://api.openai.com/v1/responses`，不请求 ChatGPT 私有后端。
- Responses 请求设置 `stream:true`、`store:false`，使用 `input` 数组与 `instructions`；不提供工具执行能力。
- 仅收到有效 `response.completed` 才判成功；失败、不完整、断流、响应超限、授权失效均保留错误。未知结果不自动重新发送。
- 评分与候选生成要求返回纯 JSON 对象，后续沿用既有严格字段验证。普通业务输出保存为文本。
- 模型调用保留响应 ID、请求 ID、使用量与原始响应。未建立货币计价，费用保持 `null` 和 `unknown`。
- 本地回环服务和单用户账户管理属于当前范围；团队身份、远程托管及多账户切换不属于本轮。

## 异常处理

| 现象 | 处理 |
| --- | --- |
| OAuth 接口 404、页面无登录入口 | 重新构建并启动后端，检查实际访问端口与健康接口能力字段 |
| 登录取消、拒绝或超时 | 返回连接器页，重新发起登录；不要重用旧回调或授权码 |
| 账户未连接、绑定账户不匹配 | 先完成原注册账户的授权；不要修改历史运行中的账户标识 |
| 模型目录请求失败或为空 | 查看错误并刷新模型目录；不使用预设模型名称替代账户目录，不据目录存在推断推理一定获准 |
| 授权刷新失败或结果未知 | 重新登录，不手动复制令牌或反复发送旧刷新令牌 |
| OpenAI 返回额度或权限错误 | 检查该账户、工作区授权及 ChatGPT 使用额度；错误结果保留在调用记录中 |
| 推理断流、超时或未完成 | 保留失败或结果未知证据；确认情况后显式创建新运行，不自动重复原请求 |
| 本地已退出但远端撤销未确认 | 在 ChatGPT 设置中断开该应用授权 |

## 真实账户验收

以下项目尚待使用者完成真实授权后验证。本地模拟测试通过不能替代这些验收，也不能证明真实模型收益。

1. 完成官方页面授权，确认工作台显示连接账户，且模型列表来自该账户的实时目录。
2. 用少量独立样本创建普通运行，检查文本输出、请求/响应标识和用量记录；确认报告没有凭证内容。
3. 创建模型评分套件，检查逐样本分数、理由、证据与范围；评分器失败时应记不可用，原有报告保持不变。
4. 对已保存输出执行重评，确认没有重新调用业务模型。
5. 选择包含优化、验证和测试划分的数据快照，以有限轮数和调用预算启动自动优化，检查候选、逐轮差异、独立测试及人工复核状态。
6. 验证取消后停止新增推理请求；退出账户后新建运行应被拒绝，重新授权后才恢复使用。

此流程会消耗真实账户额度。当前仅限制调用次数，未实现货币预算；应先完成单次运行验收，再扩大样本量。验收记录应包含代码版本、模型、数据与提示词版本、评估套件、执行时间、终态和异常，费用未知时保留 `null`。

## 已完成的本地验证

2026-10-18 已通过前端构建、56 项 Rust 测试和 24 项 HTTP 端到端验收。浏览器验证了登录入口、截止时间、取消、刷新后重新登录，以及未授权时禁用模型连接器创建；没有执行真实账户授权或真实推理。完整记录见 [实施状态与验收](09-实施状态与验收.md)。本次文档更新未重新执行上述代码测试。

## 官方依据

- [注册与登录](https://developers.openai.com/siwc/token-sharing-open-source/sign-in)
- [账户与会话](https://developers.openai.com/siwc/token-sharing-open-source/profiles-and-sessions)
- [模型与推理](https://developers.openai.com/siwc/token-sharing-open-source/models-and-inference)
- [预览限制](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations)

协议核对日期：2026-10-18。官方当前将 ChatGPT 方案调用列为预览能力，实际授权和推理受账户、工作区与服务端权限约束。
