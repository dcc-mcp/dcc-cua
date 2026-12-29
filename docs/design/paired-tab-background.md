# Paired tabs and focus

An inactive paired tab can supply a document snapshot. Keep the tab inactive
when a read is sufficient. For a mutation, ask the user to bring it forward
or use a separately authorized activation and take a fresh snapshot. A
refusal never authorizes a retry or a tab switch.

The extension checks the active tab and focused window in the background
worker. A page reporting focus through CDP cannot change this browser-level
decision. Navigation checks the same condition before invalidating the
document or dispatching the URL. File upload also checks it before sending
the command to the page, including when a hidden file input is involved.

## Inactive-tab behavior

The table describes the shared extension code. Chrome and Edge can opt into
the enhanced build for a granted origin. Firefox has no debugger-based focus
emulation in this integration.

| Request | Chrome and Edge, normal | Chrome and Edge, focus emulated | Firefox, normal |
| --- | --- | --- | --- |
| Snapshot | Forward read | Forward read | Forward read |
| Click or type | Refuse | Refuse | Refuse |
| Navigate | Refuse | Refuse | Refuse |
| Paired file upload | Refuse | Refuse | Refuse |

All four refused operations return `target_not_foreground`. This matrix
applies to paired commands. Separate enhanced commands have their own
authorization requirements.

Run `node --test tests/background-pairing.test.ts` from
`browser-extension/chrome`. The test executes the background worker with
simulated browser APIs, acknowledges focus emulation, and checks the commands
sent to the tab and the navigation log. It exercises both modes without
opening an application. It cannot establish actual rendering, background
timer scheduling or lazy content availability in a particular browser.

For a native run, record the active tab and focused window before and after
each request. Use an isolated fixture with a delayed element, a visibility
handler and a paint counter. Check the expected element and counter in a
fresh observation. Missing, frozen or ambiguous evidence leaves the effect
unverified. Keep foreground checks until those cases have a reliable
application-level verification path.
