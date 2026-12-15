import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";

/** How far from the end still counts as being at the end. */
export const NEAR_END_PX = 48;

/**
 * Chat scrolling. While the reader is at the end the view follows new text; once they scroll up it
 * stays where they are, however much arrives, and offers a way back. `content` must change
 * whenever the content does (text arrived, an exchange was added); `count` is the number of
 * exchanges, whose growth while the reader is away is reported as unseen; 
 */
export function useStickToBottom(content: unknown, count: number) {
  const scroller = useRef<HTMLDivElement | null>(null);
  const stuck = useRef(true);
  const seen = useRef(count);
  const [atEnd, setAtEnd] = useState(true);
  const [unseen, setUnseen] = useState(0);

  const measure = useCallback(() => {
    const element = scroller.current;
    if (!element) return;
    const near = element.scrollHeight - element.scrollTop - element.clientHeight <= NEAR_END_PX;
    stuck.current = near;
    setAtEnd(near);
    if (near) setUnseen(0);
  }, []);

  // An instant move: an animated one would pass through positions that read as "reader went up".
  const toEnd = useCallback(() => {
    const element = scroller.current;
    if (!element) return;
    element.scrollTo({ top: element.scrollHeight, behavior: "auto" });
    stuck.current = true;
    setAtEnd(true);
    setUnseen(0);
  }, []);

  // Follows the content only when the reader has not moved away from the end.
  useLayoutEffect(() => {
    const element = scroller.current;
    if (element && stuck.current) element.scrollTop = element.scrollHeight;
  }, [content]);

  // Anything that grows the content without a new render (window resize, fonts) keeps the same rule.
  useEffect(() => {
    const element = scroller.current;
    if (!element || typeof ResizeObserver === "undefined") return;
    const watcher = new ResizeObserver(() => { if (stuck.current) element.scrollTop = element.scrollHeight; });
    watcher.observe(element);
    for (const child of element.children) watcher.observe(child);
    return () => watcher.disconnect();
  }, []);

  // A wheel movement upward ends following at once, before the next scroll event arrives.
  useEffect(() => {
    const element = scroller.current;
    if (!element) return;
    const away = (event: WheelEvent) => { if (event.deltaY < 0) stuck.current = false; };
    element.addEventListener("wheel", away, { passive: true });
    return () => element.removeEventListener("wheel", away);
  }, []);

  useEffect(() => {
    if (count > seen.current && !stuck.current) setUnseen((current) => current + count - seen.current);
    seen.current = count;
  }, [count]);

  return { scroller, atEnd, unseen, onScroll: measure, toEnd };
}
