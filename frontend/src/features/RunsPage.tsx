import { useWorkspace } from "./workspace/WorkspaceContext";
import { useCallback, useEffect, useRef, useState } from "react";
import {
  ArrowLeft,
  ArrowUpRight,
  Check,
  ChevronRight,
  Download,
  Play,
  Plus,
  RefreshCw,
  Search,
  Square,
  Wifi,
  WifiOff,
} from "lucide-react";
import {
  Link,
  useNavigate,
  useParams,
  useSearchParams,
} from "react-router-dom";
import {
  api,
  dateTime,
  downloadJson,
  message,
  number,
  percent,
  post,
  projectPath,
  shortId,
  stringify,
} from "../api/client";
import { useResource } from "../api/useResource";
import type {
  Connector,
  Dataset,
  DatasetDetail,
  EvaluationSuite,
  Prompt,
  Run,
  RunDetail,
  RunEvent,
  SampleRun,
  Snapshot,
  Workflow,
} from "../api/types";
import {
  activeStatuses,
  Empty,
  ErrorNotice,
  Field,
  Loading,
  Modal,
  PageHeader,
  Panel,
  Progress,
  Stat,
  StatusBadge,
  statusName,
  statusTone,
} from "../components/ui";
import { MetricTable } from "../components/MetricTable";
import { JudgeEvidence } from "../components/JudgeEvidence";
import { RunEvaluations } from "./RunEvaluations";

const kinds: Record<string, string> = {
  baseline: "基线",
  candidate: "候选",
  evaluation: "测评",
  diagnostic: "诊断",
};

export function RunsPage() {
  const { groupPath } = useWorkspace();
  const runs = useResource<Run[]>(`${groupPath}/runs`, []);
  const [params, setParams] = useSearchParams();
  const create = params.get("create") === "1";
  const status = params.get("status") ?? "";
  const [search, setSearch] = useState("");
  const navigate = useNavigate();
  const running = runs.data.some((run) => activeStatuses.includes(run.status));
  useEffect(() => {
    if (!running) return;
    const timer = window.setInterval(() => void runs.refresh(), 4000);
    return () => window.clearInterval(timer);
  }, [running, runs.refresh]);
  const filtered = runs.data.filter(
    (item) =>
      (!status || item.status === status) &&
      (!search || item.id.includes(search)),
  );
  return (
    <>
      <PageHeader title="运行">
        <button
          className="button icon-only"
          onClick={() => void runs.refresh()}
          aria-label="刷新运行"
        >
          <RefreshCw size={15} />
        </button>
        <button
          className="button primary"
          onClick={() =>
            setParams((previous) => {
              previous.set("create", "1");
              return previous;
            })
          }
        >
          <Plus size={16} />
          新建运行
        </button>
      </PageHeader>
      <ErrorNotice>{runs.error}</ErrorNotice>
      <Panel>
        <div className="data-toolbar">
          <div className="search-input">
            <Search size={15} />
            <input
              aria-label="搜索运行"
              value={search}
              onChange={(event) => setSearch(event.target.value)}
              placeholder="运行 ID"
            />
          </div>
          <select
            aria-label="运行状态"
            value={status}
            onChange={(event) =>
              setParams((previous) => {
                if (event.target.value)
                  previous.set("status", event.target.value);
                else previous.delete("status");
                return previous;
              })
            }
          >
            <option value="">全部状态</option>
            {[
              "queued",
              "running",
              "evaluating",
              "completed",
              "failed",
              "cancelled",
            ].map((value) => (
              <option key={value} value={value}>
                {statusName(value)}
              </option>
            ))}
          </select>
          <span className="toolbar-count">{filtered.length} 个运行</span>
        </div>
        {runs.loading ? (
          <Loading />
        ) : filtered.length ? (
          <div className="table-scroll">
            <table>
              <thead>
                <tr>
                  <th>运行 ID</th>
                  <th>类型</th>
                  <th>状态</th>
                  <th className="progress-column">样本进度</th>
                  <th className="align-right">评分</th>
                  <th className="align-right">失败</th>
                  <th>创建时间</th>
                  <th />
                </tr>
              </thead>
              <tbody>
                {filtered.map((run) => (
                  <tr key={run.id}>
                    <td>
                      <Link className="mono strong" to={`/runs/${run.id}`}>
                        {shortId(run.id)}
                      </Link>
                    </td>
                    <td>{kinds[run.kind] ?? run.kind}</td>
                    <td>
                      <StatusBadge status={run.status} />
                    </td>
                    <td>
                      <Progress processed={run.processed} total={run.total} />
                    </td>
                    <td className="align-right mono strong">
                      {run.score === null ? "—" : run.score.toFixed(1)}
                    </td>
                    <td
                      className={`align-right mono ${run.failed ? "text-danger" : "muted"}`}
                    >
                      {run.failed}
                    </td>
                    <td className="muted">{dateTime(run.created_at)}</td>
                    <td>
                      <Link
                        className="icon-button"
                        to={`/runs/${run.id}`}
                        aria-label="运行详情"
                      >
                        <ArrowUpRight size={16} />
                      </Link>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        ) : (
          <Empty>暂无运行</Empty>
        )}
      </Panel>
      {create && (
        <CreateRunModal
          onClose={() =>
            setParams((previous) => {
              previous.delete("create");
              return previous;
            })
          }
          onCreated={(run) => navigate(`/runs/${run.id}`)}
        />
      )}
    </>
  );
}

function CreateRunModal({
  onClose,
  onCreated,
}: {
  onClose: () => void;
  onCreated: (run: Run) => void;
}) {
  const { groupPath } = useWorkspace();
  const datasets = useResource<Dataset[]>(`${groupPath}/datasets`, []);
  const workflows = useResource<Workflow[]>(`${groupPath}/workflows`, []);
  const prompts = useResource<Prompt[]>(`${groupPath}/prompts`, []);
  const connectors = useResource<Connector[]>(`${projectPath}/connectors`, []);
  const suites = useResource<EvaluationSuite[]>(
    `${groupPath}/evaluation-suites`,
    [],
  );
  const [snapshots, setSnapshots] = useState<
    Array<Snapshot & { dataset_name: string }>
  >([]);
  const [snapshotLoading, setSnapshotLoading] = useState(true);
  const [snapshotId, setSnapshotId] = useState("");
  const [workflowId, setWorkflowId] = useState("");
  const [promptId, setPromptId] = useState("");
  const [connectorId, setConnectorId] = useState("");
  const [suiteId, setSuiteId] = useState("rules-v1");
  const [kind, setKind] = useState("baseline");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const key = useRef(crypto.randomUUID());
  useEffect(() => {
    if (datasets.loading) return;
    let current = true;
    setSnapshotLoading(true);
    void Promise.all(
      datasets.data.map(async (dataset) => {
        const detail = await api<DatasetDetail>(`${groupPath}/datasets/${dataset.id}`);
        return detail.snapshots.map((item) => ({
          ...item,
          dataset_name: dataset.name,
        }));
      }),
    )
      .then((results) => {
        if (current)
          setSnapshots(
            results
              .flat()
              .sort((a, b) => b.created_at.localeCompare(a.created_at)),
          );
      })
      .catch((cause) => {
        if (current) setError(message(cause));
      })
      .finally(() => {
        if (current) setSnapshotLoading(false);
      });
    return () => {
      current = false;
    };
  }, [datasets.data, datasets.loading]);
  const selectedSnapshot = snapshotId || snapshots[0]?.id || "";
  const selectedWorkflow =
    workflowId ||
    [...(workflows.data[0]?.versions ?? [])].sort(
      (a, b) => b.number - a.number,
    )[0]?.id ||
    "";
  const selectedPrompt = promptId || prompts.data[0]?.current_version_id || "";
  const targetConnectors = connectors.data.filter(item => item.enabled !== false);
  const selectedConnector =
    connectorId ||
    targetConnectors.find((item) => item.type === "replay")?.id ||
    targetConnectors[0]?.id ||
    "";
  const selectedWorkflowVersion = workflows.data
    .flatMap((workflow) => workflow.versions)
    .find((version) => version.id === selectedWorkflow);
  const requiresAgent = selectedWorkflowVersion?.nodes.some((node) => node.type === "agent") ?? false;
  async function submit(event: React.FormEvent) {
    event.preventDefault();
    setBusy(true);
    setError("");
    try {
      const run = await api<Run>(`${groupPath}/runs`, {
        method: "POST",
        headers: { "Idempotency-Key": key.current },
        body: JSON.stringify({
          snapshot_id: selectedSnapshot,
          workflow_version_id: selectedWorkflow,
          ...(requiresAgent ? {
            prompt_version_id: selectedPrompt,
            connector_id: selectedConnector,
          } : {}),
          evaluation_suite_id: suiteId,
          kind,
        }),
      });
      onCreated(run);
    } catch (cause) {
      setError(message(cause));
    } finally {
      setBusy(false);
    }
  }
  function change(setter: (value: string) => void, value: string) {
    setter(value);
    key.current = crypto.randomUUID();
  }
  return (
    <Modal title="新建运行" onClose={onClose}>
      <form onSubmit={(event) => void submit(event)}>
        <div className="modal-body">
          <ErrorNotice>
            {error ||
              datasets.error ||
              workflows.error ||
              (requiresAgent && (prompts.error || connectors.error)) ||
              suites.error}
          </ErrorNotice>
          <Field label="数据快照">
            <select
              required
              value={selectedSnapshot}
              onChange={(event) => change(setSnapshotId, event.target.value)}
              disabled={snapshotLoading}
            >
              <option value="" disabled>
                {snapshotLoading ? "加载中" : "选择快照"}
              </option>
              {snapshots.map((item) => (
                <option key={item.id} value={item.id}>
                  {item.dataset_name} · {shortId(item.id)} · {item.sample_count}{" "}
                  条
                </option>
              ))}
            </select>
          </Field>
          <Field label="工作流版本">
            <select
              required
              value={selectedWorkflow}
              onChange={(event) => change(setWorkflowId, event.target.value)}
            >
              <option value="" disabled>
                选择版本
              </option>
              {workflows.data.map((item) => (
                <optgroup label={item.name} key={item.id}>
                  {[...item.versions]
                    .sort((a, b) => b.number - a.number)
                    .map((version) => (
                      <option key={version.id} value={version.id}>
                        {item.name} · v{version.number}
                      </option>
                    ))}
                </optgroup>
              ))}
            </select>
          </Field>
          {requiresAgent && <Field label="提示词版本">
            <select
              required
              value={selectedPrompt}
              onChange={(event) => change(setPromptId, event.target.value)}
            >
              <option value="" disabled>
                选择版本
              </option>
              {prompts.data.map((item) => (
                <optgroup label={item.name} key={item.id}>
                  {[...item.versions]
                    .sort((a, b) => b.number - a.number)
                    .map((version) => (
                      <option key={version.id} value={version.id}>
                        {item.name} · v{version.number}
                        {version.id === item.current_version_id
                          ? " · 当前"
                          : ""}
                      </option>
                    ))}
                </optgroup>
              ))}
            </select>
          </Field>}
          <Field label="评估套件">
            <select
              required
              value={suiteId}
              disabled={suites.loading}
              onChange={(event) => change(setSuiteId, event.target.value)}
            >
              {suites.data.map((suite) => (
                <option key={suite.id} value={suite.id}>
                  {suite.name} · v{suite.version}
                </option>
              ))}
            </select>
          </Field>
          <div className="form-grid">
            {requiresAgent && <Field label="连接器">
              <select
                required
                value={selectedConnector}
                onChange={(event) => change(setConnectorId, event.target.value)}
              >
                <option value="" disabled>
                  选择连接器
                </option>
                {targetConnectors.map((item) => (
                  <option value={item.id} key={item.id}>
                    {item.name}
                  </option>
                ))}
              </select>
            </Field>}
            <Field label="运行类型">
              <select
                value={kind}
                onChange={(event) => change(setKind, event.target.value)}
              >
                <option value="baseline">基线</option>
                <option value="evaluation">测评</option>
                <option value="diagnostic">诊断</option>
              </select>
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
                !selectedSnapshot ||
                !selectedWorkflow ||
                (requiresAgent && (!selectedPrompt || !selectedConnector)) ||
                suites.loading ||
                !suites.data.some((suite) => suite.id === suiteId)
              }
            >
              <Play size={15} />
              {busy ? "创建中" : "启动运行"}
            </button>
          </div>
        </div>
      </form>
    </Modal>
  );
}

export function RunDetailPage() {
  const { groupPath } = useWorkspace();
  const { id } = useParams<{ id: string }>();
  const [runState, setRun] = useState<RunDetail | null>(null);
  const run = runState?.id === id ? runState : null;
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [connection, setConnection] = useState("连接中");
  const [tab, setTab] = useState("samples");
  const [sampleId, setSampleId] = useState("");
  const [filter, setFilter] = useState("");
  const [events, setEvents] = useState<RunEvent[]>([]);
  const cursor = useRef(0);
  const currentId = useRef(id);
  currentId.current = id;
  const mounted = useRef(false);
  const fetchRun = useCallback(async () => {
    if (!id || !mounted.current) return;
    try {
      const result = await api<RunDetail>(`${groupPath}/runs/${id}`);
      if (mounted.current && currentId.current === id) {
        setRun((previous) =>
          previous?.id === result.id && previous.revision > result.revision
            ? previous
            : result,
        );
        cursor.current = Math.max(cursor.current, result.event_cursor);
        setError("");
      }
    } catch (cause) {
      if (mounted.current && currentId.current === id) setError(message(cause));
    } finally {
      if (mounted.current && currentId.current === id) setLoading(false);
    }
  }, [id, groupPath]);
  useEffect(() => {
    mounted.current = true;
    setRun(null);
    setLoading(true);
    setError("");
    setEvents([]);
    cursor.current = 0;
    void fetchRun();
    return () => {
      mounted.current = false;
    };
  }, [fetchRun]);
  const active = !!run && activeStatuses.includes(run.status);
  const ready = !!run;
  useEffect(() => {
    if (!id || !ready || !active) {
      setConnection("已结束");
      return;
    }
    setConnection("连接中");
    const stream = new EventSource(
      `/api/v1${groupPath}/runs/${id}/events?cursor=${cursor.current}`,
    );
    let updateTimer: number | undefined;
    stream.onopen = () => setConnection("已连接");
    stream.onerror = () => setConnection("重连中");
    stream.addEventListener("run", (event) => {
      const eventId = Number(event.lastEventId);
      if (eventId && eventId <= cursor.current) return;
      if (eventId) cursor.current = eventId;
      try {
        const parsed = JSON.parse(event.data) as RunEvent;
        setEvents((previous) => [
          ...previous.slice(-49),
          { ...parsed, id: eventId || `${Date.now()}` },
        ]);
      } catch {
        /* State is read from the API snapshot. */
      }
      window.clearTimeout(updateTimer);
      updateTimer = window.setTimeout(() => void fetchRun(), 100);
    });
    stream.addEventListener("reset", () => {
      cursor.current = 0;
      void fetchRun();
    });
    return () => {
      stream.close();
      window.clearTimeout(updateTimer);
    };
  }, [id, ready, active, fetchRun]);
  useEffect(() => {
    if (!active) return;
    const timer = window.setInterval(
      () => void fetchRun(),
      connection === "已连接" ? 15000 : 4000,
    );
    return () => window.clearInterval(timer);
  }, [active, connection, fetchRun]);
  async function cancel() {
    if (!id) return;
    setBusy(true);
    setError("");
    try {
      await post<Run>(`${groupPath}/runs/${id}/cancel`);
      await fetchRun();
    } catch (cause) {
      setError(message(cause));
    } finally {
      setBusy(false);
    }
  }
  async function exportReport() {
    setBusy(true);
    setError("");
    try {
      downloadJson(
        `harness-${id}.json`,
        await api<unknown>(`${groupPath}/runs/${id}/report`),
      );
    } catch (cause) {
      setError(message(cause));
    } finally {
      setBusy(false);
    }
  }
  const sample = run?.samples.find((item) => item.sample_id === sampleId);
  const samples = (run?.samples ?? []).filter(
    (item) => !filter || item.status === filter,
  );
  return (
    <>
      <Link className="back-link" to="/runs">
        <ArrowLeft size={14} />
        运行
      </Link>
      <PageHeader title={shortId(id)}>
        {active && run?.status !== "cancelling" && (
          <button
            className="button danger"
            onClick={() => void cancel()}
            disabled={busy}
          >
            <Square size={14} />
            取消运行
          </button>
        )}
        <button
          className="button"
          onClick={() => void exportReport()}
          disabled={busy || !run || active}
        >
          <Download size={15} />
          导出报告
        </button>
      </PageHeader>
      <ErrorNotice>{error || run?.error}</ErrorNotice>
      {loading ? (
        <Loading />
      ) : !run ? (
        <Panel>
          <Empty>运行不存在</Empty>
        </Panel>
      ) : (
        <>
          <div className="run-status-line">
            <StatusBadge status={run.status} />
            {run.evaluation_validity && (
              <StatusBadge status={run.evaluation_validity} />
            )}
            <span className="type-tag">{kinds[run.kind] ?? run.kind}</span>
            <span className="muted">{dateTime(run.created_at)}</span>
            {active && (
              <span
                className={`stream-state ${connection === "已连接" ? "connected" : ""}`}
              >
                {connection === "已连接" ? (
                  <Wifi size={13} />
                ) : (
                  <WifiOff size={13} />
                )}
                {connection}
              </span>
            )}
            <span className="revision mono">rev {run.revision}</span>
          </div>
          <div className="stats-grid">
            <Stat
              label="样本进度"
              value={
                <>
                  {run.processed}
                  <small> / {run.total}</small>
                </>
              }
              secondary={
                <Progress processed={run.processed} total={run.total} />
              }
            />
            <Stat
              label="综合评分"
              value={run.score === null ? "—" : run.score.toFixed(1)}
              secondary="100 分制"
            />
            <Stat
              label="成功 / 失败"
              value={
                <>
                  {run.succeeded}
                  <small>
                    {" "}
                    /{" "}
                    <span className={run.failed ? "text-danger" : ""}>
                      {run.failed}
                    </span>
                  </small>
                </>
              }
              secondary={run.total ? percent(run.succeeded / run.total) : "—"}
            />
            <Stat
              label="费用"
              value={run.cost === null ? "未知" : number(run.cost, 4)}
            />
          </div>
          <Panel>
            <div className="tabs">
              {[
                ["samples", "样本"],
                ["metrics", "指标"],
                ["manifest", "运行配置"],
                ["events", "事件"],
              ].map(([value, title]) => (
                <button
                  key={value}
                  className={tab === value ? "active" : ""}
                  onClick={() => setTab(value)}
                >
                  {title}
                  {value === "samples" && <span>{run.samples.length}</span>}
                </button>
              ))}
            </div>
            {tab === "samples" && (
              <>
                <div className="data-toolbar">
                  <select
                    value={filter}
                    onChange={(event) => setFilter(event.target.value)}
                    aria-label="样本状态"
                  >
                    <option value="">全部状态</option>
                    {[
                      "pending",
                      "running",
                      "succeeded",
                      "failed",
                      "skipped",
                      "cancelled",
                    ].map((value) => (
                      <option value={value} key={value}>
                        {statusName(value)}
                      </option>
                    ))}
                  </select>
                  <span className="toolbar-count">{samples.length} 条</span>
                </div>
                {samples.length ? (
                  <div className="table-scroll">
                    <table>
                      <thead>
                        <tr>
                          <th>样本 ID</th>
                          <th>划分</th>
                          <th>状态</th>
                          <th>节点</th>
                          <th className="align-right">评分</th>
                          <th />
                        </tr>
                      </thead>
                      <tbody>
                        {samples.map((item) => (
                          <tr
                            className="clickable-row"
                            key={item.sample_id}
                            onClick={() => setSampleId(item.sample_id)}
                          >
                            <td className="mono strong">{item.sample_id}</td>
                            <td>
                              {
                                {
                                  optimization: "优化集",
                                  validation: "验证集",
                                  test: "测试集",
                                }[item.split]
                              }
                            </td>
                            <td>
                              <StatusBadge status={item.status} />
                            </td>
                            <td>
                              <div className="node-dots">
                                {item.nodes.map((node) => (
                                  <span
                                    key={node.node_id}
                                    className="node-dot" data-tone={statusTone(node.status)}
                                    title={`${node.node_id} · ${statusName(node.status)}`}
                                  />
                                ))}
                              </div>
                            </td>
                            <td className="mono align-right strong">
                              {item.score === null
                                ? "—"
                                : item.score.toFixed(1)}
                            </td>
                            <td className="align-right">
                              <ChevronRight size={15} />
                            </td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                ) : (
                  <Empty>暂无样本</Empty>
                )}
              </>
            )}
            {tab === "metrics" && <MetricTable metrics={run.metrics} />}
            {tab === "manifest" && (
              <pre className="json-view">{stringify(run.manifest)}</pre>
            )}
            {tab === "events" &&
              (events.length ? (
                <div className="event-list">
                  {[...events].reverse().map((event) => (
                    <div key={event.id}>
                      <span className="mono muted">#{event.id}</span>
                      <StatusBadge status={event.status} />
                      <span className="mono">
                        {event.processed} / {event.total}
                      </span>
                      <span className="muted mono">rev {event.revision}</span>
                    </div>
                  ))}
                </div>
              ) : (
                <Empty>暂无事件</Empty>
              ))}
          </Panel>
          <RunEvaluations
            key={run.id}
            runId={run.id}
            canCreate={!active && run.status === "completed"}
          />
        </>
      )}
      {sample && (
        <SampleDetailModal sample={sample} onClose={() => setSampleId("")} />
      )}
    </>
  );
}

function SampleDetailModal({
  sample,
  onClose,
}: {
  sample: SampleRun;
  onClose: () => void;
}) {
  const [nodeId, setNodeId] = useState("");
  const node =
    sample.nodes.find((item) => item.node_id === nodeId) ?? sample.nodes[0];
  return (
    <Modal title={sample.sample_id} onClose={onClose} wide>
      <div className="modal-body">
        <div className="inline-metadata">
          <StatusBadge status={sample.status} />
          <span className="mono">
            {sample.score === null ? "—" : sample.score.toFixed(1)} / 100
          </span>
        </div>
        <ErrorNotice>{sample.error}</ErrorNotice>
        <div className="artifact-grid">
          <div className="artifact-block">
            <h3>输入</h3>
            <pre>{stringify(sample.input)}</pre>
          </div>
          <div className="artifact-block">
            <h3>参考</h3>
            <pre>{stringify(sample.target)}</pre>
          </div>
        </div>
        <div className="sample-node-tabs">
          {sample.nodes.map((item) => (
            <button
              key={item.node_id}
              className={node?.node_id === item.node_id ? "active" : ""}
              onClick={() => setNodeId(item.node_id)}
            >
              {item.node_id}
              <span className="node-dot" data-tone={statusTone(item.status)} />
            </button>
          ))}
        </div>
        {node && (
          <>
            <div className="node-metadata">
              <StatusBadge status={node.status} />
              <span className="mono muted">{node.duration_ms} ms</span>
              <span className="muted">{node.attempts.length} 次尝试</span>
            </div>
            <ErrorNotice>{node.error}</ErrorNotice>
            <div className="artifact-block">
              <h3>节点输出</h3>
              <pre>{stringify(node.output)}</pre>
            </div>
            <details>
              <summary>尝试记录</summary>
              <pre className="json-view">{stringify(node.attempts)}</pre>
            </details>
          </>
        )}
        <MetricTable metrics={sample.metrics} />
        <ErrorNotice>{sample.evaluation_error}</ErrorNotice>
        <JudgeEvidence evidence={sample.evidence} />
      </div>
      <div className="modal-footer">
        <span />
        <button className="button" onClick={onClose}>
          <Check size={14} />
          关闭
        </button>
      </div>
    </Modal>
  );
}
