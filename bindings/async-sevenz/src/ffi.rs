#![allow(
    clippy::module_inception,
    clippy::undocumented_unsafe_blocks,
    clippy::multiple_unsafe_ops_per_block,
    reason = "Generated autocxx FFI bindings"
)]

use autocxx::prelude::*;
use std::ffi::c_void;
use std::sync::mpsc as std_mpsc;
use tokio::sync::mpsc;

include_cpp! {
    #include "cpp/wrappers_api.h"

    // Safety policy
    safety!(unsafe)

    // Allow types
    generate!("SevenZArchive")
    generate!("OpenArchive")
    generate!("CloseArchive")
    generate!("ExtractEntry")
    generate!("GetArchiveItemCount")
    generate!("GetArchiveItemName")
    generate!("FreeString")
    generate!("IsArchiveItemFolder")
    generate!("GetArchiveItemSize")
    generate!("GetArchiveItemIndex")
}

// Re-export generated items so they are directly in crate::ffi
pub use ffi::*;

pub enum ReaderRequest {
    Read(u32),
    Seek(i64, u32),
}

pub enum ReaderResponse {
    Read(Vec<u8>),
    Seek(u64),
    Error,
}

#[repr(C)]
pub struct RustReaderContext {
    // Channel to send requests to the async driver
    pub tx: mpsc::UnboundedSender<(ReaderRequest, std_mpsc::Sender<ReaderResponse>)>,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rust_read_cb(
    ctx: *mut c_void,
    buf: *mut c_void,
    size: u32,
    processed: *mut u32,
) -> i32 {
    let ctx = unsafe { &*ctx.cast::<RustReaderContext>() };
    let (resp_tx, resp_rx) = std_mpsc::channel();

    if ctx.tx.send((ReaderRequest::Read(size), resp_tx)).is_err() {
        return -1; // E_FAIL
    }

    match resp_rx.recv() {
        Ok(ReaderResponse::Read(data)) => {
            let bytes_to_copy =
                std::cmp::min(usize::try_from(size).unwrap_or(usize::MAX), data.len());
            unsafe {
                std::ptr::copy_nonoverlapping(data.as_ptr(), buf.cast::<u8>(), bytes_to_copy);
            }
            unsafe {
                *processed = u32::try_from(bytes_to_copy).unwrap_or(u32::MAX);
            }
            0 // S_OK
        }
        _ => -1, // Error
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rust_seek_cb(
    ctx: *mut c_void,
    offset: i64,
    origin: u32,
    new_pos: *mut u64,
) -> i32 {
    let ctx = unsafe { &*ctx.cast::<RustReaderContext>() };
    let (resp_tx, resp_rx) = std_mpsc::channel();

    if ctx
        .tx
        .send((ReaderRequest::Seek(offset, origin), resp_tx))
        .is_err()
    {
        return -1;
    }

    match resp_rx.recv() {
        Ok(ReaderResponse::Seek(pos)) => {
            unsafe {
                *new_pos = pos;
            }
            0
        }
        _ => -1,
    }
}
