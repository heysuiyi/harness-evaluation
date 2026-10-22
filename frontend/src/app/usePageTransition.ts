import { useLayoutEffect, useRef } from "react";

export function animatePageTransition(element: HTMLElement | null) {
  if (!element || window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
  return element.animate([
    { opacity: 0.45, filter: "blur(5px)", offset: 0 },
    { opacity: 0.7, filter: "blur(4px)", offset: 0.28 },
    { opacity: 0.95, filter: "blur(0)", offset: 0.44 },
    { opacity: 1, filter: "blur(0)", offset: 1 },
  ], { duration: 180, easing: "ease-out" });
}

export function usePageTransition<T extends HTMLElement>(page: string, ready = true) {
  const ref = useRef<T>(null);
  useLayoutEffect(() => {
    if (!ready) return;
    const animation = animatePageTransition(ref.current);
    return () => animation?.cancel();
  }, [page, ready]);
  return ref;
}
