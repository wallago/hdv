export interface Observation {
  item_id: number;
  lot_size: number;
  source: "astrub" | "manual";
  price: number | null;
  recorded_at: string | null;
}

export type Status = "Verified" | "Unverified" | "Mismatch" | "Stale" | "Aging";

export function assess(
  move: { seen_at: string; lot_price: number },
  remote: Observation | undefined,
  manual: Observation | undefined,
  now: number,
): Status {
  const local = Date.parse(move.seen_at);
  if (manual && Date.parse(manual.recorded_at ?? "") >= local) return "Unverified";
  const age = now - local;
  if (!Number.isFinite(age) || age < 0) return "Unverified";
  if (age > 86400000) return "Stale";
  if (!remote?.price || !remote.recorded_at) return "Unverified";
  const other = now - Date.parse(remote.recorded_at);
  if (!Number.isFinite(other) || other < 0) return "Unverified";
  if (other > 86400000) return "Stale";
  if (remote.price !== move.lot_price) return "Mismatch";
  return Math.max(age, other) >= 21600000 ? "Aging" : "Verified";
}
