import { useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";
import { ArrowRight, Check, FileText, Plus, Search, Upload } from "lucide-react";
import { useNavigate, useSearchParams } from "react-router-dom";
import { ApiError, dateTime, message, number, post, projectPath, shortId, stringify } from "../api/client";
import { useResource } from "../api/useResource";
import type { Dataset, DatasetDetail, Sample, Snapshot } from "../api/types";
import { Empty, ErrorNotice, Field, Loading, Modal, Panel } from "../components/ui";
import { useWorkspace } from "./workspace/WorkspaceContext";
import "./data-workspace.css";

type CurrentDataset = DatasetDetail & { revision?: number };
type CurrentSummary = Dataset & { revision?: number };
type Prepared = { dataset: CurrentDataset; snapshot: Snapshot & { dataset_revision: number; warnings?: string[] } };
const splitName: Record<string, string> = { optimization: "优化集", validation: "验证集", test: "测试集" };
const documentAccept = ".docx,.doc,.docs,.md,.markdown,.txt";

export function DatasetsPage() {
  const navigate = useNavigate();
  const [params] = useSearchParams();
  const requestedSample = params.get("sample");
  const { draft, updateDraft, saveWorkspace } = useWorkspace();
  const datasets = useResource<CurrentSummary[]>(`${projectPath}/datasets`, []);
  const currentId = draft.dataset_id || "local-ungrouped";
  const detail = useResource<CurrentDataset | null>(currentId ? `/datasets/${currentId}` : null, null);
  const [importOpen, setImportOpen] = useState(false);
  const [createOpen, setCreateOpen] = useState(false);
  const [readingView, setReadingView] = useState("input");
  const [editingSample, setEditingSample] = useState<Sample | null>(null);
  const [moving, setMoving] = useState<{ id: string; kind: string } | null>(null);
  const [prepareOpen, setPrepareOpen] = useState(false);
  const prepareSequence = useRef(0);
  const prepareToken = prepareSequence.current;
  const [selectedSample, setSelectedSample] = useState("");
  const [search, setSearch] = useState("");
  const [filter, setFilter] = useState("");
  const [error, setError] = useState("");
  const mounted = useRef(false);
  const currentBasis = useRef({ datasetId: currentId, revision: draft.dataset_revision, snapshotId: draft.snapshot_id });
  currentBasis.current = { datasetId: currentId, revision: draft.dataset_revision, snapshotId: draft.snapshot_id };
  const current = detail.data;
  const samples = (current?.samples ?? []).filter((item) =>
    (!filter || (filter === "missing" ? !hasReference(item.target) : item.split === filter)) &&
    (!search || `${sampleTitle(item)} ${stringify(item.input)} ${stringify(item.target)}`.toLowerCase().includes(search.toLowerCase())));
  const sample = samples.find((item) => item.id === selectedSample) ?? samples[0];
  const referenced = current?.samples.filter((item) => hasReference(item.target)).length ?? 0;
  const revision = current?.revision ?? 0;
  const confirmed = Boolean(draft.snapshot_id && current && draft.dataset_revision === revision);

  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);

  useEffect(() => {
    if (requestedSample) { setReadingView("compare"); setSelectedSample(requestedSample); setSearch(""); setFilter(""); }
  }, [requestedSample]);

  useEffect(() => {
    if (current && draft.snapshot_id && (current.revision ?? 0) > draft.dataset_revision) {
      void updateDraft({ snapshot_id: "", dataset_revision: current.revision ?? 0, standards_confirmed: false });
    }
  }, [current, draft.snapshot_id, draft.dataset_revision, updateDraft]);

  async function chooseDataset(value: string) {
    if (value === currentId) return;
    setSearch(""); setFilter(""); setSelectedSample(""); setError("");
    const item = datasets.data.find((entry) => entry.id === value);
    try {
      updateDraft({ dataset_id: value, snapshot_id: "", dataset_revision: item?.revision ?? 0, standards_confirmed: false });
    } catch (cause) { setError(message(cause)); }
  }
  async function changed(item: CurrentSummary) {
    if (!mounted.current || currentBasis.current.datasetId !== currentId) return;
    if (item.id === currentId && currentBasis.current.revision > (item.revision ?? 0)) return;
    updateDraft({ dataset_id: item.id, snapshot_id: "", dataset_revision: item.revision ?? 0, standards_confirmed: false });
    await saveWorkspace();
    await datasets.refresh();
    if (item.id === currentId) await detail.refresh();
  }

  return <div className="data-workspace">
    <div className="data-toolbar">
      <div className="data-toolbar-actions">
      <button className="button" onClick={() => setCreateOpen(true)}><Plus size={15} />新建分组</button>
      {!datasets.loading && !detail.loading && current && <button className="button primary" disabled={!current.sample_count} onClick={() => { if (confirmed) navigate("/task"); else { prepareSequence.current++; setPrepareOpen(true); } }}>{confirmed ? "继续：提示词与标准" : "确认数据并继续"}<ArrowRight size={16} /></button>}
      </div>
    </div>
    <ErrorNotice>{error || datasets.error || detail.error}</ErrorNotice>
    {datasets.loading ? <Loading /> : <>
      {datasets.data.length > 1 && <div className="data-group-tabs" role="group" aria-label="数据分组">
        {[...datasets.data].sort((a, b) => Number(b.id === "local-ungrouped") - Number(a.id === "local-ungrouped")).map((item) => <button key={item.id} type="button" aria-pressed={currentId === item.id} onClick={() => void chooseDataset(item.id)}>{item.name}</button>)}
      </div>}
      {currentId && detail.loading ? <Loading /> : current ? <>
        <Panel className="data-reader-panel">
          <div className="data-reader">
            <aside className="data-sample-list" aria-label="样本列表">
              <div className="data-list-filters">
                <DataListSearch label="搜索数据" value={search} onChange={setSearch} onImport={() => setImportOpen(true)} />
                <select aria-label="筛选样本" value={filter} onChange={(event) => setFilter(event.target.value)}>
                  <option value="">全部样本 · {current.sample_count}</option><option value="missing">未配对预期答案 · {current.sample_count - referenced}</option>
                  {Object.entries(splitName).map(([key, title]) => <option key={key} value={key}>{title} · {current.samples.filter((item) => item.split === key).length}</option>)}
                </select>
              </div>
              <div className="data-sample-buttons">
                {samples.map((item, index) => <button key={item.id} aria-current={sample?.id === item.id ? "true" : undefined} className={`data-sample-button ${sample?.id === item.id ? "selected" : ""}`} onClick={() => setSelectedSample(item.id)}>
                  <span className="data-sample-title"><span>{index + 1}</span><strong>{sampleTitle(item)}</strong></span>
                  <span className="data-sample-preview">{preview(item.input)}</span>
                  <span className="data-sample-status"><span>{splitName[item.split]}</span><span>{hasReference(item.target) ? "已配对预期答案" : "未配对预期答案"}</span></span>
                </button>)}
                {samples.length === 0 && <Empty>{current.sample_count ? "无匹配样本" : "尚无输入数据"}</Empty>}
              </div>
            </aside>
            <div className="data-reading-area">
              {sample ? <>
                <div className="data-reading-heading"><h2>{sampleTitle(sample)}</h2><div className="data-reading-actions"><div className="data-view-segments" role="group" aria-label="阅读视图">{[["input", "输入数据"], ["reference", "预期答案"], ["compare", "对比"]].map(([value, label]) => <button type="button" key={value} aria-pressed={readingView === value} onClick={() => setReadingView(value)}>{label}</button>)}</div>{datasets.data.length > 1 && <button className="button small" onClick={() => setMoving({ id: sample.id, kind: "input" })}>移动到分组</button>}</div></div>
                <div className={readingView === "compare" ? "data-content-pair" : "data-content-single"}>
                  {readingView !== "reference" && <section className="data-content-column"><div className="data-content-heading"><h3>输入数据</h3><span>{Object.keys(sample.input).length} 个字段</span></div><ObjectContent value={sample.input} /></section>}
                  {readingView !== "input" && <section className="data-content-column"><div className="data-content-heading"><h3>预期答案</h3>{hasReference(sample.target) && <button className="button small" onClick={() => setEditingSample(sample)}>编辑预期答案</button>}</div>
                    {hasReference(sample.target) ? <ObjectContent value={sample.target} /> : <div className="data-unpaired"><FileText size={25} /><span>未配对预期答案</span><button className="button small" onClick={() => setEditingSample(sample)}>添加预期答案</button></div>}
                  </section>}
                </div>
                <details className="data-technical"><summary>来源与版本</summary><dl><dt>样本 ID</dt><dd>{sample.id}</dd><dt>来源分组</dt><dd>{sample.group_key}</dd><dt>数据修订</dt><dd>{revision}</dd></dl><pre>{stringify(sample.metadata ?? {})}</pre></details>
              </> : <Empty>{current.sample_count ? "无匹配样本" : "尚无输入数据"}</Empty>}
            </div>
          </div>
        </Panel>
        {(current.snapshots ?? []).length > 0 && <details className="data-history"><summary>已确认版本 · {current.snapshots.length}</summary><div className="table-scroll"><table><thead><tr><th>确认时间</th><th>样本数</th><th>版本 ID</th><th>内容摘要</th></tr></thead><tbody>{current.snapshots.map((item) => <tr key={item.id}><td>{dateTime(item.created_at)}</td><td>{item.sample_count}</td><td className="mono">{shortId(item.id)}</td><td className="mono">{item.hash?.slice(0, 16)}</td></tr>)}</tbody></table></div></details>}
      </> : <Panel className="data-empty"><FileText size={34} /><h2>{datasets.data.length ? "选择分组" : "尚无分组"}</h2><button className="button primary" onClick={() => setCreateOpen(true)}><Plus size={16} />新建分组</button></Panel>}
    </>}
    {createOpen && <CreateGroupModal onClose={() => setCreateOpen(false)} onCreated={async (item) => { await changed(item); setCreateOpen(false); }} />}
    {importOpen && current && <ImportModal key={current.id} dataset={current} onReload={detail.refresh} onClose={() => setImportOpen(false)} onImported={async (item) => { await changed(item); setImportOpen(false); }} />}
    {moving && current && <MoveItemModal dataset={current} groups={datasets.data} item={moving} onClose={() => setMoving(null)} onReload={async () => { await datasets.refresh(); await detail.refresh(); }} onMoved={async (item) => { await changed(item); setMoving(null); }} />}
    {editingSample && current && <EditReferenceModal dataset={current} sample={editingSample} onReload={detail.refresh} onClose={() => setEditingSample(null)} onSaved={async (item) => { await changed(item); setEditingSample(null); }} />}
    {prepareOpen && current && <PrepareModal dataset={current} onReload={detail.refresh} onClose={() => { prepareSequence.current++; setPrepareOpen(false); }} onPrepared={async (result) => {
      const basis = currentBasis.current;
      if (!mounted.current || prepareSequence.current !== prepareToken || basis.datasetId !== currentId || basis.revision !== draft.dataset_revision || basis.snapshotId !== draft.snapshot_id) return;
      updateDraft({ dataset_id: result.dataset.id, dataset_revision: result.dataset.revision ?? 0, snapshot_id: result.snapshot.id, standards_confirmed: false });
      const saved = await saveWorkspace();
      if (!mounted.current || prepareSequence.current !== prepareToken || currentBasis.current.datasetId !== result.dataset.id) return;
      setPrepareOpen(false);
      if (saved) navigate("/task");
      else await detail.refresh();
    }} />}
  </div>;
}

function CreateGroupModal({ onClose, onCreated }: { onClose: () => void; onCreated: (item: CurrentSummary) => Promise<void> }) {
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  async function submit(event: FormEvent) {
    event.preventDefault(); setBusy(true); setError("");
    try { await onCreated(await post<CurrentSummary>(`${projectPath}/datasets`, { name: name.trim() })); }
    catch (cause) { setError(message(cause)); }
    finally { setBusy(false); }
  }
  return <Modal title="新建分组" onClose={() => { if (!busy) onClose(); }}><form onSubmit={(event) => void submit(event)}>
    <div className="modal-body"><ErrorNotice>{error}</ErrorNotice><Field label="分组名称"><input autoFocus required disabled={busy} value={name} onChange={(event) => setName(event.target.value)} /></Field></div>
    <div className="modal-footer"><span /><div><button type="button" className="button" disabled={busy} onClick={onClose}>取消</button><button className="button primary" disabled={busy || !name.trim()}>{busy ? "创建中" : "创建"}</button></div></div>
  </form></Modal>;
}

function MoveItemModal({ dataset, groups, item, onClose, onMoved, onReload }: { dataset: CurrentDataset; groups: CurrentSummary[]; item: { id: string; kind: string }; onClose: () => void; onMoved: (item: CurrentSummary) => Promise<void>; onReload: () => Promise<void> }) {
  const [destination, setDestination] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>("");
  async function submit(event: FormEvent) {
    event.preventDefault();
    const target = groups.find((group) => group.id === destination);
    if (!target) return;
    setBusy(true); setError("");
    try { await onMoved(await post<CurrentSummary>(`/datasets/${dataset.id}/move`, { expected_revision: dataset.revision ?? 0, destination_id: destination, destination_revision: target.revision ?? 0, item_id: item.id, content_kind: item.kind })); }
    catch (cause) { setError(cause); } finally { setBusy(false); }
  }
  return <Modal title="移动到分组" onClose={() => { if (!busy) onClose(); }}><form onSubmit={(event) => void submit(event)}><div className="modal-body data-import-body"><MutationError error={error} onReload={async () => { await onReload(); setError(""); }} /><Field label="目标分组"><select required disabled={busy} value={destination} onChange={(event) => setDestination(event.target.value)}><option value="">选择分组</option>{groups.filter((group) => group.id !== dataset.id).map((group) => <option key={group.id} value={group.id}>{group.name}</option>)}</select></Field></div><div className="modal-footer"><span /><div><button type="button" className="button" disabled={busy} onClick={onClose}>取消</button><button className="button primary" disabled={busy || !destination}>{busy ? "移动中" : "移动"}</button></div></div></form></Modal>;
}

function DataListSearch({ label, value, onChange, onImport }: { label: string; value: string; onChange: (value: string) => void; onImport: () => void }) {
  return <div className="data-list-toolbar"><div className="search-input"><Search size={15} /><input aria-label={label} placeholder={label} value={value} onChange={(event) => onChange(event.target.value)} /></div><button className="button" onClick={onImport}><Upload size={15} />导入数据</button></div>;
}

function ObjectContent({ value }: { value: Record<string, unknown> }) {
  return <div className="data-object-content">{Object.entries(value).map(([key, entry]) => <div key={key} className="data-value-field"><h4>{key}</h4>{typeof entry === "string" ? <div className="data-prose">{entry || "（空文本）"}</div> : <pre>{stringify(entry)}</pre>}</div>)}</div>;
}

function ImportModal({ dataset, onClose, onImported, onReload }: { dataset: CurrentDataset; onClose: () => void; onImported: (item: CurrentSummary) => Promise<void>; onReload: () => Promise<void> }) {
  const [format, setFormat] = useState("text");
  const [text, setText] = useState("");
  const [jsonl, setJsonl] = useState("");
  const [documents, setDocuments] = useState<File[]>([]);
  const [mapping, setMapping] = useState(false);
  const [inputMapping, setInputMapping] = useState<{ name: string; path: string }[]>([{ name: "article", path: "/article" }]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>("");
  const file = useRef<HTMLInputElement>(null);

  async function submit(event: FormEvent) {
    event.preventDefault(); setBusy(true); setError("");
    try {
      let body: Record<string, unknown>;
      if (format === "text") {
        if (!text.trim()) throw new Error("填写文本内容");
        body = { jsonl: JSON.stringify({ input: { article: text } }) };
      } else if (format === "documents") {
        validateFiles(documents);
        body = { documents: await documentBodies(documents) };
      } else {
        const rows = parseRows(jsonl);
        if (mapping) {
          const fields = (values: { name: string; path: string }[]) => {
            if (values.some((item) => !item.name.trim() || !item.path.trim())) throw new Error("填写字段名称和来源路径");
            if (new Set(values.map((item) => item.name.trim())).size !== values.length) throw new Error("字段名称不能重复");
            return Object.fromEntries(values.map((item) => [item.name.trim(), item.path.trim()]));
          };
          body = { jsonl: rows.map((row) => JSON.stringify(row)).join("\n"), field_mapping: { input: fields(inputMapping), target: {} } };
        } else {
          if (rows.some((row) => hasReference(isObject(row.target) ? row.target : {}))) throw new Error("单次导入只能包含一种数据，预期答案请单独编辑");
          body = { jsonl: rows.map((row) => JSON.stringify(isObject(row.input) ? row : { input: row })).join("\n") };
        }
      }
      body.expected_revision = dataset.revision ?? 0;
      body.content_kind = "input";
      const item = await post<CurrentSummary>(`/datasets/${dataset.id}/imports`, body);
      await onImported(item);
    } catch (cause) { setError(cause); } finally { setBusy(false); }
  }
  return <Modal title={dataset.id === "local-ungrouped" ? "导入数据" : `导入数据 · ${dataset.name}`} onClose={() => { if (!busy) onClose(); }} wide><form onSubmit={(event) => void submit(event)}><div className="modal-body data-import-body">
    <MutationError error={error} onReload={async () => { await onReload(); setError(""); }} />
    <Field label="导入方式"><select value={format} disabled={busy} onChange={(event) => { setFormat(event.target.value); setError(""); if (file.current) file.current.value = ""; }}><option value="text">直接输入</option><option value="documents">上传文件（Word / Markdown / TXT）</option><option value="jsonl">JSON / JSONL</option></select></Field>
    {format === "text" ? <Field label="输入文本"><textarea required rows={10} disabled={busy} value={text} onChange={(event) => setText(event.target.value)} placeholder="输入或粘贴文本" /></Field> : format === "documents" ? <><Field label="输入文档"><input type="file" multiple disabled={busy} accept={documentAccept} onChange={(event) => { const selected = Array.from(event.target.files ?? []); setDocuments(selected); setError(""); }} /></Field><DocumentList files={documents} /></> : <>
      <div className="field"><div className="field-line"><span>输入内容</span><button className="button small" type="button" onClick={() => file.current?.click()}><Upload size={14} />选择文件</button></div>
        <input className="hidden" ref={file} type="file" accept=".json,.jsonl,.ndjson,.txt" disabled={busy} onChange={async (event) => { const selected = event.target.files?.[0]; if (selected) { try { setJsonl(await selected.text()); } catch (cause) { setError(message(cause)); } } }} />
        <textarea required rows={8} className="code-editor" aria-label="JSON 或 JSONL 内容" value={jsonl} onChange={(event) => setJsonl(event.target.value)} spellCheck={false} placeholder={'{"article":"…"}'} /></div>
      <label className="checkbox-field"><input type="checkbox" checked={mapping} onChange={(event) => setMapping(event.target.checked)} />配置内容字段</label>
      {mapping && <div className="data-mapping-grid"><MappingFields label="内容字段" values={inputMapping} onChange={setInputMapping} /></div>}
    </>}
  </div><div className="modal-footer"><span>{format === "text" ? `${text.trim() ? 1 : 0} 条数据` : format === "documents" ? `${documents.length} 个文件` : "JSON / JSONL"}</span><div><button type="button" className="button" disabled={busy} onClick={onClose}>取消</button><button className="button primary" disabled={busy || (format === "text" ? !text.trim() : format === "documents" ? !documents.length : !jsonl.trim())}><Check size={15} />{busy ? "导入中" : "导入"}</button></div></div></form></Modal>;
}

function MappingFields({ label, values, onChange }: { label: string; values: { name: string; path: string }[]; onChange: (value: { name: string; path: string }[]) => void }) {
  return <div className="data-field-mapping"><h3>{label}</h3>{values.map((item, index) => <div className="data-field-mapping-row" key={index}><input aria-label={`${label}名称 ${index + 1}`} placeholder="字段名称" value={item.name} onChange={(event) => onChange(values.map((entry, i) => i === index ? { ...entry, name: event.target.value } : entry))} /><input aria-label={`${label}来源 ${index + 1}`} placeholder="/来源字段" value={item.path} onChange={(event) => onChange(values.map((entry, i) => i === index ? { ...entry, path: event.target.value } : entry))} /><button className="button small" type="button" disabled={values.length === 1} onClick={() => onChange(values.filter((_, i) => i !== index))}>移除</button></div>)}<button type="button" className="button small" onClick={() => onChange([...values, { name: "", path: "" }])}><Plus size={13} />添加字段</button></div>;
}

function EditReferenceModal({ dataset, sample, onClose, onSaved, onReload }: { dataset: CurrentDataset; sample: Sample; onClose: () => void; onSaved: (item: CurrentDataset) => Promise<void>; onReload: () => Promise<void> }) {
  const openedRevision = useRef(dataset.revision ?? 0);
  const entries = Object.entries(sample.target);
  const simple = entries.length <= 1 && (entries.length === 0 || typeof entries[0][1] === "string");
  const [format, setFormat] = useState(simple ? "text" : "json");
  const [contentFormat, setContentFormat] = useState(simple ? "text" : "json");
  const [field, setField] = useState(entries[0]?.[0] ?? "answer");
  const [content, setContent] = useState(simple ? String(entries[0]?.[1] ?? "") : stringify(sample.target));
  const [documents, setDocuments] = useState<File[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>("");
  function changeFormat(next: string) {
    if (next !== "documents" && next !== contentFormat) {
      if (next === "json") setContent(stringify(content.trim() ? { [field]: content } : {}));
      else {
        try {
          const value: unknown = JSON.parse(content);
          if (!isObject(value) || Object.keys(value).length > 1 || Object.values(value).some((entry) => typeof entry !== "string")) throw new Error();
          const entry = Object.entries(value)[0]; setField(entry?.[0] ?? "answer"); setContent(String(entry?.[1] ?? ""));
        } catch { setError("多字段或结构化预期答案请继续使用 JSON 对象"); return; }
      }
      setContentFormat(next);
    }
    setError(""); setFormat(next);
  }
  async function save(event: FormEvent) {
    event.preventDefault(); setBusy(true); setError("");
    try {
      let body: Record<string, unknown> = { expected_revision: dataset.revision ?? 0 };
      if (format === "documents") {
        validateFiles(documents);
        if (documents.length !== 1) throw new Error("每条输入请选择一个预期答案文档");
        body = { ...body, documents: (await documentBodies(documents)).map((entry) => ({ ...entry, sample_id: sample.id })), target_field: field.trim() };
      } else {
        const target: unknown = format === "json" ? JSON.parse(content) : content.trim() ? { [field.trim()]: content } : {};
        if (!isObject(target)) throw new Error("预期答案必须为 JSON 对象");
        body.references = [{ sample_id: sample.id, target }];
      }
      await onSaved(await post<CurrentDataset>(`/datasets/${dataset.id}/references`, body));
    } catch (cause) { setError(cause); } finally { setBusy(false); }
  }
  return <Modal title={`编辑预期答案 · ${sampleTitle(sample)}`} onClose={onClose} wide><form onSubmit={(event) => void save(event)}><div className="modal-body data-import-body"><MutationError error={error} onReload={async () => { await onReload(); setError(""); }} />
    <Field label="预期答案格式"><select value={format} onChange={(event) => changeFormat(event.target.value)}><option value="text">文本</option><option value="json">JSON 对象</option><option value="documents">文档</option></select></Field>
    {format === "documents" && <Field label="预期答案字段"><input required value={field} onChange={(event) => setField(event.target.value)} /></Field>}
    {format === "documents" ? <><Field label="预期答案文档"><input type="file" accept={documentAccept} onChange={(event) => setDocuments(Array.from(event.target.files ?? []))} /></Field><DocumentList files={documents} /></> : <Field label="预期答案内容"><textarea className={format === "json" ? "code-editor" : ""} rows={14} value={content} onChange={(event) => setContent(event.target.value)} /></Field>}
    {format === "text" && <details className="data-technical"><summary>高级设置</summary><Field label="预期答案字段"><input required value={field} onChange={(event) => setField(event.target.value)} /></Field></details>}
    {(dataset.revision ?? 0) !== openedRevision.current && <details className="data-technical" open><summary>当前已保存预期答案</summary><ObjectContent value={dataset.samples.find((item) => item.id === sample.id)?.target ?? {}} /></details>}
    <details className="data-technical"><summary>查看对应输入</summary><ObjectContent value={sample.input} /></details>
  </div><div className="modal-footer"><span>{format !== "documents" && (!content.trim() || content.trim() === "{}") && hasReference(sample.target) ? "保存后清除本条预期答案" : ""}</span><div><button className="button" type="button" disabled={busy} onClick={onClose}>取消</button><button className="button primary" disabled={busy || (format === "documents" && documents.length !== 1) || (format !== "json" && !field.trim())}>{busy ? "保存中" : "保存预期答案"}</button></div></div></form></Modal>;
}

function PrepareModal({ dataset, onClose, onPrepared, onReload }: { dataset: CurrentDataset; onClose: () => void; onPrepared: (item: Prepared) => Promise<void>; onReload: () => Promise<void> }) {
  const counts = Object.fromEntries(Object.keys(splitName).map((split) => [split, dataset.samples.filter((sample) => sample.split === split).length]));
  const [mode, setMode] = useState(Object.values(counts).every((value) => value > 0) ? "preserve" : "auto");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>("");
  async function prepare() {
    setBusy(true); setError("");
    try { await onPrepared(await post<Prepared>(`/datasets/${dataset.id}/prepare`, { expected_revision: dataset.revision ?? 0, split_mode: mode })); }
    catch (cause) { setError(cause); } finally { setBusy(false); }
  }
  return <Modal title="确认数据" onClose={onClose}><div className="modal-body data-import-body"><MutationError error={error} onReload={async () => { await onReload(); setError(""); }} /><div className="data-confirm-summary"><strong>{dataset.name}</strong><span>{dataset.sample_count} 条输入 · {dataset.samples.filter((sample) => hasReference(sample.target)).length} 条已有预期答案</span></div>
    <Field label="数据划分"><select value={mode} onChange={(event) => setMode(event.target.value)} disabled={busy}><option value="auto">按来源分组自动划分</option><option value="preserve">保留文件中的划分</option></select></Field>
    {mode === "auto" ? <div className="data-check-status"><Check size={16} /><span>相同输入及同源样本保留在同一组</span></div> : <div className="data-split-counts">{Object.entries(splitName).map(([key, name]) => <div key={key}><span>{name}</span><strong>{counts[key]}</strong></div>)}</div>}
    {mode === "preserve" && Object.values(counts).some((value) => !value) && <ErrorNotice>优化集、验证集和测试集都需要样本，请自动划分或补充数据。</ErrorNotice>}
  </div><div className="modal-footer"><span /><div><button className="button" type="button" disabled={busy} onClick={onClose}>取消</button><button className="button primary" disabled={busy || (mode === "preserve" && Object.values(counts).some((value) => !value))} onClick={() => void prepare()}>{busy ? "检查并确认中" : "确认并继续"}<ArrowRight size={15} /></button></div></div></Modal>;
}

function MutationError({ error, onReload }: { error: unknown; onReload: () => Promise<void> }) {
  return error ? <div><ErrorNotice>{typeof error === "string" ? error : message(error)}</ErrorNotice>{error instanceof ApiError && error.status === 409 && <button type="button" className="button small" onClick={() => void onReload()}>重新载入数据</button>}</div> : null;
}
function DocumentList({ files }: { files: File[] }) { return files.length ? <ul className="data-document-list">{files.map((item, index) => <li key={`${item.name}-${index}`}><span>{item.name}</span><span>{number(item.size / 1024, 1)} KiB</span></li>)}</ul> : null; }
function isObject(value: unknown): value is Record<string, unknown> { return value !== null && typeof value === "object" && !Array.isArray(value); }
function hasReference(value: Record<string, unknown>): boolean { return Object.values(value).some((entry) => entry !== null && entry !== undefined && (typeof entry !== "string" || entry.trim().length > 0)); }
function sampleTitle(sample: Sample): string {
  for (const value of [sample.metadata?.original_filename, sample.metadata?.title, sample.input.title]) if (typeof value === "string" && value.trim()) return value;
  const text = Object.values(sample.input).find((value) => typeof value === "string" && value.trim());
  return typeof text === "string" ? text.replace(/\s+/g, " ").slice(0, 48) : sample.id;
}
function preview(value: Record<string, unknown>): string { return Object.entries(value).map(([key, entry]) => `${key}: ${typeof entry === "string" ? entry : JSON.stringify(entry)}`).join(" · ").replace(/\s+/g, " ").slice(0, 180); }
function parseRows(content: string): Record<string, unknown>[] {
  let rows: unknown[];
  try { const value: unknown = JSON.parse(content); rows = Array.isArray(value) ? value : [value]; }
  catch { rows = content.split(/\r?\n/).filter((line) => line.trim()).map((line, index) => { try { return JSON.parse(line) as unknown; } catch { throw new Error(`第 ${index + 1} 行不是合法 JSON`); } }); }
  if (!rows.length) throw new Error("至少需要一条数据");
  if (!rows.every(isObject)) throw new Error("每条数据必须为 JSON 对象");
  return rows;
}
function validateFiles(files: File[]) { if (!files.length || files.length > 100) throw new Error("每次导入需要 1–100 个文档"); if (files.some((item) => item.size > 4 * 1024 * 1024) || files.reduce((sum, item) => sum + item.size, 0) > 6 * 1024 * 1024) throw new Error("单文件上限 4 MiB，整批上限 6 MiB"); }
async function documentBodies(files: File[]) { return Promise.all(files.map(async (item) => ({ name: item.name, content_base64: await readBase64(item) }))); }
function readBase64(file: File): Promise<string> { return new Promise((resolve, reject) => { const reader = new FileReader(); reader.onerror = () => reject(new Error(`${file.name}：文件读取失败`)); reader.onabort = () => reject(new Error(`${file.name}：文件读取已取消`)); reader.onload = () => { const content = typeof reader.result === "string" ? reader.result.split(",", 2)[1] : undefined; if (content === undefined) reject(new Error(`${file.name}：文件读取失败`)); else resolve(content); }; reader.readAsDataURL(file); }); }
