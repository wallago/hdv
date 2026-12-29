import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { supabaseBackend } from "./backend";
import { Offers, Verify } from "./components/Offers";
import { Pager } from "./components/Pager";
import { ProfessionFilter } from "./components/ProfessionFilter";
import { Settings, saveChoice, savedChoice } from "./components/Settings";
import { SignIn } from "./components/SignIn";
import { itemNames } from "./item-names";
import { calculate, catalogue, evidence, type Job, type Recipe, type Snapshot } from "./market";
import type { Backend, NameLookup } from "./moves";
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
  const rows = useMemo(() => (snapshot ? evidence(snapshot, now) : []), [snapshot, now]);
  const result = useMemo(
    () => calculate(rows, recipes, profile, budget, !verifiedOnly),
    [rows, recipes, profile, budget, verifiedOnly],
  );
  // A profession taken out of the settings no longer filters anything.
  const job = picked && jobs[picked] ? picked : null;
  // Only the Crafts page is filtered: Verify keeps every missing price.
  const crafts = useMemo(() => {
    if (!job) return result;
    const own = recipes.filter((recipe) => recipe.job === job);
    return calculate(rows, own, profile, budget, !verifiedOnly);
  }, [result, job, rows, recipes, profile, budget, verifiedOnly]);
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
  return (
    <Pager
      onRefresh={refresh}
      pages={[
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
                    deals={crafts.crafts}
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
              deals={result.splits}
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
      ]}
    >
      <Settings
        profile={profile}
        onChange={(value) => {
          saveChoice(value);
          setProfile(value);
        }}
      />
      <label className="include">
        <input
          type="checkbox"
          checked={verifiedOnly}
          onChange={(e) => setVerifiedOnly(e.target.checked)}
        />
        Verified prices only (under 6h)
      </label>
      {snapshot && !error && (
        <p className="coverage">
          {result.stats.lots} usable lot prices · {result.stats.items} items
          <br />
          Checked at {clock(checked, true)} · newest price {newest}
        </p>
      )}
    </Pager>
  );
}
