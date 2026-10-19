import { useRef, useState } from "react";
import { Check, Play } from "lucide-react";
import { api, dateTime, message, number, post, projectPath, shortId, stringify } from "../api/client";
import type { Connector, Dataset, DatasetDetail, EvaluationSuite, Optimization, OptimizationPreview, OptimizationStrategy, Prompt } from "../api/types";
import { useResource } from "../api/useResource";
import { ErrorNotice, Field, Modal, StatusBadge } from "../components/ui";

export const operatorNames: Record<string, string> = {
  local_repair: "证据修订",
  few_shot: "示例选择",
  compress: "删减与冲突修复",
};

export function CreateOptimizationTask({ onClose, onCreated }: {
  onClose: () => void;
  onCreated: (session: Optimization) => Promise<void>;
}) {
  const datasets = useResource<Dataset[]>(`${projectPath}/datasets`, []);
  const suites = useResource<EvaluationSuite[]>(`${projectPath}/evaluation-suites`, []);
  const prompts = useResource<Prompt[]>(`${projectPath}/prompts`, []);
  const connectors = useResource<Connector[]>(`${projectPath}/connectors`, []);
  const [datasetId, setDatasetId] = useState("");
  const currentDataset = datasetId || datasets.data[0]?.id || "";
  const dataset = useResource<DatasetDetail | null>(currentDataset ? `/datasets/${currentDataset}` : null, null);
  const [snapshotId, setSnapshotId] = useState("");
  const [suiteId, setSuiteId] = useState("");
  const [objective, setObjective] = useState("");
  const [initialPrompt, setInitialPrompt] = useState("");
  const [targetId, setTargetId] = useState("");
  const [optimizerId, setOptimizerId] = useState("");
  const [strategyMode, setStrategyMode] = useState<OptimizationStrategy["mode"]>("auto");
  const [operators, setOperators] = useState(Object.keys(operatorNames));
  const [candidates, setCandidates] = useState(3);
  const [rounds, setRounds] = useState(3);
  const [patience, setPatience] = useState(2);
  const [calls, setCalls] = useState(1000);
  const [improvement, setImprovement] = useState(2);
  const [regression, setRegression] = useState(0);
  const [validationRepeats, setValidationRepeats] = useState(2);
  const [testRepeats, setTestRepeats] = useState(3);
  const [calibration, setCalibration] = useState("uncalibrated");
  const [preview, setPreview] = useState<OptimizationPreview | null>(null);
  const [previewRequest, setPreviewRequest] = useState("");
  const [busy, setBusy] = useState<"preview" | "create" | null>(null);
  const [error, setError] = useState("");
  const key = useRef(crypto.randomUUID());
  const models = connectors.data.filter((item) => item.accepts_prompt && item.type !== "replay");
  const targets = models.filter((item) => !item.pools || item.pools.includes("target"));
  const optimizers = models.filter((item) => !item.pools || item.pools.includes("optimizer"));
  const selectedSnapshot = snapshotId || dataset.data?.snapshots?.[0]?.id || "";
  const selectedSuite = suiteId || suites.data[0]?.id || "";
  const selectedTarget = targetId || targets[0]?.id || "";
  const selectedOptimizer = optimizerId || optimizers[0]?.id || "";
  const suite = suites.data.find((item) => item.id === selectedSuite);
  const request = {
    mode: "automatic",
    objective: objective.trim(),
    snapshot_id: selectedSnapshot,
    evaluation_suite_id: selectedSuite,
    initial_prompt_version_id: initialPrompt || null,
    target_connector_id: selectedTarget,
    optimizer_connector_id: selectedOptimizer,
    strategy: { mode: strategyMode, operators, max_candidates: candidates },
    max_rounds: rounds,
    max_calls: calls,
    min_improvement: improvement,
    patience,
    validation_repeats: validationRepeats,
    test_repeats: testRepeats,
    max_dimension_regression: regression,
    calibration_status: calibration,
  };
  const requestText = JSON.stringify(request);
  const previewCurrent = preview !== null && previewRequest === requestText;
  const dataError = datasets.error || dataset.error || suites.error || prompts.error || connectors.error;
  const valid = Boolean(objective.trim() && selectedSnapshot && selectedSuite && selectedTarget && selectedOptimizer && operators.length && !dataError);

  async function inspect(event: React.FormEvent) {
    event.preventDefault();
    setBusy("preview");
    setError("");
    setPreview(null);
    try {
      const result = await post<OptimizationPreview>(`${projectPath}/optimization-sessions/preview`, request);
      setPreview(result);
      setPreviewRequest(requestText);
    } catch (cause) {
      setError(message(cause));
    } finally {
      setBusy(null);
    }
  }
  async function create() {
    if (!previewCurrent || !preview?.ready || !valid) return;
    setBusy("create");
    setError("");
    try {
      const result = await api<Optimization>(`${projectPath}/optimization-sessions`, {
        method: "POST",
        headers: { "Idempotency-Key": key.current },
        body: requestText,
      });
      await onCreated(result);
    } catch (cause) {
      setError(message(cause));
    } finally {
      setBusy(null);
    }
  }
  return (
    <Modal title="新建优化任务" onClose={() => { if (!busy) onClose(); }} wide>
      <form onSubmit={(event) => void inspect(event)} onChange={() => {
        setPreview(null);
        key.current = crypto.randomUUID();
      }}>
        <div className="modal-body">
          <ErrorNotice>{error || dataError}</ErrorNotice>
          <fieldset className="form-fieldset" disabled={busy !== null}>
            <Field label="任务目标与输出要求">
              <textarea required rows={3} autoFocus value={objective} onChange={(event) => setObjective(event.target.value)} />
            </Field>
            <div className="form-grid">
              <Field label="数据集">
                <select required value={currentDataset} onChange={(event) => { setDatasetId(event.target.value); setSnapshotId(""); }}>
                  <option value="" disabled>{datasets.loading ? "加载中" : "选择数据集"}</option>
                  {datasets.data.map((item) => <option key={item.id} value={item.id}>{item.name}</option>)}
                </select>
              </Field>
              <Field label="数据快照">
                <select required value={selectedSnapshot} onChange={(event) => setSnapshotId(event.target.value)} disabled={dataset.loading}>
                  <option value="" disabled>{dataset.loading ? "加载中" : "选择快照"}</option>
                  {(dataset.data?.snapshots ?? []).map((item) => <option key={item.id} value={item.id}>{shortId(item.id)} · {item.sample_count} 条 · {dateTime(item.created_at)}</option>)}
                </select>
              </Field>
            </div>
            <div className="form-grid">
              <Field label="评估方案">
                <select required value={selectedSuite} onChange={(event) => { setSuiteId(event.target.value); setCalibration("uncalibrated"); }}>
                  <option value="" disabled>选择评估方案</option>
                  {suites.data.map((item) => <option key={item.id} value={item.id}>{item.name} · v{item.version}</option>)}
                </select>
              </Field>
              <Field label="评分模型">
                <input readOnly value={suite?.judge?.connector?.name || (suite ? "确定性规则" : "—")} />
              </Field>
            </div>
            <Field label="初始提示词">
              <select value={initialPrompt} onChange={(event) => setInitialPrompt(event.target.value)}>
                <option value="">自动生成</option>
                {prompts.data.map((prompt) => <optgroup key={prompt.id} label={prompt.name}>
                  {[...prompt.versions].sort((a, b) => b.number - a.number).map((version) => <option key={version.id} value={version.id}>{prompt.name} · v{version.number}</option>)}
                </optgroup>)}
              </select>
            </Field>
            <div className="form-grid">
              <Field label="目标模型">
                <select required value={selectedTarget} onChange={(event) => setTargetId(event.target.value)}>
                  <option value="" disabled>选择目标模型</option>
                  {targets.map((item) => <option key={item.id} value={item.id}>{item.name}{item.model ? ` · ${item.model}` : ""}</option>)}
                </select>
              </Field>
              <Field label="优化模型">
                <select required value={selectedOptimizer} onChange={(event) => setOptimizerId(event.target.value)}>
                  <option value="" disabled>选择优化模型</option>
                  {optimizers.map((item) => <option key={item.id} value={item.id}>{item.name}{item.model ? ` · ${item.model}` : ""}</option>)}
                </select>
              </Field>
            </div>
            <div className="form-grid">
              <Field label="策略选择">
                <select value={strategyMode} onChange={(event) => {
                  const next = event.target.value as OptimizationStrategy["mode"];
                  setStrategyMode(next);
                  if (next === "fixed") setOperators([operators[0] || "local_repair"]);
                }}>
                  <option value="auto">自动路由</option>
                  <option value="fixed">固定策略</option>
                </select>
              </Field>
              <Field label="每轮候选上限">
                <input type="number" min={1} max={3} required value={candidates} onChange={(event) => setCandidates(Number(event.target.value))} />
              </Field>
            </div>
            <div className="strategy-options" role="group" aria-label="优化策略">
              {Object.entries(operatorNames).map(([value, label]) => <label className="checkbox-field" key={value}>
                <input type={strategyMode === "fixed" ? "radio" : "checkbox"} name="operators" checked={operators.includes(value)} onChange={(event) => {
                  setOperators(strategyMode === "fixed" ? [value] : event.target.checked ? [...operators, value] : operators.filter((item) => item !== value));
                }} />
                {label}
              </label>)}
            </div>
            <div className="form-grid three-columns">
              <Field label="轮次上限">
                <input type="number" min={1} max={20} required value={rounds} onChange={(event) => { const next = Number(event.target.value); setRounds(next); setPatience(Math.min(patience, Math.max(next, 1))); }} />
              </Field>
              <Field label="连续无改善轮次">
                <input type="number" min={1} max={rounds} required value={patience} onChange={(event) => setPatience(Number(event.target.value))} />
              </Field>
              <Field label="调用次数上限">
                <input type="number" min={1} max={100000} required value={calls} onChange={(event) => setCalls(Number(event.target.value))} />
              </Field>
            </div>
            <details>
              <summary>接受条件与重复测评</summary>
              <div className="panel-body">
                <div className="form-grid">
                  <Field label="最小改善分数">
                    <input type="number" min={0} max={100} step="0.1" required value={improvement} onChange={(event) => setImprovement(Number(event.target.value))} />
                  </Field>
                  <Field label="维度最大退化分数">
                    <input type="number" min={0} max={100} step="0.1" required value={regression} onChange={(event) => setRegression(Number(event.target.value))} />
                  </Field>
                  <Field label="验证集生成次数 / 样本">
                    <input type="number" min={1} max={5} required value={validationRepeats} onChange={(event) => setValidationRepeats(Number(event.target.value))} />
                  </Field>
                  <Field label="测试集生成次数 / 样本">
                    <input type="number" min={1} max={5} required value={testRepeats} onChange={(event) => setTestRepeats(Number(event.target.value))} />
                  </Field>
                </div>
                <Field label="人工校准状态">
                  <select value={calibration} onChange={(event) => setCalibration(event.target.value)}>
                    <option value="uncalibrated">未校准</option>
                    <option value="human_reviewed">已人工校准</option>
                  </select>
                </Field>
              </div>
            </details>
          </fieldset>
          {previewCurrent && preview && <div className="preflight-result">
            <div className="field-line"><h3>预检</h3><StatusBadge status={preview.ready ? "ready" : "invalid"} /></div>
            {!!preview.warnings?.length && <ul className="validation-messages">{preview.warnings.map((warning, index) => <li key={index}>{warning}</li>)}</ul>}
            <div className="table-scroll"><table>
              <thead><tr><th>优化集</th><th>验证集</th><th>测试集</th><th>验证重复</th><th>测试重复</th></tr></thead>
              <tbody><tr><td>{number(preview.counts.optimization)}</td><td>{number(preview.counts.validation)}</td><td>{number(preview.counts.test)}</td><td>{number(preview.validation_repeats)}</td><td>{number(preview.test_repeats)}</td></tr></tbody>
            </table></div>
            <div className="table-scroll"><table>
              <thead><tr><th>准备调用</th><th>基线调用</th><th>每轮调用</th><th>测试预留</th><th>最低预算</th><th>计划调用上界</th></tr></thead>
              <tbody><tr>{[preview.budget.preparation, preview.budget.baseline, preview.budget.per_round, preview.budget.final_test, preview.budget.minimum, preview.budget.total_upper_bound].map((value, index) => <td className="mono" key={index}>{number(value)}</td>)}</tr></tbody>
            </table></div>
            <details><summary>量化与冻结配置</summary><pre className="json-view">{stringify({ analysis: preview.analysis, task_contract: preview.task_contract, roles: preview.roles, strategy: preview.strategy })}</pre></details>
          </div>}
        </div>
        <div className="modal-footer">
          <span>{previewCurrent ? "预检已完成" : "待预检"}</span>
          <div>
            <button type="button" className="button" disabled={busy !== null} onClick={onClose}>取消</button>
            <button className="button" disabled={busy !== null || !valid}><Check size={15} />{busy === "preview" ? "预检中" : "预检"}</button>
            <button type="button" className="button primary" disabled={busy !== null || !previewCurrent || !preview?.ready || !valid} onClick={() => void create()}><Play size={15} />{busy === "create" ? "启动中" : "启动任务"}</button>
          </div>
        </div>
      </form>
    </Modal>
  );
}
