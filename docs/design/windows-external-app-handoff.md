# Windows Chromium External-App Handoff Contract

Issue reference: [#530](https://github.com/dcc-mcp/dcc-cua/issues/530).

## Protocol & Safety Boundary (`dcc_cua_protocol::external_app_handoff`)

The external-app handoff state machine separates four distinct phases so a web click never masquerades as verified native delivery:

1. **Web click delivered**: DOM/browser action bound to `(connection_id, session_id, browser_process_id, browser_window_handle, fixture_origin, uri_scheme)`.
2. **Native prompt observed**: exact-window native observation of Chromium's external protocol confirmation (`en-US` and `zh-CN` classification without retaining raw titles or prompt text), bound to a monotonic `observation_generation`.
3. **Confirmation dispatched**: gated on `ConsentState::Granted`, clear or runtime-yielded overlay (`OverlayState::Clear | RuntimeOverlayYielded`, rejecting `ForeignOccluder`), expected handler identity & SHA-256 (`HandlerMissing`, `HandlerIdentityMismatch`), and matching process integrity (`ProcessIntegrityLevel::matches_ordinary`). All refusals emit zero additional input (`additional_input_sent: false`). Operator intervention can resume only with a strictly newer `observation_generation`.
4. **Delivery outcome**: distinguishes `ConfirmedColdLaunch`, `ConfirmedWarmInstance`, and `UnresolvedInferred` (when no independent handler acknowledgement proves delivery). Once confirmation is dispatched, further clicks and confirmations are refused even while an acknowledgement is missing. A pending launch returns `ConfirmationPending`. A matching delayed acknowledgement can still resolve it. Later incomplete observations cannot erase confirmed delivery. A retry after confirmation of delivery returns `AlreadyDelivered` (`retry_blocked_after_confirmation: true`).

## Redaction Contract

`ExternalAppHandoffReceipt` and `ExternalAppHandoffErrorSummary` are constructed exclusively from allowlisted status, phase, integrity, consent, locale, and numeric fields. Host names, user names, machine paths, native window titles, full callback URIs and query parameters, secrets, and raw screenshots are excluded by construction and verified via seeded redaction regression tests.
