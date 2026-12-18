use super::*;
use dcc_cua_platform_windows::ExactWindowPixelInstanceEvidence;

fn state() -> ExactWindowNativeState {
    ExactWindowNativeState {
        process_id: 42,
        window_handle: 7,
        bounds: Some([0, 0, 1200, 810]),
        visible_bounds: Some([0, 0, 1200, 810]),
        dpi: 96,
        visible: true,
        minimized: false,
        maximized: false,
        foreground: true,
        instance: ExactWindowPixelInstanceEvidence {
            process_creation_time_100ns: 3,
            window_thread_id: 4,
            window_class_hash: 5,
            owner_window_handle: 0,
        },
    }
}

fn observed() -> Flow<u32> {
    Flow::Located(Pending {
        reference: "opaque".into(),
        state: state(),
        generation: 3,
        expires: Instant::now() + TTL,
        target: 17,
        watch: Watch {
            lost: Arc::new(AtomicBool::new(false)),
            task: None,
        },
    })
}

#[test]
fn workbench_auto_cannot_deliver_before_presentation_or_twice() {
    let now = Instant::now();
    assert!(
        observed()
            .receipt("opaque", Some("ack"), state(), 3, now)
            .is_none()
    );
    let mut flow = observed();
    let pending = flow
        .take()
        .receipt("opaque", None, state(), 3, now)
        .unwrap();
    assert!(
        flow.take()
            .receipt("opaque", None, state(), 3, now)
            .is_none()
    );
    flow = Flow::Presented(pending, "ack".to_owned());
    let mut deliveries = 0;
    for _ in 0..2 {
        if let Some(item) = flow.take().receipt("opaque", Some("ack"), state(), 3, now) {
            assert_eq!(item.target, 17);
            deliveries += 1;
        }
    }
    assert_eq!(deliveries, 1);
}

#[test]
fn workbench_auto_refuses_changed_context_and_consumes_the_receipt() {
    for failure in [
        "lost",
        "focus",
        "dpi",
        "shift",
        "instance",
        "esc",
        "expired",
        "wrong_ack",
        "wrong_ref",
    ] {
        let now = Instant::now();
        let pending = observed().receipt("opaque", None, state(), 3, now).unwrap();
        let mut current = state();
        let (mut reference, mut ack, mut epoch, mut at) = ("opaque", "ack", 3, now);
        match failure {
            "lost" => pending.watch.lost.store(true, Ordering::Release),
            "focus" => current.foreground = false,
            "dpi" => current.dpi = 144,
            "shift" => current.bounds = Some([1, 2, 1200, 810]),
            "instance" => current.instance.process_creation_time_100ns += 1,
            "esc" => epoch += 1,
            "expired" => at = pending.expires,
            "wrong_ack" => ack = "other",
            "wrong_ref" => reference = "other",
            _ => unreachable!(),
        }
        let mut flow = Flow::Presented(pending, "ack".to_owned());
        assert!(
            flow.take()
                .receipt(reference, Some(ack), current, epoch, at)
                .is_none(),
            "{failure}"
        );
        assert!(
            flow.take()
                .receipt("opaque", Some("ack"), state(), 3, now)
                .is_none()
        );
    }
}
