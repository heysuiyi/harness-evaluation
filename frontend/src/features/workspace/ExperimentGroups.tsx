import { ManagementDialog } from "./ManagementDialog";
import { createContext, useContext, useState } from "react";
import type { ReactNode, FormEvent } from "react";
import { Plus } from "lucide-react";
import { Link, useLocation, useNavigate } from "react-router-dom";
import { message, post } from "../../api/client";
import { useResource } from "../../api/useResource";
import { ErrorNotice, Field, Loading, Modal } from "../../components/ui";
import { WorkspaceProvider, useWorkspace } from "./WorkspaceContext";

export interface ExperimentGroup { id: string; name: string; dataset_id: string }
interface GroupsValue { groups: ExperimentGroup[]; group: ExperimentGroup; select: (id: string) => void; refresh: () => Promise<void> }
const Groups = createContext<GroupsValue | null>(null);

export function ExperimentGroups({ children }: { children: ReactNode }) {
  const location = useLocation();
  const resource = useResource<ExperimentGroup[]>("/experiment-groups", []);
  const [selected, setSelected] = useState(() => sessionStorage.getItem("harness:experiment-group") ?? "");
  const [creating, setCreating] = useState(false);
  const group = resource.data.find(g => g.id === selected) ?? resource.data[0];
  function select(id: string) { sessionStorage.setItem("harness:experiment-group", id); setSelected(id); }
  if (resource.loading) return <Loading />;
  if (resource.error) return <div className="panel-body"><ErrorNotice>{resource.error}</ErrorNotice><button className="button" onClick={() => void resource.refresh()}>重新加载</button></div>;
  if (!group) return <div className="panel-body"><div className="page-header"><h1>实验组</h1><Link className="button" to="/settings/models">管理</Link></div>{location.pathname.startsWith("/settings") && <ManagementDialog globalOnly returnTo="/" />}<button className="button primary" onClick={() => setCreating(true)}><Plus size={16} />新建实验组</button>{creating && <CreateExperimentGroup onClose={() => setCreating(false)} onCreated={async value => { await resource.refresh(); select(value.id); setCreating(false); }} />}</div>;
  return <Groups.Provider value={{ groups: resource.data, group, select, refresh: resource.refresh }}>
    <WorkspaceProvider key={group.id} group={group}>{children}</WorkspaceProvider>
  </Groups.Provider>;
}

export function ExperimentGroupPicker() {
  const context = useContext(Groups)!;
  const workspace = useWorkspace();
  const navigate = useNavigate();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [creating, setCreating] = useState(false);
  async function switchGroup(id: string) {
    if (busy || id === context.group.id) return;
    setError("");
    const event = new Event("harness:before-group-switch", { cancelable: true });
    if (!window.dispatchEvent(event) || document.querySelector("dialog[open]")) { setError("请先保存或关闭当前编辑"); return; }
    setBusy(true);
    try {
      if (!await workspace.saveWorkspace()) { setError("当前草稿尚未保存，无法切换实验组"); return; }
      context.select(id);
      navigate("/datasets", { replace: true });
    } finally { setBusy(false); }
  }
  return <div className="experiment-group-picker">
    <select aria-label="实验组" value={context.group.id} disabled={busy || workspace.loading} onChange={e => void switchGroup(e.target.value)}>
      {context.groups.map(group => <option key={group.id} value={group.id}>{group.name}</option>)}
    </select>
    <button className="button icon-only" aria-label="新建实验组" disabled={busy || workspace.loading} onClick={async () => {
      const event = new Event("harness:before-group-switch", {cancelable:true});
      if (!window.dispatchEvent(event)) { setError("请先保存当前编辑"); return; }
      if (await workspace.saveWorkspace()) setCreating(true);
    }}><Plus size={16} /></button>
    {error && <span role="alert" className="text-danger">{error}</span>}
    {creating && <CreateExperimentGroup onClose={() => setCreating(false)} onCreated={async value => { await context.refresh(); context.select(value.id); navigate("/datasets", {replace:true}); setCreating(false); }} />}
  </div>;
}

function CreateExperimentGroup({ onClose, onCreated }: { onClose: () => void; onCreated: (group: ExperimentGroup) => Promise<void> }) {
  const [name,setName]=useState(""); const [busy,setBusy]=useState(false); const [error,setError]=useState("");
  async function submit(event: FormEvent) {
    event.preventDefault(); setBusy(true); setError("");
    try { await onCreated(await post<ExperimentGroup>("/experiment-groups", {name:name.trim()})); }
    catch(cause) { setError(message(cause)); } finally { setBusy(false); }
  }
  return <Modal title="新建实验组" onClose={() => {if(!busy) onClose();}}><form onSubmit={event => void submit(event)}>
    <div className="modal-body"><ErrorNotice>{error}</ErrorNotice><Field label="名称"><input required maxLength={200} autoFocus disabled={busy} value={name} onChange={e=>setName(e.target.value)} /></Field></div>
    <div className="modal-footer"><span /><div><button type="button" className="button" disabled={busy} onClick={onClose}>取消</button><button className="button primary" disabled={busy || !name.trim()}>创建</button></div></div>
  </form></Modal>;
}
