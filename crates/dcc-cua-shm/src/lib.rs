//! Small, bounded, cross-process image handoff.
//!
//! The header is owned by this project and versioned independently from the
//! host control protocol.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use ipckit::SharedMemory;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

pub use dcc_cua_protocol::MAX_BINARY_FRAME_BYTES as MAX_IMAGE_BYTES;
const HEADER_SIZE: usize = 48;
const HEADER_MAGIC: u64 = 0x4355_4100_5348_4D01;
const SEGMENT_PREFIX: &str = "cua_";
const TTL_SECS: u64 = 60;

#[derive(Debug, Error)]
pub enum SharedImageError {
    #[error("shared image is empty")]
    Empty,
    #[error("shared image is larger than {MAX_IMAGE_BYTES} bytes")]
    TooLarge,
    #[error("shared image descriptor is invalid: {0}")]
    Invalid(String),
    #[error("shared image has expired")]
    Expired,
    #[error("shared memory failed: {0}")]
    Ipc(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedImageDescriptor {
    pub name: String,
    pub id: String,
    pub length: usize,
    pub mime_type: String,
}

/// Owns the named region until its response handoff is replaced or the session ends.
pub struct SharedImage {
    _memory: SharedMemory,
    descriptor: SharedImageDescriptor,
}

/// Opens a Host-owned shared image for the duration of one response.
pub struct SharedImageReader {
    memory: SharedMemory,
    descriptor: SharedImageDescriptor,
}

impl SharedImage {
    pub fn from_bytes(
        bytes: &[u8],
        mime_type: impl Into<String>,
    ) -> Result<Self, SharedImageError> {
        if bytes.is_empty() {
            return Err(SharedImageError::Empty);
        }
        if bytes.len() > MAX_IMAGE_BYTES {
            return Err(SharedImageError::TooLarge);
        }

        let id = Uuid::new_v4().simple().to_string()[..16].to_owned();
        let name = format!("{SEGMENT_PREFIX}{id}");
        let mut memory = SharedMemory::create(&name, HEADER_SIZE + bytes.len())
            .map_err(|error| SharedImageError::Ipc(error.to_string()))?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let mut header = [0_u8; HEADER_SIZE];
        write_u64(&mut header[0..8], HEADER_MAGIC);
        write_u64(&mut header[8..16], bytes.len() as u64);
        write_u64(&mut header[16..24], bytes.len() as u64);
        write_u64(&mut header[24..32], now);
        write_u64(&mut header[32..40], TTL_SECS);
        memory
            .write(0, &header)
            .and_then(|_| memory.write(HEADER_SIZE, bytes))
            .map_err(|error| SharedImageError::Ipc(error.to_string()))?;

        Ok(Self {
            _memory: memory,
            descriptor: SharedImageDescriptor {
                name,
                id,
                length: bytes.len(),
                mime_type: mime_type.into(),
            },
        })
    }

    #[must_use]
    pub fn descriptor(&self) -> &SharedImageDescriptor {
        &self.descriptor
    }
}

impl SharedImageReader {
    pub fn open(descriptor: SharedImageDescriptor) -> Result<Self, SharedImageError> {
        if descriptor.name.is_empty() || descriptor.length == 0 {
            return Err(SharedImageError::Invalid(
                "name and length are required".into(),
            ));
        }
        if descriptor.length > MAX_IMAGE_BYTES {
            return Err(SharedImageError::TooLarge);
        }
        let memory = SharedMemory::open(&descriptor.name)
            .map_err(|error| SharedImageError::Ipc(error.to_string()))?;
        if memory.size() < HEADER_SIZE + descriptor.length {
            return Err(SharedImageError::Invalid(
                "shared memory region is smaller than its descriptor".into(),
            ));
        }
        let header = memory
            .read(0, HEADER_SIZE)
            .map_err(|error| SharedImageError::Ipc(error.to_string()))?;
        if read_u64(&header[0..8]) != HEADER_MAGIC
            || read_u64(&header[8..16]) != descriptor.length as u64
            || read_u64(&header[16..24]) != descriptor.length as u64
        {
            return Err(SharedImageError::Invalid(
                "shared memory header does not match its descriptor".into(),
            ));
        }
        let created_at = read_u64(&header[24..32]);
        let ttl = read_u64(&header[32..40]);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        if created_at > now || now - created_at > ttl {
            return Err(SharedImageError::Expired);
        }
        Ok(Self { memory, descriptor })
    }

    #[must_use]
    pub fn descriptor(&self) -> &SharedImageDescriptor {
        &self.descriptor
    }

    pub fn read(&self) -> Result<Vec<u8>, SharedImageError> {
        self.memory
            .read(HEADER_SIZE, self.descriptor.length)
            .map_err(|error| SharedImageError::Ipc(error.to_string()))
    }
}

fn write_u64(target: &mut [u8], value: u64) {
    target.copy_from_slice(&value.to_ne_bytes());
}

fn read_u64(source: &[u8]) -> u64 {
    u64::from_ne_bytes(
        source
            .try_into()
            .expect("shared image header field is 8 bytes"),
    )
}

fn write_u32(target: &mut [u8], value: u32) {
    target.copy_from_slice(&value.to_ne_bytes());
}

fn read_u32(source: &[u8]) -> u32 {
    u32::from_ne_bytes(
        source
            .try_into()
            .expect("shared mailbox header field is 4 bytes"),
    )
}

const MAILBOX_MAGIC: u64 = 0x4355_414D_4258_3031;
const MAILBOX_VERSION: u64 = 2;
const MAILBOX_HEADER_SIZE: usize = 64;
const MAILBOX_SLOT_HEADER_SIZE: usize = 48;
const MAILBOX_SLOT_COUNT: usize = 3;
const MAILBOX_PREFIX: &str = "cua_mbx_";
const MAILBOX_LATEST_OFFSET: usize = 32;
const MAILBOX_CONSUMED_OFFSET: usize = 40;
const MAILBOX_SLOT_WRITING: u64 = 1;
const MAILBOX_SLOT_READER_INC: u64 = 2;
const MAILBOX_MAX_SEQUENCE: u64 = (1_u64 << 62) - 1;
const MAILBOX_PUBLISH_MAX_SPINS: usize = 10_000;

/// Descriptor for a fixed-slot `latest`-replacing shared-memory frame mailbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedMailboxDescriptor {
    pub name: String,
    pub slot_count: usize,
    pub slot_capacity: usize,
}

/// Complete frame pulled from a `SharedFrameMailbox`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailboxFrame {
    pub sequence: u64,
    pub timestamp_ns: u64,
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// Persistent triple-slot `latest`-replacing pull mailbox (Skydive-inspired).
///
/// Allocates one named shared-memory region up front and publishes into an
/// unpinned non-latest slot. Per-slot atomic writer/reader ownership prevents
/// data races and torn reads across handles and processes without per-frame OS
/// segment creation or teardown.
pub struct SharedFrameMailbox {
    memory: SharedMemory,
    descriptor: SharedMailboxDescriptor,
    next_sequence: u64,
    latest_slot: Option<usize>,
}

/// Reader attached to a Host-owned `SharedFrameMailbox`.
pub struct SharedFrameMailboxReader {
    memory: SharedMemory,
    descriptor: SharedMailboxDescriptor,
}

struct SlotReadGuard<'a> {
    control: &'a AtomicU64,
}

impl Drop for SlotReadGuard<'_> {
    fn drop(&mut self) {
        self.control
            .fetch_sub(MAILBOX_SLOT_READER_INC, Ordering::Release);
    }
}

fn ensure_mailbox_alignment(memory: &SharedMemory) -> Result<(), SharedImageError> {
    if !(memory.as_ptr() as usize).is_multiple_of(std::mem::align_of::<AtomicU64>()) {
        return Err(SharedImageError::Invalid(
            "shared mailbox mapping is not 8-byte aligned".into(),
        ));
    }
    Ok(())
}

/// Borrow an aligned `AtomicU64` stored inside a shared-memory mapping.
///
/// Callers guarantee the mapping is initialized, live, and only accessed
/// atomically at `offset` (no concurrent non-atomic reads or writes).
fn atomic_u64_at(memory: &SharedMemory, offset: usize) -> &AtomicU64 {
    assert!(
        offset.is_multiple_of(std::mem::align_of::<AtomicU64>())
            && offset
                .checked_add(8)
                .is_some_and(|end| end <= memory.size()),
        "mailbox atomic field offset out of bounds or misaligned"
    );
    // SAFETY: `memory` is a valid, mapped, page-aligned read/write region and
    // callers guarantee exclusive atomic access to the word at `offset`.
    unsafe { AtomicU64::from_ptr(memory.as_ptr().add(offset).cast_mut().cast::<u64>()) }
}

fn pack_latest(slot: usize, sequence: u64) -> u64 {
    debug_assert!(slot < MAILBOX_SLOT_COUNT);
    debug_assert!((1..=MAILBOX_MAX_SEQUENCE).contains(&sequence));
    (sequence << 2) | (slot as u64 & 0b11)
}

fn unpack_latest(packed: u64) -> Option<(usize, u64)> {
    if packed == 0 {
        return None;
    }
    let slot = (packed & 0b11) as usize;
    let sequence = packed >> 2;
    (slot < MAILBOX_SLOT_COUNT && sequence >= 1).then_some((slot, sequence))
}

fn mailbox_slot_stride(slot_capacity: usize) -> Result<usize, SharedImageError> {
    let raw = MAILBOX_SLOT_HEADER_SIZE
        .checked_add(slot_capacity)
        .ok_or(SharedImageError::TooLarge)?;
    raw.checked_add(7)
        .map(|n| n & !7)
        .ok_or(SharedImageError::TooLarge)
}

fn mailbox_total_size(slot_capacity: usize) -> Result<usize, SharedImageError> {
    let stride = mailbox_slot_stride(slot_capacity)?;
    MAILBOX_HEADER_SIZE
        .checked_add(
            stride
                .checked_mul(MAILBOX_SLOT_COUNT)
                .ok_or(SharedImageError::TooLarge)?,
        )
        .ok_or(SharedImageError::TooLarge)
}

impl SharedFrameMailbox {
    pub fn create(slot_capacity: usize) -> Result<Self, SharedImageError> {
        if slot_capacity == 0 {
            return Err(SharedImageError::Empty);
        }
        if slot_capacity > MAX_IMAGE_BYTES {
            return Err(SharedImageError::TooLarge);
        }
        let id = Uuid::new_v4().simple().to_string()[..16].to_owned();
        let name = format!("{MAILBOX_PREFIX}{id}");
        let total_size = mailbox_total_size(slot_capacity)?;
        let mut memory = SharedMemory::create(&name, total_size)
            .map_err(|error| SharedImageError::Ipc(error.to_string()))?;
        ensure_mailbox_alignment(&memory)?;
        let mut header = [0_u8; MAILBOX_HEADER_SIZE];
        write_u64(&mut header[0..8], MAILBOX_MAGIC);
        write_u64(&mut header[8..16], MAILBOX_VERSION);
        write_u64(&mut header[16..24], MAILBOX_SLOT_COUNT as u64);
        write_u64(&mut header[24..32], slot_capacity as u64);
        memory
            .write(0, &header)
            .map_err(|error| SharedImageError::Ipc(error.to_string()))?;
        // Zero-initialize every slot header (including `control = 0`) before the
        // descriptor is exposed to readers.
        let empty_slot_header = [0_u8; MAILBOX_SLOT_HEADER_SIZE];
        for slot in 0..MAILBOX_SLOT_COUNT {
            let slot_offset = mailbox_slot_offset(slot, slot_capacity)?;
            memory
                .write(slot_offset, &empty_slot_header)
                .map_err(|error| SharedImageError::Ipc(error.to_string()))?;
        }
        Ok(Self {
            memory,
            descriptor: SharedMailboxDescriptor {
                name,
                slot_count: MAILBOX_SLOT_COUNT,
                slot_capacity,
            },
            next_sequence: 1,
            latest_slot: None,
        })
    }

    #[must_use]
    pub fn descriptor(&self) -> &SharedMailboxDescriptor {
        &self.descriptor
    }

    fn acquire_writable_slot(
        &self,
        attempts: usize,
    ) -> Result<Option<(usize, usize)>, SharedImageError> {
        let start = match self.latest_slot {
            Some(current) => (current + 1) % self.descriptor.slot_count,
            None => 0,
        };
        for spin in 0..attempts {
            for offset in 0..self.descriptor.slot_count {
                let candidate = (start + offset) % self.descriptor.slot_count;
                if self.latest_slot == Some(candidate) {
                    continue;
                }
                let slot_offset = mailbox_slot_offset(candidate, self.descriptor.slot_capacity)?;
                let control = atomic_u64_at(&self.memory, slot_offset);
                if control
                    .compare_exchange(0, MAILBOX_SLOT_WRITING, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    return Ok(Some((candidate, slot_offset)));
                }
            }
            if spin + 1 < attempts {
                if spin < 64 {
                    std::hint::spin_loop();
                } else {
                    std::thread::yield_now();
                }
            }
        }
        Ok(None)
    }

    /// Publish a new latest frame into an unpinned non-latest ring slot.
    ///
    /// Returns the monotonic sequence number assigned to the frame.
    pub fn publish(
        &mut self,
        bytes: &[u8],
        width: u32,
        height: u32,
        timestamp_ns: u64,
    ) -> Result<u64, SharedImageError> {
        self.publish_with_attempts(
            bytes,
            width,
            height,
            timestamp_ns,
            MAILBOX_PUBLISH_MAX_SPINS,
        )?
        .ok_or_else(|| {
            SharedImageError::Ipc("all mailbox slots are busy with active readers".into())
        })
    }

    /// Offer an interactive frame without waiting for readers to release slots.
    ///
    /// `Ok(None)` means the producer should discard this frame and offer its
    /// next captured frame instead. The previously published frame remains
    /// intact. No queue, sequence advance or writer acquisition retry occurs.
    pub fn try_publish_latest(
        &mut self,
        bytes: &[u8],
        width: u32,
        height: u32,
        timestamp_ns: u64,
    ) -> Result<Option<u64>, SharedImageError> {
        self.publish_with_attempts(bytes, width, height, timestamp_ns, 1)
    }

    fn publish_with_attempts(
        &mut self,
        bytes: &[u8],
        width: u32,
        height: u32,
        timestamp_ns: u64,
        attempts: usize,
    ) -> Result<Option<u64>, SharedImageError> {
        if bytes.is_empty() {
            return Err(SharedImageError::Empty);
        }
        if bytes.len() > self.descriptor.slot_capacity {
            return Err(SharedImageError::TooLarge);
        }
        let Some((slot, slot_offset)) = self.acquire_writable_slot(attempts)? else {
            return Ok(None);
        };
        let sequence = self.next_sequence;

        // Write metadata (bytes 8..48; offset 0..8 holds the atomic control word)
        // and payload while holding exclusive writer ownership.
        let mut meta = [0_u8; MAILBOX_SLOT_HEADER_SIZE - 8];
        write_u64(&mut meta[0..8], sequence);
        write_u64(&mut meta[8..16], timestamp_ns);
        write_u32(&mut meta[16..20], width);
        write_u32(&mut meta[20..24], height);
        write_u64(&mut meta[24..32], bytes.len() as u64);
        write_u64(&mut meta[32..40], 0);
        let write_result = self.memory.write(slot_offset + 8, &meta).and_then(|_| {
            self.memory
                .write(slot_offset + MAILBOX_SLOT_HEADER_SIZE, bytes)
        });
        if let Err(error) = write_result {
            atomic_u64_at(&self.memory, slot_offset).store(0, Ordering::Release);
            return Err(SharedImageError::Ipc(error.to_string()));
        }

        // Release slot ownership so readers can pin it with happens-before
        // visibility of the metadata and payload writes above.
        atomic_u64_at(&self.memory, slot_offset).store(0, Ordering::Release);

        // Publish `(slot, sequence)` in a single aligned atomic word.
        atomic_u64_at(&self.memory, MAILBOX_LATEST_OFFSET)
            .store(pack_latest(slot, sequence), Ordering::Release);

        self.latest_slot = Some(slot);
        self.next_sequence = if sequence >= MAILBOX_MAX_SEQUENCE {
            1
        } else {
            sequence + 1
        };
        Ok(Some(sequence))
    }
}

impl SharedFrameMailboxReader {
    pub fn open(descriptor: SharedMailboxDescriptor) -> Result<Self, SharedImageError> {
        if descriptor.name.is_empty()
            || descriptor.slot_count != MAILBOX_SLOT_COUNT
            || descriptor.slot_capacity == 0
        {
            return Err(SharedImageError::Invalid(
                "invalid mailbox descriptor dimensions".into(),
            ));
        }
        if descriptor.slot_capacity > MAX_IMAGE_BYTES {
            return Err(SharedImageError::TooLarge);
        }
        let expected_size = mailbox_total_size(descriptor.slot_capacity)?;
        let memory = SharedMemory::open(&descriptor.name)
            .map_err(|error| SharedImageError::Ipc(error.to_string()))?;
        ensure_mailbox_alignment(&memory)?;
        if memory.size() < expected_size {
            return Err(SharedImageError::Invalid(
                "shared mailbox region is smaller than its descriptor".into(),
            ));
        }
        // Only immutable header fields (0..32) are read non-atomically.
        let header = memory
            .read(0, 32)
            .map_err(|error| SharedImageError::Ipc(error.to_string()))?;
        if read_u64(&header[0..8]) != MAILBOX_MAGIC
            || read_u64(&header[8..16]) != MAILBOX_VERSION
            || read_u64(&header[16..24]) != descriptor.slot_count as u64
            || read_u64(&header[24..32]) != descriptor.slot_capacity as u64
        {
            return Err(SharedImageError::Invalid(
                "shared mailbox header does not match its descriptor".into(),
            ));
        }
        Ok(Self { memory, descriptor })
    }

    #[must_use]
    pub fn descriptor(&self) -> &SharedMailboxDescriptor {
        &self.descriptor
    }

    /// Pull the latest frame strictly newer than `last_seen_sequence`.
    ///
    /// Returns `Ok(None)` when no newer complete frame is available.
    pub fn poll_latest(
        &self,
        last_seen_sequence: u64,
    ) -> Result<Option<MailboxFrame>, SharedImageError> {
        let latest_word = atomic_u64_at(&self.memory, MAILBOX_LATEST_OFFSET);
        let consumed_word = atomic_u64_at(&self.memory, MAILBOX_CONSUMED_OFFSET);
        for _ in 0..8 {
            let packed = latest_word.load(Ordering::Acquire);
            let Some((slot, latest_sequence)) = unpack_latest(packed) else {
                return Ok(None);
            };
            if latest_sequence <= last_seen_sequence {
                return Ok(None);
            }
            let slot_offset = mailbox_slot_offset(slot, self.descriptor.slot_capacity)?;
            let control = atomic_u64_at(&self.memory, slot_offset);
            let guard = loop {
                let current = control.load(Ordering::Acquire);
                if (current & MAILBOX_SLOT_WRITING) != 0 {
                    break None;
                }
                let next = current
                    .checked_add(MAILBOX_SLOT_READER_INC)
                    .ok_or_else(|| {
                        SharedImageError::Invalid("mailbox reader count overflow".into())
                    })?;
                if control
                    .compare_exchange(current, next, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    break Some(SlotReadGuard { control });
                }
            };
            let Some(_guard) = guard else {
                continue;
            };
            let meta = self
                .memory
                .read(slot_offset + 8, MAILBOX_SLOT_HEADER_SIZE - 8)
                .map_err(|error| SharedImageError::Ipc(error.to_string()))?;
            let sequence = read_u64(&meta[0..8]);
            let timestamp_ns = read_u64(&meta[8..16]);
            let width = read_u32(&meta[16..20]);
            let height = read_u32(&meta[20..24]);
            let payload_len = usize::try_from(read_u64(&meta[24..32]))
                .map_err(|_| SharedImageError::Invalid("mailbox payload length overflow".into()))?;
            if sequence != latest_sequence
                || payload_len == 0
                || payload_len > self.descriptor.slot_capacity
            {
                // Slot was completely recycled between loading `latest_word` and
                // pinning `control`; retry to read the current latest frame.
                continue;
            }
            let data = self
                .memory
                .read(slot_offset + MAILBOX_SLOT_HEADER_SIZE, payload_len)
                .map_err(|error| SharedImageError::Ipc(error.to_string()))?;
            drop(_guard);
            consumed_word.fetch_max(sequence, Ordering::Release);
            return Ok(Some(MailboxFrame {
                sequence,
                timestamp_ns,
                width,
                height,
                data,
            }));
        }
        Ok(None)
    }

    /// Return whether a published frame has not yet been consumed by any reader.
    pub fn is_dirty(&self) -> Result<bool, SharedImageError> {
        // Load consumed before latest so a concurrent publish + consume cannot
        // pair an older latest value with a newer consumed sequence.
        let last_consumed =
            atomic_u64_at(&self.memory, MAILBOX_CONSUMED_OFFSET).load(Ordering::Acquire);
        let Some((_, latest_sequence)) = unpack_latest(
            atomic_u64_at(&self.memory, MAILBOX_LATEST_OFFSET).load(Ordering::Acquire),
        ) else {
            return Ok(false);
        };
        Ok(latest_sequence > last_consumed)
    }
}

fn mailbox_slot_offset(slot: usize, slot_capacity: usize) -> Result<usize, SharedImageError> {
    let stride = mailbox_slot_stride(slot_capacity)?;
    MAILBOX_HEADER_SIZE
        .checked_add(slot.checked_mul(stride).ok_or(SharedImageError::TooLarge)?)
        .ok_or(SharedImageError::TooLarge)
}

#[cfg(test)]
mod tests;
