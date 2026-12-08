# What Phoenix accepts as collateral, read on 8 Dec 2026

Labels: **[E]** executed, **[R]** read on a primary source.

`assets.json` is the answer of Phoenix's public collateral registry,
`GET https://perp-api.phoenix.trade/v1/collateral/assets`, read once on 8 Dec 2026 at 12:40 UTC, at slot
478,995,233 [E]. Nothing was signed or sent. Its SHA-256 is
`88fc0fea69799b549e45756e57cf147378391bbf8100eb8b24d45e365490a2c5`.

| Asset | Priced from | Margin discount | Active |
|---|---|---|---|
| USDC | face value | none (the settlement asset) | yes |
| SOL | the SOL perp's index | 20% | yes |
| cbBTC | the BTC perp's index | 20% | yes |
| hSOL | its own spot oracle | 20% | yes |
| wETH | the ETH perp's index | 25% | yes |
| wHYPE | the HYPE perp's index | 35% | yes |
| JitoSOL | its own spot oracle | 20% | yes |

The registry lists USDC and 6 spot collateral assets, all of them crypto assets, and no tokenized stock [E].
Each spot asset has one margin discount, between 20% and 35%: its minimum and its maximum are equal [E]. Phoenix's
documentation says perps settle profit, funding and fees in USDC, and that a spot asset adds "a risk-adjusted USDC
value" to the account's health (`docs.phoenix.trade`, the Collateral page, read the same day) [R].

The README's sentence on what Phoenix takes as collateral rests on this file. The registry is live: Phoenix can
add an asset at any time, and the file says only what the registry held at that slot.
