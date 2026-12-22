use rstest::rstest;

use super::*;

#[rstest]
fn descriptor_uses_cua_shared_memory_shape() {
    let image = SharedImage::from_bytes(b"png", "image/png").unwrap();
    let descriptor = image.descriptor();
    assert!(descriptor.name.starts_with("cua_"));
    assert_eq!(descriptor.length, 3);
    assert_eq!(descriptor.mime_type, "image/png");
    let opened = ipckit::SharedMemory::open(&descriptor.name).unwrap();
    let header = opened.read(0, HEADER_SIZE).unwrap();
    assert_eq!(
        u64::from_ne_bytes(header[0..8].try_into().unwrap()),
        HEADER_MAGIC
    );
    assert_eq!(u64::from_ne_bytes(header[8..16].try_into().unwrap()), 3);
    assert_eq!(&opened.read(HEADER_SIZE, 3).unwrap(), b"png");
}

#[rstest]
fn reader_opens_and_reads_host_owned_image() {
    let image = SharedImage::from_bytes(b"png", "image/png").unwrap();
    let reader = SharedImageReader::open(image.descriptor().clone()).unwrap();
    assert_eq!(reader.read().unwrap(), b"png");
    assert_eq!(reader.descriptor().mime_type, "image/png");
}

#[rstest]
fn image_size_is_bounded() {
    assert!(matches!(
        SharedImage::from_bytes(&vec![0; MAX_IMAGE_BYTES + 1], "image/png"),
        Err(SharedImageError::TooLarge)
    ));
}

#[rstest]
fn mailbox_reuses_slots_and_returns_latest_frame() {
    let mut mailbox = SharedFrameMailbox::create(1024).unwrap();
    let reader = SharedFrameMailboxReader::open(mailbox.descriptor().clone()).unwrap();
    assert!(reader.poll_latest(0).unwrap().is_none());
    assert!(!reader.is_dirty().unwrap());

    for seq in 1..=10_u64 {
        let payload = vec![seq as u8; 16 + seq as usize];
        let assigned = mailbox
            .publish(&payload, 100 + seq as u32, 200, seq * 1_000)
            .unwrap();
        assert_eq!(assigned, seq);
    }
    assert!(reader.is_dirty().unwrap());
    let latest = reader
        .poll_latest(0)
        .unwrap()
        .expect("latest frame present");
    assert_eq!(latest.sequence, 10);
    assert_eq!(latest.width, 110);
    assert_eq!(latest.height, 200);
    assert_eq!(latest.timestamp_ns, 10_000);
    assert_eq!(latest.data, vec![10_u8; 26]);
    assert!(!reader.is_dirty().unwrap());
    assert!(reader.poll_latest(10).unwrap().is_none());

    // A subsequent publish marks the mailbox dirty again.
    let seq11 = mailbox.publish(&[11_u8; 16], 111, 200, 11_000).unwrap();
    assert_eq!(seq11, 11);
    assert!(reader.is_dirty().unwrap());
    let frame11 = reader.poll_latest(10).unwrap().expect("frame 11 present");
    assert_eq!(frame11.sequence, 11);
    assert!(!reader.is_dirty().unwrap());
}

#[rstest]
fn mailbox_rejects_oversized_and_empty_frames() {
    let mut mailbox = SharedFrameMailbox::create(8).unwrap();
    assert!(matches!(
        mailbox.publish(&[], 1, 1, 0),
        Err(SharedImageError::Empty)
    ));
    assert!(matches!(
        mailbox.publish(&[0; 9], 1, 1, 0),
        Err(SharedImageError::TooLarge)
    ));
}

#[rstest]
fn interactive_offer_skips_busy_slots_and_publishes_newest_after_release() {
    let mut mailbox = SharedFrameMailbox::create(64).unwrap();
    let reader = SharedFrameMailboxReader::open(mailbox.descriptor().clone()).unwrap();
    assert_eq!(
        mailbox.try_publish_latest(b"first", 1, 1, 10).unwrap(),
        Some(1)
    );
    // Model two slower readers still holding their prior samples. The current
    // frame stays available throughout, while the producer skips a stale offer.
    let latest = mailbox.latest_slot.unwrap();
    let busy: Vec<_> = (0..MAILBOX_SLOT_COUNT)
        .filter(|slot| *slot != latest)
        .map(|slot| mailbox_slot_offset(slot, 64).unwrap())
        .collect();
    for &offset in &busy {
        atomic_u64_at(&mailbox.memory, offset).store(MAILBOX_SLOT_READER_INC, Ordering::Release);
    }
    assert_eq!(
        mailbox.try_publish_latest(b"stale", 1, 1, 20).unwrap(),
        None
    );
    assert_eq!(reader.poll_latest(0).unwrap().unwrap().data, b"first");
    for &offset in &busy {
        atomic_u64_at(&mailbox.memory, offset).store(0, Ordering::Release);
    }
    assert_eq!(
        mailbox.try_publish_latest(b"newest", 1, 1, 30).unwrap(),
        Some(2)
    );
    let frame = reader.poll_latest(1).unwrap().unwrap();
    assert_eq!(frame.data, b"newest");
    assert_eq!(frame.timestamp_ns, 30);
    assert_eq!(frame.sequence, 2);
}

// Run explicitly with --ignored --nocapture. A deterministic pinned-slot
// scenario isolates producer contention, not camera, encoder or model latency.
#[rstest]
#[ignore = "synthetic producer contention measurement"]
fn measure_pinned_slot_offer_latency() {
    let mut mailbox = SharedFrameMailbox::create(64).unwrap();
    mailbox.publish(b"first", 1, 1, 10).unwrap();
    for slot in 0..MAILBOX_SLOT_COUNT {
        if Some(slot) != mailbox.latest_slot {
            let offset = mailbox_slot_offset(slot, 64).unwrap();
            atomic_u64_at(&mailbox.memory, offset)
                .store(MAILBOX_SLOT_READER_INC, Ordering::Release);
        }
    }
    let mut bounded = Vec::with_capacity(100);
    let mut retrying = Vec::with_capacity(100);
    for _ in 0..100 {
        let start = std::time::Instant::now();
        assert_eq!(mailbox.try_publish_latest(b"next", 1, 1, 20).unwrap(), None);
        bounded.push(start.elapsed());
        let start = std::time::Instant::now();
        assert!(matches!(
            mailbox.publish(b"next", 1, 1, 20),
            Err(SharedImageError::Ipc(_))
        ));
        retrying.push(start.elapsed());
    }
    bounded.sort_unstable();
    retrying.sort_unstable();
    println!(
        "100 pinned-slot offers, retrying p50/p95 {:?}/{:?}; one-scan p50/p95 {:?}/{:?}",
        retrying[49], retrying[94], bounded[49], bounded[94]
    );
}

#[rstest]
fn mailbox_detects_in_flight_torn_write() {
    let mut mailbox = SharedFrameMailbox::create(64).unwrap();
    let reader = SharedFrameMailboxReader::open(mailbox.descriptor().clone()).unwrap();
    let _ = mailbox.publish(b"complete-frame", 4, 4, 42).unwrap();
    // Simulate an interrupted producer holding slot 0 write ownership.
    let slot0 = mailbox_slot_offset(0, 64).unwrap();
    atomic_u64_at(&mailbox.memory, slot0).store(MAILBOX_SLOT_WRITING, Ordering::Release);
    assert!(reader.poll_latest(0).unwrap().is_none());
}

#[rstest]
fn mailbox_handles_unaligned_capacity_and_concurrent_readers() {
    let mut mailbox = SharedFrameMailbox::create(37).unwrap();
    let descriptor = mailbox.descriptor().clone();
    let readers: Vec<_> = (0..2)
        .map(|_| {
            let desc = descriptor.clone();
            std::thread::spawn(move || {
                let reader = SharedFrameMailboxReader::open(desc).unwrap();
                let mut last_seq = 0_u64;
                let mut seen = 0_usize;
                while last_seq < 500 {
                    if let Some(frame) = reader.poll_latest(last_seq).unwrap() {
                        assert!(frame.sequence > last_seq);
                        assert_eq!(frame.data, vec![(frame.sequence & 0xff) as u8; 37]);
                        assert_eq!(frame.width, frame.sequence as u32);
                        assert_eq!(frame.height, 37);
                        assert_eq!(frame.timestamp_ns, frame.sequence * 10);
                        last_seq = frame.sequence;
                        seen += 1;
                    } else {
                        std::thread::yield_now();
                    }
                }
                assert!(seen > 0);
            })
        })
        .collect();

    for seq in 1..=500_u64 {
        let payload = vec![(seq & 0xff) as u8; 37];
        // Retry briefly if both concurrent readers happen to pin the two non-latest slots.
        loop {
            match mailbox.publish(&payload, seq as u32, 37, seq * 10) {
                Ok(assigned) => {
                    assert_eq!(assigned, seq);
                    break;
                }
                Err(SharedImageError::Ipc(_)) => std::thread::yield_now(),
                Err(other) => panic!("unexpected publish error: {other}"),
            }
        }
    }

    for reader in readers {
        reader.join().unwrap();
    }
    assert!(
        !SharedFrameMailboxReader::open(descriptor)
            .unwrap()
            .is_dirty()
            .unwrap()
    );
}
