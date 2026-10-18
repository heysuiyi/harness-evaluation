# 文档导入与 HTTP 工作流

更新日期：2026-10-19。本篇扩展第 08 篇基础契约；第 01 至 07 篇仍是原始规划。接口前缀为 `/api/v1`，默认项目为 `local`。

## 文档导入

数据集页面支持多选上传 Word（`.docx`、`.doc`）、Markdown（`.md`、`.markdown`）和 TXT；`.docs` 作为 Word 扩展别名，仅在文件内容确实是 DOC 或 DOCX 时接受。每个文件生成一个样本，不按行或标题自动拆分。导入方式可以切换到原有 JSONL，继续使用扁平字段映射。

`POST /projects/local/dataset-imports`：

```json
{
  "name": "文章",
  "split": "optimization",
  "documents": [
    {"name": "article.txt", "content_base64": "5q2j5paH"}
  ]
}
```

`documents` 与 `jsonl` 互斥。`split` 可选 `optimization`、`validation`、`test`，默认 `optimization`。返回 201 与数据集摘要。损坏、空白、不支持、超限或解析失败的任一文件会使整批失败，不写入部分数据。Word 使用纯 Rust 解析，不依赖本机安装 Office，不执行宏或文档内命令；只提取可读取的正文和表格文本，不保留排版、图片或执行 OCR。加密文件拒绝导入。

TXT 与 Markdown 接受 UTF-8（可带 BOM）或带 BOM 的 UTF-16LE/BE；统一换行为 LF。Markdown 原文作为正文保存，不执行 HTML 或脚本。每批 1–100 个文件；单文件 4 MiB、整批原文件 6 MiB、提取正文 500 KB。DOCX 包最多 256 项、解压总大小最多 16 MiB；上传 API 请求体总上限仍为 10 MiB（含 Base64 和 JSON）。

生成的样本为：

```json
{
  "id": "自动生成的 UUID",
  "input": {"article": "正文"},
  "target": {},
  "split": "optimization",
  "group_key": "document-源文件SHA256",
  "metadata": {
    "original_filename": "article.txt",
    "source_format": "txt",
    "source_bytes": 6,
    "source_hash": "源文件SHA256",
    "reference_status": "missing"
  }
}
```

源文件名仅作数据，不作为宿主路径。相同原始文件具有相同来源分组。参考答案不会从原文伪造；需要关键词或摘要参考的评分仍按已有缺失规则标记不可用。需要参考数据时使用带 `target` 的 JSONL。快照仍冻结解析后的样本，后续导入不改变历史运行。

## HTTP 请求节点

工作流页面可添加 HTTP 请求、数据脚本或原有 Agent／内置脚本节点，编辑依赖与输入来源并保存不可变新版本；高级 JSON 编辑仍可用。纯 HTTP／脚本流程启动时不要求模型连接器或提示词。包含 Agent 的流程仍使用原有模型配置。

`POST /projects/local/workflows` 接受 `{name,nodes,edges,output_node}`，在同一事务中创建工作流和第一个版本，返回 201 与包含 `versions` 的工作流。后续继续使用 `POST /workflows/{id}/versions` 保存新版本，两种入口共享 DAG、节点和提示词引用校验。

```json
{
  "id": "fetch",
  "type": "http",
  "method": "POST",
  "url": "http://127.0.0.1:8080/tasks",
  "query": {"mode": "sync"},
  "headers": {"Content-Type": "application/json"},
  "body": {"article": "{{sample.input.article}}"},
  "timeout_ms": 30000,
  "secret_env": "SERVICE_TOKEN"
}
```

支持 GET、POST、PUT、PATCH、DELETE、HEAD。正文为对象／数组／数字／布尔值时发送 JSON，为字符串时发送原文，为 `null` 或缺省时不发送正文。URL 仅支持 HTTP/HTTPS，允许查询参数，禁止用户名、密码和片段；不自动跟随重定向。`query` 和 `headers` 各最多 100 项，值为字符串。超时范围 100–120000 ms，默认 30000 ms。请求正文与响应正文各最多 2 MiB。

鉴权使用 `secret_env` 引用后端环境变量，并发送 Bearer 头。配置不接受明文 Authorization、Cookie 或常见 API Key 鉴权头；响应中的敏感头和所用密钥会脱敏。浏览器只填写变量名，密钥由使用者配置在后端环境中。

默认节点输出为：

```json
{"status": 200, "headers": {"content-type": "application/json"}, "body": {"id": 42}}
```

JSON 响应解析为 JSON，其他响应保留文本。可用 `response_path`（如 `body.id`、`body.items.0`）选取节点输出；原始响应包另行保留。非 2xx、超时、传输错误、超限、缺少变量或响应路径均产生节点失败。HTTP 节点只允许一次尝试，`max_attempts` 只能为 1，避免重复外部操作。取消后不启动下游；服务重启不会盲目重发结果未知的在途 HTTP 请求。

## 数据绑定与脚本

`input_from` 指定直接上游节点，必须有对应显式依赖边。无 `input_from` 时，`input` 为样本输入。HTTP 模板支持：

| 表达式 | 内容 |
| --- | --- |
| `{{sample.input.article}}` | 当前样本输入字段 |
| `{{input}}`、`{{input.id}}` | 当前节点输入或字段 |
| `{{nodes.fetch.output.body.id}}` | 显式依赖祖先节点的输出 |

完整变量保留 JSON 类型；嵌入其他文字的变量转为字符串。模板只解析配置一次，变量值中的模板或命令按普通数据处理，不递归执行。不能访问样本 `target`，不能引用自身、后继或无依赖关系的节点。

数据脚本节点使用 Rhai：

```json
{
  "id": "transform",
  "type": "script",
  "operation": "rhai",
  "input_from": "fetch",
  "code": "let article = sample.input.article; article.trim(); #{ request_id: input.body.id, text: article }"
}
```

脚本作用域包含只读的 `input`、仅含 `input` 的 `sample`、可用祖先输出 `nodes`；先用局部变量复制需要转换的字段，再清洗或组合，最后一个表达式作为 JSON 输出。Rhai 的 `trim()` 修改局部字符串本身，不将它的返回值作为正文。脚本代码随流程版本和运行清单冻结。每次执行启动独立子进程，清空继承环境并使用独立临时目录；不注册文件、网络、环境或进程访问接口，禁用 import、export、eval。限制脚本代码 50000 字节、输入 2 MiB、输出 1 MiB、10 万操作、调用深度、字符串／数组／映射规模，父进程在 2 秒超时后终止子进程。

Windows 额外使用 Job Object 限制单进程内存 128 MiB、用户 CPU 时间 2 秒，并在父进程关闭限制句柄时终止脚本。其他平台仅有语言和墙时限制。这些约束不构成完整多租户安全沙箱；当前仍仅面向本机单用户运行。现有 `clean_text`、`validate` 内置处理仍可使用。

完整的 POST → 脚本 → PUT 配置见 [示例](../examples/http-workflow.json)。示例要求本地服务 `POST /requests` 返回 JSON 对象 `{ "id": ... }`；使用前修改服务地址与相应字段。

## 单请求调试

工作流编辑器选中 HTTP 节点后可以设置调试输入与前置输出，点击发送查看状态码、耗时、响应头、正文和标准输出。测试会真实发送当前请求配置，不创建测评运行或虚构模型调用。

`POST /projects/local/http-requests/test`：

```json
{
  "node": {"id":"fetch","type":"http","method":"GET","url":"http://127.0.0.1:8080/tasks"},
  "input": {},
  "sample_input": {"article":"正文"},
  "outputs": {"earlier":{"body":{"id":42}}}
}
```

`outputs` 以节点 ID 为键，对应已有节点输出本身。响应 `{output,response:{status,headers,body},duration_ms,error}`；合法请求配置即使 HTTP 失败也返回 200 与 `error`，配置非法返回 422。调试不执行整个工作流，也不自动运行前置节点。

## 运行与评估边界

数据快照、HTTP 配置、脚本代码、依赖、选定提示词及评估套件都进入冻结运行清单。节点的尝试与原始响应持久化，失败样本仍进入应执行分母。

含 HTTP 节点的流程支持普通运行、诊断和保存产物重评；暂不允许进入提示词候选优化会话，以免外层循环隐含重放有副作用的请求。运行列表摘要增加 `prompt_optimizable`，优化页面据此过滤基线。普通 HTTP 调用不冒充模型调用，未知费用仍为 `null`；本次不代表真实模型质量或 P4 完整验收。
