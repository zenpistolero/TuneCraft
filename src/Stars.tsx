import type { MouseEvent } from "react";

/** Half-star rating. Values are 0–100 (20 per star, 10 per half star); null clears it. */
export function Stars({
  value,
  onChange,
  disabled,
}: {
  value: number | null;
  onChange: (v: number | null) => void;
  disabled?: boolean;
}) {
  const v = value ?? 0;
  const pick = (i: number, e: MouseEvent<HTMLSpanElement>) => {
    if (disabled) return;
    e.stopPropagation();
    const r = e.currentTarget.getBoundingClientRect();
    const half = e.clientX - r.left < r.width / 2;
    const next = i * 20 - (half ? 10 : 0);
    onChange(next === v ? null : next);
  };
  return (
    <span
      className={"stars" + (disabled ? " is-disabled" : "")}
      onDoubleClick={(e) => e.stopPropagation()}
    >
      {[1, 2, 3, 4, 5].map((i) => (
        <span
          key={i}
          className={"star " + (v >= i * 20 ? "full" : v >= i * 20 - 10 ? "half" : "empty")}
          onClick={(e) => pick(i, e)}
        >
          ★
        </span>
      ))}
    </span>
  );
}
