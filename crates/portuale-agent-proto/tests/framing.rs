//! Framing: the `u32` prefix, the cap check, truncation and byte-at-a-time
//! readers.

use std::alloc::{GlobalAlloc, Layout, System};
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll};

use portuale_agent_proto::{
    DEFAULT_MAX_FRAME_BYTES, FrameError, read_frame, read_frame_with_cap, write_frame,
    write_frame_with_cap,
};
use tokio::io::{AsyncRead, ReadBuf, duplex};

/// The largest single allocation any thread has made, so the over-cap test
/// can prove no buffer of the declared size was reserved.
struct CountingAllocator;

static MAX_ALLOC: AtomicUsize = AtomicUsize::new(0);

fn note(size: usize) {
    MAX_ALLOC.fetch_max(size, Ordering::Relaxed);
}

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note(layout.size());
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note(new_size);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

/// A reader that hands out one byte per `poll_read`, to prove the framing
/// never assumes a whole prefix or payload arrives at once.
struct OneByteReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl AsyncRead for OneByteReader<'_> {
    fn poll_read(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if this.pos < this.data.len() && buf.remaining() > 0 {
            let byte = [this.data[this.pos]];
            this.pos += 1;
            buf.put_slice(&byte);
        }
        Poll::Ready(Ok(()))
    }
}

#[tokio::test]
async fn the_default_cap_is_one_mib() {
    assert_eq!(DEFAULT_MAX_FRAME_BYTES, 1024 * 1024);
}

#[tokio::test]
async fn a_frame_round_trips_with_a_big_endian_prefix() {
    let mut wire = Vec::new();
    write_frame(&mut wire, "città".as_bytes()).await.unwrap();

    assert_eq!(&wire[..4], &[0, 0, 0, 6]);
    assert_eq!(&wire[4..], "città".as_bytes());

    let mut input = &wire[..];
    assert_eq!(read_frame(&mut input).await.unwrap(), "città".as_bytes());
}

#[tokio::test]
async fn an_empty_frame_round_trips() {
    let mut wire = Vec::new();
    write_frame(&mut wire, b"").await.unwrap();
    assert_eq!(&wire[..4], &[0, 0, 0, 0]);

    let mut input = &wire[..];
    assert_eq!(read_frame(&mut input).await.unwrap(), b"");
}

#[tokio::test]
async fn frames_written_back_to_back_are_read_one_at_a_time() {
    let mut wire = Vec::new();
    write_frame(&mut wire, b"first").await.unwrap();
    write_frame(&mut wire, b"second").await.unwrap();

    let mut input = &wire[..];
    assert_eq!(read_frame(&mut input).await.unwrap(), b"first");
    assert_eq!(read_frame(&mut input).await.unwrap(), b"second");

    let error = read_frame(&mut input)
        .await
        .expect_err("end of stream is not another frame");
    assert!(matches!(
        error,
        FrameError::Io(ref io_error) if io_error.kind() == io::ErrorKind::UnexpectedEof
    ));
}

#[tokio::test]
async fn frames_travel_over_a_duplex_stream() {
    let (mut client, mut server) = duplex(8);
    let writer = tokio::spawn(async move {
        write_frame(&mut client, b"hello").await.unwrap();
        write_frame(&mut client, b"world").await.unwrap();
    });

    assert_eq!(read_frame(&mut server).await.unwrap(), b"hello");
    assert_eq!(read_frame(&mut server).await.unwrap(), b"world");
    writer.await.unwrap();
}

#[tokio::test]
async fn a_one_byte_at_a_time_reader_still_sees_whole_frames() {
    let mut wire = Vec::new();
    write_frame(&mut wire, b"first frame").await.unwrap();
    write_frame(&mut wire, b"second").await.unwrap();

    let mut reader = OneByteReader {
        data: &wire,
        pos: 0,
    };
    assert_eq!(read_frame(&mut reader).await.unwrap(), b"first frame");
    assert_eq!(read_frame(&mut reader).await.unwrap(), b"second");
}

#[tokio::test]
async fn a_declared_length_above_the_cap_is_refused_before_allocating() {
    MAX_ALLOC.store(0, Ordering::Relaxed);

    let mut wire = u32::MAX.to_be_bytes().to_vec();
    wire.extend_from_slice(b"a payload that must never be read");
    let mut input = &wire[..];

    let error = read_frame(&mut input)
        .await
        .expect_err("an over-cap frame must be refused");
    match error {
        FrameError::TooLarge { declared, max } => {
            assert_eq!(declared, u32::MAX as usize);
            assert_eq!(max, DEFAULT_MAX_FRAME_BYTES);
        }
        other => panic!("expected TooLarge, got {other:?}"),
    }

    let largest = MAX_ALLOC.load(Ordering::Relaxed);
    assert!(
        largest < DEFAULT_MAX_FRAME_BYTES,
        "read_frame allocated {largest} bytes; the cap must be checked before the payload buffer"
    );
}

#[tokio::test]
async fn a_body_shorter_than_declared_is_an_error_not_a_panic() {
    let mut wire = 16u32.to_be_bytes().to_vec();
    wire.extend_from_slice(b"abc");
    let mut input = &wire[..];

    let error = read_frame(&mut input)
        .await
        .expect_err("a truncated frame must fail");
    assert!(matches!(error, FrameError::Truncated { declared: 16 }));
}

#[tokio::test]
async fn a_custom_cap_gates_writes_and_reads() {
    let mut wire = Vec::new();
    let error = write_frame_with_cap(&mut wire, b"12345", 4)
        .await
        .expect_err("a five-byte payload exceeds a four-byte cap");
    assert!(matches!(
        error,
        FrameError::TooLarge {
            declared: 5,
            max: 4
        }
    ));
    assert!(wire.is_empty(), "nothing is written for a refused frame");

    write_frame_with_cap(&mut wire, b"1234", 4).await.unwrap();
    let mut input = &wire[..];
    let error = read_frame_with_cap(&mut input, 3)
        .await
        .expect_err("a four-byte frame exceeds a three-byte cap");
    assert!(matches!(
        error,
        FrameError::TooLarge {
            declared: 4,
            max: 3
        }
    ));

    let mut input = &wire[..];
    assert_eq!(read_frame_with_cap(&mut input, 4).await.unwrap(), b"1234");
}
