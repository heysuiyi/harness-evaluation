import { useEffect, useId, useRef } from "react";
import type { ReactNode } from "react";
import { AlertCircle, ArrowUpRight, LoaderCircle, X } from "lucide-react";
import { Link } from "react-router-dom";

const statuses: Record<string, string> = {
  created: "已创建",
  validating: "校验中",
  queued: "排队中",
  pending: "待执行",
  ready: "就绪",
  running: "运行中",
  evaluating: "评估中",
  completed: "已完成",
  succeeded: "成功",
  failed: "失败",
  cancelling: "取消中",
  cancelled: "已取消",
  skipped: "已跳过",
  selected: "已选中",
  rejected: "已拒绝",
  active: "已激活",
  valid: "有效",
  ok: "通过",
  invalid: "无效",
  insufficient: "证据不足",
  inconclusive: "证据不足",
  screened_out: "筛选淘汰",
  review_required: "待复核",
  unavailable: "不可用",
  outcome_unknown: "结果未知",
  unavailable_missing_reference: "参考缺失",
  proposing: "生成中",
  proposed: "已生成",
  not_executed: "未执行",
  unavailable_scoring: "评分不可用",
  connected: "已连接",
  disconnected: "未连接",
  awaiting_authorization: "待授权",
  expired: "已过期",
  error: "错误",
  waiting_review: "待复核",
  waiting_auth: "待授权",
  uncalibrated: "未校准",
  human_reviewed: "已人工校准",
  no_improvement: "未改善",
  unchanged: "无变化",
  business_failed: "业务未通过",
  evaluator_failed: "评分失败",
  reference_missing: "标杆缺失",
  not_applicable: "不适用",
  profiling: "数据量化中",
  initializing: "提示词初始化中",
  baselining: "建立基线中",
  screening: "候选筛选中",
  final_testing: "独立测试中",
};
export const statusName = (status: string) => statuses[status] ?? status;
export const activeStatuses = [
  "created",
  "validating",
  "queued",
  "running",
  "evaluating",
  "cancelling",
];
export function StatusBadge({ status }: { status: string }) {
  return (
    <span className={`status status-${status}`}>
      <i />
      {statusName(status)}
    </span>
  );
}
export function ErrorNotice({ children }: { children?: ReactNode }) {
  return children ? (
    <div className="error-notice" role="alert">
      <AlertCircle size={16} />
      <span>{children}</span>
    </div>
  ) : null;
}
export function Empty({ children = "暂无记录" }: { children?: ReactNode }) {
  return <div className="empty-state">{children}</div>;
}
export function Loading() {
  return (
    <div className="empty-state">
      <LoaderCircle size={20} className="spin" />
      <span>加载中</span>
    </div>
  );
}
export function PageHeader({
  title,
  children,
}: {
  title: string;
  children?: ReactNode;
}) {
  return (
    <header className="page-header">
      <h1>{title}</h1>
      <div className="header-actions">{children}</div>
    </header>
  );
}
export function Panel({
  title,
  action,
  children,
  className = "",
}: {
  title?: string;
  action?: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  return (
    <section className={`panel ${className}`}>
      {(title || action) && (
        <div className="panel-heading">
          <h2>{title}</h2>
          {action}
        </div>
      )}
      {children}
    </section>
  );
}
export function Modal({
  title,
  children,
  onClose,
  wide = false,
}: {
  title: string;
  children: ReactNode;
  onClose: () => void;
  wide?: boolean;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const titleId = useId();
  useEffect(() => {
    ref.current?.showModal();
  }, []);
  return (
    <dialog
      ref={ref}
      aria-labelledby={titleId}
      className={`modal ${wide ? "modal-wide" : ""}`}
      onCancel={onClose}
      onClick={(event) => {
        if (event.target === ref.current) {
          const rect = ref.current.getBoundingClientRect();
          if (
            event.clientX < rect.left ||
            event.clientX > rect.right ||
            event.clientY < rect.top ||
            event.clientY > rect.bottom
          )
            onClose();
        }
      }}
    >
      <div className="modal-heading">
        <h2 id={titleId}>{title}</h2>
        <button
          type="button"
          className="icon-button"
          onClick={onClose}
          aria-label="关闭"
        >
          <X size={18} />
        </button>
      </div>
      {children}
    </dialog>
  );
}
export function Field({
  label,
  children,
  className = "",
}: {
  label: string;
  children: ReactNode;
  className?: string;
}) {
  return (
    <label className={`field ${className}`}>
      <span>{label}</span>
      {children}
    </label>
  );
}
export function Stat({
  label,
  value,
  secondary,
}: {
  label: string;
  value: ReactNode;
  secondary?: ReactNode;
}) {
  return (
    <div className="stat">
      <span className="stat-label">{label}</span>
      <strong>{value}</strong>
      {secondary && <div className="stat-secondary">{secondary}</div>}
    </div>
  );
}
export function DetailLink({
  to,
  children,
}: {
  to: string;
  children: ReactNode;
}) {
  return (
    <Link className="detail-link" to={to}>
      {children}
      <ArrowUpRight size={14} />
    </Link>
  );
}
export function Progress({
  processed,
  total,
}: {
  processed: number;
  total: number;
}) {
  return (
    <div className="progress-pair">
      <div className="progress-track">
        <span
          style={{
            width: total ? `${Math.min(processed / total, 1) * 100}%` : "0%",
          }}
        />
      </div>
      <span className="mono">
        {processed} / {total}
      </span>
    </div>
  );
}
