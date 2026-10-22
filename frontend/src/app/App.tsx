import { Activity, AlertCircle, Check, ChevronRight, FolderOpen, Settings2 } from "lucide-react";
import { Link, Navigate, NavLink, Route, Routes, useLocation } from "react-router-dom";
import { useEffect, useRef } from "react";
import { DatasetsPage } from "../features/DatasetsPage";
import { TaskDefinitionPage, TaskExecutionPage, ResultsPage } from "../features/workspace/TaskWorkspacePages";
import { ManagementDialog } from "../features/workspace/ManagementDialog";
import { useWorkspace } from "../features/workspace/WorkspaceContext";
import { stageNames } from "../features/workspace/optimizationLabels";
import { sessionMatchesDraft } from "../features/workspace/workspaceState";
import { downloadJson } from "../api/client";
import { Loading, statusName, statusTone } from "../components/ui";
import "./workspace-shell.css";
import { usePageTransition } from "./usePageTransition";

import { ExperimentGroups, ExperimentGroupPicker } from "../features/workspace/ExperimentGroups";

const steps = [
  { to: "/datasets", title: "数据准备" },
  { to: "/task", title: "提示词与标准" },
  { to: "/optimization", title: "优化" },
  { to: "/results", title: "结果复核" },
];
export function App() {
  return <ExperimentGroups><ProjectWorkspace /></ExperimentGroups>;
}
function LegacyRedirect({ path }: { path: string }) {
  const location = useLocation();
  return <Navigate to={path + location.search} replace />;
}
function InitialRoute() {
  const { group } = useWorkspace();
  const last = sessionStorage.getItem(`harness:${group.id}:last-stage`);
  return <Navigate to={steps.some(item => item.to === last) ? last! : "/datasets"} replace />;
}
function ProjectWorkspace() {
  const location = useLocation();
  const bodyRef = useRef<HTMLDivElement>(null);
  useEffect(() => { bodyRef.current?.scrollTo(0, 0); }, [location.pathname]);
  const workspace = useWorkspace();
  const { draft, session, loading, saving, error, conflict } = workspace;
  const isSettings = location.pathname.startsWith("/settings") || location.pathname.startsWith("/runs/");
  const lastStage = sessionStorage.getItem(`harness:${workspace.group.id}:last-stage`);
  const background = useRef({ ...location, pathname: steps.some(step => step.to === lastStage) ? lastStage! : "/datasets", search: "" });
  if (steps.some(step => step.to === location.pathname)) background.current = location;
  const contentRef = usePageTransition<HTMLElement>(background.current.pathname, !loading);
  const current = steps.find(item => item.to === (isSettings ? background.current.pathname : location.pathname));
  const sessionIsCurrent = sessionMatchesDraft(session, draft);
  const sessionIsActive = !!session && ["created", "validating", "queued", "running", "evaluating", "cancelling", "waiting_auth"].includes(session.status);
  const executionState = session?.status === "cancelled" ? "已停止" :
    session?.status === "cancelling" ? "停止中" :
    session?.status === "completed" ? "执行完成" :
    session ? statusName(session.status) : "";
  const states = [
    { ready: !!draft.snapshot_id, text: draft.snapshot_id ? "已就绪" : draft.dataset_id ? "待确认" : "未准备" },
    { ready: draft.standards_confirmed, text: draft.standards_confirmed ? "已确认" : (draft.initial_prompt_text || draft.initial_prompt_version_id) ? "草稿待确认" : "未准备" },
    { ready: sessionIsCurrent && session?.status === "completed", text: sessionIsCurrent || sessionIsActive ? executionState : draft.standards_confirmed ? "可启动" : "待准备" },
    { ready: false, text: sessionIsCurrent && session?.status === "completed" ? "结果已生成" : session && !sessionIsActive ? "有历史结果" : "待结果" },
  ];
  useEffect(() => {
    if (current) sessionStorage.setItem(`harness:${workspace.group.id}:last-stage`, current.to);
  }, [current]);
  return <div className="project-app">
    <header className="project-topbar">
      <Link className="project-brand" to="/"><Activity size={20} /><span>harness.</span></Link>
      <div className="project-breadcrumb"><FolderOpen size={16} /><ExperimentGroupPicker />
        <ChevronRight size={14} /><strong>{current?.title ?? (isSettings ? "设置" : "工作区")}</strong>
      </div>
      <span className="project-save-state" data-tone={error ? "danger" : loading || saving ? "running" : "success"} role="status">{loading ? "加载中" : error ? "未保存" : saving ? "保存中…" : "已保存"}</span>
      <Link to="/settings/prompts" className="button"><Settings2 size={16} />管理</Link>
    </header>
    <div className="project-layout">
      <aside className="project-sidebar">
        <div className="project-sidebar-label">当前实验组</div>
        <nav aria-label="方案步骤">
          {steps.map((step, index) => <NavLink key={step.to} to={step.to}
            className={({ isActive }) => "project-step " + (isActive ? "active" : "")}>
            <span className={"project-step-number " + (states[index].ready ? "ready" : "")}>
              {states[index].ready ? <Check size={14} /> : index + 1}
            </span>
            <span>{step.title}<small>{states[index].text}</small></span>
          </NavLink>)}
        </nav>
      </aside>
      <div className="project-body" ref={bodyRef}>
        {error && <div className="project-save-error" role="alert">
          <AlertCircle size={16} /><span>{error}</span>
          <div className="panel-actions">
            {conflict ? <>
              <button className="button small" onClick={() => downloadJson("workspace-draft.json", { draft, settings: workspace.settings })}>导出本地草稿</button>
              <button className="button small" onClick={() => void workspace.reloadWorkspace()}>舍弃本地修改并载入</button>
            </> : <button className="button small" onClick={workspace.retrySave}>重试</button>}
          </div>
        </div>}
        <main className="project-content" ref={contentRef}>
          {loading ? <Loading /> : <Routes location={isSettings ? background.current : location}>
            <Route path="/" element={<InitialRoute />} />
            <Route path="/datasets" element={<DatasetsPage />} />
            <Route path="/task" element={<TaskDefinitionPage />} />
            <Route path="/optimization" element={<TaskExecutionPage />} />
            <Route path="/results" element={<ResultsPage />} />
            <Route path="/runs" element={<LegacyRedirect path="/settings/runs" />} />
            <Route path="/history" element={<LegacyRedirect path="/settings/history" />} />
            <Route path="/workflows" element={<LegacyRedirect path="/settings/workflows" />} />
            <Route path="/evaluations" element={<LegacyRedirect path="/settings/evaluations" />} />
            <Route path="/prompts" element={<LegacyRedirect path="/settings/prompts" />} />
            <Route path="/connectors" element={<LegacyRedirect path="/settings/models" />} />
            <Route path="*" element={<div className="empty-state">页面不存在</div>} />
          </Routes>}
        </main>
      </div>
    </div>
    {isSettings && !loading && <ManagementDialog groupName={workspace.group.name} returnTo={background.current.pathname + background.current.search} />}
    <footer className="project-statusbar" aria-live="polite">
      {session ? <>
        <Activity size={14} /><span className="project-execution-state" data-tone={statusTone(session.status)}>{!sessionIsCurrent && !sessionIsActive ? "上次实验 · " : ""}{executionState}</span>
        {session.stage && sessionIsActive && <span>{stageNames[session.stage] ?? session.stage}</span>}
        <span className="muted">已调用 {session.calls_used} 次 · 上限 {session.max_calls} 次</span>
        <Link to={session.status === "completed" ? "/results" : "/optimization"}>
          {session.status === "completed" ? "查看结果" : "查看运行"}<ChevronRight size={13} />
        </Link>
      </> : <><span>当前实验组</span><span className="muted">{draft.snapshot_id ? "数据已确认" : "等待准备数据"}</span></>}
      {workspace.sessionError && <span className="text-danger">运行状态读取失败</span>}
    </footer>
  </div>;
}
