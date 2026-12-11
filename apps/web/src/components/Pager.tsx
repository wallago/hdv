import { type ReactNode, useRef, useState } from "react";

/** One page: its tab's title and what it shows. */
export interface Page {
  /** The tab's title. */
  title: string;
  /** The page itself. */
  content: ReactNode;
}

/** Pages side by side: swipe between them, or tap their tabs. */
export function Pager({ pages }: { pages: Page[] }) {
  const [current, setCurrent] = useState(0);
  const track = useRef<HTMLDivElement>(null);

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
          >
            <div className="content">{page.content}</div>
          </div>
        ))}
      </div>
    </>
  );
}
