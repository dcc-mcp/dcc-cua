//! One cooperating writer per exact Windows target across independent Hosts. The
//! ordinary Host foreground guard remains responsible for physical input.
//! Wait before opening a task. A blocked process owns no grants or views.
use std::marker::PhantomData;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use tokio::sync::oneshot;

use windows_sys::Win32::{
    Foundation::{WAIT_ABANDONED_0, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{
        CreateEventW, CreateMutexW, OpenProcess, PROCESS_SYNCHRONIZE, ReleaseMutex, SetEvent,
        WaitForMultipleObjects,
    },
};

pub(super) struct WindowTurn {
    mutex: OwnedHandle,
    stop: OwnedHandle,
    committed: bool,
    contended: bool,
    // The command runs on one thread. A Windows mutex must be released on
    // its owner thread, even if a subsequent await is cancelled.
    _owner: PhantomData<Rc<()>>,
}

impl WindowTurn {
    pub(super) fn acquire(pid: u32, hwnd: u64, millis: u32) -> Result<Self, &'static str> {
        Self::acquire_inner(pid, hwnd, millis, None)
    }

    fn acquire_inner(
        pid: u32,
        hwnd: u64,
        millis: u32,
        cancel: Option<&OwnedHandle>,
    ) -> Result<Self, &'static str> {
        let name = format!(r"Local\DccCuaCheckedPlanV1-{pid}-{hwnd}");
        // SAFETY: request only synchronization, do not inherit the handle.
        let raw = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        if raw.is_null() {
            return Err("target_unavailable");
        }
        // SAFETY: the successful OpenProcess call transfers a unique handle.
        let process = unsafe { OwnedHandle::from_raw_handle(raw) };
        Self::wait(&name, &process, millis, cancel)
    }

    fn wait(
        name: &str,
        process: &OwnedHandle,
        millis: u32,
        cancel: Option<&OwnedHandle>,
    ) -> Result<Self, &'static str> {
        // All parked processes keep this manual-reset event alive. After an
        // interruption, nobody already waiting can silently take over. No
        // durable grant or poison bit survives the last participant.
        let stopped: Vec<_> = format!("{name}-stopped")
            .encode_utf16()
            .chain([0])
            .collect();
        // SAFETY: the name is valid for this call. The handle is not inherited.
        let raw = unsafe { CreateEventW(std::ptr::null(), 1, 0, stopped.as_ptr()) };
        if raw.is_null() {
            return Err("queue_unavailable");
        }
        // SAFETY: a non-null event handle must be closed once.
        let stop = unsafe { OwnedHandle::from_raw_handle(raw) };
        let name: Vec<_> = name.encode_utf16().chain([0]).collect();
        // SAFETY: the UTF-16 name is valid through the call. No ownership
        // is requested at creation and no child inherits this mutex.
        let raw = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        if raw.is_null() {
            return Err("queue_unavailable");
        }
        // SAFETY: a non-null CreateMutexW result must be closed once.
        let mutex = unsafe { OwnedHandle::from_raw_handle(raw) };
        let mut handles = vec![process.as_raw_handle(), stop.as_raw_handle()];
        if let Some(cancel) = cancel {
            handles.push(cancel.as_raw_handle());
        }
        let mutex_index = handles.len() as u32;
        handles.push(mutex.as_raw_handle());
        let wait = |timeout| {
            // SAFETY: independent live handles through both calls. Process
            // exit, interruption and cancellation precede the mutex.
            unsafe { WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, timeout) }
        };
        let first = wait(0);
        let contended = first == WAIT_TIMEOUT;
        let result = if contended && millis > 0 {
            wait(millis)
        } else {
            first
        };
        match result {
            WAIT_OBJECT_0 => Err("target_exited"),
            status if status == WAIT_OBJECT_0 + 1 => Err("previous_plan_stopped"),
            status if status == WAIT_OBJECT_0 + mutex_index => Ok(Self {
                contended,
                mutex,
                stop,
                committed: false,
                _owner: PhantomData,
            }),
            status if status == WAIT_OBJECT_0 + 2 => Err("queue_cancelled"),
            status if status == WAIT_ABANDONED_0 + mutex_index => {
                // SAFETY: WAIT_ABANDONED transfers ownership. A predecessor
                // may have sent input. This waiter must not continue.
                unsafe {
                    SetEvent(stop.as_raw_handle());
                    ReleaseMutex(mutex.as_raw_handle());
                }
                Err("previous_owner_lost")
            }
            WAIT_TIMEOUT => Err("queue_timeout"),
            _ => Err("queue_unavailable"),
        }
    }
    pub(super) fn contended(&self) -> bool {
        self.contended
    }

    /// Call only after all actions were acknowledged and cleanup succeeded.
    pub(super) fn commit(&mut self) {
        self.committed = true;
    }
}

impl Drop for WindowTurn {
    fn drop(&mut self) {
        // SAFETY: ownership was acquired on this thread. WindowTurn cannot
        // move to another thread and the handle outlives this call.
        unsafe {
            if !self.committed {
                SetEvent(self.stop.as_raw_handle());
            }
            ReleaseMutex(self.mutex.as_raw_handle());
        }
    }
}

// A Windows mutex is thread-affine. A dedicated parked thread owns it while
// the async server may move between runtime workers. Only a one-shot receipt
// crosses threads. Disconnect before handoff cancels the kernel wait.
#[derive(Debug)]
pub(crate) struct AsyncWindowTurn {
    release: mpsc::SyncSender<bool>,
    done: oneshot::Receiver<()>,
    pub(crate) waited: bool,
}

struct Pending(Arc<OwnedHandle>);
impl Drop for Pending {
    fn drop(&mut self) {
        // SAFETY: our last local reference outlives this call.
        unsafe { SetEvent(self.0.as_raw_handle()) };
    }
}

impl AsyncWindowTurn {
    pub(crate) async fn acquire(pid: u32, hwnd: u64, millis: u32) -> Result<Self, &'static str> {
        // SAFETY: unnamed, non-inheritable, initially unsignaled event.
        let raw = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if raw.is_null() {
            return Err("queue_unavailable");
        }
        // SAFETY: this event is owned exactly once within the shared handle.
        let cancel = Arc::new(unsafe { OwnedHandle::from_raw_handle(raw) });
        let pending = Pending(cancel.clone());
        let (answer, ready) = oneshot::channel();
        let (release, owner) = mpsc::sync_channel(1);
        let (closed, done) = oneshot::channel();
        std::thread::Builder::new()
            .name("dcc-cua-window-turn".into())
            .spawn(move || {
                match WindowTurn::acquire_inner(pid, hwnd, millis, Some(&cancel)) {
                    Ok(mut turn) => {
                        if answer.send(Ok(turn.contended())).is_err() || owner.recv() == Ok(true) {
                            turn.commit();
                        }
                        drop(turn);
                    }
                    Err(error) => {
                        let _ = answer.send(Err(error));
                    }
                }
                let _ = closed.send(());
            })
            .map_err(|_| "queue_unavailable")?;
        let waited = ready.await.map_err(|_| "queue_unavailable")??;
        drop(pending);
        Ok(Self {
            release,
            done,
            waited,
        })
    }

    pub(crate) async fn finish(self, success: bool) {
        let _ = self.release.send(success);
        let _ = self.done.await;
    }
}
