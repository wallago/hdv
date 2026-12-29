import type { Deal, Job } from "../market";
import { type Profile, professions } from "../profile";

/** Narrows the crafts to one of the player's professions, each with its number of options. */
export function ProfessionFilter({
  jobs,
  deals,
  value,
  onChange,
}: {
  jobs: Profile["jobs"];
  deals: Deal[];
  value: Job | null;
  onChange: (job: Job | null) => void;
}) {
  const known = professions.filter((job) => jobs[job]);
  if (known.length < 2) return null;
  const count = (job: Job) => deals.filter((deal) => deal.recipe?.job === job).length;
  return (
    <label className="filter">
      Profession
      <select
        value={value ?? ""}
        onChange={(event) =>
          onChange(known.find((job) => job === event.currentTarget.value) ?? null)
        }
      >
        <option value="">All · {deals.length}</option>
        {known.map((job) => (
          <option key={job} value={job}>
            {job} · {count(job)}
          </option>
        ))}
      </select>
    </label>
  );
}
