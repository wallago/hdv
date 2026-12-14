import { kamas, type Strategy } from "../moves";

/** Budgets one tap away. */
const BUDGETS = [10_000, 50_000, 100_000, 500_000, 1_000_000];

/** Strategies, with their labels. */
const STRATEGIES: [Strategy, string][] = [
  ["fast", "Fast turnover"],
  ["balanced", "Balanced"],
  ["max", "Max profit"],
];

/** Longest selling times one tap away, in hours. */
const HOURS = [6, 24, 72, 168];

/** What the moves are worked out for. */
export interface Choice {
  /** Kamas to invest. */
  budget: number;
  /** How moves are ranked. */
  strategy: Strategy;
  /** Longest time to wait for it all to sell, in hours. */
  maxHours: number;
}

/** The choice shown before one is made. */
export const DEFAULT_CHOICE: Choice = { budget: 100_000, strategy: "fast", maxHours: 24 };

/** Where the last choice is kept between visits. */
const STORAGE_KEY = "hdv.choice";

/** The choice saved last time, or the default. */
export function savedChoice(): Choice {
  try {
    const saved: unknown = JSON.parse(globalThis.localStorage?.getItem(STORAGE_KEY) ?? "null");
    if (typeof saved === "object" && saved !== null) {
      const { budget, strategy, maxHours } = saved as Partial<Choice>;
      return {
        budget: typeof budget === "number" && budget > 0 ? budget : DEFAULT_CHOICE.budget,
        strategy: STRATEGIES.some(([key]) => key === strategy)
          ? (strategy as Strategy)
          : DEFAULT_CHOICE.strategy,
        maxHours: typeof maxHours === "number" && maxHours > 0 ? maxHours : DEFAULT_CHOICE.maxHours,
      };
    }
  } catch {
    // A bad saved value: start from the default.
  }
  return DEFAULT_CHOICE;
}

/** Keeps `choice` for the next visit. */
export function saveChoice(choice: Choice) {
  globalThis.localStorage?.setItem(STORAGE_KEY, JSON.stringify(choice));
}

/** `100000` as `100k`, `1000000` as `1M`. */
function short(value: number): string {
  return value >= 1_000_000 ? `${value / 1_000_000}M` : `${value / 1000}k`;
}

/** `24` as `1 day`, `6` as `6 h`. */
function hoursLabel(hours: number): string {
  if (hours < 24) {
    return `${hours} h`;
  }
  const days = hours / 24;
  return days === 1 ? "1 day" : `${days} days`;
}

/** Budget, strategy and longest selling time, shared by both pages. */
export function Settings({
  choice,
  onChange,
}: {
  choice: Choice;
  onChange: (choice: Choice) => void;
}) {
  const set = (change: Partial<Choice>) => onChange({ ...choice, ...change });
  return (
    <section className="settings" aria-label="Settings">
      <label>
        Kamas to invest
        <input
          type="number"
          inputMode="numeric"
          min={0}
          step={1000}
          value={choice.budget}
          onChange={(event) => set({ budget: Math.max(0, Number(event.target.value) || 0) })}
        />
      </label>
      <fieldset className="chips">
        <legend>Budget</legend>
        {BUDGETS.map((value) => (
          <button
            type="button"
            key={value}
            className={value === choice.budget ? "chip on" : "chip"}
            aria-pressed={value === choice.budget}
            aria-label={`${kamas(value)} kamas`}
            onClick={() => set({ budget: value })}
          >
            {short(value)}
          </button>
        ))}
      </fieldset>
      <details>
        <summary>
          {STRATEGIES.find(([key]) => key === choice.strategy)?.[1]}, sold within{" "}
          {hoursLabel(choice.maxHours)}
        </summary>
        <fieldset className="chips">
          <legend>Strategy</legend>
          {STRATEGIES.map(([key, label]) => (
            <button
              type="button"
              key={key}
              className={key === choice.strategy ? "chip on" : "chip"}
              aria-pressed={key === choice.strategy}
              onClick={() => set({ strategy: key })}
            >
              {label}
            </button>
          ))}
        </fieldset>
        <fieldset className="chips">
          <legend>Sold within</legend>
          {HOURS.map((hours) => (
            <button
              type="button"
              key={hours}
              className={hours === choice.maxHours ? "chip on" : "chip"}
              aria-pressed={hours === choice.maxHours}
              onClick={() => set({ maxHours: hours })}
            >
              {hoursLabel(hours)}
            </button>
          ))}
        </fieldset>
      </details>
    </section>
  );
}
