use std::io::{self, Read};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// Captured child processes must never create a console in the background helper.
/// This flag is scoped to each child, so the interactive CLI remains a console app.
pub(crate) fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut command = command;
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        command
    }
    #[cfg(not(windows))]
    command
}

/// Runs a command that may wait for a network or a prompt, and stops it at the limit.
///
/// The child stays in our process group: an interactive Git may still ask for a passphrase on
/// the terminal, which the system refuses to a background group.
pub(crate) fn output_within(mut command: Command, limit: Duration) -> io::Result<Output> {
    let deadline = Instant::now() + limit;
    #[cfg(windows)]
    let job = Job::new()?;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    #[cfg(windows)]
    if let Err(error) = job.add(&mut child) {
        stop(&mut child)?;
        return Err(error);
    }
    let output = collect(&mut child, deadline, limit);
    if output.is_err() {
        #[cfg(windows)]
        job.terminate()?;
        stop(&mut child)?;
    }
    output
}

fn collect(child: &mut Child, deadline: Instant, limit: Duration) -> io::Result<Output> {
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let status = wait_until(child, deadline)?.ok_or_else(|| timed_out(limit))?;
    // A descendant can keep the pipes open after the command itself has exited.
    let read = |pipe: Receiver<io::Result<Vec<u8>>>| {
        pipe.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| timed_out(limit))?
    };
    Ok(Output {
        status,
        stdout: read(stdout)?,
        stderr: read(stderr)?,
    })
}

/// `git.exe` on Windows is usually a launcher that starts the real Git, and stopping a process there
/// leaves its children running. The job holds them all. Closing it after a success stops nothing, so a
/// background process Git leaves behind on purpose keeps running.
#[cfg(windows)]
struct Job(std::os::windows::io::OwnedHandle);

#[cfg(windows)]
impl Job {
    fn new() -> io::Result<Self> {
        use std::os::windows::io::{FromRawHandle, OwnedHandle};
        use windows_sys::Win32::System::JobObjects::CreateJobObjectW;
        // SAFETY: a null name and null attributes ask for an unnamed job with default security.
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the handle was just created and has no other owner.
        Ok(Self(unsafe { OwnedHandle::from_raw_handle(handle) }))
    }

    fn add(&self, child: &mut Child) -> io::Result<()> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
        // SAFETY: both handles are open for the duration of the call.
        let assigned =
            unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), child.as_raw_handle()) };
        // A command that has already finished cannot join a job, and needs no stopping.
        if assigned == 0 {
            let error = io::Error::last_os_error();
            if child.try_wait()?.is_none() {
                return Err(error);
            }
        }
        Ok(())
    }

    fn terminate(&self) -> io::Result<()> {
        use std::os::windows::io::AsRawHandle;
        // SAFETY: the job owns its handle, which stays open for the duration of the call.
        let terminated = unsafe {
            windows_sys::Win32::System::JobObjects::TerminateJobObject(self.0.as_raw_handle(), 1)
        };
        if terminated == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

fn timed_out(limit: Duration) -> io::Error {
    io::Error::new(
        io::ErrorKind::TimedOut,
        format!("no result within {} seconds", limit.as_secs()),
    )
}

fn drain(pipe: Option<impl Read + Send + 'static>) -> Receiver<io::Result<Vec<u8>>> {
    let (sender, receiver) = channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = pipe.map_or(Ok(0), |mut pipe| pipe.read_to_end(&mut bytes));
        // The receiver is gone only after a timeout, which has already been reported.
        let _ = sender.send(result.map(|_| bytes));
    });
    receiver
}

fn wait_until(
    child: &mut Child,
    deadline: Instant,
) -> io::Result<Option<std::process::ExitStatus>> {
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn stop(child: &mut Child) -> io::Result<()> {
    if child.try_wait()?.is_some() {
        return Ok(());
    }
    // Git removes its lock files on SIGTERM. A lock left behind would block every later sync.
    #[cfg(unix)]
    {
        // SAFETY: the child has not been reaped, so its process ID cannot have been reused.
        unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
        if wait_until(child, Instant::now() + Duration::from_secs(5))?.is_some() {
            return Ok(());
        }
    }
    child.kill()?;
    child.wait()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_within_its_limit_keeps_its_output_and_status() {
        let mut git = command("git");
        git.arg("--version");
        let output = output_within(git, Duration::from_secs(60)).unwrap();
        assert!(output.status.success());
        assert!(output.stdout.starts_with(b"git version"));

        let mut git = command("git");
        git.arg("no-such-command");
        let output = output_within(git, Duration::from_secs(60)).unwrap();
        assert!(!output.status.success());
        assert!(!output.stderr.is_empty());
    }

    #[test]
    fn a_command_past_its_limit_is_stopped() {
        let mut slow = command(if cfg!(windows) { "ping" } else { "sleep" });
        slow.args(if cfg!(windows) {
            &["-n", "60", "127.0.0.1"][..]
        } else {
            &["60"][..]
        });
        let started = Instant::now();
        let error = output_within(slow, Duration::from_millis(200)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(30));
    }

    /// Like Git for Windows, whose `git.exe` starts the real Git and waits for it.
    #[cfg(windows)]
    #[test]
    fn a_command_past_its_limit_takes_the_process_it_launched_with_it() {
        assert_the_launched_process_is_stopped("cmd /C later.cmd");
    }

    #[cfg(windows)]
    #[test]
    fn a_process_that_outlives_its_launcher_is_stopped_at_the_limit() {
        assert_the_launched_process_is_stopped("start /b cmd /C later.cmd");
    }

    #[cfg(windows)]
    fn assert_the_launched_process_is_stopped(launch: &str) {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(
            directory.path().join("later.cmd"),
            "echo started > started\r\nping -n 6 127.0.0.1 > nul\r\necho late > late\r\n",
        )
        .unwrap();
        let mut launcher = command("cmd");
        launcher
            .current_dir(directory.path())
            .args(["/C", &format!("{launch} & exit 0")]);
        let error = output_within(launcher, Duration::from_secs(2)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(directory.path().join("started").exists());
        std::thread::sleep(Duration::from_secs(8));
        assert!(!directory.path().join("late").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_descendant_holding_the_output_open_cannot_outlast_the_limit() {
        let mut shell = command("sh");
        shell.args(["-c", "sleep 60 & exit 0"]);
        let started = Instant::now();
        let error = output_within(shell, Duration::from_secs(1)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(30));
    }
}
