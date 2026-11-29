//! Process control that differs between Unix and Windows: isolating a child from the
//! caller's terminal/console and stopping a child together with everything it spawned.
//!
//! Only a cancel ends a process tree, on both platforms. On Windows that is
//! `TerminateJobObject` on the child's Job Object (there is no SIGTERM, so a cancel is always
//! immediate and git gets no chance to remove its `.lock` files); the job has no
//! kill-on-close limit, so a git that exits on its own never takes down what it started.

use std::process::Command;

/// How hard to stop a process group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// Ask politely first (SIGTERM). Windows has no equivalent and terminates at once.
    Graceful,
    /// Kill without warning (SIGKILL / `TerminateJobObject`).
    Force,
}

/// Exit code a Windows job termination gives its processes: `STATUS_CONTROL_C_EXIT`.
///
/// It must not be a code git can exit with. `GitRunner` treats a code listed in
/// `RunOptions::ok_codes` (e.g. `1`) as success and checks that before "cancelled", so
/// terminating with `1` would make a cancelled run look like a successful one. As an `i32`
/// this is negative, outside git's 0..=255. Unix needs nothing like it: a signal kill has no
/// exit code.
pub const TERMINATE_EXIT_CODE: u32 = 0xC000_013A;

/// Prepare `cmd` so the child runs detached from our terminal or console and can be
/// stopped as a group: a new session and process group on Unix, a new process group
/// without a console window on Windows.
pub fn isolate(cmd: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // New session and process group: no controlling terminal (nothing can prompt on
        // /dev/tty), and killpg reaches hooks and ssh children. pid == pgid.
        // SAFETY: setsid is async-signal-safe and allowed between fork and exec.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    Err(std::io::Error::last_os_error())
                } else {
                    Ok(())
                }
            });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW};
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }
}

/// Prepare `cmd` so it outlives us and is not tied to our terminal or console
/// (a process group of its own on Unix; no console, own process group on Windows).
pub fn detach(cmd: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS};
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
}

/// A child and everything it spawned, stoppable as one. Cheap to clone.
#[derive(Clone, Debug)]
pub struct ProcessGroup {
    #[cfg(unix)]
    pgid: i32,
    #[cfg(windows)]
    job: std::sync::Arc<windows_job::Job>,
}

impl ProcessGroup {
    /// Take hold of a freshly spawned child that went through [`isolate`].
    ///
    /// Unix: the child is its own group leader, so its pid is the pgid. Windows: the child
    /// is put into a new Job Object. Only [`ProcessGroup::stop`] terminates its members;
    /// closing the last handle does not, so a git that exits normally leaves what it started
    /// (the browser Git Credential Manager opened, fsmonitor, credential and ssh daemons)
    /// running, as on Unix. The assignment happens right after spawn; a grandchild started
    /// in that tiny window would escape the job, which is accepted.
    pub fn adopt(child: &std::process::Child) -> std::io::Result<ProcessGroup> {
        #[cfg(unix)]
        {
            Ok(ProcessGroup { pgid: child.id() as i32 })
        }
        #[cfg(windows)]
        {
            Ok(ProcessGroup { job: std::sync::Arc::new(windows_job::Job::assign(child)?) })
        }
    }

    /// Signal the whole group. Safe to call repeatedly and after the group is gone.
    pub fn stop(&self, how: Stop) {
        #[cfg(unix)]
        {
            let sig = match how {
                Stop::Graceful => libc::SIGTERM,
                Stop::Force => libc::SIGKILL,
            };
            // SAFETY: plain signal syscall on the group we created with setsid. An error
            // (the group is gone) is deliberately ignored.
            unsafe {
                libc::killpg(self.pgid, sig);
            }
        }
        #[cfg(windows)]
        {
            // No SIGTERM on Windows: both kinds terminate the whole job at once.
            let _ = how;
            self.job.terminate();
        }
    }
}

#[cfg(windows)]
mod windows_job {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, TerminateJobObject,
    };

    /// An owned Job Object handle.
    #[derive(Debug)]
    pub struct Job(HANDLE);

    // SAFETY: a Job Object handle may be used and closed from any thread.
    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}

    impl Job {
        pub fn assign(child: &std::process::Child) -> std::io::Result<Job> {
            // SAFETY: plain Win32 calls; the handle is owned by `Job` from creation on, so
            // every early return closes it.
            unsafe {
                let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if handle.is_null() {
                    return Err(std::io::Error::last_os_error());
                }
                let job = Job(handle);
                if AssignProcessToJobObject(handle, child.as_raw_handle() as HANDLE) == 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(job)
            }
        }

        pub fn terminate(&self) {
            // SAFETY: the handle is valid for the life of `self`. An error (the job has no
            // processes left) is deliberately ignored.
            unsafe {
                TerminateJobObject(self.0, super::TERMINATE_EXIT_CODE);
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: closes the handle `Job` owns, exactly once. The job has no
            // kill-on-close limit, so members still running carry on; only `terminate` ends them.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    /// `child.wait()` that gives up after `limit`; true when it returned in time.
    fn exits_within(child: &mut std::process::Child, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        loop {
            if child.try_wait().unwrap().is_some() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn terminate_exit_code_is_not_a_plausible_git_exit_code() {
        // Git exits with 0..=255. Callers list some of those in `RunOptions::ok_codes` (all
        // of them just `1` today), and the runner checks "ok" before "cancelled", so a
        // terminated child must never look like one of them.
        let code = TERMINATE_EXIT_CODE as i32; // what `ExitStatus::code()` reports on Windows
        assert!(!(0..=255).contains(&code), "{code}");
    }

    #[cfg(unix)]
    #[test]
    fn stop_force_kills_the_whole_tree() {
        let tmp = tempfile::tempdir().unwrap();
        let pidfile = tmp.path().join("pid");
        let mut cmd = Command::new("sh");
        cmd.arg("-c")
            .arg(format!("sleep 30 &\necho $! > '{}'\nwait", pidfile.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        isolate(&mut cmd);
        let mut child = cmd.spawn().unwrap();
        let group = ProcessGroup::adopt(&child).unwrap();

        // The grandchild's pid is written only once it exists.
        let deadline = Instant::now() + Duration::from_secs(5);
        let pid: i32 = loop {
            if let Some(p) =
                std::fs::read_to_string(&pidfile).ok().and_then(|s| s.trim().parse().ok())
            {
                break p;
            }
            assert!(Instant::now() < deadline, "script never wrote its pid file");
            std::thread::sleep(Duration::from_millis(20));
        };

        group.stop(Stop::Force);
        assert!(exits_within(&mut child, Duration::from_secs(2)), "leader survived");
        let deadline = Instant::now() + Duration::from_secs(2);
        while unsafe { libc::kill(pid, 0) } == 0 {
            assert!(Instant::now() < deadline, "grandchild sleep {pid} survived");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[cfg(windows)]
    #[test]
    fn dropping_the_group_leaves_the_child_running() {
        // A normal git exit drops the group while what git started (a browser opened by Git
        // Credential Manager, fsmonitor, ssh) must keep running; only `stop` ends them.
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", "ping -n 30 127.0.0.1 >NUL"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        isolate(&mut cmd);
        let mut child = cmd.spawn().unwrap();
        let group = ProcessGroup::adopt(&child).unwrap();
        drop(group);
        std::thread::sleep(Duration::from_millis(500));
        let still_running = child.try_wait().unwrap().is_none();
        let _ = child.kill();
        let _ = child.wait();
        assert!(still_running, "closing the job handle killed the child");
    }

    #[cfg(windows)]
    #[test]
    fn stop_terminates_the_whole_tree() {
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", "ping -n 30 127.0.0.1 >NUL"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        isolate(&mut cmd);
        let mut child = cmd.spawn().unwrap();
        let group = ProcessGroup::adopt(&child).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        group.stop(Stop::Force);
        assert!(exits_within(&mut child, Duration::from_secs(2)), "process tree survived");
    }

    #[test]
    fn stop_twice_is_harmless() {
        #[cfg(unix)]
        let mut cmd = Command::new("true");
        #[cfg(windows)]
        let mut cmd = {
            let mut c = Command::new("cmd");
            c.args(["/C", "exit 0"]);
            c
        };
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        isolate(&mut cmd);
        let mut child = cmd.spawn().unwrap();
        let group = ProcessGroup::adopt(&child).unwrap();
        child.wait().unwrap();
        group.stop(Stop::Graceful);
        group.stop(Stop::Force);
    }
}
