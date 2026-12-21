use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::{Component, Path, Prefix},
    process::Child,
};

use windows_sys::Win32::{
    Storage::FileSystem::GetDriveTypeW,
    System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_JOB_MEMORY,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    },
};

pub(super) fn local_path(path: &Path) -> bool {
    // Check both UNC paths and drive letters mapped to network shares.
    if !path.is_absolute() {
        return false;
    }
    let Ok(path) = path.canonicalize() else {
        return false;
    };
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let letter = match prefix.kind() {
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => letter,
        _ => return false,
    };
    let root = [u16::from(letter), u16::from(b':'), u16::from(b'\\'), 0];
    // GetDriveTypeW: removable, fixed, or RAM drive. Reject remote drives, no
    // media and unknown volumes. No one needs a read off the device here.
    const LOCAL_TYPES: [u32; 3] = [2, 3, 6];
    LOCAL_TYPES.contains(&unsafe { GetDriveTypeW(root.as_ptr()) })
}

pub(super) struct Limits(OwnedHandle);

impl Limits {
    pub(super) fn new() -> io::Result<Self> {
        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        let handle = unsafe { OwnedHandle::from_raw_handle(job) };
        let mut cap = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        // Windows virtual environments use a small Python redirector plus
        // the actual interpreter. Bound their combined memory and lifetime.
        cap.BasicLimitInformation.ActiveProcessLimit = 2;
        cap.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_ACTIVE_PROCESS
            | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            | JOB_OBJECT_LIMIT_JOB_MEMORY;
        cap.JobMemoryLimit = 1024 * 1024 * 1024;
        let ok = unsafe {
            SetInformationJobObject(
                handle.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                std::ptr::addr_of!(cap).cast(),
                std::mem::size_of_val(&cap) as u32,
            )
        };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(handle))
        }
    }

    pub(super) fn track(&self, child: &Child) -> bool {
        (unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), child.as_raw_handle()) }) != 0
    }
}
