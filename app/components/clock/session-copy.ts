import type { Session } from "@vigil/client";

export const SESSION_COPY: Readonly<
  Record<Session, { readonly title: string; readonly detail: string; readonly hours: string }>
> = {
  OPEN: {
    title: "Market open",
    detail:
      "The stock token can be sold with its deepest market, and its perp is externally priced.",
    hours: "09:30 to the close",
  },
  EXTENDED: {
    title: "Extended hours",
    detail: "The token sells thinly. Its perp is still externally priced, so it can be hedged.",
    hours: "04:00 to 09:30, and after the close to 20:00",
  },
  NIGHT: {
    title: "Night",
    detail: "The token sells thinly. Its perp is still externally priced, so it can be hedged.",
    hours: "20:00 to 04:00",
  },
  WEEKEND: {
    title: "Weekend",
    detail:
      "The token sells thinly and Phoenix prices the perp internally, inside a band. A hedge has to be in place before this starts.",
    hours: "Closed days, from 20:00 the evening before",
  },
};
