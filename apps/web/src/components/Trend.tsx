import type { TrendFields } from "../deals";

/** Sparkline size, in CSS pixels. */
const WIDTH = 64;
/** Sparkline height, in CSS pixels. */
const HEIGHT = 18;

/** `0.083` as `+8%`, `-0.12` as `-12%`. */
export function signed(value: number): string {
  const rounded = Math.round(value * 100);
  return `${rounded > 0 ? "+" : ""}${rounded}%`;
}

/** What the trend says, in a few words: `▲ rising +8%/wk`, `volatile ±18%`. */
export function trendLabel(fields: TrendFields): string {
  switch (fields.trend) {
    case "rising":
      return `▲ rising ${signed(fields.week_change ?? 0)}/wk`;
    case "falling":
      return `▼ falling ${signed(fields.week_change ?? 0)}/wk`;
    case "volatile":
      return `volatile ±${Math.round((fields.volatility ?? 0) * 100)}%`;
    case "flat":
      return "flat";
    default:
      return "new";
  }
}

/** The colour class for a trend: rising is good, falling bad, volatile a warning. */
function trendClass(fields: TrendFields): string {
  switch (fields.trend) {
    case "rising":
      return "up";
    case "falling":
      return "down";
    case "volatile":
      return "moves";
    case "flat":
      return "steady";
    default:
      return "new";
  }
}

/** The trend as a coloured label. */
export function TrendBadge({ fields }: { fields: TrendFields }) {
  return <span className={`trend ${trendClass(fields)}`}>{trendLabel(fields)}</span>;
}

/** The latest average against the 30-day mean, once there is history. */
export function MonthChange({ fields }: { fields: TrendFields }) {
  if (fields.trend === null || fields.trend === "new" || fields.month_change === null) {
    return null;
  }
  return <span>{signed(fields.month_change)} vs 30d</span>;
}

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

/** The daily averages as a small line, coloured by the trend. */
export function Sparkline({ fields }: { fields: TrendFields }) {
  const prices = fields.history ?? [];
  const first = prices[0];
  const last = prices[prices.length - 1];
  if (prices.length < 2 || first === undefined || last === undefined) {
    return null;
  }
  return (
    <svg
      className={`spark ${trendClass(fields)}`}
      role="img"
      aria-label={`Average over ${prices.length} days, ${first} to ${last}`}
      width={WIDTH}
      height={HEIGHT}
      viewBox={`0 0 ${WIDTH} ${HEIGHT}`}
    >
      <polyline points={points(prices)} fill="none" stroke="currentColor" strokeWidth="1.5" />
    </svg>
  );
}
