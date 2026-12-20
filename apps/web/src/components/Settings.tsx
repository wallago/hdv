import { kamas } from "../moves";
import { availableBudget, emptyProfile, type Profile, readProfile } from "../profile";
import { PlayerProfile } from "./PlayerProfile";

const STORAGE_KEY = "hdv.choice";

export function savedChoice(): Profile {
  try {
    const saved = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "null");
    return readProfile(saved?.profile);
  } catch {
    return emptyProfile;
  }
}

export function saveChoice(profile: Profile) {
  localStorage.setItem(STORAGE_KEY, JSON.stringify({ profile }));
}

export function Settings({
  profile,
  onChange,
}: {
  profile: Profile;
  onChange: (profile: Profile) => void;
}) {
  return (
    <section className="settings" aria-label="Settings">
      <PlayerProfile profile={profile} onSave={onChange} />
      {profile.wallet !== null && (
        <p className="available">Available to invest · {kamas(availableBudget(profile))} K</p>
      )}
    </section>
  );
}
