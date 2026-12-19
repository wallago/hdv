import type { Choice } from "./components/Settings";

export const professions = [
  "Alchimiste",
  "Bijoutier",
  "Bricoleur",
  "Bûcheron",
  "Chasseur",
  "Cordonnier",
  "Façonneur",
  "Forgeron",
  "Mineur",
  "Paysan",
  "Pêcheur",
  "Sculpteur",
  "Tailleur",
  "Cordomage",
  "Costumage",
  "Façomage",
  "Forgemage",
  "Joaillomage",
  "Sculptemage",
  "Parchomage",
  "Bestiologue",
  "Éleveur",
] as const;

export interface Profile {
  wallet: number | null;
  reserve: number;
  level: number | null;
  jobs: Partial<Record<(typeof professions)[number], number>>;
}

export const emptyProfile: Profile = { wallet: null, reserve: 0, level: null, jobs: {} };

function integer(value: unknown, min = 0, max = Number.MAX_SAFE_INTEGER): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= min && value <= max;
}

export function readProfile(value: unknown): Profile {
  if (!value || typeof value !== "object") return emptyProfile;
  const { wallet, reserve, level, jobs } = value as Partial<Profile>;
  const validJobs: Profile["jobs"] = {};
  for (const name of professions) {
    const rank = jobs?.[name];
    if (integer(rank, 1, 200)) validJobs[name] = rank;
  }
  return {
    wallet: integer(wallet) ? wallet : null,
    reserve: integer(reserve) ? reserve : 0,
    level: integer(level, 1, 200) ? level : null,
    jobs: validJobs,
  };
}

export function availableBudget({ budget, profile }: Choice): number {
  if (profile.wallet === null) return budget;
  return Math.min(budget, Math.max(0, profile.wallet - profile.reserve));
}
