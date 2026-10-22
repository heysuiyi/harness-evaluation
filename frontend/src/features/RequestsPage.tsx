import { useEffect, useState } from "react";
import { Link } from "react-router-dom";
import { dateTime, shortId, stringify } from "../api/client";
import { useResource } from "../api/useResource";
import { Empty, ErrorNotice, Loading, Modal, PageHeader, StatusBadge } from "../components/ui";
import { useWorkspace } from "./workspace/WorkspaceContext";

interface RequestRow { id: string; owner_kind: string; owner_id: string; role: string; status: string; created_at: string }
interface RequestDetail extends RequestRow { execution_type?: string; model?: string; request: unknown; output: unknown; error: unknown; usage: unknown; cost: unknown; finished_at?: string; started_at?: string }
const roles: Record<string,string> = { target:"执行", optimizer:"优化", proposer:"候选生成", judge:"评分" };
const types: Record<string,string> = { replay:"离线回放", rhai:"本地脚本", http_request:"HTTP 请求", private_http:"HTTP Agent", chat_completions:"模型 API", openai_oauth:"OpenAI OAuth" };
export function RequestsPage() {
  const { groupPath } = useWorkspace();
  const [search,setSearch] = useState("");
  const [status,setStatus] = useState("");
  const [offset,setOffset] = useState(0);
  const [selected,setSelected] = useState("");
  const [tab,setTab] = useState("request");
  const records = useResource<{ total:number; items:RequestRow[] }>(`${groupPath}/requests?${new URLSearchParams({search,status,offset:String(offset)})}`, {total:0,items:[]});
  const detail = useResource<RequestDetail | null>(selected ? `${groupPath}/requests/${encodeURIComponent(selected)}` : null,null);
  useEffect(() => { const timer = window.setInterval(() => void records.refresh(),5000); return () => clearInterval(timer); }, [records.refresh]);
  useEffect(() => {
    if (detail.data?.status !== "running") return;
    const timer = window.setInterval(() => void detail.refresh(),3000);
    return () => clearInterval(timer);
  }, [detail.data?.status,detail.refresh]);
  return <>
    <PageHeader title="请求记录"><button className="button small" onClick={() => void records.refresh()}>刷新</button></PageHeader>
    <div className="management-tools"><input aria-label="搜索请求" placeholder="请求 ID / 所属记录 ID" value={search} onChange={e => {setSearch(e.target.value);setOffset(0);}} />
      <select aria-label="请求状态" value={status} onChange={e => {setStatus(e.target.value);setOffset(0);}}><option value="">全部状态</option>{["running","succeeded","failed","cancelled","outcome_unknown"].map(value => <option key={value} value={value}>{({running:"运行中",succeeded:"成功",failed:"失败",cancelled:"已取消",outcome_unknown:"结果未知"})[value]}</option>)}</select></div>
    <ErrorNotice>{records.error}</ErrorNotice>
    {records.loading ? <Loading /> : records.data.items.length ? <div className="management-records">{records.data.items.map(item => <button className="management-record" key={item.id} onClick={() => {setSelected(item.id);setTab("request");}}>
      <span><strong>{roles[item.role] || item.role} · {shortId(item.id.split(":")[1])}</strong><small>{dateTime(item.created_at)} · {shortId(item.owner_id)}</small></span><StatusBadge status={item.status} />
    </button>)}</div> : <Empty>{search || status ? "无匹配请求" : "暂无请求记录"}</Empty>}
    <div className="management-pagination"><span>{records.data.total} 条</span><button className="button small" disabled={!offset} onClick={() => setOffset(Math.max(0,offset-30))}>上一页</button><button className="button small" disabled={offset+30>=records.data.total} onClick={() => setOffset(offset+30)}>下一页</button></div>
    {selected && <Modal title="请求详情" onClose={() => setSelected("")}><div className="modal-body">
      <ErrorNotice>{detail.error}</ErrorNotice>{detail.loading ? <Loading /> : detail.data && <>
        <div className="inline-metadata"><StatusBadge status={detail.data.status} /><span>{types[detail.data.execution_type || ""] || "类型未记录"}</span><span>{detail.data.model}</span></div>
        <dl className="detail-list"><div><dt>请求 ID</dt><dd>{detail.data.id}</dd></div><div><dt>开始</dt><dd>{dateTime(detail.data.created_at || detail.data.started_at)}</dd></div><div><dt>结束</dt><dd>{dateTime(detail.data.finished_at)}</dd></div><div><dt>所属记录</dt><dd>{detail.data.owner_kind === "run" ? <Link to={`/runs/${detail.data.owner_id}`}>{shortId(detail.data.owner_id)}</Link> : detail.data.owner_kind === "session" ? <Link to={`/settings/history?session=${detail.data.owner_id}`}>{shortId(detail.data.owner_id)}</Link> : shortId(detail.data.owner_id)}</dd></div></dl>
        <div className="management-tabs">{[["request","请求"],["output","响应"],["error","错误"],["usage","用量"]].map(([key,label]) => <button className={tab===key ? "active" : ""} key={key} onClick={() => setTab(key)}>{label}</button>)}</div>
        <pre className="json-view">{stringify(detail.data[tab as "request"|"output"|"error"|"usage"]) ?? "未记录"}</pre>
      </>}
    </div></Modal>}
  </>;
}
