// Injected only into the isolated browser fixture's copied index.html.
(() => {
  // Controlled branch check without changing the user's OS/browser preference.
  const forcedReduce = new URLSearchParams(location.search).get('styleReducedMotion') === 'reduce';
  if (forcedReduce) {
    const nativeMatchMedia = window.matchMedia.bind(window);
    window.matchMedia = query => {
      const media = nativeMatchMedia(query);
      return query === '(prefers-reduced-motion: reduce)'
        ? new Proxy(media, { get: (target, key) => key === 'matches' ? true : Reflect.get(target, key, target) })
        : media;
    };
  }
  const traces = [];
  const errors = [];
  const publish = () => {
    if (!document.body) return;
    let node = document.getElementById("style-browser-trace");
    if (!node) {
      node = document.createElement("script");
      node.id = "style-browser-trace";
      node.type = "application/json";
      document.body.append(node);
    }
    node.textContent = JSON.stringify({ forcedReduce, reducedMotion: matchMedia("(prefers-reduced-motion: reduce)").matches, traces, errors });
  };
  const animate = Element.prototype.animate;
  Element.prototype.animate = function (frames, options) {
    const animation = animate.call(this, frames, options);
    const trace = {
      target: this.className, path: location.pathname, frames,
      duration: animation.effect.getTiming().duration,
      samples: [], outcome: "running",
    };
    traces.push(trace);
    if (traces.length > 40) traces.shift();
    const sample = () => {
      const style = getComputedStyle(this);
      trace.samples.push({ time: animation.currentTime, filter: style.filter, opacity: style.opacity });
      publish();
      if (animation.playState === "running") requestAnimationFrame(sample);
    };
    requestAnimationFrame(sample);
    animation.finished.then(() => { trace.outcome = "finished"; publish(); }, () => { trace.outcome = "cancelled"; publish(); });
    return animation;
  };
  window.addEventListener("error", event => { errors.push(event.message); publish(); });
  window.addEventListener("unhandledrejection", event => { errors.push(String(event.reason)); publish(); });
  window.addEventListener("DOMContentLoaded", publish);
})();
