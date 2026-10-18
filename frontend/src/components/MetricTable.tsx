import { number, percent } from "../api/client";
import type { Metric } from "../api/types";
import { Empty } from "./ui";

const metricNames: Record<string, string> = {
  nonempty: "非空符合率",
  length: "字数符合率",
  sample_success: "样本成功率",
  keyword_coverage: "关键词覆盖率",
  model_score: "模型评分",
};
const ratioMetrics = new Set(Object.keys(metricNames));

export function MetricTable({ metrics }: { metrics: Metric[] }) {
  return metrics.length ? (
    <div className="table-scroll">
      <table>
        <thead>
          <tr>
            <th>指标</th>
            <th className="align-right">值</th>
            <th className="align-right">分子</th>
            <th className="align-right">分母</th>
            <th className="align-right">缺失</th>
          </tr>
        </thead>
        <tbody>
          {metrics.map((metric) => (
            <tr key={metric.key}>
              <td className="strong">
                {metricNames[metric.key] ?? metric.key}
              </td>
              <td className="align-right mono strong">
                {metric.value === null
                  ? "不可用"
                  : ratioMetrics.has(metric.key)
                    ? percent(metric.value)
                    : number(metric.value, 2)}
              </td>
              <td className="align-right mono muted">
                {number(metric.numerator, 2)}
              </td>
              <td className="align-right mono muted">
                {number(metric.denominator)}
              </td>
              <td
                className={`align-right mono ${metric.missing_count ? "text-danger" : "muted"}`}
              >
                {number(metric.missing_count)}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  ) : (
    <Empty>暂无指标</Empty>
  );
}
