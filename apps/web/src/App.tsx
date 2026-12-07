import { useEffect, useMemo, useState } from "react";
import { supabaseBackend } from "./backend";
import { Deals } from "./components/Deals";
import { SignIn } from "./components/SignIn";
import type { Backend, NameLookup } from "./deals";
import { dofusdudeNames } from "./item-names";

/** The page: the sign-in form, then the deals once signed in. */
export function App({ backend, names }: { backend?: Backend; names?: NameLookup }) {
  const api = useMemo(() => backend ?? supabaseBackend(), [backend]);
  const lookup = useMemo(() => names ?? dofusdudeNames(), [names]);
  const [signedIn, setSignedIn] = useState<boolean | null>(null);

  useEffect(() => {
    api.signedIn().then(setSignedIn);
    return api.onAuthChange(setSignedIn);
  }, [api]);

  const load = useMemo(() => api.deals.bind(api), [api]);

  return (
    <main>
      <header>
        <h1>HDV deals</h1>
        {signedIn && (
          <button type="button" onClick={() => api.signOut()}>
            Sign out
          </button>
        )}
      </header>
      {signedIn === false && <SignIn onSignIn={api.signIn.bind(api)} />}
      {signedIn && <Deals load={load} names={lookup} />}
    </main>
  );
}
