import { useWorkspace } from "./workspace/WorkspaceContext";
import { useEffect, useState } from "react";
import { ArrowUpRight, Square } from "lucide-react";
import { Link, useSearchParams } from "react-router-dom";
import { operatorNames, stageNames } from "./workspace/optimizationLabels";
import { OptimizationTaskDetails } from "./OptimizationTaskDetails";
import {
  dateTime,
  message,
  number,
  post,
  shortId,
  stringify,
} from "../api/client";
import type { Optimization } from "../api/types";
import { useResource } from "../api/useResource";
import {
  activeStatuses,
  Empty,
  ErrorNotice,
  Loading,
  Modal,
  PageHeader,
  StatusBadge,
} from "../components/ui";

export function OptimizationPage() {
  const [params] = useSearchParams();
  const { groupPath } = useWorkspace();
  const sessions = useResource<Optimization[]>(
    `${groupPath}/optimization-sessions`,
    [],
  );
  const [selectedId, setSelectedId] = useState(params.get("session") || "");
  const [search, setSearch] = useState("");
  const [status, setStatus] = useState("");
  const visible = sessions.data.filter(item => (!status || item.status === status) && (item.id + " " + (item.objective || "")).toLowerCase().includes(search.toLowerCase()));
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
      await post(`${groupPath}/optimization-sessions/${selected.id}/cancel`);
      await sessions.refresh();
    } catch (cause) {
      setError(message(cause));
    } finally {
      setBusy(false);
    }
  }
  async function resume() {
    if (!selected || selected.status !== "waiting_auth" || (selected as Optimization & { resume_policy?: string }).resume_policy !== "preflight_only") return;
    setBusy(true);
    setError("");
    try {
      await post(`${groupPath}/optimization-sessions/${selected.id}/resume`, {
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
      <PageHeader title="实验记录">
        <Link className="button primary" to="/datasets">准备新实验</Link>
      </PageHeader>
      <ErrorNotice>{sessions.error || error}</ErrorNotice>
      <div className="management-tools"><input aria-label="搜索实验" placeholder="搜索实验 ID" value={search} onChange={e => setSearch(e.target.value)} /><select aria-label="实验状态" value={status} onChange={e => setStatus(e.target.value)}><option value="">全部状态</option><option value="running">运行中</option><option value="completed">已完成</option><option value="failed">失败</option><option value="cancelled">已取消</option><option value="waiting_auth">待授权</option></select></div>
      {sessions.loading ? <Loading /> : visible.length ? <div className="management-records">{visible.map(item => <button className="management-record" key={item.id} onClick={() => setSelectedId(item.id)}><span><strong>{shortId(item.id)}</strong><small>{dateTime(item.created_at)} · {item.calls_used} 次调用</small></span><StatusBadge status={item.status} /></button>)}</div> : <Empty>暂无匹配实验</Empty>}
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
              {selected.entry_mode === "task" && selected.status === "waiting_auth" && (selected as Optimization & { resume_policy?: string }).resume_policy === "preflight_only" && <>
                <Link className="button" to="/settings/models">模型授权</Link>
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
