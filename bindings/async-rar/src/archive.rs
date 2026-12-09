//! Synchronous RAR archive operations
//!
//! This module provides safe wrappers around the raw FFI bindings.

use std::ffi::{CStr, CString};
use std::path::Path;
use std::ptr;

use crate::error::{RarError, Result};

use crate::ffi;

// Callback function for UnRAR
#[expect(
    clippy::as_conversions,
    reason = "UnRAR C callback ABI passes pointers as integer parameters"
)]
extern "C" fn rar_callback(msg: u32, user_data: isize, p1: isize, p2: isize) -> i32 {
    if msg == ffi::UCM_PROCESSDATA {
        // SAFETY: user_data was passed via RARSetCallback and points to a valid `&mut dyn FnMut(&[u8]) -> bool`.
        let callback = unsafe { &mut *(user_data as *mut &mut dyn FnMut(&[u8]) -> bool) };
        let size = usize::try_from(p2).unwrap_or(0);
        if size > 0 {
            // SAFETY: UnRAR provides a pointer to a readable buffer of `size` bytes when msg == UCM_PROCESSDATA.
            let data = unsafe { std::slice::from_raw_parts(p1 as *const u8, size) };
            if !callback(data) {
                return -1; // Abort operation
            }
        }
    }
    1 // Continue
}

/// Mode for opening a RAR archive
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenMode {
    /// Open for listing entries only
    List,
    /// Open for extraction
    Extract,
    /// Open for listing including split volumes
    ListIncludingSplit,
}

impl OpenMode {
    fn to_raw(self) -> u32 {
        match self {
            OpenMode::List => ffi::RAR_OM_LIST,
            OpenMode::Extract => ffi::RAR_OM_EXTRACT,
            OpenMode::ListIncludingSplit => ffi::RAR_OM_LIST_INCSPLIT,
        }
    }
}

/// Information about an entry in a RAR archive
#[derive(Debug, Clone)]
pub struct RarEntry {
    /// File name (path inside archive)
    pub name: String,
    /// Uncompressed size in bytes
    pub size: u64,
    /// Compressed size in bytes
    pub compressed_size: u64,
    /// Whether this entry is a directory
    pub is_directory: bool,
    /// Whether this entry is encrypted
    pub is_encrypted: bool,
    /// CRC32 checksum
    pub crc: u32,
    /// File attributes
    pub attributes: u32,
    /// Modification time (Unix timestamp)
    pub mtime: u64,
}

/// A handle to an opened RAR archive (synchronous)
#[derive(Debug)]
pub struct RarArchive {
    handle: *mut std::ffi::c_void,
    path: String,
}

// RAR operations are NOT thread-safe, but we can move between threads
// SAFETY: RarArchive owns the unique native handle and has no shared mutable state across threads.
unsafe impl Send for RarArchive {}

impl RarArchive {
    /// Open a RAR archive.
    ///
    /// # Errors
    ///
    /// Returns [`RarError`] if the path is invalid or `UnRAR` fails to open the archive.
    pub fn open(path: impl AsRef<Path>, mode: OpenMode) -> Result<Self> {
        let path_str = path.as_ref().to_str().ok_or(RarError::InvalidPath)?;
        let c_path = CString::new(path_str).map_err(|_| RarError::InvalidPath)?;

        // Create open archive data structure
        // SAFETY: RAROpenArchiveDataEx_Wrapper is a plain C struct that is valid when zero-initialized.
        let mut open_data = unsafe { std::mem::zeroed::<ffi::RAROpenArchiveDataEx_Wrapper>() };

        // Set archive name
        open_data.ArcName = c_path.as_ptr().cast_mut();
        open_data.OpenMode = mode.to_raw();

        // Allocate comment buffer
        let mut comment_buf = vec![0u8; 65536];
        open_data.CmtBuf = comment_buf.as_mut_ptr().cast();
        open_data.CmtBufSize = u32::try_from(comment_buf.len()).unwrap_or(u32::MAX);

        // SAFETY: open_data has valid pointers to c_path and comment_buf alive across this call.
        let handle = unsafe { ffi::RAROpenArchiveEx_Wrapper(&raw mut open_data) };

        if handle.is_null() || open_data.OpenResult != 0 {
            return Err(RarError::from_code(
                i32::try_from(open_data.OpenResult).unwrap_or(ffi::RAR_UNKNOWN),
            ));
        }

        Ok(Self {
            handle: handle.cast(),
            path: path_str.to_string(),
        })
    }

    /// Set password for encrypted archives.
    ///
    /// # Errors
    ///
    /// Returns [`RarError::InvalidPath`] if `password` contains interior NUL bytes.
    pub fn set_password(&mut self, password: &str) -> Result<()> {
        let c_password = CString::new(password).map_err(|_| RarError::InvalidPath)?;
        // SAFETY: self.handle is a valid UnRAR handle and c_password is a valid null-terminated C string.
        unsafe {
            ffi::RARSetPassword(self.handle.cast(), c_password.as_ptr().cast_mut());
        }
        Ok(())
    }

    /// List all entries in the archive.
    ///
    /// # Errors
    ///
    /// Returns [`RarError`] if reading archive headers or skipping entries fails.
    pub fn list_entries(&mut self) -> Result<Vec<RarEntry>> {
        let mut entries = Vec::new();

        loop {
            // SAFETY: RARHeaderDataEx_Wrapper is a C struct valid when zeroed.
            let mut header = unsafe { std::mem::zeroed::<ffi::RARHeaderDataEx_Wrapper>() };

            // SAFETY: self.handle is valid and header is writable.
            let result =
                unsafe { ffi::RARReadHeaderEx_Wrapper(self.handle.cast(), &raw mut header) };

            if result == autocxx::c_int(ffi::RAR_END_ARCHIVE) {
                break;
            }

            if result != autocxx::c_int(ffi::RAR_SUCCESS) {
                return Err(RarError::from_code(result.into()));
            }

            // Extract filename
            // SAFETY: header.FileName is null-terminated by RARReadHeaderEx.
            let name = unsafe {
                let ptr = header.FileName.as_ptr();
                CStr::from_ptr(ptr).to_string_lossy().into_owned()
            };

            let entry = RarEntry {
                name,
                size: (u64::from(header.UnpSizeHigh) << 32) | u64::from(header.UnpSize),
                compressed_size: (u64::from(header.PackSizeHigh) << 32)
                    | u64::from(header.PackSize),
                is_directory: (header.Flags & 0x10) != 0, // RHDF_DIRECTORY
                is_encrypted: (header.Flags & 0x04) != 0, // RHDF_ENCRYPTED
                crc: header.FileCRC,
                attributes: header.FileAttr,
                mtime: u64::from(header.MtimeLow) | (u64::from(header.MtimeHigh) << 32),
            };

            entries.push(entry);

            // Skip to next entry
            // SAFETY: self.handle is a valid UnRAR handle.
            let skip_result = unsafe {
                ffi::RARProcessFile(
                    self.handle.cast(),
                    autocxx::c_int(ffi::RAR_SKIP),
                    ptr::null_mut(),
                    ptr::null_mut(),
                )
            };
            if skip_result != autocxx::c_int(ffi::RAR_SUCCESS)
                && skip_result != autocxx::c_int(ffi::RAR_END_ARCHIVE)
            {
                return Err(RarError::from_code(skip_result.into()));
            }
        }

        Ok(entries)
    }

    /// Extract all files to a destination directory.
    ///
    /// # Errors
    ///
    /// Returns [`RarError`] if `dest` is invalid or extraction fails.
    pub fn extract_all(&mut self, dest: impl AsRef<Path>) -> Result<()> {
        let dest_str = dest.as_ref().to_str().ok_or(RarError::InvalidPath)?;
        let c_dest = CString::new(dest_str).map_err(|_| RarError::InvalidPath)?;

        loop {
            // SAFETY: RARHeaderDataEx_Wrapper is a C struct valid when zeroed.
            let mut header = unsafe { std::mem::zeroed::<ffi::RARHeaderDataEx_Wrapper>() };

            // SAFETY: self.handle is valid and header is writable.
            let result =
                unsafe { ffi::RARReadHeaderEx_Wrapper(self.handle.cast(), &raw mut header) };

            if result == autocxx::c_int(ffi::RAR_END_ARCHIVE) {
                break;
            }

            if result != autocxx::c_int(ffi::RAR_SUCCESS) {
                return Err(RarError::from_code(result.into()));
            }

            // SAFETY: self.handle is valid and c_dest is a valid null-terminated C string.
            let extract_result = unsafe {
                ffi::RARProcessFile(
                    self.handle.cast(),
                    autocxx::c_int(ffi::RAR_EXTRACT),
                    c_dest.as_ptr().cast_mut(),
                    ptr::null_mut(),
                )
            };

            if extract_result != autocxx::c_int(ffi::RAR_SUCCESS) {
                return Err(RarError::from_code(extract_result.into()));
            }
        }

        Ok(())
    }

    /// Get the path to the archive
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Stream an entry's data via callback.
    ///
    /// # Errors
    ///
    /// Returns [`RarError`] if the entry is not found or reading/processing fails.
    #[expect(
        clippy::as_conversions,
        reason = "UnRAR C callback API requires pointer-to-integer user_data and function pointer cast"
    )]
    pub fn stream_entry<F>(&mut self, entry_name: &str, mut callback: F) -> Result<()>
    where
        F: FnMut(&[u8]) -> bool,
    {
        // Trait object to pass safe pointer
        let mut trait_obj: &mut dyn FnMut(&[u8]) -> bool = &mut callback;
        let user_data = &raw mut trait_obj as isize;

        // SAFETY: self.handle is valid, rar_callback matches signature, and user_data lives for the loop duration.
        unsafe {
            ffi::RARSetCallback_Wrapper(
                self.handle.cast(),
                rar_callback as *const () as *mut autocxx::c_void,
                autocxx::c_longlong(user_data as i64),
            );
        }

        loop {
            // SAFETY: RARHeaderDataEx_Wrapper is valid when zeroed.
            let mut header = unsafe { std::mem::zeroed::<ffi::RARHeaderDataEx_Wrapper>() };
            // SAFETY: self.handle is valid and header is writable.
            let result =
                unsafe { ffi::RARReadHeaderEx_Wrapper(self.handle.cast(), &raw mut header) };

            if result == autocxx::c_int(ffi::RAR_END_ARCHIVE) {
                break;
            }

            if result != autocxx::c_int(ffi::RAR_SUCCESS) {
                return Err(RarError::from_code(result.into()));
            }

            // SAFETY: header.FileName is null-terminated by RARReadHeaderEx.
            let name = unsafe {
                let ptr = header.FileName.as_ptr();
                CStr::from_ptr(ptr).to_string_lossy()
            };

            if name == entry_name {
                // Found the entry, process it with RAR_TEST to trigger callbacks without extracting to file
                // Note: RAR_TEST + Callback receiving UCM_PROCESSDATA acts as extraction to memory
                // SAFETY: self.handle is valid.
                let process_result = unsafe {
                    ffi::RARProcessFile(
                        self.handle.cast(),
                        autocxx::c_int(ffi::RAR_TEST),
                        ptr::null_mut(),
                        ptr::null_mut(),
                    )
                };

                if process_result != autocxx::c_int(ffi::RAR_SUCCESS) {
                    return Err(RarError::from_code(process_result.into()));
                }

                // We are done with this specific entry
                return Ok(());
            }

            // Skip other entries
            // SAFETY: self.handle is valid.
            let skip_result = unsafe {
                ffi::RARProcessFile(
                    self.handle.cast(),
                    autocxx::c_int(ffi::RAR_SKIP),
                    ptr::null_mut(),
                    ptr::null_mut(),
                )
            };
            if skip_result != autocxx::c_int(ffi::RAR_SUCCESS) {
                return Err(RarError::from_code(skip_result.into()));
            }
        }

        Err(RarError::Unknown(0)) // Entry not found
    }
}

impl Drop for RarArchive {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: self.handle is non-null and closed exactly once on drop.
            unsafe {
                ffi::RARCloseArchive(self.handle.cast());
            }
        }
    }
}
