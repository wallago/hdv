import { useState } from "react";
import { kamas } from "../moves";
import { type Profile, professions } from "../profile";
import { MoneyInput } from "./MoneyInput";

export function PlayerProfile({
  profile,
  onSave,
}: {
  profile: Profile;
  onSave: (profile: Profile) => void;
}) {
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState<{ base: number | null; value: number | null } | null>(null);
  const wallet = draft && draft.base === profile.wallet ? draft.value : profile.wallet;
  const [reserve, setReserve] = useState<number | null>(profile.reserve);
  function toggle() {
    setDraft(null);
    setReserve(profile.reserve);
    setOpen(!open);
  }
  return (
    <div className="profile">
      <button type="button" aria-expanded={open} onClick={toggle}>
        Player settings {open ? "−" : "+"}
        <span>
          {profile.level !== null && `Lv. ${profile.level} · `}
          {profile.wallet === null ? "Set balance" : `${kamas(profile.wallet)} K`}
        </span>
      </button>
      {open && (
        <form
          onSubmit={(event) => {
            event.preventDefault();
            const fields = new FormData(event.currentTarget);
            const jobs: Profile["jobs"] = {};
            for (const name of professions) {
              if (fields.get(name)) jobs[name] = Number(fields.get(name));
            }
            onSave({
              wallet,
              reserve: reserve ?? 0,
              level: fields.get("level") ? Number(fields.get("level")) : null,
              jobs,
            });
            setOpen(false);
          }}
        >
          <label htmlFor="profile-wallet">
            Wallet (kamas)
            <MoneyInput
              id="profile-wallet"
              amount={wallet}
              onAmount={(value) => setDraft({ base: profile.wallet, value })}
              required
            />
          </label>
          <label htmlFor="profile-reserve">
            Keep aside
            <MoneyInput id="profile-reserve" amount={reserve} onAmount={setReserve} />
          </label>
          <p>Available to invest is your wallet minus the amount you keep aside.</p>
          <label>
            Character level
            <input
              name="level"
              type="number"
              inputMode="numeric"
              min={1}
              max={200}
              defaultValue={profile.level ?? ""}
              placeholder="1–200"
            />
          </label>
          <details>
            <summary>Profession levels ({Object.keys(profile.jobs).length})</summary>
            {professions.map((name) => (
              <label key={name}>
                {name}
                <input
                  name={name}
                  type="number"
                  inputMode="numeric"
                  min={1}
                  max={200}
                  defaultValue={profile.jobs[name] ?? ""}
                  placeholder="1–200"
                />
              </label>
            ))}
          </details>
          <p>
            Saved on this device. Crafts use profession levels. Character level does not limit
            resale moves.
          </p>
          <div className="buttons">
            <button type="submit">Save profile</button>
            <button type="button" onClick={() => setOpen(false)}>
              Cancel
            </button>
          </div>
        </form>
      )}
    </div>
  );
}
