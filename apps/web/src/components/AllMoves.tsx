import { useState } from "react";
import { type Move, type NameLookup, trusted } from "../moves";
import { MoveCard } from "./MoveCard";

/** The second page: every profitable move, each sized to the whole budget. */
export function AllMoves({ moves, names }: { moves: Move[]; names: NameLookup }) {
  const [everything, setEverything] = useState(false);
  const shown = everything ? moves : moves.filter(trusted);
  const hidden = moves.length - moves.filter(trusted).length;
  return (
    <section>
      <div className="toolbar">
        <button
          type="button"
          className={everything ? "chip toggle on" : "chip toggle"}
          aria-pressed={everything}
          onClick={() => setEverything(!everything)}
        >
          Show slow and unsure ({hidden})
        </button>
      </div>
      {shown.length === 0 ? (
        <p className="empty">
          Nothing here yet. Open items in the HDV, and click their price chart, with the sniffer on.
        </p>
      ) : (
        <ol aria-label="All moves">
          {shown.map((move) => (
            <MoveCard key={move.item_id} move={move} names={names} />
          ))}
        </ol>
      )}
    </section>
  );
}
