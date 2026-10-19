import {
  Activity,
  Database,
  FlaskConical,
  GitBranch,
  LayoutDashboard,
  ListVideo,
  Network,
  PanelLeftClose,
  PanelLeftOpen,
  Settings2,
  TextCursorInput,
  ClipboardCheck,
} from "lucide-react";
import { NavLink, Route, Routes, useLocation } from "react-router-dom";
import { useState } from "react";
import { OverviewPage } from "../features/OverviewPage";
import { DatasetsPage } from "../features/DatasetsPage";
import { WorkflowsPage } from "../features/WorkflowsPage";
import { RunsPage, RunDetailPage } from "../features/RunsPage";
import { PromptsPage } from "../features/PromptsPage";
import { OptimizationPage } from "../features/OptimizationPage";
import { ConnectorsPage } from "../features/ConnectorsPage";
import { EvaluationsPage } from "../features/EvaluationsPage";

const navigation = [
  { to: "/", title: "概览", icon: LayoutDashboard },
  { to: "/optimization", title: "优化任务", icon: FlaskConical },
  { to: "/datasets", title: "数据集", icon: Database },
  { to: "/workflows", title: "工作流", icon: GitBranch },
  { to: "/runs", title: "运行", icon: ListVideo },
  { to: "/evaluations", title: "评估", icon: ClipboardCheck },
  { to: "/prompts", title: "提示词", icon: TextCursorInput },
  { to: "/connectors", title: "模型", icon: Network },
];

export function App() {
  const [collapsed, setCollapsed] = useState(false);
  const location = useLocation();
  const current = navigation.find((item) =>
    item.to === "/"
      ? location.pathname === "/"
      : location.pathname.startsWith(item.to),
  );
  return (
    <div className={`app-shell ${collapsed ? "sidebar-collapsed" : ""}`}>
      <aside className="sidebar">
        <NavLink className="brand" to="/">
          <span className="brand-mark">
            <Activity size={21} strokeWidth={2.5} />
          </span>
          <span>
            harness<span className="brand-dot">.</span>
          </span>
        </NavLink>
        <div className="project-switch">
          <span className="project-avatar">L</span>
          <strong>本地项目</strong>
        </div>
        <nav aria-label="主导航">
          {navigation.map(({ to, title, icon: Icon }) => (
            <NavLink
              key={to}
              to={to}
              end={to === "/"}
              title={title}
              className={({ isActive }) =>
                `nav-item ${isActive ? "active" : ""}`
              }
            >
              <Icon size={18} />
              <span>{title}</span>
            </NavLink>
          ))}
        </nav>
        <div className="sidebar-bottom">
          <button
            type="button"
            className="collapse-button"
            onClick={() => setCollapsed(!collapsed)}
            aria-label={collapsed ? "展开导航" : "收起导航"}
          >
            {collapsed ? (
              <PanelLeftOpen size={17} />
            ) : (
              <PanelLeftClose size={17} />
            )}
            <span>收起导航</span>
          </button>
        </div>
      </aside>
      <div className="workspace">
        <div className="topbar">
          <div className="breadcrumbs">
            <Settings2 size={15} />
            <span>本地项目</span>
            <span className="slash">/</span>
            <strong>{current?.title ?? "运行详情"}</strong>
          </div>
          <span className="environment">
            <i />
            本地环境
          </span>
        </div>
        <main>
          <Routes>
            <Route path="/" element={<OverviewPage />} />
            <Route path="/datasets" element={<DatasetsPage />} />
            <Route path="/workflows" element={<WorkflowsPage />} />
            <Route path="/runs" element={<RunsPage />} />
            <Route path="/runs/:id" element={<RunDetailPage />} />
            <Route path="/evaluations" element={<EvaluationsPage />} />
            <Route path="/prompts" element={<PromptsPage />} />
            <Route path="/optimization" element={<OptimizationPage />} />
            <Route path="/connectors" element={<ConnectorsPage />} />
            <Route
              path="*"
              element={<div className="empty-state">页面不存在</div>}
            />
          </Routes>
        </main>
      </div>
    </div>
  );
}
