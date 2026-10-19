import {
  ArrowRight,
  ArrowUpRight,
  Database,
  FlaskConical,
  ListVideo,
  Play,
  TextCursorInput,
} from "lucide-react";
import { Link } from "react-router-dom";
import { dateTime, number, projectPath, shortId } from "../api/client";
import type { Overview } from "../api/types";
import { useResource } from "../api/useResource";
import {
  DetailLink,
  Empty,
  ErrorNotice,
  Loading,
  PageHeader,
  Panel,
  Progress,
  Stat,
  StatusBadge,
} from "../components/ui";

export function OverviewPage() {
  const { data, loading, error } = useResource<Overview | null>(
    `${projectPath}/overview`,
    null,
  );
  return (
    <>
      <PageHeader title="概览">
        <Link className="button primary" to="/optimization?create=1">
          <Play size={15} />
          新建优化任务
        </Link>
      </PageHeader>
      <ErrorNotice>{error}</ErrorNotice>
      <div className="stats-grid">
        <Stat
          label="数据集"
          value={loading ? "—" : number(data?.dataset_count)}
          secondary={
            <>
              <Database size={13} />
              {number(data?.sample_count)} 条样本
            </>
          }
        />
        <Stat
          label="运行总数"
          value={loading ? "—" : number(data?.run_count)}
          secondary={
            <>
              <ListVideo size={13} />
              {number(data?.active_runs)} 个进行中
            </>
          }
        />
        <Stat
          label="最近评分"
          value={
            typeof data?.latest_score === "number"
              ? data?.latest_score.toFixed(1)
              : "—"
          }
          secondary={<span>100 分制</span>}
        />
        <Stat
          label="提示词"
          value={loading ? "—" : number(data?.prompt_count)}
        />
      </div>
      <Panel
        title="最近运行"
        action={<DetailLink to="/runs">全部运行</DetailLink>}
      >
        {loading ? (
          <Loading />
        ) : data?.recent_runs?.length ? (
          <div className="table-scroll">
            <table>
              <thead>
                <tr>
                  <th>运行 ID</th>
                  <th>类型</th>
                  <th>状态</th>
                  <th className="progress-column">样本进度</th>
                  <th className="align-right">评分</th>
                  <th>创建时间</th>
                  <th />
                </tr>
              </thead>
              <tbody>
                {data?.recent_runs.map((run) => (
                  <tr key={run.id}>
                    <td>
                      <Link className="mono strong" to={`/runs/${run.id}`}>
                        {shortId(run.id)}
                      </Link>
                    </td>
                    <td>
                      {(
                        {
                          baseline: "基线",
                          candidate: "候选",
                          evaluation: "测评",
                          diagnostic: "诊断",
                        } as Record<string, string>
                      )[run.kind] ?? run.kind}
                    </td>
                    <td>
                      <StatusBadge status={run.status} />
                    </td>
                    <td>
                      <Progress
                        processed={run.processed ?? 0}
                        total={run.total ?? 0}
                      />
                    </td>
                    <td className="align-right mono strong">
                      {typeof run.score === "number"
                        ? run.score.toFixed(1)
                        : "—"}
                    </td>
                    <td className="muted">{dateTime(run.created_at)}</td>
                    <td>
                      <Link
                        className="icon-button"
                        aria-label="运行详情"
                        to={`/runs/${run.id}`}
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
      <div className="quick-links">
        <Link to="/datasets">
          <Database size={18} />
          <strong>数据集</strong>
          <ArrowRight size={17} />
        </Link>
        <Link to="/optimization">
          <FlaskConical size={18} />
          <strong>优化任务</strong>
          <ArrowRight size={17} />
        </Link>
        <Link to="/prompts">
          <TextCursorInput size={18} />
          <strong>提示词版本</strong>
          <ArrowRight size={17} />
        </Link>
      </div>
    </>
  );
}
