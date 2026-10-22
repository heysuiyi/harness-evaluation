import { useWorkspace } from "./workspace/WorkspaceContext";
import { useEffect, useState } from "react";
import { ArrowDown, ArrowUp, Check, GitBranch, Plus, Save, Send, Trash2 } from "lucide-react";
import { dateTime, message, post, projectPath, stringify } from "../api/client";
import { useResource } from "../api/useResource";
import { useUnsavedDraft } from "../api/useUnsavedDraft";
import type { HttpRequestTest, Prompt, Workflow, WorkflowNode, WorkflowVersion } from "../api/types";
import { Empty, ErrorNotice, Field, Loading, Modal, PageHeader, Panel } from "../components/ui";

type Configuration = Pick<WorkflowVersion, "nodes" | "edges" | "output_node">;
const operations: Record<NonNullable<WorkflowNode["operation"]>, string> = {
  rhai: "Rhai 脚本", clean_text: "清理文本", outline: "提纲", summary: "摘要", validate: "校验",
};
const nodeType = (node: WorkflowNode) => node.type === "http" ? "HTTP 请求" : node.type === "agent" ? "模型节点" : operations[node.operation ?? "clean_text"];

function parseConfig(value: string): Configuration {
  const parsed = JSON.parse(value);
  if (!parsed || !Array.isArray(parsed.nodes) || !Array.isArray(parsed.edges) || typeof parsed.output_node !== "string")
    throw new Error("配置必须包含 nodes、edges、output_node");
  if (parsed.nodes.some((node: unknown) => !node || typeof node !== "object" || typeof (node as WorkflowNode).id !== "string"))
    throw new Error("每个节点必须包含节点 ID");
  if (parsed.edges.some((edge: unknown) => !Array.isArray(edge) || edge.length !== 2 || edge.some((id) => typeof id !== "string")))
    throw new Error("每条连线必须包含两个节点 ID");
  return parsed;
}

function chain(nodes: WorkflowNode[]): Configuration {
  return {
    nodes: nodes.map((node, index) => ({ ...node, input_from: index ? nodes[index - 1].id : undefined })),
    edges: nodes.slice(1).map((node, index) => [nodes[index].id, node.id]),
    output_node: nodes.at(-1)?.id ?? "",
  };
}

function KeyValues({ label, value, onChange }: {
  label: string;
  value: Record<string, string>;
  onChange: (value: Record<string, string>) => void;
}) {
  const entries = Object.entries(value);
  const [error, setError] = useState("");
  function update(index: number, key: string, content: string) {
    if (label === "请求头" && ["authorization", "cookie", "proxy-authorization", "api-key", "x-api-key"].includes(key.toLowerCase())) {
      setError("鉴权请配置后端环境变量");
      return;
    }
    if (entries.some(([existing], position) => position !== index && existing === key)) {
      setError(`字段重复：${key || "空名称"}`);
      return;
    }
    setError("");
    onChange(Object.fromEntries(entries.map((entry, position) => position === index ? [key, content] : entry)));
  }
  return <div className="request-key-values">
    <div className="request-section-heading">
      <h3>{label}</h3>
      <button type="button" className="button small" disabled={"" in value} onClick={() => onChange({ ...value, "": "" })}><Plus size={13} />添加</button>
    </div>
    <ErrorNotice>{error}</ErrorNotice>
    {entries.length ? entries.map(([key, content], index) => <div className="request-key-row" key={index}>
      <input aria-label={`${label}名称 ${index + 1}`} value={key} placeholder="名称" onChange={(event) => update(index, event.target.value, content)} />
      <input aria-label={`${label}值 ${index + 1}`} value={content} placeholder="{{input.id}}" onChange={(event) => update(index, key, event.target.value)} />
      <button type="button" className="icon-button" aria-label={`删除${label} ${index + 1}`} onClick={() => onChange(Object.fromEntries(entries.filter((_, position) => position !== index)))}><Trash2 size={15} /></button>
    </div>) : <span className="muted">无</span>}
  </div>;
}

export function WorkflowsPage() {
  const { groupPath } = useWorkspace();
  const workflows = useResource<Workflow[]>(`${groupPath}/workflows`, []);
  const prompts = useResource<Prompt[]>(`${groupPath}/prompts`, []);
  const [workflowId, setWorkflowId] = useState("");
  const workflow = workflows.data.find((item) => item.id === workflowId) ?? workflows.data[0];
  const [versionId, setVersionId] = useState("");
  const [creating, setCreating] = useState("");
  const [createOpen, setCreateOpen] = useState(false);
  const [newName, setNewName] = useState("");
  const version = creating ? undefined : workflow?.versions.find((item) => item.id === versionId) ?? [...(workflow?.versions ?? [])].sort((a, b) => b.number - a.number)[0];
  const [draft, setDraft] = useState("");
  const [original, setOriginal] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [saved, setSaved] = useState(false);
  const [selectedId, setSelectedId] = useState("");
  const [mode, setMode] = useState<"nodes" | "json">("nodes");
  const [requestTab, setRequestTab] = useState("query");
  const [bodyDrafts, setBodyDrafts] = useState<Record<string, string>>({});
  const [bodyModes, setBodyModes] = useState<Record<string, string>>({});
  const [testInput, setTestInput] = useState("{}");
  const [sampleInput, setSampleInput] = useState('{\n  "article": ""\n}');
  const [testOutputs, setTestOutputs] = useState("{}");
  const [testing, setTesting] = useState(false);
  const [testError, setTestError] = useState("");
  const [testResult, setTestResult] = useState<HttpRequestTest | null>(null);
  const [responseTab, setResponseTab] = useState("body");
  let config: Configuration | null = null;
  let configError = "";
  try { if (draft) config = parseConfig(draft); } catch (cause) { configError = message(cause); }
  const bodyErrors = Object.entries(bodyDrafts).flatMap(([id, value]) => {
    try { JSON.parse(value); return []; } catch { return [`${id}：请求体 JSON 无效`]; }
  });
  const dirty = draft !== original || bodyErrors.length > 0;
  useUnsavedDraft(dirty);
  const node = config?.nodes.find((item) => item.id === selectedId) ?? config?.nodes[0];
  const nodeIndex = config?.nodes.findIndex((item) => item.id === node?.id) ?? -1;
  const sequential = !!config && config.edges.length === Math.max(config.nodes.length - 1, 0)
    && config.nodes.every((item, index) => !index || config.edges.some(([from, to]) => from === config?.nodes[index - 1].id && to === item.id));
  const bodyMode = node ? bodyModes[node.id] ?? (node.body === undefined || node.body === null ? "none" : typeof node.body === "string" ? "text" : "json") : "none";

  useEffect(() => {
    if (creating) return;
    const value = version ? stringify({ nodes: version.nodes, edges: version.edges, output_node: version.output_node }) : "";
    setDraft(value); setOriginal(value); setError(""); setSaved(false); setSelectedId("");
    setBodyDrafts({}); setBodyModes({}); setTestResult(null); setTestError("");
  }, [version?.id, creating]);

  function change(next: Configuration) {
    setDraft(stringify(next)); setSaved(false); setError(""); setTestResult(null);
  }
  function updateNode(patch: Partial<WorkflowNode>) {
    if (!config || !node) return;
    change({ ...config, nodes: config.nodes.map((item) => item.id === node.id ? { ...item, ...patch } : item) });
  }
  function selectNode(id: string) {
    if (bodyErrors.length) { setError(bodyErrors.join("；")); return; }
    setSelectedId(id); setTestResult(null); setTestError("");
  }
  function addNode(type: "http" | "script") {
    if (!config || bodyErrors.length) return;
    let index = config.nodes.length + 1;
    while (config.nodes.some((item) => item.id === `${type}-${index}`)) index++;
    const id = `${type}-${index}`;
    const next: WorkflowNode = type === "http"
      ? { id, type, method: "GET", url: "", headers: {}, query: {}, timeout_ms: 30000, max_attempts: 1 }
      : { id, type, operation: "rhai", code: "input" };
    const previous = config.output_node || config.nodes.at(-1)?.id;
    if (previous) next.input_from = previous;
    change({ nodes: [...config.nodes, next], edges: previous ? [...config.edges, [previous, id]] : config.edges, output_node: id });
    setSelectedId(id);
  }
  function removeNode() {
    if (!config || !node) return;
    const nodes = config.nodes.filter((item) => item.id !== node.id);
    if (sequential) change(chain(nodes));
    else change({ nodes: nodes.map((item) => item.input_from === node.id ? { ...item, input_from: undefined } : item), edges: config.edges.filter((edge) => !edge.includes(node.id)), output_node: config.output_node === node.id ? nodes.at(-1)?.id ?? "" : config.output_node });
    setSelectedId(nodes[Math.min(nodeIndex, nodes.length - 1)]?.id ?? "");
    setBodyDrafts((current) => Object.fromEntries(Object.entries(current).filter(([id]) => id !== node.id)));
  }
  function moveNode(offset: number) {
    if (!config || !node || !sequential) return;
    const nodes = [...config.nodes];
    [nodes[nodeIndex], nodes[nodeIndex + offset]] = [nodes[nodeIndex + offset], nodes[nodeIndex]];
    change(chain(nodes));
  }
  function renameNode(id: string) {
    if (!config || !node) return false;
    if (id === node.id) return true;
    if (!/^[A-Za-z0-9_-]+$/.test(id) || config.nodes.some((item) => item.id === id)) {
      setError("节点 ID 仅支持字母、数字、下划线和连字符，且不能重复"); return false;
    }
    function referencesNode(value: unknown): boolean {
      if (typeof value === "string") return Array.from(value.matchAll(/\{\{([\s\S]*?)\}\}/g)).some((match) => {
        const parts = match[1].trim().split(".");
        return parts[0] === "nodes" && parts[1] === node?.id && parts[2] === "output";
      });
      if (Array.isArray(value)) return value.some(referencesNode);
      if (value && typeof value === "object") return Object.values(value).some(referencesNode);
      return false;
    }
    const httpReferences = config.nodes.some((item) => item.type === "http" && [item.url, item.query, item.headers, item.body].some(referencesNode));
    const scripts = config.nodes.filter((item) => item.operation === "rhai" && /\bnodes\b/.test(item.code ?? ""));
    if (httpReferences || scripts.length) {
      setError(scripts.length
        ? `脚本 ${scripts.map((item) => item.id).join("、")} 使用节点上下文，请在高级 JSON 中同步修改节点 ID 与引用`
        : "节点输出已被请求模板引用，请在高级 JSON 中同步修改节点 ID 与引用");
      return false;
    }
    change({
      nodes: config.nodes.map((item) => ({ ...item, id: item.id === node.id ? id : item.id, input_from: item.input_from === node.id ? id : item.input_from })),
      edges: config.edges.map(([from, to]) => [from === node.id ? id : from, to === node.id ? id : to]),
      output_node: config.output_node === node.id ? id : config.output_node,
    });
    setBodyDrafts((current) => Object.fromEntries(Object.entries(current).map(([key, value]) => [key === node.id ? id : key, value])));
    setBodyModes((current) => Object.fromEntries(Object.entries(current).map(([key, value]) => [key === node.id ? id : key, value])));
    setSelectedId(id);
    return true;
  }
  async function save() {
    if (!workflow && !creating) return;
    setBusy(true); setError(""); setSaved(false);
    try {
      if (bodyErrors.length) throw new Error(bodyErrors.join("；"));
      const config = parseConfig(draft);
      if (creating) {
        const result = await post<Workflow>(`${groupPath}/workflows`, { name: creating, ...config });
        await workflows.refresh(); setWorkflowId(result.id); setVersionId(result.versions[0].id); setCreating("");
      } else if (workflow) {
        const result = await post<WorkflowVersion>(`${groupPath}/workflows/${workflow.id}/versions`, config);
        await workflows.refresh(); setVersionId(result.id);
      }
      setOriginal(draft); setSaved(true);
    } catch (cause) { setError(message(cause)); } finally { setBusy(false); }
  }
  function createWorkflow(event: React.FormEvent) {
    event.preventDefault();
    if (!newName.trim()) return;
    setCreating(newName.trim()); setCreateOpen(false); setSelectedId("request-1");
    setDraft(stringify({ nodes: [{ id: "request-1", type: "http", method: "GET", url: "", headers: {}, query: {}, timeout_ms: 30000, max_attempts: 1 }], edges: [], output_node: "request-1" }));
    setOriginal(""); setBodyDrafts({}); setBodyModes({}); setError(""); setSaved(false); setMode("nodes"); setTestResult(null); setTestError("");
  }
  async function sendRequest() {
    if (!node) return;
    setTesting(true); setTestError(""); setTestResult(null);
    try {
      if (bodyErrors.length) throw new Error(bodyErrors.join("；"));
      const input = JSON.parse(testInput);
      const sample_input = JSON.parse(sampleInput);
      const outputs = JSON.parse(testOutputs);
      if (!sample_input || Array.isArray(sample_input) || typeof sample_input !== "object") throw new Error("样本输入必须为 JSON 对象");
      if (!outputs || Array.isArray(outputs) || typeof outputs !== "object") throw new Error("前置节点输出必须为 JSON 对象");
      const result = await post<HttpRequestTest>(`${projectPath}/http-requests/test`, { node, input, sample_input, outputs });
      setTestResult(result);
    } catch (cause) { setTestError(message(cause)); } finally { setTesting(false); }
  }
  return <>
    <PageHeader title="工作流">
      <button className="button" disabled={busy || testing} onClick={() => {
        if (!dirty || window.confirm("放弃未保存的更改？")) { setNewName(""); setCreateOpen(true); }
      }}><Plus size={15} />新建工作流</button>
      <button className="button primary" onClick={() => void save()} disabled={!dirty || busy || testing || (!workflow && !creating) || !!configError || !!bodyErrors.length}>
        {saved ? <Check size={15} /> : <Save size={15} />}{busy ? "保存中" : creating ? "创建工作流" : "保存新版本"}
      </button>
    </PageHeader>
    <ErrorNotice>{workflows.error || prompts.error || error || configError || bodyErrors.join("；")}</ErrorNotice>
    {workflows.loading ? <Loading /> : !workflow && !creating ? <Panel><Empty>暂无工作流</Empty></Panel> : <fieldset className="workflow-editor-fields" disabled={busy || testing}>
      <div className="selection-bar">
        <Field label="工作流"><select value={creating ? "__new__" : workflow?.id ?? ""} onChange={(event) => {
          if (!dirty || window.confirm("放弃未保存的更改？")) { setCreating(""); setWorkflowId(event.target.value); setVersionId(""); }
        }}>{creating && <option value="__new__">{creating}</option>}{workflows.data.map((item) => <option value={item.id} key={item.id}>{item.name}</option>)}</select></Field>
        <Field label="版本"><select value={version?.id ?? ""} onChange={(event) => {
          if (!dirty || window.confirm("放弃未保存的更改？")) setVersionId(event.target.value);
        }} disabled={!!creating}>{creating ? <option value="">未保存</option> : [...(workflow?.versions ?? [])].sort((a, b) => b.number - a.number).map((item) => <option key={item.id} value={item.id}>v{item.number} · {dateTime(item.created_at)}</option>)}</select></Field>
        <span className={`save-state ${dirty ? "dirty" : ""}`}>{dirty ? "未保存" : saved ? "已保存" : ""}</span>
      </div>
      <Panel title="节点" action={<div className="workflow-actions">
        <button className="button small" disabled={!config || !!bodyErrors.length} onClick={() => addNode("http")}><Plus size={14} />HTTP 请求</button>
        <button className="button small" disabled={!config || !!bodyErrors.length} onClick={() => addNode("script")}><Plus size={14} />脚本</button>
      </div>}>
        <div className="tabs">
          <button className={mode === "nodes" ? "active" : ""} onClick={() => setMode("nodes")}>节点配置</button>
          <button className={mode === "json" ? "active" : ""} onClick={() => {
            if (!bodyErrors.length) setMode("json"); else setError(bodyErrors.join("；"));
          }}>高级 JSON</button>
        </div>
        {mode === "json" ? <textarea className="code-editor workflow-editor" value={draft} onChange={(event) => {
          setDraft(event.target.value); setBodyDrafts({}); setBodyModes({}); setSaved(false); setTestResult(null);
        }} spellCheck={false} aria-label="工作流 JSON 配置" /> : config && <div className="workflow-layout">
          <div className="workflow-node-list">
            {config.nodes.map((item, index) => <button key={item.id} className={`workflow-node-item ${item.id === node?.id ? "selected" : ""}`} onClick={() => selectNode(item.id)}>
              <span className="workflow-node-number">{index + 1}</span><span><strong>{item.id || "未命名"}</strong><small>{nodeType(item)}</small></span>
              {item.id === config.output_node && <span className="workflow-output-tag">输出</span>}
            </button>)}
            {!config.nodes.length && <Empty>暂无节点</Empty>}
            {!!config.nodes.length && <div className="workflow-edge-list mono">{config.edges.map(([from, to], index) => <span key={index}>{from} → {to}</span>)}</div>}
            {!sequential && config.nodes.length > 1 && <button className="button small workflow-chain-button" onClick={() => {
              if (!bodyErrors.length) change(chain(config.nodes));
            }} disabled={!!bodyErrors.length}><GitBranch size={14} />按列表串联</button>}
          </div>
          {node ? <div className="workflow-node-form">
            <div className="request-section-heading"><h3>{nodeType(node)}</h3><div className="workflow-actions">
              <button className="icon-button" disabled={!sequential || nodeIndex < 1 || !!bodyErrors.length} aria-label="上移节点" onClick={() => moveNode(-1)}><ArrowUp size={15} /></button>
              <button className="icon-button" disabled={!sequential || nodeIndex >= config.nodes.length - 1 || !!bodyErrors.length} aria-label="下移节点" onClick={() => moveNode(1)}><ArrowDown size={15} /></button>
              <button className="icon-button text-danger" aria-label="删除节点" onClick={removeNode}><Trash2 size={15} /></button>
            </div></div>
            <div className="form-grid">
              <Field label="节点 ID"><input key={node.id} defaultValue={node.id} onBlur={(event) => {
                if (!renameNode(event.target.value.trim())) event.target.value = node.id;
              }} /></Field>
              <Field label="输入来源"><select value={node.input_from ?? ""} onChange={(event) => {
                const from = event.target.value;
                const edges = from && !config.edges.some(([source, target]) => source === from && target === node.id)
                  ? [...config.edges, [from, node.id] as [string, string]] : config.edges;
                change({ ...config, nodes: config.nodes.map((item) => item.id === node.id ? { ...item, input_from: from || undefined } : item), edges });
              }}><option value="">样本输入</option>{config.nodes.filter((item) => item.id !== node.id).map((item) => <option value={item.id} key={item.id}>{item.id}</option>)}</select></Field>
            </div>
            {node.type === "http" ? <>
              <div className="request-url-row">
                <Field label="方法"><select value={node.method ?? "GET"} onChange={(event) => updateNode({ method: event.target.value as WorkflowNode["method"] })}>{["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD"].map((method) => <option key={method}>{method}</option>)}</select></Field>
                <Field label="请求地址"><input value={node.url ?? ""} onChange={(event) => updateNode({ url: event.target.value })} placeholder="https://example.com/{{input.id}}" /></Field>
                <button className="button primary" disabled={testing || !node.url || !!bodyErrors.length} onClick={() => void sendRequest()}><Send size={14} />{testing ? "发送中" : "发送"}</button>
              </div>
              <div className="tabs request-tabs">{[["query", "参数"], ["headers", "请求头"], ["body", "请求体"], ["options", "设置"]].map(([value, label]) => <button className={requestTab === value ? "active" : ""} onClick={() => setRequestTab(value)} key={value}>{label}</button>)}</div>
              {requestTab === "query" && <KeyValues key={`${node.id}-query`} label="查询参数" value={node.query ?? {}} onChange={(query) => updateNode({ query })} />}
              {requestTab === "headers" && <KeyValues key={`${node.id}-headers`} label="请求头" value={node.headers ?? {}} onChange={(headers) => updateNode({ headers })} />}
              {requestTab === "body" && <div className="request-body-editor">
                <Field label="格式"><select value={bodyMode} onChange={(event) => {
                  const format = event.target.value;
                  setBodyModes((current) => ({ ...current, [node.id]: format }));
                  setBodyDrafts((current) => Object.fromEntries(Object.entries(current).filter(([id]) => id !== node.id)));
                  updateNode({ body: format === "none" ? undefined : format === "text" ? "" : {} });
                }}><option value="none">无</option><option value="json">JSON</option><option value="text">文本</option></select></Field>
                {bodyMode !== "none" && <Field label={bodyMode === "json" ? "请求体 JSON" : "请求体文本"}>
                  <textarea className="code-editor request-body" spellCheck={false} value={bodyMode === "json" ? bodyDrafts[node.id] ?? stringify(node.body ?? {}) : String(node.body ?? "")} onChange={(event) => {
                    const value = event.target.value;
                    if (bodyMode === "text") updateNode({ body: value });
                    else { setBodyDrafts((current) => ({ ...current, [node.id]: value })); try { updateNode({ body: JSON.parse(value) }); } catch { setSaved(false); } }
                  }} />
                </Field>}
                <ErrorNotice>{bodyErrors.join("；")}</ErrorNotice>
              </div>}
              {requestTab === "options" && <div className="form-grid">
                <Field label="响应字段路径"><input value={node.response_path ?? ""} placeholder="body.result" onChange={(event) => updateNode({ response_path: event.target.value })} /></Field>
                <Field label="超时（ms）"><input type="number" min={100} max={120000} value={node.timeout_ms ?? 30000} onChange={(event) => updateNode({ timeout_ms: Number(event.target.value) })} /></Field>
                <Field label="鉴权环境变量"><input value={node.secret_env ?? ""} placeholder="SERVICE_TOKEN" autoComplete="off" onChange={(event) => updateNode({ secret_env: event.target.value || undefined })} /></Field>
              </div>}
            </> : node.type === "script" ? <>
              <Field label="操作"><select value={node.operation ?? "clean_text"} onChange={(event) => updateNode({ operation: event.target.value as WorkflowNode["operation"], code: event.target.value === "rhai" ? node.code ?? "input" : undefined })}>{Object.entries(operations).filter(([key]) => ["clean_text", "validate", "rhai"].includes(key)).map(([value, label]) => <option key={value} value={value}>{label}</option>)}</select></Field>
              {node.operation === "rhai" && <Field label="Rhai 脚本"><textarea className="code-editor request-body" value={node.code ?? ""} onChange={(event) => updateNode({ code: event.target.value })} spellCheck={false} placeholder={'#{ article: input.body.text }'} /></Field>}
            </> : <div className="form-grid">
              <Field label="提示词"><select value={node.prompt_id ?? ""} onChange={(event) => updateNode({ prompt_id: event.target.value || undefined })}><option value="">选择提示词</option>{prompts.data.map((prompt) => <option value={prompt.id} key={prompt.id}>{prompt.name}</option>)}</select></Field>
              <Field label="操作"><select value={node.operation ?? "summary"} onChange={(event) => updateNode({ operation: event.target.value as WorkflowNode["operation"] })}>{Object.entries(operations).filter(([key]) => ["outline", "summary"].includes(key)).map(([value, label]) => <option value={value} key={value}>{label}</option>)}</select></Field>
            </div>}
            <Field label="输出节点"><select value={config.output_node} onChange={(event) => change({ ...config, output_node: event.target.value })}>{config.nodes.map((item) => <option key={item.id} value={item.id}>{item.id}</option>)}</select></Field>
          </div> : <Empty>添加节点</Empty>}
        </div>}
      </Panel>
      {node?.type === "http" && <Panel title="请求调试" action={<span className="count">{node.id}</span>}>
        <div className="workflow-debug-inputs">
          <Field label="节点输入 JSON"><textarea className="code-editor" value={testInput} onChange={(event) => setTestInput(event.target.value)} spellCheck={false} /></Field>
          <Field label="样本输入 JSON"><textarea className="code-editor" value={sampleInput} onChange={(event) => setSampleInput(event.target.value)} spellCheck={false} /></Field>
          <Field label="前置节点输出 JSON"><textarea className="code-editor" value={testOutputs} onChange={(event) => setTestOutputs(event.target.value)} spellCheck={false} placeholder={'{"request-1": {"body": {"id": 1}}}'} /></Field>
        </div>
        <div className="workflow-response">
          <ErrorNotice>{testError || testResult?.error}</ErrorNotice>
          {testResult && <>
            <div className="request-response-status"><span>状态 <strong>{testResult.response?.status ?? "—"}</strong></span><span>耗时 <strong>{testResult.duration_ms} ms</strong></span></div>
            <div className="tabs request-tabs">{[["body", "响应体"], ["headers", "响应头"], ["output", "节点输出"]].map(([value, label]) => <button className={responseTab === value ? "active" : ""} onClick={() => setResponseTab(value)} key={value}>{label}</button>)}</div>
            <pre className="json-view">{responseTab === "headers" ? stringify(testResult.response?.headers) : responseTab === "output" ? stringify(testResult.output) : typeof testResult.response?.body === "string" ? testResult.response.body : stringify(testResult.response?.body)}</pre>
          </>}
        </div>
      </Panel>}
    </fieldset>}
    {createOpen && <Modal title="新建工作流" onClose={() => setCreateOpen(false)}><form onSubmit={createWorkflow}>
      <div className="modal-body"><Field label="名称"><input value={newName} onChange={(event) => setNewName(event.target.value)} required autoFocus maxLength={120} /></Field></div>
      <div className="modal-footer"><span /><div><button type="button" className="button" onClick={() => setCreateOpen(false)}>取消</button><button className="button primary" disabled={!newName.trim()}>创建草稿</button></div></div>
    </form></Modal>}
  </>;
}
