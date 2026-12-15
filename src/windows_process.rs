use process_wrap::std::ChildWrapper;
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::Mutex,
};
use windows::Win32::{
    Foundation::{
        CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_NO_MORE_ITEMS, HANDLE,
    },
    System::{
        Diagnostics::ProcessSnapshotting::{
            HPSS, HPSSWALK, PSS_CAPTURE_THREADS, PSS_THREAD_ENTRY, PSS_THREAD_FLAGS_TERMINATED,
            PSS_WALK_THREADS, PssCaptureSnapshot, PssFreeSnapshot, PssWalkMarkerCreate,
            PssWalkMarkerFree, PssWalkSnapshot,
        },
        IO::{CancelIoEx, CancelSynchronousIo},
        Threading::{
            GetCurrentProcess, GetCurrentThread, OpenThread, ResumeThread, THREAD_SUSPEND_RESUME,
        },
    },
};

/// Only this command's I/O threads register handles here. No process search is required.
#[derive(Default)]
pub(crate) struct IoThread(Mutex<Option<IoHandles>>);
struct IoHandles {
    thread: OwnedHandle,
    pipe: OwnedHandle,
}
pub(crate) struct IoRegistration<'a>(&'a IoThread);
impl Drop for IoRegistration<'_> {
    fn drop(&mut self) {
        self.0
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
    }
}
impl IoThread {
    pub(crate) fn register(&self, pipe: &impl AsRawHandle) -> io::Result<IoRegistration<'_>> {
        let duplicate = |source: HANDLE| -> io::Result<OwnedHandle> {
            let mut handle = HANDLE::default();
            unsafe {
                DuplicateHandle(
                    GetCurrentProcess(),
                    source,
                    GetCurrentProcess(),
                    &mut handle,
                    0,
                    false,
                    DUPLICATE_SAME_ACCESS,
                )
                .map_err(io::Error::other)?;
                Ok(OwnedHandle::from_raw_handle(handle.0))
            }
        };
        let handles = IoHandles {
            thread: duplicate(unsafe { GetCurrentThread() })?,
            pipe: duplicate(HANDLE(pipe.as_raw_handle()))?,
        };
        let mut slot = self.0.lock().unwrap_or_else(|error| error.into_inner());
        if slot.is_some() {
            return Err(io::Error::other("The Git I/O thread registered twice."));
        }
        *slot = Some(handles);
        Ok(IoRegistration(self))
    }
    pub(crate) fn cancel(&self) {
        if let Some(handles) = self
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_ref()
        {
            // ERROR_NOT_FOUND also occurs between two reads. The caller retries
            // until the registered thread exits, so that race cannot retain a pipe.
            unsafe {
                // Rust process pipes can use overlapped I/O. Disk writes can be synchronous.
                let _ = CancelIoEx(HANDLE(handles.pipe.as_raw_handle()), None);
                let _ = CancelSynchronousIo(HANDLE(handles.thread.as_raw_handle()));
            }
        }
    }
}

struct Snapshot {
    handle: HPSS,
    marker: HPSSWALK,
}
impl Drop for Snapshot {
    fn drop(&mut self) {
        // Both snapshot objects reside in this process and do not outlive this guard.
        unsafe {
            if !self.marker.is_invalid() {
                PssWalkMarkerFree(self.marker);
            }
            if !self.handle.is_invalid() {
                PssFreeSnapshot(GetCurrentProcess(), self.handle);
            }
        }
    }
}

fn check(code: u32) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}

pub(crate) fn resume(child: &dyn ChildWrapper) -> io::Result<()> {
    let process = child
        .process_handle()
        .ok_or_else(|| io::Error::other("The Git process handle is unavailable."))?;
    let mut snapshot = Snapshot {
        handle: HPSS::default(),
        marker: HPSSWALK::default(),
    };
    // The child is still suspended in its assigned Job. Capture only its threads.
    unsafe {
        check(PssCaptureSnapshot(
            HANDLE(process.as_raw_handle()),
            PSS_CAPTURE_THREADS,
            None,
            &mut snapshot.handle,
        ))?;
        check(PssWalkMarkerCreate(None, &mut snapshot.marker))?;
        let mut resumed = false;
        loop {
            let mut thread = PSS_THREAD_ENTRY::default();
            let buffer = std::slice::from_raw_parts_mut(
                (&mut thread as *mut PSS_THREAD_ENTRY).cast::<u8>(),
                std::mem::size_of::<PSS_THREAD_ENTRY>(),
            );
            let code = PssWalkSnapshot(
                snapshot.handle,
                PSS_WALK_THREADS,
                snapshot.marker,
                Some(buffer),
            );
            if code == ERROR_NO_MORE_ITEMS.0 {
                break;
            }
            check(code)?;
            if thread.Flags.contains(PSS_THREAD_FLAGS_TERMINATED) || thread.SuspendCount == 0 {
                continue;
            }
            let handle = OpenThread(THREAD_SUSPEND_RESUME, false, thread.ThreadId)
                .map_err(io::Error::other)?;
            let previous = ResumeThread(handle);
            let error = if previous == u32::MAX {
                Some(io::Error::last_os_error())
            } else {
                None
            };
            let _ = CloseHandle(handle);
            if let Some(error) = error {
                return Err(error);
            }
            resumed |= previous > 0;
        }
        if !resumed {
            return Err(io::Error::other("The suspended Git thread was not found."));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::Read,
        os::windows::process::CommandExt,
        process::{Command, Stdio},
        sync::Arc,
        thread,
        time::{Duration, Instant},
    };
    #[test]
    fn cancel_a_pipe_read_while_its_external_writer_stays_open() {
        let mut child = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Start-Sleep -Seconds 30",
            ])
            .creation_flags(0x08000000)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let io = Arc::new(IoThread::default());
        let registered = io.clone();
        let reader = thread::spawn(move || {
            let _registered = registered.register(&stdout)?;
            stdout.read(&mut [0; 1])
        });
        let start = Instant::now();
        while !reader.is_finished() && start.elapsed() < Duration::from_secs(3) {
            io.cancel();
            thread::sleep(Duration::from_millis(5));
        }
        let elapsed = start.elapsed();
        // Always close the owned helper before assertions, including a failed cancellation.
        let _ = child.kill();
        let _ = child.wait();
        let result = reader.join().unwrap();
        assert!(
            elapsed < Duration::from_secs(1),
            "The pipe read did not stop promptly: {elapsed:?}"
        );
        assert_eq!(result.unwrap_err().raw_os_error(), Some(995));
    }
}
