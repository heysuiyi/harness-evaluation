import { useEffect, useRef, useState } from "react";
import { Navigate, NavLink, Route, Routes, useLocation, useNavigate } from "react-router-dom";
import { X } from "lucide-react";
import { EmbeddedModalHost } from "../../components/ui";
import { ConnectorsPage } from "../ConnectorsPage";
import { PromptsPage } from "../PromptsPage";
import { OptimizationPage } from "../OptimizationPage";
import { RequestsPage } from "../RequestsPage";
import { OptimizationDefaults } from "./OptimizationDefaults";
import { EvaluationsPage } from "../EvaluationsPage";
import { WorkflowsPage } from "../WorkflowsPage";
import { RunsPage, RunDetailPage } from "../RunsPage";
import "./management.css";
import { usePageTransition } from "../../app/usePageTransition";

export function ManagementDialog({ groupName, returnTo, globalOnly = false }: { groupName?: string; returnTo: string; globalOnly?: boolean }) {
  const ref = useRef<HTMLDialogElement>(null);
  const [host, setHost] = useState<HTMLDivElement | null>(null);
  const navigate = useNavigate();
  const location = useLocation();
  const contentRef = usePageTransition<HTMLDivElement>(location.pathname);
  useEffect(() => { ref.current?.showModal(); }, []);
  function close() {
    const backs = host?.querySelectorAll<HTMLButtonElement>("[data-management-back]");
    const back = backs?.[backs.length - 1];
    if (back) back.click(); else navigate(returnTo, { replace: true });
  }
  return <dialog ref={ref} className="modal management-dialog" aria-label="管理" onCancel={event => { event.preventDefault(); close(); }}>
    <div className="management-shell" ref={setHost}>
      <div className="modal-heading management-heading"><h2>管理</h2><button className="icon-button" aria-label="关闭管理" onClick={close}><X size={18} /></button></div>
      <div className="management-layout">
        <nav className="management-nav" aria-label="管理分类">
          <h3>实验组管理</h3><div className="management-group" title={groupName}>{groupName || "未选择实验组"}</div>
          {[["prompts", "提示词版本"], ["history", "实验记录"], ["requests", "请求记录"]].map(([path,label]) => globalOnly ? <span key={path} aria-disabled="true">{label}</span> : <NavLink key={path} to={`/settings/${path}`} replace>{label}</NavLink>)}
          <h3>全局管理</h3><NavLink to="/settings/models" replace>模型管理</NavLink>
        </nav>
        <div className="management-content" ref={contentRef}><EmbeddedModalHost.Provider value={host}>
          <Routes>
            <Route path="/settings/models" element={<ConnectorsPage />} />
            {globalOnly && <Route path="*" element={<ConnectorsPage />} />}
            {!globalOnly && <>
              <Route path="/settings" element={<Navigate to="/settings/prompts" replace />} />
              <Route path="/settings/prompts" element={<PromptsPage />} />
              <Route path="/settings/history" element={<OptimizationPage />} />
              <Route path="/settings/requests" element={<RequestsPage />} />
              <Route path="/settings/optimization" element={<OptimizationDefaults />} />
              <Route path="/settings/evaluations" element={<EvaluationsPage />} />
              <Route path="/settings/workflows" element={<WorkflowsPage />} />
              <Route path="/settings/runs" element={<RunsPage />} />
              <Route path="/runs/:id" element={<RunDetailPage />} />
            </>}
          </Routes>
        </EmbeddedModalHost.Provider></div>
      </div>
    </div>
  </dialog>;
}
