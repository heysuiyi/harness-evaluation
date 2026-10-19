import { useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";
import { ArrowRight, Check, FileText, Plus, Search, Upload } from "lucide-react";
import { useNavigate, useSearchParams } from "react-router-dom";
import { ApiError, dateTime, message, number, post, projectPath, shortId, stringify } from "../api/client";
import { useResource } from "../api/useResource";
import type { Dataset, DatasetDetail, Sample, Snapshot } from "../api/types";
import { Empty, ErrorNotice, Field, Loading, Modal, PageHeader, Panel } from "../components/ui";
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
  const currentId = draft.dataset_id;
  const detail = useResource<CurrentDataset | null>(currentId ? `/datasets/${currentId}` : null, null);
  const [importMode, setImportMode] = useState<"new" | "append" | null>(null);
  const [referencesOpen, setReferencesOpen] = useState(false);
  const [editingSample, setEditingSample] = useState<Sample | null>(null);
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
    if (requestedSample) { setSelectedSample(requestedSample); setSearch(""); setFilter(""); }
  }, [requestedSample]);

  useEffect(() => {
    if (current && draft.snapshot_id && (current.revision ?? 0) > draft.dataset_revision) {
      void updateDraft({ snapshot_id: "", dataset_revision: current.revision ?? 0, standards_confirmed: false });
    }
  }, [current, draft.snapshot_id, draft.dataset_revision, updateDraft]);

  async function chooseDataset(value: string) {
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
    await datasets.refresh();
    if (item.id === currentId) await detail.refresh();
  }

  return <div className="data-workspace">
    <PageHeader title="数据准备">
      {currentId && <button className="button" onClick={() => setImportMode("new")}><Plus size={15} />新建数据集</button>}
    </PageHeader>
    <ErrorNotice>{error || datasets.error || detail.error}</ErrorNotice>
    {datasets.loading ? <Loading /> : <>
      {datasets.data.length > 0 && <div className="data-selection-bar">
        <Field label="数据集"><select aria-label="选择数据集" value={currentId} onChange={(event) => void chooseDataset(event.target.value)}>
          <option value="">选择数据集</option>
          {datasets.data.map((item) => <option key={item.id} value={item.id}>{item.name} · {item.sample_count} 条</option>)}
        </select></Field>
        {current && <div className="data-selection-actions">
          <button className="button" onClick={() => setImportMode("append")}><Plus size={15} />追加输入</button>
          <button className="button" onClick={() => setReferencesOpen(true)}><Upload size={15} />配对标杆</button>
        </div>}
      </div>}
      {currentId && detail.loading ? <Loading /> : current ? <>
        <div className="data-overview" aria-label="数据状态">
          <span><strong>{number(current.sample_count)}</strong> 条输入</span>
          <button className={filter === "missing" ? "selected" : ""} onClick={() => setFilter(filter === "missing" ? "" : "missing")}>
            <strong>{number(referenced)}</strong> 条已有标杆<span className="muted"> · {current.sample_count - referenced} 条未配对</span>
          </button>
          <span className={confirmed ? "data-ready" : "muted"}>{confirmed ? "✓ 数据已确认" : "待确认数据"}</span>
        </div>
        <Panel className="data-reader-panel">
          <div className="data-reader">
            <aside className="data-sample-list" aria-label="样本列表">
              <div className="data-list-filters">
                <div className="search-input"><Search size={15} /><input aria-label="搜索数据" placeholder="搜索数据" value={search} onChange={(event) => setSearch(event.target.value)} /></div>
                <select aria-label="筛选样本" value={filter} onChange={(event) => setFilter(event.target.value)}>
                  <option value="">全部样本 · {current.sample_count}</option><option value="missing">未配对标杆 · {current.sample_count - referenced}</option>
                  {Object.entries(splitName).map(([key, title]) => <option key={key} value={key}>{title} · {current.samples.filter((item) => item.split === key).length}</option>)}
                </select>
              </div>
              <div className="data-sample-buttons">
                {samples.map((item, index) => <button key={item.id} aria-current={sample?.id === item.id ? "true" : undefined} className={`data-sample-button ${sample?.id === item.id ? "selected" : ""}`} onClick={() => setSelectedSample(item.id)}>
                  <span className="data-sample-title"><span>{index + 1}</span><strong>{sampleTitle(item)}</strong></span>
                  <span className="data-sample-preview">{preview(item.input)}</span>
                  <span className="data-sample-status"><span>{splitName[item.split]}</span><span>{hasReference(item.target) ? "已配对标杆" : "未配对标杆"}</span></span>
                </button>)}
                {samples.length === 0 && <Empty>无匹配样本</Empty>}
              </div>
            </aside>
            <div className="data-reading-area">
              {sample ? <>
                <div className="data-reading-heading"><h2>{sampleTitle(sample)}</h2><span>{splitName[sample.split]}</span></div>
                <div className="data-content-pair">
                  <section className="data-content-column"><div className="data-content-heading"><h3>输入数据</h3><span>{Object.keys(sample.input).length} 个字段</span></div><ObjectContent value={sample.input} /></section>
                  <section className="data-content-column"><div className="data-content-heading"><h3>标杆数据</h3><button className="button small" onClick={() => setEditingSample(sample)}>{hasReference(sample.target) ? "编辑标杆" : "添加标杆"}</button></div>
                    {hasReference(sample.target) ? <ObjectContent value={sample.target} /> : <div className="data-unpaired"><FileText size={25} /><span>未配对标杆</span><button className="button small" onClick={() => setEditingSample(sample)}>添加标杆</button></div>}
                  </section>
                </div>
                <details className="data-technical"><summary>来源与版本</summary><dl><dt>样本 ID</dt><dd>{sample.id}</dd><dt>来源分组</dt><dd>{sample.group_key}</dd><dt>数据修订</dt><dd>{revision}</dd></dl><pre>{stringify(sample.metadata ?? {})}</pre></details>
              </> : <Empty>无匹配样本</Empty>}
            </div>
          </div>
        </Panel>
        <div className="data-next-bar"><span>{confirmed ? `已确认 · ${number(current.sample_count)} 条` : `${number(current.sample_count)} 条输入 · ${number(referenced)} 条标杆`}</span><button className="button primary" onClick={() => { if (confirmed) navigate("/task"); else { prepareSequence.current++; setPrepareOpen(true); } }}>{confirmed ? "继续：目标与标准" : "确认数据并继续"}<ArrowRight size={16} /></button></div>
        {(current.snapshots ?? []).length > 0 && <details className="data-history"><summary>已确认版本 · {current.snapshots.length}</summary><div className="table-scroll"><table><thead><tr><th>确认时间</th><th>样本数</th><th>版本 ID</th><th>内容摘要</th></tr></thead><tbody>{current.snapshots.map((item) => <tr key={item.id}><td>{dateTime(item.created_at)}</td><td>{item.sample_count}</td><td className="mono">{shortId(item.id)}</td><td className="mono">{item.hash?.slice(0, 16)}</td></tr>)}</tbody></table></div></details>}
      </> : <Panel className="data-empty"><FileText size={34} /><h2>{datasets.data.length ? "选择数据集" : "尚未导入数据"}</h2><button className="button primary" onClick={() => setImportMode("new")}><Upload size={16} />导入输入数据</button></Panel>}
    </>}
    {importMode && <ImportModal dataset={importMode === "append" ? current : null} onReload={detail.refresh} onClose={() => setImportMode(null)} onImported={async (item) => { await changed(item); setImportMode(null); }} />}
    {referencesOpen && current && <ReferencesModal dataset={current} onReload={detail.refresh} onClose={() => setReferencesOpen(false)} onSaved={async (item) => { await changed(item); setReferencesOpen(false); }} />}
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

function ObjectContent({ value }: { value: Record<string, unknown> }) {
  return <div className="data-object-content">{Object.entries(value).map(([key, entry]) => <div key={key} className="data-value-field"><h4>{key}</h4>{typeof entry === "string" ? <div className="data-prose">{entry || "（空文本）"}</div> : <pre>{stringify(entry)}</pre>}</div>)}</div>;
}

function ImportModal({ dataset, onClose, onImported, onReload }: { dataset: CurrentDataset | null; onClose: () => void; onImported: (item: CurrentSummary) => Promise<void>; onReload: () => Promise<void> }) {
  const [format, setFormat] = useState("documents");
  const [contentKind, setContentKind] = useState("input");
  const [name, setName] = useState("");
  const [jsonl, setJsonl] = useState("");
  const [documents, setDocuments] = useState<File[]>([]);
  const [mapping, setMapping] = useState(false);
  const [inputMapping, setInputMapping] = useState<{ name: string; path: string }[]>([{ name: "article", path: "/article" }]);
  const [targetMapping, setTargetMapping] = useState<{ name: string; path: string }[]>([{ name: "answer", path: "/answer" }]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>("");
  const file = useRef<HTMLInputElement>(null);

  async function submit(event: FormEvent) {
    event.preventDefault(); setBusy(true); setError("");
    try {
      let body: Record<string, unknown>;
      if (format === "documents") {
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
          body = { jsonl: rows.map((row) => JSON.stringify(row)).join("\n"), field_mapping: { input: fields(inputMapping), target: contentKind === "paired" ? fields(targetMapping) : {} } };
        } else {
          if (rows.some((row) => !isObject(row.input))) throw new Error("未找到 input 字段，请选择“配置输入和标杆字段”");
          if (contentKind === "input" && rows.some((row) => hasReference(isObject(row.target) ? row.target : {}))) throw new Error("文件包含标杆数据，请选择“输入与标杆已配对”");
          if (contentKind === "paired" && rows.some((row) => row.target !== undefined && !isObject(row.target))) throw new Error("target 必须为对象");
          body = { jsonl: rows.map((row) => JSON.stringify(row)).join("\n") };
        }
      }
      if (dataset) body.expected_revision = dataset.revision ?? 0;
      else body.name = name.trim();
      const item = await post<CurrentSummary>(dataset ? `/datasets/${dataset.id}/imports` : `${projectPath}/dataset-imports`, body);
      await onImported(item);
    } catch (cause) { setError(cause); } finally { setBusy(false); }
  }
  return <Modal title={dataset ? `追加输入 · ${dataset.name}` : "导入数据"} onClose={onClose} wide><form onSubmit={(event) => void submit(event)}><div className="modal-body data-import-body">
    <MutationError error={error} onReload={async () => { await onReload(); setError(""); }} />
    {!dataset && <Field label="数据集名称"><input required autoFocus value={name} onChange={(event) => setName(event.target.value)} /></Field>}
    <div className="data-choice-row" aria-label="导入内容">{[["input", "输入数据"], ["paired", "输入与标杆已配对"]].map(([key, label]) => <label className={contentKind === key ? "selected" : ""} key={key}><input type="radio" name="import-kind" value={key} checked={contentKind === key} onChange={() => { setContentKind(key); if (key === "paired") setFormat("jsonl"); setError(""); }} />{label}</label>)}</div>
    <Field label="文件格式"><select value={format} disabled={busy} onChange={(event) => { setFormat(event.target.value); setError(""); if (file.current) file.current.value = ""; }}><option value="documents" disabled={contentKind === "paired"}>Word / Markdown / TXT</option><option value="jsonl">JSON / JSONL</option></select></Field>
    {format === "documents" ? <><Field label="输入文档"><input type="file" multiple disabled={busy} accept={documentAccept} onChange={(event) => { const selected = Array.from(event.target.files ?? []); setDocuments(selected); setError(""); if (!name && selected[0]) setName(selected[0].name.replace(/\.[^.]+$/, "")); }} /></Field><DocumentList files={documents} /></> : <>
      <div className="field"><div className="field-line"><span>输入内容</span><button className="button small" type="button" onClick={() => file.current?.click()}><Upload size={14} />选择文件</button></div>
        <input className="hidden" ref={file} type="file" accept=".json,.jsonl,.ndjson,.txt" disabled={busy} onChange={async (event) => { const selected = event.target.files?.[0]; if (selected) { try { setJsonl(await selected.text()); if (!name) setName(selected.name.replace(/\.[^.]+$/, "")); } catch (cause) { setError(message(cause)); } } }} />
        <textarea required rows={8} className="code-editor" aria-label="JSON 或 JSONL 内容" value={jsonl} onChange={(event) => setJsonl(event.target.value)} spellCheck={false} placeholder={contentKind === "paired" ? '{"input":{"article":"…"},"target":{"answer":"…"}}' : '{"input":{"article":"…"}}'} /></div>
      <label className="checkbox-field"><input type="checkbox" checked={mapping} onChange={(event) => setMapping(event.target.checked)} />配置输入和标杆字段</label>
      {mapping && <div className="data-mapping-grid"><MappingFields label="输入字段" values={inputMapping} onChange={setInputMapping} />{contentKind === "paired" && <MappingFields label="标杆字段" values={targetMapping} onChange={setTargetMapping} />}</div>}
    </>}
  </div><div className="modal-footer"><span>{format === "documents" ? `${documents.length} 个文件` : "JSON / JSONL"}</span><div><button type="button" className="button" disabled={busy} onClick={onClose}>取消</button><button className="button primary" disabled={busy || (!dataset && !name.trim()) || (format === "documents" ? !documents.length : !jsonl.trim())}><Check size={15} />{busy ? "解析并导入中" : "导入"}</button></div></div></form></Modal>;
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
        } catch { setError("多字段或结构化标杆请继续使用 JSON 对象"); return; }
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
        if (documents.length !== 1) throw new Error("每条输入请选择一个标杆文档");
        body = { ...body, documents: (await documentBodies(documents)).map((entry) => ({ ...entry, sample_id: sample.id })), target_field: field.trim() };
      } else {
        const target: unknown = format === "json" ? JSON.parse(content) : content.trim() ? { [field.trim()]: content } : {};
        if (!isObject(target)) throw new Error("标杆数据必须为 JSON 对象");
        body.references = [{ sample_id: sample.id, target }];
      }
      await onSaved(await post<CurrentDataset>(`/datasets/${dataset.id}/references`, body));
    } catch (cause) { setError(cause); } finally { setBusy(false); }
  }
  return <Modal title={`编辑标杆 · ${sampleTitle(sample)}`} onClose={onClose} wide><form onSubmit={(event) => void save(event)}><div className="modal-body data-import-body"><MutationError error={error} onReload={async () => { await onReload(); setError(""); }} />
    <Field label="标杆格式"><select value={format} onChange={(event) => changeFormat(event.target.value)}><option value="text">文本</option><option value="json">JSON 对象</option><option value="documents">文档</option></select></Field>
    {format !== "json" && <Field label="标杆字段"><input required value={field} onChange={(event) => setField(event.target.value)} /></Field>}
    {format === "documents" ? <><Field label="标杆文档"><input type="file" accept={documentAccept} onChange={(event) => setDocuments(Array.from(event.target.files ?? []))} /></Field><DocumentList files={documents} /></> : <Field label="标杆内容"><textarea className={format === "json" ? "code-editor" : ""} rows={14} value={content} onChange={(event) => setContent(event.target.value)} /></Field>}
    {(dataset.revision ?? 0) !== openedRevision.current && <details className="data-technical" open><summary>当前已保存标杆</summary><ObjectContent value={dataset.samples.find((item) => item.id === sample.id)?.target ?? {}} /></details>}
    <details className="data-technical"><summary>查看对应输入</summary><ObjectContent value={sample.input} /></details>
  </div><div className="modal-footer"><span>{format !== "documents" && (!content.trim() || content.trim() === "{}") && hasReference(sample.target) ? "保存后清除本条标杆" : ""}</span><div><button className="button" type="button" disabled={busy} onClick={onClose}>取消</button><button className="button primary" disabled={busy || (format === "documents" && documents.length !== 1) || (format !== "json" && !field.trim())}>{busy ? "保存中" : "保存标杆"}</button></div></div></form></Modal>;
}

function ReferencesModal({ dataset, onClose, onSaved, onReload }: { dataset: CurrentDataset; onClose: () => void; onSaved: (item: CurrentDataset) => Promise<void>; onReload: () => Promise<void> }) {
  const [format, setFormat] = useState("documents");
  const [documents, setDocuments] = useState<File[]>([]);
  const [pairs, setPairs] = useState<string[]>([]);
  const [field, setField] = useState("answer");
  const [json, setJson] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>("");
  async function submit(event: FormEvent) {
    event.preventDefault(); setBusy(true); setError("");
    try {
      let body: Record<string, unknown> = { expected_revision: dataset.revision ?? 0 };
      if (format === "documents") {
        validateFiles(documents);
        if (pairs.some((entry) => !entry) || pairs.length !== documents.length) throw new Error("为每个标杆文档选择对应输入");
        if (new Set(pairs).size !== pairs.length) throw new Error("同一条输入不能重复配对");
        body = { ...body, documents: (await documentBodies(documents)).map((entry, index) => ({ ...entry, sample_id: pairs[index] })), target_field: field.trim() };
      } else {
        const rows = parseRows(json);
        if (rows.some((row) => typeof (row.sample_id ?? row.id) !== "string" || !isObject(row.target))) throw new Error("每条标杆需包含 sample_id 和 target 对象");
        body.references = rows.map((row) => ({ sample_id: row.sample_id ?? row.id, target: row.target }));
      }
      await onSaved(await post<CurrentDataset>(`/datasets/${dataset.id}/references`, body));
    } catch (cause) { setError(cause); } finally { setBusy(false); }
  }
  return <Modal title={`配对标杆 · ${dataset.name}`} onClose={onClose} wide><form onSubmit={(event) => void submit(event)}><div className="modal-body data-import-body"><MutationError error={error} onReload={async () => { await onReload(); setError(""); }} />
    <Field label="标杆格式"><select value={format} onChange={(event) => { setFormat(event.target.value); setError(""); }}><option value="documents">Word / Markdown / TXT</option><option value="json">JSON / JSONL</option></select></Field>
    {format === "documents" ? <><Field label="标杆字段"><input required value={field} onChange={(event) => setField(event.target.value)} /></Field><Field label="标杆文档"><input type="file" multiple accept={documentAccept} onChange={(event) => { const selected = Array.from(event.target.files ?? []); setDocuments(selected); setPairs(selected.map(() => "")); }} /></Field>
      {documents.length > 0 && <div className="table-scroll"><table><thead><tr><th>标杆文档</th><th>对应输入</th></tr></thead><tbody>{documents.map((item, index) => <tr key={`${item.name}-${index}`}><td>{item.name}</td><td><select required aria-label={`${item.name} 对应输入`} value={pairs[index] ?? ""} onChange={(event) => setPairs(pairs.map((entry, i) => i === index ? event.target.value : entry))}><option value="">选择对应输入</option>{dataset.samples.map((sample) => <option key={sample.id} value={sample.id} disabled={pairs.includes(sample.id) && pairs[index] !== sample.id}>{sampleTitle(sample)}{hasReference(sample.target) ? " · 替换已有标杆" : ""}</option>)}</select></td></tr>)}</tbody></table></div>}
    </> : <><Field label="标杆文件"><input type="file" accept=".json,.jsonl,.ndjson,.txt" onChange={async (event) => { const file = event.target.files?.[0]; if (file) try { setJson(await file.text()); } catch (cause) { setError(message(cause)); } }} /></Field><Field label="标杆内容"><textarea required rows={10} className="code-editor" value={json} onChange={(event) => setJson(event.target.value)} placeholder={'{"sample_id":"样本 ID","target":{"answer":"…"}}'} /></Field><details className="data-technical"><summary>查看样本 ID</summary><div className="table-scroll"><table><thead><tr><th>输入</th><th>样本 ID</th></tr></thead><tbody>{dataset.samples.map((sample) => <tr key={sample.id}><td>{sampleTitle(sample)}</td><td><code>{sample.id}</code></td></tr>)}</tbody></table></div></details></>}
  </div><div className="modal-footer"><span>{format === "documents" ? `${pairs.filter(Boolean).length} / ${documents.length} 已配对` : "按样本 ID 配对"}</span><div><button className="button" type="button" disabled={busy} onClick={onClose}>取消</button><button className="button primary" disabled={busy || (format === "documents" ? !documents.length || pairs.some((entry) => !entry) || !field.trim() : !json.trim())}>{busy ? "保存中" : "保存配对"}</button></div></div></form></Modal>;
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
  return <Modal title="确认数据" onClose={onClose}><div className="modal-body data-import-body"><MutationError error={error} onReload={async () => { await onReload(); setError(""); }} /><div className="data-confirm-summary"><strong>{dataset.name}</strong><span>{dataset.sample_count} 条输入 · {dataset.samples.filter((sample) => hasReference(sample.target)).length} 条已有标杆</span></div>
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
