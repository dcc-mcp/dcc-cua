//! Small, bounded, cross-process image handoff.
//!
//! The header is owned by this project and versioned independently from the
//! host control protocol.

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
const MAILBOX_VERSION: u64 = 1;
const MAILBOX_HEADER_SIZE: usize = 64;
const MAILBOX_SLOT_HEADER_SIZE: usize = 48;
const MAILBOX_SLOT_COUNT: usize = 3;
const MAILBOX_PREFIX: &str = "cua_mbx_";
const MAILBOX_EMPTY_SLOT: u64 = u64::MAX;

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
/// Allocates one named shared-memory region up front and overwrites the oldest
/// non-latest slot on every `publish`, eliminating per-frame OS segment
/// creation and teardown while keeping torn reads detectable via per-slot
/// `gen_before`/`gen_after` sequence fences.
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
        let slot_stride = MAILBOX_SLOT_HEADER_SIZE
            .checked_add(slot_capacity)
            .ok_or(SharedImageError::TooLarge)?;
        let total_size = MAILBOX_HEADER_SIZE
            .checked_add(
                slot_stride
                    .checked_mul(MAILBOX_SLOT_COUNT)
                    .ok_or(SharedImageError::TooLarge)?,
            )
            .ok_or(SharedImageError::TooLarge)?;
        let mut memory = SharedMemory::create(&name, total_size)
            .map_err(|error| SharedImageError::Ipc(error.to_string()))?;
        let mut header = [0_u8; MAILBOX_HEADER_SIZE];
        write_u64(&mut header[0..8], MAILBOX_MAGIC);
        write_u64(&mut header[8..16], MAILBOX_VERSION);
        write_u64(&mut header[16..24], MAILBOX_SLOT_COUNT as u64);
        write_u64(&mut header[24..32], slot_capacity as u64);
        write_u64(&mut header[32..40], MAILBOX_EMPTY_SLOT);
        write_u64(&mut header[40..48], 0);
        write_u64(&mut header[48..56], 0);
        memory
            .write(0, &header)
            .map_err(|error| SharedImageError::Ipc(error.to_string()))?;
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

    /// Publish a new latest frame into the next non-active ring slot.
    ///
    /// Returns the monotonic sequence number assigned to the frame.
    pub fn publish(
        &mut self,
        bytes: &[u8],
        width: u32,
        height: u32,
        timestamp_ns: u64,
    ) -> Result<u64, SharedImageError> {
        if bytes.is_empty() {
            return Err(SharedImageError::Empty);
        }
        if bytes.len() > self.descriptor.slot_capacity {
            return Err(SharedImageError::TooLarge);
        }
        let slot = match self.latest_slot {
            Some(current) => (current + 1) % self.descriptor.slot_count,
            None => 0,
        };
        let sequence = self.next_sequence;
        let odd_gen = sequence.saturating_mul(2).saturating_sub(1);
        let even_gen = sequence.saturating_mul(2);
        let slot_offset = mailbox_slot_offset(slot, self.descriptor.slot_capacity)?;

        // Mark slot in-progress with an odd generation before writing payload.
        let mut begin = [0_u8; 8];
        write_u64(&mut begin, odd_gen);
        self.memory
            .write(slot_offset, &begin)
            .map_err(|error| SharedImageError::Ipc(error.to_string()))?;
        std::sync::atomic::fence(std::sync::atomic::Ordering::Release);

        // Write metadata and payload.
        let mut meta = [0_u8; MAILBOX_SLOT_HEADER_SIZE];
        write_u64(&mut meta[0..8], odd_gen);
        write_u64(&mut meta[8..16], sequence);
        write_u64(&mut meta[16..24], timestamp_ns);
        write_u32(&mut meta[24..28], width);
        write_u32(&mut meta[28..32], height);
        write_u64(&mut meta[32..40], bytes.len() as u64);
        write_u64(&mut meta[40..48], odd_gen);
        self.memory
            .write(slot_offset, &meta)
            .and_then(|_| {
                self.memory
                    .write(slot_offset + MAILBOX_SLOT_HEADER_SIZE, bytes)
            })
            .map_err(|error| SharedImageError::Ipc(error.to_string()))?;
        std::sync::atomic::fence(std::sync::atomic::Ordering::Release);

        // Seal slot with matching even generation markers.
        let mut done = [0_u8; 8];
        write_u64(&mut done, even_gen);
        self.memory
            .write(slot_offset + 40, &done)
            .and_then(|_| self.memory.write(slot_offset, &done))
            .map_err(|error| SharedImageError::Ipc(error.to_string()))?;
        std::sync::atomic::fence(std::sync::atomic::Ordering::Release);

        // Atomically expose the newest slot and mark the mailbox dirty.
        let mut publish_tail = [0_u8; 24];
        write_u64(&mut publish_tail[0..8], slot as u64);
        write_u64(&mut publish_tail[8..16], sequence);
        write_u64(&mut publish_tail[16..24], 1);
        self.memory
            .write(32, &publish_tail)
            .map_err(|error| SharedImageError::Ipc(error.to_string()))?;

        self.latest_slot = Some(slot);
        self.next_sequence = sequence.wrapping_add(1).max(1);
        Ok(sequence)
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
        let expected_size = MAILBOX_HEADER_SIZE
            .checked_add(
                (MAILBOX_SLOT_HEADER_SIZE + descriptor.slot_capacity) * descriptor.slot_count,
            )
            .ok_or(SharedImageError::TooLarge)?;
        let memory = SharedMemory::open(&descriptor.name)
            .map_err(|error| SharedImageError::Ipc(error.to_string()))?;
        if memory.size() < expected_size {
            return Err(SharedImageError::Invalid(
                "shared mailbox region is smaller than its descriptor".into(),
            ));
        }
        let header = memory
            .read(0, MAILBOX_HEADER_SIZE)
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
        for _ in 0..3 {
            let header = self
                .memory
                .read(0, MAILBOX_HEADER_SIZE)
                .map_err(|error| SharedImageError::Ipc(error.to_string()))?;
            std::sync::atomic::fence(std::sync::atomic::Ordering::Acquire);
            if read_u64(&header[0..8]) != MAILBOX_MAGIC {
                return Err(SharedImageError::Invalid("mailbox magic corrupted".into()));
            }
            let latest_slot = read_u64(&header[32..40]);
            let latest_sequence = read_u64(&header[40..48]);
            if latest_slot == MAILBOX_EMPTY_SLOT || latest_sequence <= last_seen_sequence {
                return Ok(None);
            }
            let slot = usize::try_from(latest_slot)
                .ok()
                .filter(|&index| index < self.descriptor.slot_count)
                .ok_or_else(|| {
                    SharedImageError::Invalid("mailbox slot index out of range".into())
                })?;
            let slot_offset = mailbox_slot_offset(slot, self.descriptor.slot_capacity)?;
            let meta = self
                .memory
                .read(slot_offset, MAILBOX_SLOT_HEADER_SIZE)
                .map_err(|error| SharedImageError::Ipc(error.to_string()))?;
            std::sync::atomic::fence(std::sync::atomic::Ordering::Acquire);
            let gen_before = read_u64(&meta[0..8]);
            let sequence = read_u64(&meta[8..16]);
            let timestamp_ns = read_u64(&meta[16..24]);
            let width = read_u32(&meta[24..28]);
            let height = read_u32(&meta[28..32]);
            let payload_len = usize::try_from(read_u64(&meta[32..40]))
                .map_err(|_| SharedImageError::Invalid("mailbox payload length overflow".into()))?;
            let gen_after = read_u64(&meta[40..48]);
            if gen_before != gen_after
                || (gen_before & 1) == 1
                || sequence != latest_sequence
                || payload_len == 0
                || payload_len > self.descriptor.slot_capacity
            {
                continue;
            }
            let data = self
                .memory
                .read(slot_offset + MAILBOX_SLOT_HEADER_SIZE, payload_len)
                .map_err(|error| SharedImageError::Ipc(error.to_string()))?;
            std::sync::atomic::fence(std::sync::atomic::Ordering::Acquire);
            let recheck = self
                .memory
                .read(slot_offset, 8)
                .map_err(|error| SharedImageError::Ipc(error.to_string()))?;
            if read_u64(&recheck[0..8]) != gen_before {
                continue;
            }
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

    /// Return whether the producer has flagged an unread update in the header.
    pub fn is_dirty(&self) -> Result<bool, SharedImageError> {
        let flag = self
            .memory
            .read(48, 8)
            .map_err(|error| SharedImageError::Ipc(error.to_string()))?;
        Ok(read_u64(&flag[0..8]) != 0)
    }
}

fn mailbox_slot_offset(slot: usize, slot_capacity: usize) -> Result<usize, SharedImageError> {
    let stride = MAILBOX_SLOT_HEADER_SIZE
        .checked_add(slot_capacity)
        .ok_or(SharedImageError::TooLarge)?;
    MAILBOX_HEADER_SIZE
        .checked_add(slot.checked_mul(stride).ok_or(SharedImageError::TooLarge)?)
        .ok_or(SharedImageError::TooLarge)
}

#[cfg(test)]
mod tests;
