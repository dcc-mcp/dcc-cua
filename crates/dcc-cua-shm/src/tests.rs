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
    assert!(reader.poll_latest(10).unwrap().is_none());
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
fn mailbox_detects_in_flight_torn_write() {
    let mut mailbox = SharedFrameMailbox::create(64).unwrap();
    let reader = SharedFrameMailboxReader::open(mailbox.descriptor().clone()).unwrap();
    let _ = mailbox.publish(b"complete-frame", 4, 4, 42).unwrap();
    // Simulate an interrupted producer marking slot 0 odd without completing.
    let slot0 = mailbox_slot_offset(0, 64).unwrap();
    mailbox.memory.write(slot0, &1_u64.to_ne_bytes()).unwrap();
    assert!(reader.poll_latest(0).unwrap().is_none());
}
