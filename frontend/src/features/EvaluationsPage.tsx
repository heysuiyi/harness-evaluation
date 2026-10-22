import { useWorkspace } from "./workspace/WorkspaceContext";
import { useState } from "react";
import { Plus, RefreshCw } from "lucide-react";
import {
  dateTime,
  message,
  post,
  projectPath,
  shortId,
  stringify,
} from "../api/client";
import type { Connector, EvaluationSuite } from "../api/types";
import { useResource } from "../api/useResource";
import {
  Empty,
  ErrorNotice,
  Field,
  Loading,
  Modal,
  PageHeader,
  Panel,
} from "../components/ui";

const initialConfig = stringify({
  schema_version: 2,
  metrics: [
    { id: "非空", kind: "nonempty", weight: 0.5, hard_gate: true },
    { id: "长度", kind: "length", min: 1, max: 1000, weight: 0.5 },
  ],
});

const templates: Record<string, { label: string; config: Record<string, unknown> }> = {
  text: { label: "文本规则", config: JSON.parse(initialConfig) as Record<string, unknown> },
  structure: { label: "JSON 结构", config: { schema_version: 2, metrics: [
    { id: "JSON", kind: "json_valid", weight: 0.2, hard_gate: true },
    { id: "结构", kind: "json_schema", schema: { type: "object" }, weight: 0.8, hard_gate: true },
  ] } },
  reference: { label: "JSON 参考答案比较", config: { schema_version: 2, metrics: [
    { id: "JSON", kind: "json_valid", weight: 0.2, hard_gate: true },
    { id: "值匹配", kind: "exact_match", output_pointer: "", reference_pointer: "", weight: 0.8 },
  ] } },
  semantic: { label: "语义量表", config: { schema_version: 2, metrics: [
    { id: "语义", kind: "semantic", weight: 1, rubric: "", score_min: 0, score_max: 5 },
  ] } },
  legacy: { label: "旧版规则", config: { weights: { nonempty: 0.2, length: 0.3, keyword_coverage: 0.5 }, length_min: 100, length_max: 1000 } },
};

export function EvaluationsPage() {
  const { groupPath } = useWorkspace();
  const suites = useResource<EvaluationSuite[]>(
    `${groupPath}/evaluation-suites`,
    [],
  );
  const [create, setCreate] = useState(false);
  const [selected, setSelected] = useState<EvaluationSuite | null>(null);
  return (
    <>
      <PageHeader title="评估">
        <button
          className="button icon-only"
          aria-label="刷新评估套件"
          onClick={() => void suites.refresh()}
        >
          <RefreshCw size={15} />
        </button>
        <button className="button primary" onClick={() => setCreate(true)}>
          <Plus size={16} />
          新建套件
        </button>
      </PageHeader>
      <ErrorNotice>{suites.error}</ErrorNotice>
      <Panel
        title="评估套件"
        action={<span className="count">{suites.data.length}</span>}
      >
        {suites.loading ? (
          <Loading />
        ) : suites.data.length ? (
          <div className="table-scroll">
            <table>
              <thead>
                <tr>
                  <th>套件</th>
                  <th>版本</th>
                  <th>评分器</th>
                  <th>维度</th>
                  <th>哈希</th>
                  <th>创建时间</th>
                </tr>
              </thead>
              <tbody>
                {suites.data.map((suite) => (
                  <tr
                    key={suite.id}
                    className="clickable-row"
                    onClick={() => setSelected(suite)}
                  >
                    <td>
                      <button
                        className="text-button strong"
                        onClick={() => setSelected(suite)}
                      >
                        {suite.name}
                      </button>
                    </td>
                    <td className="mono">v{suite.version}</td>
                    <td>
                      {suite.judge ? suite.judge.connector.name : "内置规则"}
                    </td>
                    <td>{suite.metrics?.map((metric) => metric.id).join("、") || Object.keys(suite.weights ?? {}).join("、")}</td>
                    <td className="mono muted">{shortId(suite.hash)}</td>
                    <td className="muted">{dateTime(suite.created_at)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        ) : (
          <Empty>暂无评估套件</Empty>
        )}
      </Panel>
      {create && (
        <CreateSuiteModal
          onClose={() => setCreate(false)}
          onCreated={async () => {
            setCreate(false);
            await suites.refresh();
          }}
        />
      )}
      {selected && (
        <Modal title={selected.name} onClose={() => setSelected(null)} wide>
          <div className="modal-body">
            <pre className="json-view">{stringify(selected)}</pre>
          </div>
          <div className="modal-footer">
            <span />
            <button className="button" onClick={() => setSelected(null)}>
              关闭
            </button>
          </div>
        </Modal>
      )}
    </>
  );
}

function CreateSuiteModal({
  onClose,
  onCreated,
}: {
  onClose: () => void;
  onCreated: () => Promise<void>;
}) {
  const { groupPath } = useWorkspace();
  const connectors = useResource<Connector[]>(`${projectPath}/connectors`, []);
  const [scorer, setScorer] = useState("");
  const [name, setName] = useState("");
  const [config, setConfig] = useState(initialConfig);
  const [template, setTemplate] = useState("text");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  async function submit(event: React.FormEvent) {
    event.preventDefault();
    setError("");
    setBusy(true);
    try {
      const parsed = JSON.parse(config) as unknown;
      if (!parsed || typeof parsed !== "object" || Array.isArray(parsed))
        throw new Error("配置必须为 JSON 对象");
      await post<EvaluationSuite>(`${groupPath}/evaluation-suites`, {
        ...parsed,
        name,
      });
      await onCreated();
    } catch (cause) {
      setError(message(cause));
    } finally {
      setBusy(false);
    }
  }
  return (
    <Modal title="新建评估套件" onClose={onClose} wide>
      <form onSubmit={(event) => void submit(event)}>
        <div className="modal-body">
          <ErrorNotice>{error || connectors.error}</ErrorNotice>
          <Field label="名称">
            <input
              required
              value={name}
              onChange={(event) => setName(event.target.value)}
            />
          </Field>
          <Field label="指标模板">
            <select value={template} onChange={(event) => {
              const next = event.target.value;
              setTemplate(next);
              const value = templates[next].config;
              setConfig(stringify({ ...value, ...(scorer ? { judge: { connector_id: scorer, prompt: "", score_min: 0, score_max: 5 } } : {}) }));
            }}>
              {Object.entries(templates).map(([value, item]) => <option key={value} value={value}>{item.label}</option>)}
            </select>
          </Field>
          <Field label="评分器">
            <select
              value={scorer}
              onChange={(event) => {
                const id = event.target.value;
                try {
                  const value = JSON.parse(config) as Record<string, unknown>;
                  if (!value || typeof value !== "object" || Array.isArray(value)) throw new Error("配置必须为 JSON 对象");
                  if (id) value.judge = { ...(typeof value.judge === "object" && value.judge ? value.judge : { prompt: "", score_min: 0, score_max: 5 }), connector_id: id };
                  else delete value.judge;
                  setConfig(stringify(value));
                  setScorer(id);
                  setError("");
                } catch (cause) { setError(message(cause)); }
              }}
            >
              <option value="">确定性规则</option>
              {connectors.data
                .filter((connector) =>
                  connector.enabled !== false && ["private_http", "openai_oauth", "chat_completions"].includes(connector.type),
                )
                .map((connector) => (
                  <option key={connector.id} value={connector.id}>
                    {connector.name}
                  </option>
                ))}
            </select>
          </Field>
          <Field label="配置 JSON">
            <textarea
              required
              rows={16}
              className="code-editor"
              value={config}
              onChange={(event) => setConfig(event.target.value)}
              spellCheck={false}
            />
          </Field>
        </div>
        <div className="modal-footer">
          <span />
          <div>
            <button className="button" type="button" onClick={onClose}>
              取消
            </button>
            <button className="button primary" disabled={busy || !name.trim()}>
              {busy ? "创建中" : "创建套件"}
            </button>
          </div>
        </div>
      </form>
    </Modal>
  );
}
