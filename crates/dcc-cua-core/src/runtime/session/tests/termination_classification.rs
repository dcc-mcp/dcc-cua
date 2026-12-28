use super::*;
use rstest::rstest;
use std::sync::atomic::AtomicBool;

#[derive(Clone)]
struct TerminateTestChannel {
    windows_json: Value,
    kill_error_code: Option<&'static str>,
    kill_message: &'static str,
    kill_called: Arc<AtomicBool>,
}

impl DriverEnvelopeChannel for TerminateTestChannel {
    fn negotiate<'life0, 'async_trait>(
        &'life0 self,
    ) -> Pin<
        Box<dyn Future<Output = Result<DriverChannelCapabilities, String>> + Send + 'async_trait>,
    >
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            Ok(DriverChannelCapabilities {
                minimum_envelope_version: DRIVER_ENVELOPE_VERSION,
                maximum_envelope_version: DRIVER_ENVELOPE_VERSION,
                supports_cancellation: true,
            })
        })
    }

    fn exchange<'life0, 'async_trait>(
        &'life0 self,
        request: DriverRequestEnvelope,
    ) -> Pin<Box<dyn Future<Output = Result<DriverResponseEnvelope, String>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        let response = match request.name.as_deref() {
            Some("list_windows") => DriverResponseEnvelope {
                envelope_version: DRIVER_ENVELOPE_VERSION,
                request_id: request.request_id,
                ok: true,
                result: Some(json!({
                    "content": [{
                        "type": "text",
                        "text": self.windows_json.to_string(),
                    }],
                    "structuredContent": {
                        "windows": self.windows_json,
                    }
                })),
                error_code: None,
                error: None,
                completion_known: true,
            },
            Some("get_session") => DriverResponseEnvelope {
                envelope_version: DRIVER_ENVELOPE_VERSION,
                request_id: request.request_id,
                ok: true,
                result: Some(json!({
                    "content": [{"type": "text", "text": "ok"}],
                    "structuredContent": {
                        "session": request.arguments.as_ref().and_then(|a| a.get("session")),
                        "state": "active"
                    },
                    "isError": false
                })),
                error_code: None,
                error: None,
                completion_known: true,
            },
            Some("kill_app") => {
                self.kill_called.store(true, AtomicOrdering::SeqCst);
                if let Some(code) = self.kill_error_code {
                    DriverResponseEnvelope {
                        envelope_version: DRIVER_ENVELOPE_VERSION,
                        request_id: request.request_id,
                        ok: true,
                        result: Some(json!({
                            "isError": true,
                            "content": [{
                                "type": "text",
                                "text": self.kill_message,
                            }],
                            "structuredContent": {
                                "code": code,
                            }
                        })),
                        error_code: None,
                        error: None,
                        completion_known: true,
                    }
                } else {
                    DriverResponseEnvelope {
                        envelope_version: DRIVER_ENVELOPE_VERSION,
                        request_id: request.request_id,
                        ok: true,
                        result: Some(json!({
                            "content": [{"type": "text", "text": "{}"}]
                        })),
                        error_code: None,
                        error: None,
                        completion_known: true,
                    }
                }
            }
            other => DriverResponseEnvelope {
                envelope_version: DRIVER_ENVELOPE_VERSION,
                request_id: request.request_id,
                ok: false,
                result: None,
                error_code: Some("unexpected_tool".into()),
                error: Some(format!("unexpected tool {other:?}")),
                completion_known: true,
            },
        };
        Box::pin(async move { Ok(response) })
    }

    fn bind_session<'life0, 'async_trait>(
        &'life0 self,
        _options: TrustedSessionOptions,
    ) -> Pin<
        Box<
            dyn Future<Output = Result<Arc<dyn DriverEnvelopeChannel>, String>>
                + Send
                + 'async_trait,
        >,
    >
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move { Ok(Arc::new(self.clone()) as Arc<dyn DriverEnvelopeChannel>) })
    }

    fn close<'life0, 'async_trait>(
        &'life0 self,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move { Ok(()) })
    }

    fn cancel<'life0, 'life1, 'async_trait>(
        &'life0 self,
        _request_id: &'life1 str,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move { Ok(()) })
    }

    fn authenticated_principal(&self) -> &str {
        "termination-classification-test"
    }

    fn connection_generation(&self) -> &str {
        "generation-1"
    }
}

fn session_with_channel(
    channel: TerminateTestChannel,
    scope: ComputerUseTargetScope,
    target: Option<WindowTarget>,
) -> ComputerUseSession {
    let driver =
        CuaDriver::connect_remote(Arc::new(channel)).expect("terminate test remote driver");
    let driver = ComputerUseDriver::from_driver((driver, false));
    let mut session = driver
        .session(scope, "TwoWindowFixture", "terminate-test")
        .expect("terminate test session");
    session.active = target.is_some();
    session.upstream_session_state = UpstreamSessionState::Active;
    session.last_upstream_session_refresh = Some(Instant::now());
    session.target = target;
    session
}

fn two_windows_inventory(pid: u32, hwnd_a: u64, hwnd_b: u64) -> Value {
    json!([
        {
            "pid": pid,
            "window_id": hwnd_a,
            "title": "Fixture Main Window",
            "app_name": "TwoWindowFixture",
            "is_on_screen": true,
            "minimized": false,
            "bounds": { "x": 100, "y": 100, "width": 400, "height": 300 }
        },
        {
            "pid": pid,
            "window_id": hwnd_b,
            "title": "Fixture Auxiliary Window",
            "app_name": "TwoWindowFixture",
            "is_on_screen": true,
            "minimized": false,
            "bounds": { "x": 160, "y": 160, "width": 220, "height": 140 }
        }
    ])
}

#[cfg(not(windows))]
#[rstest]
#[tokio::test]
async fn resolve_target_distinguishes_ambiguous_two_windows_from_missing_window() {
    let pid = 4242_u32;
    let kill_called = Arc::new(AtomicBool::new(false));

    let ambiguous_session = session_with_channel(
        TerminateTestChannel {
            windows_json: two_windows_inventory(pid, 1001, 1002),
            kill_error_code: None,
            kill_message: "",
            kill_called: kill_called.clone(),
        },
        ComputerUseTargetScope {
            process_id: Some(pid),
            window_handle: None,
            window_title: None,
        },
        None,
    );
    let err = ambiguous_session
        .resolve_target()
        .await
        .expect_err("two windows under one PID must be ambiguous");
    assert_eq!(err.code, ComputerUseErrorCode::AmbiguousWindowSelector);
    let diag = err
        .details
        .as_ref()
        .and_then(|d| d.termination)
        .expect("selector ambiguity must include termination diagnostic");
    assert_eq!(
        diag.category,
        ComputerUseTerminationFailureCategory::SelectorAmbiguous
    );
    assert_eq!(diag.matched_window_count, Some(2));
    assert!(!kill_called.load(AtomicOrdering::SeqCst));

    let missing_session = session_with_channel(
        TerminateTestChannel {
            windows_json: json!([]),
            kill_error_code: None,
            kill_message: "",
            kill_called: kill_called.clone(),
        },
        ComputerUseTargetScope {
            process_id: Some(pid),
            window_handle: None,
            window_title: None,
        },
        None,
    );
    let err = missing_session
        .resolve_target()
        .await
        .expect_err("empty inventory must report missing_window");
    assert_eq!(err.code, ComputerUseErrorCode::MissingWindow);
    let classified = classify_terminate_error(err);
    let diag = classified
        .details
        .as_ref()
        .and_then(|d| d.termination)
        .expect("missing window must classify as target_disappeared");
    assert_eq!(
        diag.category,
        ComputerUseTerminationFailureCategory::TargetDisappeared
    );
    assert!(!kill_called.load(AtomicOrdering::SeqCst));
}

#[cfg(windows)]
struct TwoNativeWindows {
    hwnds: [usize; 2],
    shutdown: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

#[cfg(windows)]
impl TwoNativeWindows {
    fn spawn() -> Self {
        use std::ptr::null_mut;
        use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DispatchMessageW, PM_REMOVE, PeekMessageW,
            RegisterClassW, TranslateMessage, WNDCLASSW, WS_OVERLAPPEDWINDOW,
        };

        unsafe extern "system" fn wnd_proc(
            hwnd: HWND,
            msg: u32,
            wparam: WPARAM,
            lparam: LPARAM,
        ) -> LRESULT {
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }

        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_thread = shutdown.clone();
        let (tx, rx) = std::sync::mpsc::channel::<[usize; 2]>();

        let join = std::thread::spawn(move || {
            let class_name: Vec<u16> = "DccCuaTwoWindowFixture\0".encode_utf16().collect();
            let title_main: Vec<u16> = "Fixture Main Window\0".encode_utf16().collect();
            let title_aux: Vec<u16> = "Fixture Auxiliary Window\0".encode_utf16().collect();
            unsafe {
                let wc = WNDCLASSW {
                    style: 0,
                    lpfnWndProc: Some(wnd_proc),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: null_mut(),
                    hIcon: null_mut(),
                    hCursor: null_mut(),
                    hbrBackground: null_mut(),
                    lpszMenuName: null_mut(),
                    lpszClassName: class_name.as_ptr(),
                };
                let _ = RegisterClassW(&wc);
                let hwnd_a = CreateWindowExW(
                    0,
                    class_name.as_ptr(),
                    title_main.as_ptr(),
                    WS_OVERLAPPEDWINDOW,
                    100,
                    100,
                    320,
                    200,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                );
                let hwnd_b = CreateWindowExW(
                    0,
                    class_name.as_ptr(),
                    title_aux.as_ptr(),
                    WS_OVERLAPPEDWINDOW,
                    180,
                    180,
                    240,
                    140,
                    hwnd_a,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                );
                assert!(!hwnd_a.is_null() && !hwnd_b.is_null());
                tx.send([hwnd_a as usize, hwnd_b as usize]).unwrap();

                let mut msg = std::mem::zeroed();
                while !shutdown_thread.load(AtomicOrdering::SeqCst) {
                    while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd_b);
                windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd_a);
            }
        });

        let hwnds = rx.recv().expect("two native fixture windows created");
        Self {
            hwnds,
            shutdown,
            join: Some(join),
        }
    }

    fn both_alive(&self) -> bool {
        unsafe {
            self.hwnds
                .iter()
                .all(|&h| windows_sys::Win32::UI::WindowsAndMessaging::IsWindow(h as _) != 0)
        }
    }
}

#[cfg(windows)]
impl Drop for TwoNativeWindows {
    fn drop(&mut self) {
        self.shutdown.store(true, AtomicOrdering::SeqCst);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

#[cfg(windows)]
#[rstest]
#[tokio::test]
async fn two_native_windows_remain_alive_across_all_rejected_terminate_categories() {
    let fixture = TwoNativeWindows::spawn();
    assert!(fixture.both_alive(), "fixture windows must start alive");
    let pid = std::process::id();
    let [hwnd_a, hwnd_b] = fixture.hwnds;
    let inventory = two_windows_inventory(pid, hwnd_a as u64, hwnd_b as u64);

    // 1. Ambiguous PID-only selector matching two live windows.
    let kill_called = Arc::new(AtomicBool::new(false));
    let ambiguous = session_with_channel(
        TerminateTestChannel {
            windows_json: inventory.clone(),
            kill_error_code: None,
            kill_message: "",
            kill_called: kill_called.clone(),
        },
        ComputerUseTargetScope {
            process_id: Some(pid),
            window_handle: None,
            window_title: None,
        },
        None,
    );
    let err = ambiguous
        .resolve_target()
        .await
        .expect_err("ambiguous two-window PID selector must be rejected");
    assert_eq!(err.code, ComputerUseErrorCode::AmbiguousWindowSelector);
    assert_eq!(
        err.details
            .unwrap()
            .termination
            .unwrap()
            .matched_window_count,
        Some(2)
    );
    assert!(!kill_called.load(AtomicOrdering::SeqCst));
    assert!(
        fixture.both_alive(),
        "both windows must survive ambiguous rejection"
    );

    // 2. Cross-session unowned process denial on exact PID + HWND.
    let exact_target = WindowTarget {
        pid,
        window_id: hwnd_a as u64,
        title: "Fixture Main Window".into(),
        app_name: "TwoWindowFixture".into(),
        bounds: [100, 100, 320, 200],
        is_foreground: true,
        is_minimized: false,
        is_on_screen: true,
        z_index: None,
    };
    let mut ownership_session = session_with_channel(
        TerminateTestChannel {
            windows_json: inventory.clone(),
            kill_error_code: Some("foreign_process_termination_denied"),
            kill_message: "standard mode may terminate only a process proven to have been launched by this Cua runtime",
            kill_called: Arc::new(AtomicBool::new(false)),
        },
        ComputerUseTargetScope {
            process_id: Some(pid),
            window_handle: Some(hwnd_a as u64),
            window_title: None,
        },
        Some(exact_target.clone()),
    );
    let err = ownership_session
        .terminate_app()
        .await
        .expect_err("unowned cross-session termination must be rejected");
    assert_eq!(
        err.code,
        ComputerUseErrorCode::ForeignProcessTerminationDenied,
        "unexpected error: {err:?}"
    );
    assert_eq!(
        err.details.unwrap().termination.unwrap().category,
        ComputerUseTerminationFailureCategory::OwnershipDenied
    );
    assert!(
        fixture.both_alive(),
        "both windows must survive ownership denial"
    );

    // 3. Target disappeared (0 matching windows for a non-existent PID).
    let missing_session = session_with_channel(
        TerminateTestChannel {
            windows_json: json!([]),
            kill_error_code: None,
            kill_message: "",
            kill_called: Arc::new(AtomicBool::new(false)),
        },
        ComputerUseTargetScope {
            process_id: Some(u32::MAX),
            window_handle: None,
            window_title: None,
        },
        None,
    );
    let err = missing_session
        .resolve_target()
        .await
        .expect_err("disappeared target must return missing_window");
    assert_eq!(err.code, ComputerUseErrorCode::MissingWindow);
    assert!(
        fixture.both_alive(),
        "live fixture windows must be untouched"
    );

    // 4. Genuine termination/input failure after target validation.
    let mut input_failed_session = session_with_channel(
        TerminateTestChannel {
            windows_json: inventory,
            kill_error_code: Some("input_failed"),
            kill_message: "OS denied process termination",
            kill_called: Arc::new(AtomicBool::new(false)),
        },
        ComputerUseTargetScope {
            process_id: Some(pid),
            window_handle: Some(hwnd_a as u64),
            window_title: None,
        },
        Some(exact_target),
    );
    let err = input_failed_session
        .terminate_app()
        .await
        .expect_err("input_failed kill error must propagate");
    assert_eq!(
        err.code,
        ComputerUseErrorCode::InputFailed,
        "unexpected error: {err:?}"
    );
    assert_eq!(
        err.details.unwrap().termination.unwrap().category,
        ComputerUseTerminationFailureCategory::TerminationFailed
    );
    assert!(
        fixture.both_alive(),
        "both windows must survive input failure"
    );
}
