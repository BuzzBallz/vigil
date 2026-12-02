import { writeFileSync } from "node:fs";

import idl from "../../../docs/contracts/vigil.idl.json" with { type: "json" };
import { render } from "./render.ts";

writeFileSync(new URL("../src/generated.ts", import.meta.url), render(idl));
