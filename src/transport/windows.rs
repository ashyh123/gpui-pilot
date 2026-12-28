use std::ffi::c_void;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::FromRawHandle;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, DuplicateHandle, GetLastError, LocalFree, DUPLICATE_SAME_ACCESS,
    ERROR_ACCESS_DENIED, ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND, ERROR_INVALID_NAME,
    ERROR_IO_INCOMPLETE, ERROR_IO_PENDING, ERROR_MORE_DATA, ERROR_NO_DATA, ERROR_OPERATION_ABORTED,
    ERROR_PATH_NOT_FOUND, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, ERROR_PIPE_NOT_CONNECTED,
    ERROR_SEM_TIMEOUT, ERROR_SUCCESS, FALSE, GENERIC_READ, GENERIC_WRITE, HANDLE,
    INVALID_HANDLE_VALUE, STILL_ACTIVE, TRUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
    GetNamedSecurityInfoW, SetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{
    EqualSid, GetSecurityDescriptorDacl, GetTokenInformation, TokenOwner, TokenUser, ACL,
    DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, TOKEN_OWNER, TOKEN_QUERY, TOKEN_USER,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, GetFileAttributesW, ReadFile, WriteFile, CREATE_NEW, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_FIRST_PIPE_INSTANCE,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_FLAG_OVERLAPPED, INVALID_FILE_ATTRIBUTES, OPEN_EXISTING,
    PIPE_ACCESS_DUPLEX,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, GetNamedPipeServerProcessId,
    PeekNamedPipe, WaitNamedPipeW, NMPWAIT_NOWAIT, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, GetExitCodeProcess, OpenProcess, OpenProcessToken, ResetEvent,
    WaitForSingleObject, INFINITE, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

use super::EndpointDiagnosis;
use crate::protocol::PilotError;

const PIPE_BUFFER_BYTES: u32 = 65_536;
const CONNECT_RETRY_BUDGET: Duration = Duration::from_secs(5);
const WAIT_NAMED_PIPE_SLICE_MS: u32 = 250;
const MAX_WINDOWS_PIPE_NAME_CHARS: usize = 256;

#[derive(Debug)]
struct OwnedHandle(HANDLE);

// Kernel handles on Windows are process-global opaque identifiers safe to send and share across threads.
unsafe impl Send for OwnedHandle {}
unsafe impl Sync for OwnedHandle {}

impl OwnedHandle {
    fn from_raw(raw: HANDLE) -> Option<Self> {
        if raw.is_null() || raw == INVALID_HANDLE_VALUE {
            None
        } else {
            Some(Self(raw))
        }
    }

    fn raw(&self) -> HANDLE {
        self.0
    }

    fn try_clone(&self) -> io::Result<Self> {
        let mut dup: HANDLE = ptr::null_mut();
        let current = unsafe { GetCurrentProcess() };
        let ok = unsafe {
            DuplicateHandle(
                current,
                self.0,
                current,
                &mut dup,
                0,
                FALSE,
                DUPLICATE_SAME_ACCESS,
            )
        };
        if ok == 0 {
            return Err(last_os_error());
        }
        Self::from_raw(dup).ok_or_else(|| io::Error::other("DuplicateHandle returned null"))
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

#[derive(Debug)]
struct LocalMem(*mut c_void);

// Allocated by Windows LocalAlloc; freeing via LocalFree is safe from any thread.
unsafe impl Send for LocalMem {}
unsafe impl Sync for LocalMem {}

impl LocalMem {
    fn as_ptr(&self) -> *mut c_void {
        self.0
    }
}

impl Drop for LocalMem {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                LocalFree(self.0);
            }
        }
    }
}

#[derive(Debug)]
struct SecurityDescriptor(LocalMem);

impl SecurityDescriptor {
    fn for_current_user() -> io::Result<Self> {
        Self::from_sddl_suffix("")
    }

    fn for_current_user_dir() -> io::Result<Self> {
        Self::from_sddl_suffix("OICI")
    }

    fn from_sddl_suffix(inheritance: &str) -> io::Result<Self> {
        let sid_str = current_user_sid_string()?;
        let sddl = format!("D:P(A;{inheritance};GA;;;{sid_str})");
        let sddl_w = to_wide_str(&sddl);
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl_w.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                ptr::null_mut(),
            )
        };
        if ok == 0 || sd.is_null() {
            return Err(last_os_error());
        }
        Ok(Self(LocalMem(sd)))
    }

    fn as_security_attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0.as_ptr(),
            bInheritHandle: FALSE,
        }
    }

    fn dacl(&self) -> io::Result<*mut ACL> {
        let mut present = FALSE;
        let mut defaulted = FALSE;
        let mut dacl: *mut ACL = ptr::null_mut();
        let ok = unsafe {
            GetSecurityDescriptorDacl(self.0.as_ptr(), &mut present, &mut dacl, &mut defaulted)
        };
        if ok == 0 || present == FALSE || dacl.is_null() {
            return Err(io::Error::other("security descriptor missing DACL"));
        }
        Ok(dacl)
    }
}

fn last_win32_error() -> u32 {
    unsafe { GetLastError() }
}

fn last_os_error() -> io::Error {
    io::Error::from_raw_os_error(last_win32_error() as i32)
}

fn to_wide_path(path: &Path) -> Vec<u16> {
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn to_wide_str(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn wide_ptr_to_string(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while *ptr.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
}

fn is_pipe_path(path: &Path) -> bool {
    let text = path.to_string_lossy();
    let prefix = r"\\.\pipe\";
    text.len() > prefix.len()
        && text
            .get(..prefix.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(prefix))
}

fn open_token_info_buf(
    token: &OwnedHandle,
    class: windows_sys::Win32::Security::TOKEN_INFORMATION_CLASS,
    min_size: usize,
) -> io::Result<Vec<u64>> {
    let mut needed: u32 = 0;
    unsafe {
        GetTokenInformation(token.raw(), class, ptr::null_mut(), 0, &mut needed);
    }
    if needed == 0 {
        return Err(last_os_error());
    }
    // Align buffer as u64 so casting to TOKEN_USER/TOKEN_OWNER is always properly aligned.
    let words = (needed as usize).div_ceil(std::mem::size_of::<u64>());
    let mut buf = vec![0u64; words];
    let ok = unsafe {
        GetTokenInformation(
            token.raw(),
            class,
            buf.as_mut_ptr().cast(),
            (words * std::mem::size_of::<u64>()) as u32,
            &mut needed,
        )
    };
    if ok == 0 {
        return Err(last_os_error());
    }
    if (needed as usize) < min_size {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "token information buffer smaller than struct size",
        ));
    }
    Ok(buf)
}

fn open_token_user_buf(token: &OwnedHandle) -> io::Result<Vec<u64>> {
    open_token_info_buf(token, TokenUser, std::mem::size_of::<TOKEN_USER>())
}

fn open_token_owner_buf(token: &OwnedHandle) -> io::Result<Vec<u64>> {
    open_token_info_buf(token, TokenOwner, std::mem::size_of::<TOKEN_OWNER>())
}

fn token_user_sid(buf: &[u64]) -> PSID {
    assert!(
        std::mem::size_of_val(buf) >= std::mem::size_of::<TOKEN_USER>(),
        "TOKEN_USER buffer too small"
    );
    let token_user = unsafe { &*(buf.as_ptr() as *const TOKEN_USER) };
    token_user.User.Sid
}

fn token_owner_sid(buf: &[u64]) -> PSID {
    assert!(
        std::mem::size_of_val(buf) >= std::mem::size_of::<TOKEN_OWNER>(),
        "TOKEN_OWNER buffer too small"
    );
    let token_owner = unsafe { &*(buf.as_ptr() as *const TOKEN_OWNER) };
    token_owner.Owner
}

fn current_process_token() -> io::Result<OwnedHandle> {
    let mut token: HANDLE = ptr::null_mut();
    let ok = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) };
    if ok == 0 {
        return Err(last_os_error());
    }
    OwnedHandle::from_raw(token).ok_or_else(|| io::Error::other("OpenProcessToken returned null"))
}

fn current_user_sid_string() -> io::Result<String> {
    let token = current_process_token()?;
    let buf = open_token_user_buf(&token)?;
    let sid = token_user_sid(&buf);
    let mut sid_w: *mut u16 = ptr::null_mut();
    let ok = unsafe { ConvertSidToStringSidW(sid, &mut sid_w) };
    if ok == 0 || sid_w.is_null() {
        return Err(last_os_error());
    }
    let _guard = LocalMem(sid_w.cast());
    Ok(unsafe { wide_ptr_to_string(sid_w) })
}

fn sanitize_user_key(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        } else {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "user".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn create_manual_reset_event() -> io::Result<OwnedHandle> {
    let raw = unsafe { CreateEventW(ptr::null(), TRUE, FALSE, ptr::null()) };
    OwnedHandle::from_raw(raw).ok_or_else(last_os_error)
}

fn wait_timeout_ms(nonblocking: bool, timeout: Option<Duration>) -> u32 {
    if nonblocking {
        return 0;
    }
    match timeout {
        None => INFINITE,
        Some(d) if d.is_zero() => 0,
        Some(d) => d.as_millis().clamp(1, (INFINITE - 1) as u128) as u32,
    }
}

fn cancel_and_drain(handle: &OwnedHandle, ov: &OVERLAPPED) -> io::Result<usize> {
    unsafe {
        CancelIoEx(handle.raw(), ov);
    }
    let mut transferred: u32 = 0;
    let ok = unsafe { GetOverlappedResult(handle.raw(), ov, &mut transferred, TRUE) };
    if ok != 0 {
        Ok(transferred as usize)
    } else {
        Err(last_os_error())
    }
}

fn is_pipe_eof(win32_err: u32) -> bool {
    matches!(
        win32_err,
        ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED | ERROR_NO_DATA
    )
}

fn create_pipe_instance(
    pipe_name_w: &[u16],
    sd: &SecurityDescriptor,
    first: bool,
    display_path: &Path,
) -> Result<OwnedHandle, PilotError> {
    let mut open_mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
    if first {
        open_mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    let pipe_mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_REJECT_REMOTE_CLIENTS;
    let sa = sd.as_security_attributes();
    let raw = unsafe {
        CreateNamedPipeW(
            pipe_name_w.as_ptr(),
            open_mode,
            pipe_mode,
            PIPE_UNLIMITED_INSTANCES,
            PIPE_BUFFER_BYTES,
            PIPE_BUFFER_BYTES,
            0,
            &sa,
        )
    };
    OwnedHandle::from_raw(raw).ok_or_else(|| {
        let err = last_win32_error();
        if err == ERROR_ACCESS_DENIED && first {
            PilotError::failed(format!("socket already in use: {}", display_path.display()))
        } else {
            PilotError::failed(format!(
                "bind {}: {}",
                display_path.display(),
                io::Error::from_raw_os_error(err as i32)
            ))
        }
    })
}

fn apply_private_dir_dacl(path: &Path) -> io::Result<()> {
    let sd = SecurityDescriptor::for_current_user_dir()?;
    let dacl = sd.dacl()?;
    let path_w = to_wide_path(path);
    let rc = unsafe {
        SetNamedSecurityInfoW(
            path_w.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            dacl,
            ptr::null(),
        )
    };
    if rc != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(rc as i32));
    }
    Ok(())
}

fn path_owned_by_current_user(path: &Path) -> io::Result<bool> {
    let path_w = to_wide_path(path);
    let mut owner: PSID = ptr::null_mut();
    let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
    let rc = unsafe {
        GetNamedSecurityInfoW(
            path_w.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            &mut sd,
        )
    };
    if rc != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(rc as i32));
    }
    let _guard = LocalMem(sd);
    if owner.is_null() {
        return Ok(false);
    }
    let token = current_process_token()?;
    let user_buf = open_token_user_buf(&token)?;
    let self_user_sid = token_user_sid(&user_buf);
    if unsafe { EqualSid(owner, self_user_sid) != 0 } {
        return Ok(true);
    }
    // Elevated Administrator processes assign TokenOwner (e.g. BUILTIN\Administrators)
    // as the default owner of newly created files and directories instead of TokenUser.
    if let Ok(owner_buf) = open_token_owner_buf(&token) {
        let self_owner_sid = token_owner_sid(&owner_buf);
        if !self_owner_sid.is_null() && unsafe { EqualSid(owner, self_owner_sid) != 0 } {
            return Ok(true);
        }
    }
    Ok(false)
}

#[derive(Debug)]
pub(super) struct Stream {
    handle: OwnedHandle,
    nonblocking: AtomicBool,
    read_timeout: Mutex<Option<Duration>>,
    write_timeout: Mutex<Option<Duration>>,
    read_event: Mutex<OwnedHandle>,
    write_event: Mutex<OwnedHandle>,
    is_server: bool,
}

impl Stream {
    fn new(handle: OwnedHandle, is_server: bool) -> io::Result<Self> {
        Ok(Self {
            handle,
            nonblocking: AtomicBool::new(false),
            read_timeout: Mutex::new(None),
            write_timeout: Mutex::new(None),
            read_event: Mutex::new(create_manual_reset_event()?),
            write_event: Mutex::new(create_manual_reset_event()?),
            is_server,
        })
    }

    pub(super) fn connect(endpoint: &Path) -> Result<Self, PilotError> {
        if !is_pipe_path(endpoint) {
            return Err(PilotError::disconnected(format!(
                "connect {}: expected Windows named pipe path (\\\\.\\pipe\\...)",
                endpoint.display()
            )));
        }
        let pipe_name_w = to_wide_path(endpoint);
        let deadline = Instant::now() + CONNECT_RETRY_BUDGET;

        loop {
            let raw = unsafe {
                CreateFileW(
                    pipe_name_w.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED,
                    ptr::null_mut(),
                )
            };
            if let Some(handle) = OwnedHandle::from_raw(raw) {
                return Self::new(handle, false).map_err(|e| {
                    PilotError::disconnected(format!("connect {}: {e}", endpoint.display()))
                });
            }
            let err = last_win32_error();
            if err == ERROR_PIPE_BUSY {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if !remaining.is_zero() {
                    let wait_ms =
                        remaining.as_millis().min(WAIT_NAMED_PIPE_SLICE_MS as u128) as u32;
                    unsafe {
                        WaitNamedPipeW(pipe_name_w.as_ptr(), wait_ms.max(1));
                    }
                    continue;
                }
            }
            return Err(PilotError::disconnected(format!(
                "connect {}: {}",
                endpoint.display(),
                io::Error::from_raw_os_error(err as i32)
            )));
        }
    }

    pub(super) fn try_clone(&self) -> io::Result<Self> {
        let handle = self.handle.try_clone()?;
        let cloned = Self::new(handle, self.is_server)?;
        cloned
            .nonblocking
            .store(self.nonblocking.load(Ordering::Acquire), Ordering::Release);
        *cloned
            .read_timeout
            .lock()
            .unwrap_or_else(|e| e.into_inner()) =
            *self.read_timeout.lock().unwrap_or_else(|e| e.into_inner());
        *cloned
            .write_timeout
            .lock()
            .unwrap_or_else(|e| e.into_inner()) =
            *self.write_timeout.lock().unwrap_or_else(|e| e.into_inner());
        Ok(cloned)
    }

    pub(super) fn set_nonblocking(&self, nonblocking: bool) -> io::Result<()> {
        self.nonblocking.store(nonblocking, Ordering::Release);
        Ok(())
    }

    pub(super) fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        *self.read_timeout.lock().unwrap_or_else(|e| e.into_inner()) = timeout;
        Ok(())
    }

    pub(super) fn set_write_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        *self.write_timeout.lock().unwrap_or_else(|e| e.into_inner()) = timeout;
        Ok(())
    }

    pub(super) fn peer_same_user(&self) -> bool {
        let mut peer_pid: u32 = 0;
        let ok = unsafe {
            if self.is_server {
                GetNamedPipeClientProcessId(self.handle.raw(), &mut peer_pid)
            } else {
                GetNamedPipeServerProcessId(self.handle.raw(), &mut peer_pid)
            }
        };
        if ok == 0 || peer_pid == 0 {
            return false;
        }
        let proc_raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, peer_pid) };
        let Some(peer_proc) = OwnedHandle::from_raw(proc_raw) else {
            return false;
        };
        let mut peer_tok_raw: HANDLE = ptr::null_mut();
        let ok = unsafe { OpenProcessToken(peer_proc.raw(), TOKEN_QUERY, &mut peer_tok_raw) };
        if ok == 0 {
            return false;
        }
        let Some(peer_tok) = OwnedHandle::from_raw(peer_tok_raw) else {
            return false;
        };
        let Ok(self_tok) = current_process_token() else {
            return false;
        };
        let (Ok(peer_buf), Ok(self_buf)) = (
            open_token_user_buf(&peer_tok),
            open_token_user_buf(&self_tok),
        ) else {
            return false;
        };
        let peer_sid = token_user_sid(&peer_buf);
        let self_sid = token_user_sid(&self_buf);
        unsafe { EqualSid(peer_sid, self_sid) != 0 }
    }

    pub(super) fn peer_closed(&self) -> bool {
        // SAFETY: a null buffer with zero length only queries the pipe state.
        let ok = unsafe {
            PeekNamedPipe(
                self.handle.raw(),
                ptr::null_mut(),
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        ok == 0 && is_pipe_eof(last_win32_error())
    }
}

impl Read for &Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let max_len = buf.len().min(u32::MAX as usize) as u32;
        if max_len == 0 {
            return Ok(0);
        }
        let is_nb = self.nonblocking.load(Ordering::Acquire);
        let timeout = *self.read_timeout.lock().unwrap_or_else(|e| e.into_inner());
        let wait_ms = wait_timeout_ms(is_nb, timeout);

        let ev = self.read_event.lock().unwrap_or_else(|e| e.into_inner());
        if unsafe { ResetEvent(ev.raw()) } == 0 {
            return Err(last_os_error());
        }
        let mut ov = OVERLAPPED::default();
        ov.hEvent = ev.raw();
        let mut bytes: u32 = 0;

        let ok = unsafe {
            ReadFile(
                self.handle.raw(),
                buf.as_mut_ptr(),
                max_len,
                &mut bytes,
                &mut ov,
            )
        };
        if ok != 0 {
            return Ok(bytes as usize);
        }
        let err = last_win32_error();
        if is_pipe_eof(err) {
            return Ok(0);
        }
        if err == ERROR_MORE_DATA {
            return Ok(bytes as usize);
        }
        if err != ERROR_IO_PENDING {
            return Err(io::Error::from_raw_os_error(err as i32));
        }

        match unsafe { WaitForSingleObject(ev.raw(), wait_ms) } {
            WAIT_OBJECT_0 => {
                let ok = unsafe { GetOverlappedResult(self.handle.raw(), &ov, &mut bytes, FALSE) };
                if ok != 0 {
                    Ok(bytes as usize)
                } else {
                    let err = last_win32_error();
                    if err == ERROR_IO_INCOMPLETE {
                        match cancel_and_drain(&self.handle, &ov) {
                            Ok(n) => Ok(n),
                            Err(e) if is_pipe_eof(e.raw_os_error().unwrap_or(0) as u32) => Ok(0),
                            Err(e) => Err(e),
                        }
                    } else if is_pipe_eof(err) {
                        Ok(0)
                    } else if err == ERROR_MORE_DATA {
                        Ok(bytes as usize)
                    } else {
                        Err(io::Error::from_raw_os_error(err as i32))
                    }
                }
            }
            WAIT_TIMEOUT => match cancel_and_drain(&self.handle, &ov) {
                Ok(n) => Ok(n),
                Err(e) => {
                    let raw = e.raw_os_error().unwrap_or(0) as u32;
                    if is_pipe_eof(raw) {
                        Ok(0)
                    } else if raw == ERROR_OPERATION_ABORTED {
                        let kind = if is_nb {
                            io::ErrorKind::WouldBlock
                        } else {
                            io::ErrorKind::TimedOut
                        };
                        Err(io::Error::new(kind, "named pipe read timed out"))
                    } else {
                        Err(e)
                    }
                }
            },
            _ => {
                let wait_err = last_os_error();
                let _ = cancel_and_drain(&self.handle, &ov);
                Err(wait_err)
            }
        }
    }
}

impl Write for &Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let max_len = buf.len().min(u32::MAX as usize) as u32;
        if max_len == 0 {
            return Ok(0);
        }
        let is_nb = self.nonblocking.load(Ordering::Acquire);
        let timeout = *self.write_timeout.lock().unwrap_or_else(|e| e.into_inner());
        let wait_ms = wait_timeout_ms(is_nb, timeout);

        let ev = self.write_event.lock().unwrap_or_else(|e| e.into_inner());
        if unsafe { ResetEvent(ev.raw()) } == 0 {
            return Err(last_os_error());
        }
        let mut ov = OVERLAPPED::default();
        ov.hEvent = ev.raw();
        let mut bytes: u32 = 0;

        let ok = unsafe {
            WriteFile(
                self.handle.raw(),
                buf.as_ptr(),
                max_len,
                &mut bytes,
                &mut ov,
            )
        };
        if ok != 0 {
            return Ok(bytes as usize);
        }
        let err = last_win32_error();
        if err != ERROR_IO_PENDING {
            return Err(io::Error::from_raw_os_error(err as i32));
        }

        match unsafe { WaitForSingleObject(ev.raw(), wait_ms) } {
            WAIT_OBJECT_0 => {
                let ok = unsafe { GetOverlappedResult(self.handle.raw(), &ov, &mut bytes, FALSE) };
                if ok != 0 {
                    Ok(bytes as usize)
                } else {
                    let err = last_win32_error();
                    if err == ERROR_IO_INCOMPLETE {
                        cancel_and_drain(&self.handle, &ov)
                    } else {
                        Err(io::Error::from_raw_os_error(err as i32))
                    }
                }
            }
            WAIT_TIMEOUT => match cancel_and_drain(&self.handle, &ov) {
                Ok(n) => Ok(n),
                Err(e) => {
                    let raw = e.raw_os_error().unwrap_or(0) as u32;
                    if raw == ERROR_OPERATION_ABORTED {
                        let kind = if is_nb {
                            io::ErrorKind::WouldBlock
                        } else {
                            io::ErrorKind::TimedOut
                        };
                        Err(io::Error::new(kind, "named pipe write timed out"))
                    } else {
                        Err(e)
                    }
                }
            },
            _ => {
                let wait_err = last_os_error();
                let _ = cancel_and_drain(&self.handle, &ov);
                Err(wait_err)
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct ListenerState {
    display_path: PathBuf,
    pipe_name_w: Vec<u16>,
    sd: SecurityDescriptor,
    pending_pipe: Option<OwnedHandle>,
    connect_event: OwnedHandle,
    // Heap-boxed so its address remains stable while an overlapped ConnectNamedPipe is pending.
    connect_overlapped: Box<OVERLAPPED>,
    connect_pending: bool,
    cleaned: bool,
}

impl std::fmt::Debug for ListenerState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ListenerState")
            .field("display_path", &self.display_path)
            .field("pending_pipe", &self.pending_pipe)
            .field("connect_event", &self.connect_event)
            .field(
                "connect_overlapped",
                &(&*self.connect_overlapped as *const OVERLAPPED),
            )
            .field("connect_pending", &self.connect_pending)
            .field("cleaned", &self.cleaned)
            .finish()
    }
}

// ListenerState owns all Win32 handles/OVERLAPPED exclusively behind a Mutex.
unsafe impl Send for ListenerState {}

impl ListenerState {
    fn cancel_pending_connect(&mut self) {
        if self.connect_pending {
            if let Some(ref pipe) = self.pending_pipe {
                let _ = cancel_and_drain(pipe, &self.connect_overlapped);
            }
            self.connect_pending = false;
        }
    }

    fn cleanup(&mut self) {
        if self.cleaned {
            return;
        }
        self.cleaned = true;
        self.cancel_pending_connect();
        self.pending_pipe.take();
    }

    fn ensure_pending_pipe(&mut self) -> io::Result<()> {
        if self.pending_pipe.is_some() {
            return Ok(());
        }
        let pipe = create_pipe_instance(&self.pipe_name_w, &self.sd, false, &self.display_path)
            .map_err(|e| io::Error::other(e.message))?;
        self.pending_pipe = Some(pipe);
        Ok(())
    }

    fn begin_connect(&mut self) -> io::Result<bool> {
        let Some(ref pipe) = self.pending_pipe else {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "named pipe listener is closed",
            ));
        };
        if unsafe { ResetEvent(self.connect_event.raw()) } == 0 {
            return Err(last_os_error());
        }
        *self.connect_overlapped = OVERLAPPED::default();
        self.connect_overlapped.hEvent = self.connect_event.raw();
        let ok = unsafe { ConnectNamedPipe(pipe.raw(), &mut *self.connect_overlapped) };
        if ok != 0 {
            return Ok(true);
        }
        match last_win32_error() {
            ERROR_PIPE_CONNECTED => Ok(true),
            ERROR_IO_PENDING => {
                self.connect_pending = true;
                Ok(false)
            }
            err => Err(io::Error::from_raw_os_error(err as i32)),
        }
    }

    fn finish_accepted(&mut self) -> io::Result<Stream> {
        let pipe = self
            .pending_pipe
            .take()
            .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "missing pipe handle"))?;
        self.connect_pending = false;
        // Pre-create the next listening instance so back-to-back clients don't hit ERROR_FILE_NOT_FOUND.
        if let Ok(next) =
            create_pipe_instance(&self.pipe_name_w, &self.sd, false, &self.display_path)
        {
            self.pending_pipe = Some(next);
            let _ = self.begin_connect();
        }
        Stream::new(pipe, true)
    }
}

impl Drop for ListenerState {
    fn drop(&mut self) {
        self.cleanup();
    }
}

#[derive(Debug)]
pub(super) struct Listener {
    state: Mutex<ListenerState>,
}

impl Listener {
    pub(super) fn bind(endpoint: &Path) -> Result<Self, PilotError> {
        if !is_pipe_path(endpoint) {
            return Err(PilotError::failed(format!(
                "bind {}: expected Windows named pipe path (\\\\.\\pipe\\...)",
                endpoint.display()
            )));
        }
        let sd = SecurityDescriptor::for_current_user()
            .map_err(|e| PilotError::failed(format!("create pipe security descriptor: {e}")))?;
        let pipe_name_w = to_wide_path(endpoint);
        let pipe = create_pipe_instance(&pipe_name_w, &sd, true, endpoint)?;
        let connect_event = create_manual_reset_event()
            .map_err(|e| PilotError::failed(format!("create pipe accept event: {e}")))?;

        let mut state = ListenerState {
            display_path: endpoint.to_path_buf(),
            pipe_name_w,
            sd,
            pending_pipe: Some(pipe),
            connect_event,
            connect_overlapped: Box::new(OVERLAPPED::default()),
            connect_pending: false,
            cleaned: false,
        };
        // Prime the initial overlapped ConnectNamedPipe so clients can connect immediately.
        if let Err(e) = state.begin_connect() {
            state.cleanup();
            return Err(PilotError::failed(format!(
                "listen {}: {e}",
                endpoint.display()
            )));
        }

        Ok(Self {
            state: Mutex::new(state),
        })
    }

    pub(super) fn accept(&self) -> io::Result<Stream> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.cleaned {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "named pipe listener stopped",
            ));
        }
        state.ensure_pending_pipe()?;
        if !state.connect_pending {
            return if state.begin_connect()? {
                state.finish_accepted()
            } else {
                Err(io::ErrorKind::WouldBlock.into())
            };
        }

        match unsafe { WaitForSingleObject(state.connect_event.raw(), 0) } {
            WAIT_TIMEOUT => Err(io::ErrorKind::WouldBlock.into()),
            WAIT_OBJECT_0 => {
                let Some(ref pipe) = state.pending_pipe else {
                    state.connect_pending = false;
                    return Err(io::Error::new(
                        io::ErrorKind::BrokenPipe,
                        "named pipe listener closed",
                    ));
                };
                let mut transferred: u32 = 0;
                let ok = unsafe {
                    GetOverlappedResult(
                        pipe.raw(),
                        &*state.connect_overlapped,
                        &mut transferred,
                        FALSE,
                    )
                };
                if ok != 0 {
                    state.connect_pending = false;
                    state.finish_accepted()
                } else {
                    let err = last_win32_error();
                    if err == ERROR_IO_INCOMPLETE {
                        let _ = cancel_and_drain(pipe, &state.connect_overlapped);
                    }
                    state.connect_pending = false;
                    // Recreate the pipe instance after a failed accept.
                    state.pending_pipe.take();
                    Err(io::Error::from_raw_os_error(err as i32))
                }
            }
            _ => Err(last_os_error()),
        }
    }

    pub(super) fn cleanup(&self) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cleanup();
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.cleanup();
    }
}

pub(super) fn diagnose_endpoint(path: &Path) -> EndpointDiagnosis {
    if !is_pipe_path(path) {
        return match fs::symlink_metadata(path) {
            Err(_) => EndpointDiagnosis::Missing,
            Ok(_) => EndpointDiagnosis::NotEndpoint,
        };
    }
    let pipe_name_w = to_wide_path(path);
    let ok = unsafe { WaitNamedPipeW(pipe_name_w.as_ptr(), NMPWAIT_NOWAIT) };
    if ok != 0 {
        return EndpointDiagnosis::Other;
    }
    match last_win32_error() {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND | ERROR_INVALID_NAME => {
            EndpointDiagnosis::Missing
        }
        _ => EndpointDiagnosis::Other,
    }
}

pub(super) fn is_live_endpoint(path: &Path) -> bool {
    if !is_pipe_path(path) {
        return false;
    }
    let pipe_name_w = to_wide_path(path);
    let ok = unsafe { WaitNamedPipeW(pipe_name_w.as_ptr(), NMPWAIT_NOWAIT) };
    if ok != 0 {
        return true;
    }
    matches!(
        last_win32_error(),
        ERROR_SEM_TIMEOUT | ERROR_PIPE_BUSY | ERROR_ACCESS_DENIED
    )
}

pub(super) fn process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid) };
    let Some(proc_handle) = OwnedHandle::from_raw(raw) else {
        return last_win32_error() == ERROR_ACCESS_DENIED;
    };
    let mut exit_code: u32 = 0;
    let ok = unsafe { GetExitCodeProcess(proc_handle.raw(), &mut exit_code) };
    ok != 0 && exit_code == STILL_ACTIVE as u32
}

pub(super) fn current_user_id() -> u32 {
    0
}

pub(super) fn current_user_key() -> String {
    if let Ok(sid) = current_user_sid_string() {
        return sanitize_user_key(&sid);
    }
    if let Ok(username) = std::env::var("USERNAME") {
        let trimmed = username.trim();
        if !trimmed.is_empty() {
            return sanitize_user_key(trimmed);
        }
    }
    "user".to_owned()
}

pub(super) fn ensure_private_dir(dir: &Path) -> Result<(), PilotError> {
    let dir_w = to_wide_path(dir);
    let attrs = unsafe { GetFileAttributesW(dir_w.as_ptr()) };
    if attrs == INVALID_FILE_ATTRIBUTES {
        let err = last_win32_error();
        if err != ERROR_FILE_NOT_FOUND && err != ERROR_PATH_NOT_FOUND {
            return Err(PilotError::failed(format!(
                "inspect registry dir {}: {}",
                dir.display(),
                io::Error::from_raw_os_error(err as i32)
            )));
        }
        fs::create_dir_all(dir).map_err(|e| {
            PilotError::failed(format!("create registry dir {}: {e}", dir.display()))
        })?;
        let created_attrs = unsafe { GetFileAttributesW(dir_w.as_ptr()) };
        if created_attrs == INVALID_FILE_ATTRIBUTES
            || (created_attrs & FILE_ATTRIBUTE_DIRECTORY) == 0
            || (created_attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0
        {
            return Err(PilotError::failed(format!(
                "registry path {} is not a real directory (refusing symlink or non-directory)",
                dir.display()
            )));
        }
        if !path_owned_by_current_user(dir).unwrap_or(false) {
            return Err(PilotError::failed(format!(
                "registry directory {} failed ownership check",
                dir.display()
            )));
        }
        apply_private_dir_dacl(dir).map_err(|e| {
            PilotError::failed(format!("secure registry dir {}: {e}", dir.display()))
        })?;
        return Ok(());
    }
    if (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0 || (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
        return Err(PilotError::failed(format!(
            "registry path {} is not a real directory (refusing symlink or non-directory)",
            dir.display()
        )));
    }
    if !path_owned_by_current_user(dir).unwrap_or(false) {
        return Err(PilotError::failed(format!(
            "registry directory {} is not owned by uid {}",
            dir.display(),
            current_user_key()
        )));
    }
    Ok(())
}

pub(super) fn is_private_dir_owned_by_current_user(dir: &Path) -> bool {
    let dir_w = to_wide_path(dir);
    let attrs = unsafe { GetFileAttributesW(dir_w.as_ptr()) };
    if attrs == INVALID_FILE_ATTRIBUTES
        || (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0
        || (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    {
        return false;
    }
    path_owned_by_current_user(dir).unwrap_or(false)
}

pub(super) fn is_private_file_owned_by_current_user(path: &Path) -> bool {
    let path_w = to_wide_path(path);
    let attrs = unsafe { GetFileAttributesW(path_w.as_ptr()) };
    if attrs == INVALID_FILE_ATTRIBUTES
        || (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0
        || (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    {
        return false;
    }
    path_owned_by_current_user(path).unwrap_or(false)
}

pub(super) fn create_private_file_new(path: &Path) -> io::Result<File> {
    let sd = SecurityDescriptor::for_current_user()?;
    let sa = sd.as_security_attributes();
    let path_w = to_wide_path(path);
    let raw = unsafe {
        CreateFileW(
            path_w.as_ptr(),
            GENERIC_WRITE,
            0,
            &sa,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT,
            ptr::null_mut(),
        )
    };
    if raw.is_null() || raw == INVALID_HANDLE_VALUE {
        return Err(last_os_error());
    }
    // Safety: raw is a valid, freshly owned file handle.
    Ok(unsafe { File::from_raw_handle(raw) })
}

pub(super) fn write_private_file_atomic(
    tmp_path: &Path,
    final_path: &Path,
    bytes: &[u8],
) -> io::Result<()> {
    // Reject any pre-existing reparse point at tmp_path before removing a stale temp file.
    let tmp_w = to_wide_path(tmp_path);
    let attrs = unsafe { GetFileAttributesW(tmp_w.as_ptr()) };
    if attrs != INVALID_FILE_ATTRIBUTES {
        if (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0 || (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "refusing to replace non-file temp path {}",
                    tmp_path.display()
                ),
            ));
        }
        let _ = fs::remove_file(tmp_path);
    }
    let write_res = (|| -> io::Result<()> {
        let mut file = create_private_file_new(tmp_path)?;
        file.write_all(bytes)?;
        file.flush()?;
        drop(file);
        fs::rename(tmp_path, final_path)?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = fs::remove_file(tmp_path);
    }
    write_res
}

pub(super) fn default_auto_endpoint_path(
    _registry_dir: &Path,
    sanitized_app: &str,
    pid: u32,
) -> Result<PathBuf, PilotError> {
    let user_key = current_user_key();
    let prefix = format!(r"\\.\pipe\gpui-pilot-{user_key}-");
    let suffix = format!("-{pid}");
    let max_app_chars = MAX_WINDOWS_PIPE_NAME_CHARS.saturating_sub(prefix.len() + suffix.len());
    if max_app_chars < 4 {
        return Err(PilotError::failed(
            "user key is too long for a Windows named pipe path",
        ));
    }
    let mut app = if sanitized_app.is_empty() {
        "gpui-app".to_owned()
    } else {
        sanitized_app.to_owned()
    };
    if app.len() > max_app_chars {
        app.truncate(max_app_chars);
        let trimmed = app.trim_end_matches('-');
        app = if trimmed.is_empty() {
            "app".to_owned()
        } else {
            trimmed.to_owned()
        };
    }
    Ok(PathBuf::from(format!("{prefix}{app}{suffix}")))
}

pub(super) fn normalize_endpoint_path(path: &Path) -> PathBuf {
    if is_pipe_path(path) {
        return path.to_path_buf();
    }
    if path.is_relative() {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    } else {
        path.to_path_buf()
    }
}
