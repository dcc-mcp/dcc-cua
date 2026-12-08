use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use rstest::rstest;
use tokio::io::AsyncReadExt;

use super::{QUEUE_CAPACITY, READ_CHUNK_BYTES, StdinReader};

/// A source that yields a fixed number of full chunks then EOF, counting
/// how many reads it has served.
struct ChunkSource {
    remaining: usize,
    reads: Arc<AtomicUsize>,
}

impl Read for ChunkSource {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        if self.remaining == 0 {
            return Ok(0);
        }
        self.remaining -= 1;
        let count = buffer.len().min(READ_CHUNK_BYTES);
        buffer[..count].fill(0x61);
        Ok(count)
    }
}

/// The detached reader must not buffer more than the bounded queue: a slow
/// consumer leaves at most the queue slots plus one in-flight `read`
/// pending, so the source cannot be drained into memory without bound.
#[rstest]
#[tokio::test]
async fn reader_stops_pulling_when_queue_is_full() {
    const CHUNKS: usize = 64;
    let reads = Arc::new(AtomicUsize::new(0));
    let mut reader = StdinReader::spawn_from(ChunkSource {
        remaining: CHUNKS,
        reads: Arc::clone(&reads),
    });

    // Give the reader thread time to fill the queue while we do not consume.
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let served = reads.load(Ordering::SeqCst);
    assert!(
        served <= QUEUE_CAPACITY + 1,
        "reader buffered {served} chunks with a {QUEUE_CAPACITY}-slot queue"
    );

    // Once the consumer drains, the source resumes and reaches EOF.
    let mut total = 0;
    let mut buffer = vec![0u8; READ_CHUNK_BYTES * 2];
    loop {
        let count =
            tokio::time::timeout(std::time::Duration::from_secs(2), reader.read(&mut buffer))
                .await
                .expect("reader must make progress once drained")
                .unwrap();
        if count == 0 {
            break;
        }
        total += count;
    }
    assert_eq!(total, CHUNKS * READ_CHUNK_BYTES);
}
