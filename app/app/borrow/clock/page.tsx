import { redirect } from "next/navigation";

/** The clock is the home page. */
export default function Clock(): never {
  redirect("/app");
}
