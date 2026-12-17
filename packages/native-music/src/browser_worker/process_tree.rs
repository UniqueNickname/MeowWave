use std::io;
use tokio::process::{Child, Command};

#[cfg(windows)]
pub(super) struct Tree(std::os::windows::io::OwnedHandle);

#[cfg(windows)]
impl Tree {
    pub(super) fn configure(command: &mut Command) {
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    pub(super) fn attach(child: &Child) -> io::Result<Self> {
        use std::os::windows::io::{FromRawHandle, RawHandle};
        use windows_sys::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };
        // The child cannot launch Chromium until it receives its first frame,
        // which the caller does not write until this job is fully configured.
        let process = child
            .raw_handle()
            .ok_or_else(|| io::Error::other("missing child process"))?;
        // SAFETY: null security/name arguments create a private, unnamed job.
        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: job is a newly owned valid handle, never shared or inherited.
        let owned = unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(job as RawHandle) };
        // SAFETY: zeroed Windows POD, populated with the documented limit flag.
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        limits.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_JOB_MEMORY;
        limits.JobMemoryLimit = 768 * 1024 * 1024;
        // SAFETY: both handles are live; Win32 copies the provided limits.
        let ok = unsafe {
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of_val(&limits) as u32,
            ) != 0
                && AssignProcessToJobObject(job, process.cast()) != 0
        };
        if !ok {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(owned))
    }
    pub(super) fn stop(&mut self, _: &mut Child) {
        use std::os::windows::io::AsRawHandle;
        // SAFETY: this is the private live job owned by this worker.
        unsafe {
            windows_sys::Win32::System::JobObjects::TerminateJobObject(
                self.0.as_raw_handle().cast(),
                1,
            )
        };
    }
}

#[cfg(unix)]
pub(super) struct Tree(i32);

#[cfg(unix)]
impl Tree {
    pub(super) fn configure(command: &mut Command) {
        command.process_group(0);
    }
    pub(super) fn attach(child: &Child) -> io::Result<Self> {
        let pid = child
            .id()
            .and_then(|id| i32::try_from(id).ok())
            .filter(|id| *id > 1)
            .ok_or_else(|| io::Error::other("missing child process"))?;
        Ok(Self(pid))
    }
    pub(super) fn stop(&mut self, child: &mut Child) {
        if child.id() == Some(self.0 as u32) {
            // SAFETY: this ID belongs to the unreaped child that started its
            // own process group; never signal the caller's process group.
            unsafe { libc::kill(-self.0, libc::SIGKILL) };
        }
    }
}
