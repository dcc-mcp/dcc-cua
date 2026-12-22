//! Conservative read-only X11 pixels. The X server and its same-user clients
//! are trusted, as in X11 itself: _NET_WM_PID is metadata, not an OS authority.
//! A retained connection observes destruction/owner changes and never rebinds.
//! Only unobscured, rectangular, non-composited 24-bit TrueColor windows are
//! supported. No desktop crop, accessibility, helper process or input fallback.
use super::*;
use std::sync::Mutex;
use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::shape::ConnectionExt as _;
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, EventMask, ImageFormat, ImageOrder,
    MapState, NotifyMode, VisualClass, Window, WindowClass,
};
mod execution_frame;
mod input;
mod transport;
use transport::Connection;

const MAX_WINDOWS: usize = 4096;
const MAX_PIXELS: usize = 16_777_216;
const MAX_FOCUS_ANCESTORS: usize = 32;

/// GTK and similar toolkits can place X11 keyboard focus on an owned
/// descendant of the bound top-level. Synthetic key events must use the exact
/// focused window: XSendEvent does not follow the server's focus propagation.
fn focus_window(
    connection: &Connection,
    bound: Window,
    _fence: &input::DispatchFence,
) -> ComputerUseResult<Window> {
    let focused = connection
        .get_input_focus()
        .map_err(native)?
        .reply()
        .map_err(native)?
        .focus;
    if focused == bound {
        return Ok(bound);
    }
    // XIDs from the same client share the high bits outside the server's
    // resource ID mask. A foreign client cannot borrow this ancestry.
    let client_bits = !connection.setup().resource_id_mask;
    let owner = bound & client_bits;
    if owner == 0 || focused & client_bits != owner {
        return Ok(0);
    }
    let mut child = focused;
    for _ in 0..MAX_FOCUS_ANCESTORS {
        if child & client_bits != owner {
            break;
        }
        let attributes = match connection
            .get_window_attributes(child)
            .map_err(native)?
            .reply()
        {
            Ok(attributes) => attributes,
            Err(x11rb::errors::ReplyError::X11Error(error))
                if error.error_kind == x11rb::protocol::ErrorKind::Window =>
            {
                return Ok(0);
            }
            Err(error) => return Err(native(error)),
        };
        if attributes.map_state != MapState::VIEWABLE {
            break;
        }
        let tree = match connection.query_tree(child).map_err(native)?.reply() {
            Ok(tree) => tree,
            Err(x11rb::errors::ReplyError::X11Error(error))
                if error.error_kind == x11rb::protocol::ErrorKind::Window =>
            {
                return Ok(0);
            }
            Err(error) => return Err(native(error)),
        };
        if tree.parent == bound {
            return Ok(focused);
        }
        if tree.parent == 0 || tree.parent == child {
            break;
        }
        child = tree.parent;
    }
    Ok(0)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ProcessIdentity {
    start_ticks: u64,
    executable: std::path::PathBuf,
}

#[derive(Clone, Debug, PartialEq)]
struct Evidence {
    target: WindowTarget,
    process: ProcessIdentity,
    visual: u32,
    focus: Window,
}

pub(super) struct LinuxPixels {
    connection: Arc<Connection>,
    root: u32,
    window: u32,
    pid: u32,
    pid_atom: u32,
    title_atom: u32,
    utf8_atom: u32,
    compositor_atom: u32,
    expected_title: Option<String>,
    process: ProcessIdentity,
    generation: u64,
    usable: bool,
    native_task_authorization: Option<(String, Arc<crate::NativeTaskAuthorization>)>,
    pub(super) input_lease: Option<Arc<crate::RecordingAuthorization>>,
    focus_lifecycle: Option<input::FocusLifecycle>,
}

use super::unix_pixels::Handle;

fn refused(code: ComputerUseErrorCode, message: impl Into<String>) -> ComputerUseError {
    ComputerUseError::new(code, message)
}
fn native(error: impl std::fmt::Display) -> ComputerUseError {
    refused(
        ComputerUseErrorCode::CaptureFailed,
        format!("exact X11 capture failed: {error}"),
    )
}
fn process_identity(pid: u32) -> ComputerUseResult<ProcessIdentity> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).map_err(native)?;
    let fields = stat
        .rsplit_once(')')
        .ok_or_else(|| native("invalid /proc process identity"))?
        .1;
    let start_ticks = fields
        .split_whitespace()
        .nth(19)
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| native("missing /proc process start time"))?;
    let executable = std::fs::read_link(format!("/proc/{pid}/exe")).map_err(native)?;
    Ok(ProcessIdentity {
        start_ticks,
        executable,
    })
}

impl LinuxPixels {
    pub(super) fn bind(
        scope: ComputerUseTargetScope,
        native_task_authorization: Option<(String, Arc<crate::NativeTaskAuthorization>)>,
    ) -> ComputerUseResult<(Handle, WindowTarget)> {
        let pid = scope.process_id.filter(|pid| *pid != 0).ok_or_else(|| {
            refused(
                ComputerUseErrorCode::InvalidTarget,
                "X11 pixels require an explicit PID",
            )
        })?;
        let window = scope
            .window_handle
            .and_then(|id| u32::try_from(id).ok())
            .filter(|id| *id != 0)
            .ok_or_else(|| {
                refused(
                    ComputerUseErrorCode::InvalidTarget,
                    "X11 pixels require an explicit nonzero XID",
                )
            })?;
        let (connection, screen) = transport::connect()
            .map_err(|e| refused(ComputerUseErrorCode::BackendUnavailable, e))?;
        let root = connection.setup().roots[screen].root;
        let atom = |name: &[u8]| -> ComputerUseResult<u32> {
            Ok(connection
                .intern_atom(false, name)
                .map_err(native)?
                .reply()
                .map_err(native)?
                .atom)
        };
        let pid_atom = atom(b"_NET_WM_PID")?;
        let title_atom = atom(b"_NET_WM_NAME")?;
        let utf8_atom = atom(b"UTF8_STRING")?;
        let compositor = atom(format!("_NET_WM_CM_S{screen}").as_bytes())?;
        if connection
            .get_selection_owner(compositor)
            .map_err(native)?
            .reply()
            .map_err(native)?
            .owner
            != 0
        {
            return Err(refused(
                ComputerUseErrorCode::BackendUnavailable,
                "this first X11 pixels route requires a non-composited display",
            ));
        }
        // Subscribe before the first ownership read. Closing/reusing this XID
        // or changing its advertised owner cannot silently become a new bind.
        connection
            .change_window_attributes(
                window,
                &ChangeWindowAttributesAux::new()
                    .event_mask(EventMask::STRUCTURE_NOTIFY | EventMask::PROPERTY_CHANGE),
            )
            .map_err(native)?
            .check()
            .map_err(native)?;
        connection
            .change_window_attributes(
                root,
                &ChangeWindowAttributesAux::new().event_mask(EventMask::SUBSTRUCTURE_NOTIFY),
            )
            .map_err(native)?
            .check()
            .map_err(native)?;
        connection
            .shape_select_input(window, true)
            .map_err(native)?
            .check()
            .map_err(native)?;
        let process = process_identity(pid)?;
        let mut bound = Self {
            connection: Arc::new(connection),
            root,
            window,
            pid,
            pid_atom,
            title_atom,
            utf8_atom,
            compositor_atom: compositor,
            expected_title: scope.window_title,
            process,
            generation: 0,
            usable: true,
            native_task_authorization,
            input_lease: None,
            focus_lifecycle: None,
        };
        let evidence = bound.evidence()?;
        bound.drain_events(false)?;
        crate::window_target::validate_target_policy_with_authorization(
            &evidence.target,
            bound
                .native_task_authorization
                .as_ref()
                .map_or("", |(session, _)| session.as_str()),
            bound
                .native_task_authorization
                .as_ref()
                .map(|(_, authorization)| authorization.as_ref()),
        )?;
        Ok((Arc::new(Mutex::new(bound)), evidence.target))
    }

    fn drain_events(&mut self, capturing: bool) -> ComputerUseResult<()> {
        for _ in 0..MAX_WINDOWS {
            let Some(event) = self.connection.poll_for_event().map_err(native)? else {
                return Ok(());
            };
            if let Event::DestroyNotify(event) = &event
                && let Some(focus) = &mut self.focus_lifecycle
                && event.window == focus.window
            {
                focus.destroyed = true;
            }
            if let Event::FocusOut(event) = &event
                && let Some(focus) = &mut self.focus_lifecycle
                && event.event == focus.window
                && matches!(event.mode, NotifyMode::NORMAL | NotifyMode::WHILE_GRABBED)
            {
                // Grab/Ungrab events describe a keyboard grab as a virtual
                // focus change. The pinned receiver remains the real focus.
                focus.focus_lost = true;
            }
            let identity_lost = matches!(&event, Event::DestroyNotify(event) if event.window == self.window)
                || matches!(&event, Event::PropertyNotify(event) if event.window == self.window && event.atom == self.pid_atom);
            if identity_lost {
                self.usable = false;
                return Err(refused(
                    ComputerUseErrorCode::InvalidTarget,
                    "the bound X11 window was destroyed or its owner changed; explicitly bind a new session",
                ));
            }
            if capturing {
                // Conservative: even an unrelated root-stack change discards
                // this attempt. Never admit a cached frame after a layout race.
                return Err(refused(
                    ComputerUseErrorCode::StaleObservation,
                    "X11 window properties or stacking changed during capture",
                ));
            }
        }
        Err(native("X11 event inventory exceeded its bound"))
    }

    fn evidence(&self) -> ComputerUseResult<Evidence> {
        self.evidence_with_fence(None)
    }

    fn evidence_with_fence(
        &self,
        fence: Option<&input::DispatchFence>,
    ) -> ComputerUseResult<Evidence> {
        if self
            .connection
            .get_selection_owner(self.compositor_atom)
            .map_err(native)?
            .reply()
            .map_err(native)?
            .owner
            != 0
        {
            return Err(refused(
                ComputerUseErrorCode::BackendUnavailable,
                "composited X11 capture is not supported",
            ));
        }
        let owner = self
            .connection
            .get_property(false, self.window, self.pid_atom, AtomEnum::CARDINAL, 0, 2)
            .map_err(native)?
            .reply()
            .map_err(native)?;
        let owners: Vec<_> = owner.value32().into_iter().flatten().collect();
        if owners != [self.pid] || owner.bytes_after != 0 {
            return Err(refused(
                ComputerUseErrorCode::InvalidTarget,
                "XID does not advertise the explicitly selected PID",
            ));
        }
        let process = process_identity(self.pid)?;
        if process != self.process {
            return Err(refused(
                ComputerUseErrorCode::InvalidTarget,
                "the bound Linux process instance changed",
            ));
        }
        let attributes = self
            .connection
            .get_window_attributes(self.window)
            .map_err(native)?
            .reply()
            .map_err(native)?;
        if attributes.map_state != MapState::VIEWABLE
            || attributes.class != WindowClass::INPUT_OUTPUT
        {
            return Err(refused(
                ComputerUseErrorCode::TargetUnavailable,
                "the X11 target is not a viewable pixel window",
            ));
        }
        let shape = self
            .connection
            .shape_query_extents(self.window)
            .map_err(native)?
            .reply()
            .map_err(native)?;
        if shape.bounding_shaped || shape.clip_shaped {
            return Err(refused(
                ComputerUseErrorCode::BackendUnavailable,
                "shaped X11 windows are not supported by this exact pixels route",
            ));
        }
        let geometry = self
            .connection
            .get_geometry(self.window)
            .map_err(native)?
            .reply()
            .map_err(native)?;
        if geometry.depth != 24
            || usize::from(geometry.width) * usize::from(geometry.height) > MAX_PIXELS
            || geometry.width == 0
            || geometry.height == 0
        {
            return Err(refused(
                ComputerUseErrorCode::BackendUnavailable,
                "exact X11 pixels require bounded 24-bit TrueColor dimensions",
            ));
        }
        let translated = self
            .connection
            .translate_coordinates(self.window, self.root, 0, 0)
            .map_err(native)?
            .reply()
            .map_err(native)?;
        let bounds = [
            i32::from(translated.dst_x),
            i32::from(translated.dst_y),
            i32::from(geometry.width),
            i32::from(geometry.height),
        ];
        let root_geometry = self
            .connection
            .get_geometry(self.root)
            .map_err(native)?
            .reply()
            .map_err(native)?;
        if !translated.same_screen
            || bounds[0] < 0
            || bounds[1] < 0
            || bounds[0] + bounds[2] > i32::from(root_geometry.width)
            || bounds[1] + bounds[3] > i32::from(root_geometry.height)
        {
            return Err(refused(
                ComputerUseErrorCode::TargetUnavailable,
                "the exact X11 target is outside its screen",
            ));
        }
        self.require_unobscured(self.window, bounds)?;
        let title = self
            .connection
            .get_property(false, self.window, self.title_atom, self.utf8_atom, 0, 4096)
            .map_err(native)?
            .reply()
            .map_err(native)?;
        let title = String::from_utf8_lossy(&title.value).into_owned();
        if self
            .expected_title
            .as_ref()
            .is_some_and(|expected| expected != &title)
        {
            return Err(refused(
                ComputerUseErrorCode::InvalidTarget,
                "the exact X11 title selector changed",
            ));
        }
        let app_name = process
            .executable
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let focus = if let Some(fence) = fence {
            focus_window(&self.connection, self.window, fence)?
        } else {
            // Read-only scans retain their before/after evidence and event
            // checks. Only focus ancestry needs this short atomic fence.
            let fence = input::DispatchFence::acquire(&self.connection)?;
            focus_window(&self.connection, self.window, &fence)?
        };
        Ok(Evidence {
            target: WindowTarget {
                pid: self.pid,
                window_id: u64::from(self.window),
                title,
                app_name,
                bounds,
                is_on_screen: true,
                is_minimized: false,
                z_index: None,
                is_foreground: focus != 0,
            },
            process,
            visual: attributes.visual,
            focus,
        })
    }

    fn require_unobscured(&self, child: u32, bounds: [i32; 4]) -> ComputerUseResult<()> {
        match self.scan_stack(child, bounds) {
            // A transient sibling may close between QueryTree and SelectInput.
            // Re-read the full ancestry and stack before admitting the target.
            Err(error) if error.code == ComputerUseErrorCode::StaleObservation => {
                self.scan_stack(child, bounds)
            }
            result => result,
        }
    }

    fn scan_stack(&self, mut child: u32, bounds: [i32; 4]) -> ComputerUseResult<()> {
        let mut remaining = MAX_WINDOWS;
        for _ in 0..32 {
            let tree = self
                .connection
                .query_tree(child)
                .map_err(native)?
                .reply()
                .map_err(native)?;
            if tree.parent == 0 {
                return Err(native("X11 target ancestry ended before its root"));
            }
            let siblings = self
                .connection
                .query_tree(tree.parent)
                .map_err(native)?
                .reply()
                .map_err(native)?
                .children;
            if siblings.len() > remaining {
                return Err(native("X11 stacking inventory exceeded its bound"));
            }
            remaining -= siblings.len();
            let index = siblings
                .iter()
                .position(|id| *id == child)
                .ok_or_else(|| native("target missing from X11 stack"))?;
            for &window in &siblings[index + 1..] {
                let sibling_error = |error: x11rb::errors::ReplyError| match &error {
                    x11rb::errors::ReplyError::X11Error(e)
                        if matches!(
                            e.error_kind,
                            x11rb::protocol::ErrorKind::Window
                                | x11rb::protocol::ErrorKind::Drawable
                        ) && e.bad_value == window =>
                    {
                        refused(
                            ComputerUseErrorCode::StaleObservation,
                            "X11 sibling disappeared during stacking inventory",
                        )
                    }
                    _ => native(error),
                };
                let attrs = self
                    .connection
                    .get_window_attributes(window)
                    .map_err(native)?
                    .reply()
                    .map_err(sibling_error)?;
                if attrs.map_state != MapState::VIEWABLE || attrs.class != WindowClass::INPUT_OUTPUT
                {
                    continue;
                }
                // Native cursor overlays can be mapped full-screen windows
                // with an empty bounding shape. Their geometry alone is not
                // proof of occlusion. Subscribe before reading the shape so
                // a later change cannot slip past the publication fence.
                self.connection
                    .shape_select_input(window, true)
                    .map_err(native)?
                    .check()
                    .map_err(sibling_error)?;
                let shape = self
                    .connection
                    .shape_query_extents(window)
                    .map_err(native)?
                    .reply()
                    .map_err(sibling_error)?;
                if shape.bounding_shaped
                    && (shape.bounding_shape_extents_width == 0
                        || shape.bounding_shape_extents_height == 0)
                {
                    continue;
                }
                let geometry = self
                    .connection
                    .get_geometry(window)
                    .map_err(native)?
                    .reply()
                    .map_err(sibling_error)?;
                let position = self
                    .connection
                    .translate_coordinates(window, self.root, 0, 0)
                    .map_err(native)?
                    .reply()
                    .map_err(sibling_error)?;
                let border = i32::from(geometry.border_width);
                // The server's bounding-shape extents enclose every painted
                // rectangle. Keep the border conservative on both paths.
                let (x, y, width, height) = if shape.bounding_shaped {
                    (
                        shape.bounding_shape_extents_x,
                        shape.bounding_shape_extents_y,
                        shape.bounding_shape_extents_width,
                        shape.bounding_shape_extents_height,
                    )
                } else {
                    (0, 0, geometry.width, geometry.height)
                };
                let other = [
                    i32::from(position.dst_x) + i32::from(x) - border,
                    i32::from(position.dst_y) + i32::from(y) - border,
                    i32::from(width) + 2 * border,
                    i32::from(height) + 2 * border,
                ];
                if bounds[0] < other[0] + other[2]
                    && other[0] < bounds[0] + bounds[2]
                    && bounds[1] < other[1] + other[3]
                    && other[1] < bounds[1] + bounds[3]
                {
                    return Err(refused(
                        ComputerUseErrorCode::CaptureFailed,
                        "the exact X11 target is occluded; pixels were discarded",
                    ));
                }
            }
            if tree.parent == self.root {
                return Ok(());
            }
            // Reparenting window managers may clip/shape a client. Check the
            // entire ancestry and observe changes before admitting GetImage.
            let parent = tree.parent;
            self.connection
                .change_window_attributes(
                    parent,
                    &ChangeWindowAttributesAux::new()
                        .event_mask(EventMask::STRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_NOTIFY),
                )
                .map_err(native)?
                .check()
                .map_err(native)?;
            self.connection
                .shape_select_input(parent, true)
                .map_err(native)?
                .check()
                .map_err(native)?;
            let attributes = self
                .connection
                .get_window_attributes(parent)
                .map_err(native)?
                .reply()
                .map_err(native)?;
            let geometry = self
                .connection
                .get_geometry(parent)
                .map_err(native)?
                .reply()
                .map_err(native)?;
            let position = self
                .connection
                .translate_coordinates(parent, self.root, 0, 0)
                .map_err(native)?
                .reply()
                .map_err(native)?;
            let shape = self
                .connection
                .shape_query_extents(parent)
                .map_err(native)?
                .reply()
                .map_err(native)?;
            if attributes.map_state != MapState::VIEWABLE
                || shape.bounding_shaped
                || shape.clip_shaped
                || bounds[0] < i32::from(position.dst_x)
                || bounds[1] < i32::from(position.dst_y)
                || bounds[0] + bounds[2] > i32::from(position.dst_x) + i32::from(geometry.width)
                || bounds[1] + bounds[3] > i32::from(position.dst_y) + i32::from(geometry.height)
            {
                return Err(refused(
                    ComputerUseErrorCode::TargetUnavailable,
                    "X11 target is clipped or shaped by an ancestor",
                ));
            }
            child = parent;
        }
        Err(native("X11 ancestry exceeded its bound"))
    }

    pub(super) fn target(&mut self) -> ComputerUseResult<WindowTarget> {
        self.target_with_fence(None)
    }

    fn target_with_fence(
        &mut self,
        fence: Option<&input::DispatchFence>,
    ) -> ComputerUseResult<WindowTarget> {
        self.begin()?;
        self.drain_events(false)?;
        let target = self.evidence_with_fence(fence)?.target;
        self.drain_events(false)?;
        Ok(target)
    }

    fn begin(&self) -> ComputerUseResult<()> {
        if let Some((session, authorization)) = &self.native_task_authorization {
            authorization.validate(session, self.pid, u64::from(self.window))?;
        }
        if !self.usable {
            return Err(refused(
                ComputerUseErrorCode::InvalidTarget,
                "X11 pixel binding is no longer usable",
            ));
        }
        self.connection.stream().renew();
        Ok(())
    }

    pub(super) fn capture(&mut self) -> ComputerUseResult<(Vec<u8>, WindowTarget, Value)> {
        let (png, target, mut proof) = self.read_frame(false)?;
        self.generation += 1;
        proof["capture_generation"] = json!(self.generation);
        Ok((png, target, proof))
    }

    /// Prefetching must not advance the last *delivered* input generation.
    /// Only publication of an observation invalidates the previous token.
    pub(super) fn prefetch(
        &mut self,
        sequence: u64,
        started: Instant,
    ) -> ComputerUseResult<crate::live_observation::LiveObservationFrame> {
        let (bgra, target, proof) = self.read_frame(true)?;
        let [_, _, width, height] = target.bounds;
        Ok(crate::live_observation::LiveObservationFrame::new(
            sequence,
            bgra,
            width as u32,
            height as u32,
            started,
        )
        .with_x11_proof(target, proof))
    }

    pub(super) fn publish(
        &mut self,
        expected: WindowTarget,
        mut proof: Value,
    ) -> ComputerUseResult<Value> {
        self.begin()?;
        self.drain_events(false)?;
        let current = self.evidence()?;
        self.drain_events(true)?;
        if current.target != expected
            || proof["focus_window"] != current.focus
            || proof["process_start_ticks"] != self.process.start_ticks
        {
            return Err(refused(
                ComputerUseErrorCode::StaleObservation,
                "X11 target changed before live publication",
            ));
        }
        self.generation += 1;
        proof["capture_generation"] = json!(self.generation);
        Ok(proof)
    }

    fn read_frame(&mut self, live: bool) -> ComputerUseResult<(Vec<u8>, WindowTarget, Value)> {
        // A presenter can settle between bind and the first GetImage. Discard
        // the stale frame and re-prove the same retained target once. Identity
        // loss, occlusion and authorization failures remain terminal.
        let first = self.capture_inner(live);
        let result = match first {
            Err(error) if error.code == ComputerUseErrorCode::StaleObservation && self.usable => {
                self.capture_inner(live)
                    .map(|(data, target, mut provenance)| {
                        provenance["capture_attempts"] = json!(2);
                        (data, target, provenance)
                    })
            }
            result => result,
        };
        if result.is_err() {
            self.usable = false;
        }
        result
    }

    fn capture_inner(&mut self, live: bool) -> ComputerUseResult<(Vec<u8>, WindowTarget, Value)> {
        self.begin()?;
        self.drain_events(false)?;
        let before = self.evidence()?;
        let [_, _, width, height] = before.target.bounds;
        let image = self
            .connection
            .get_image(
                ImageFormat::Z_PIXMAP,
                self.window,
                0,
                0,
                width as u16,
                height as u16,
                u32::MAX,
            )
            .map_err(native)?
            .reply()
            .map_err(native)?;
        let setup = self.connection.setup();
        let format = setup
            .pixmap_formats
            .iter()
            .find(|format| format.depth == 24)
            .ok_or_else(|| native("X11 24-bit pixmap format missing"))?;
        let visual = setup
            .roots
            .iter()
            .flat_map(|root| &root.allowed_depths)
            .flat_map(|depth| &depth.visuals)
            .find(|visual| visual.visual_id == before.visual)
            .ok_or_else(|| native("X11 visual missing"))?;
        if image.depth != 24
            || image.visual != before.visual
            || format.bits_per_pixel != 32
            || format.scanline_pad != 32
            || visual.class != VisualClass::TRUE_COLOR
            || (visual.red_mask, visual.green_mask, visual.blue_mask) != (0xff0000, 0xff00, 0xff)
            || image.data.len() != width as usize * height as usize * 4
        {
            return Err(refused(
                ComputerUseErrorCode::BackendUnavailable,
                "unsupported exact X11 pixel layout",
            ));
        }
        let bytes = if live {
            // ZPixmap has an unused padding byte. Normalize it to opaque alpha
            // before the RGB digest and never expose uninitialized X padding.
            let mut pixels = image.data;
            for pixel in pixels.as_chunks_mut::<4>().0 {
                if setup.image_byte_order != ImageOrder::LSB_FIRST {
                    pixel.reverse();
                }
                pixel[3] = 255;
            }
            pixels
        } else {
            let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
            for pixel in image.data.as_chunks::<4>().0 {
                if setup.image_byte_order == ImageOrder::LSB_FIRST {
                    rgb.extend_from_slice(&[pixel[2], pixel[1], pixel[0]]);
                } else {
                    rgb.extend_from_slice(&pixel[1..4]);
                }
            }
            let mut png = Vec::new();
            {
                let mut encoder = png::Encoder::new(&mut png, width as u32, height as u32);
                encoder.set_color(png::ColorType::Rgb);
                encoder.set_depth(png::BitDepth::Eight);
                encoder
                    .write_header()
                    .map_err(native)?
                    .write_image_data(&rgb)
                    .map_err(native)?;
            }
            png
        };
        // Encoding and all native reads precede the publication fence. This is
        // a fresh GetImage request, never an upstream cached screenshot.
        let after = self.evidence()?;
        self.drain_events(true)?;
        if before != after {
            return Err(refused(
                ComputerUseErrorCode::StaleObservation,
                "the exact X11 target changed during capture",
            ));
        }
        let provenance = json!({"backend":"x11-get-image-exact", "scope":"window", "observation_mode":"pixels_only",
            "pixels_captured":true, "read_only":self.input_lease.is_none(), "input_available":self.input_lease.is_some(), "activation_available":false,
            "accessibility_available":false, "degraded":false, "whole_desktop_capture":false,
            "fallback":null, "process_id":self.pid, "window_handle":self.window,
            "native_window_bounds":after.target.bounds,
            "focus_window":after.focus,
            "process_start_ticks":self.process.start_ticks, "identity_source":"local_proc_and_x11_owner_metadata",
            "window_lifecycle_subscription":true, "occlusion_checked":true, "coordinate_units":"x11_pixels"});
        Ok((bytes, after.target, provenance))
    }
}
