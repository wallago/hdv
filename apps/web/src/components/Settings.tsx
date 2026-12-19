import { kamas } from "../moves";
import { availableBudget, emptyProfile, type Profile, readProfile } from "../profile";
import { PlayerProfile } from "./PlayerProfile";

/** Budgets one tap away. */
const BUDGETS = [10_000, 50_000, 100_000, 500_000, 1_000_000];

export interface Choice {
  profile: Profile;
  /** Kamas to invest. */
  budget: number;
}

/** The choice shown before one is made. */
export const DEFAULT_CHOICE: Choice = {
  profile: emptyProfile,
  budget: 500_000,
};

/** Where the last choice is kept between visits. */
const STORAGE_KEY = "hdv.choice";

/** The choice saved last time, or the default. */
export function savedChoice(): Choice {
  try {
    const saved: unknown = JSON.parse(globalThis.localStorage?.getItem(STORAGE_KEY) ?? "null");
    if (typeof saved === "object" && saved !== null) {
      const { budget } = saved as Partial<Choice>;
      return {
        profile: readProfile((saved as Partial<Choice>).profile),
        budget:
          typeof budget === "number" && Number.isSafeInteger(budget) && budget >= 0
            ? budget
            : DEFAULT_CHOICE.budget,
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
      <PlayerProfile profile={choice.profile} onSave={(profile) => set({ profile })} />
      {choice.profile.wallet !== null && (
        <p className="available">Available to invest · {kamas(availableBudget(choice))} K</p>
      )}
      <label>
        Kamas to invest
        <input
          type="number"
          inputMode="numeric"
          min={0}
          step={1}
          max={Number.MAX_SAFE_INTEGER}
          value={choice.budget}
          onChange={(event) =>
            set({
              budget: Math.min(
                Number.MAX_SAFE_INTEGER,
                Math.max(0, Math.trunc(Number(event.target.value) || 0)),
              ),
            })
          }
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
    </section>
  );
}
