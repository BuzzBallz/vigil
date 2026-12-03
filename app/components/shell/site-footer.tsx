import type { ReactNode } from "react";

export function SiteFooter(): ReactNode {
  return (
    <footer className="site-footer">
      <div className="bar">
        <p>
          Not available in the US, Canada or UK. Pool capped and allowlisted. Unaudited.{" "}
          <button type="button" className="link" popoverTarget="legal">
            Details
          </button>
        </p>
        <div id="legal" popover="auto" className="panel">
          <h2>Who this is not for</h2>
          <p>
            Not offered to residents of the United States, Canada or the United Kingdom (Phoenix).
            The token issuers add their own exclusions: Backpack also excludes Japan and the United
            Arab Emirates, Ondo excludes Canada and a sanctions list, and all three issuers exclude
            the United States.
          </p>
          <p>The pool is allowlisted and capped by the program. The code is not audited.</p>
          <button type="button" popoverTarget="legal" popoverTargetAction="hide">
            Close
          </button>
        </div>
      </div>
    </footer>
  );
}
