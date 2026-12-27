//! Helper processes must not outlive the agent. `kill_on_drop` sees to that when the agent ends normally; this is for when it
//! is killed or crashes and runs no code of its own.
//!
//! Windows: the helpers are in a Job Object that the system empties when its last handle, the agent's, is gone. Elsewhere
//! the Python helpers hold the read end of a pipe and end when it closes (`TETHERED`), and ffmpeg ends by itself because
//! its input or output closes.
//! Only for iPhone helpers: the adb server is meant to stay.

/// What `python -c` runs in place of `python -m pymobiledevice3`: the same module, and a thread that ends the process when
/// standard input closes. `os.read` and not `sys.stdin`: Python aborts at exit when a thread waits inside a buffered reader.
#[cfg(not(windows))]
pub const TETHERED: &str = "\
import os, runpy, sys, threading

def tether():
    while os.read(0, 64):
        pass
    os._exit(0)

threading.Thread(target=tether, daemon=True).start()
sys.argv = ['pymobiledevice3', *sys.argv[1:]]
runpy.run_module('pymobiledevice3', run_name='__main__', alter_sys=True)
";

/// Put a freshly started helper in the agent's Job Object. Not fatal when Windows refuses: the helper then only ends with a
/// normal exit, as before.
#[cfg(windows)]
pub fn to_agent(child: &tokio::process::Child) {
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    /// The job's handle as a number (0: Windows would not make one). Never closed: that is what ends the helpers.
    static JOB: OnceLock<usize> = OnceLock::new();
    let job = *JOB.get_or_init(|| {
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: no name and default security are allowed, and `limits` is the struct this information class takes.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            let size = std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
            if job.is_null() || SetInformationJobObject(job, JobObjectExtendedLimitInformation, std::ptr::from_ref(&limits).cast(), size) == 0 {
                return 0;
            }
            job as usize
        }
    });
    let Some(process) = child.raw_handle() else { return };
    // SAFETY: `process` is valid while `child` is borrowed, and the job's handle is never closed.
    if job == 0 || unsafe { AssignProcessToJobObject(job as HANDLE, process as HANDLE) } == 0 {
        tracing::warn!("an iPhone helper could not be tied to ADBoard: it keeps running if ADBoard is killed");
    }
}

#[cfg(not(windows))]
pub fn to_agent(_child: &tokio::process::Child) {}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;
    use std::process::Stdio;
    use std::time::Duration;

    /// A stand-in for the pymobiledevice3 package: `wait` stays, anything else prints its arguments and exits with 3.
    fn package() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("adboard-tie-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("pymobiledevice3")).unwrap();
        std::fs::write(dir.join("pymobiledevice3/__init__.py"), "").unwrap();
        let main = "import sys, time\nprint(*sys.argv[1:], flush=True)\nwhile sys.argv[1] == 'wait': time.sleep(1)\nsys.exit(3)\n";
        std::fs::write(dir.join("pymobiledevice3/__main__.py"), main).unwrap();
        dir
    }

    fn helper(python: &str, args: &[&str]) -> tokio::process::Command {
        let mut cmd = tokio::process::Command::new(python);
        cmd.args(["-c", TETHERED]).args(args).env("PYTHONPATH", package());
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).kill_on_drop(true);
        cmd
    }

    #[tokio::test]
    async fn a_helper_runs_as_usual_and_ends_when_the_agent_is_gone() {
        let Some(python) = crate::ios::tools::find_python() else { return };
        // It gets its arguments, and its own exit code comes back.
        let mut short = helper(&python, &["mounter", "auto-mount"]).spawn().unwrap();
        let _held = short.stdin.take();
        let out = tokio::time::timeout(Duration::from_secs(20), short.wait_with_output()).await.expect("ends by itself").unwrap();
        assert_eq!((out.status.code(), String::from_utf8_lossy(&out.stdout).trim()), (Some(3), "mounter auto-mount"));

        // One that stays goes when the other end of its input closes, which is what the system does with a dead agent's pipes.
        let mut long = helper(&python, &["wait"]).spawn().unwrap();
        let input = long.stdin.take();
        assert!(tokio::time::timeout(Duration::from_millis(700), long.wait()).await.is_err(), "it stays while the agent is there");
        drop(input);
        tokio::time::timeout(Duration::from_secs(5), long.wait()).await.expect("it ends").unwrap();
    }
}
