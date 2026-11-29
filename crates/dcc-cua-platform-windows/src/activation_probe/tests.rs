use super::*;
mod activation_integration;
use rstest::rstest;
use std::sync::{
    Arc, Barrier, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc::{Receiver, SyncSender, sync_channel},
};
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, SetLastError, WPARAM},
    Graphics::Gdi::{GetStockObject, WHITE_BRUSH},
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::{
        CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
        GWLP_USERDATA, GetMessageW, GetWindowLongPtrW, MSG, PostMessageW, PostQuitMessage,
        RegisterClassW, SetWindowLongPtrW, TranslateMessage, UnregisterClassW, WM_APP, WM_CLOSE,
        WM_ERASEBKGND, WM_NCCREATE, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    },
};

struct Fixture {
    window: HWND,
    worker: Option<std::thread::JoinHandle<()>>,
    gate: Arc<QueueGate>,
}

struct QueueGate {
    entered: Mutex<Option<SyncSender<()>>>,
    exited: Mutex<Option<SyncSender<()>>>,
    release: AtomicBool,
}

impl QueueGate {
    fn new() -> Self {
        Self {
            entered: Mutex::new(None),
            exited: Mutex::new(None),
            release: AtomicBool::new(true),
        }
    }
}

fn signal(slot: &Mutex<Option<SyncSender<()>>>) {
    let sender = slot
        .lock()
        .expect("the owned fixture signal state must be usable")
        .take();
    if let Some(sender) = sender {
        let _ = sender.send(());
    }
}

struct QueueBlockGuard {
    gate: Arc<QueueGate>,
    exited: Option<Receiver<()>>,
}

impl QueueBlockGuard {
    fn release(&mut self) {
        self.gate.release.store(true, Ordering::SeqCst);
        if let Some(exited) = self.exited.take() {
            exited
                .recv_timeout(Duration::from_secs(5))
                .expect("the owned fixture callback must return after explicit release");
        }
    }
}

impl Drop for QueueBlockGuard {
    fn drop(&mut self) {
        self.gate.release.store(true, Ordering::SeqCst);
    }
}

static FIXTURE_INDEX: AtomicUsize = AtomicUsize::new(0);

unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if message == WM_NCCREATE {
        let create = unsafe { &*(l as *const CREATESTRUCTW) };
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, create.lpCreateParams as isize) };
    }
    if message == WM_CLOSE {
        unsafe { PostQuitMessage(0) };
        return 0;
    }
    if message == WM_APP + 7 {
        let gate = unsafe { &*(GetWindowLongPtrW(window, GWLP_USERDATA) as *const QueueGate) };
        signal(&gate.entered);
        while !gate.release.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(1));
        }
        return 1;
    }
    if message == WM_ERASEBKGND {
        return 1;
    }
    unsafe { DefWindowProcW(window, message, w, l) }
}

impl Fixture {
    fn new() -> Self {
        let gate = Arc::new(QueueGate::new());
        let ready = Arc::new(Barrier::new(2));
        let (sender, receiver) = sync_channel(1);
        let worker = {
            let gate = Arc::clone(&gate);
            let ready = Arc::clone(&ready);
            std::thread::spawn(move || unsafe {
                let class = format!(
                    "DccCuaActivationProbeDiagnosticFixture{}",
                    FIXTURE_INDEX.fetch_add(1, Ordering::SeqCst)
                )
                .encode_utf16()
                .chain(Some(0))
                .collect::<Vec<_>>();
                let instance = GetModuleHandleW(std::ptr::null());
                let definition = WNDCLASSW {
                    lpfnWndProc: Some(procedure),
                    hInstance: instance,
                    lpszClassName: class.as_ptr(),
                    hbrBackground: GetStockObject(WHITE_BRUSH) as _,
                    ..std::mem::zeroed()
                };
                assert_ne!(RegisterClassW(&definition), 0);
                let title = "activation probe diagnostic owned fixture"
                    .encode_utf16()
                    .chain(Some(0))
                    .collect::<Vec<_>>();
                let window = CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                    class.as_ptr(),
                    title.as_ptr(),
                    WS_POPUP,
                    0,
                    0,
                    8,
                    8,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    instance,
                    Arc::as_ptr(&gate).cast(),
                );
                assert!(!window.is_null());
                sender.send(window as usize as u64).unwrap();
                ready.wait();
                let mut message: MSG = std::mem::zeroed();
                while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&message);
                    let blocking = message.message == WM_APP + 7;
                    DispatchMessageW(&message);
                    if blocking {
                        signal(&gate.exited);
                    }
                }
                DestroyWindow(window);
                UnregisterClassW(class.as_ptr(), instance);
            })
        };
        let window = receiver.recv_timeout(Duration::from_secs(5)).unwrap() as HWND;
        ready.wait();
        Self {
            window,
            worker: Some(worker),
            gate,
        }
    }

    fn start_delayed_queue(&self) -> QueueBlockGuard {
        let (entered_sender, entered_receiver) = sync_channel(1);
        let (exited_sender, exited_receiver) = sync_channel(1);
        *self
            .gate
            .entered
            .lock()
            .expect("the owned fixture signal state must be usable") = Some(entered_sender);
        *self
            .gate
            .exited
            .lock()
            .expect("the owned fixture signal state must be usable") = Some(exited_sender);
        self.gate.release.store(false, Ordering::SeqCst);
        let blocked = QueueBlockGuard {
            gate: Arc::clone(&self.gate),
            exited: Some(exited_receiver),
        };
        let posted = unsafe { PostMessageW(self.window, WM_APP + 7, 0, 0) };
        assert_ne!(
            posted, 0,
            "the owned fixture must post its blocking callback"
        );
        entered_receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("the owned fixture must acknowledge callback entry");
        blocked
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(self.window, WM_CLOSE, 0, 0)
        };
        if let Some(worker) = self.worker.take() {
            worker.join().unwrap();
        }
    }
}

#[rstest]
fn typed_probe_failure_preserves_the_existing_operation_failure_message() {
    assert_eq!(ACTIVATION_INPUT_SYNC_TIMEOUT_MS, 1_000);
    let message = "a window input queue did not answer the bounded activation responsiveness probe";
    let failure = UiaError::ActivationProbeFailed(ActivationProbeDiagnostic {
        role: ActivationProbeRole::Target,
        phase: ActivationProbePhase::FinalSynchronization,
        elapsed_micros: 40_000,
        timeout_ms: ACTIVATION_INPUT_SYNC_TIMEOUT_MS,
        os_error: 1460,
    });
    assert_eq!(
        failure.to_string(),
        UiaError::OperationFailed(message.into()).to_string()
    );
}

#[rstest]
fn responsive_owned_queue_still_accepts_the_unchanged_probe() {
    let fixture = Fixture::new();
    assert!(
        probe_activation_input_queue(
            fixture.window,
            ActivationProbeRole::Target,
            ActivationProbePhase::FinalSynchronization,
        )
        .is_ok()
    );
    assert!(
        probe_activation_input_queue(
            fixture.window,
            ActivationProbeRole::Foreground,
            ActivationProbePhase::BeforeInputAttachment,
        )
        .is_ok()
    );
}

#[rstest]
#[case(
    ActivationProbeRole::Target,
    ActivationProbePhase::FinalSynchronization
)]
#[case(
    ActivationProbeRole::Foreground,
    ActivationProbePhase::BeforeInputAttachment
)]
fn delayed_owned_queue_records_role_phase_elapsed_and_bound(
    #[case] role: ActivationProbeRole,
    #[case] phase: ActivationProbePhase,
) {
    let fixture = Fixture::new();
    let mut blocked = fixture.start_delayed_queue();
    let started = Instant::now();
    let error = probe(fixture.window, role, phase, 40).unwrap_err();
    let elapsed = started.elapsed();
    assert!(
        error
            .to_string()
            .contains("did not answer the bounded activation responsiveness probe")
    );
    let UiaError::ActivationProbeFailed(diagnostic) = error else {
        panic!("a failed probe must remain a typed refusal");
    };
    assert_eq!(diagnostic.role, role);
    assert_eq!(diagnostic.phase, phase);
    assert_eq!(diagnostic.timeout_ms, 40);
    assert!(diagnostic.elapsed_micros <= elapsed.as_micros() as u64);
    assert!(diagnostic.elapsed_micros >= 20_000);
    let encoded = serde_json::to_value(&diagnostic).unwrap();
    assert_eq!(encoded.as_object().unwrap().len(), 5);
    println!("probe diagnostic {encoded}");
    blocked.release();
    assert!(
        probe_activation_input_queue(
            fixture.window,
            ActivationProbeRole::Target,
            ActivationProbePhase::FinalSynchronization,
        )
        .is_ok()
    );
}

#[rstest]
fn probe_clears_last_error_before_each_call() {
    let fixture = Fixture::new();
    unsafe { SetLastError(1234) };
    assert!(
        probe_activation_input_queue(
            fixture.window,
            ActivationProbeRole::Target,
            ActivationProbePhase::BeforeInputAttachment,
        )
        .is_ok()
    );
    let mut blocked = fixture.start_delayed_queue();
    let UiaError::ActivationProbeFailed(diagnostic) = probe(
        fixture.window,
        ActivationProbeRole::Target,
        ActivationProbePhase::FinalSynchronization,
        40,
    )
    .unwrap_err() else {
        panic!("delayed queue must fail");
    };
    assert_ne!(
        diagnostic.os_error, 1234,
        "a failed probe must clear stale Win32 error state"
    );
    assert!(!format!("{diagnostic:?}").is_empty());
    blocked.release();
}
