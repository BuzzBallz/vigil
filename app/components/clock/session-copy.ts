import type { Session } from "@vigil/client";

export const SESSION_COPY: Readonly<
  Record<
    Session,
    {
      readonly name: string;
      readonly title: string;
      readonly line: string;
      readonly hours: string;
    }
  >
> = {
  OPEN: {
    name: "Open",
    title: "Market open",
    line: "Your stock can be sold right now.",
    hours: "09:30 to the close",
  },
  EXTENDED: {
    name: "Extended",
    title: "Extended hours",
    line: "The stock still sells, thinly.",
    hours: "04:00 to 09:30, and after the close to 20:00",
  },
  NIGHT: {
    name: "Night",
    title: "Lamp's on",
    line: "The stock sells thinly. Its perp can still hedge it.",
    hours: "20:00 to 04:00",
  },
  WEEKEND: {
    name: "Weekend",
    title: "Weekend watch",
    line: "Market closed. Hedges had to be in place before.",
    hours: "Closed days, from 20:00 the evening before",
  },
};
