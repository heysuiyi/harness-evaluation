import { useEffect, useRef, useState } from "react";
import { ExternalLink, Network, Plus, Radio, RefreshCw } from "lucide-react";
import { api, dateTime, message, post, projectPath, shortId, stringify } from "../api/client";
import type {
  Connector,
  ConnectorCapabilities,
  OpenAiModel,
  OpenAiOAuthLogin,
  OpenAiOAuthState,
} from "../api/types";
import { useResource } from "../api/useResource";
import {
  Empty,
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

export function ConnectorsPage({ onChanged }: { onChanged?: () => Promise<void> }) {
  const connectors = useResource<Connector[]>(`${projectPath}/connectors`, []);
  const oauth = useResource<OpenAiOAuthState | null>("/openai/oauth", null);
  const [authorization, setAuthorization] = useState<OpenAiOAuthLogin | null>(null);
  const [authBusy, setAuthBusy] = useState(false);
  const [authError, setAuthError] = useState("");
  const [open, setOpen] = useState(false);
  const [editing, setEditing] = useState<Connector | null>(null);
  const [pool, setPool] = useState("target");
  const [selectedConnector, setSelectedConnector] = useState<Connector | null>(null);
  const capabilities = useResource<ConnectorCapabilities | null>(selectedConnector ? `/connectors/${selectedConnector.id}/capabilities` : null, null);
  const poolConnectors = connectors.data.filter((item) => pool === "all" || item.type !== "replay" && (item.pools ?? ["target", "optimizer"]).includes(pool as "target" | "optimizer"));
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
  return (
    <>
      <PageHeader title="模型">
        <button className="button primary" onClick={() => { setEditing(null); setOpen(true); }}>
          <Plus size={16} />
          新建模型配置
        </button>
      </PageHeader>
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
              <button
                className="button"
                disabled={authBusy}
                onClick={() => void authAction("logout")}
              >
                退出账户
              </button>
            ) : (
              <button
                className="button primary"
                disabled={authBusy || oauth.loading}
                onClick={() => void authAction("login")}
              >
                Continue with ChatGPT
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
      <ErrorNotice>{connectors.error}</ErrorNotice>
      <Panel action={<div className="model-pool-tabs" role="group" aria-label="模型池">
        {[["target", "目标模型"], ["optimizer", "优化模型"], ["all", "全部连接器"]].map(([value, label]) => <button type="button" key={value} className={`button small ${pool === value ? "selected" : ""}`} onClick={() => setPool(value)} aria-pressed={pool === value}>{label}</button>)}
      </div>} title="模型配置">
        {connectors.loading ? (
          <Loading />
        ) : poolConnectors.length === 0 ? (
          <Empty>暂无模型配置</Empty>
        ) : (
          <div className="connector-grid">
            {poolConnectors.map((item) => (
              <article className="connector-card" key={item.id}>
                <div className="connector-top">
                  <span
                    className={`connector-icon ${item.type === "replay" ? "replay" : ""}`}
                  >
                    {item.type === "replay" ? (
                      <Radio size={21} />
                    ) : (
                      <Network size={21} />
                    )}
                  </span>
                  <span className="type-tag">
                    {item.type === "chat_completions" ? providerNames[item.provider ?? "custom"] : connectorTypeNames[item.type]}
                  </span>
                </div>
                <h2>{item.name}</h2>
                <code className="connector-id">{shortId(item.id)}</code>
                <dl>
                  <div><dt>模型池</dt><dd>{item.type === "replay" ? "—" : (item.pools ?? ["target", "optimizer"]).map((value) => value === "target" ? "目标" : "优化").join("、")}</dd></div>
                  {item.type === "openai_oauth" ? (
                    <>
                      <div>
                        <dt>账户 ID</dt>
                        <dd className="mono">{shortId(item.account_id)}</dd>
                      </div>
                      <div>
                        <dt>模型</dt>
                        <dd className="mono">{item.model || "—"}</dd>
                      </div>
                    </>
                  ) : (
                    <>
                      <div>
                        <dt>端点</dt>
                        <dd>{item.endpoint ?? "本地"}</dd>
                      </div>
                      <div>
                        <dt>{item.type === "chat_completions" ? "模型 ID" : "响应路径"}</dt>
                        <dd className="mono">
                          {item.type === "chat_completions" ? item.model : item.response_path ??
                            (item.type === "replay" ? "—" : "output")}
                        </dd>
                      </div>
                    </>
                  )}
                  <div>
                    <dt>超时</dt>
                    <dd className="mono">
                      {item.timeout_ms ? `${item.timeout_ms} ms` : "—"}
                    </dd>
                  </div>
                  {(item.type === "private_http" || item.type === "chat_completions") && (
                    <div>
                      <dt>API 密钥</dt>
                      <dd className="mono">{item.secret_ref ? "已保存" : item.secret_env ? "环境变量" : "未配置"}</dd>
                    </div>
                  )}
                </dl>
                <div className="connector-actions"><button className="button small" onClick={() => setSelectedConnector(item)}>查看能力</button>{item.type !== "replay" && <button className="button small" onClick={() => { setEditing(item); setOpen(true); }}>修改</button>}</div>
              </article>
            ))}
          </div>
        )}
      </Panel>
      {selectedConnector && <Modal title={`${selectedConnector.name} · 能力`} onClose={() => setSelectedConnector(null)}>
        <div className="modal-body">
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
          initial={editing}
          account={oauth.data?.status === "connected" ? oauth.data.account : null}
          onClose={() => setOpen(false)}
          onCreated={async (created) => {
            setPool((created.pools ?? ["target", "optimizer"]).includes(pool as "target" | "optimizer") ? pool : created.pools?.[0] ?? "all");
            setOpen(false);
            await connectors.refresh();
            await onChanged?.();
          }}
        />
      )}
    </>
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
  onCreated: (created: Connector) => Promise<void>;
}) {
  const [type, setType] = useState<"private_http" | "openai_oauth" | "chat_completions">(
    initial && initial.type !== "replay" ? initial.type : account ? "openai_oauth" : "chat_completions",
  );
  const [model, setModel] = useState(initial?.model ?? "");
  const [pools, setPools] = useState<("target" | "optimizer")[]>(initial?.pools ?? ["target", "optimizer"]);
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
  const [timeout, setTimeoutValue] = useState(initial?.timeout_ms ?? 120000);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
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
    setBusy(true);
    setError("");
    try {
      if (!pools.length) throw new Error("至少选择一个模型池");
      let created: Connector;
      if (type === "openai_oauth") {
        if (!account) throw new Error("OpenAI 账户未连接");
        if (
          models.loading ||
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
          pools,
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
          pools,
          endpoint,
          ...(type === "chat_completions" ? { provider, model: model.trim() } : { response_path: responsePath }),
          ...(apiKey ? { api_key: apiKey } : {}),
          timeout_ms: timeout,
        });
      }
      if (!created.id || created.model !== (type === "private_http" ? undefined : model.trim())) throw new Error("服务未返回有效的模型配置，请刷新列表核对");
      await onCreated(created);
    } catch (cause) {
      setError(message(cause));
    } finally {
      setBusy(false);
    }
  }
  return (
    <Modal title={initial ? "修改模型配置" : "新建模型配置"} onClose={onClose}>
      <form onSubmit={(event) => void submit(event)}>
        <div className="modal-body">
          <ErrorNotice>{error}</ErrorNotice>
          <Field label="类型">
            <select
              value={type}
              disabled={Boolean(initial)}
              onChange={(event) => {
                const value = event.target.value as typeof type;
                setType(value);
                setTimeoutValue(value === "private_http" ? 30000 : 120000);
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
          <div className="strategy-options" role="group" aria-label="模型池">
            {(["target", "optimizer"] as const).map((value) => <label key={value} className="checkbox-field">
              <input type="checkbox" checked={pools.includes(value)} onChange={(event) => setPools(event.target.checked ? [...pools, value] : pools.filter((item) => item !== value))} />
              {value === "target" ? "目标模型" : "优化模型"}
            </label>)}
          </div>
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
                    disabled={!account || models.loading}
                    onClick={() => void models.refresh()}
                  >
                    <RefreshCw size={13} />
                    刷新模型
                  </button>
                </div>
                <select
                  id="openai-model"
                  required
                  value={model}
                  disabled={!account || models.loading || Boolean(models.error)}
                  onChange={(event) => setModel(event.target.value)}
                >
                  <option value="">{models.loading ? "加载中" : "选择模型"}</option>
                  {models.data.map((item) => (
                    <option key={item.id} value={item.id}>
                      {item.display_name || item.id}
                    </option>
                  ))}
                </select>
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
                <input id="api-model-id" required value={model} maxLength={200} onChange={(event) => setModel(event.target.value)} />
                {Boolean(currentCatalog?.items.length) && <select aria-label="已获取的模型" value={currentCatalog?.items.some((item) => item.id === model) ? model : ""} onChange={(event) => { if (event.target.value) setModel(event.target.value); }}>
                  <option value="">选择模型（{currentCatalog?.items.length}）</option>
                  {currentCatalog?.items.map((item) => <option key={item.id} value={item.id}>{item.id}</option>)}
                </select>}
                {currentCatalog?.loaded && currentCatalog.items.length === 0 && <span role="status">未返回模型</span>}
                <ErrorNotice>{currentCatalog?.error}</ErrorNotice>
              </div>}
            </>
          )}
          <Field label="超时（ms）">
            <input
              required
              type="number"
              min="100"
              max="120000"
              value={timeout}
              onChange={(event) => setTimeoutValue(Number(event.target.value))}
            />
          </Field>
        </div>
        <div className="modal-footer">
          <span className="type-tag">{connectorTypeNames[type]}</span>
          <div>
            <button className="button" type="button" onClick={onClose}>
              取消
            </button>
            <button
              className="button primary"
              disabled={
                busy || !pools.length ||
                (type === "openai_oauth" &&
                  (!account || models.loading || Boolean(models.error) || !model))
              }
            >
              {busy ? "保存中" : initial ? "保存" : "创建"}
            </button>
          </div>
        </div>
      </form>
    </Modal>
  );
}
