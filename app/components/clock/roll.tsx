import type { ReactNode } from "react";

const DIGITS = "0123456789";

/** A figure whose digits roll to their new value. Screen readers get the plain text. */
export function Roll({ text }: { readonly text: string }): ReactNode {
  return (
    <span className="roll">
      <span className="sr-only">{text}</span>
      <span aria-hidden="true">
        {Array.from(text).map((character, index) => {
          // Keyed from the right, so a digit keeps its column when the figure grows.
          const key = text.length - index;
          return DIGITS.includes(character) ? (
            <span key={key} className="roll-column">
              <span style={{ transform: `translateY(-${String(Number(character) * 10)}%)` }}>
                {Array.from(DIGITS).map((digit) => (
                  <span key={digit}>{digit}</span>
                ))}
              </span>
            </span>
          ) : (
            <span key={key}>{character}</span>
          );
        })}
      </span>
    </span>
  );
}
