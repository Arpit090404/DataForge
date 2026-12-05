use std::{
    io,
    process::{Child, Command},
};

pub(crate) struct Process {
    pub(crate) child: Child,
    #[cfg(windows)]
    job: Option<std::os::windows::io::OwnedHandle>,
}

impl Process {
    pub(crate) fn spawn(command: &mut Command) -> io::Result<Self> {
        #[cfg(windows)]
        return windows::spawn(command);

        #[cfg(not(windows))]
        {
            let _ = command;
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Codex process-tree containment is implemented on Windows only",
            ))
        }
    }

    pub(crate) fn terminate(&mut self) {
        #[cfg(windows)]
        if let Some(job) = self.job.take() {
            // Closing the unshared job handle terminates every member, even if the root exited.
            drop(job);
            let _ = self.child.wait();
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.terminate();
    }
}

#[cfg(windows)]
mod windows {
    use super::{io, Command, Process};
    use std::{
        mem::{size_of, zeroed},
        os::windows::{
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
            process::CommandExt,
        },
        ptr::null,
    };
    use windows_sys::Win32::{
        Foundation::{ERROR_NO_MORE_FILES, HANDLE, INVALID_HANDLE_VALUE},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD,
                THREADENTRY32,
            },
            JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
                SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            },
            Threading::{
                OpenThread, ResumeThread, CREATE_NO_WINDOW, CREATE_SUSPENDED, THREAD_SUSPEND_RESUME,
            },
        },
    };

    fn owned_handle(handle: HANDLE) -> io::Result<OwnedHandle> {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // The Windows APIs return new handles that this process owns.
        Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
    }

    fn job() -> io::Result<OwnedHandle> {
        // The unnamed, non-inheritable job handle stays in DataForge.
        let job = owned_handle(unsafe { CreateJobObjectW(null(), null()) })?;
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if unsafe {
            SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }

    fn resume_suspended_child(pid: u32) -> io::Result<()> {
        // std::process owns the process handle but closes the startup thread handle.
        // A CREATE_SUSPENDED child has only its initial thread before it starts.
        let snapshot = owned_handle(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) })?;
        let mut thread: THREADENTRY32 = unsafe { zeroed() };
        thread.dwSize = size_of::<THREADENTRY32>() as u32;
        let mut found = unsafe { Thread32First(snapshot.as_raw_handle(), &mut thread) };
        while found != 0 {
            if thread.dwSize as usize >= size_of::<THREADENTRY32>()
                && thread.th32OwnerProcessID == pid
            {
                let handle = owned_handle(unsafe {
                    OpenThread(THREAD_SUSPEND_RESUME, 0, thread.th32ThreadID)
                })?;
                return match unsafe { ResumeThread(handle.as_raw_handle()) } {
                    1 => Ok(()),
                    u32::MAX => Err(io::Error::last_os_error()),
                    _ => Err(io::Error::other("Unexpected Codex startup suspend count")),
                };
            }
            thread.dwSize = size_of::<THREADENTRY32>() as u32;
            found = unsafe { Thread32Next(snapshot.as_raw_handle(), &mut thread) };
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
            return Err(io::Error::other("Codex startup thread was not found"));
        }
        Err(error)
    }

    pub(super) fn spawn(command: &mut Command) -> io::Result<Process> {
        let job = job()?;
        let mut child = command
            .creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW)
            .spawn()?;
        if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0 {
            let error = io::Error::last_os_error();
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        let process = Process {
            child,
            job: Some(job),
        };
        // Until assignment succeeds the child must never be able to start descendants.
        resume_suspended_child(process.child.id())?;
        Ok(process)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{
            io::{BufRead, BufReader, Write},
            process::Stdio,
            sync::mpsc,
            thread,
            time::Duration,
        };
        use windows_sys::Win32::{
            Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
            System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
        };

        const ROLE: &str = "DATAFORGE_TEST_PROCESS_ROLE";

        fn worker(role: &str) -> Command {
            let mut command = Command::new(std::env::current_exe().unwrap());
            let (_, module) = module_path!().split_once("::").unwrap();
            command
                .arg("--exact")
                .arg(format!("{module}::process_tree_worker"))
                .arg("--nocapture")
                .env(ROLE, role)
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::null())
                .stderr(Stdio::null());
            command
        }

        #[test]
        fn process_tree_worker() {
            match std::env::var(ROLE).as_deref() {
                Ok("root") | Ok("exiting_root") => {
                    let grandchild = worker("grandchild").stdout(Stdio::null()).spawn().unwrap();
                    println!("dataforge-grandchild={}", grandchild.id());
                    std::io::stdout().flush().unwrap();
                    if std::env::var(ROLE).as_deref() == Ok("root") {
                        thread::sleep(Duration::from_secs(60));
                    }
                }
                Ok("grandchild") => thread::sleep(Duration::from_secs(60)),
                _ => {}
            }
        }

        #[test]
        fn terminates_grandchild_even_after_root_has_exited() {
            for role in ["root", "exiting_root"] {
                let mut process = Process::spawn(worker(role).stdout(Stdio::piped())).unwrap();
                let stdout = process.child.stdout.take().unwrap();
                let (send, receive) = mpsc::channel();
                let reader = thread::spawn(move || {
                    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                        if let Some((_, id)) = line.split_once("dataforge-grandchild=") {
                            send.send(id.parse::<u32>().unwrap()).unwrap();
                        }
                    }
                });
                let pid = receive.recv_timeout(Duration::from_secs(10)).unwrap();
                let grandchild =
                    owned_handle(unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) }).unwrap();
                assert_eq!(
                    unsafe { WaitForSingleObject(grandchild.as_raw_handle(), 0) },
                    WAIT_TIMEOUT
                );
                if role == "exiting_root" {
                    assert!(process.child.wait().unwrap().success());
                }
                process.terminate();
                process.terminate();
                reader.join().unwrap();
                assert!(process.child.try_wait().unwrap().is_some());
                assert_eq!(
                    unsafe { WaitForSingleObject(grandchild.as_raw_handle(), 10_000) },
                    WAIT_OBJECT_0
                );
            }
        }
    }
}
