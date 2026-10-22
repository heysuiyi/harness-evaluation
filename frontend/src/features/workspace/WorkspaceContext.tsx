import { createContext, useCallback, useContext, useEffect, useRef, useState } from "react";
import type { ReactNode } from "react";
import { api, ApiError, message, post } from "../../api/client";
import type { Optimization } from "../../api/types";
import { useResource } from "../../api/useResource";
import { normalizeWorkspace, patchDraft, workspacePayload } from "./workspaceState";
import type { WorkspaceDraft, WorkspaceRecord, WorkspaceSettings } from "./workspaceState";

import type { ExperimentGroup } from "./ExperimentGroups";

interface WorkspaceValue {
  group: ExperimentGroup;
  groupPath: string;
  draft: WorkspaceDraft;
  settings: WorkspaceSettings;
  loading: boolean;
  saving: boolean;
  error: string;
  conflict: boolean;
  updateDraft: (patch: Partial<WorkspaceDraft>) => void;
  updateSettings: (patch: Partial<WorkspaceSettings>) => void;
  reloadWorkspace: () => Promise<void>;
  retrySave: () => void;
  saveWorkspace: () => Promise<boolean>;
  session: Optimization | null;
  sessionLoading: boolean;
  sessionError: string;
  refreshSession: () => Promise<void>;
}
const Context = createContext<WorkspaceValue | null>(null);

export function WorkspaceProvider({ children, group }: { children: ReactNode; group: ExperimentGroup }) {
  const groupPath = `/experiment-groups/${group.id}`;
  const endpoint = groupPath + "/workspace";
  const [record, setRecord] = useState(() => normalizeWorkspace({}));
  const current = useRef(record);
  const acknowledged = useRef(record);
  const mounted = useRef(false);
  const ready = useRef(false);
  const inFlight = useRef(false);
  const pendingSave = useRef<Promise<void> | null>(null);
  const blocked = useRef(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const loadVersion = useRef(0);
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const [conflict, setConflict] = useState(false);
  const reloadWorkspace = useCallback(async () => {
    if (inFlight.current) return;
    const version = ++loadVersion.current;
    ready.current = false;
    clearTimeout(timer.current);
    setLoading(true);
    setError("");
    try {
      const value = normalizeWorkspace(await api<WorkspaceRecord>(endpoint));
      if (!mounted.current || version !== loadVersion.current) return;
      acknowledged.current = value;
      current.current = value;
      ready.current = true;
      blocked.current = false;
      setRecord(value);
      setConflict(false);
      setSaving(false);
    } catch (cause) {
      if (mounted.current && version === loadVersion.current) setError(message(cause));
    } finally {
      if (mounted.current && version === loadVersion.current) setLoading(false);
    }
  }, [endpoint]);
  const flush = useCallback(function persist(): Promise<void> {
    if (pendingSave.current) return pendingSave.current;
    if (!mounted.current || !ready.current || blocked.current) return Promise.resolve();
    const sent = current.current;
    const before = acknowledged.current;
    if (workspacePayload(sent) === workspacePayload(before)) {
      setSaving(false);
      return Promise.resolve();
    }
    inFlight.current = true;
    setSaving(true);
    const operation = (async () => {
    let saved: WorkspaceRecord | undefined;
    try {
      saved = normalizeWorkspace(await post<WorkspaceRecord>(endpoint, {
        expected_revision: before.revision, draft: sent.draft, settings: sent.settings,
      }));
    } catch (cause) {
      // A response can be lost after commit. Read the persisted version before retry.
      let remote: WorkspaceRecord | undefined;
      try { remote = normalizeWorkspace(await api<WorkspaceRecord>(endpoint)); } catch { /* Keep local edits. */ }
      if (remote && workspacePayload(remote) === workspacePayload(sent)) saved = remote;
      else if (mounted.current) {
        const isConflict = cause instanceof ApiError && cause.status === 409 ||
          !!remote && remote.revision !== before.revision;
        blocked.current = true;
        setConflict(isConflict);
        setError(isConflict ? "工作区已在其他页面修改；本地草稿尚未保存" :
          "草稿保存失败：" + message(cause));
      }
    } finally { inFlight.current = false; }
    if (!mounted.current) return;
    if (saved) {
      acknowledged.current = saved;
      current.current = workspacePayload(current.current) === workspacePayload(sent)
        ? saved : { ...current.current, revision: saved.revision };
      setRecord(current.current);
      setError("");
      setConflict(false);
      if (workspacePayload(current.current) !== workspacePayload(saved)) {
        timer.current = setTimeout(() => void persist(), 0);
        return;
      }
    }
    setSaving(false);
    })();
    pendingSave.current = operation.finally(() => { pendingSave.current = null; });
    return pendingSave.current;
  }, [endpoint]);
  const saveWorkspace = useCallback(async () => {
    clearTimeout(timer.current);
    if (!ready.current || blocked.current) return false;
    do {
      await flush();
      if (!mounted.current || !ready.current || blocked.current) return false;
    } while (workspacePayload(current.current) !== workspacePayload(acknowledged.current));
    return true;
  }, [flush]);
  useEffect(() => {
    mounted.current = true;
    void reloadWorkspace();
    const beforeUnload = (event: BeforeUnloadEvent) => {
      if (inFlight.current || ready.current &&
        workspacePayload(current.current) !== workspacePayload(acknowledged.current)) {
        event.preventDefault();
        event.returnValue = "";
      }
    };
    window.addEventListener("beforeunload", beforeUnload);
    return () => {
      mounted.current = false;
      loadVersion.current++;
      clearTimeout(timer.current);
      window.removeEventListener("beforeunload", beforeUnload);
    };
  }, [reloadWorkspace]);
  const schedule = useCallback((next: WorkspaceRecord) => {
    if (!ready.current) return;
    current.current = next;
    setRecord(next);
    if (!blocked.current) {
      setSaving(true);
      clearTimeout(timer.current);
      timer.current = setTimeout(() => void flush(), 350);
    }
  }, [flush]);
  const updateDraft = useCallback((patch: Partial<WorkspaceDraft>) => {
    schedule({ ...current.current, draft: patchDraft(current.current.draft, patch) });
  }, [schedule]);
  const updateSettings = useCallback((patch: Partial<WorkspaceSettings>) => {
    schedule({ ...current.current, settings: { ...current.current.settings, ...patch } });
  }, [schedule]);
  const retrySave = useCallback(() => {
    if (conflict) return;
    blocked.current = false;
    setError("");
    if (!ready.current) void reloadWorkspace();
    else void flush();
  }, [conflict, flush, reloadWorkspace]);
  const session = useResource<Optimization | null>(
    record.draft.session_id ? groupPath + "/optimization-sessions/" + record.draft.session_id : null, null,
  );
  const running = session.data &&
    ["created", "queued", "running", "cancelling", "waiting_auth"].includes(session.data.status);
  useEffect(() => {
    if (!running) return;
    let disposed = false;
    let pollTimer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      await session.refresh();
      if (!disposed) pollTimer = setTimeout(() => void poll(), 1500);
    };
    pollTimer = setTimeout(() => void poll(), 1500);
    return () => { disposed = true; clearTimeout(pollTimer); };
  }, [running, session.refresh]);
  return <Context.Provider value={{
    group, groupPath, draft: record.draft, settings: record.settings, loading, saving, error, conflict,
    updateDraft, updateSettings, reloadWorkspace, retrySave, saveWorkspace,
    session: session.data, sessionLoading: session.loading,
    sessionError: session.error, refreshSession: session.refresh,
  }}>{children}</Context.Provider>;
}
export function useWorkspace() {
  const value = useContext(Context);
  if (!value) throw new Error("WorkspaceProvider is required");
  return value;
}
