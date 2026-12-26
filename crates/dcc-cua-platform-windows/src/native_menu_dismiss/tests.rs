use super::*;
use crate::ExactWindowPixelInstanceEvidence;
use rstest::rstest;
use std::cell::{Cell, RefCell};

fn proof() -> NativeMenuProof {
    let popup = ExactWindowNativeState {
        process_id: 42,
        window_handle: 99,
        bounds: Some([20, 30, 240, 160]),
        visible_bounds: Some([20, 30, 240, 160]),
        dpi: 96,
        visible: true,
        minimized: false,
        maximized: false,
        foreground: false,
        instance: ExactWindowPixelInstanceEvidence {
            process_creation_time_100ns: 123,
            window_thread_id: 7,
            window_class_hash: 555,
            owner_window_handle: 0,
        },
    };
    let mut owner = popup;
    owner.window_handle = 100;
    owner.visible = false;
    owner.bounds = None;
    owner.visible_bounds = None;
    owner.instance.window_class_hash = 777;
    NativeMenuProof {
        popup,
        owner,
        child_menu_owner_window_handle: None,
        flags: GUI_INMENUMODE | GUI_POPUPMENUMODE,
        active_window_handle: 0,
        capture_window_handle: 99,
    }
}

#[rstest]
#[case("valid_hidden_owner", true)]
#[case("not_standard", false)]
#[case("wrong_pid", false)]
#[case("wrong_target", false)]
#[case("hidden_popup", false)]
#[case("bad_bounds", false)]
#[case("no_birth", false)]
#[case("no_thread", false)]
#[case("owner_foreign", false)]
#[case("owner_birth", false)]
#[case("owner_thread", false)]
#[case("owner_is_popup", false)]
#[case("foreign_popup_owner", false)]
#[case("no_owner", false)]
#[case("inactive", false)]
#[case("nonpopup_menu", false)]
#[case("system_menu", false)]
#[case("move_size", false)]
#[case("move_window", false)]
#[case("foreign_active", false)]
#[case("foreign_capture", false)]
#[case("missing_popup", false)]
#[case("ambiguous_popups", false)]
fn menu_authority_requires_a_complete_active_unique_native_relationship(
    #[case] scenario: &str,
    #[case] allowed: bool,
) {
    let mut actual = proof();
    let mut roots = vec![99];
    let mut move_window = 0;
    match scenario {
        "wrong_pid" => actual.popup.process_id += 1,
        "wrong_target" => actual.popup.window_handle += 1,
        "hidden_popup" => actual.popup.visible = false,
        "bad_bounds" => actual.popup.bounds = Some([0, 0, 0, 2]),
        "no_birth" => actual.popup.instance.process_creation_time_100ns = 0,
        "no_thread" => actual.popup.instance.window_thread_id = 0,
        "owner_foreign" => actual.owner.process_id += 1,
        "owner_birth" => actual.owner.instance.process_creation_time_100ns += 1,
        "owner_thread" => actual.owner.instance.window_thread_id += 1,
        "owner_is_popup" => actual.owner.window_handle = 99,
        "foreign_popup_owner" => actual.popup.instance.owner_window_handle = 101,
        "no_owner" => actual.owner.window_handle = 0,
        "inactive" => actual.flags = 0,
        "nonpopup_menu" => actual.flags = GUI_INMENUMODE,
        "system_menu" => actual.flags |= GUI_SYSTEMMENUMODE,
        "move_size" => actual.flags |= GUI_INMOVESIZE,
        "move_window" => move_window = 100,
        "foreign_active" => actual.active_window_handle = 101,
        "foreign_capture" => actual.capture_window_handle = 101,
        "missing_popup" => roots.clear(),
        "ambiguous_popups" => roots.push(101),
        _ => {}
    }
    assert_eq!(
        validate_proof(
            UiaTarget {
                process_id: 42,
                window_handle: 99
            },
            &actual,
            scenario != "not_standard",
            &roots,
            move_window,
        )
        .is_ok(),
        allowed,
        "{scenario}"
    );
}

#[rstest]
#[case("success", true, 1)]
#[case("stopped", false, 0)]
#[case("stopped_during_read", false, 0)]
#[case("read_failed", false, 0)]
#[case("owner_reused", false, 0)]
#[case("popup_reused", false, 0)]
#[case("relationship_changed", false, 0)]
#[case("timeout", false, 1)]
#[case("still_visible", false, 1)]
#[case("owner_exited", false, 1)]
#[case("stopped_after_send", false, 1)]
fn production_sequence_sends_once_and_never_turns_uncertainty_into_closed(
    #[case] scenario: &str,
    #[case] success: bool,
    #[case] attempts: usize,
) {
    let expected = proof();
    let interrupted = Cell::new(scenario == "stopped");
    let events = RefCell::new(Vec::new());
    let result = run_sequence(
        &expected,
        |_| {
            events.borrow_mut().push("gate");
            if interrupted.get() {
                Err(refused("stopped or desktop unavailable"))
            } else {
                Ok(())
            }
        },
        || {
            events.borrow_mut().push("read");
            let mut actual = expected.clone();
            match scenario {
                "read_failed" => return Err(refused("inactive but visible")),
                "owner_reused" => actual.owner.instance.process_creation_time_100ns += 1,
                "popup_reused" => actual.popup.instance.window_class_hash += 1,
                "relationship_changed" => actual.capture_window_handle = 0,
                "stopped_during_read" => interrupted.set(true),
                _ => {}
            }
            Ok(actual)
        },
        |_gate| {
            events.borrow_mut().push("send");
            if scenario == "timeout" {
                return Err(NativeMenuDismissError::AfterDispatch(refused("timed out")));
            }
            if scenario == "stopped_after_send" {
                interrupted.set(true);
            }
            Ok(())
        },
        |gate| {
            gate()?;
            events.borrow_mut().push("readback");
            if matches!(scenario, "still_visible" | "owner_exited") {
                Err(refused("postcondition unconfirmed"))
            } else {
                Ok(())
            }
        },
    );
    assert_eq!(result.is_ok(), success);
    assert_eq!(
        events
            .borrow()
            .iter()
            .filter(|&&event| event == "send")
            .count(),
        attempts
    );
    match result {
        Ok(receipt) => {
            assert!(receipt.popup_hidden_or_gone && receipt.menu_inactive && receipt.owner_alive);
            assert!(receipt.message_attempted);
            assert!(!receipt.input_sent);
        }
        Err(error) => assert_eq!(
            matches!(error, NativeMenuDismissError::AfterDispatch(_)),
            attempts == 1
        ),
    }
}

#[rstest]
#[case("confirmed")]
#[case("stop")]
#[case("interrupt")]
#[case("desktop")]
fn production_sequence_preserves_current_fences_in_the_post_dispatch_phase(#[case] scenario: &str) {
    use NativeMenuGatePhase::{PostDispatch, PreDispatch};
    let sent = Cell::new(0);
    let phases = RefCell::new(Vec::new());
    let result = run_sequence(
        &proof(),
        |phase| {
            phases.borrow_mut().push(phase);
            if sent.get() == 0 {
                assert_eq!(phase, PreDispatch);
            } else {
                assert_eq!(phase, PostDispatch);
                if scenario != "confirmed" {
                    return Err(refused(scenario));
                }
            }
            Ok(())
        },
        || Ok(proof()),
        |gate| {
            gate().map_err(NativeMenuDismissError::BeforeDispatch)?;
            sent.set(sent.get() + 1);
            Ok(())
        },
        |gate| {
            gate()?;
            // Confirmation makes no additional mutation and retains a final
            // fence after its native readback, as native::confirm does.
            gate()
        },
    );
    assert_eq!(sent.get(), 1);
    if scenario == "confirmed" {
        assert!(result.is_ok());
        assert_eq!(
            *phases.borrow(),
            [
                PreDispatch,
                PreDispatch,
                PreDispatch,
                PostDispatch,
                PostDispatch
            ]
        );
    } else {
        assert!(matches!(
            result,
            Err(NativeMenuDismissError::AfterDispatch(_))
        ));
        assert_eq!(
            *phases.borrow(),
            [PreDispatch, PreDispatch, PreDispatch, PostDispatch]
        );
    }
}

#[rstest]
#[case("gone_before_read")]
#[case("destroyed_during_read")]
#[case("read_error_still_alive")]
#[case("reused_instance")]
#[case("still_visible")]
#[case("hidden_same_instance")]
fn popup_confirmation_distinguishes_destruction_from_live_errors_and_reuse(#[case] scenario: &str) {
    let expected = proof().popup;
    let calls = RefCell::new(Vec::new());
    let exists_calls = Cell::new(0);
    let result = popup_hidden_or_gone(
        &expected,
        || {
            calls.borrow_mut().push("exists");
            exists_calls.set(exists_calls.get() + 1);
            scenario != "gone_before_read"
                && (scenario != "destroyed_during_read" || exists_calls.get() == 1)
        },
        || {
            calls.borrow_mut().push("read");
            if matches!(scenario, "destroyed_during_read" | "read_error_still_alive") {
                return Err(UiaError::OperationFailed("original read error 87".into()));
            }
            let mut actual = expected;
            if scenario == "reused_instance" {
                actual.instance.window_class_hash += 1;
            }
            if scenario == "hidden_same_instance" {
                actual.visible = false;
            }
            Ok(actual)
        },
    );
    match scenario {
        "gone_before_read" => {
            assert!(result.unwrap());
            assert_eq!(*calls.borrow(), ["exists"]);
        }
        "destroyed_during_read" => {
            assert!(result.unwrap());
            assert_eq!(*calls.borrow(), ["exists", "read", "exists"]);
        }
        "read_error_still_alive" => {
            assert!(
                matches!(result, Err(UiaError::OperationFailed(ref detail)) if detail == "original read error 87")
            );
            assert_eq!(*calls.borrow(), ["exists", "read", "exists"]);
        }
        "reused_instance" => {
            assert!(
                matches!(result, Err(UiaError::InvalidTarget(ref detail)) if detail.contains("HWND was reused"))
            );
            assert_eq!(*calls.borrow(), ["exists", "read"]);
        }
        _ => {
            assert_eq!(result.unwrap(), scenario == "hidden_same_instance");
            assert_eq!(*calls.borrow(), ["exists", "read"]);
        }
    }
}

#[rstest]
#[case("stop")]
#[case("desktop")]
#[case("owner_reuse")]
#[case("popup_reuse")]
fn actual_sender_rechecks_authority_after_thread_scheduling(#[case] scenario: &'static str) {
    use std::sync::{
        Arc, Barrier,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    };
    let scheduled = Arc::new(Barrier::new(2));
    let changed = Arc::new(AtomicBool::new(false));
    let messages = AtomicUsize::new(0);
    let expected = proof();
    let controller_barrier = Arc::clone(&scheduled);
    let controller_changed = Arc::clone(&changed);
    let controller = std::thread::spawn(move || {
        controller_barrier.wait();
        controller_changed.store(true, Ordering::Release);
        controller_barrier.wait();
    });
    let caller_thread = std::thread::current().id();
    let result = run_on_sender(|| {
        assert_ne!(std::thread::current().id(), caller_thread);
        // Freeze the real production sender after creation. A caller-side
        // cached permit would miss each change made while it is unscheduled.
        scheduled.wait();
        scheduled.wait();
        run_sequence(
            &expected,
            |_| {
                if changed.load(Ordering::Acquire) && matches!(scenario, "stop" | "desktop") {
                    Err(refused("current lifecycle or desktop revoked"))
                } else {
                    Ok(())
                }
            },
            || {
                let mut current = expected.clone();
                if changed.load(Ordering::Acquire) {
                    if scenario == "owner_reuse" {
                        current.owner.instance.process_creation_time_100ns += 1;
                    }
                    if scenario == "popup_reuse" {
                        current.popup.instance.window_class_hash += 1;
                    }
                }
                Ok(current)
            },
            |_| {
                messages.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
            |_| panic!("no post-read without a message"),
        )
    });
    controller.join().unwrap();
    assert!(matches!(
        result,
        Err(NativeMenuDismissError::BeforeDispatch(_))
    ));
    assert_eq!(messages.load(Ordering::SeqCst), 0);
}

#[rstest]
fn child_menu_owner_capture_handle_is_allowed_only_when_explicitly_verified() {
    let mut actual = proof();
    actual.capture_window_handle = 200;
    let target = UiaTarget {
        process_id: 42,
        window_handle: 99,
    };
    assert!(validate_proof(target, &actual, true, &[99], 0).is_err());
    actual.child_menu_owner_window_handle = Some(200);
    assert!(validate_proof(target, &actual, true, &[99], 0).is_ok());

    let mut swapped_child = actual.clone();
    swapped_child.child_menu_owner_window_handle = Some(201);
    assert_ne!(actual, swapped_child);
    assert!(validate_proof(target, &swapped_child, true, &[99], 0).is_err());

    for invalid in [0, 99, 100] {
        let mut bad = proof();
        bad.child_menu_owner_window_handle = Some(invalid);
        assert!(
            validate_proof(target, &bad, true, &[99], 0).is_err(),
            "child_menu_owner_window_handle={invalid}"
        );
    }
}

#[rstest]
fn send_once_classifies_invalid_child_owner_as_before_dispatch() {
    let mut actual = proof();
    // Non-existent / invalid child handle must fail before SendMessageTimeoutW
    // and therefore report BeforeDispatch, never AfterDispatch.
    actual.child_menu_owner_window_handle = Some(actual.popup.window_handle);
    let err = native::send_once(&actual).expect_err("invalid child owner must be refused");
    assert!(
        matches!(err, NativeMenuDismissError::BeforeDispatch(_)),
        "expected BeforeDispatch, got {err:?}"
    );
}

#[rstest]
fn unprovable_menu_owner_error_reports_numeric_diagnostics() {
    let error = native::resolve_menu_owner(std::process::id(), 1, std::ptr::null_mut())
        .expect_err("null menu owner must be refused");
    let message = error.to_string();
    for expected in [
        "native_menu_inactive_or_unproven",
        "menu_owner=0",
        "root=0",
        "owner_pid=0",
        "owner_thread=0",
        "detail=",
    ] {
        assert!(
            message.contains(expected),
            "missing {expected} in {message}"
        );
    }
}

#[cfg(windows)]
#[rstest]
fn real_child_window_menu_owner_resolves_to_same_thread_root_and_dismisses() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    };
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
        UI::WindowsAndMessaging::*,
    };

    const WM_OPEN_CHILD_MENU: u32 = WM_APP + 51;

    #[derive(Default)]
    struct State {
        returned: AtomicUsize,
        selected: AtomicUsize,
        cancel_seen_on_child: AtomicUsize,
    }

    unsafe extern "system" fn root_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, msg, w, l) }
    }

    unsafe extern "system" fn child_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if msg == WM_NCCREATE {
            let create = unsafe { &*(l as *const CREATESTRUCTW) };
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize) };
        }
        let state = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const State;
        if !state.is_null() && msg == WM_CANCELMODE {
            unsafe { (*state).cancel_seen_on_child.fetch_add(1, Ordering::SeqCst) };
        }
        if !state.is_null() && msg == WM_OPEN_CHILD_MENU {
            unsafe {
                let menu = CreatePopupMenu();
                assert!(!menu.is_null());
                let label: Vec<u16> = "Child menu item".encode_utf16().chain([0]).collect();
                assert_ne!(AppendMenuW(menu, MF_STRING, 7, label.as_ptr()), 0);
                let selected = TrackPopupMenu(
                    menu,
                    TPM_RETURNCMD | TPM_NONOTIFY,
                    40,
                    40,
                    0,
                    hwnd,
                    std::ptr::null(),
                );
                (*state).selected.store(selected as usize, Ordering::SeqCst);
                (*state).returned.fetch_add(1, Ordering::SeqCst);
                DestroyMenu(menu);
            }
            return 0;
        }
        unsafe { DefWindowProcW(hwnd, msg, w, l) }
    }

    let state = Arc::new(State::default());
    let worker_state = Arc::clone(&state);
    let (tx, rx) = mpsc::sync_channel(1);
    let worker = std::thread::spawn(move || unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let root_class: Vec<u16> = format!("DccCuaMenuRootTest{}", GetCurrentThreadId())
            .encode_utf16()
            .chain([0])
            .collect();
        let child_class: Vec<u16> = format!("DccCuaMenuChildTest{}", GetCurrentThreadId())
            .encode_utf16()
            .chain([0])
            .collect();
        let root_wc = WNDCLASSW {
            lpfnWndProc: Some(root_proc),
            hInstance: instance,
            lpszClassName: root_class.as_ptr(),
            ..Default::default()
        };
        let child_wc = WNDCLASSW {
            lpfnWndProc: Some(child_proc),
            hInstance: instance,
            lpszClassName: child_class.as_ptr(),
            ..Default::default()
        };
        assert_ne!(RegisterClassW(&root_wc), 0);
        assert_ne!(RegisterClassW(&child_wc), 0);
        let root = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            root_class.as_ptr(),
            root_class.as_ptr(),
            WS_POPUP,
            10,
            10,
            120,
            80,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            Arc::as_ptr(&worker_state).cast(),
        );
        assert!(!root.is_null());
        let child = CreateWindowExW(
            0,
            child_class.as_ptr(),
            child_class.as_ptr(),
            WS_CHILD | WS_VISIBLE,
            0,
            0,
            100,
            24,
            root,
            std::ptr::null_mut(),
            instance,
            Arc::as_ptr(&worker_state).cast(),
        );
        assert!(!child.is_null());
        tx.send((
            root as usize as u64,
            child as usize as u64,
            GetCurrentThreadId(),
        ))
        .unwrap();
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        DestroyWindow(child);
        DestroyWindow(root);
        UnregisterClassW(child_class.as_ptr(), instance);
        UnregisterClassW(root_class.as_ptr(), instance);
    });

    let (root_hwnd, child_hwnd, thread_id) =
        rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();

    struct FixtureGuard {
        child_hwnd: u64,
        thread_id: u32,
        worker: Option<std::thread::JoinHandle<()>>,
    }
    impl Drop for FixtureGuard {
        fn drop(&mut self) {
            unsafe {
                SendMessageTimeoutW(
                    self.child_hwnd as usize as HWND,
                    WM_CANCELMODE,
                    0,
                    0,
                    SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
                    250,
                    std::ptr::null_mut(),
                );
                PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0);
            }
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
        }
    }
    let _guard = FixtureGuard {
        child_hwnd,
        thread_id,
        worker: Some(worker),
    };

    assert_ne!(
        unsafe { PostMessageW(child_hwnd as usize as HWND, WM_OPEN_CHILD_MENU, 0, 0) },
        0
    );

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let proof = loop {
        let found = native::popups(std::process::id(), thread_id).unwrap_or_default();
        if let [popup_hwnd] = found.as_slice()
            && let Ok(proof) = read_exact_native_menu(UiaTarget {
                process_id: std::process::id(),
                window_handle: *popup_hwnd,
            })
        {
            break proof;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "child-owned #32768 popup never established native menu proof"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    };

    assert_eq!(proof.owner.window_handle, root_hwnd);
    assert_eq!(proof.child_menu_owner_window_handle, Some(child_hwnd));
    let outcome = dismiss_exact_native_menu(&proof, |_| Ok(()))
        .expect("dismiss_exact_native_menu must succeed for child-owned menu");
    assert!(outcome.popup_hidden_or_gone && outcome.menu_inactive && outcome.owner_alive);
    assert_eq!(state.selected.load(Ordering::SeqCst), 0);
    assert_eq!(state.returned.load(Ordering::SeqCst), 1);
    assert_eq!(state.cancel_seen_on_child.load(Ordering::SeqCst), 1);
}
