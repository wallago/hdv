import { assess, type Observation } from "./checks";
import type { Profile } from "./profile";

export interface Lot {
  item_id: number;
  seen_at: string;
  lot_size: number;
  price: number;
}
export interface Snapshot {
  local: Lot[];
  checks: Observation[];
  /**
   * Each item's average unit price over its last 7 chart days, and the units
   * the whole HDV sells per day (null or absent when no recent chart tells).
   */
  averages: { item_id: number; price: number; sold_per_day?: number | null }[];
}
export type Job = keyof Profile["jobs"];
export interface Recipe {
  id: number;
  name: string;
  job: Job;
  level: number;
  ingredients: { id: number; quantity: number }[];
}

// DofusDB job IDs, indexed by the French labels in player settings.
const jobs: Record<Job, number> = {
  Bûcheron: 2,
  Forgeron: 11,
  Sculpteur: 13,
  Cordonnier: 15,
  Bijoutier: 16,
  Mineur: 24,
  Alchimiste: 26,
  Tailleur: 27,
  Paysan: 28,
  Pêcheur: 36,
  Chasseur: 41,
  Forgemage: 44,
  Sculptemage: 48,
  Façonneur: 60,
  Cordomage: 62,
  Joaillomage: 63,
  Costumage: 64,
  Bricoleur: 65,
  Façomage: 74,
  Parchomage: 75,
  Bestiologue: 78,
  Éleveur: 79,
};

export async function catalogue(job: Job, level: number, signal: AbortSignal): Promise<Recipe[]> {
  const result: Recipe[] = [];
  const params = new URLSearchParams({
    jobId: String(jobs[job]),
    "resultLevel[$lte]": String(level),
    $limit: "50",
    "$sort[resultId]": "1",
  });
  for (const key of ["resultId", "resultLevel", "ingredientIds", "quantities", "resultName"])
    params.append("$select[]", key);
  let skip = 0;
  do {
    params.set("$skip", String(skip));
    const response = await fetch(`https://api.dofusdb.fr/recipes?${params}`, { signal });
    if (!response.ok) throw new Error("Recipes unavailable");
    const page = await response.json();
    if (!Array.isArray(page.data) || !Number.isSafeInteger(page.total) || page.skip !== skip)
      throw new Error("Invalid catalogue");
    for (const row of page.data) {
      if (
        !Number.isSafeInteger(row.resultId) ||
        !Number.isInteger(row.resultLevel) ||
        row.resultLevel > level ||
        !Array.isArray(row.ingredientIds) ||
        !row.ingredientIds.length ||
        row.ingredientIds.length !== row.quantities?.length
      )
        continue;
      const ingredients = row.ingredientIds.map((id: number, i: number) => ({
        id,
        quantity: row.quantities[i],
      }));
      if (
        !ingredients.every(
          ({ id, quantity }: { id: number; quantity: number }) =>
            Number.isSafeInteger(id) && id > 0 && Number.isSafeInteger(quantity) && quantity > 0,
        )
      )
        continue;
      result.push({
        id: row.resultId,
        name: row.resultName.fr,
        job,
        level: row.resultLevel,
        ingredients,
      });
    }
    skip += page.data.length;
    if (skip >= page.total) return result;
    if (!page.data.length) throw new Error("Incomplete catalogue");
  } while (!signal.aborted);
  throw new Error("Cancelled");
}

const DAY = 86_400_000;
/** A sale priced over this many times the item's chart average won't sell. */
const MAX_OVER_AVERAGE = 1.5;
/** The part of an item's daily sales you can hope for, next to other sellers. */
const SALES_SHARE = 0.2;
/** Days to assume when ranking an item whose sales are unknown. */
const UNKNOWN_DAYS = 7;

export type Speed = "fast" | "medium" | "slow" | "unknown";

/** How fast a deal sells, from the days its units need. */
export function speed(days: number | null): Speed {
  if (days === null) return "unknown";
  if (days <= 1) return "fast";
  return days <= 7 ? "medium" : "slow";
}

export function evidence(snapshot: Snapshot, now: number) {
  const local = new Map(snapshot.local.map((lot) => [`${lot.item_id}/${lot.lot_size}`, lot]));
  const index = new Map(
    snapshot.checks.map((row) => [`${row.item_id}/${row.lot_size}/${row.source}`, row]),
  );
  const averages = new Map((snapshot.averages ?? []).map((row) => [row.item_id, row]));
  const keys = new Set(local.keys());
  for (const row of snapshot.checks) {
    if (row.source === "astrub" && row.price) keys.add(`${row.item_id}/${row.lot_size}`);
  }
  function valid(stamp: string | null | undefined) {
    const age = now - Date.parse(stamp ?? "");
    return age >= 0 && age <= 7 * DAY;
  }
  return [...keys].map((key) => {
    const scan = local.get(key);
    const remote = index.get(`${key}/astrub`);
    const manual = index.get(`${key}/manual`);
    const scanned = Date.parse(scan?.seen_at ?? "");
    const recorded = Date.parse(remote?.recorded_at ?? "");
    const useRemote =
      !scan ||
      (remote?.price && valid(remote.recorded_at) && (!valid(scan.seen_at) || recorded > scanned));
    const source = useRemote ? "Astrub" : "HDV";
    const seen_at = useRemote ? (remote?.recorded_at ?? "") : (scan?.seen_at ?? "");
    const price = (useRemote ? remote?.price : scan?.price) ?? 0;
    const age = now - Date.parse(seen_at);
    const usable =
      valid(seen_at) &&
      Number.isSafeInteger(price) &&
      price > 0 &&
      (!manual || Date.parse(manual.recorded_at ?? "") < Date.parse(seen_at));
    const chart = averages.get(scan?.item_id ?? remote?.item_id ?? 0);
    const status = scan
      ? assess({ seen_at: scan.seen_at, lot_price: scan.price }, remote, manual, now)
      : "Unverified";
    return {
      item_id: scan?.item_id ?? remote?.item_id ?? 0,
      lot_size: scan?.lot_size ?? remote?.lot_size ?? 0,
      seen_at,
      price,
      scan,
      remote,
      manual,
      source,
      age,
      usable,
      status,
      average: chart?.price,
      soldPerDay: chart?.sold_per_day ?? null,
    };
  });
}
export type Offer = ReturnType<typeof evidence>[number];
interface Buy {
  offer: Offer;
  count: number;
}
interface Basket {
  cost: number;
  buys: Buy[];
}
export interface Deal extends Basket {
  sale: Offer;
  /** What to list each lot at: today's price, or the weekly average if lower. */
  price: number;
  listings: number;
  fee: number;
  profit: number;
  roi: number;
  verified: boolean;
  /** Days for every unit to sell at your share of sales; null when unknown. */
  days: number | null;
  recipe?: Recipe;
}

/** An item without a usable price, and the recipes waiting for it. */
export interface Missing {
  id: number;
  recipes: number;
  /** Recipes where it is the only price missing. */
  unlocks: number;
}

// With decimal pack sizes, ten smaller packs can replace a larger pack.
// Try both rounding up and filling the remainder with smaller packs.
export function buy(offers: Offer[], quantity: number): Basket | null {
  const sorted = [...offers].sort((a, b) => a.lot_size - b.lot_size);
  function fill(n: number, end: number): Basket | null {
    if (n === 0) return { cost: 0, buys: [] };
    const offer = sorted[end];
    if (!offer) return null;
    const count = Math.ceil(n / offer.lot_size);
    let best: Basket = { cost: count * offer.price, buys: [{ offer, count }] };
    const smaller = fill(n, end - 1);
    if (smaller && smaller.cost <= best.cost) best = smaller;
    const whole = Math.floor(n / offer.lot_size);
    if (whole > 0 && whole < count) {
      const rest = fill(n % offer.lot_size, end - 1);
      const cost = whole * offer.price + (rest?.cost ?? 0);
      if (rest && cost < best.cost) best = { cost, buys: [{ offer, count: whole }, ...rest.buys] };
    }
    return best;
  }
  return fill(quantity, sorted.length - 1);
}

export function calculate(
  offers: Offer[],
  recipes: Recipe[],
  profile: Profile,
  budget: number,
  includeUnverified: boolean,
) {
  const byItem = new Map<number, Offer[]>();
  for (const row of offers) {
    if (!row.usable || (!includeUnverified && row.status !== "Verified")) continue;
    const group = byItem.get(row.item_id) ?? [];
    group.push(row);
    byItem.set(row.item_id, group);
  }
  const crafts: Deal[] = [],
    splits: Deal[] = [];
  const stats = {
    items: byItem.size,
    lots: [...byItem.values()].reduce((sum, group) => sum + group.length, 0),
    crafts: { incomplete: 0, untrusted: 0, overBudget: 0, unprofitable: 0 },
    splits: { incomplete: 0, untrusted: 0, overBudget: 0, unprofitable: 0 },
  };
  // A sale counts only at a price the item really sells for: troll
  // listings (5 000 015 K for a paint) and items with no chart are left out.
  function sellable(sale: Offer) {
    return (
      sale.average !== undefined && sale.price <= sale.average * sale.lot_size * MAX_OVER_AVERAGE
    );
  }
  // Today's cheapest listing can sit above what people pay, so count on the
  // weekly average when it is lower.
  function realistic(sale: Offer) {
    const average = Math.round((sale.average ?? sale.price) * sale.lot_size);
    return Math.max(1, Math.min(sale.price, average));
  }
  const missing = new Map<number, Missing>();
  function add(basket: Basket, sale: Offer, listings: number, recipe?: Recipe) {
    const price = realistic(sale);
    const fee = Math.floor(price / 50) * listings;
    const profit = price * listings - fee - basket.cost;
    const counts = recipe ? stats.crafts : stats.splits;
    if (profit <= 0 || !Number.isSafeInteger(profit)) {
      counts.unprofitable++;
      return;
    }
    if (basket.cost + fee > budget) {
      counts.overBudget++;
      return;
    }
    const verified =
      sale.status === "Verified" && basket.buys.every((b) => b.offer.status === "Verified");
    const days =
      sale.soldPerDay === null
        ? null
        : (listings * sale.lot_size) / (sale.soldPerDay * SALES_SHARE);
    const roi = profit / basket.cost;
    const deal = { ...basket, sale, price, listings, fee, profit, verified, days, roi };
    if (recipe) crafts.push({ ...deal, recipe });
    else splits.push(deal);
  }
  // Split only one step down, even when a smaller lot has a better margin.
  for (const group of byItem.values()) {
    let paired = false;
    for (const offer of group) {
      const sale = group.find((row) => row.lot_size * 10 === offer.lot_size);
      if (!sale) continue;
      paired = true;
      if (sellable(sale)) add({ cost: offer.price, buys: [{ offer, count: 1 }] }, sale, 10);
    }
    if (!paired) stats.splits.incomplete++;
  }
  for (const recipe of recipes) {
    if ((profile.jobs[recipe.job] ?? 0) < recipe.level) continue;
    const sale = byItem.get(recipe.id)?.find((row) => row.lot_size === 1);
    // The price is there but nobody pays it, so scanning again rarely helps.
    if (sale && !sellable(sale)) {
      stats.crafts.untrusted++;
      continue;
    }
    const basket: Basket = { buys: [], cost: 0 };
    const absent = new Set<number>();
    if (!sale) absent.add(recipe.id);
    for (const { id, quantity } of recipe.ingredients) {
      const part = buy(byItem.get(id) ?? [], quantity);
      if (part) {
        basket.cost += part.cost;
        basket.buys.push(...part.buys);
      } else absent.add(id);
    }
    if (!absent.size && sale) add(basket, sale, 1, recipe);
    if (absent.size) stats.crafts.incomplete++;
    for (const id of absent) {
      const entry = missing.get(id) ?? { id, recipes: 0, unlocks: 0 };
      entry.recipes++;
      if (absent.size === 1) entry.unlocks++;
      missing.set(id, entry);
    }
  }
  return {
    stats,
    crafts: crafts.sort(rank),
    splits: splits.sort(rank),
    missing: [...missing.values()].sort((a, b) => b.unlocks - a.unlocks || b.recipes - a.recipes),
  };
}

// Profit per day until it has all sold. Under a day counts as one, so that
// tiny instant sales don't outrank real profit.
const perDay = (deal: Deal) => deal.profit / Math.max(1, deal.days ?? UNKNOWN_DAYS);
export const rank = (a: Deal, b: Deal) =>
  perDay(b) - perDay(a) ||
  Number(b.verified) - Number(a.verified) ||
  b.profit - a.profit ||
  b.roi - a.roi;

export function demand(units: number | null) {
  if (units === null) return "Unknown";
  if (units > 1000) return "Very fast";
  if (units >= 100) return "Fast";
  if (units >= 10) return "OK";
  if (units >= 1) return "Warning";
  return "Forbidden";
}
