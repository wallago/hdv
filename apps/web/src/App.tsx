import { useEffect, useMemo, useState } from "react";
import { supabaseBackend } from "./backend";
import { Deals } from "./components/Deals";
import { Movers } from "./components/Movers";
import { SignIn } from "./components/SignIn";
import type { Backend, NameLookup } from "./deals";
import { itemNames } from "./item-names";

/** The page: the sign-in form, then the deals and market movers once signed in. */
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
      <main>
        {signedIn === false && <SignIn onSignIn={api.signIn.bind(api)} />}
        {signedIn && (
          <>
            <Deals load={load} names={lookup} />
            <Movers load={loadMovers} names={lookup} />
          </>
        )}
      </main>
    </>
  );
}
