//! Running programs: the system tools, through sudo where we are not root, and
//! commands whose output a log screen shows as it comes.

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

/// Run a command and return stdout, or None if it could not be run or failed.
///
/// Every failure means the same thing to a detail screen: the field is unknown and
/// shows as `--`. There is nothing useful to distinguish a missing binary from a
/// refused D-Bus call here.
///
/// Shared with the modules that ask the system the same way: the radios and the boot
/// menu's store discovery. It lived in three files before, identically.
pub(crate) fn output(args: &[&str]) -> Option<String> {
    let out = Command::new(args[0]).args(&args[1..]).stderr(Stdio::null()).output().ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

/// The PATH to run a tool with: root's, as this system declares it.
///
/// A tool resolves programs of its own -- boot-profile calls kexec, the size walk
/// calls btrfs -- and those live in the sbin directories, which the unit's PATH
/// leaves out. A child inherits ours, so a boot started from flipctl died with
/// "kexec not installed (kexec-tools)" on a machine carrying /usr/sbin/kexec.
///
/// Read rather than written down: `ENV_SUPATH` in /etc/login.defs is where a system
/// states what root's PATH is, so it stays right when the system changes and a list
/// of directories here would not. None where nothing states one, which is the boot
/// menu image: the launcher sets the PATH there and inheriting it is correct.
///
/// Read once. A system does not move its programs mid-session, and this is asked
/// again for every tool that runs.
fn tool_path() -> Option<&'static str> {
    static PATH: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    PATH.get_or_init(|| env_supath(&std::fs::read_to_string("/etc/login.defs").ok()?)).as_deref()
}

/// `ENV_SUPATH` out of an /etc/login.defs, which states it as `ENV_SUPATH PATH=...`.
fn env_supath(defs: &str) -> Option<String> {
    defs.lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.strip_prefix("ENV_SUPATH"))
        .filter_map(|value| value.trim().strip_prefix("PATH="))
        .map(str::to_string)
        .next()
}

/// One of the profile tools, ready to run.
///
/// Through sudo, unless we are already root. That is not an optimisation: the boot
/// menu image is an initramfs whose only user is root and which carries no sudo at
/// all, so going through it there fails every call with ENOENT. The failure is
/// silent by design here -- a tool that cannot answer means "unknown" -- so the
/// symptom was an empty profile list on a machine full of profiles.
pub(crate) fn tool(args: &[&str]) -> Command {
    // By absolute path where we can find one, so it does not matter what PATH the
    // program was started with.
    let program = which(args[0]).unwrap_or_else(|| args[0].into());
    let mut cmd = if unsafe { libc::geteuid() } == 0 {
        let mut cmd = Command::new(program);
        cmd.args(&args[1..]);
        cmd
    } else {
        let mut cmd = Command::new("sudo");
        cmd.arg(program);
        cmd.args(&args[1..]);
        cmd
    };
    // Without a login.defs, as in recovery, the tools still call each other by name
    // and live in the admin directories the unit's PATH leaves out.
    match tool_path() {
        Some(path) => cmd.env("PATH", path),
        None => cmd.env("PATH", admin_path()),
    };
    cmd
}

/// The inherited PATH with the admin directories `which` also looks in.
fn admin_path() -> std::ffi::OsString {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::join_paths(std::env::split_paths(&path).chain(ADMIN.map(std::path::PathBuf::from)))
        .unwrap_or(path)
}

pub(crate) fn sudo(args: &[&str]) -> Option<String> {
    let out = tool(args).stderr(Stdio::null()).output().ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

/// Where a tool of ours is, or None.
///
/// PATH plus the administration directories, and the answer is a path rather than a
/// yes: whatever finds a tool has to be what runs it, or the two disagree. They did.
/// `available()` looked in the sbin directories while the invocation was a bare name
/// resolved through the child's PATH, which on Debian includes /usr/local/sbin and
/// under BusyBox init does not -- so the boot menu image found the tools, ran none of
/// them, and drew an empty list with nothing to say about it.
pub(crate) fn which(name: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let admin = ADMIN.map(std::path::PathBuf::from);
    std::env::split_paths(&path).chain(admin).map(|dir| dir.join(name)).find(|p| p.is_file())
}

/// Where the profile tools are installed, whatever PATH flipctl was started with.
const ADMIN: [&str; 3] = ["/usr/local/sbin", "/usr/sbin", "/sbin"];

/// Read one of a child's pipes on a thread, a line at a time, onto a shared channel.
///
/// Generic because stdout and stderr are different types and this is the same job
/// twice.
fn pump<R: std::io::Read + Send + 'static>(
    pipe: Option<R>,
    is_err: bool,
    tx: &std::sync::mpsc::Sender<(bool, String)>,
) {
    let Some(pipe) = pipe else { return };
    let tx = tx.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(pipe).lines().map_while(Result::ok) {
            if tx.send((is_err, line)).is_err() {
                return;
            }
        }
    });
}

/// Run a command, passing each output line to `log`, and fail on a non-zero exit.
pub(crate) fn run_logged(cmd: &mut Command, log: &mut impl FnMut(String)) -> Result<(), String> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        // Name the program. Without it a missing curl or an unavailable sudo reads
        // as "cannot start: No such file or directory (os error 2)" on a log screen
        // with no other context, which says nothing about what to install.
        .map_err(|e| format!("cannot start {}: {e}", cmd.get_program().to_string_lossy()))?;

    // Both pipes, on threads of their own, onto one channel. stderr is where the
    // interesting output is: apt reports its problems there, so collecting it to
    // print at the end left the screen still for the length of an install. A reader
    // per pipe also means neither can fill and block the other.
    let (tx, lines) = std::sync::mpsc::channel::<(bool, String)>();
    pump(child.stdout.take(), false, &tx);
    pump(child.stderr.take(), true, &tx);
    // The loop below ends when every sender is gone, so this one cannot be held.
    drop(tx);

    // The last of stderr, for the message a failure ends with.
    const TAIL: usize = 20;
    let mut tail: Vec<String> = Vec::new();
    for (is_err, line) in lines {
        if line.trim().is_empty() {
            continue;
        }
        if is_err {
            if tail.len() == TAIL {
                tail.remove(0);
            }
            tail.push(line.clone());
        }
        log(line);
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(tail
            .iter()
            .rev()
            .find(|l| !l.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| format!("exited with {status}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both samples are real files: Debian trixie on the device, and the Arch host.
    /// The separator is a tab in both, and the value carries the PATH= prefix.
    #[test]
    fn reads_root_path_as_a_system_states_it() {
        let debian =
            "ENV_SUPATH\tPATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin\n\
                      ENV_PATH\tPATH=/usr/local/bin:/usr/bin:/bin\n";
        assert_eq!(
            env_supath(debian).as_deref(),
            Some("/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin")
        );

        let arch = "# comments and blank lines\n\nENV_SUPATH\tPATH=/usr/local/sbin:/usr/local/bin:/usr/bin\n";
        assert_eq!(env_supath(arch).as_deref(), Some("/usr/local/sbin:/usr/local/bin:/usr/bin"));

        // A commented-out declaration states nothing, and neither does ENV_PATH: the
        // user's own PATH is not the one a tool of ours runs with.
        assert_eq!(env_supath("#ENV_SUPATH\tPATH=/nope\n"), None);
        assert_eq!(env_supath("ENV_PATH\tPATH=/usr/bin\n"), None);
    }

    /// A program that is not there says which one, since the log screen is all
    /// the context there is.
    #[test]
    fn a_missing_program_is_named() {
        let mut log = |_: String| {};
        let err = run_logged(&mut Command::new("definitely-not-a-program"), &mut log)
            .expect_err("it cannot start");
        assert!(err.starts_with("cannot start definitely-not-a-program:"), "{err}");
    }
}
