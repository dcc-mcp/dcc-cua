# Exact browser tab activation

`browser_activate_tab` selects one previously observed tab without navigating
or reloading its document. It requires an exact window session, a task grant
for `browser_activate_tab`, the independent `browser_activate_tab` browser
action scoped to the exact origin, and the latest `semantic_v2` snapshot ID for
that same target and tab. The driver revalidates process, window, endpoint,
tab and snapshot document before dispatch. It rechecks the tab and document
after dispatch and observes visibility in an isolated execution context.

If the window is minimized, use the separately authorized exact-window
`change_window_state` operation `restore_activate`, and take fresh browser
observations before selecting the tab. The Host checks exact-window foreground
and visibility both before and after activation. Activation consumes prior
browser observation evidence; take a new snapshot before input.

Prefer one task for a window throughout the sequence. During isolated Windows
testing, two simultaneous tasks bound to the same window coincided with loss
of foreground during browser binding; stopping the second task avoided that
observed failure. The underlying foreground owner was not identified, so this
is a practical constraint rather than a proven overlay diagnosis.

An unverified or interrupted dispatch is not a successful activation and must
not be blindly retried. Obtain a fresh exact-target observation, then decide
whether a new authorized action is needed. Browser navigation remains a
separate operation; it must never be used merely to switch tabs.

This candidate also requires the matching Driver-side `browser_activate_tab`
implementation. Local path patches are suitable only for isolated testing;
shipping requires a reviewed, immutable Driver revision and a matching
workspace dependency lock before building the release artifact.

The existing workspace Driver pin predates this method. Do not ship a build
from the ordinary workspace dependency configuration until the matching Driver
revision is available to consumers and the pin and lockfile have been updated
together. The isolated development build used an explicit local path override;
that override and its generated lockfile are not a portable release contract.
