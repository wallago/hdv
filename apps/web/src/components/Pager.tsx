import {
  type CSSProperties,
  type ReactNode,
  type TouchEvent,
  useEffect,
  useRef,
  useState,
} from "react";

/** One page: its tab's title and what it shows. */
export interface Page {
  /** The tab's title. */
  title: string;
  /** The page itself. */
  content: ReactNode;
}

/** How far, in px, the spinner has to be pulled to refresh on release. */
export const PULL_TO_REFRESH = 72;

/** The furthest the spinner goes, in px, however far the finger does. */
const MAX_PULL = 110;

/** How long the spinner turns at least, in ms, so a quick answer still shows. */
const MIN_SPIN_MS = 500;

/** Where a touch started, and whether it was found to pull the page down. */
interface Start {
  /** Where the finger went down, across. */
  x: number;
  /** Where the finger went down, down. */
  y: number;
  /** Down (true), sideways or up (false), or not moved far enough to tell (null). */
  pulling: boolean | null;
}

/** Whether anything from `target` up to `root` is scrolled down, so a pull should scroll it back. */
function scrolled(target: EventTarget, root: Element): boolean {
  let element = target instanceof Element ? target : null;
  while (element && element !== root) {
    if (element.scrollTop > 0) {
      return true;
    }
    element = element.parentElement;
  }
  return false;
}

/**
 * Pages side by side: swipe between them, or tap their tabs. With
 * `onRefresh`, pulling a page down from its top refreshes, as phone apps do:
 * a spinner drops under the header and follows the finger, and past a point,
 * letting go refreshes. A sideways swipe or a scroll is left alone.
 * `children` sit above the tabs, and can be pulled down too.
 */
export function Pager({
  pages,
  onRefresh,
  children,
}: {
  pages: Page[];
  onRefresh?: () => Promise<unknown>;
  children?: ReactNode;
}) {
  const [current, setCurrent] = useState(0);
  const [pull, setPull] = useState(0);
  const [refreshing, setRefreshing] = useState(false);
  const start = useRef<Start | null>(null);
  const track = useRef<HTMLDivElement>(null);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const onTouchStart = (event: TouchEvent<HTMLDivElement>) => {
    const touch = event.touches[0];
    start.current =
      onRefresh &&
      !refreshing &&
      touch &&
      event.touches.length === 1 &&
      !scrolled(event.target, event.currentTarget)
        ? { x: touch.clientX, y: touch.clientY, pulling: null }
        : null;
  };

  const onTouchMove = (event: TouchEvent<HTMLDivElement>) => {
    const from = start.current;
    const touch = event.touches[0];
    if (from === null || !touch) {
      return;
    }
    const dx = touch.clientX - from.x;
    const dy = touch.clientY - from.y;
    if (from.pulling === null && (Math.abs(dx) > 10 || Math.abs(dy) > 10)) {
      from.pulling = dy > 0 && dy > Math.abs(dx);
    }
    if (from.pulling) {
      // The further it goes, the harder it pulls.
      setPull(Math.max(0, Math.min(MAX_PULL, dy * 0.5)));
    }
  };

  const onTouchEnd = () => {
    const pulled = start.current?.pulling ? pull : 0;
    start.current = null;
    setPull(0);
    if (onRefresh && pulled >= PULL_TO_REFRESH) {
      setRefreshing(true);
      const spun = new Promise((resolve) => setTimeout(resolve, MIN_SPIN_MS));
      Promise.allSettled([onRefresh(), spun]).then(() => {
        if (mounted.current) {
          setRefreshing(false);
        }
      });
    }
  };

  const shown = refreshing ? PULL_TO_REFRESH : pull;
  const spinner: CSSProperties = {
    transform: `translateY(${shown}px) rotate(${refreshing ? 0 : (pull / PULL_TO_REFRESH) * 270}deg)`,
    opacity: refreshing ? 1 : Math.min(1, pull / PULL_TO_REFRESH),
  };
  const spinnerClass = [
    "pull",
    refreshing ? "refreshing" : "",
    pull > 0 ? "dragging" : "",
    pull >= PULL_TO_REFRESH ? "ready" : "",
  ]
    .filter(Boolean)
    .join(" ");

  const go = (index: number) => {
    setCurrent(index);
    const element = track.current;
    element?.scrollTo?.({ left: index * element.clientWidth, behavior: "smooth" });
  };

  const onScroll = () => {
    const element = track.current;
    if (element && element.clientWidth > 0) {
      setCurrent(Math.round(element.scrollLeft / element.clientWidth));
    }
  };

  return (
    <div
      className="pull-area"
      onTouchStart={onTouchStart}
      onTouchMove={onTouchMove}
      onTouchEnd={onTouchEnd}
      onTouchCancel={onTouchEnd}
    >
      {onRefresh && (
        <>
          <div className={spinnerClass} style={spinner} aria-hidden="true">
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path d="M20 12a8 8 0 1 1-2.34-5.66M20 4v4h-4" />
            </svg>
          </div>
          <span className="sr-only" aria-live="polite">
            {refreshing ? "Refreshing…" : ""}
          </span>
        </>
      )}
      {children}
      <div className="tabs" role="tablist">
        {pages.map((page, index) => (
          <button
            type="button"
            role="tab"
            key={page.title}
            id={`tab-${index}`}
            aria-selected={index === current}
            aria-controls={`page-${index}`}
            className={index === current ? "tab on" : "tab"}
            onClick={() => go(index)}
          >
            {page.title}
          </button>
        ))}
      </div>
      <div className="pager" ref={track} onScroll={onScroll}>
        {pages.map((page, index) => (
          <div
            className="page"
            role="tabpanel"
            key={page.title}
            id={`page-${index}`}
            aria-labelledby={`tab-${index}`}
          >
            <div className="content">{page.content}</div>
          </div>
        ))}
      </div>
    </div>
  );
}
