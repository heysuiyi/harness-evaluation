import { useCallback, useEffect, useRef, useState } from "react";
import { api, message } from "./client";

export function useResource<T>(path: string | null, initial: T) {
  const initialRef = useRef(initial);
  const currentPath = useRef(path);
  currentPath.current = path;
  const mounted = useRef(false);
  const requestId = useRef(0);
  const [state, setState] = useState({ path, value: initialRef.current });
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const refresh = useCallback(async () => {
    if (path !== currentPath.current || !mounted.current) return;
    const request = ++requestId.current;
    const current = () =>
      mounted.current &&
      path === currentPath.current &&
      request === requestId.current;
    if (!path) {
      setLoading(false);
      return;
    }
    setError("");
    try {
      const result = await api<T>(path);
      if (current()) setState({ path, value: result });
    } catch (cause) {
      if (current()) setError(message(cause));
    } finally {
      if (current()) setLoading(false);
    }
  }, [path]);
  useEffect(() => {
    mounted.current = true;
    setState({ path, value: initialRef.current });
    setLoading(true);
    setError("");
    void refresh();
    return () => {
      mounted.current = false;
      requestId.current++;
    };
  }, [path, refresh]);
  const changed = state.path !== path;
  return {
    data: changed ? initialRef.current : state.value,
    loading: changed || loading,
    error: changed ? "" : error,
    refresh,
  };
}
