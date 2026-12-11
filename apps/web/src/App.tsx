import { useEffect, useMemo, useState } from "react";
import { supabaseBackend } from "./backend";
import { Deals } from "./components/Deals";
import { Invest } from "./components/Invest";
import { Movers } from "./components/Movers";
import { Pager } from "./components/Pager";
import { SignIn } from "./components/SignIn";
import type { Backend, NameLookup } from "./deals";
import { itemNames } from "./item-names";

/**
 * The app: the sign-in form, then three pages to swipe between once signed
 * in: what to invest in, every deal, and the market movers.
 */
export function App({ backend, names }: { backend?: Backend; names?: NameLookup }) {
  const api = useMemo(() => backend ?? supabaseBackend(), [backend]);
  const lookup = useMemo(() => names ?? itemNames(), [names]);
  const [signedIn, setSignedIn] = useState<boolean | null>(null);

  useEffect(() => {
    api.signedIn().then(setSignedIn);
    return api.onAuthChange(setSignedIn);
  }, [api]);

  const load = useMemo(() => api.deals.bind(api), [api]);
  const loadMovers = useMemo(() => api.movers.bind(api), [api]);

  return (
    <>
      <header>
        <h1 className="title">HDV deals</h1>
        {signedIn && (
          <nav>
            <button type="button" onClick={() => api.signOut()}>
              Sign out
            </button>
          </nav>
        )}
      </header>
      {signedIn === false && (
        <main className="single">
          <SignIn onSignIn={api.signIn.bind(api)} />
        </main>
      )}
      {signedIn && (
        <Pager
          pages={[
            { title: "Invest", content: <Invest load={load} names={lookup} /> },
            { title: "Deals", content: <Deals load={load} names={lookup} /> },
            { title: "Movers", content: <Movers load={loadMovers} names={lookup} /> },
          ]}
        />
      )}
    </>
  );
}
