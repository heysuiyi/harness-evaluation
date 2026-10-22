import { useWorkspace } from "./workspace/WorkspaceContext";
import { useEffect, useState } from "react";
import { useSearchParams } from "react-router-dom";
import {
  Check,
  CheckCircle2,
  ChevronRight,
  GitCompareArrows,
  History,
  RotateCcw,
  Save,
} from "lucide-react";
import {
  ApiError,
  dateTime,
  message,
  post,
  shortId,
  number,
  stringify,
} from "../api/client";
import type { Prompt, PromptVersion } from "../api/types";
import { useResource } from "../api/useResource";
import { useUnsavedDraft } from "../api/useUnsavedDraft";
import {
  Empty,
  ErrorNotice,
  Field,
  Loading,
  Modal,
  PageHeader,
  Panel,
} from "../components/ui";

export function PromptsPage() {
  const { groupPath } = useWorkspace();
  const [params] = useSearchParams();
  const requestedVersion = params.get("version") ?? "";
  const prompts = useResource<Prompt[]>(`${groupPath}/prompts`, []);
  const [promptId, setPromptId] = useState("");
  const prompt =
    prompts.data.find((item) => item.id === promptId) ??
    prompts.data.find((item) =>
      item.versions.some((version) => version.id === requestedVersion),
    ) ??
    prompts.data[0];
  const [versionId, setVersionId] = useState(requestedVersion);
  const version =
    prompt?.versions.find((item) => item.id === versionId) ??
    prompt?.versions.find((item) => item.id === prompt.current_version_id) ??
    [...(prompt?.versions ?? [])].sort((a, b) => b.number - a.number)[0];
  const current = prompt?.versions.find(
    (item) => item.id === prompt.current_version_id,
  );
  const [content, setContent] = useState("");
  const [reason, setReason] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [activation, setActivation] = useState(false);
  const [activationReason, setActivationReason] = useState("");
  const [diff, setDiff] = useState(false);
  const dirty = !!version && content !== version.content;
  useUnsavedDraft(dirty);
  useEffect(() => {
    setContent(version?.content ?? "");
    setReason("");
    setError("");
  }, [version?.id]);
  function selectVersion(id: string) {
    if (!dirty || window.confirm("放弃未保存的更改？")) setVersionId(id);
  }
  async function save() {
    if (!prompt || !version) return;
    setBusy(true);
    setError("");
    try {
      const result = await post<PromptVersion>(
        `${groupPath}/prompts/${prompt.id}/versions`,
        { content, change_reason: reason, parent_id: version.id },
      );
      await prompts.refresh();
      setVersionId(result.id);
    } catch (cause) {
      setError(message(cause));
    } finally {
      setBusy(false);
    }
  }
  async function activate(event: React.FormEvent) {
    event.preventDefault();
    if (!prompt || !version) return;
    setBusy(true);
    setError("");
    try {
      await post<Prompt>(`${groupPath}/prompts/${prompt.id}/activations`, {
        version_id: version.id,
        expected_current_version_id: prompt.current_version_id,
        reason: activationReason,
      });
      setActivation(false);
      setActivationReason("");
      await prompts.refresh();
    } catch (cause) {
      setError(message(cause));
      if (cause instanceof ApiError && cause.status === 409) {
        await prompts.refresh();
        setActivation(false);
      }
    } finally {
      setBusy(false);
    }
  }
  async function copyToGroup() {
    if (!prompt || !version || busy) return;
    setBusy(true); setError("");
    try {
      const copy = await post<Prompt>(`${groupPath}/prompts`, { name: prompt.name, source_version_id: version.id });
      await prompts.refresh(); setPromptId(copy.id); setVersionId(copy.current_version_id);
    } catch(cause) { setError(message(cause)); } finally { setBusy(false); }
  }
  const rollback =
    !!current && !!version && (version.number ?? 0) < (current.number ?? 0);
  return (
    <>
      <PageHeader title="提示词版本">
        {prompt?.group_access === "historical" && <button className="button" disabled={busy} onClick={() => void copyToGroup()}>复制到当前实验组</button>}
        <button
          className="button primary"
          onClick={() => void save()}
          disabled={prompt?.group_access === "historical" || !dirty || busy || !reason.trim()}
        >
          <Save size={15} />
          {busy ? "保存中" : "保存新版本"}
        </button>
      </PageHeader>
      <ErrorNotice>{prompts.error || error}</ErrorNotice>
      {prompts.loading ? (
        <Loading />
      ) : !prompt ? (
        <Panel>
          <Empty>暂无提示词</Empty>
        </Panel>
      ) : (
        <>
          <div className="selection-bar">
            <Field label="提示词">
              <select
                value={prompt.id}
                onChange={(event) => {
                  if (!dirty || window.confirm("放弃未保存的更改？")) {
                    setPromptId(event.target.value);
                    setVersionId("");
                  }
                }}
              >
                {prompts.data.map((item) => (
                  <option key={item.id} value={item.id}>
                    {item.name}
                  </option>
                ))}
              </select>
            </Field>
            <div className="current-version-label">
              <span>当前版本</span>
              <strong>v{current?.number ?? "—"}</strong>
              <span className="mono">{shortId(prompt.current_version_id)}</span>
            </div>
          </div>
          <div className="split-layout prompts-layout">
            <Panel
              title="版本历史"
              action={<History size={16} className="muted" />}
              className="resource-list-panel"
            >
              <div className="version-list">
                {[...prompt.versions]
                  .sort((a, b) => b.number - a.number)
                  .map((item) => (
                    <button
                      className={`version-item ${version?.id === item.id ? "selected" : ""}`}
                      key={item.id}
                      onClick={() => selectVersion(item.id)}
                    >
                      <div className="version-line">
                        <strong>v{item.number}</strong>
                        {item.id === prompt.current_version_id && (
                          <span className="current-tag">
                            <Check size={11} />
                            当前
                          </span>
                        )}
                        <ChevronRight size={14} />
                      </div>
                      <span className="version-reason">
                        {item.change_reason || "初始版本"}
                      </span>
                      <span className="muted">{dateTime(item.created_at)}</span>
                    </button>
                  ))}
              </div>
            </Panel>
            <div className="stack">
              <Panel
                title={`v${version?.number ?? "—"}`}
                action={
                  <div className="panel-actions">
                    {current && version?.id !== current.id && (
                      <button
                        className="button small"
                        onClick={() => setDiff(true)}
                      >
                        <GitCompareArrows size={14} />
                        对比
                      </button>
                    )}
                    {version?.id !== prompt.current_version_id && (
                      <button
                        className="button small"
                        onClick={() => {
                          setActivationReason("");
                          setActivation(true);
                        }}
                        disabled={dirty || prompt.group_access === "historical"}
                      >
                        {rollback ? (
                          <RotateCcw size={14} />
                        ) : (
                          <CheckCircle2 size={14} />
                        )}
                        {rollback ? "回滚" : "激活"}
                      </button>
                    )}
                  </div>
                }
              >
                <textarea
                  readOnly={prompt.group_access === "historical"}
                  aria-label="提示词内容"
                  className="code-editor prompt-editor"
                  value={content}
                  onChange={(event) => setContent(event.target.value)}
                  spellCheck={false}
                />
                <div className="editor-footer">
                  <span className="mono muted">
                    {Array.from(content).length} 字符{dirty ? " · 未保存" : ""}
                  </span>
                  <span className="mono muted">{shortId(version?.id)}</span>
                </div>
              </Panel>
              {version?.static_features && <Panel title="版本量化">
                <div className="panel-body"><dl className="detail-list">
                  <div><dt>字符数</dt><dd>{number(version.static_features.characters)}</dd></div>
                  <div><dt>字节数</dt><dd>{number(version.static_features.bytes)}</dd></div>
                  <div><dt>变量</dt><dd>{version.variables?.join("、") || number(version.static_features.variable_count)}</dd></div>
                  <div><dt>示例数</dt><dd>{number(version.static_features.example_count)}</dd></div>
                </dl>
                {!!version.blocks?.length && <details><summary>提示词块 · {version.blocks.length}</summary>{version.blocks.map((block) => <div className="artifact-block" key={block.id}><h3>{block.id} · {block.editable ? "可修改" : "已锁定"}</h3><pre>{block.content}</pre></div>)}</details>}
                {Boolean(version.patch) && <details><summary>修改依据</summary><pre className="json-view">{stringify(version.patch)}</pre></details>}
                {!!version.examples?.length && <details><summary>冻结示例</summary><pre className="json-view">{stringify(version.examples)}</pre></details>}
                </div>
              </Panel>}
              <Panel>
                <div className="panel-body">
                  <Field label="修改原因">
                    <input
                      value={reason}
                      onChange={(event) => setReason(event.target.value)}
                    />
                  </Field>
                </div>
              </Panel>
            </div>
          </div>
        </>
      )}
      {activation && prompt && version && (
        <Modal
          title={rollback ? "回滚版本" : "激活版本"}
          onClose={() => setActivation(false)}
        >
          <form onSubmit={(event) => void activate(event)}>
            <div className="modal-body">
              <div className="version-transition">
                <span>v{current?.number ?? "—"}</span>
                <ChevronRight size={18} />
                <strong>v{version.number}</strong>
              </div>
              <Field label="原因">
                <input
                  required
                  value={activationReason}
                  onChange={(event) => setActivationReason(event.target.value)}
                  autoFocus
                />
              </Field>
            </div>
            <div className="modal-footer">
              <span />
              <div>
                <button
                  className="button"
                  type="button"
                  onClick={() => setActivation(false)}
                >
                  取消
                </button>
                <button className="button primary" disabled={busy}>
                  {busy ? "提交中" : rollback ? "回滚" : "激活"}
                </button>
              </div>
            </div>
          </form>
        </Modal>
      )}
      {diff && version && current && (
        <Modal
          title={`v${current.number} → v${version.number}`}
          onClose={() => setDiff(false)}
          wide
        >
          <div className="diff-grid">
            <div>
              <h3>v{current.number} · 当前</h3>
              <pre>
                {current.content.split("\n").map((line, index) => (
                  <div
                    key={index}
                    className={
                      version.content.split("\n")[index] === line
                        ? ""
                        : "diff-removed"
                    }
                  >
                    {line || " "}
                  </div>
                ))}
              </pre>
            </div>
            <div>
              <h3>v{version.number}</h3>
              <pre>
                {version.content.split("\n").map((line, index) => (
                  <div
                    key={index}
                    className={
                      current.content.split("\n")[index] === line
                        ? ""
                        : "diff-added"
                    }
                  >
                    {line || " "}
                  </div>
                ))}
              </pre>
            </div>
          </div>
        </Modal>
      )}
    </>
  );
}
