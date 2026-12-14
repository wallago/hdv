/** Sparkline size, in CSS pixels. */
const WIDTH = 64;
/** Sparkline height, in CSS pixels. */
const HEIGHT = 18;

/** The SVG points of `prices`, scaled to fill the sparkline. */
export function points(prices: number[]): string {
  const low = Math.min(...prices);
  const high = Math.max(...prices);
  const range = high - low || 1;
  const step = prices.length > 1 ? WIDTH / (prices.length - 1) : 0;
  return prices
    .map((price, index) => {
      const x = index * step;
      const y = HEIGHT - 1 - ((price - low) / range) * (HEIGHT - 2);
      return `${x.toFixed(1)},${y.toFixed(1)}`;
    })
    .join(" ");
}

/** The daily averages as a small line: green when up over the period, red when down. */
export function Sparkline({ prices }: { prices: number[] | null }) {
  const days = prices ?? [];
  const first = days[0];
  const last = days[days.length - 1];
  if (days.length < 2 || first === undefined || last === undefined) {
    return null;
  }
  return (
    <svg
      className={`spark ${last >= first ? "up" : "down"}`}
      role="img"
      aria-label={`Average over ${days.length} days, ${first} to ${last}`}
      width={WIDTH}
      height={HEIGHT}
      viewBox={`0 0 ${WIDTH} ${HEIGHT}`}
    >
      <polyline points={points(days)} fill="none" stroke="currentColor" strokeWidth="1.5" />
    </svg>
  );
}
