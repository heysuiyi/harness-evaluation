import { useEffect, useState } from "react";
import { ExternalLink, Network, Plus, Radio, RefreshCw } from "lucide-react";
import { dateTime, message, post, projectPath, shortId, stringify } from "../api/client";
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

const connectorTypeNames = {
  replay: "离线回放",
  private_http: "私有 HTTP",
  openai_oauth: "OpenAI OAuth",
};

export function ConnectorsPage({ onChanged }: { onChanged?: () => Promise<void> }) {
  const connectors = useResource<Connector[]>(`${projectPath}/connectors`, []);
  const oauth = useResource<OpenAiOAuthState | null>("/openai/oauth", null);
  const [authorization, setAuthorization] = useState<OpenAiOAuthLogin | null>(null);
  const [authBusy, setAuthBusy] = useState(false);
  const [authError, setAuthError] = useState("");
  const [open, setOpen] = useState(false);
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
        <button className="button primary" onClick={() => setOpen(true)}>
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
                    {connectorTypeNames[item.type]}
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
                        <dt>响应路径</dt>
                        <dd className="mono">
                          {item.response_path ??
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
                  {item.type === "private_http" && (
                    <div>
                      <dt>凭据环境变量</dt>
                      <dd className="mono">{item.secret_env || "—"}</dd>
                    </div>
                  )}
                </dl>
                <button className="button small" onClick={() => setSelectedConnector(item)}>查看能力</button>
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
        <CreateConnectorModal
          account={oauth.data?.status === "connected" ? oauth.data.account : null}
          onClose={() => setOpen(false)}
          onCreated={async () => {
            setOpen(false);
            await connectors.refresh();
            await onChanged?.();
          }}
        />
      )}
    </>
  );
}

function CreateConnectorModal({
  account,
  onClose,
  onCreated,
}: {
  account: OpenAiOAuthState["account"];
  onClose: () => void;
  onCreated: () => Promise<void>;
}) {
  const [type, setType] = useState<"private_http" | "openai_oauth">(
    account ? "openai_oauth" : "private_http",
  );
  const [name, setName] = useState("");
  const [model, setModel] = useState("");
  const [pools, setPools] = useState<("target" | "optimizer")[]>(["target", "optimizer"]);
  const models = useResource<OpenAiModel[]>(
    type === "openai_oauth" && account
      ? `/openai/models?account_id=${encodeURIComponent(account.id)}`
      : null,
    [],
  );
  const [endpoint, setEndpoint] = useState("");
  const [responsePath, setResponsePath] = useState("output");
  const [secretEnv, setSecretEnv] = useState("");
  const [timeout, setTimeoutValue] = useState(account ? 120000 : 30000);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => setModel(""), [account?.id]);
  async function submit(event: React.FormEvent) {
    event.preventDefault();
    setBusy(true);
    setError("");
    try {
      if (!pools.length) throw new Error("至少选择一个模型池");
      if (type === "openai_oauth") {
        if (!account) throw new Error("OpenAI 账户未连接");
        if (
          models.loading ||
          models.error ||
          !models.data.some((item) => item.id === model)
        )
          throw new Error("请选择可用模型");
        await post<Connector>(`${projectPath}/connectors`, {
          name,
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
        await post<Connector>(`${projectPath}/connectors`, {
          name,
          type,
          pools,
          endpoint,
          response_path: responsePath,
          ...(secretEnv ? { secret_env: secretEnv } : {}),
          timeout_ms: timeout,
        });
      }
      await onCreated();
    } catch (cause) {
      setError(message(cause));
    } finally {
      setBusy(false);
    }
  }
  return (
    <Modal title="新建模型配置" onClose={onClose}>
      <form onSubmit={(event) => void submit(event)}>
        <div className="modal-body">
          <ErrorNotice>{error}</ErrorNotice>
          <Field label="类型">
            <select
              value={type}
              onChange={(event) => {
                const value = event.target.value as typeof type;
                setType(value);
                setTimeoutValue(value === "openai_oauth" ? 120000 : 30000);
                setError("");
              }}
            >
              <option value="private_http">私有 HTTP</option>
              <option value="openai_oauth">OpenAI OAuth</option>
            </select>
          </Field>
          <Field label="名称">
            <input
              required
              value={name}
              onChange={(event) => setName(event.target.value)}
              autoFocus
            />
          </Field>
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
              <Field label="HTTP 端点">
                <input
                  required
                  type="url"
                  value={endpoint}
                  onChange={(event) => setEndpoint(event.target.value)}
                />
              </Field>
              <Field label="响应路径">
                <input
                  required
                  value={responsePath}
                  onChange={(event) => setResponsePath(event.target.value)}
                />
              </Field>
              <Field label="凭据环境变量名">
                <input
                  value={secretEnv}
                  onChange={(event) => setSecretEnv(event.target.value)}
                  pattern="[A-Za-z_][A-Za-z0-9_]*"
                  autoComplete="off"
                />
              </Field>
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
              {busy ? "创建中" : "创建"}
            </button>
          </div>
        </div>
      </form>
    </Modal>
  );
}
