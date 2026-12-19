import { useState } from "react";
import { kamas } from "../moves";
import { type Profile, professions } from "../profile";

export function PlayerProfile({
  profile,
  onSave,
}: {
  profile: Profile;
  onSave: (profile: Profile) => void;
}) {
  const [open, setOpen] = useState(false);
  return (
    <div className="profile">
      <button type="button" aria-expanded={open} onClick={() => setOpen(!open)}>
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
              wallet: fields.get("wallet") ? Number(fields.get("wallet")) : null,
              reserve: Number(fields.get("reserve")),
              level: fields.get("level") ? Number(fields.get("level")) : null,
              jobs,
            });
            setOpen(false);
          }}
        >
          <label>
            Wallet (kamas)
            <input
              name="wallet"
              type="number"
              inputMode="numeric"
              min={0}
              max={Number.MAX_SAFE_INTEGER}
              defaultValue={profile.wallet ?? ""}
              placeholder="Optional"
            />
          </label>
          <label>
            Keep aside
            <input
              name="reserve"
              type="number"
              inputMode="numeric"
              min={0}
              max={Number.MAX_SAFE_INTEGER}
              defaultValue={profile.reserve}
            />
          </label>
          <p>
            Leave the wallet blank to use only your investment budget. The reserve applies to your
            wallet.
          </p>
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
