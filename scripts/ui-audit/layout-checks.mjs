// In-page layout checks. `auditPage` runs inside the WebView (it is passed through toString()), so it must not use
// anything from this module. It looks at what the user can actually reach, not only at the document's scrollWidth:
// an interactive element cut by an ancestor's overflow, a menu leaving the window, a segmented control whose labels
// do not fit, two controls on top of each other.
/* global document, getComputedStyle, innerWidth, innerHeight */
export function auditPage(allowScroll = "pre, code, textarea, .code, .table-scroll") {
  const issues = [];
  const vw = innerWidth;
  const vh = innerHeight;
  const style = (n) => getComputedStyle(n);
  const shown = (n) => {
    if (!n.getClientRects().length) return false;
    // The content of a closed disclosure keeps its boxes but cannot be seen or reached.
    const closed = n.closest("details:not([open])");
    if (closed && !n.closest("summary") && n !== closed) return false;
    const r = n.getBoundingClientRect();
    const s = style(n);
    return r.width > 1 && r.height > 1 && s.visibility !== "hidden" && s.opacity !== "0";
  };
  const name = (n) => {
    const text = (n.getAttribute("aria-label") ?? n.textContent ?? "").trim().replace(/\s+/g, " ").slice(0, 40);
    const cls = typeof n.className === "string" ? n.className.trim().split(/\s+/)[0] : "";
    return `${n.tagName.toLowerCase()}${cls ? "." + cls : ""}${text ? ` "${text}"` : ""}`;
  };
  const add = (kind, n, detail = "") => issues.push({ kind, el: name(n), detail });
  const scrolls = (v) => v === "auto" || v === "scroll";
  const clips = (v) => v === "hidden" || v === "clip";

  const doc = document.scrollingElement;
  if (doc.scrollWidth > vw + 1) add("document-h-scroll", document.body, `${doc.scrollWidth} > ${vw}`);

  const all = [...document.querySelectorAll("body *")].filter(shown);
  for (const n of all) {
    const s = style(n);
    if (scrolls(s.overflowX) && n.scrollWidth > n.clientWidth + 1 && !n.matches(allowScroll)) add("h-scroll", n, `${n.scrollWidth} > ${n.clientWidth}`);
    if (clips(s.overflowX) && n.scrollWidth > n.clientWidth + 1 && n.children.length + n.childNodes.length > 0 && !n.matches(".visually-hidden, .wave, .wave *")) {
      const ellipsis = s.textOverflow === "ellipsis";
      // Deliberate truncation is a warning; a control or heading that silently loses text is a defect.
      add(ellipsis ? "truncated" : "clipped-content", n, `${n.scrollWidth} > ${n.clientWidth}`);
    }
    if (s.overflowX === "visible" && n.matches("button, .pill, label, summary, dt, dd, h1, h2, h3, legend") && n.scrollWidth > n.clientWidth + 2 && s.display !== "inline") {
      add("overflowing-label", n, `${n.scrollWidth} > ${n.clientWidth}`);
    }
  }

  const interactive = all.filter((n) => n.matches("button, a[href], input:not([type=hidden]), select, textarea, summary, [role=button], [role=switch], [role=tab]") && n.getBoundingClientRect().width > 2);
  for (const n of interactive) {
    // A radio inside a segmented control or switch is an invisible overlay; its label is the control.
    if (n.matches(".segmented input, .switch input, label.choice input")) continue;
    const r = n.getBoundingClientRect();
    if (r.right > vw + 1 || r.left < -1) add("outside-viewport-x", n, `${Math.round(r.left)}..${Math.round(r.right)} of ${vw}`);
    let scroller = false;
    let cur = n;
    let reason = "";
    while (cur && cur !== document.body) {
      const cs = style(cur);
      if (cs.position === "fixed") break;
      let parent = cur.parentElement;
      if (cs.position === "absolute") while (parent && style(parent).position === "static") parent = parent.parentElement;
      if (!parent || parent === document.body || parent === document.documentElement) break;
      const ps = style(parent);
      const box = parent.getBoundingClientRect();
      if (ps.overflowX !== "visible" && (r.left < box.left - 1 || r.right > box.right + 1) && !(scrolls(ps.overflowX))) reason ||= `cut horizontally by ${name(parent)}`;
      if (scrolls(ps.overflowY)) scroller = true;
      else if (!scroller && clips(ps.overflowY) && (r.top < box.top - 1 || r.bottom > box.bottom + 1)) reason ||= `cut vertically by ${name(parent)}`;
      cur = parent;
    }
    if (reason) add("clipped-control", n, reason);
    // A vertical scroller makes an element below the fold reachable; nothing else does (the document does not scroll).
    if ((!scroller || style(n).position === "fixed") && (r.bottom > vh + 1 || r.top < -1)) add("outside-viewport-y", n, `${Math.round(r.top)}..${Math.round(r.bottom)} of ${vh}`);
  }
  const labels = [...document.querySelectorAll(".segmented label, .switch, label.choice")].filter(shown);
  for (const label of labels) {
    const text = label.querySelector("span");
    if (text && text.getBoundingClientRect().width > label.getBoundingClientRect().width + 1) add("segment-overflow", label, "");
  }
  // What of an element can be seen: its box cut by every ancestor that clips (a control scrolled out of its panel is not on top of anything).
  const visibleBox = (n) => {
    const r = n.getBoundingClientRect();
    const box = { l: r.left, t: r.top, r: r.right, b: r.bottom };
    let cur = n;
    while (cur && cur !== document.body) {
      const cs = style(cur);
      if (cs.position === "fixed") break;
      let parent = cur.parentElement;
      if (cs.position === "absolute") while (parent && style(parent).position === "static") parent = parent.parentElement;
      if (!parent || parent === document.body || parent === document.documentElement) break;
      const ps = style(parent);
      const p = parent.getBoundingClientRect();
      if (ps.overflowX !== "visible") { box.l = Math.max(box.l, p.left); box.r = Math.min(box.r, p.right); }
      if (ps.overflowY !== "visible") { box.t = Math.max(box.t, p.top); box.b = Math.min(box.b, p.bottom); }
      cur = parent;
    }
    return box;
  };
  // Two controls drawn over each other (a control inside another one is containment; a menu is above what it covers by design).
  const boxes = interactive.filter((n) => !n.matches(".segmented input, .switch input, label.choice input")).map((n) => [n, visibleBox(n)]);
  for (let i = 0; i < boxes.length; i++) for (let j = i + 1; j < boxes.length; j++) {
    const [a, ra] = boxes[i];
    const [b, rb] = boxes[j];
    if (a.contains(b) || b.contains(a)) continue;
    if (Boolean(a.closest(".options-panel")) !== Boolean(b.closest(".options-panel"))) continue;
    const w = Math.min(ra.r, rb.r) - Math.max(ra.l, rb.l);
    const h = Math.min(ra.b, rb.b) - Math.max(ra.t, rb.t);
    if (w > 3 && h > 3) add("overlap", a, `with ${name(b)}`);
  }
  for (const panel of document.querySelectorAll(".options-panel, [role=dialog], [role=alertdialog], [popover]")) {
    if (!shown(panel)) continue;
    const r = panel.getBoundingClientRect();
    if (r.left < -1 || r.right > vw + 1 || r.top < -1 || r.bottom > vh + 1) add("menu-outside-window", panel, `${Math.round(r.left)},${Math.round(r.top)}..${Math.round(r.right)},${Math.round(r.bottom)} in ${vw}x${vh}`);
    if (panel.scrollHeight > panel.clientHeight + 1 && !scrolls(style(panel).overflowY)) add("menu-unscrollable", panel, `${panel.scrollHeight} > ${panel.clientHeight}`);
  }
  const seen = new Set();
  return issues.filter((i) => { const key = `${i.kind}|${i.el}|${i.detail}`; return seen.has(key) ? false : (seen.add(key), true); });
}
