//! Child processes that can be stopped together with everything they started.
//! yt-dlp runs ffmpeg, so killing only yt-dlp would leave ffmpeg writing.

use std::{
    io,
    process::{Child, Command, Stdio},
};

/// On Windows the processes end when the last copy of this is dropped.
#[derive(Clone)]
pub struct Killer {
    #[cfg(unix)]
    group: i32,
    #[cfg(windows)]
    job: std::sync::Arc<std::sync::Mutex<Option<win32job::Job>>>,
}

/// Keeps Windows from opening a console window.
pub fn quiet(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = cmd;
}

/// An AppImage points programs at its own libraries, which other programs must
/// not pick up.
pub fn clean(cmd: &mut Command) {
    if cfg!(target_os = "linux") && std::env::var_os("APPDIR").is_some() {
        for name in [
            "LD_LIBRARY_PATH",
            "PYTHONHOME",
            "PYTHONPATH",
            "PERLLIB",
            "QT_PLUGIN_PATH",
        ] {
            cmd.env_remove(name);
        }
    }
}

/// Starts `cmd` with piped output and no console window.
pub fn spawn(cmd: &mut Command) -> io::Result<(Child, Killer)> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let child = cmd.process_group(0).spawn()?;
        let group = child.id() as i32;
        Ok((child, Killer { group }))
    }

    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        quiet(cmd);
        // Closing the job ends its processes, so they also go if we crash.
        let mut limits = win32job::ExtendedLimitInfo::new();
        limits.limit_kill_on_job_close();
        let job = win32job::Job::create_with_limit_info(&limits).map_err(io::Error::other)?;
        let child = cmd.spawn()?;
        job.assign_process(child.as_raw_handle() as _)
            .map_err(io::Error::other)?;
        let job = std::sync::Arc::new(std::sync::Mutex::new(Some(job)));
        Ok((child, Killer { job }))
    }
}

impl Killer {
    /// Only call this before the child has been waited for.
    pub fn kill(&self) {
        #[cfg(unix)]
        unsafe {
            libc::killpg(self.group, libc::SIGKILL);
        }
        #[cfg(windows)]
        drop(self.job.lock().unwrap().take());
    }
}
