import { useEffect, useRef } from "react";
import { useBlocker } from "react-router-dom";

export function useUnsavedDraft(dirty: boolean) {
  const blocker = useBlocker(dirty);
  const handled = useRef(false);
  useEffect(() => {
    if (blocker.state !== "blocked") { handled.current = false; return; }
    if (handled.current) return;
    handled.current = true;
    if (window.confirm("放弃未保存的更改？")) blocker.proceed();
    else blocker.reset();
  }, [blocker]);
  useEffect(() => {
    if (!dirty) return;
    const unload = (event: BeforeUnloadEvent) => {
      event.preventDefault();
    };
    const preventSwitch = (event: Event) => event.preventDefault();
    window.addEventListener("harness:before-group-switch", preventSwitch);
    window.addEventListener("beforeunload", unload);
    return () => {
      window.removeEventListener("harness:before-group-switch", preventSwitch);
      window.removeEventListener("beforeunload", unload);
    };
  }, [dirty]);
}
