import { useState } from "react";
import { kamas } from "../moves";

export function MoneyInput({
  amount,
  id,
  onAmount,
  label,
  required = false,
}: {
  amount: number | null;
  id?: string;
  onAmount: (amount: number | null) => void;
  label?: string;
  required?: boolean;
}) {
  const [editing, setEditing] = useState(false);
  return (
    <input
      type="text"
      id={id}
      inputMode="numeric"
      aria-label={label}
      placeholder={label ?? "0"}
      required={required}
      value={amount === null ? "" : editing ? String(amount) : kamas(amount)}
      onFocus={() => setEditing(true)}
      onBlur={() => setEditing(false)}
      onChange={(event) => {
        const digits = event.target.value.replace(/[.\s]/g, "");
        if (/^\d*$/.test(digits) && Number.isSafeInteger(Number(digits)))
          onAmount(digits ? Number(digits) : null);
      }}
    />
  );
}
