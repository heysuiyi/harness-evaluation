# 本地实现 API 契约

实现基线：2026-10-18。`/api/v1` 为前缀；默认项目 `local`。成功响应直接返回对象或数组；错误为 `{ "error": { "code": "...", "message": "..." } }`。所有时间为 ISO 8601 UTC。未知费用使用 `null`。

本篇记录首轮基础契约；评估套件、模型评分、重评和自动模式的新增字段及接口以 [第 10 篇](10-模型评分与自动优化.md) 为准。手动候选请求继续兼容。

OpenAI OAuth 授权、模型目录及 `openai_oauth` 连接器配置见 [第 11 篇](11-OpenAI-OAuth.md)。此类型与 `private_http` 均支持业务、评分和候选生成。

2026-10-19 新增文档导入、工作流创建、通用 HTTP 请求节点、单请求调试和独立 Rhai 脚本。新增字段与执行规则见 [第 12 篇](12-文档导入与HTTP工作流.md)；旧 JSONL、HTTP Agent 协议继续兼容。没有 Agent 节点的运行可省略 `prompt_version_id`、`connector_id`。

## 数据结构

```ts
type Split = 'optimization' | 'validation' | 'test';
type Sample = {
  id: string;
  input: Record<string, unknown>;
  target: Record<string, unknown>;
  split: Split;
  group_key: string;
  metadata: Record<string, unknown>;
};
type Dataset = { id: string; name: string; sample_count: number; created_at: string };
type Snapshot = { id: string; dataset_id: string; sample_count: number; hash: string; created_at: string };
type DatasetDetail = Dataset & { samples: Sample[]; snapshots: Snapshot[] };
type PromptVersion = { id: string; number: number; content: string; parent_id: string | null; change_reason: string; created_at: string };
type Prompt = { id: string; name: string; current_version_id: string; versions: PromptVersion[] };
type WorkflowNode = {
  id: string;
  type: 'script' | 'agent';
  operation?: 'clean_text' | 'outline' | 'summary' | 'validate';
  prompt_id?: string;
  input_from?: string;
};
type WorkflowVersion = { id: string; number: number; nodes: WorkflowNode[]; edges: [string, string][]; output_node: string; hash: string; created_at: string };
type Workflow = { id: string; name: string; versions: WorkflowVersion[] };
type Connector = { id: string; name: string; type: 'replay' | 'private_http' | 'openai_oauth'; accepts_prompt: boolean; endpoint?: string; response_path?: string; secret_env?: string | null; account_id?: string; model?: string; timeout_ms?: number };
type RunStatus = 'queued' | 'running' | 'evaluating' | 'completed' | 'failed' | 'cancelling' | 'cancelled';
type Metric = { key: string; value: number | null; numerator: number; denominator: number; missing_count: number };
type Run = {
  id: string; kind: string; status: RunStatus;
  snapshot_id: string; workflow_version_id: string; prompt_version_id: string; connector_id: string;
  total: number; processed: number; succeeded: number; failed: number;
  score: number | null; cost: number | null; created_at: string; finished_at: string | null;
  revision: number; event_cursor: number;
  evaluation_validity?: 'valid' | 'unavailable_missing_reference';
};
type NodeResult = { node_id: string; status: string; output: unknown; error: string | null; duration_ms: number; attempts: unknown[] };
type SampleResult = { sample_id: string; split: Split; status: string; input: unknown; target: unknown; output: unknown; score: number | null; nodes: NodeResult[]; metrics: Metric[]; error: string | null };
type RunDetail = Run & { samples: SampleResult[]; metrics: Metric[]; manifest: Record<string, unknown>; error?: string | null; split_metrics?: Record<Split, {sample_count:number; score:number|null}> };
type Overview = { dataset_count: number; sample_count: number; run_count: number; active_runs: number; prompt_count: number; latest_score: number | null; recent_runs: Run[] };
type OptimizationSession = {
  id: string; baseline_run_id: string; candidate_version_id: string;
  candidate_run_id: string | null; status: string; max_rounds: number; max_calls: number;
  calls_used: number; min_improvement: number; improvement: number | null;
  decision: string | null; decision_reason: string | null; created_at: string;
  calls_reserved: number; automatic_activation: false;
  mode: 'manual_candidate_validation';
  comparison_split?: 'validation' | 'optimization';
  paired_differences?: {sample_id:string; group_key:string; difference:number|null}[];
};
```

运行详情包含每个样本的节点与评估结果。原始响应与规范化输出分别持久化，报告中须可追溯。`score` 为 0–100；失败样本计入总分分母。未执行、不可用不能显示为已通过。

## 接口

| 方法 | 路径 | 请求或响应 |
| --- | --- | --- |
| GET | `/health` | `{ status: 'ok', version: string }` |
| GET | `/projects` | 项目数组 |
| GET | `/projects/local/overview` | `Overview` |
| GET | `/projects/local/datasets` | `Dataset[]` |
| POST | `/projects/local/dataset-imports` | `{name,jsonl,field_mapping?}` → `Dataset`，201 |
| GET | `/datasets/{id}` | `DatasetDetail` |
| POST | `/datasets/{id}/snapshots` | `{}` → `Snapshot`，201 |
| GET | `/projects/local/prompts` | `Prompt[]` |
| POST | `/prompts/{id}/versions` | `{content,change_reason,parent_id?}` → `PromptVersion`，201 |
| POST | `/prompts/{id}/activations` | `{version_id,expected_current_version_id,reason}` → `Prompt`，409 表示版本冲突 |
| GET | `/projects/local/workflows` | `Workflow[]` |
| POST | `/workflows/{id}/versions` | `{nodes,edges,output_node}` → `WorkflowVersion`，201 |
| GET | `/projects/local/connectors` | `Connector[]` |
| POST | `/projects/local/connectors` | `{name,type:'private_http',endpoint,response_path?,secret_env?,timeout_ms?}` → `Connector`，201 |
| POST | `/projects/local/connectors` | `{name,type:'openai_oauth',account_id,model,timeout_ms?}` → `Connector`，201；须已登录绑定账户 |
| GET | `/openai/oauth` | 账户及授权状态，不返回令牌或授权 URL |
| POST | `/openai/oauth/login` | `{}` → `{login_id,auth_url,status,expires_at}` |
| POST | `/openai/oauth/login/{id}/cancel` | `{}` → 当前授权状态 |
| POST | `/openai/oauth/logout` | `{}` → 当前状态及 `revocation_confirmed` |
| GET | `/openai/models?account_id=…` | 当前账户模型目录 `[{id,display_name}]` |
| GET | `/projects/local/runs` | `Run[]` |
| POST | `/projects/local/runs` | `{snapshot_id,workflow_version_id,prompt_version_id,connector_id,kind?}` → `Run`，202 |
| GET | `/runs/{id}` | `RunDetail` |
| POST | `/runs/{id}/cancel` | `{}` → `Run` |
| GET | `/runs/{id}/events?cursor={id}` | SSE，支持 `Last-Event-ID` |
| GET | `/runs/{id}/report` | JSON 报告，可供下载 |
| GET | `/projects/local/optimization-sessions` | `OptimizationSession[]` |
| POST | `/projects/local/optimization-sessions` | `{baseline_run_id,candidate_version_id,max_rounds,max_calls,min_improvement}` → `OptimizationSession`，202 |
| GET | `/optimization-sessions/{id}` | `OptimizationSession` |
| POST | `/optimization-sessions/{id}/cancel` | `{}` → `OptimizationSession` |

创建运行和候选验证会话支持 `Idempotency-Key`；同键同内容返回原资源，同键不同内容返回 409。

SSE 使用 `event: run`，`id` 为持久事件编号，`data` 为 `{run_id,revision,status,processed,total,succeeded,failed}`。客户端以服务端快照为准，收到事件后查询详情；断线后有限频率轮询。终态订阅可结束，刷新不取消运行。

## 导入与执行

JSONL 每行一个样本：

```json
{"id":"article-001","input":{"article":"正文"},"target":{"summary":"人工参考摘要","keywords":["关键词"]},"split":"optimization","group_key":"source-001","metadata":{"genre":"科普"}}
```

默认 `split=optimization`，`group_key=id`；同一 group_key 不允许跨划分。重复 id、空 article、非法 split、非法 JSON 必须整批拒绝，不能部分静默导入。字段映射格式为 `{article:'source_field',summary:'reference_field',keywords:'keywords_field'}`，仅用于扁平来源数据；原生格式无需映射。

内置离线连接器 `replay` 仅依据输入执行确定性文本处理，不读取参考答案生成输出，不声称调用模型。内置提示词与工作流提供可执行初始版本。演示数据由使用者显式导入，不自动填充虚构运行。

通用 HTTP 请求为 `{run_id,sample_id,node_id,input,prompt,operation,idempotency_key}`。`response_path` 为无执行能力的点分字段访问路径，默认 `output`。鉴权只使用后端 `secret_env` 指向的环境变量，前端不提交或存储密钥。错误信息不得泄露该变量的值。

HTTP 超时范围为 100–120000 ms，响应正文上限 2 MB。端点不接受 URL 用户名、密码、查询参数或片段。默认提示词变量为 `{{article}}`，字段访问不具备代码执行能力。内置规则包括非空、1–600 字符长度、词面关键词覆盖率以及样本成功率；并不提供语义事实核验。缺少关键词参考时综合质量分为 `null`，`evaluation_validity=unavailable_missing_reference`。

候选验证冻结基线快照、流程、连接器、评分口径，只替换指定提示词版本；不能用固定增分或复制参考答案冒充优化。预算使用调用次数，覆盖完整 DAG、评分与自动模式的生成调用。样本不足或缺少独立验证/测试证据时禁止无人值守激活。

手动模式为单个人工候选验证，页面提交 `max_rounds:1`。Replay 的 `accepts_prompt=false`，禁止创建提示词优化会话；通用 HTTP 与 OpenAI OAuth 连接器为 `true`。同一提示词映射多个 Agent 节点时拒绝歧义目标。每轮候选执行只包含优化集和验证集，预算按全部 Agent 节点及重试上限和评分预留，最终按持久化的模型调用尝试账本结算；鉴权失败或发送前取消也可能计入尝试，不等于供应商计费请求数。比较保留逐样本配对差异；有验证集时以验证集作决策，无验证集时仅作探索比较。改善达标也只返回 `review_required`，不自动激活。自动模式停止后单独执行最终测试，结果不会回喂生成器。
