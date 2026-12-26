//! Service-mode ownership of the stdio protocol channel.
//!
//! The host attaches the JSON-RPC / multiplexed protocol to the plugin's
//! process stdio. That makes the channel look like ordinary stdin/stdout to
//! every child process the plugin spawns: a child can read requests, write
//! garbage into replies, or keep the host from seeing EOF. It also makes an
//! accidental `println!` corrupt the protocol.
//!
//! Service entry points therefore duplicate the two protocol streams into
//! private handles, mark those handles close-on-exec / non-inheritable, and
//! replace the public stdin/stdout with inert streams (stdin -> null, stdout
//! -> stderr). The protocol loop keeps using the private handles; children
//! inherit only the inert streams.
//!
//! `oneshot` does not claim stdio: the hook contract intentionally uses
//! stdin for arguments and stdout for the result.

use std::fs::File;
use std::io;

/// Duplicate stdin/stdout for the protocol loop and make the public standard
/// streams inert for spawned children.
///
/// Must be called before any worker or child process exists. On failure the
/// caller must not fall back to the public streams; the process should exit.
pub(crate) fn claim() -> io::Result<(File, File)> {
    imp::claim()
}

#[cfg(unix)]
mod imp {
    use super::*;
    use std::os::raw::c_int;
    use std::os::unix::io::{AsRawFd, FromRawFd};

    extern "C" {
        fn dup(oldfd: c_int) -> c_int;
        fn dup2(oldfd: c_int, newfd: c_int) -> c_int;
        fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
        fn close(fd: c_int) -> c_int;
    }

    const F_GETFD: c_int = 1;
    const F_SETFD: c_int = 2;
    const FD_CLOEXEC: c_int = 1;

    fn set_cloexec(fd: c_int) -> io::Result<()> {
        // SAFETY: `fd` is a descriptor owned by this function; fcntl only
        // reads/sets its descriptor flags.
        let flags = unsafe { fcntl(fd, F_GETFD) };
        if flags < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: as above; the third argument is the new descriptor flags.
        if unsafe { fcntl(fd, F_SETFD, flags | FD_CLOEXEC) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn close_quietly(fd: c_int) {
        // SAFETY: `fd` is a descriptor this module owns on the error path.
        unsafe {
            close(fd);
        }
    }

    pub(super) fn claim() -> io::Result<(File, File)> {
        // SAFETY: dup duplicates the process's standard descriptors.
        let input = unsafe { dup(0) };
        if input < 0 {
            return Err(io::Error::last_os_error());
        }
        if let Err(error) = set_cloexec(input) {
            close_quietly(input);
            return Err(error);
        }
        // SAFETY: as above, for stdout.
        let output = unsafe { dup(1) };
        if output < 0 {
            let error = io::Error::last_os_error();
            close_quietly(input);
            return Err(error);
        }
        if let Err(error) = set_cloexec(output) {
            close_quietly(input);
            close_quietly(output);
            return Err(error);
        }

        let devnull = match File::open("/dev/null") {
            Ok(file) => file,
            Err(error) => {
                close_quietly(input);
                close_quietly(output);
                return Err(error);
            }
        };
        // SAFETY: fd 0 is the process's stdin; dup2 atomically replaces it.
        if unsafe { dup2(devnull.as_raw_fd(), 0) } < 0 {
            let error = io::Error::last_os_error();
            close_quietly(input);
            close_quietly(output);
            return Err(error);
        }
        // SAFETY: fd 2 is the host's log channel; stdout becomes a copy of it.
        if unsafe { dup2(2, 1) } < 0 {
            let error = io::Error::last_os_error();
            close_quietly(input);
            close_quietly(output);
            return Err(error);
        }
        // SAFETY: `input` and `output` are fresh descriptors owned by us.
        Ok(unsafe { (File::from_raw_fd(input), File::from_raw_fd(output)) })
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, RawHandle};
    use std::ptr;

    type Handle = *mut c_void;
    type Bool = i32;

    const STD_INPUT_HANDLE: u32 = -10_i32 as u32;
    const STD_OUTPUT_HANDLE: u32 = -11_i32 as u32;
    const STD_ERROR_HANDLE: u32 = -12_i32 as u32;
    const DUPLICATE_SAME_ACCESS: u32 = 0x0000_0002;
    const HANDLE_FLAG_INHERIT: u32 = 0x0000_0001;
    const INVALID_HANDLE_VALUE: Handle = usize::MAX as Handle;

    extern "system" {
        fn GetStdHandle(n_std_handle: u32) -> Handle;
        fn SetStdHandle(n_std_handle: u32, h_handle: Handle) -> Bool;
        fn DuplicateHandle(
            h_source_process: Handle,
            h_source: Handle,
            h_target_process: Handle,
            lp_target: *mut Handle,
            dw_desired_access: u32,
            b_inherit_handle: Bool,
            dw_options: u32,
        ) -> Bool;
        fn GetCurrentProcess() -> Handle;
        fn SetHandleInformation(h_object: Handle, dw_mask: u32, dw_flags: u32) -> Bool;
        fn CloseHandle(h_object: Handle) -> Bool;
    }

    fn std_handle(which: u32) -> io::Result<Handle> {
        // SAFETY: GetStdHandle only queries the process's standard handle.
        let handle = unsafe { GetStdHandle(which) };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        Ok(handle)
    }

    fn duplicate(source: Handle, inheritable: bool) -> io::Result<Handle> {
        let mut target: Handle = ptr::null_mut();
        // SAFETY: source is a live handle; target is a writable out pointer;
        // GetCurrentProcess is a pseudo-handle accepted by DuplicateHandle.
        let ok = unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                source,
                GetCurrentProcess(),
                &mut target,
                0,
                i32::from(inheritable),
                DUPLICATE_SAME_ACCESS,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(target)
    }

    fn set_inheritable(handle: Handle) -> io::Result<()> {
        // SAFETY: handle is owned by this module; only its inherit flag is
        // changed.
        if unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn no_inherit(handle: Handle) -> io::Result<()> {
        // SAFETY: handle is one of the process's standard handles.
        if unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn close_quietly(handle: Handle) {
        if !handle.is_null() && handle != INVALID_HANDLE_VALUE {
            // SAFETY: the handle is owned by this module on the error path.
            unsafe {
                CloseHandle(handle);
            }
        }
    }

    pub(super) fn claim() -> io::Result<(File, File)> {
        let old_input = std_handle(STD_INPUT_HANDLE)?;
        let old_output = std_handle(STD_OUTPUT_HANDLE)?;
        let old_error = std_handle(STD_ERROR_HANDLE)?;

        let protocol_input = duplicate(old_input, false)?;
        let protocol_output = match duplicate(old_output, false) {
            Ok(handle) => handle,
            Err(error) => {
                close_quietly(protocol_input);
                return Err(error);
            }
        };

        // The old handles were inheritable to this process. Never let a child
        // inherit them now that they carry the protocol.
        if let Err(error) = no_inherit(old_input).and_then(|_| no_inherit(old_output)) {
            close_quietly(protocol_input);
            close_quietly(protocol_output);
            return Err(error);
        }

        // New stdin: NUL, inheritable so child stdio can point at it.
        let null_input = match File::open("NUL") {
            Ok(file) => file,
            Err(error) => {
                close_quietly(protocol_input);
                close_quietly(protocol_output);
                return Err(error);
            }
        };
        let null_handle = null_input.as_raw_handle() as Handle;
        if let Err(error) = set_inheritable(null_handle) {
            close_quietly(protocol_input);
            close_quietly(protocol_output);
            return Err(error);
        }

        // New stdout: a copy of stderr, so stray prints remain visible in the
        // host's log channel instead of corrupting the protocol.
        let log_output = match duplicate(old_error, true) {
            Ok(handle) => handle,
            Err(error) => {
                close_quietly(protocol_input);
                close_quietly(protocol_output);
                return Err(error);
            }
        };

        // SAFETY: both handles are live; SetStdHandle only swaps the standard
        // handle table entries.
        let input_ok = unsafe { SetStdHandle(STD_INPUT_HANDLE, null_handle) };
        let output_ok = unsafe { SetStdHandle(STD_OUTPUT_HANDLE, log_output) };
        if input_ok == 0 || output_ok == 0 {
            let error = io::Error::last_os_error();
            close_quietly(protocol_input);
            close_quietly(protocol_output);
            close_quietly(log_output);
            return Err(error);
        }

        // Keep the NUL and log output handles alive for the whole process:
        // SetStdHandle does not take ownership, and Rust's lazy std streams may
        // read them at any later time.
        std::mem::forget(null_input);
        // SAFETY: `protocol_input` and `protocol_output` are fresh duplicated
        // handles owned by these File values.
        Ok(unsafe {
            (
                File::from_raw_handle(protocol_input as RawHandle),
                File::from_raw_handle(protocol_output as RawHandle),
            )
        })
    }
}

#[cfg(not(any(unix, windows)))]
mod imp {
    use super::*;

    pub(super) fn claim() -> io::Result<(File, File)> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "the service-mode protocol channel has no stdio claim on this target",
        ))
    }
}
