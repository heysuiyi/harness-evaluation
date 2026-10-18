import { useRef, useState } from "react";
import {
  Check,
  ChevronRight,
  FileJson2,
  Plus,
  Search,
  Upload,
} from "lucide-react";
import {
  dateTime,
  message,
  number,
  post,
  projectPath,
  shortId,
  stringify,
} from "../api/client";
import { useResource } from "../api/useResource";
import type { Dataset, DatasetDetail, Sample, Snapshot } from "../api/types";
import {
  Empty,
  ErrorNotice,
  Field,
  Loading,
  Modal,
  PageHeader,
  Panel,
} from "../components/ui";

const splitName: Record<string, string> = {
  optimization: "优化集",
  validation: "验证集",
  test: "测试集",
};

export function DatasetsPage() {
  const datasets = useResource<Dataset[]>(`${projectPath}/datasets`, []);
  const [selectedId, setSelectedId] = useState("");
  const currentId = selectedId || datasets.data[0]?.id;
  const detail = useResource<DatasetDetail | null>(
    currentId ? `/datasets/${currentId}` : null,
    null,
  );
  const [importOpen, setImportOpen] = useState(false);
  const [sample, setSample] = useState<Sample | null>(null);
  const [search, setSearch] = useState("");
  const [split, setSplit] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const samples = (detail.data?.samples ?? []).filter(
    (item) =>
      (!split || item.split === split) &&
      (!search || stringify(item).toLowerCase().includes(search.toLowerCase())),
  );
  async function snapshot() {
    if (!currentId) return;
    setBusy(true);
    setError("");
    try {
      await post<Snapshot>(`/datasets/${currentId}/snapshots`);
      await detail.refresh();
    } catch (cause) {
      setError(message(cause));
    } finally {
      setBusy(false);
    }
  }
  return (
    <>
      <PageHeader title="数据集">
        <button className="button primary" onClick={() => setImportOpen(true)}>
          <Plus size={16} />
          导入数据
        </button>
      </PageHeader>
      <ErrorNotice>{datasets.error || detail.error || error}</ErrorNotice>
      <div className="split-layout datasets-layout">
        <Panel
          title="数据集"
          action={<span className="count">{datasets.data.length}</span>}
          className="resource-list-panel"
        >
          {datasets.loading ? (
            <Loading />
          ) : datasets.data.length === 0 ? (
            <Empty>暂无数据集</Empty>
          ) : (
            <div className="resource-list">
              {datasets.data.map((item) => (
                <button
                  key={item.id}
                  className={`resource-item ${currentId === item.id ? "selected" : ""}`}
                  onClick={() => {
                    setSelectedId(item.id);
                    setSearch("");
                    setSplit("");
                  }}
                >
                  <span className="resource-icon">
                    <FileJson2 size={18} />
                  </span>
                  <span className="resource-copy">
                    <strong>{item.name}</strong>
                    <span>
                      {number(item.sample_count)} 条 ·{" "}
                      {dateTime(item.created_at)}
                    </span>
                  </span>
                  <ChevronRight size={14} />
                </button>
              ))}
            </div>
          )}
        </Panel>
        <div className="stack">
          {currentId && detail.data ? (
            <>
              <Panel
                title={detail.data.name}
                action={<span className="id-label">{shortId(currentId)}</span>}
              >
                <div className="data-toolbar">
                  <div className="search-input">
                    <Search size={15} />
                    <input
                      aria-label="搜索样本"
                      value={search}
                      onChange={(event) => setSearch(event.target.value)}
                      placeholder="搜索样本"
                    />
                  </div>
                  <select
                    value={split}
                    onChange={(event) => setSplit(event.target.value)}
                    aria-label="数据划分"
                  >
                    <option value="">全部划分</option>
                    <option value="optimization">优化集</option>
                    <option value="validation">验证集</option>
                    <option value="test">测试集</option>
                  </select>
                  <span className="toolbar-count">{samples.length} 条</span>
                </div>
                <div className="table-scroll">
                  <table>
                    <thead>
                      <tr>
                        <th>样本 ID</th>
                        <th>划分</th>
                        <th>来源分组</th>
                        <th className="align-right">正文长度</th>
                        <th />
                      </tr>
                    </thead>
                    <tbody>
                      {samples.map((item) => (
                        <tr
                          key={item.id}
                          className="clickable-row"
                          onClick={() => setSample(item)}
                        >
                          <td className="mono strong">{item.id}</td>
                          <td>
                            <span className={`split-tag split-${item.split}`}>
                              {splitName[item.split] ?? item.split}
                            </span>
                          </td>
                          <td className="mono muted">{item.group_key}</td>
                          <td className="align-right mono">
                            {number(String(item.input?.article ?? "").length)}
                          </td>
                          <td className="align-right">
                            <ChevronRight size={15} />
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                  {samples.length === 0 && <Empty>无匹配样本</Empty>}
                </div>
              </Panel>
              <Panel
                title="快照"
                action={
                  <button
                    className="button small"
                    disabled={busy}
                    onClick={() => void snapshot()}
                  >
                    <Plus size={14} />
                    {busy ? "创建中" : "创建快照"}
                  </button>
                }
              >
                {(detail.data.snapshots ?? []).length ? (
                  <div className="table-scroll">
                    <table>
                      <thead>
                        <tr>
                          <th>快照 ID</th>
                          <th>Hash</th>
                          <th className="align-right">样本数</th>
                          <th>创建时间</th>
                        </tr>
                      </thead>
                      <tbody>
                        {detail.data.snapshots!.map((item) => (
                          <tr key={item.id}>
                            <td className="mono strong">{shortId(item.id)}</td>
                            <td className="mono muted">
                              {item.hash?.slice(0, 16) ?? "—"}
                            </td>
                            <td className="align-right mono">
                              {number(item.sample_count)}
                            </td>
                            <td>{dateTime(item.created_at)}</td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                ) : (
                  <Empty>暂无快照</Empty>
                )}
              </Panel>
            </>
          ) : detail.loading && currentId ? (
            <Loading />
          ) : (
            <Panel>
              <Empty>未选择数据集</Empty>
            </Panel>
          )}
        </div>
      </div>
      {importOpen && (
        <ImportModal
          onClose={() => setImportOpen(false)}
          onImported={async (item) => {
            setImportOpen(false);
            setSelectedId(item.id);
            await datasets.refresh();
          }}
        />
      )}
      {sample && (
        <Modal title={sample.id} onClose={() => setSample(null)} wide>
          <div className="modal-body">
            <div className="inline-metadata">
              <span className="split-tag">{splitName[sample.split]}</span>
              <code>{sample.group_key}</code>
            </div>
            <div className="artifact-block">
              <h3>输入</h3>
              <pre>{stringify(sample.input)}</pre>
            </div>
            <div className="artifact-block">
              <h3>参考</h3>
              <pre>{stringify(sample.target)}</pre>
            </div>
            <div className="artifact-block">
              <h3>元数据</h3>
              <pre>{stringify(sample.metadata ?? {})}</pre>
            </div>
          </div>
        </Modal>
      )}
    </>
  );
}

function ImportModal({
  onClose,
  onImported,
}: {
  onClose: () => void;
  onImported: (item: Dataset) => Promise<void>;
}) {
  const [format, setFormat] = useState("documents");
  const [name, setName] = useState("");
  const [jsonl, setJsonl] = useState("");
  const [documents, setDocuments] = useState<File[]>([]);
  const [documentSplit, setDocumentSplit] = useState("optimization");
  const [mapping, setMapping] = useState(false);
  const [article, setArticle] = useState("");
  const [summary, setSummary] = useState("");
  const [keywords, setKeywords] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const file = useRef<HTMLInputElement>(null);
  async function submit(event: React.FormEvent) {
    event.preventDefault();
    setBusy(true);
    setError("");
    try {
      const fieldMapping = mapping
        ? {
            article,
            ...(summary ? { summary } : {}),
            ...(keywords ? { keywords } : {}),
          }
        : undefined;
      let body: unknown;
      if (format === "documents") {
        if (!documents.length || documents.length > 100)
          throw new Error("每次导入需要 1–100 个文档");
        if (
          documents.some((item) => item.size > 4 * 1024 * 1024) ||
          documents.reduce((total, item) => total + item.size, 0) >
            6 * 1024 * 1024
        )
          throw new Error("单文件上限 4 MiB，整批上限 6 MiB");
        body = {
          name,
          split: documentSplit,
          documents: await Promise.all(
            documents.map(async (item) => ({
              name: item.name,
              content_base64: await readBase64(item),
            })),
          ),
        };
      } else {
        body = {
          name,
          jsonl,
          ...(fieldMapping ? { field_mapping: fieldMapping } : {}),
        };
      }
      const item = await post<Dataset>(`${projectPath}/dataset-imports`, body);
      await onImported(item);
    } catch (cause) {
      setError(message(cause));
    } finally {
      setBusy(false);
    }
  }
  return (
    <Modal title="导入数据" onClose={onClose} wide>
      <form onSubmit={(event) => void submit(event)}>
        <div className="modal-body">
          <ErrorNotice>{error}</ErrorNotice>
          <Field label="数据集名称">
            <input
              required
              value={name}
              onChange={(event) => setName(event.target.value)}
              autoFocus
            />
          </Field>
          <Field label="导入格式">
            <select
              value={format}
              disabled={busy}
              onChange={(event) => {
                setFormat(event.target.value);
                setError("");
                if (file.current) file.current.value = "";
              }}
            >
              <option value="documents">Word / Markdown / TXT</option>
              <option value="jsonl">JSONL</option>
            </select>
          </Field>
          {format === "documents" ? (
            <>
              <Field label="数据划分">
                <select
                  value={documentSplit}
                  disabled={busy}
                  onChange={(event) => setDocumentSplit(event.target.value)}
                >
                  <option value="optimization">优化集</option>
                  <option value="validation">验证集</option>
                  <option value="test">测试集</option>
                </select>
              </Field>
              <Field label="文档（.docx、.doc、.docs、.md、.markdown、.txt）">
                <input
                  ref={file}
                  type="file"
                  multiple
                  disabled={busy}
                  accept=".docx,.doc,.docs,.md,.markdown,.txt"
                  onChange={(event) => {
                    const selected = Array.from(event.target.files ?? []);
                    setDocuments(selected);
                    setError("");
                    if (!name && selected[0])
                      setName(selected[0].name.replace(/\.[^.]+$/, ""));
                  }}
                />
              </Field>
              {documents.length > 0 && (
                <div className="table-scroll">
                  <table>
                    <thead>
                      <tr>
                        <th>文件名</th>
                        <th className="align-right">大小（KiB）</th>
                      </tr>
                    </thead>
                    <tbody>
                      {documents.map((item, index) => (
                        <tr key={`${item.name}-${index}`}>
                          <td>{item.name}</td>
                          <td className="align-right mono">
                            {number(item.size / 1024, 1)}
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )}
            </>
          ) : (
            <>
              <div className="field">
                <div className="field-line">
                  <span>JSONL</span>
                  <button
                    className="button small"
                    type="button"
                    onClick={() => file.current?.click()}
                  >
                    <Upload size={14} />
                    选择文件
                  </button>
                </div>
                <input
                  className="hidden"
                  type="file"
                  ref={file}
                  accept=".jsonl,.ndjson,.json,.txt"
                  disabled={busy}
                  onChange={async (event) => {
                    const selected = event.target.files?.[0];
                    if (selected) {
                      try {
                        setJsonl(await selected.text());
                        if (!name)
                          setName(selected.name.replace(/\.[^.]+$/, ""));
                      } catch (cause) {
                        setError(message(cause));
                      }
                    }
                  }}
                />
                <textarea
                  required
                  className="code-editor import-editor"
                  value={jsonl}
                  onChange={(event) => setJsonl(event.target.value)}
                  spellCheck={false}
                  aria-label="JSONL 内容"
                />
              </div>
              <label className="checkbox-field">
                <input
                  type="checkbox"
                  checked={mapping}
                  onChange={(event) => setMapping(event.target.checked)}
                />
                字段映射
              </label>
              {mapping && (
                <div className="form-grid three-columns">
                  <Field label="正文字段">
                    <input
                      required
                      value={article}
                      onChange={(event) => setArticle(event.target.value)}
                    />
                  </Field>
                  <Field label="摘要字段">
                    <input
                      value={summary}
                      onChange={(event) => setSummary(event.target.value)}
                    />
                  </Field>
                  <Field label="关键词字段">
                    <input
                      value={keywords}
                      onChange={(event) => setKeywords(event.target.value)}
                    />
                  </Field>
                </div>
              )}
            </>
          )}
        </div>
        <div className="modal-footer">
          <span className="muted mono">
            {format === "documents"
              ? documents.length
              : jsonl.trim()
                ? jsonl.trim().split(/\r?\n/).filter(Boolean).length
                : 0}{" "}
            {format === "documents" ? "个文档" : "行"}
          </span>
          <div>
            <button type="button" className="button" onClick={onClose}>
              取消
            </button>
            <button
              className="button primary"
              disabled={
                busy ||
                (format === "documents" ? !documents.length : !jsonl.trim())
              }
            >
              <Check size={15} />
              {busy ? "导入中" : "导入"}
            </button>
          </div>
        </div>
      </form>
    </Modal>
  );
}

function readBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () => reject(new Error(`${file.name}：文件读取失败`));
    reader.onabort = () => reject(new Error(`${file.name}：文件读取已取消`));
    reader.onload = () => {
      const content =
        typeof reader.result === "string"
          ? reader.result.split(",", 2)[1]
          : undefined;
      if (content === undefined)
        reject(new Error(`${file.name}：文件读取失败`));
      else resolve(content);
    };
    reader.readAsDataURL(file);
  });
}
