import type { ReactNode } from "react";

/** The small parts a ticket's forms are made of: on the Borrow terminal and on the Lend page. */

export function Segments<T extends string>({
  label,
  options,
  value,
  onChange,
}: {
  readonly label: string;
  readonly options: readonly (readonly [T, string])[];
  readonly value: T;
  readonly onChange: (value: T) => void;
}): ReactNode {
  return (
    <div className="switch desk-segments" role="group" aria-label={label}>
      {options.map(([id, name]) => (
        <button
          key={id}
          type="button"
          aria-pressed={value === id}
          data-option={id}
          onClick={() => {
            onChange(id);
          }}
        >
          {name}
        </button>
      ))}
    </div>
  );
}

export function Amount({
  label,
  unit,
  value,
  onChange,
  onMax,
  disabled,
}: {
  readonly label: string;
  readonly unit: string;
  readonly value: string;
  readonly onChange: (value: string) => void;
  readonly onMax?: (() => void) | undefined;
  readonly disabled: boolean;
}): ReactNode {
  return (
    <label className="desk-amount">
      <span className="desk-amount-label">{label}</span>
      <span className="desk-amount-field">
        <input
          value={value}
          inputMode="decimal"
          placeholder="0"
          autoComplete="off"
          disabled={disabled}
          onChange={(event) => {
            onChange(event.target.value);
          }}
        />
        <span className="desk-unit">{unit}</span>
        {onMax !== undefined && (
          <button type="button" className="desk-max" disabled={disabled} onClick={onMax}>
            Max
          </button>
        )}
      </span>
    </label>
  );
}

/** Says why the button under it is off; keeps its height so nothing moves when it speaks. */
export const Reason = ({ text }: { readonly text: string | null }): ReactNode => (
  <p className="desk-reason" role="note">
    {text}
  </p>
);

export const Row = ({
  label,
  value,
  sub,
}: {
  readonly label: string;
  readonly value: ReactNode;
  /** A second line under the value, as wide as the row: a detail too long to sit beside it. */
  readonly sub?: ReactNode;
}): ReactNode => (
  <div className="row">
    <dt>{label}</dt>
    <dd>{value}</dd>
    {sub === undefined || sub === null ? null : <dd className="row-sub">{sub}</dd>}
  </div>
);

/** A decimal string of `raw` units with `decimals` decimals, as a field takes it back. */
export function plainAmount(raw: bigint, decimals: number): string {
  const unit = 10n ** BigInt(decimals);
  const fraction = (raw % unit).toString().padStart(decimals, "0").replace(/0+$/, "");
  return fraction === "" ? (raw / unit).toString() : `${(raw / unit).toString()}.${fraction}`;
}
