import { createPortal } from "react-dom";
import { createContext, useContext, useEffect, useId } from "react";
import type { ReactNode } from "react";
import { AlertCircle, ArrowUpRight, LoaderCircle, X } from "lucide-react";
import { Link } from "react-router-dom";
import { animatePageTransition, usePageTransition } from "../app/usePageTransition";

import { statusName, statusTone } from "./statusPresentation";
export { statusName, statusTone } from "./statusPresentation";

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
    <span className="status" data-tone={statusTone(status)}>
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
export const EmbeddedModalHost = createContext<HTMLElement | null>(null);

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
  const host = useContext(EmbeddedModalHost);
  const sectionRef = usePageTransition<HTMLElement>(title, !!host);
  useEffect(() => {
    if (!host) return;
    const previous = document.activeElement as HTMLElement | null;
    const openedAt = window.location.pathname;
    sectionRef.current?.querySelector<HTMLButtonElement>("[data-management-back]")?.focus();
    return () => { requestAnimationFrame(() => {
      if (previous?.isConnected) previous.focus({ preventScroll:true });
      if (host.isConnected && window.location.pathname === openedAt) {
        const parent = host.querySelector<HTMLElement>(":scope > .management-detail:last-child")
          ?? host.querySelector<HTMLElement>(".management-content");
        animatePageTransition(parent);
      }
    }); };
  }, [host]);
  const ref = usePageTransition<HTMLDialogElement>(title, !host);
  const titleId = useId();
  useEffect(() => {
    ref.current?.showModal();
  }, []);
  if (host) return createPortal(<section ref={sectionRef} className="management-detail" aria-labelledby={titleId}>
    <div className="modal-heading"><h2 id={titleId}>{title}</h2><button type="button" className="button small" data-management-back onClick={onClose}>返回</button></div>
    <div className="management-detail-body">{children}</div>
  </section>, host);
  return (
    <dialog
      ref={ref}
      aria-labelledby={titleId}
      className={`modal ${wide ? "modal-wide" : ""}`}
      onCancel={(event) => {
        event.preventDefault();
        onClose();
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
