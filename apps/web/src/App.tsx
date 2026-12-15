import { type ReactNode, useCallback, useEffect, useMemo, useState } from "react";
import { supabaseBackend } from "./backend";
import { AllMoves } from "./components/AllMoves";
import { BestMove } from "./components/BestMove";
import { Pager } from "./components/Pager";
import { type Choice, Settings, saveChoice, savedChoice } from "./components/Settings";
import { SignIn } from "./components/SignIn";
import { itemNames } from "./item-names";
import type { Backend, Move, NameLookup } from "./moves";

/**
 * The app: the sign-in form, then two pages once signed in: the best move
 * for the budget, and every move.
 */
export function App({ backend, names }: { backend?: Backend; names?: NameLookup }) {
  const api = useMemo(() => backend ?? supabaseBackend(), [backend]);
  const lookup = useMemo(() => names ?? itemNames(), [names]);
  const [signedIn, setSignedIn] = useState<boolean | null>(null);
  const [choice, setChoice] = useState(savedChoice);
  const [moves, setMoves] = useState<Move[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    api.signedIn().then(setSignedIn);
    return api.onAuthChange(setSignedIn);
  }, [api]);

  const refresh = useCallback(() => {
    setError(null);
    return api
      .moves(choice.budget, choice.strategy, choice.maxHours)
      .then(setMoves)
      .catch((reason: unknown) => setError(reason instanceof Error ? reason.message : "Failed"));
  }, [api, choice]);

  useEffect(() => {
    if (signedIn) {
      void refresh();
    }
  }, [signedIn, refresh]);

  const choose = (next: Choice) => {
    setChoice(next);
    saveChoice(next);
  };

  const body = (page: (moves: Move[]) => ReactNode) => {
    if (error !== null) {
      return (
        <p className="status error" role="alert">
          {error}
        </p>
      );
    }
    return moves === null ? <p className="empty">Loading…</p> : page(moves);
  };

  return (
    <>
      <header>
        <h1 className="title">HDV moves</h1>
        {signedIn && (
          <nav>
            <button type="button" onClick={() => void refresh()}>
              Refresh
            </button>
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
        <>
          <Settings choice={choice} onChange={choose} />
          <Pager
            onRefresh={refresh}
            pages={[
              {
                title: "Best move",
                content: body((all) => (
                  <BestMove moves={all} budget={choice.budget} names={lookup} />
                )),
              },
              {
                title: "All moves",
                content: body((all) => <AllMoves moves={all} names={lookup} />),
              },
            ]}
          />
        </>
      )}
    </>
  );
}
