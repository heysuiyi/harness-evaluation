import { useWorkspace } from "./workspace/WorkspaceContext";
import { useEffect } from "react";
import { Link } from "react-router-dom";
import { number, shortId, stringify } from "../api/client";
import type { Optimization, RunDetail } from "../api/types";
import { useResource } from "../api/useResource";
import { ErrorNotice, Loading, StatusBadge } from "../components/ui";
import { MetricTable } from "../components/MetricTable";
import { JudgeEvidence } from "../components/JudgeEvidence";
import { operatorNames } from "./workspace/optimizationLabels";

const featureNames: Record<string, string> = {
  input_bytes: "输入字节",
  text_characters: "文本字符",
  json_depth: "JSON 深度",
  leaf_count: "叶子字段",
  array_items: "数组元素",
  reference_leaf_count: "参考答案字段",
  missing_bindings: "缺失绑定",
  input_schema_valid: "输入结构",
};

export function OptimizationTaskDetails({ session }: { session: Optimization }) {
  const { groupPath } = useWorkspace();
  const runId = session.incumbent_run_id || session.baseline_run_id;
  const aggregated = session.incumbent_optimization;
  const run = useResource<RunDetail | null>(runId && !aggregated ? `${groupPath}/runs/${runId}` : null, null);
  useEffect(() => {
    if (runId) void run.refresh();
  }, [runId, session.status, session.stage, session.rounds_used, run.refresh]);
  const rows = (session.analysis?.sample_features ?? []).filter((item): item is Record<string, unknown> => Boolean(item) && typeof item === "object" && !Array.isArray(item));
  const availableFeatures = Object.keys(featureNames).filter((key) => rows.some((row) => key in row));
  const evaluation = aggregated || run.data;
  const failures = (evaluation?.samples ?? []).filter((sample) => sample.error || sample.evaluation_error || sample.score !== null && sample.score < 100);
  return <div className="task-details stack">
    <dl className="detail-list">
      {(session.objective || session.task_contract?.objective) && <div><dt>历史任务目标</dt><dd>{session.objective || session.task_contract?.objective}</dd></div>}
      <div><dt>策略</dt><dd>{session.strategy?.mode === "fixed" ? "固定" : "自动路由"} · {session.strategy?.operators.map((item) => operatorNames[item] ?? item).join("、") || "—"}</dd></div>
      <div><dt>评估校准</dt><dd><StatusBadge status={session.calibration_status || "uncalibrated"} /></dd></div>
      <div><dt>首个生成批次</dt><dd>{runId ? <Link to={`/runs/${runId}`}>{shortId(runId)}</Link> : "—"}</dd></div>
    </dl>
    {!!session.warnings?.length && <ul className="validation-messages">{session.warnings.map((warning, index) => <li key={index}>{warning}</li>)}</ul>}
    {session.analysis && <details>
      <summary>输入量化 · {session.analysis.analysis_method === "deterministic_rules" ? "本地规则" : String(session.analysis.analysis_method || "方法未标注")}</summary>
      {!!rows.length && <div className="table-scroll"><table><thead><tr><th>样本</th><th>来源分组</th>{availableFeatures.map((key) => <th key={key}>{featureNames[key]}</th>)}</tr></thead><tbody>
        {rows.map((row, index) => <tr key={String(row.sample_id ?? index)}><td>{String(row.sample_id ?? "—")}</td><td>{String(row.group_key ?? "—")}</td>{availableFeatures.map((key) => <td key={key} className="mono">{typeof row[key] === "number" ? number(row[key]) : typeof row[key] === "boolean" ? row[key] ? "通过" : "未通过" : stringify(row[key]) ?? "—"}</td>)}</tr>)}
      </tbody></table></div>}
      <pre className="json-view">{stringify({ coverage: session.analysis.coverage, requirements: session.analysis.requirements, hash: session.analysis.hash })}</pre>
    </details>}
    {runId && <details>
      <summary>当前优选 · 维度与问题证据</summary>
      <ErrorNotice>{run.error}</ErrorNotice>
      {!aggregated && run.loading ? <Loading /> : evaluation && <>
        <div className="inline-metadata"><span>完整优化集</span><span>{number(evaluation.total)} 条样本</span><StatusBadge status={evaluation.evaluation_validity ?? "unavailable"} /></div>
        <MetricTable metrics={evaluation.metrics} />
        <div className="table-scroll"><table><thead><tr><th>样本</th><th>划分</th><th>执行状态</th><th>分数</th><th>证据</th></tr></thead><tbody>
          {failures.map((sample) => <tr key={sample.sample_id}><td>{sample.sample_id}</td><td>{{ optimization: "优化集", validation: "验证集", test: "测试集" }[sample.split]}</td><td><StatusBadge status={sample.status} /></td><td>{number(sample.score, 2)}</td><td><details><summary>查看</summary><ErrorNotice>{sample.error || sample.evaluation_error}</ErrorNotice><MetricTable metrics={sample.metrics} /><JudgeEvidence evidence={sample.evidence} /><pre className="json-view">{stringify({ output: sample.output, reference: sample.target })}</pre></details></td></tr>)}
        </tbody></table></div>
      </>}
    </details>}
    {session.final_evaluation && <details>
      <summary>最终测试 · {number(session.final_evaluation.total)} 条样本</summary>
      <div className="table-scroll"><table><thead><tr><th>版本</th><th>分数</th><th>评分有效性</th><th>生成批次</th></tr></thead><tbody>
        {[["原始基线", session.final_baseline], ["最终优选", session.final_evaluation]].map(([label, item]) => {
          if (!item || typeof item === "string") return null;
          return <tr key={String(label)}><td>{String(label)}</td><td>{number(item.score, 2)}</td><td><StatusBadge status={item.evaluation_validity} /></td><td>{item.run_ids.map((id) => <Link key={id} className="batch-link" to={`/runs/${id}`}>{shortId(id)}</Link>)}</td></tr>;
        })}
      </tbody></table></div>
      <MetricTable metrics={session.final_evaluation.metrics} />
    </details>}
    {session.comparison !== undefined && <details><summary>配对比较</summary><pre className="json-view">{stringify(session.comparison)}</pre></details>}
    {session.final_test_confidence_interval !== undefined && <details><summary>最终测试区间</summary><pre className="json-view">{stringify(session.final_test_confidence_interval)}</pre></details>}
    <details><summary>冻结配置</summary><pre className="json-view">{stringify({ task_contract: session.task_contract, roles: session.roles, strategy: session.strategy, budget: session.budget })}</pre></details>
  </div>;
}
