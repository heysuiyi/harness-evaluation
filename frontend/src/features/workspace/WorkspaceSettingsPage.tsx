import { useState } from "react";
import { ArrowLeft, Save } from "lucide-react";
import { Link, Navigate, NavLink, Route, Routes } from "react-router-dom";
import { projectPath } from "../../api/client";
import type { Connector } from "../../api/types";
import { useResource } from "../../api/useResource";
import { useUnsavedDraft } from "../../api/useUnsavedDraft";
import { ErrorNotice, Field, PageHeader, Panel } from "../../components/ui";
import { ConnectorsPage } from "../ConnectorsPage";
import { EvaluationsPage } from "../EvaluationsPage";
import { OptimizationPage } from "../OptimizationPage";
import { PromptsPage } from "../PromptsPage";
import { RunsPage } from "../RunsPage";
import { WorkflowsPage } from "../WorkflowsPage";
import { useWorkspace } from "./WorkspaceContext";
import type { WorkspaceSettings } from "./workspaceState";
import { operatorNames } from "./optimizationLabels";

const sections = [
  ["models", "模型与账户"], ["optimization", "优化参数"], ["evaluations", "评估方案"],
  ["workflows", "工作流"], ["prompts", "提示词版本"], ["runs", "运行记录"], ["history", "实验记录"],
];
export function WorkspaceSettingsPage() {
  const last = sessionStorage.getItem("harness:local:last-stage");
  const returnTo = ["/datasets", "/task", "/optimization", "/results"].includes(last ?? "") ? last! : "/datasets";
  return <>
    <PageHeader title="设置"><Link className="button" to={returnTo}><ArrowLeft size={15} />返回方案</Link></PageHeader>
    <div className="project-settings-layout">
      <nav className="project-settings-nav" aria-label="设置分类">
        {sections.map(([path, title]) => <NavLink key={path} to={"/settings/" + path}>{title}</NavLink>)}
      </nav>
      <div className="project-settings-content">
        <Routes>
          <Route index element={<Navigate to="models" replace />} />
          <Route path="models" element={<ModelDefaults />} />
          <Route path="optimization" element={<OptimizationDefaults />} />
          <Route path="evaluations" element={<EvaluationsPage />} />
          <Route path="workflows" element={<WorkflowsPage />} />
          <Route path="prompts" element={<PromptsPage />} />
          <Route path="runs" element={<RunsPage />} />
          <Route path="history" element={<OptimizationPage />} />
        </Routes>
      </div>
    </div>
  </>;
}
function ModelDefaults() {
  const { settings, updateSettings } = useWorkspace();
  const connectors = useResource<Connector[]>(projectPath + "/connectors", []);
  const options = (role: "target" | "optimizer") => connectors.data.filter(item =>
    item.type !== "replay" && item.accepts_prompt && (item.pools ?? ["target", "optimizer"]).includes(role));
  return <>
    <Panel title="默认模型">
      <div className="form-grid panel-form">
        <Field label="目标模型"><select aria-label="目标模型" value={settings.target_connector_id}
          onChange={event => updateSettings({ target_connector_id: event.target.value })}>
          <option value="">选择模型</option>
          {options("target").map(item => <option key={item.id} value={item.id}>{item.name}</option>)}
        </select></Field>
        <Field label="优化模型"><select aria-label="优化模型" value={settings.optimizer_connector_id}
          onChange={event => updateSettings({ optimizer_connector_id: event.target.value })}>
          <option value="">选择模型</option>
          {options("optimizer").map(item => <option key={item.id} value={item.id}>{item.name}</option>)}
        </select></Field>
        <ErrorNotice>{connectors.error}</ErrorNotice>
      </div>
    </Panel>
    <ConnectorsPage onChanged={connectors.refresh} />
  </>;
}
function OptimizationDefaults() {
  const { settings, updateSettings } = useWorkspace();
  const [value, setValue] = useState<WorkspaceSettings>(() => ({ ...settings, operators: [...settings.operators] }));
  const dirty = JSON.stringify(value) !== JSON.stringify(settings);
  useUnsavedDraft(dirty);
  const patch = (change: Partial<WorkspaceSettings>) => setValue(current => ({ ...current, ...change }));
  const numeric = (key: keyof WorkspaceSettings, label: string, min: number, max: number, step = 1) =>
    <Field label={label}><input type="number" required min={min} max={max} step={step}
      value={value[key] as number} onChange={event => patch({ [key]: Number(event.target.value) })} /></Field>;
  const invalid = !value.operators.length ? "至少选择一种优化策略" :
    value.strategy_mode === "fixed" && value.operators.length !== 1 ? "固定策略只能选择一项" :
    value.patience > value.max_rounds ? "连续无改善轮数不能大于轮次上限" : "";
  return <form onSubmit={event => {
    event.preventDefault();
    if (invalid) return;
    updateSettings(value);
  }}>
    <PageHeader title="优化参数"><button type="submit" className="button primary" disabled={!dirty || !!invalid}><Save size={15} />保存参数</button></PageHeader>
    <Panel title="搜索策略"><div className="panel-form">
      <Field label="策略选择"><select value={value.strategy_mode}
        onChange={event => patch({ strategy_mode: event.target.value as WorkspaceSettings["strategy_mode"],
          ...(event.target.value === "fixed" ? { operators: [value.operators[0] || "local_repair"] } : {}) })}>
        <option value="auto">自动选择</option><option value="fixed">固定策略</option>
      </select></Field>
      <div className="checkbox-row">{Object.entries(operatorNames).map(([key, label]) =>
        <label key={key}><input type={value.strategy_mode === "fixed" ? "radio" : "checkbox"} name="operators"
          checked={value.operators.includes(key)} onChange={event =>
          patch({ operators: value.strategy_mode === "fixed" ? [key] : event.target.checked ? [...value.operators, key] : value.operators.filter(item => item !== key) })} />{label}</label>)}</div>
      <div className="form-grid">
        {numeric("max_rounds", "轮次上限", 1, 20)}
        {numeric("max_candidates", "每轮候选上限", 1, 3)}
        {numeric("patience", "连续无改善轮数", 1, 20)}
        {numeric("max_calls", "调用次数上限", 1, 100000)}
      </div>
    </div></Panel>
    <Panel title="接受条件"><div className="panel-form form-grid">
      {numeric("min_improvement", "最小提升（分）", 0, 100, 0.1)}
      {numeric("max_dimension_regression", "单项允许回退（分）", 0, 100, 0.1)}
      {numeric("validation_repeats", "验证重复次数", 1, 5)}
      {numeric("test_repeats", "独立测试重复次数", 1, 5)}
    </div></Panel>
    <ErrorNotice>{invalid}</ErrorNotice>
  </form>;
}
