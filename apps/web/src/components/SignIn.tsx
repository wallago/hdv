import { type FormEvent, useState } from "react";

/** Email and password form; `onSignIn` resolves to an error, or `null`. */
export function SignIn({
  onSignIn,
}: {
  onSignIn: (email: string, password: string) => Promise<string | null>;
}) {
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    setBusy(true);
    setError(await onSignIn(String(form.get("email") ?? ""), String(form.get("password") ?? "")));
    setBusy(false);
  }

  return (
    <form className="panel" onSubmit={submit}>
      <h2>Sign in</h2>
      <label>
        Email
        <input name="email" type="email" autoComplete="email" required />
      </label>
      <label>
        Password
        <input name="password" type="password" autoComplete="current-password" required />
      </label>
      {error !== null && (
        <p className="status error" role="alert">
          {error}
        </p>
      )}
      <div className="buttons">
        <span className="grow" />
        <button type="submit" className="primary" disabled={busy}>
          Sign in
        </button>
      </div>
    </form>
  );
}
