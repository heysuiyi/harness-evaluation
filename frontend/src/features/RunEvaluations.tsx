import { useCallback, useEffect, useRef, useState } from "react";
import { ChevronRight, RefreshCw, Square } from "lucide-react";
import {
  api,
  dateTime,
  message,
  post,
  projectPath,
  shortId,
  stringify,
} from "../api/client";
import type { Evaluation, EvaluationSuite } from "../api/types";
import { useResource } from "../api/useResource";
import { MetricTable } from "../components/MetricTable";
import { JudgeEvidence } from "../components/JudgeEvidence";
import {
  activeStatuses,
  Empty,
  ErrorNotice,
  Field,
  Loading,
  Modal,
  Panel,
  StatusBadge,
} from "../components/ui";

export function RunEvaluations({
  runId,
  canCreate,
}: {
  runId: string;
  canCreate: boolean;
}) {
  const evaluations = useResource<Evaluation[]>(
    `/runs/${runId}/evaluations`,
    [],
  );
  const suites = useResource<EvaluationSuite[]>(
    `${projectPath}/evaluation-suites`,
    [],
  );
  const [create, setCreate] = useState(false);
  const [suiteId, setSuiteId] = useState("rules-v1");
  const [selectedId, setSelectedId] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const key = useRef(crypto.randomUUID());
  const refresh = useCallback(() => {
    void evaluations.refresh();
  }, [evaluations.refresh]);
  const active = evaluations.data.some((evaluation) =>
    activeStatuses.includes(evaluation.status),
  );
  useEffect(() => {
    if (!active) return;
    const timer = window.setInterval(() => void evaluations.refresh(), 3000);
    return () => window.clearInterval(timer);
  }, [active, evaluations.refresh]);
  async function submit(event: React.FormEvent) {
    event.preventDefault();
    setBusy(true);
    setError("");
    try {
      const created = await api<Evaluation>(`/runs/${runId}/evaluations`, {
        method: "POST",
        headers: { "Idempotency-Key": key.current },
        body: JSON.stringify({ evaluation_suite_id: suiteId }),
      });
      key.current = crypto.randomUUID();
      setCreate(false);
      await evaluations.refresh();
      setSelectedId(created.id);
    } catch (cause) {
      setError(message(cause));
    } finally {
      setBusy(false);
    }
  }
  return (
    <Panel
      title="重新评估"
      action={
        <button
          className="button"
          disabled={!canCreate}
          onClick={() => {
            setError("");
            setCreate(true);
          }}
        >
          <RefreshCw size={14} />
          重新评估
        </button>
      }
    >
      <ErrorNotice>{evaluations.error || error}</ErrorNotice>
      {evaluations.loading ? (
        <Loading />
      ) : evaluations.data.length ? (
        <div className="table-scroll">
          <table>
            <thead>
              <tr>
                <th>评估 ID</th>
                <th>套件</th>
                <th>状态</th>
                <th>有效性</th>
                <th className="align-right">评分</th>
                <th>创建时间</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {evaluations.data.map((evaluation) => (
                <tr
                  key={evaluation.id}
                  className="clickable-row"
                  onClick={() => setSelectedId(evaluation.id)}
                >
                  <td>
                    <button
                      className="text-button mono strong"
                      onClick={() => setSelectedId(evaluation.id)}
                    >
                      {shortId(evaluation.id)}
                    </button>
                  </td>
                  <td>
                    {evaluation.suite.name} · v{evaluation.suite.version}
                  </td>
                  <td>
                    <StatusBadge status={evaluation.status} />
                  </td>
                  <td>
                    {evaluation.evaluation_validity ? (
                      <StatusBadge status={evaluation.evaluation_validity} />
                    ) : (
                      "—"
                    )}
                  </td>
                  <td className="mono align-right">
                    {evaluation.score === null
                      ? "—"
                      : evaluation.score.toFixed(1)}
                  </td>
                  <td className="muted">{dateTime(evaluation.created_at)}</td>
                  <td>
                    <ChevronRight size={15} />
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ) : (
        <Empty>暂无重新评估</Empty>
      )}
      {create && (
        <Modal title="重新评估" onClose={() => setCreate(false)}>
          <form onSubmit={(event) => void submit(event)}>
            <div className="modal-body">
              <ErrorNotice>{error || suites.error}</ErrorNotice>
              <Field label="评估套件">
                <select
                  value={suiteId}
                  onChange={(event) => {
                    setSuiteId(event.target.value);
                    key.current = crypto.randomUUID();
                  }}
                  required
                  disabled={suites.loading}
                >
                  {suites.data.map((suite) => (
                    <option key={suite.id} value={suite.id}>
                      {suite.name} · v{suite.version}
                    </option>
                  ))}
                </select>
              </Field>
            </div>
            <div className="modal-footer">
              <span />
              <div>
                <button
                  className="button"
                  type="button"
                  onClick={() => setCreate(false)}
                >
                  取消
                </button>
                <button
                  className="button primary"
                  disabled={
                    busy ||
                    suites.loading ||
                    !suites.data.some((suite) => suite.id === suiteId)
                  }
                >
                  {busy ? "创建中" : "开始评估"}
                </button>
              </div>
            </div>
          </form>
        </Modal>
      )}
      {selectedId && (
        <EvaluationDetailModal
          id={selectedId}
          onClose={() => setSelectedId("")}
          onUpdated={refresh}
        />
      )}
    </Panel>
  );
}

function EvaluationDetailModal({
  id,
  onClose,
  onUpdated,
}: {
  id: string;
  onClose: () => void;
  onUpdated: () => void;
}) {
  const resource = useResource<Evaluation | null>(`/evaluations/${id}`, null);
  const evaluation = resource.data;
  const [sampleId, setSampleId] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const active = !!evaluation && activeStatuses.includes(evaluation.status);
  const sample = evaluation?.samples.find(
    (item) => item.sample_id === sampleId,
  );
  useEffect(() => {
    if (!active) return;
    const timer = window.setInterval(() => {
      void resource.refresh();
      onUpdated();
    }, 3000);
    return () => window.clearInterval(timer);
  }, [active, resource.refresh, onUpdated]);
  async function cancel() {
    setBusy(true);
    setError("");
    try {
      await post(`/evaluations/${id}/cancel`);
      await resource.refresh();
      onUpdated();
    } catch (cause) {
      setError(message(cause));
    } finally {
      setBusy(false);
    }
  }
  return (
    <Modal title={`评估 ${shortId(id)}`} onClose={onClose} wide>
      <div className="modal-body">
        <ErrorNotice>
          {resource.error || error || evaluation?.error}
        </ErrorNotice>
        {resource.loading ? (
          <Loading />
        ) : (
          evaluation && (
            <>
              <div className="inline-metadata">
                <StatusBadge status={evaluation.status} />
                {evaluation.evaluation_validity && (
                  <StatusBadge status={evaluation.evaluation_validity} />
                )}
                <span>
                  {evaluation.suite.name} · v{evaluation.suite.version}
                </span>
                <span className="mono">
                  {evaluation.score === null
                    ? "—"
                    : evaluation.score.toFixed(1)}{" "}
                  / 100
                </span>
              </div>
              <MetricTable metrics={evaluation.metrics} />
              <div className="table-scroll">
                <table>
                  <thead>
                    <tr>
                      <th>样本</th>
                      <th>状态</th>
                      <th className="align-right">评分</th>
                      <th />
                    </tr>
                  </thead>
                  <tbody>
                    {evaluation.samples.map((item) => (
                      <tr
                        key={item.sample_id}
                        className="clickable-row"
                        onClick={() => setSampleId(item.sample_id)}
                      >
                        <td className="mono">{item.sample_id}</td>
                        <td>
                          <StatusBadge status={item.status} />
                        </td>
                        <td className="mono align-right">
                          {item.score === null ? "—" : item.score.toFixed(1)}
                        </td>
                        <td>
                          <ChevronRight size={14} />
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
              {sample && (
                <div className="artifact-block">
                  <h3>{sample.sample_id}</h3>
                  <ErrorNotice>{sample.evaluation_error}</ErrorNotice>
                  <MetricTable metrics={sample.metrics} />
                  <JudgeEvidence evidence={sample.evidence} />
                </div>
              )}
              <details>
                <summary>评估套件快照</summary>
                <pre className="json-view">{stringify(evaluation.suite)}</pre>
              </details>
            </>
          )
        )}
      </div>
      <div className="modal-footer">
        <span />
        <div>
          {active && (
            <button
              className="button danger"
              disabled={busy || evaluation?.status === "cancelling"}
              onClick={() => void cancel()}
            >
              <Square size={14} />
              取消评估
            </button>
          )}
          <button className="button" onClick={onClose}>
            关闭
          </button>
        </div>
      </div>
    </Modal>
  );
}
