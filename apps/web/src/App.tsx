import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { supabaseBackend } from "./backend";
import { ItemName } from "./components/ItemName";
import { Offers, Verify } from "./components/Offers";
import { Pager } from "./components/Pager";
import { ProfessionFilter } from "./components/ProfessionFilter";
import { Settings, saveChoice, savedChoice } from "./components/Settings";
import { SignIn } from "./components/SignIn";
import { itemNames } from "./item-names";
import {
  calculate,
  catalogue,
  type Deal,
  demand,
  evidence,
  type Job,
  type Recipe,
  rank,
  type Snapshot,
} from "./market";
import { type Backend, kamas, type NameLookup } from "./moves";
import { availableBudget, professions } from "./profile";

export function App({ backend, names }: { backend?: Backend; names?: NameLookup }) {
  const api = useMemo(() => backend ?? supabaseBackend(), [backend]);
  const lookup = useMemo(() => names ?? itemNames(), [names]);
  const [signed, setSigned] = useState<boolean | null>(null);
  useEffect(() => {
    api.signedIn().then(setSigned);
    return api.onAuthChange(setSigned);
  }, [api]);
  return (
    <>
      <header>
        <h1 className="title">HDV · Draconiros</h1>
        {signed && (
          <nav>
            <button type="button" onClick={() => api.signOut()}>
              Sign out
            </button>
          </nav>
        )}
      </header>
      {signed === false && (
        <main className="single">
          <SignIn onSignIn={api.signIn.bind(api)} />
        </main>
      )}
      {signed && <Dashboard api={api} names={lookup} />}
    </>
  );
}

/** A time of day, with the date in front when it isn't today. */
function clock(time: number, seconds = false): string {
  const at = new Date(time);
  const day = at.toDateString() === new Date().toDateString() ? "" : `${at.toLocaleDateString()} `;
  const two = (value: number) => String(value).padStart(2, "0");
  const minutes = `${two(at.getHours())}:${two(at.getMinutes())}`;
  return `${day}${minutes}${seconds ? `:${two(at.getSeconds())}` : ""}`;
}

/** When the latest price in `snapshot` was seen, by a scan or on Astrub. */
function newestPrice(snapshot: Snapshot | null): string {
  const times = [
    ...(snapshot?.local ?? []).map((row) => Date.parse(row.seen_at)),
    ...(snapshot?.checks ?? []).map((row) => Date.parse(row.recorded_at ?? "")),
  ].filter(Number.isFinite);
  const latest = times.reduce((a, b) => Math.max(a, b), 0);
  return latest ? clock(latest) : "none";
}

function Dashboard({ api, names }: { api: Backend; names: NameLookup }) {
  const [profile, setProfile] = useState(savedChoice);
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null);
  const [error, setError] = useState(false);
  const [recipes, setRecipes] = useState<Recipe[]>([]);
  const [notice, setNotice] = useState("");
  const [now, setNow] = useState(Date.now);
  const [checked, setChecked] = useState(0);
  const [verifiedOnly, setVerifiedOnly] = useState(false);
  const [picked, setPicked] = useState<Job | null>(null);
  const request = useRef(0);
  const refresh = useCallback(async () => {
    const token = ++request.current;
    try {
      const data = await api.snapshot();
      if (token !== request.current) return;
      setSnapshot(data);
      setNow(Date.now());
      setChecked(Date.now());
      setError(false);
    } catch {
      if (token === request.current) setError(true);
    }
  }, [api]);
  useEffect(() => {
    void refresh();
    const timer = setInterval(() => setNow(Date.now()), 60000);
    return () => {
      clearInterval(timer);
      request.current++;
    };
  }, [refresh]);
  const jobs = profile.jobs;
  useEffect(() => {
    const controller = new AbortController();
    setRecipes([]);
    async function load() {
      const failed: string[] = [];
      for (const job of professions) {
        const level = jobs[job];
        if (!level) continue;
        setNotice(`Loading ${job}…`);
        try {
          const rows = await catalogue(job, level, controller.signal);
          if (controller.signal.aborted) return;
          setRecipes((current) => current.concat(rows));
        } catch {
          if (controller.signal.aborted) return;
          failed.push(job);
        }
      }
      setNotice(failed.length ? `Unavailable recipes · ${failed.join(", ")}` : "");
    }
    void load();
    return () => controller.abort();
  }, [jobs]);
  const budget = availableBudget(profile);
  const [sort, setSort] = useState("Daily profit");
  const [cap, setCap] = useState("");
  const maximum = cap ? Math.max(0, Math.min(budget, Number(cap))) : budget;
  function ordered(deals: Deal[]) {
    const list = [...deals];
    if (sort === "Net profit") return list.sort((a, b) => b.profit - a.profit);
    if (sort === "ROI") return list.sort((a, b) => b.roi - a.roi);
    if (sort === "Sale time")
      return list.sort((a, b) => (a.days ?? Infinity) - (b.days ?? Infinity));
    if (sort === "Capital") return list.sort((a, b) => a.cost + a.fee - b.cost - b.fee);
    return list.sort(rank);
  }
  const rows = useMemo(() => (snapshot ? evidence(snapshot, now) : []), [snapshot, now]);
  const result = useMemo(
    () => calculate(rows, recipes, profile, maximum, !verifiedOnly),
    [rows, recipes, profile, maximum, verifiedOnly],
  );
  // A profession taken out of the settings no longer filters anything.
  const job = picked && jobs[picked] ? picked : null;
  // Only the Crafts page is filtered: Verify keeps every missing price.
  const crafts = useMemo(() => {
    if (!job) return result;
    const own = recipes.filter((recipe) => recipe.job === job);
    return calculate(rows, own, profile, maximum, !verifiedOnly);
  }, [result, job, rows, recipes, profile, maximum, verifiedOnly]);
  const newest = useMemo(() => newestPrice(snapshot), [snapshot]);
  const message = error
    ? "Could not load scans. Pull down to retry."
    : !snapshot
      ? "Loading scan…"
      : profile.wallet === null
        ? "Set your wallet in Player settings to see affordable options."
        : !budget
          ? "No kamas available. Check wallet and reserve."
          : null;
  const all = ordered([...result.crafts, ...result.splits]);
  const top = all.find((d) => demand(d.sale.soldPerDay) !== "Forbidden");
  const verified = rows.filter((row) => row.usable && row.status === "Verified").length;
  return (
    <Pager
      onRefresh={refresh}
      pages={[
        {
          title: "Overview",
          content: (
            <>
              <div className="balance">
                <small>Available capital</small>
                <strong>
                  {profile.wallet === null
                    ? "Set wallet in Profile"
                    : `${kamas(budget)} K available`}
                </strong>
                <span>
                  Wallet {kamas(profile.wallet ?? 0)} K · Reserve {kamas(profile.reserve)} K
                </span>
              </div>
              {notice && <p role="status">{notice}</p>}
              {message ? (
                <p>{message}</p>
              ) : top ? (
                <section className="offers featured">
                  <h2>Top opportunity · {sort}</h2>
                  <article>
                    <small>
                      {top.recipe?.job ?? "Split lot"} ·{" "}
                      {top.verified ? "Verified" : "Check prices in game"}
                    </small>
                    <h3>
                      {top.recipe?.name ?? <ItemName itemId={top.sale.item_id} lookup={names} />} ·{" "}
                      {top.listings} × {top.sale.lot_size}
                    </h3>
                    <strong className="gain">+{kamas(top.profit)} K net</strong>
                    <p>
                      {kamas(top.cost + top.fee)} K required · {(top.roi * 100).toFixed(1)}% ROI
                    </p>
                    <strong data-demand={demand(top.sale.soldPerDay)}>
                      {demand(top.sale.soldPerDay)} demand
                    </strong>
                    {top.sale.soldPerDay !== null && (
                      <small>
                        {top.sale.soldPerDay.toLocaleString("en-US", { maximumFractionDigits: 2 })}{" "}
                        units/day ·{" "}
                        {top.days !== null && top.days <= 1
                          ? "Within a day"
                          : `About ${Math.ceil(top.days ?? 0)} days`}{" "}
                        to sell
                      </small>
                    )}
                    <details>
                      <summary>View trading plan</summary>
                      {top.buys.map(({ offer, count }) => (
                        <div className="purchase" key={`${offer.item_id}/${offer.lot_size}`}>
                          Buy {count} × {offer.lot_size}{" "}
                          <ItemName itemId={offer.item_id} lookup={names} /> at {kamas(offer.price)}{" "}
                          K per lot · {offer.status}
                        </div>
                      ))}
                      <p>
                        List {top.listings} × {top.sale.lot_size} at {kamas(top.price)} K each ·{" "}
                        {top.sale.status}
                      </p>
                      <small>Fees {kamas(top.fee)} K · Assumes every listing sells.</small>
                    </details>
                  </article>
                </section>
              ) : (
                <p>No eligible opportunity. Check filters and missing prices in Verify.</p>
              )}
              <h2>Market coverage</h2>
              {snapshot && !error && (
                <p className="coverage">
                  {verified} verified · {result.stats.lots} usable lot prices · {result.stats.items}{" "}
                  items
                  <br />
                  Checked at {clock(checked, true)} · newest price {newest}
                </p>
              )}

              <p className="hint">
                Demand uses units sold per day across the HDV over seven days. Sale times assume you
                capture 20% of sales. Estimates can use prices up to seven days old.
              </p>
            </>
          ),
        },

        {
          title: "Crafts",
          content: (
            <>
              {notice && <p role="status">{notice}</p>}
              {!Object.keys(jobs).length ? (
                <p className="empty">
                  Add profession levels in Player settings to load your recipes.
                </p>
              ) : message ? (
                <p>{message}</p>
              ) : (
                <>
                  <ProfessionFilter
                    jobs={jobs}
                    deals={result.crafts}
                    value={job}
                    onChange={setPicked}
                  />
                  <Offers
                    key={job}
                    names={names}
                    deals={ordered(crafts.crafts)}
                    counts={crafts.stats.crafts}
                    kind="crafts"
                    verifiedOnly={verifiedOnly}
                  />
                </>
              )}
            </>
          ),
        },
        {
          title: "Split lots",
          content: message ? (
            <p>{message}</p>
          ) : (
            <Offers
              names={names}
              deals={ordered(result.splits)}
              counts={result.stats.splits}
              kind="splits"
              verifiedOnly={verifiedOnly}
            />
          ),
        },
        {
          title: "Verify",
          content: error ? (
            <p>{message}</p>
          ) : (
            <Verify
              rows={rows}
              checks={snapshot?.checks ?? []}
              missing={result.missing}
              names={names}
              request={api.requestCheck}
            />
          ),
        },
        {
          title: "Profile",
          content: (
            <Settings
              profile={profile}
              onChange={(value) => {
                saveChoice(value);
                setProfile(value);
              }}
            />
          ),
        },
      ]}
    >
      <div className="controls">
        <select
          aria-label="Sort opportunities"
          value={sort}
          onChange={(e) => setSort(e.target.value)}
        >
          {["Daily profit", "Net profit", "Sale time", "ROI", "Capital"].map((value) => (
            <option key={value}>{value}</option>
          ))}
        </select>
        <input
          aria-label="Maximum capital"
          placeholder="Max K"
          type="number"
          min="0"
          inputMode="numeric"
          value={cap}
          onChange={(e) => setCap(e.target.value)}
        />
        <label className="include">
          <input
            type="checkbox"
            checked={verifiedOnly}
            onChange={(e) => setVerifiedOnly(e.target.checked)}
          />
          <span>
            Verified<span className="sr-only"> prices only (under 6h)</span>
          </span>
        </label>
      </div>
    </Pager>
  );
}
