import { useUnsavedDraft } from "../api/useUnsavedDraft";
import { useEffect, useRef, useState } from "react";
import { ExternalLink, Plus, RefreshCw, Search, Boxes, ChevronRight, KeyRound, SlidersHorizontal } from "lucide-react";
import { api, dateTime, message, post, projectPath, shortId, stringify } from "../api/client";
import type {
  Connector,
  ConnectorCapabilities,
  OpenAiModel,
  OpenAiOAuthLogin,
  OpenAiOAuthState,
} from "../api/types";
import "./models.css";
import { useResource } from "../api/useResource";
import {
  ErrorNotice,
  Field,
  Loading,
  Modal,
  PageHeader,
  Panel,
  StatusBadge,
} from "../components/ui";

const providerNames = { deepseek: "DeepSeek", qwen: "通义千问 Qwen", custom: "其他兼容服务" };

const connectorTypeNames = {
  replay: "离线回放",
  private_http: "自定义 HTTP Agent",
  chat_completions: "模型 API",
  openai_oauth: "OpenAI OAuth",
};

export function ConnectorsPage() {
  const connectors = useResource<Connector[]>(`${projectPath}/connectors`, []);
  const oauth = useResource<OpenAiOAuthState | null>("/openai/oauth", null);
  const [authorization, setAuthorization] = useState<OpenAiOAuthLogin | null>(null);
  const [authBusy, setAuthBusy] = useState(false);
  const [authError, setAuthError] = useState("");
  const [search, setSearch] = useState("");
  const [toggleBusy, setToggleBusy] = useState<string | null>(null);
  const [listError, setListError] = useState("");
  const [open, setOpen] = useState(false);
  const [editing, setEditing] = useState<Connector | null>(null);
  const [selectedConnector, setSelectedConnector] = useState<Connector | null>(null);
  const capabilities = useResource<ConnectorCapabilities | null>(selectedConnector ? `/connectors/${selectedConnector.id}/capabilities` : null, null);
  const observedAuthorization =
    !authorization || oauth.data?.login?.id === authorization.login_id;
  const loginStatus = observedAuthorization
    ? oauth.data?.login?.status
    : authorization?.status;
  const loginPending = Boolean(
    loginStatus && ["pending", "verifying"].includes(loginStatus),
  );
  const terminalLogin = Boolean(
    loginStatus &&
      ["cancelled", "expired", "failed", "error", "completed"].includes(loginStatus),
  );
  const pending =
    !terminalLogin &&
    (!observedAuthorization || oauth.data?.status !== "error") &&
    (loginPending || oauth.data?.status === "pending" || authorization !== null);
  useEffect(() => {
    if (!pending) return;
    let cancelled = false;
    let timer: number;
    async function poll() {
      await oauth.refresh();
      if (!cancelled) timer = window.setTimeout(() => void poll(), 1500);
    }
    timer = window.setTimeout(() => void poll(), 1500);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [pending, oauth.refresh]);
  useEffect(() => {
    if (
      observedAuthorization &&
      ((oauth.data?.status === "connected" && !loginPending) ||
        oauth.data?.status === "error" ||
        terminalLogin)
    ) {
      setAuthorization(null);
    }
  }, [oauth.data, observedAuthorization, loginPending, terminalLogin]);
  async function authAction(action: "login" | "cancel" | "logout") {
    setAuthError("");
    setAuthBusy(true);
    try {
      if (action === "login") {
        const login = await post<OpenAiOAuthLogin>("/openai/oauth/login");
        const url = new URL(login.auth_url);
        if (
          url.origin !== "https://auth.openai.com" ||
          url.username ||
          url.password
        )
          throw new Error("OpenAI 授权地址无效");
        setAuthorization(login);
      } else if (action === "cancel") {
        const id = oauth.data?.login?.id ?? authorization?.login_id;
        if (id)
          await post(`/openai/oauth/login/${encodeURIComponent(id)}/cancel`);
        setAuthorization(null);
      } else {
        const result = await post<{ revocation_confirmed?: boolean }>(
          "/openai/oauth/logout",
        );
        setAuthorization(null);
        if (result.revocation_confirmed === false)
          setAuthError("已退出本机账户；远端授权撤销未确认");
      }
      await oauth.refresh();
    } catch (cause) {
      setAuthError(message(cause));
    } finally {
      setAuthBusy(false);
    }
  }
  const managedModels = connectors.data.filter(item => item.type !== "replay");
  const visibleModels = connectors.data.filter(item => item.type !== "replay" && [item.name, item.model, item.endpoint].some(value => value?.toLowerCase().includes(search.toLowerCase())));
  async function toggleModel(item: Connector) {
    if (toggleBusy) return;
    setToggleBusy(item.id); setListError("");
    try {
      await post("/connectors/" + item.id, { expected_version_id: item.version_id, enabled: item.enabled === false });
      await connectors.refresh();
    } catch (cause) { setListError(message(cause)); await connectors.refresh(); }
    finally { setToggleBusy(null); }
  }
  return (
    <div className="model-management">
      <PageHeader title="模型管理">
        <button className="button primary" disabled={authBusy || pending} onClick={() => { setEditing(null); setOpen(true); }}>
          <Plus size={16} />
          添加模型
        </button>
      </PageHeader>
      <ErrorNotice>{listError || connectors.error}</ErrorNotice>
      <section className="model-list-panel" aria-label="模型列表">
        <div className="model-toolbar">
          <div className="model-list-search"><Search size={16} /><input aria-label="搜索模型" placeholder="搜索模型或连接" value={search} onChange={event => setSearch(event.target.value)} /></div>
          <span className="model-count">{managedModels.filter(item => item.enabled !== false).length} / {managedModels.length} 已启用</span>
          <button className="button icon-only" aria-label="刷新模型列表" disabled={connectors.loading} onClick={() => void connectors.refresh()}><RefreshCw size={16} /></button>
        </div>
        {visibleModels.length > 0 && <div className="model-table-heading" aria-hidden="true"><span>模型</span><span>连接</span><span>超时</span><span>启用</span><span /></div>}
        {connectors.loading ? <Loading /> : visibleModels.map(item =>
          <div className="model-table-row" key={item.id}>
            <button className="model-list-name" onClick={() => setSelectedConnector(item)}><span className="model-symbol"><Boxes size={18} /></span><span>{item.name}</span></button>
            <span className="model-source" title={item.endpoint || item.account_id}>{item.type === "openai_oauth" ? "OpenAI · " + shortId(item.account_id) : item.endpoint}</span>
            <span className="model-timeout">{(item.timeout_ms ?? 3600000) / 60000} 分钟</span>
            <button type="button" className="model-switch" role="switch" aria-label={item.name + " 启用"} aria-checked={item.enabled !== false} disabled={toggleBusy !== null} onClick={() => void toggleModel(item)}><span /></button>
            <button className="model-edit" aria-label={"修改 " + item.name} onClick={() => { setEditing(item); setOpen(true); }}><SlidersHorizontal size={16} /></button>
          </div>)}
        {!connectors.loading && visibleModels.length === 0 && <div className="model-empty"><span className="model-empty-icon"><Boxes size={24} strokeWidth={1.5} /></span><span>{search ? "无匹配模型" : "暂无模型"}</span></div>}
      </section>
      <details className="model-connections"><summary><KeyRound size={17} /><span>账户与 API 密钥</span><ChevronRight className="model-disclosure" size={17} /></summary><div className="model-connection-content">
      <Panel
        title="OpenAI OAuth"
        action={
          <div className="panel-actions">
            <button
              className="button icon-only"
              aria-label="刷新 OpenAI 账户"
              disabled={authBusy}
              onClick={() => void oauth.refresh()}
            >
              <RefreshCw size={15} />
            </button>
            {pending ? (
              <>
                {!authorization && (
                  <button
                    className="button primary"
                    disabled={authBusy}
                    onClick={() => void authAction("login")}
                  >
                    重新登录
                  </button>
                )}
                <button
                  className="button"
                  disabled={authBusy}
                  onClick={() => void authAction("cancel")}
                >
                  取消登录
                </button>
              </>
            ) : oauth.data?.status === "connected" ? (
              <>
              <button className="button" disabled={authBusy} onClick={() => void authAction("login")}>
                重新登录
              </button>
              <button
                className="button"
                disabled={authBusy}
                onClick={() => void authAction("logout")}
              >
                退出账户
              </button>
              </>
            ) : (
              <button
                className="button primary"
                disabled={authBusy || oauth.loading}
                onClick={() => void authAction("login")}
              >
                登录 ChatGPT
              </button>
            )}
          </div>
        }
      >
        <div className="panel-body">
          <ErrorNotice>
            {authError || oauth.error || oauth.data?.login?.error || oauth.data?.error}
          </ErrorNotice>
          {oauth.loading ? (
            <Loading />
          ) : (
            <dl className="detail-list">
              <div>
                <dt>状态</dt>
                <dd>
                  <StatusBadge
                    status={
                      pending
                        ? "awaiting_authorization"
                        : oauth.data?.status !== "connected" &&
                            (loginStatus === "expired" || loginStatus === "cancelled")
                          ? loginStatus
                          : oauth.data?.status ?? "unavailable"
                    }
                  />
                </dd>
              </div>
              {oauth.data?.account && (
                <>
                  <div>
                    <dt>账户</dt>
                    <dd>{oauth.data.account.email || shortId(oauth.data.account.id)}</dd>
                  </div>
                  <div>
                    <dt>账户 ID</dt>
                    <dd className="mono">{shortId(oauth.data.account.id)}</dd>
                  </div>
                </>
              )}
              {pending && oauth.data?.login?.expires_at && (
                <div>
                  <dt>授权截止时间</dt>
                  <dd>{dateTime(oauth.data.login.expires_at)}</dd>
                </div>
              )}
              {authorization && pending && (
                <div>
                  <dt>授权</dt>
                  <dd>
                    <a
                      className="button small"
                      href={authorization.auth_url}
                      target="_blank"
                      rel="noopener noreferrer"
                    >
                      继续登录 <ExternalLink size={13} />
                    </a>
                  </dd>
                </div>
              )}
            </dl>
          )}
        </div>
      </Panel>

        <Panel title="API 密钥">
          <div className="panel-body">{connectors.data.filter((item, index, all) => (item.type === "chat_completions" || item.type === "private_http") && all.findIndex(other => other.type === item.type && (item.credential_group_id ? other.credential_group_id === item.credential_group_id : item.secret_ref ? other.secret_ref === item.secret_ref : other.id === item.id)) === index).map(item =>
            <div className="model-list-row" key={item.id}><div className="model-connection-name">{item.endpoint}<span>{item.secret_ref ? "已保存" : item.secret_env ? "环境变量" : "未配置"}</span></div><button className="button small" onClick={() => { setEditing(item); setOpen(true); }}>修改</button></div>)}</div>
        </Panel>
      </div></details>
      {selectedConnector && <Modal title={`${selectedConnector.name} · 能力`} onClose={() => setSelectedConnector(null)}>
        <div className="modal-body">
          <button className="button" onClick={() => { setEditing(selectedConnector); setSelectedConnector(null); setOpen(true); }}>修改配置</button>
          <ErrorNotice>{capabilities.error}</ErrorNotice>
          {capabilities.loading ? <Loading /> : capabilities.data && <>
            <dl className="detail-list">
              <div><dt>来源</dt><dd>{capabilities.data.source === "adapter_contract" ? "适配器声明" : capabilities.data.source}</dd></div>
              <div><dt>验证时间</dt><dd>{dateTime(capabilities.data.checked_at)}</dd></div>
              <div><dt>协议</dt><dd>{capabilities.data.protocol}</dd></div>
              <div><dt>声明并发上限</dt><dd>{capabilities.data.limits.max_concurrency ?? "—"}</dd></div>
              <div><dt>可设参数</dt><dd>{capabilities.data.supported_parameters.join("、") || "无"}</dd></div>
            </dl>
            <pre className="json-view">{stringify(capabilities.data.capabilities)}</pre>
          </>}
        </div>
      </Modal>}
      {open && (
        <ConnectorModal
          key={`${editing?.id ?? "new"}:${oauth.data?.account?.id ?? "none"}:${oauth.data?.login?.id ?? "none"}:${pending}`}
          initial={editing}
          account={!pending && oauth.data?.status === "connected" ? oauth.data.account : null}
          onClose={() => setOpen(false)}
          onCreated={async () => {
            setOpen(false);
            await connectors.refresh();
          }}
        />
      )}
    </div>
  );
}

function ConnectorModal({
  initial,
  account,
  onClose,
  onCreated,
}: {
  initial?: Connector | null;
  account: OpenAiOAuthState["account"];
  onClose: () => void;
  onCreated: () => Promise<void>;
}) {
  const [type, setType] = useState<"private_http" | "openai_oauth" | "chat_completions">(
    initial && initial.type !== "replay" ? initial.type : account ? "openai_oauth" : "chat_completions",
  );
  const [modelsRefreshing, setModelsRefreshing] = useState(false);
  const [model, setModel] = useState(initial?.model ?? "");
  const models = useResource<OpenAiModel[]>(
    type === "openai_oauth" && account
      ? `/openai/models?account_id=${encodeURIComponent(account.id)}`
      : null,
    [],
  );
  const [provider, setProvider] = useState<"deepseek" | "qwen" | "custom">(initial?.provider ?? "deepseek");
  const [endpoint, setEndpoint] = useState(initial?.endpoint ?? "https://api.deepseek.com/chat/completions");
  const [responsePath, setResponsePath] = useState(initial?.response_path ?? "output");
  const [apiKey, setApiKey] = useState("");
  const [timeout, setTimeoutValue] = useState(initial?.timeout_ms ?? 3600000);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const initialForm = useRef(JSON.stringify([type,model,provider,endpoint,responsePath,apiKey,timeout]));
  const dirty = JSON.stringify([type,model,provider,endpoint,responsePath,apiKey,timeout]) !== initialForm.current;
  useUnsavedDraft(dirty);
  function closeEditor() { if (!busy && (!dirty || window.confirm("放弃未保存的模型配置？"))) onClose(); }
  const catalogRequest = useRef<AbortController | null>(null);
  const catalogKey = JSON.stringify([type, provider, endpoint, apiKey]);
  const [catalog, setCatalog] = useState<{ key: string; loading: boolean; items: OpenAiModel[]; error: string; loaded: boolean } | null>(null);
  const currentCatalog = catalog?.key === catalogKey ? catalog : null;
  useEffect(() => {
    setCatalog(null);
    return () => {
      catalogRequest.current?.abort();
      catalogRequest.current = null;
    };
  }, [catalogKey]);
  async function fetchModels() {
    catalogRequest.current?.abort();
    const controller = new AbortController();
    catalogRequest.current = controller;
    setCatalog({ key: catalogKey, loading: true, items: [], error: "", loaded: false });
    try {
      const items = await api<OpenAiModel[]>("/connectors/models", {
        method: "POST",
        signal: controller.signal,
        body: JSON.stringify({ endpoint, ...(initial ? { connector_id: initial.id } : {}), ...(apiKey ? { api_key: apiKey } : {}) }),
      });
      if (!controller.signal.aborted) setCatalog({ key: catalogKey, loading: false, items, error: "", loaded: true });
    } catch (cause) {
      if (!controller.signal.aborted) setCatalog({ key: catalogKey, loading: false, items: [], error: message(cause), loaded: false });
    }
  }

  async function submit(event: React.FormEvent) {
    event.preventDefault();
    if (busy || currentCatalog?.loading || (type === "openai_oauth" && (!account || (models.loading || modelsRefreshing) || models.error))) return;
    setBusy(true);
    setError("");
    try {
      const items = type === "openai_oauth" ? models.data : currentCatalog?.items ?? [];
      if (!initial && type !== "private_http" && items.length) {
        await post<Connector[]>(projectPath + "/connectors", {
          type, models: items.map(item => item.id), timeout_ms: timeout,
          ...(type === "openai_oauth" ? { account_id: account?.id } :
            { provider, endpoint, ...(apiKey ? { api_key: apiKey } : {}) }),
        });
        await onCreated();
        return;
      }
      let created: Connector;
      if (type === "openai_oauth") {
        if (!account) throw new Error("OpenAI 账户未连接");
        if (
          (models.loading || modelsRefreshing) ||
          models.error ||
          !models.data.some((item) => item.id === model)
        )
          throw new Error("请选择可用模型");
        created = await post<Connector>(initial ? `/connectors/${initial.id}` : `${projectPath}/connectors`, {
          ...(initial ? { expected_version_id: initial.version_id } : {}),
          name: model.trim(),
          type,
          account_id: account.id,
          model,
          timeout_ms: timeout,
        });
      } else {
        const url = new URL(endpoint);
        if (!["http:", "https:"].includes(url.protocol))
          throw new Error("端点必须使用 HTTP 或 HTTPS");
        created = await post<Connector>(initial ? `/connectors/${initial.id}` : `${projectPath}/connectors`, {
          ...(initial ? { expected_version_id: initial.version_id } : {}),
          name: type === "chat_completions" ? model.trim() : url.host,
          type,
          endpoint,
          ...(type === "chat_completions" ? { provider, model: model.trim() } : { response_path: responsePath }),
          ...(apiKey ? { api_key: apiKey } : {}),
          timeout_ms: timeout,
        });
      }
      if (!created.id || created.model !== (type === "private_http" ? undefined : model.trim())) throw new Error("服务未返回有效的模型配置，请刷新列表核对");
      await onCreated();
    } catch (cause) {
      setError(message(cause));
    } finally {
      setBusy(false);
    }
  }
  return (
    <Modal title={initial ? "修改模型配置" : "添加模型"} onClose={closeEditor}>
      <form onSubmit={(event) => void submit(event)}>
        <fieldset className="modal-body connector-fields" disabled={busy}>
          <ErrorNotice>{error}</ErrorNotice>
          <Field label="类型">
            <select
              value={type}
              disabled={Boolean(initial)}
              onChange={(event) => {
                const value = event.target.value as typeof type;
                setType(value);
                setTimeoutValue(3600000);
                setModel("");
                setEndpoint(value === "chat_completions" ? "https://api.deepseek.com/chat/completions" : "");
                setProvider("deepseek");
                setApiKey("");
                setError("");
              }}
            >
              <option value="chat_completions">模型 API</option>
              <option value="private_http">自定义 HTTP Agent</option>
              <option value="openai_oauth">OpenAI OAuth</option>
            </select>
          </Field>
          {type === "chat_completions" && <Field label="服务商">
            <select value={provider} onChange={(event) => {
              const value = event.target.value as typeof provider;
              setProvider(value);
              setModel("");
              setEndpoint(value === "deepseek" ? "https://api.deepseek.com/chat/completions" : value === "qwen" ? "https://dashscope.aliyuncs.com/compatible-mode/v1/chat/completions" : "");
              setApiKey("");
            }}>
              {Object.entries(providerNames).map(([value, label]) => <option key={value} value={value}>{label}</option>)}
            </select>
          </Field>}
          {type === "openai_oauth" ? (
            <>
              <Field label="账户">
                <input
                  readOnly
                  value={account ? account.email || shortId(account.id) : "未连接"}
                />
              </Field>
              <ErrorNotice>
                {models.error || (!account ? "OpenAI 账户未连接" : "")}
              </ErrorNotice>
              <div className="field">
                <div className="field-line">
                  <label htmlFor="openai-model">模型</label>
                  <button
                    type="button"
                    className="button small"
                    disabled={!account || (models.loading || modelsRefreshing)}
                    onClick={async () => { setModelsRefreshing(true); try { await models.refresh(); } finally { setModelsRefreshing(false); } }}
                  >
                    <RefreshCw size={13} />
                    刷新模型
                  </button>
                </div>
                {!initial ? <ul className="model-catalog" aria-label="已获取的模型">
                  {!(models.loading || modelsRefreshing) && !models.error && models.data.map(item => <li key={item.id}>{item.display_name || item.id}</li>)}
                </ul> : <select
                  id="openai-model"
                  required={Boolean(initial)}
                  value={model}
                  disabled={!account || (models.loading || modelsRefreshing) || Boolean(models.error)}
                  onChange={(event) => setModel(event.target.value)}
                >
                  <option value="">{(models.loading || modelsRefreshing) ? "加载中" : "选择模型"}</option>
                  {models.data.map((item) => (
                    <option key={item.id} value={item.id}>
                      {item.display_name || item.id}
                    </option>
                  ))}
                </select>}
              </div>
            </>
          ) : (
            <>
              <Field label={type === "chat_completions" ? "API 地址（含 /chat/completions）" : "HTTP 端点"}>
                <input
                  required
                  type="url"
                  value={endpoint}
                  onChange={(event) => setEndpoint(event.target.value)}
                />
              </Field>
              {type === "private_http" && <Field label="响应路径">
                <input
                  required
                  value={responsePath}
                  onChange={(event) => setResponsePath(event.target.value)}
                />
              </Field>}
              <Field label={initial?.secret_ref || initial?.secret_env ? "API 密钥（留空保留）" : "API 密钥"}>
                <input
                  value={apiKey}
                  onChange={(event) => setApiKey(event.target.value)}
                  type="password"
                  autoComplete="new-password"
                  spellCheck={false}
                />
              </Field>
              {type === "chat_completions" && <div className="field">
                <div className="field-line">
                  <label htmlFor="api-model-id">模型 ID</label>
                  <button type="button" className="button small" disabled={!endpoint.trim() || currentCatalog?.loading} onClick={() => void fetchModels()}>
                    <RefreshCw size={13} />{currentCatalog?.loading ? "获取中" : "获取模型列表"}
                  </button>
                </div>
                {(initial || !currentCatalog?.items.length) && <input id="api-model-id" required value={model} maxLength={200} onChange={(event) => setModel(event.target.value)} />}
                {!initial && Boolean(currentCatalog?.items.length) && <ul className="model-catalog" aria-label="已获取的模型">{currentCatalog?.items.map(item => <li key={item.id}>{item.id}</li>)}</ul>}
                {initial && Boolean(currentCatalog?.items.length) && <select aria-label="已获取的模型" value={currentCatalog?.items.some((item) => item.id === model) ? model : ""} onChange={(event) => { if (event.target.value) setModel(event.target.value); }}>
                  <option value="">选择模型（{currentCatalog?.items.length}）</option>
                  {currentCatalog?.items.map((item) => <option key={item.id} value={item.id}>{item.id}</option>)}
                </select>}
                {currentCatalog?.loaded && currentCatalog.items.length === 0 && <span role="status">未返回模型</span>}
                <ErrorNotice>{currentCatalog?.error}</ErrorNotice>
              </div>}
            </>
          )}
          <Field label="超时（分钟）">
            <input
              required
              type="number"
              min={1 / 600}
              max="60"
              step="any"
              value={timeout / 60000}
              onChange={(event) => setTimeoutValue(Math.round(Number(event.target.value) * 60000))}
            />
          </Field>
        </fieldset>
        <div className="modal-footer">
          <span className="type-tag">{connectorTypeNames[type]}</span>
          <div>
            <button className="button" type="button" disabled={busy} onClick={closeEditor}>
              取消
            </button>
            <button
              className="button primary"
              disabled={
                busy || currentCatalog?.loading ||
                (type === "openai_oauth" &&
                  (!account || (models.loading || modelsRefreshing) || Boolean(models.error) || (initial ? !model : !models.data.length)))
              }
            >
              {busy ? "保存中" : initial ? "保存" : "添加到模型列表"}
            </button>
          </div>
        </div>
      </form>
    </Modal>
  );
}
