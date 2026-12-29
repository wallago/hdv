import { useState } from "react";
import type { Observation } from "../checks";
import { type Deal, demand, type Missing, type Offer, speed } from "../market";
import { kamas, type NameLookup } from "../moves";
import { ItemName } from "./ItemName";

function key(offer: Offer) {
  return `${offer.item_id}/${offer.lot_size}`;
}

function quote(offer: Offer) {
  const hours = Math.floor(offer.age / 3600000);
  const age = hours < 1 ? "<1h" : hours < 24 ? `${hours}h` : `${Math.floor(hours / 24)}d`;
  return `${offer.source} · ${age} old`;
}

/** Why a price needs checking in game, by status. */
const reasons = {
  Aging: "over 6h old",
  Stale: "over a day old",
  Mismatch: "HDV and Astrub disagree",
  Unverified: "not confirmed yet",
};

/** Where a price comes from, and whether it is verified. */
function PriceCheck({ offer }: { offer: Offer }) {
  return (
    <small>
      {quote(offer)} ·{" "}
      {offer.status === "Verified" ? (
        <span className="ok">✓ Verified</span>
      ) : (
        <em>To check: {reasons[offer.status]}</em>
      )}
    </small>
  );
}

/** Which of a deal's prices need checking: the sale, the purchases or both. */
function toCheck({ recipe, sale, buys }: Deal): string {
  const items = new Set(buys.map((b) => b.offer.item_id));
  const unsure = new Set(
    buys.filter((b) => b.offer.status !== "Verified").map((b) => b.offer.item_id),
  );
  const parts: string[] = [];
  if (sale.status !== "Verified") parts.push(recipe ? "crafted item" : "sale price");
  if (unsure.size) {
    parts.push(
      recipe
        ? `${unsure.size} of ${items.size} ${items.size === 1 ? "resource" : "resources"}`
        : "buy price",
    );
  }
  return `To check: ${parts.join(" + ")}`;
}

/** Whether people buy the item, and how long this deal takes to sell. */
function SaleSpeed({ deal: { days, sale } }: { deal: Deal }) {
  const pace = speed(days);

  if (days === null)
    return <p className="speed">Sale speed unknown · open its price chart in game</p>;
  const sold = sale.soldPerDay ?? 0;
  const wait =
    days <= 1 ? "under a day" : days > 60 ? "over 2 months" : `about ${Math.ceil(days)} days`;
  return (
    <p className={`speed ${pace}`}>
      <strong data-demand={demand(sold)}>{demand(sold)}</strong> · {wait} for all of it
      <small>
        {sold.toLocaleString("en-US", { maximumFractionDigits: 2 })} bought per day on the whole HDV
      </small>
    </p>
  );
}

export function Offers({
  names,
  deals,
  counts,
  kind,
  verifiedOnly,
}: {
  names: NameLookup;
  deals: Deal[];
  counts: { incomplete: number; untrusted: number; overBudget: number; unprofitable: number };
  kind: "crafts" | "splits";
  verifiedOnly: boolean;
}) {
  const [limit, setLimit] = useState(15);
  const pending = deals.filter((d) => !d.verified).length;
  return (
    <section className="offers">
      {deals.length > 0 && (
        <p className="hint">
          Options {deals.length} · To verify {pending}
        </p>
      )}
      <details open={!deals.length}>
        <summary>Price checks and exclusions</summary>
        {counts.incomplete > 0 && (
          <p className="hint">
            {kind === "crafts"
              ? `Missing ingredient or ×1 sale prices for ${counts.incomplete} ${counts.incomplete === 1 ? "recipe" : "recipes"}. Open Verify to find them.`
              : `Only one lot size available for ${counts.incomplete} ${counts.incomplete === 1 ? "item" : "items"}. Check other sizes in Verify.`}
          </p>
        )}
        {counts.untrusted > 0 && (
          <p className="hint">
            Sale price far above the weekly average, or no recent sales · {counts.untrusted}
          </p>
        )}
        {counts.unprofitable > 0 && (
          <p className="hint">No profit after fees · {counts.unprofitable}</p>
        )}
        {counts.overBudget > 0 && (
          <p className="hint">Over budget including fees · {counts.overBudget}</p>
        )}
      </details>
      {!deals.length && (
        <div className="empty">
          {!Object.values(counts).some(Boolean) && (
            <p>
              {kind === "crafts"
                ? "No recipes to compare yet. Check your profession levels and recipe availability."
                : "No usable prices. Scan items or request Astrub prices in Verify."}
            </p>
          )}
          {verifiedOnly && (
            <p>Turn off verified-only filtering to include estimates up to 7 days old.</p>
          )}
        </div>
      )}
      {deals.length > 0 && (
        <>
          {deals.slice(0, limit).map((deal) => {
            const { recipe, sale, price, profit, buys, cost, fee, listings, roi, verified } = deal;
            return (
              <article key={`${key(sale)}/${recipe?.job ?? buys[0]?.offer.lot_size}`}>
                <small>
                  {recipe ? `${recipe.job} · Lv. ${recipe.level}` : "Split a lot"} ·{" "}
                  {verified ? "Verified" : <em>{toCheck(deal)}</em>}
                </small>
                <h3>{recipe?.name ?? <ItemName itemId={sale.item_id} lookup={names} />}</h3>
                <div className="metrics">
                  <div>
                    Required<strong>{kamas(cost + fee)} K</strong>
                  </div>
                  <div>
                    ROI<strong>{(roi * 100).toFixed(1)}%</strong>
                  </div>
                  <div>
                    Net profit<strong className="net">+{kamas(profit)} K</strong>
                  </div>
                </div>
                <SaleSpeed deal={deal} />
                <details>
                  <summary>
                    Trading plan · {listings} × {sale.lot_size}
                  </summary>
                  <p>
                    Buy for {kamas(cost)} K · Fees {kamas(fee)} K
                  </p>
                  <p>
                    List {listings} × lot of {sale.lot_size} at {kamas(price)} K each
                  </p>
                  <small>{recipe ? "Crafted item price" : "Sale price"}</small>
                  <PriceCheck offer={sale} />
                  {price < sale.price && (
                    <small>
                      Weekly average. Cheapest now is {kamas(sale.price)} K, more than people
                      usually pay.
                    </small>
                  )}
                  <h4>Shopping list · {buys.length} lines</h4>
                  {buys.map(({ offer, count }) => (
                    <div className="purchase" key={key(offer)}>
                      <ItemName itemId={offer.item_id} lookup={names} /> · {count} × lot of{" "}
                      {offer.lot_size} at {kamas(offer.price)} K
                      <PriceCheck offer={offer} />
                      {recipe && (
                        <small>
                          Need {recipe.ingredients.find((i) => i.id === offer.item_id)?.quantity}{" "}
                          units total
                        </small>
                      )}
                    </div>
                  ))}
                </details>
              </article>
            );
          })}
          {deals.length > limit && (
            <button type="button" className="chip" onClick={() => setLimit(limit + 15)}>
              Show more
            </button>
          )}
        </>
      )}
    </section>
  );
}

export function Verify({
  rows,
  checks,
  missing,
  names,
  request,
}: {
  rows: Offer[];
  checks: Observation[];
  missing: Missing[];
  names: NameLookup;
  request: (id: number) => Promise<void>;
}) {
  const [limit, setLimit] = useState(15);
  const [results, setResults] = useState<Record<number, string>>({});
  const counts = new Map(missing.map((entry) => [entry.id, entry]));
  const ids = [
    ...new Set([
      ...counts.keys(),
      ...checks.filter((row) => row.source === "manual").map((row) => row.item_id),
      ...rows.filter((row) => row.status !== "Verified").map((row) => row.item_id),
    ]),
  ];
  const [query, setQuery] = useState("");
  const term = query.trim().toLowerCase();
  const matches = term
    ? /^\d{1,9}$/.test(term)
      ? [Number(term)]
      : [...new Set([...ids, ...rows.map((row) => row.item_id)])].filter((id) =>
          localStorage.getItem(`item-name:${id}`)?.toLowerCase().includes(term),
        )
    : ids;
  const shown = matches.slice(0, limit);
  async function queue(id: number) {
    let message = "Queued for the next completed scan";
    try {
      await request(id);
    } catch {
      message = "Unable to queue. Try again.";
    }
    setResults((previous) => ({ ...previous, [id]: message }));
  }
  return (
    <section className="offers">
      <p className="hint">
        Items that complete the most recipes on their own come first. The selling price needs a ×1
        listing.
      </p>
      <input
        aria-label="Item name or ID"
        placeholder="Name in cache or item ID"
        value={query}
        onChange={(e) => {
          setQuery(e.target.value);
          setLimit(15);
        }}
      />
      {term && !matches.length && <p>No cached match. Try an item ID.</p>}
      {shown.map((id) => (
        <article key={id}>
          <small>
            #{id} · unlocks {counts.get(id)?.unlocks ?? 0} recipes alone ·{" "}
            {counts.get(id)?.recipes ?? 0} affected
          </small>
          <h3>
            <ItemName itemId={id} lookup={names} />
          </h3>
          {rows
            .filter((row) => row.item_id === id)
            .map((row) => (
              <div className="purchase" key={key(row)}>
                <strong>
                  ×{row.lot_size} · {row.status}
                </strong>
                <small>
                  HDV{" "}
                  {row.scan
                    ? `${kamas(row.scan.price)} K · ${new Date(row.scan.seen_at).toLocaleString()}`
                    : "—"}
                  {!row.usable && " · excluded from calculations"}
                </small>
                <small>
                  Astrub {row.remote?.price ? kamas(row.remote.price) : "—"} K ·{" "}
                  {row.remote?.recorded_at
                    ? new Date(row.remote.recorded_at).toLocaleString()
                    : "Unknown date"}
                </small>
                {row.manual?.price && (
                  <small>Manual · {kamas(row.manual.price)} K · unverified</small>
                )}
              </div>
            ))}
          {checks
            .filter(
              (check) =>
                check.item_id === id &&
                check.price &&
                !rows.some((row) => row.item_id === id && row.lot_size === check.lot_size),
            )
            .map((check) => (
              <div className="purchase" key={check.source + check.lot_size}>
                ×{check.lot_size} · {check.source} · {kamas(check.price ?? 0)} K · unverified
                <small>
                  No recent scan ·{" "}
                  {check.recorded_at
                    ? new Date(check.recorded_at).toLocaleString()
                    : "Unknown date"}
                </small>
              </div>
            ))}
          <button className="chip" type="button" disabled={!id} onClick={() => void queue(id)}>
            Check Astrub
          </button>
          <small role="status">{results[id]}</small>
          <details>
            <summary>Manual Linux command</summary>
            <code>hdv-sniffer --manual {id} LOT TOTAL</code>
            <p>
              Replace LOT with 1, 10, 100 or 1000 and TOTAL with the full price. Rescan to verify.
            </p>
          </details>
        </article>
      ))}
      {matches.length > limit && (
        <button className="chip" type="button" onClick={() => setLimit(limit + 15)}>
          Show more
        </button>
      )}
    </section>
  );
}
