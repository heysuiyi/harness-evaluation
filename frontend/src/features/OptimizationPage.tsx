import { useEffect, useRef, useState } from "react";
import { ArrowUpRight, FlaskConical, Plus, Square } from "lucide-react";
import { Link, useSearchParams } from "react-router-dom";
import { CreateOptimizationTask, operatorNames } from "./CreateOptimizationTask";
import { OptimizationTaskDetails } from "./OptimizationTaskDetails";
import {
  api,
  dateTime,
  message,
  number,
  post,
  projectPath,
  shortId,
  stringify,
} from "../api/client";
import type { Connector, Optimization, Prompt, Run } from "../api/types";
import { useResource } from "../api/useResource";
import {
  activeStatuses,
  Empty,
  ErrorNotice,
  Field,
  Loading,
  Modal,
  PageHeader,
  Panel,
  StatusBadge,
} from "../components/ui";

const stageNames: Record<string, string> = {
  profiling: "数据量化",
  rubric_ready: "评估就绪",
  initializing: "初始化提示词",
  baselining: "建立基线",
  proposing: "生成候选",
  screening: "筛选候选",
  validating: "验证候选",
  deciding: "比较决策",
  final_test: "独立测试",
  final_testing: "独立测试",
  completed: "已完成",
  stopped: "已停止",
};

export function OptimizationPage() {
  const sessions = useResource<Optimization[]>(
    `${projectPath}/optimization-sessions`,
    [],
  );
  const [create, setCreate] = useState(false);
  const [params, setParams] = useSearchParams();
  const createTask = params.get("create") === "1";
  function setCreateTask(open: boolean) {
    setParams((previous) => {
      if (open) previous.set("create", "1");
      else previous.delete("create");
      return previous;
    });
  }
  const [selectedId, setSelectedId] = useState("");
  const selected = sessions.data.find((item) => item.id === selectedId);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const active = sessions.data.some((item) =>
    activeStatuses.includes(item.status),
  );
  useEffect(() => {
    if (!active) return;
    const timer = window.setInterval(() => void sessions.refresh(), 3000);
    return () => window.clearInterval(timer);
  }, [active, sessions.refresh]);
  async function cancel() {
    if (!selected) return;
    setBusy(true);
    setError("");
    try {
      await post(`/optimization-sessions/${selected.id}/cancel`);
      await sessions.refresh();
    } catch (cause) {
      setError(message(cause));
    } finally {
      setBusy(false);
    }
  }
  async function resume() {
    if (!selected || selected.status !== "waiting_auth") return;
    setBusy(true);
    setError("");
    try {
      await post(`/optimization-sessions/${selected.id}/resume`, {
        expected_revision: selected.revision,
        preparation_hash: selected.preparation_hash,
      });
    } catch (cause) {
      setError(message(cause));
    } finally {
      await sessions.refresh();
      setBusy(false);
    }
  }
  return (
    <>
      <PageHeader title="优化任务">
        <button className="button" onClick={() => setCreate(true)}>
          从运行创建
        </button>
        <button className="button primary" onClick={() => setCreateTask(true)}>
          <Plus size={16} />
          新建任务
        </button>
      </PageHeader>
      <ErrorNotice>{sessions.error || error}</ErrorNotice>
      <Panel
        title="优化任务"
        action={<span className="count">{sessions.data.length}</span>}
      >
        {sessions.loading ? (
          <Loading />
        ) : sessions.data.length ? (
          <div className="table-scroll">
            <table>
              <thead>
                <tr>
                  <th>任务</th>
                  <th>模式 / 阶段</th>
                  <th>基线运行</th>
                  <th>状态</th>
                  <th className="align-right">轮次</th>
                  <th className="align-right">调用</th>
                  <th className="align-right">分差</th>
                  <th>决策</th>
                  <th />
                </tr>
              </thead>
              <tbody>
                {sessions.data.map((item) => (
                  <tr key={item.id}>
                    <td>
                      <button
                        className="text-button mono strong"
                        onClick={() => setSelectedId(item.id)}
                      >
                        {shortId(item.id)}
                      </button>
                      {(item.objective || item.task_contract?.objective) && <div className="task-objective" title={item.objective || item.task_contract?.objective}>{item.objective || item.task_contract?.objective}</div>}
                    </td>
                    <td>
                      {item.entry_mode === "task" ? "任务优化" : item.mode === "automatic" ? "自动生成" : "手动候选"}
                      {item.stage && <div className="muted">{stageNames[item.stage] ?? item.stage}</div>}
                    </td>
                    <td>
                      {item.baseline_run_id ? <Link
                        className="mono"
                        to={`/runs/${item.baseline_run_id}`}
                      >
                        {shortId(item.baseline_run_id)}
                      </Link> : "—"}
                    </td>
                    <td>
                      <StatusBadge status={item.status} />
                    </td>
                    <td className="align-right mono">
                      {item.rounds_used ?? (item.entry_mode === "task" ? 0 : 1)} / {item.max_rounds}
                    </td>
                    <td className="align-right mono">
                      {item.calls_used} / {item.max_calls}
                    </td>
                    <td
                      className={`align-right mono strong ${(item.improvement ?? 0) > 0 ? "text-success" : ""}`}
                    >
                      {typeof item.improvement !== "number"
                        ? "—"
                        : `${item.improvement > 0 ? "+" : ""}${item.improvement.toFixed(1)}`}
                    </td>
                    <td>
                      {item.decision ? (
                        <StatusBadge status={item.decision} />
                      ) : (
                        "—"
                      )}
                    </td>
                    <td>
                      <button
                        className="icon-button"
                        onClick={() => setSelectedId(item.id)}
                        aria-label="优化详情"
                      >
                        <ArrowUpRight size={16} />
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        ) : (
          <Empty>暂无优化任务</Empty>
        )}
      </Panel>
      {createTask && (
        <CreateOptimizationTask
          onClose={() => setCreateTask(false)}
          onCreated={async (session) => {
            setCreateTask(false);
            await sessions.refresh();
            setSelectedId(session.id);
          }}
        />
      )}
      {create && (
        <CreateOptimizationModal
          onClose={() => setCreate(false)}
          onCreated={async (session) => {
            setCreate(false);
            await sessions.refresh();
            setSelectedId(session.id);
          }}
        />
      )}
      {selected && (
        <Modal
          title={`优化 ${shortId(selected.id)}`}
          onClose={() => setSelectedId("")}
          wide
        >
          <div className="modal-body">
            <ErrorNotice>{error || selected.error}</ErrorNotice>
            <div className="inline-metadata">
              <StatusBadge status={selected.status} />
              {selected.decision && <StatusBadge status={selected.decision} />}
              {selected.stage && (
                <span>{stageNames[selected.stage] ?? selected.stage}</span>
              )}
            </div>
            <dl className="detail-list">
              <div>
                <dt>模式</dt>
                <dd>
                  {selected.entry_mode === "task" ? "任务优化" : selected.mode === "automatic" ? "自动生成" : "手动候选"}
                </dd>
              </div>
              <div>
                <dt>基线运行</dt>
                <dd>
                  {selected.baseline_run_id ? <Link to={`/runs/${selected.baseline_run_id}`}>
                    {shortId(selected.baseline_run_id)}
                    <ArrowUpRight size={13} />
                  </Link> : "—"}
                </dd>
              </div>
              <div>
                <dt>候选运行</dt>
                <dd>
                  {selected.candidate_run_id ? (
                    <Link to={`/runs/${selected.candidate_run_id}`}>
                      {shortId(selected.candidate_run_id)}
                      <ArrowUpRight size={13} />
                    </Link>
                  ) : (
                    "—"
                  )}
                </dd>
              </div>
              <div>
                <dt>候选版本</dt>
                <dd className="mono">
                  {shortId(selected.candidate_version_id)}
                </dd>
              </div>
              <div>
                <dt>轮次</dt>
                <dd className="mono">
                  {selected.rounds_used ?? (selected.entry_mode === "task" ? 0 : 1)} / {selected.max_rounds}
                </dd>
              </div>
              <div>
                <dt>调用 / 预留 / 上限</dt>
                <dd className="mono">
                  {selected.calls_used} / {selected.calls_reserved ?? 0} /{" "}
                  {selected.max_calls}
                </dd>
              </div>
              <div>
                <dt>改善门槛</dt>
                <dd className="mono">{number(selected.min_improvement, 2)}</dd>
              </div>
              <div>
                <dt>分差</dt>
                <dd className="mono">{number(selected.improvement, 2)}</dd>
              </div>
              {selected.mode === "automatic" && (
                <>
                  <div>
                    <dt>当前最优版本</dt>
                    <dd className="mono">
                      {shortId(selected.incumbent_version_id)}
                    </dd>
                  </div>
                  <div>
                    <dt>当前最优运行</dt>
                    <dd>
                      {selected.incumbent_run_id ? (
                        <Link to={`/runs/${selected.incumbent_run_id}`}>
                          {shortId(selected.incumbent_run_id)}
                          <ArrowUpRight size={13} />
                        </Link>
                      ) : (
                        "—"
                      )}
                    </dd>
                  </div>
                  <div>
                    <dt>独立测试</dt>
                    <dd>
                      {selected.final_test_run_id ? (
                        <Link to={`/runs/${selected.final_test_run_id}`}>
                          {shortId(selected.final_test_run_id)}
                          <ArrowUpRight size={13} />
                        </Link>
                      ) : selected.independent_test_status ? (
                        <StatusBadge
                          status={selected.independent_test_status}
                        />
                      ) : (
                        "—"
                      )}
                    </dd>
                  </div>
                  <div>
                    <dt>独立测试分差 / 门槛</dt>
                    <dd>
                      {number(selected.final_test_improvement, 2)} /{" "}
                      {selected.final_test_passed === true
                        ? "通过"
                        : selected.final_test_passed === false
                          ? "未通过"
                          : "—"}
                    </dd>
                  </div>
                  <div>
                    <dt>停止原因</dt>
                    <dd>{selected.stop_reason ?? "—"}</dd>
                  </div>
                </>
              )}
              <div>
                <dt>决策原因</dt>
                <dd>{selected.decision_reason ?? "—"}</dd>
              </div>
              <div>
                <dt>创建时间</dt>
                <dd>{dateTime(selected.created_at)}</dd>
              </div>
            </dl>
            {selected.entry_mode === "task" && <OptimizationTaskDetails session={selected} />}
            {!!selected.rounds?.length && (
              <div className="table-scroll">
                <table>
                  <thead>
                    <tr>
                      <th>轮次</th>
                      <th>策略</th>
                      <th>候选版本</th>
                      <th>候选运行</th>
                      <th>状态</th>
                      <th className="align-right">候选得分</th>
                      <th className="align-right">分差</th>
                      <th>决策</th>
                      <th>原因</th>
                      <th>差异</th>
                    </tr>
                  </thead>
                  <tbody>
                    {selected.rounds.map((round) => (
                      <tr key={round.number}>
                        <td className="mono">{round.number}</td>
                        <td>
                          {typeof round.strategy === "string" ? operatorNames[round.strategy] ?? round.strategy : round.strategy?.operator ? operatorNames[round.strategy.operator] ?? round.strategy.operator : "—"}
                          {!!round.candidates?.length && <details><summary>{round.candidates.length} 个候选</summary><pre className="json-view">{stringify(round.candidates)}</pre></details>}
                        </td>
                        <td className="mono">
                          {shortId(round.candidate_version_id)}
                        </td>
                        <td>
                          {round.candidate_run_id ? (
                            <Link
                              className="mono"
                              to={`/runs/${round.candidate_run_id}`}
                            >
                              {shortId(round.candidate_run_id)}
                            </Link>
                          ) : (
                            "—"
                          )}
                        </td>
                        <td>
                          {round.status ? (
                            <StatusBadge status={round.status} />
                          ) : (
                            "—"
                          )}
                        </td>
                        <td className="align-right mono">
                          {number(round.candidate_score, 1)}
                        </td>
                        <td className="align-right mono">
                          {number(round.improvement, 2)}
                        </td>
                        <td>
                          {round.decision ? (
                            <StatusBadge status={round.decision} />
                          ) : (
                            "—"
                          )}
                        </td>
                        <td>{round.decision_reason ?? "—"}</td>
                        <td>
                          {round.paired_differences?.length ? (
                            <details>
                              <summary>
                                {round.paired_differences.length} 对
                              </summary>
                              <pre className="json-view">
                                {stringify({
                                  incumbent: round.paired_differences,
                                  baseline: round.baseline_paired_differences,
                                })}
                              </pre>
                            </details>
                          ) : (
                            "—"
                          )}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </div>
          <div className="modal-footer">
            <span />
            <div>
              {selected.entry_mode === "task" && selected.status === "waiting_auth" && <>
                <Link className="button" to="/connectors">模型授权</Link>
                <button className="button primary" disabled={busy || selected.revision === undefined || !selected.preparation_hash} onClick={() => void resume()}>{busy ? "恢复中" : "恢复任务"}</button>
              </>}
              {(activeStatuses.includes(selected.status) || ["waiting_auth", "waiting_review"].includes(selected.status)) && (
                <button
                  className="button danger"
                  disabled={busy}
                  onClick={() => void cancel()}
                >
                  <Square size={13} />
                  停止会话
                </button>
              )}
              <Link
                className="button"
                to={`/prompts?version=${encodeURIComponent(selected.incumbent_version_id ?? selected.candidate_version_id ?? "")}`}
              >
                提示词
              </Link>
              <button className="button" onClick={() => setSelectedId("")}>
                关闭
              </button>
            </div>
          </div>
        </Modal>
      )}
    </>
  );
}

function CreateOptimizationModal({
  onClose,
  onCreated,
}: {
  onClose: () => void;
  onCreated: (session: Optimization) => Promise<void>;
}) {
  const runs = useResource<Run[]>(`${projectPath}/runs`, []);
  const prompts = useResource<Prompt[]>(`${projectPath}/prompts`, []);
  const connectors = useResource<Connector[]>(`${projectPath}/connectors`, []);
  const baselines = runs.data.filter(
    (run) =>
      run.status === "completed" &&
      run.sample_scope !== "test_only" &&
      run.prompt_optimizable !== false &&
      run.evaluation_validity === "valid" &&
      connectors.data.some(
        (connector) =>
          connector.id === run.connector_id && connector.accepts_prompt,
      ),
  );
  const optimizers = connectors.data.filter(
    (connector) =>
      ["private_http", "openai_oauth"].includes(connector.type) &&
      connector.accepts_prompt && (!connector.pools || connector.pools.includes("optimizer")),
  );
  const [mode, setMode] = useState("manual");
  const [baselineId, setBaselineId] = useState("");
  const [candidateId, setCandidateId] = useState("");
  const [optimizerId, setOptimizerId] = useState("");
  const [rounds, setRounds] = useState(3);
  const [calls, setCalls] = useState(100);
  const [improvement, setImprovement] = useState(2);
  const [patience, setPatience] = useState(2);
  const [target, setTarget] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const key = useRef(crypto.randomUUID());
  const selectedBaseline = baselineId || baselines[0]?.id || "";
  const selectedOptimizer = optimizerId || optimizers[0]?.id || "";
  const baseline = baselines.find((run) => run.id === selectedBaseline);
  const candidatePrompts = prompts.data.filter((prompt) =>
    prompt.versions.some(
      (version) => version.id === baseline?.prompt_version_id,
    ),
  );
  async function submit(event: React.FormEvent) {
    event.preventDefault();
    setBusy(true);
    setError("");
    try {
      const result = await api<Optimization>(
        `${projectPath}/optimization-sessions`,
        {
          method: "POST",
          headers: { "Idempotency-Key": key.current },
          body: JSON.stringify({
            mode:
              mode === "automatic"
                ? "automatic"
                : "manual_candidate_validation",
            baseline_run_id: selectedBaseline,
            max_calls: calls,
            min_improvement: improvement,
            ...(mode === "automatic"
              ? {
                  optimizer_connector_id: selectedOptimizer,
                  max_rounds: rounds,
                  patience,
                  ...(target ? { target_score: Number(target) } : {}),
                }
              : { candidate_version_id: candidateId, max_rounds: 1 }),
          }),
        },
      );
      await onCreated(result);
    } catch (cause) {
      setError(message(cause));
    } finally {
      setBusy(false);
    }
  }
  return (
    <Modal title="新建优化会话" onClose={onClose}>
      <form
        onSubmit={(event) => void submit(event)}
        onChange={() => {
          key.current = crypto.randomUUID();
        }}
      >
        <div className="modal-body">
          <ErrorNotice>
            {error || runs.error || prompts.error || connectors.error}
          </ErrorNotice>
          <Field label="模式">
            <select
              value={mode}
              onChange={(event) => setMode(event.target.value)}
            >
              <option value="manual">手动候选</option>
              <option value="automatic">自动生成</option>
            </select>
          </Field>
          <Field label="基线运行">
            <select
              required
              value={selectedBaseline}
              onChange={(event) => {
                setBaselineId(event.target.value);
                setCandidateId("");
              }}
            >
              <option value="" disabled>
                {runs.loading || connectors.loading
                  ? "加载中"
                  : baselines.length
                    ? "选择基线"
                    : "无可验证基线"}
              </option>
              {baselines.map((run) => (
                <option key={run.id} value={run.id}>
                  {shortId(run.id)} ·{" "}
                  {run.score === null ? "—" : run.score.toFixed(1)} 分
                </option>
              ))}
            </select>
          </Field>
          {mode === "manual" ? (
            <Field label="候选提示词版本">
              <select
                required
                value={candidateId}
                onChange={(event) => setCandidateId(event.target.value)}
              >
                <option value="" disabled>
                  选择候选版本
                </option>
                {candidatePrompts.map((prompt) => (
                  <optgroup label={prompt.name} key={prompt.id}>
                    {[...prompt.versions]
                      .filter(
                        (version) => version.id !== baseline?.prompt_version_id,
                      )
                      .sort((a, b) => b.number - a.number)
                      .map((version) => (
                        <option key={version.id} value={version.id}>
                          {prompt.name} · v{version.number}
                        </option>
                      ))}
                  </optgroup>
                ))}
              </select>
            </Field>
          ) : (
            <>
              <Field label="优化器">
                <select
                  required
                  value={selectedOptimizer}
                  onChange={(event) => setOptimizerId(event.target.value)}
                >
                  <option value="" disabled>
                    {optimizers.length ? "选择优化器" : "无可用模型连接器"}
                  </option>
                  {optimizers.map((connector) => (
                    <option key={connector.id} value={connector.id}>
                      {connector.name}
                    </option>
                  ))}
                </select>
              </Field>
              <div className="form-grid">
                <Field label="轮次上限">
                  <input
                    type="number"
                    min="1"
                    max="20"
                    required
                    value={rounds}
                    onChange={(event) => {
                      const next = Number(event.target.value);
                      setRounds(next);
                      setPatience((value) =>
                        Math.min(value, Math.max(next, 1)),
                      );
                    }}
                  />
                </Field>
                <Field label="连续无改善轮次">
                  <input
                    type="number"
                    min="1"
                    max={rounds}
                    required
                    value={patience}
                    onChange={(event) =>
                      setPatience(Number(event.target.value))
                    }
                  />
                </Field>
              </div>
              <Field label="目标分数">
                <input
                  type="number"
                  min="0"
                  max="100"
                  step="0.1"
                  value={target}
                  onChange={(event) => setTarget(event.target.value)}
                />
              </Field>
            </>
          )}
          <div className="form-grid">
            <Field label="调用次数上限">
              <input
                type="number"
                required
                min="1"
                max="100000"
                value={calls}
                onChange={(event) => setCalls(Number(event.target.value))}
              />
            </Field>
            <Field label="最小改善分数">
              <input
                type="number"
                required
                min="0"
                max="100"
                step="0.1"
                value={improvement}
                onChange={(event) => setImprovement(Number(event.target.value))}
              />
            </Field>
          </div>
        </div>
        <div className="modal-footer">
          <span />
          <div>
            <button type="button" className="button" onClick={onClose}>
              取消
            </button>
            <button
              className="button primary"
              disabled={
                busy ||
                !selectedBaseline ||
                (mode === "automatic" ? !selectedOptimizer : !candidateId)
              }
            >
              <FlaskConical size={15} />
              {busy ? "创建中" : "启动会话"}
            </button>
          </div>
        </div>
      </form>
    </Modal>
  );
}
