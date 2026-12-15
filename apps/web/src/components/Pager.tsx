import { type ReactNode, type TouchEvent, useRef, useState } from "react";

/** One page: its tab's title and what it shows. */
export interface Page {
  /** The tab's title. */
  title: string;
  /** The page itself. */
  content: ReactNode;
}

/** How far to pull down, in CSS pixels, before letting go refreshes. */
export const PULL_TO_REFRESH = 70;

/** How much the page follows the finger while pulling. */
const RESISTANCE = 0.5;

/** Where a pull to refresh stands. */
type Pull = { state: "idle" } | { state: "pulling"; distance: number } | { state: "refreshing" };

/** What the pull indicator says. */
function pullLabel(pull: Pull): string {
  if (pull.state === "refreshing") {
    return "Refreshing…";
  }
  if (pull.state === "pulling" && pull.distance >= PULL_TO_REFRESH) {
    return "Release to refresh";
  }
  return "Pull to refresh";
}

/**
 * Pages side by side: swipe between them, or tap their tabs. With
 * `onRefresh`, pulling a page down from its top and letting go refreshes,
 * as in phone apps.
 */
export function Pager({ pages, onRefresh }: { pages: Page[]; onRefresh?: () => Promise<unknown> }) {
  const [current, setCurrent] = useState(0);
  const [pull, setPull] = useState<Pull>({ state: "idle" });
  const start = useRef<number | null>(null);
  const track = useRef<HTMLDivElement>(null);

  const onTouchStart = (event: TouchEvent<HTMLDivElement>) => {
    const touch = event.touches[0];
    start.current =
      onRefresh && pull.state === "idle" && event.currentTarget.scrollTop <= 0 && touch
        ? touch.clientY
        : null;
  };

  const onTouchMove = (event: TouchEvent<HTMLDivElement>) => {
    const touch = event.touches[0];
    if (start.current === null || !touch) {
      return;
    }
    const distance = (touch.clientY - start.current) * RESISTANCE;
    setPull(distance > 0 ? { state: "pulling", distance } : { state: "idle" });
  };

  const onTouchEnd = () => {
    start.current = null;
    if (onRefresh && pull.state === "pulling" && pull.distance >= PULL_TO_REFRESH) {
      setPull({ state: "refreshing" });
      onRefresh().finally(() => setPull({ state: "idle" }));
    } else if (pull.state === "pulling") {
      setPull({ state: "idle" });
    }
  };

  const height =
    pull.state === "pulling"
      ? Math.min(pull.distance, PULL_TO_REFRESH * 1.5)
      : pull.state === "refreshing"
        ? PULL_TO_REFRESH / 2
        : 0;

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
    <>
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
            onTouchStart={onTouchStart}
            onTouchMove={onTouchMove}
            onTouchEnd={onTouchEnd}
          >
            {index === current && pull.state !== "idle" && (
              <div className="pull" style={{ height }} role="status">
                {pullLabel(pull)}
              </div>
            )}
            <div className="content">{page.content}</div>
          </div>
        ))}
      </div>
    </>
  );
}
