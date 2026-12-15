//! Web file storage. Operations are relative to directory descriptors: a renamed
//! directory or a symlink swapped during a request cannot escape the chosen root.
//! No sudo, no shell, no implicit overwrite. Recursive deletion requires confirmation.
//!
//! Uploads and copies are staged beside their destination and synced before
//! publication. RENAME_NOREPLACE is the default; an upload may atomically replace
//! an explicitly confirmed version of a regular file. Staging entries carry a lock:
//! after a crash they remain visible and removable, while a live transfer cannot
//! be deleted, including by recursively deleting its parent. We do not sweep
//! arbitrary user directories or newly connected drives on server startup.
//!
//! Recursive copy preflights its limits before writing; deletion preflights both
//! limits and mount boundaries before removing anything. The optional NDJSON
//! stream reports these phases without a background job registry.
use serde_json::{json, Value};
use std::ffi::CString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant, UNIX_EPOCH};

const MAX_FILE: u64 = 8 * 1024 * 1024 * 1024;
const MAX_ENTRIES: usize = 10_000;
static NEXT: AtomicU64 = AtomicU64::new(0);
static TRANSFERS: AtomicUsize = AtomicUsize::new(0);

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}
fn denied(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, message)
}
fn cstr(s: &str) -> io::Result<CString> {
    CString::new(s).map_err(|_| invalid("Invalid file name"))
}
const TRANSFER_PREFIX: &str = ".flipctl-transfer-";

fn entry_name(s: &str) -> io::Result<&str> {
    if s.is_empty()
        || s == "."
        || s == ".."
        || s.contains(['/', '\\', '\0'])
        || s.chars().any(char::is_control)
    {
        return Err(invalid("Enter a file name without slashes or control characters"));
    }
    Ok(s)
}
fn name(s: &str) -> io::Result<&str> {
    entry_name(s)?;
    if s.starts_with(TRANSFER_PREFIX) {
        return Err(invalid("This name is reserved for incomplete transfers"));
    }
    Ok(s)
}
fn segments(path: &str) -> io::Result<Vec<&str>> {
    if path.is_empty() {
        return Ok(vec![]);
    }
    path.split('/').map(name).collect()
}
fn open_at(dir: &File, name: &str, flags: i32, mode: libc::mode_t) -> io::Result<File> {
    let s = cstr(name)?;
    // O_NONBLOCK prevents a FIFO or device substituted for a file from hanging.
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            s.as_ptr(),
            flags | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK,
            mode,
        )
    };
    if fd < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { File::from_raw_fd(fd) })
    }
}
fn walk(root: &File, path: &str) -> io::Result<File> {
    let mut fd = root.try_clone()?;
    for component in segments(path)? {
        fd = open_at(&fd, component, libc::O_RDONLY | libc::O_DIRECTORY, 0)?;
    }
    Ok(fd)
}
fn open_root(path: &Path) -> io::Result<File> {
    let mut fd = File::open("/")?;
    for c in path.components() {
        match c {
            Component::RootDir => (),
            Component::Normal(s) => {
                fd = open_at(
                    &fd,
                    s.to_str().ok_or_else(|| invalid("Non-UTF8 root"))?,
                    libc::O_RDONLY | libc::O_DIRECTORY,
                    0,
                )?
            }
            _ => return Err(invalid("Invalid storage root")),
        }
    }
    Ok(fd)
}
fn unescape_mount(s: &str) -> String {
    s.replace("\\040", " ").replace("\\011", "\t").replace("\\012", "\n").replace("\\134", "\\")
}
fn roots() -> Vec<(String, String, PathBuf)> {
    let mut out = vec![];
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        if home.is_absolute() && home != Path::new("/") {
            out.push(("home".into(), "Home".into(), home));
        }
    }
    out.extend(mounted_roots(&fs::read_to_string("/proc/self/mountinfo").unwrap_or_default()));
    out
}

/// A mount below a media directory is not necessarily a removable drive. In
/// particular, the system's btrfs top-level mount exposes all OS subvolumes.
/// Match its source as well as its device number: btrfs subvolumes may report
/// different device numbers for the same filesystem.
fn mounted_roots(mountinfo: &str) -> Vec<(String, String, PathBuf)> {
    let rows: Vec<_> = mountinfo.lines().filter_map(|line| {
        let (before, after) = line.split_once(" - ")?;
        let fields: Vec<_> = before.split_whitespace().collect();
        let fs: Vec<_> = after.split_whitespace().collect();
        (fields.len() >= 6 && fs.len() >= 2).then_some((fields, fs))
    }).collect();
    let system = rows.iter().find(|(fields, _)| fields[4] == "/");
    rows.iter().filter_map(|(fields, fs)| {
        let mount = PathBuf::from(unescape_mount(fields[4]));
        if !["/media", "/run/media", "/mnt"].iter()
            .any(|base| mount.starts_with(base) && mount != Path::new(base))
            || matches!(fs[0], "tmpfs" | "devtmpfs" | "proc" | "sysfs" | "overlay" | "squashfs" | "devpts" | "cgroup" | "cgroup2")
            || system.is_some_and(|(root, root_fs)| fields[2] == root[2] || (fs[0] == root_fs[0] && fs[1] == root_fs[1]))
        {
            return None;
        }
        let label = mount.file_name()?.to_string_lossy().into_owned();
        Some((format!("mount-{}", fields[0]), label, mount))
    }).collect()
}
fn root(id: &str) -> io::Result<File> {
    let (_, _, path) = roots().into_iter().find(|r| r.0 == id).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "Storage disconnected or unavailable. Refresh locations.",
        )
    })?;
    open_root(&path)
}
fn regular(dir: &File, filename: &str) -> io::Result<File> {
    let fd = open_at(dir, name(filename)?, libc::O_RDONLY, 0)?;
    if !fd.metadata()?.is_file() {
        return Err(invalid("Only regular files can be transferred"));
    }
    Ok(fd)
}
/// Upload confirmation names a particular observed version, so a changed file
/// asks for confirmation again instead of being silently replaced. O_PATH never
/// opens a device or follows a link while inspecting the existing destination.
fn upload_destination(dir: &File, filename: &str) -> io::Result<Option<fs::Metadata>> {
    let file = match open_at(dir, name(filename)?, libc::O_PATH, 0) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(delete_conflict("This name belongs to a folder, link or special file. Choose a different file name."));
    }
    Ok(Some(metadata))
}
fn upload_version(metadata: &fs::Metadata) -> String {
    format!("{}:{}:{}:{}:{}:{}:{}", metadata.dev(), metadata.ino(), metadata.len(),
        metadata.mtime(), metadata.mtime_nsec(), metadata.ctime(), metadata.ctime_nsec())
}
fn confirmed_upload_destination(dir: &File, filename: &str, version: &str) -> io::Result<fs::Metadata> {
    let metadata = upload_destination(dir, filename)?
        .ok_or_else(|| delete_conflict("The destination changed. Check it and confirm the upload again."))?;
    if upload_version(&metadata) != version {
        return Err(delete_conflict("The destination changed. Check it and confirm replacement again."));
    }
    Ok(metadata)
}

fn param<'a>(params: &'a [(String, String)], key: &str) -> io::Result<&'a str> {
    params
        .iter()
        .find(|p| p.0 == key)
        .map(|p| p.1.as_str())
        .ok_or_else(|| invalid("Missing request parameter"))
}
fn params(target: &str) -> io::Result<Vec<(String, String)>> {
    target.split_once('?').map_or(Ok(vec![]), |(_, query)| {
        query
            .split('&')
            .map(|pair| {
                let (k, v) = pair.split_once('=').ok_or_else(|| invalid("Invalid query"))?;
                Ok((
                    crate::ipc::percent_decode(k).ok_or_else(|| invalid("Invalid encoding"))?,
                    crate::ipc::percent_decode(v).ok_or_else(|| invalid("Invalid encoding"))?,
                ))
            })
            .collect()
    })
}
fn rename_noreplace(
    from_dir: &File,
    from: &CString,
    to_dir: &File,
    to: &CString,
) -> io::Result<()> {
    if unsafe {
        libc::renameat2(
            from_dir.as_raw_fd(),
            from.as_ptr(),
            to_dir.as_raw_fd(),
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    } == 0
    {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if matches!(error.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS | libc::EOPNOTSUPP)) {
        return Err(io::Error::new(io::ErrorKind::Unsupported, "This filesystem does not support safe no-overwrite rename. Choose another storage location."));
    }
    Err(error)
}
fn unlink(dir: &File, filename: &str, flags: i32) -> io::Result<()> {
    let s = cstr(filename)?;
    if unsafe { libc::unlinkat(dir.as_raw_fd(), s.as_ptr(), flags) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
/// Lock the inode rather than recording PIDs: a restarted process can reuse a
/// PID, and another flipctl process may share the same storage. flock is released
/// by the kernel on exit, so old staging entries need no persisted registry.
fn lock_transfer(file: &File) -> io::Result<()> {
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } < 0 {
        let error = io::Error::last_os_error();
        return Err(if error.kind() == io::ErrorKind::WouldBlock {
            delete_conflict("This transfer is still active. Wait for it to finish before deleting it or its parent folder.")
        } else { error });
    }
    Ok(())
}

/// Serialize creation plus the initial inode lock against inspection/deletion.
/// A separate open description makes this work between both threads and other
/// flipctl processes; closing it releases the short-lived parent lock. Always
/// take the parent before the nonblocking inode lock, never the reverse.
fn lock_transfer_parent(parent: &File, operation: i32) -> io::Result<File> {
    let lock = open_at(parent, ".", libc::O_RDONLY | libc::O_DIRECTORY, 0)?;
    loop {
        if unsafe { libc::flock(lock.as_raw_fd(), operation) } == 0 { return Ok(lock); }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted { return Err(error); }
    }
}

fn transfer_guard(parent: &File, filename: &str) -> io::Result<Option<File>> {
    if !filename.starts_with(TRANSFER_PREFIX) { return Ok(None); }
    let _parent_lock = lock_transfer_parent(parent, libc::LOCK_SH)?;
    let entry = open_at(parent, filename, libc::O_PATH, 0)?;
    let metadata = entry.metadata()?;
    if !metadata.is_file() && !metadata.is_dir() { return Ok(None); }
    // Reopen only an already inspected regular file or directory, never a device
    // or a symlink target. Keep the lock for the entire deletion of this entry.
    let file = File::open(format!("/proc/self/fd/{}", entry.as_raw_fd()))?;
    lock_transfer(&file)?;
    Ok(Some(file))
}

/// FAT/exFAT synthesize permissions from mount options and cannot store Unix
/// modes. Keep transferring there when chmod refuses an unrepresentable mode;
/// on filesystems that do store modes, a permission failure remains an error.
fn set_mode(file: &File, mode: u32) -> io::Result<()> {
    let error = match file.set_permissions(fs::Permissions::from_mode(mode)) {
        Ok(()) => return Ok(()),
        Err(error) => error,
    };
    if matches!(error.raw_os_error(), Some(libc::EPERM | libc::EOPNOTSUPP | libc::EINVAL | libc::ENOSYS)) {
        let mut stat = std::mem::MaybeUninit::<libc::statfs>::uninit();
        if unsafe { libc::fstatfs(file.as_raw_fd(), stat.as_mut_ptr()) } == 0 {
            let fs_type = unsafe { stat.assume_init() }.f_type as u64;
            if matches!(fs_type, 0x4d44 | 0x2011bab0) { return Ok(()); } // FAT, exFAT
        }
    }
    Err(error)
}

/// Browser uploads carry no Unix mode. Respect the server's umask without
/// changing that process-global value while other HTTP threads are running.
fn upload_mode(dir: &File, filename: &str) -> io::Result<u32> {
    let status = fs::read_to_string("/proc/self/status")?;
    let mask = status.lines().find_map(|line| line.strip_prefix("Umask:"))
        .and_then(|value| u32::from_str_radix(value.trim(), 8).ok())
        .ok_or_else(|| denied("Cannot determine permissions for the uploaded file"))?;
    let bundle = Path::new(filename).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("AppImage"));
    let apps = std::env::var_os("HOME").and_then(|home| open_root(&PathBuf::from(home).join("Apps")).ok());
    let executable = bundle && apps.is_some_and(|apps| contains_directory(&apps, dir).unwrap_or(false));
    Ok((if executable { 0o777 } else { 0o666 }) & !mask)
}

struct Temp<'a> {
    dir: &'a File,
    name: String,
    file: File,
    published: bool,
}
impl<'a> Temp<'a> {
    fn new(dir: &'a File) -> io::Result<Self> {
        let _parent_lock = lock_transfer_parent(dir, libc::LOCK_EX)?;
        let filename = format!(
            ".flipctl-transfer-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let file = open_at(dir, &filename, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL, 0o600)?;
        let temp = Self { dir, name: filename, file, published: false };
        lock_transfer(&temp.file)?;
        Ok(temp)
    }
    fn publish(&mut self, dest: &str) -> io::Result<()> {
        self.file.sync_all()?;
        let _publication = lock_transfer_parent(self.dir, libc::LOCK_EX)?;
        let (from, to) = (cstr(&self.name)?, cstr(name(dest)?)?);
        // renameat2 with NOREPLACE works on FAT/exFAT too; hard-link publication does not.
        rename_noreplace(self.dir, &from, self.dir, &to)?;
        self.published = true;
        self.dir.sync_all()
    }
    fn replace(&mut self, dest: &str, version: &str) -> io::Result<()> {
        let metadata = confirmed_upload_destination(self.dir, dest, version)?;
        let mode = metadata.mode() & 0o777;
        // Keep the destination's permissions, including private files. AppImages
        // in Apps also retain the upload policy: add execution only where read
        // access already exists and the process umask permits it.
        let execute = ((mode & 0o444) >> 2) & upload_mode(self.dir, dest)? & 0o111;
        set_mode(&self.file, mode | execute)?;
        // Flush the complete new file before taking the short publication lock.
        // rename replaces the directory entry atomically; it never truncates the
        // old inode or follows a destination symlink to another file.
        self.file.sync_all()?;
        let _publication = lock_transfer_parent(self.dir, libc::LOCK_EX)?;
        confirmed_upload_destination(self.dir, dest, version)?;
        if unsafe { libc::renameat(self.dir.as_raw_fd(), cstr(&self.name)?.as_ptr(),
            self.dir.as_raw_fd(), cstr(dest)?.as_ptr()) } < 0 {
            return Err(io::Error::last_os_error());
        }
        self.published = true;
        self.dir.sync_all()
    }
}
impl Drop for Temp<'_> {
    fn drop(&mut self) {
        if !self.published {
            if let Ok(current) = open_at(self.dir, &self.name, libc::O_PATH, 0) {
                if matches!((identity(&current), identity(&self.file)), (Ok(a), Ok(b)) if a == b) {
                    let _ = unlink(self.dir, &self.name, 0);
                }
            }
        }
    }
}
const MAX_TREE_ENTRIES: u64 = 100_000;
const MAX_TREE_DEPTH: usize = 64;

fn identity(file: &File) -> io::Result<(u64, u64)> {
    let meta = file.metadata()?;
    Ok((meta.dev(), meta.ino()))
}

fn contains_directory(source: &File, destination: &File) -> io::Result<bool> {
    let source_id = identity(source)?;
    let mut current = destination.try_clone()?;
    loop {
        let current_id = identity(&current)?;
        if current_id == source_id {
            return Ok(true);
        }
        let parent = open_at(&current, "..", libc::O_RDONLY | libc::O_DIRECTORY, 0)?;
        if identity(&parent)? == current_id {
            return Ok(false);
        }
        current = parent;
    }
}

fn check_destination(source: &File, destination: &File) -> io::Result<()> {
    if contains_directory(source, destination)? {
        return Err(invalid("A folder cannot be copied into itself or one of its subfolders."));
    }
    Ok(())
}

fn mkdir_at(parent: &File, filename: &str, mode: libc::mode_t) -> io::Result<File> {
    let filename_c = cstr(filename)?;
    if unsafe { libc::mkdirat(parent.as_raw_fd(), filename_c.as_ptr(), mode) } < 0 {
        return Err(io::Error::last_os_error());
    }
    open_at(parent, filename, libc::O_RDONLY | libc::O_DIRECTORY, 0)
}

// Used only for an unpublished directory created by this transfer. Symlinks are
// unlinked, never followed. Confirmed user deletion has separate mount and
// preflight checks below.
fn clean_directory(dir: &File) -> io::Result<()> {
    // Copied directories may already have their source's read-only mode. This
    // tree is still private staging, so restore owner access before cleanup.
    set_mode(dir, 0o700)?;
    for entry in fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()))? {
        let entry = entry?;
        let filename = entry.file_name().into_string().map_err(|_| invalid("Non-UTF8 file name"))?;
        match open_at(dir, &filename, libc::O_RDONLY | libc::O_DIRECTORY, 0) {
            Ok(child) => {
                clean_directory(&child)?;
                unlink(dir, &filename, libc::AT_REMOVEDIR)?;
            }
            Err(error) if matches!(error.raw_os_error(), Some(libc::ENOTDIR | libc::ELOOP)) => {
                unlink(dir, &filename, 0)?;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

struct TempDirectory<'a> {
    parent: &'a File,
    name: String,
    dir: File,
    published: bool,
}
impl<'a> TempDirectory<'a> {
    fn new(parent: &'a File) -> io::Result<Self> {
        let _parent_lock = lock_transfer_parent(parent, libc::LOCK_EX)?;
        let filename = format!(".flipctl-transfer-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let dir = mkdir_at(parent, &filename, 0o700)?;
        let temp = Self { parent, name: filename, dir, published: false };
        lock_transfer(&temp.dir)?;
        Ok(temp)
    }
    fn publish(&mut self, destination: &str) -> io::Result<()> {
        // copy_directory has applied the source's ordinary permission bits.
        self.dir.sync_all()?;
        rename_noreplace(self.parent, &cstr(&self.name)?, self.parent, &cstr(name(destination)?)?)?;
        self.published = true;
        self.parent.sync_all()
    }
}
impl Drop for TempDirectory<'_> {
    fn drop(&mut self) {
        if !self.published {
            // If another process replaced our temporary name, leave its entry alone.
            let current = open_at(self.parent, &self.name, libc::O_RDONLY | libc::O_DIRECTORY, 0);
            if let Ok(current) = current {
                if matches!((identity(&current), identity(&self.dir)), (Ok(current_id), Ok(owned_id)) if current_id == owned_id) {
                    if clean_directory(&self.dir).is_ok() {
                        let _ = unlink(self.parent, &self.name, libc::AT_REMOVEDIR);
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy, Default)]
struct CopyStats {
    bytes: u64,
    files: u64,
    folders: u64,
}
impl CopyStats {
    fn entry(&mut self, directory: bool) -> io::Result<()> {
        if self.files + self.folders >= MAX_TREE_ENTRIES {
            return Err(invalid("A folder copy is limited to 100000 files and folders."));
        }
        if directory { self.folders += 1; } else { self.files += 1; }
        Ok(())
    }
}

type ProgressReporter<'a> = Option<&'a mut dyn FnMut(Value) -> io::Result<()>>;

struct OperationProgress<'a> {
    reporter: ProgressReporter<'a>,
    total: CopyStats,
    done: CopyStats,
    phase: &'static str,
    current: String,
    kind: &'static str,
    file_bytes: u64,
    file_total: u64,
    started: Instant,
    last_sent: Option<Instant>,
    interval: Duration,
}
impl<'a> OperationProgress<'a> {
    fn new(reporter: ProgressReporter<'a>) -> Self {
        Self {
            reporter, total: CopyStats::default(), done: CopyStats::default(),
            phase: "preparing", current: String::new(), kind: "folder",
            file_bytes: 0, file_total: 0, started: Instant::now(), last_sent: None,
            interval: Duration::from_millis(150),
        }
    }
    fn report(&mut self, force: bool) -> io::Result<()> {
        if self.reporter.is_none() || (!force && self.last_sent.is_some_and(|last| last.elapsed() < self.interval)) {
            return Ok(());
        }
        let value = json!({
            "type":"progress", "phase":self.phase, "current_file":self.current,
            "current_kind":self.kind, "file_bytes":self.file_bytes, "file_total":self.file_total,
            "bytes":self.done.bytes, "files":self.done.files, "folders":self.done.folders,
            "total_bytes":self.total.bytes, "total_files":self.total.files, "total_folders":self.total.folders,
            "elapsed_ms":self.started.elapsed().as_millis() as u64,
        });
        self.reporter.as_mut().unwrap()(value)?;
        self.last_sent = Some(Instant::now());
        Ok(())
    }
    fn current(&mut self, phase: &'static str, path: &str, kind: &'static str) {
        self.phase = phase;
        self.current.clear();
        self.current.push_str(path);
        self.kind = kind;
        self.file_bytes = 0;
        self.file_total = 0;
    }
    fn preparing(&mut self, path: &str, kind: &'static str, stats: &CopyStats) -> io::Result<()> {
        self.current("preparing", path, kind);
        self.total = *stats;
        self.report(false)
    }
    fn publishing(&mut self, path: &str, kind: &'static str) -> io::Result<()> {
        self.current("publishing", path, kind);
        self.report(true)
    }
    fn cleaning(&mut self) {
        self.phase = "cleaning";
        let _ = self.report(true);
    }
}

fn copy_contents(source: &mut File, destination: &mut File, path: &str, progress: &mut OperationProgress<'_>) -> io::Result<u64> {
    let length = source.metadata()?.len();
    if length > MAX_FILE { return Err(invalid("Maximum file size is 8 GiB")); }
    progress.current("copying", path, "file");
    progress.file_total = length;
    progress.report(length >= 1024 * 1024)?;
    let mut copied = 0;
    loop {
        // Keep kernel-assisted copying, but bound each step so a large file can
        // report actual bytes before it has finished.
        let step = (MAX_FILE + 1 - copied).min(1024 * 1024);
        let bytes = io::copy(&mut std::io::Read::by_ref(source).take(step), destination)?;
        if bytes == 0 { break; }
        copied += bytes;
        if copied > MAX_FILE { return Err(invalid("Maximum file size is 8 GiB")); }
        progress.file_bytes = copied;
        progress.done.bytes += bytes;
        progress.report(false)?;
    }
    if copied != length || source.metadata()?.len() != length {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "A source file changed during copying. Try again when it is no longer being modified."));
    }
    progress.phase = "saving";
    progress.report(length >= 1024 * 1024)?;
    // Carry rwx bits, including executable AppImages, but never propagate
    // setuid/setgid or other special bits from a source owned by another user.
    set_mode(destination, source.metadata()?.mode() & 0o777)?;
    destination.sync_all()?;
    progress.done.files += 1;
    progress.report(false)?;
    Ok(copied)
}

fn copy_directory(
    source: &File,
    target: Option<&File>,
    destination_id: (u64, u64),
    ancestors: &mut Vec<(u64, u64)>,
    stats: &mut CopyStats,
    path: &str,
    progress: &mut OperationProgress<'_>,
) -> io::Result<()> {
    let source_id = identity(source)?;
    if source_id == destination_id {
        return Err(invalid("A folder cannot be copied into itself or one of its subfolders."));
    }
    if ancestors.contains(&source_id) { return Err(invalid("The source folder contains a directory cycle.")); }
    if ancestors.len() > MAX_TREE_DEPTH { return Err(invalid("A folder copy is limited to 64 nested folder levels.")); }
    stats.entry(true)?;
    if target.is_none() { progress.preparing(path, "folder", stats)?; }
    ancestors.push(source_id);
    for entry in fs::read_dir(format!("/proc/self/fd/{}", source.as_raw_fd()))? {
        let entry = entry?;
        let filename = entry.file_name().into_string().map_err(|_| invalid("Folders with non-UTF8 names cannot be copied."))?;
        if filename.starts_with(".flipctl-transfer-") { continue; }
        name(&filename)?;
        let child_path = format!("{path}/{filename}");
        let mut child = open_at(source, &filename, libc::O_RDONLY, 0).map_err(|error| {
            if error.raw_os_error() == Some(libc::ELOOP) {
                invalid(&format!("Cannot copy “{child_path}”: symbolic links are not supported."))
            } else { error }
        })?;
        let metadata = child.metadata()?;
        if metadata.is_dir() {
            let nested = target.map(|parent| mkdir_at(parent, &filename, 0o755)).transpose()?;
            copy_directory(&child, nested.as_ref(), destination_id, ancestors, stats, &child_path, progress)?;
        } else if metadata.is_file() {
            stats.entry(false)?;
            if metadata.len() > MAX_FILE { return Err(invalid("Maximum file size is 8 GiB")); }
            if let Some(target) = target {
                let mut output = open_at(target, &filename, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL, 0o600)?;
                stats.bytes += copy_contents(&mut child, &mut output, &child_path, progress)?;
            } else {
                stats.bytes += metadata.len();
                progress.preparing(&child_path, "file", stats)?;
            }
        } else {
            return Err(invalid(&format!("Cannot copy “{child_path}”: only regular files and folders are supported.")));
        }
    }
    ancestors.pop();
    if let Some(target) = target {
        progress.current("saving", path, "folder");
        progress.report(false)?;
        set_mode(target, source.metadata()?.mode() & 0o777)?;
        target.sync_all()?;
        progress.done.folders += 1;
        progress.report(false)?;
    }
    Ok(())
}

#[cfg(test)]
fn copy_item(parent: &File, filename: &str, destination: &File, new_name: &str) -> io::Result<CopyStats> {
    copy_item_observed(parent, filename, destination, new_name, None)
}

fn copy_item_observed(parent: &File, filename: &str, destination: &File, new_name: &str, reporter: ProgressReporter<'_>) -> io::Result<CopyStats> {
    name(new_name)?;
    let mut source = open_at(parent, name(filename)?, libc::O_RDONLY, 0).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            io::Error::new(error.kind(), "The source is no longer available. Refresh the file list and select it again.")
        } else if error.raw_os_error() == Some(libc::ELOOP) { invalid("Symbolic links cannot be copied.") }
        else { error }
    })?;
    let metadata = source.metadata()?;
    if !metadata.is_file() && !metadata.is_dir() { return Err(invalid("Only regular files and folders can be copied.")); }
    if metadata.is_dir() { check_destination(&source, destination)?; }
    match fs::symlink_metadata(format!("/proc/self/fd/{}/{new_name}", destination.as_raw_fd())) {
        Ok(_) => return Err(io::Error::new(io::ErrorKind::AlreadyExists, "That name already exists in the destination folder. Choose another name.")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => (),
        Err(error) => return Err(error),
    }
    let mut progress = OperationProgress::new(reporter);
    progress.current("preparing", filename, if metadata.is_dir() { "folder" } else { "file" });
    progress.report(true)?;
    let mut total = CopyStats::default();
    if metadata.is_dir() {
        copy_directory(&source, None, identity(destination)?, &mut vec![], &mut total, filename, &mut progress)?;
    } else {
        if metadata.len() > MAX_FILE { return Err(invalid("Maximum file size is 8 GiB")); }
        total.files = 1;
        total.bytes = metadata.len();
    }
    progress.total = total;
    progress.phase = "copying";
    progress.report(true)?;
    let mut stats = CopyStats::default();
    let result = if metadata.is_file() {
        let mut temp = Temp::new(destination)?;
        let result = (|| {
            stats.entry(false)?;
            stats.bytes = copy_contents(&mut source, &mut temp.file, filename, &mut progress)?;
            if stats.bytes != total.bytes {
                return Err(invalid("The source file changed during copying. Refresh and try again."));
            }
            progress.publishing(filename, "file")?;
            temp.publish(new_name)
        })();
        if result.is_err() { progress.cleaning(); }
        result
    } else {
        let mut temp = TempDirectory::new(destination)?;
        let result = (|| {
            copy_directory(&source, Some(&temp.dir), identity(destination)?, &mut vec![], &mut stats, filename, &mut progress)?;
            if stats.bytes != total.bytes || stats.files != total.files || stats.folders != total.folders {
                return Err(invalid("The source folder changed during copying. Refresh and try again."));
            }
            check_destination(&source, destination)?;
            progress.publishing(filename, "folder")?;
            temp.publish(new_name)
        })();
        if result.is_err() { progress.cleaning(); }
        result
    };
    result.map_err(|error| {
        if error.kind() == io::ErrorKind::AlreadyExists {
            io::Error::new(error.kind(), "That name already exists in the destination folder. Choose another name.")
        } else { error }
    })?;
    Ok(stats)
}

fn write_operation_event(stream: &mut TcpStream, value: Value) -> io::Result<()> {
    let line = value.to_string() + "\n";
    write!(stream, "{:x}\r\n", line.len())?;
    stream.write_all(line.as_bytes())?;
    stream.write_all(b"\r\n")?;
    stream.flush()
}

fn delete_conflict(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::AlreadyExists, message)
}

fn mount_identity(file: &File) -> io::Result<u64> {
    let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", file.as_raw_fd()))?;
    info.lines().find_map(|line| line.strip_prefix("mnt_id:"))
        .and_then(|value| value.trim().parse().ok())
        .ok_or_else(|| denied("Cannot verify the filesystem boundary for deletion."))
}

fn same_delete_mount(file: &File, mount: u64) -> io::Result<()> {
    if mount_identity(file)? != mount {
        return Err(delete_conflict("Mounted filesystems cannot be deleted as part of a folder. Unmount them first."));
    }
    Ok(())
}

fn check_delete_identity(parent: &File, filename: &str, owned: &File) -> io::Result<()> {
    let current = open_at(parent, filename, libc::O_PATH, 0)?;
    if identity(&current)? != identity(owned)? {
        return Err(delete_conflict("The folder changed during deletion. Refresh before trying again."));
    }
    Ok(())
}

fn delete_progress(progress: &mut OperationProgress<'_>, force: bool) {
    // Once confirmed deletion starts, losing the status connection must not
    // interrupt it halfway. Preflight and the initial start event remain fallible.
    if progress.report(force).is_err() { progress.reporter = None; }
}

fn deleted_item(progress: &mut OperationProgress<'_>, directory: bool) {
    if directory {
        progress.done.folders += 1;
        progress.total.folders = progress.total.folders.max(progress.done.folders);
    } else {
        progress.done.files += 1;
        progress.total.files = progress.total.files.max(progress.done.files);
    }
    delete_progress(progress, false);
}

fn walk_delete(
    dir: &File, mount: u64, depth: usize, entries: &mut u64, remove: bool,
    path: &str, progress: &mut OperationProgress<'_>,
) -> io::Result<()> {
    same_delete_mount(dir, mount)?;
    if remove && path.split('/').any(|part| part.starts_with(TRANSFER_PREFIX)) {
        // A crash just before publication can leave staging directories with
        // their source's read-only mode. Only this confirmed, unlocked staging
        // tree gets owner access restored; ordinary user directories keep theirs.
        let writable = File::open(format!("/proc/self/fd/{}", dir.as_raw_fd()))?;
        set_mode(&writable, (writable.metadata()?.mode() & 0o777) | 0o700)?;
    }
    *entries += 1;
    if depth > MAX_TREE_DEPTH || *entries > MAX_TREE_ENTRIES {
        return Err(delete_conflict("Folder deletion is limited to 100000 items and 64 nested folder levels."));
    }
    if !remove {
        progress.total.folders += 1;
        progress.current("preparing", path, "folder");
        progress.report(false)?;
    }
    for entry in fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()))? {
        let filename = entry?.file_name().into_string().map_err(|_| invalid("Folders with non-UTF8 names cannot be deleted through Files."))?;
        let child_path = format!("{path}/{filename}");
        let _transfer = transfer_guard(dir, &filename)?;
        // Inspect without opening devices or following links. Mount IDs reject
        // nested bind mounts even when they use the same underlying device.
        let child = open_at(dir, &filename, libc::O_PATH, 0)?;
        same_delete_mount(&child, mount)?;
        if child.metadata()?.is_dir() {
            walk_delete(&child, mount, depth + 1, entries, remove, &child_path, progress)?;
            if remove {
                check_delete_identity(dir, &filename, &child)?;
                progress.current("deleting", &child_path, "folder");
                delete_progress(progress, progress.done.folders == 0);
                unlink(dir, &filename, libc::AT_REMOVEDIR)?;
                deleted_item(progress, true);
            }
        } else {
            *entries += 1;
            if *entries > MAX_TREE_ENTRIES {
                return Err(delete_conflict("Folder deletion is limited to 100000 items."));
            }
            if remove {
                progress.current("deleting", &child_path, "file");
                delete_progress(progress, progress.done.files == 0);
                unlink(dir, &filename, 0)?;
                deleted_item(progress, false);
            } else {
                progress.total.files += 1;
                progress.current("preparing", &child_path, "file");
                progress.report(false)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
fn delete_item(parent: &File, filename: &str, recursive: bool) -> io::Result<()> {
    delete_item_observed(parent, filename, recursive, None).map(|_| ())
}

fn delete_item_observed(parent: &File, filename: &str, recursive: bool, reporter: ProgressReporter<'_>) -> io::Result<CopyStats> {
    entry_name(filename)?;
    let _transfer = transfer_guard(parent, filename)?;
    let child = open_at(parent, filename, libc::O_PATH, 0)?;
    let directory = child.metadata()?.is_dir();
    let kind = if directory { "folder" } else { "file" };
    let mut progress = OperationProgress::new(reporter);
    progress.current("preparing", filename, kind);
    progress.report(true)?;
    if directory && recursive {
        walk_delete(&child, mount_identity(parent)?, 0, &mut 0, false, filename, &mut progress)?;
        check_delete_identity(parent, filename, &child)?;
    } else if directory {
        progress.total.folders = 1;
    } else {
        progress.total.files = 1;
    }
    progress.current("deleting", filename, kind);
    progress.report(true)?;
    let result = (|| {
        if directory && recursive {
            walk_delete(&child, mount_identity(parent)?, 0, &mut 0, true, filename, &mut progress)?;
            check_delete_identity(parent, filename, &child)?;
        }
        progress.current("deleting", filename, kind);
        delete_progress(&mut progress, false);
        unlink(parent, filename, if directory { libc::AT_REMOVEDIR } else { 0 })?;
        deleted_item(&mut progress, directory);
        progress.current("saving", filename, kind);
        delete_progress(&mut progress, true);
        parent.sync_all()
    })();
    result.map_err(|error| {
        let error = match error.raw_os_error() {
            Some(libc::ENOTEMPTY | libc::EEXIST) => delete_conflict(if recursive {
                "The folder changed while it was being deleted. Refresh before trying again."
            } else {
                "This folder is not empty. Confirm recursive deletion to remove the folder and all its contents."
            }),
            Some(libc::EBUSY) => delete_conflict("This item is mounted or busy and cannot be deleted."),
            _ => error,
        };
        if progress.done.files + progress.done.folders > 0 {
            io::Error::new(error.kind(), format!("{error} Some contents may already have been deleted. Refresh before retrying."))
        } else { error }
    })?;
    Ok(progress.done)
}

struct Transfer;
impl Transfer {
    fn acquire() -> io::Result<Self> {
        if TRANSFERS.fetch_add(1, Ordering::SeqCst) >= 4 {
            TRANSFERS.fetch_sub(1, Ordering::SeqCst);
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "Four transfers are already running. Try again shortly.",
            ));
        }
        Ok(Self)
    }
}
impl Drop for Transfer {
    fn drop(&mut self) {
        TRANSFERS.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Bound the response rather than refusing a large directory. The explicit
/// truncated flag keeps the UI honest about missing entries and name collisions;
/// publication still checks collisions atomically on the filesystem.
fn list_directory(dir: &File) -> io::Result<Value> {
    let mut entries = vec![];
    let mut truncated = false;
    for entry in fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()))? {
        let entry = entry?;
        let Some(filename) = entry.file_name().to_str().map(str::to_owned) else { continue; };
        let meta = match fs::symlink_metadata(entry.path()) { Ok(meta) => meta, Err(_) => continue };
        if entries.len() == MAX_ENTRIES { truncated = true; break; }
        let temporary = filename.starts_with(TRANSFER_PREFIX);
        let active = temporary && transfer_guard(dir, &filename).is_err();
        let kind = if meta.is_dir() { "directory" } else if meta.is_file() { "file" } else { "unsupported" };
        entries.push(json!({"name":filename,"kind":kind,"size":meta.len(),"temporary":temporary,"active":active,
            "modified":meta.modified().ok().and_then(|t|t.duration_since(UNIX_EPOCH).ok()).map(|d|d.as_secs())}));
    }
    entries.sort_by(|a, b| {
        (a["kind"] != "directory").cmp(&(b["kind"] != "directory"))
            .then_with(|| a["name"].as_str().cmp(&b["name"].as_str()))
    });
    Ok(json!({"entries":entries,"truncated":truncated,"limit":MAX_ENTRIES}))
}

enum Response {
    Json(Value),
    Download(File, String, Transfer),
}
fn operation(
    reader: &mut impl Read,
    method: &str,
    target: &str,
    length: usize,
    write_allowed: bool,
) -> io::Result<Response> {
    operation_observed(reader, method, target, length, write_allowed, None)
}
fn operation_observed(
    reader: &mut impl Read,
    method: &str,
    target: &str,
    length: usize,
    write_allowed: bool,
    reporter: ProgressReporter<'_>,
) -> io::Result<Response> {
    let endpoint = target.split('?').next().unwrap_or_default();
    if method == "GET" && endpoint == "/files/roots" {
        return Ok(Response::Json(
            json!({"roots": roots().into_iter().map(|(id,label,_)| json!({"id":id,"label":label})).collect::<Vec<_>>(), "max_file_size":MAX_FILE}),
        ));
    }
    if method != "GET" && method != "POST" {
        return Err(invalid("Unsupported method"));
    }
    // A cross-origin form cannot set this header; no CORS preflight is granted.
    if method == "POST" && !write_allowed {
        return Err(denied("File operations require X-Flipctl-Files: 1"));
    }
    let p = params(target)?;
    let dir = walk(&root(param(&p, "root")?)?, param(&p, "path")?)?;
    match (method, endpoint) {
        ("GET", "/files/list") => Ok(Response::Json(list_directory(&dir)?)),
        ("GET", "/files/upload-check") => {
            let filename = name(param(&p, "name")?)?;
            Ok(Response::Json(match upload_destination(&dir, filename)? {
                Some(metadata) => json!({"exists":true,"size":metadata.len(),"version":upload_version(&metadata)}),
                None => json!({"exists":false}),
            }))
        }
        ("GET", "/files/download") => {
            let guard = Transfer::acquire()?;
            let filename = param(&p, "name")?;
            Ok(Response::Download(regular(&dir, filename)?, filename.into(), guard))
        }
        ("POST", "/files/upload") => {
            let _guard = Transfer::acquire()?;
            if length as u64 > MAX_FILE {
                return Err(invalid("Maximum file size is 8 GiB"));
            }
            let filename = name(param(&p, "name")?)?;
            let mut temp = Temp::new(&dir)?;
            let copied = io::copy(&mut reader.take(length as u64), &mut temp.file)?;
            if copied != length as u64 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "Upload interrupted; incomplete file removed",
                ));
            }
            if let Some((_, version)) = p.iter().find(|(key, _)| key == "replace") {
                temp.replace(filename, version)?;
            } else {
                set_mode(&temp.file, upload_mode(&dir, filename)?)?;
                temp.publish(filename)?;
            }
            Ok(Response::Json(json!({"ok":true,"bytes":copied})))
        }
        ("POST", "/files/mkdir") => {
            let filename = cstr(name(param(&p, "name")?)?)?;
            if unsafe { libc::mkdirat(dir.as_raw_fd(), filename.as_ptr(), 0o755) } < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Response::Json(json!({"ok":true})))
        }
        ("POST", "/files/rename") => {
            let from = cstr(name(param(&p, "name")?)?)?;
            let to = cstr(name(param(&p, "new_name")?)?)?;
            rename_noreplace(&dir, &from, &dir, &to)?;
            Ok(Response::Json(json!({"ok":true})))
        }
        ("POST", "/files/copy") => {
            let _guard = Transfer::acquire()?;
            let dest = walk(&root(param(&p, "dest_root")?)?, param(&p, "dest_path")?).map_err(|error| {
                if matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR)) {
                    io::Error::new(io::ErrorKind::NotFound, "The destination folder is no longer available. Choose another folder.")
                } else { error }
            })?;
            let stats = copy_item_observed(&dir, param(&p, "name")?, &dest, param(&p, "new_name")?, reporter)?;
            Ok(Response::Json(json!({"ok":true,"bytes":stats.bytes,"files":stats.files,"folders":stats.folders})))
        }
        ("POST", "/files/delete") => {
            let recursive = p.iter().any(|(key, value)| key == "recursive" && value == "1");
            let stats = delete_item_observed(&dir, param(&p, "name")?, recursive, reporter)?;
            Ok(Response::Json(json!({"ok":true,"files":stats.files,"folders":stats.folders})))
        }
        _ => Err(io::Error::new(io::ErrorKind::NotFound, "Unknown file operation")),
    }
}
fn encoded(s: &str) -> String {
    s.as_bytes()
        .iter()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(b) {
                (*b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}
pub(super) fn serve(
    stream: &mut TcpStream,
    reader: &mut impl Read,
    method: &str,
    target: &str,
    length: usize,
    write_allowed: bool,
) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    // Assets are embedded in flipctl, so deployment remains a single binary.
    if method == "GET" {
        let endpoint = target.split('?').next().unwrap_or_default();
        let asset: Option<(&str, &[u8])> = match endpoint {
            "/files" | "/files.html" => {
                Some(("text/html; charset=utf-8", include_bytes!("files.html")))
            }
            "/files/style.css" => Some(("text/css; charset=utf-8", include_bytes!("files.css"))),
            "/files/app.js" => {
                Some(("application/javascript; charset=utf-8", include_bytes!("files.js")))
            }
            _ => None,
        };
        if let Some((content_type, body)) = asset {
            return super::write_response(stream, "200 OK", content_type, body);
        }
    }
    // Opt-in NDJSON keeps the existing JSON API intact and requires no job
    // registry. Copy aborts before publication if its stream disconnects;
    // confirmed deletion finishes even if its status receiver goes away.
    if method == "POST" && matches!(target.split('?').next(), Some("/files/copy" | "/files/delete"))
        && params(target)?.iter().any(|(key, value)| key == "progress" && value == "1")
        && write_allowed
    {
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson; charset=utf-8\r\nTransfer-Encoding: chunked\r\nCache-Control: no-store\r\nX-Accel-Buffering: no\r\nConnection: close\r\n\r\n")?;
        stream.flush()?;
        let result = {
            let mut reporter = |value| write_operation_event(stream, value);
            operation_observed(reader, method, target, length, write_allowed, Some(&mut reporter))
        };
        let event = match result {
            Ok(Response::Json(result)) => json!({"type":"done", "result":result}),
            Err(error) => json!({"type":"error", "error":error.to_string()}),
            _ => return Err(invalid("Invalid operation response")),
        };
        write_operation_event(stream, event)?;
        stream.write_all(b"0\r\n\r\n")?;
        return stream.flush();
    }
    match operation(reader, method, target, length, write_allowed) {
        Ok(Response::Json(value)) => super::write_response(
            stream,
            "200 OK",
            "application/json",
            value.to_string().as_bytes(),
        ),
        Ok(Response::Download(mut file, filename, _guard)) => {
            let length = file.metadata()?.len();
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"download\"; filename*=UTF-8''{}\r\nContent-Length: {length}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",encoded(&filename))?;
            io::copy(&mut std::io::Read::by_ref(&mut file).take(length), stream)?;
            stream.flush()
        }
        Err(e) => {
            let status = match e.kind() {
                io::ErrorKind::NotFound => "404 Not Found",
                io::ErrorKind::PermissionDenied => "403 Forbidden",
                io::ErrorKind::AlreadyExists => "409 Conflict",
                io::ErrorKind::InvalidInput => "400 Bad Request",
                io::ErrorKind::WouldBlock => "429 Too Many Requests",
                _ => "500 Internal Server Error",
            };
            super::write_response(
                stream,
                status,
                "application/json",
                json!({"error":e.to_string(),"upload_conflict":
                    e.kind() == io::ErrorKind::AlreadyExists && target.split('?').next() == Some("/files/upload")})
                    .to_string().as_bytes(),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    struct Sandbox(PathBuf);
    impl Sandbox {
        fn new() -> Self {
            let p = std::env::temp_dir().join(format!(
                "flipctl-files-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&p).unwrap();
            Self(p)
        }
        fn fd(&self) -> File {
            open_root(&self.0).unwrap()
        }
    }
    impl Drop for Sandbox {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    #[test]
    fn rejects_traversal_and_unsafe_names() {
        for path in ["../etc", "a/../b", "/etc", "a//b", "a/.", "a\\b", "a\0b"] {
            assert!(segments(path).is_err(), "{path}");
        }
        assert_eq!(segments("Documents/Привет мир").unwrap(), vec!["Documents", "Привет мир"]);
    }
    #[test]
    fn symlinks_and_special_files_are_not_opened() {
        let s = Sandbox::new();
        symlink("/etc", s.0.join("escape")).unwrap();
        symlink("/etc/passwd", s.0.join("secret")).unwrap();
        assert!(walk(&s.fd(), "escape").is_err());
        assert!(regular(&s.fd(), "secret").is_err());
        let fifo = cstr(s.0.join("fifo").to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        assert!(regular(&s.fd(), "fifo").is_err());
    }
    #[test]
    fn aborted_transfer_is_removed_and_collision_preserves_original() {
        let s = Sandbox::new();
        let dir = s.fd();
        fs::write(s.0.join("existing"), b"original").unwrap();
        {
            let mut t = Temp::new(&dir).unwrap();
            t.file.write_all(b"partial").unwrap();
        }
        assert_eq!(fs::read_dir(&s.0).unwrap().count(), 1);
        {
            let mut t = Temp::new(&dir).unwrap();
            t.file.write_all(b"new").unwrap();
            assert!(t.publish("existing").is_err());
        }
        assert_eq!(fs::read(s.0.join("existing")).unwrap(), b"original");
        assert_eq!(fs::read_dir(&s.0).unwrap().count(), 1);
    }
    #[test]
    fn atomic_publish_unicode_and_empty_directory_deletion() {
        let s = Sandbox::new();
        let dir = s.fd();
        let mut t = Temp::new(&dir).unwrap();
        t.file.write_all(b"complete").unwrap();
        t.publish("Привет.txt").unwrap();
        assert_eq!(fs::read(s.0.join("Привет.txt")).unwrap(), b"complete");
        drop(t);
        fs::create_dir(s.0.join("folder")).unwrap();
        fs::write(s.0.join("folder/keep"), b"keep").unwrap();
        assert!(unlink(&dir, "folder", libc::AT_REMOVEDIR).is_err());
    }
    #[test]
    fn custom_header_is_required_before_any_mutation() {
        let mut body = &b""[..];
        let result = operation(&mut body, "POST", "/files/delete?root=home&path=&name=x", 0, false);
        assert!(matches!(result,Err(e) if e.kind()==io::ErrorKind::PermissionDenied));
    }
    #[test]
    fn renamed_parent_does_not_redirect_descriptor() {
        let s = Sandbox::new();
        fs::create_dir(s.0.join("child")).unwrap();
        let dir = walk(&s.fd(), "child").unwrap();
        fs::rename(s.0.join("child"), s.0.join("moved")).unwrap();
        symlink("/etc", s.0.join("child")).unwrap();
        let mut t = Temp::new(&dir).unwrap();
        t.file.write_all(b"safe").unwrap();
        t.publish("only-here").unwrap();
        assert!(s.0.join("moved/only-here").exists());
    }

    #[test]
    fn copies_nested_hidden_binary_and_empty_folders() {
        let source = Sandbox::new();
        let destination = Sandbox::new();
        fs::create_dir_all(source.0.join("tree/вложенная/empty")).unwrap();
        fs::write(source.0.join("tree/.hidden"), b"hidden").unwrap();
        let data: Vec<u8> = (0..=255).cycle().take(262_144).collect();
        fs::write(source.0.join("tree/вложенная/data.bin"), &data).unwrap();
        fs::write(source.0.join("tree/.flipctl-transfer-active"), b"incomplete").unwrap();
        let stats = copy_item(&source.fd(), "tree", &destination.fd(), "Копия").unwrap();
        assert_eq!((stats.files, stats.folders, stats.bytes), (2, 3, 262_150));
        assert_eq!(fs::read(destination.0.join("Копия/вложенная/data.bin")).unwrap(), data);
        assert_eq!(fs::read(destination.0.join("Копия/.hidden")).unwrap(), b"hidden");
        assert!(destination.0.join("Копия/вложенная/empty").is_dir());
        assert!(!destination.0.join("Копия/.flipctl-transfer-active").exists());
        assert_eq!(fs::read_dir(&destination.0).unwrap().count(), 1);
        assert!(source.0.join("tree/вложенная/data.bin").exists());
    }

    #[test]
    fn folder_collision_never_merges_or_replaces_contents() {
        let s = Sandbox::new();
        fs::create_dir_all(s.0.join("source")).unwrap();
        fs::create_dir_all(s.0.join("existing")).unwrap();
        fs::write(s.0.join("source/new"), b"new").unwrap();
        fs::write(s.0.join("existing/keep"), b"original").unwrap();
        let result = copy_item(&s.fd(), "source", &s.fd(), "existing");
        assert!(matches!(result, Err(error) if error.kind() == io::ErrorKind::AlreadyExists));
        assert_eq!(fs::read(s.0.join("existing/keep")).unwrap(), b"original");
        assert!(!s.0.join("existing/new").exists());
        assert_eq!(fs::read_dir(&s.0).unwrap().count(), 2);
    }

    #[test]
    fn folder_cannot_be_copied_into_itself_or_a_descendant() {
        let s = Sandbox::new();
        fs::create_dir_all(s.0.join("source/child")).unwrap();
        for path in ["source", "source/child"] {
            let destination = walk(&s.fd(), path).unwrap();
            let result = copy_item(&s.fd(), "source", &destination, "copy");
            assert!(matches!(result, Err(error) if error.kind() == io::ErrorKind::InvalidInput));
            assert!(!s.0.join(path).join("copy").exists());
            assert!(fs::read_dir(s.0.join(path)).unwrap().all(|entry| !entry.unwrap().file_name().to_string_lossy().starts_with(".flipctl-transfer-")));
        }
    }

    #[test]
    fn unsupported_nested_entries_fail_without_publishing_a_partial_folder() {
        for link in [true, false] {
            let s = Sandbox::new();
            fs::create_dir_all(s.0.join("source/nested")).unwrap();
            fs::create_dir_all(s.0.join("destination")).unwrap();
            fs::write(s.0.join("source/regular"), b"data").unwrap();
            fs::write(s.0.join("outside"), b"untouched").unwrap();
            if link {
                symlink(s.0.join("outside"), s.0.join("source/nested/unsupported")).unwrap();
            } else {
                let path = cstr(s.0.join("source/nested/unsupported").to_str().unwrap()).unwrap();
                assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
            }
            let destination = walk(&s.fd(), "destination").unwrap();
            assert!(copy_item(&s.fd(), "source", &destination, "copy").is_err());
            assert_eq!(fs::read_dir(s.0.join("destination")).unwrap().count(), 0);
            assert_eq!(fs::read(s.0.join("outside")).unwrap(), b"untouched");
        }
    }

    #[test]
    fn depth_limit_failure_cleans_the_unpublished_tree() {
        let s = Sandbox::new();
        fs::create_dir(s.0.join("source")).unwrap();
        fs::create_dir(s.0.join("destination")).unwrap();
        let mut path = s.0.join("source");
        for _ in 0..=MAX_TREE_DEPTH {
            path = path.join("child");
            fs::create_dir(&path).unwrap();
        }
        let destination = walk(&s.fd(), "destination").unwrap();
        assert!(copy_item(&s.fd(), "source", &destination, "copy").is_err());
        assert_eq!(fs::read_dir(s.0.join("destination")).unwrap().count(), 0);
    }

    #[test]
    fn oversized_nested_file_fails_without_partial_output() {
        let s = Sandbox::new();
        fs::create_dir(s.0.join("source")).unwrap();
        fs::create_dir(s.0.join("destination")).unwrap();
        File::create(s.0.join("source/large")).unwrap().set_len(MAX_FILE + 1).unwrap();
        let destination = walk(&s.fd(), "destination").unwrap();
        assert!(copy_item(&s.fd(), "source", &destination, "copy").is_err());
        assert_eq!(fs::read_dir(s.0.join("destination")).unwrap().count(), 0);
    }

    #[test]
    fn publication_collision_cleans_staging_and_keeps_existing_folder() {
        let s = Sandbox::new();
        let dir = s.fd();
        {
            let mut temp = TempDirectory::new(&dir).unwrap();
            fs::write(s.0.join(&temp.name).join("new"), b"new").unwrap();
            fs::create_dir(s.0.join("existing")).unwrap();
            fs::write(s.0.join("existing/keep"), b"keep").unwrap();
            assert!(temp.publish("existing").is_err());
        }
        assert_eq!(fs::read_dir(&s.0).unwrap().count(), 1);
        assert_eq!(fs::read(s.0.join("existing/keep")).unwrap(), b"keep");
    }

    #[test]
    fn staging_cleanup_does_not_follow_links_or_remove_a_replacement() {
        let s = Sandbox::new();
        let dir = s.fd();
        fs::create_dir(s.0.join("outside")).unwrap();
        fs::write(s.0.join("outside/keep"), b"keep").unwrap();
        {
            let temp = TempDirectory::new(&dir).unwrap();
            symlink(s.0.join("outside"), s.0.join(&temp.name).join("link")).unwrap();
        }
        assert_eq!(fs::read(s.0.join("outside/keep")).unwrap(), b"keep");
        let temp = TempDirectory::new(&dir).unwrap();
        let filename = temp.name.clone();
        fs::rename(s.0.join(&filename), s.0.join("moved")).unwrap();
        fs::create_dir(s.0.join(&filename)).unwrap();
        fs::write(s.0.join(&filename).join("keep"), b"replacement").unwrap();
        drop(temp);
        assert_eq!(fs::read(s.0.join(filename).join("keep")).unwrap(), b"replacement");
    }

    #[test]
    fn progress_reports_partial_file_bytes_and_storage_sync() {
        let s = Sandbox::new();
        File::create(s.0.join("source")).unwrap().set_len(4 * 1024 * 1024).unwrap();
        let mut events = vec![];
        {
            let mut reporter = |value| { events.push(value); Ok(()) };
            let mut progress = OperationProgress::new(Some(&mut reporter));
            progress.interval = Duration::ZERO;
            progress.total = CopyStats { bytes: 4 * 1024 * 1024, files: 1, folders: 0 };
            let mut source = File::open(s.0.join("source")).unwrap();
            let mut output = File::create(s.0.join("output")).unwrap();
            assert_eq!(copy_contents(&mut source, &mut output, "folder/source.bin", &mut progress).unwrap(), 4 * 1024 * 1024);
        }
        assert!(events.iter().any(|event| event["file_bytes"].as_u64().unwrap() > 0 && event["file_bytes"].as_u64().unwrap() < 4 * 1024 * 1024));
        assert!(events.iter().all(|event| event["current_file"] == "folder/source.bin"));
        assert!(events.iter().any(|event| event["phase"] == "saving" && event["files"] == 0));
        let last = events.last().unwrap();
        assert_eq!(last["bytes"], 4 * 1024 * 1024);
        assert_eq!(last["files"], 1);
        assert_eq!(last["total_files"], 1);
        assert!(events.windows(2).all(|pair| pair[0]["bytes"].as_u64() <= pair[1]["bytes"].as_u64()));
    }

    #[test]
    fn disconnected_progress_cleans_an_unpublished_copy() {
        let s = Sandbox::new();
        fs::create_dir(s.0.join("source")).unwrap();
        fs::create_dir(s.0.join("destination")).unwrap();
        fs::write(s.0.join("source/file"), b"content").unwrap();
        let mut reporter = |event: Value| {
            assert!(!s.0.join("destination/copy").exists());
            if event["phase"] == "publishing" {
                Err(io::Error::new(io::ErrorKind::BrokenPipe, "client disconnected"))
            } else { Ok(()) }
        };
        let result = copy_item_observed(&s.fd(), "source", &walk(&s.fd(), "destination").unwrap(), "copy", Some(&mut reporter));
        assert!(matches!(result, Err(error) if error.kind() == io::ErrorKind::BrokenPipe));
        assert_eq!(fs::read_dir(s.0.join("destination")).unwrap().count(), 0);
        assert_eq!(fs::read(s.0.join("source/file")).unwrap(), b"content");
    }

    #[test]
    fn recursive_delete_requires_confirmation_and_never_follows_links() {
        let s = Sandbox::new();
        fs::create_dir_all(s.0.join("folder/hidden/.nested/empty")).unwrap();
        fs::write(s.0.join("folder/hidden/.nested/file"), b"nested").unwrap();
        fs::create_dir(s.0.join("outside")).unwrap();
        fs::write(s.0.join("outside/keep"), b"keep").unwrap();
        symlink(s.0.join("outside"), s.0.join("folder/link")).unwrap();
        let fifo = cstr(s.0.join("folder/fifo").to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        assert!(matches!(delete_item(&s.fd(), "folder", false), Err(error) if error.kind() == io::ErrorKind::AlreadyExists));
        assert!(s.0.join("folder/hidden/.nested/file").exists());
        delete_item(&s.fd(), "folder", true).unwrap();
        assert!(!s.0.join("folder").exists());
        assert_eq!(fs::read(s.0.join("outside/keep")).unwrap(), b"keep");
    }

    #[test]
    fn delete_preflight_rejects_excessive_depth_before_removing_files() {
        let s = Sandbox::new();
        fs::create_dir(s.0.join("folder")).unwrap();
        fs::write(s.0.join("folder/keep"), b"keep").unwrap();
        let mut path = s.0.join("folder");
        for _ in 0..=MAX_TREE_DEPTH { path = path.join("nested"); fs::create_dir(&path).unwrap(); }
        assert!(delete_item(&s.fd(), "folder", true).is_err());
        assert_eq!(fs::read(s.0.join("folder/keep")).unwrap(), b"keep");
        for name in [".", "..", "folder/..", ".flipctl-transfer-active"] {
            assert!(delete_item(&s.fd(), name, true).is_err());
        }
    }

    #[test]
    fn delete_mount_guard_checks_mount_ids_without_mutating_the_mount() {
        let root = File::open("/").unwrap();
        let proc = File::open("/proc").unwrap();
        assert_ne!(mount_identity(&root).unwrap(), mount_identity(&proc).unwrap());
        assert!(same_delete_mount(&proc, mount_identity(&root).unwrap()).is_err());
    }

    #[test]
    fn a_changed_file_cannot_publish_against_stale_progress_totals() {
        let s = Sandbox::new();
        fs::write(s.0.join("source"), b"before").unwrap();
        let mut changed = false;
        let mut reporter = |event: Value| {
            if event["phase"] == "copying" && !changed {
                fs::write(s.0.join("source"), b"different length after counting").unwrap();
                changed = true;
            }
            Ok(())
        };
        assert!(copy_item_observed(&s.fd(), "source", &s.fd(), "copy", Some(&mut reporter)).is_err());
        assert!(!s.0.join("copy").exists());
        assert_eq!(fs::read_dir(&s.0).unwrap().count(), 1);
    }

    #[test]
    fn deletion_progress_counts_only_removed_items_and_reports_nested_paths() {
        fn count(path: &Path) -> u64 {
            if !path.exists() { return 0; }
            1 + fs::read_dir(path).unwrap().map(|entry| {
                let path = entry.unwrap().path();
                if path.is_dir() { count(&path) } else { 1 }
            }).sum::<u64>()
        }
        let s = Sandbox::new();
        fs::create_dir_all(s.0.join("tree/nested/empty")).unwrap();
        fs::write(s.0.join("tree/nested/file"), b"content").unwrap();
        fs::write(s.0.join("tree/.hidden"), b"hidden").unwrap();
        let total = count(&s.0.join("tree"));
        let mut events = vec![];
        {
            let mut reporter = |value: Value| {
                if value["phase"] == "deleting" {
                    let done = value["files"].as_u64().unwrap() + value["folders"].as_u64().unwrap();
                    assert_eq!(done + count(&s.0.join("tree")), total);
                }
                events.push(value);
                Ok(())
            };
            let mut progress = OperationProgress::new(Some(&mut reporter));
            progress.interval = Duration::ZERO;
            let dir = open_at(&s.fd(), "tree", libc::O_PATH, 0).unwrap();
            let mount = mount_identity(&s.fd()).unwrap();
            walk_delete(&dir, mount, 0, &mut 0, false, "tree", &mut progress).unwrap();
            assert_eq!((progress.total.files, progress.total.folders), (2, 3));
            walk_delete(&dir, mount, 0, &mut 0, true, "tree", &mut progress).unwrap();
        }
        assert!(events.iter().any(|value| value["current_file"] == "tree/nested/file"));
        assert!(events.iter().any(|value| value["phase"] == "deleting" && value["files"].as_u64().unwrap() > 0 && value["files"].as_u64().unwrap() < 2));
        let last = events.last().unwrap();
        assert_eq!((last["files"].as_u64().unwrap(), last["folders"].as_u64().unwrap()), (2, 2));
        assert_eq!(count(&s.0.join("tree")), 1);
    }

    #[test]
    fn losing_delete_progress_after_start_does_not_leave_half_a_tree() {
        let s = Sandbox::new();
        fs::create_dir_all(s.0.join("tree/nested/empty")).unwrap();
        fs::write(s.0.join("tree/nested/a"), b"a").unwrap();
        fs::write(s.0.join("tree/b"), b"b").unwrap();
        let mut disconnected = false;
        let mut reporter = |value: Value| {
            if value["phase"] == "deleting" && value["current_kind"] == "file" {
                disconnected = true;
                Err(io::Error::new(io::ErrorKind::BrokenPipe, "status receiver disconnected"))
            } else { Ok(()) }
        };
        let stats = delete_item_observed(&s.fd(), "tree", true, Some(&mut reporter)).unwrap();
        assert!(disconnected);
        assert_eq!((stats.files, stats.folders), (2, 3));
        assert!(!s.0.join("tree").exists());
    }

    #[test]
    fn losing_delete_progress_during_preflight_leaves_the_tree_untouched() {
        let s = Sandbox::new();
        fs::create_dir_all(s.0.join("tree/nested")).unwrap();
        fs::write(s.0.join("tree/nested/keep"), b"keep").unwrap();
        let mut reporter = |_value| Err(io::Error::new(io::ErrorKind::BrokenPipe, "no receiver"));
        assert!(delete_item_observed(&s.fd(), "tree", true, Some(&mut reporter)).is_err());
        assert_eq!(fs::read(s.0.join("tree/nested/keep")).unwrap(), b"keep");
    }

    #[test]
    fn first_file_status_is_sent_even_when_an_empty_folder_was_deleted_first() {
        let s = Sandbox::new();
        fs::create_dir_all(s.0.join("tree/empty")).unwrap();
        fs::write(s.0.join("tree/file"), b"content").unwrap();
        let dir = open_at(&s.fd(), "tree", libc::O_PATH, 0).unwrap();
        unlink(&dir, "empty", libc::AT_REMOVEDIR).unwrap();
        let mut events = vec![];
        {
            let mut reporter = |value| { events.push(value); Ok(()) };
            let mut progress = OperationProgress::new(Some(&mut reporter));
            progress.total = CopyStats { files: 1, folders: 2, bytes: 0 };
            progress.done.folders = 1;
            progress.last_sent = Some(Instant::now());
            progress.interval = Duration::from_secs(3600);
            walk_delete(&dir, mount_identity(&s.fd()).unwrap(), 0, &mut 0, true, "tree", &mut progress).unwrap();
        }
        assert!(events.iter().any(|value| value["phase"] == "deleting" && value["current_file"] == "tree/file"));
        assert!(!s.0.join("tree/file").exists());
    }


    #[test]
    fn copies_keep_rwx_bits_without_inheriting_special_permissions() {
        let s = Sandbox::new();
        fs::create_dir_all(s.0.join("source/nested")).unwrap();
        fs::write(s.0.join("source/nested/app.AppImage"), b"bundle").unwrap();
        fs::set_permissions(s.0.join("source"), fs::Permissions::from_mode(0o750)).unwrap();
        fs::set_permissions(s.0.join("source/nested"), fs::Permissions::from_mode(0o710)).unwrap();
        fs::set_permissions(s.0.join("source/nested/app.AppImage"), fs::Permissions::from_mode(0o6751)).unwrap();
        copy_item(&s.fd(), "source", &s.fd(), "copy").unwrap();
        for (path, mode) in [("copy", 0o750), ("copy/nested", 0o710), ("copy/nested/app.AppImage", 0o751)] {
            assert_eq!(fs::metadata(s.0.join(path)).unwrap().mode() & 0o7777, mode);
        }
        copy_item(&walk(&s.fd(), "source/nested").unwrap(), "app.AppImage", &s.fd(), "single.AppImage").unwrap();
        assert_eq!(fs::metadata(s.0.join("single.AppImage")).unwrap().mode() & 0o7777, 0o751);
    }

    #[test]
    fn failed_copy_cleans_read_only_staging_directories() {
        let s = Sandbox::new();
        fs::create_dir_all(s.0.join("source/nested")).unwrap();
        fs::write(s.0.join("source/nested/file"), b"content").unwrap();
        fs::set_permissions(s.0.join("source/nested"), fs::Permissions::from_mode(0o555)).unwrap();
        let mut reporter = |value: Value| {
            if value["phase"] == "publishing" { Err(io::Error::new(io::ErrorKind::BrokenPipe, "disconnected")) }
            else { Ok(()) }
        };
        assert!(copy_item_observed(&s.fd(), "source", &s.fd(), "copy", Some(&mut reporter)).is_err());
        assert_eq!(fs::read_dir(&s.0).unwrap().count(), 1);
        assert_eq!(fs::read(s.0.join("source/nested/file")).unwrap(), b"content");
        fs::set_permissions(s.0.join("source/nested"), fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn stale_transfers_are_listed_and_deletable_but_active_ones_are_protected() {
        let s = Sandbox::new();
        let dir = s.fd();
        fs::write(s.0.join(".flipctl-transfer-old-file"), b"partial").unwrap();
        fs::create_dir_all(s.0.join(".flipctl-transfer-old-tree/nested")).unwrap();
        fs::write(s.0.join(".flipctl-transfer-old-tree/nested/file"), b"partial").unwrap();
        for path in [".flipctl-transfer-old-tree", ".flipctl-transfer-old-tree/nested"] {
            fs::set_permissions(s.0.join(path), fs::Permissions::from_mode(0o555)).unwrap();
        }
        let active_file = Temp::new(&dir).unwrap();
        let active_tree = TempDirectory::new(&dir).unwrap();
        let list = list_directory(&dir).unwrap();
        for name in [&active_file.name, &active_tree.name] {
            let entry = list["entries"].as_array().unwrap().iter().find(|entry| entry["name"] == name.as_str()).unwrap();
            assert_eq!(entry["temporary"], true);
            assert_eq!(entry["active"], true);
            assert!(matches!(delete_item(&dir, name, true), Err(error) if error.kind() == io::ErrorKind::AlreadyExists));
        }
        for name in [".flipctl-transfer-old-file", ".flipctl-transfer-old-tree"] {
            let entry = list["entries"].as_array().unwrap().iter().find(|entry| entry["name"] == name).unwrap();
            assert_eq!(entry["temporary"], true);
            assert_eq!(entry["active"], false);
            delete_item(&dir, name, true).unwrap();
            assert!(!s.0.join(name).exists());
        }
        fs::create_dir(s.0.join("parent")).unwrap();
        fs::write(s.0.join("parent/keep"), b"keep").unwrap();
        let parent = walk(&dir, "parent").unwrap();
        let _nested_transfer = Temp::new(&parent).unwrap();
        assert!(delete_item(&dir, "parent", true).is_err());
        assert_eq!(fs::read(s.0.join("parent/keep")).unwrap(), b"keep");
    }

    #[test]
    fn large_directory_returns_a_bounded_list_and_an_explicit_truncation_flag() {
        let s = Sandbox::new();
        for i in 0..MAX_ENTRIES { File::create(s.0.join(format!("file-{i}"))).unwrap(); }
        let first = list_directory(&s.fd()).unwrap();
        assert_eq!(first["entries"].as_array().unwrap().len(), MAX_ENTRIES);
        assert_eq!(first["truncated"], false);
        File::create(s.0.join("one-more")).unwrap();
        let full = list_directory(&s.fd()).unwrap();
        assert_eq!(full["entries"].as_array().unwrap().len(), MAX_ENTRIES);
        assert_eq!(full["truncated"], true);
        assert_eq!(full["limit"], MAX_ENTRIES);
    }

    #[test]
    fn mounted_locations_exclude_system_btrfs_aliases_and_virtual_filesystems() {
        let info = "1 0 0:42 /@Desktop / rw - btrfs /dev/sda2 rw\n\
            2 1 0:41 / /mnt/btrfs rw - btrfs /dev/sda2 rw\n\
            3 1 0:42 /@Home /mnt/system-home rw - btrfs /dev/sda2 rw\n\
            4 1 8:17 / /media/user/USB\\040Disk rw - exfat /dev/sdb1 rw\n\
            5 1 0:52 / /mnt/External rw - btrfs /dev/sdc1 rw\n\
            6 1 0:53 / /mnt/temporary rw - tmpfs tmpfs rw\n\
            7 1 8:18 / /run/media/user/SD rw - ext4 /dev/mmcblk1p1 rw\n\
            8 1 8:19 / /mnt-other/drive rw - ext4 /dev/sdd1 rw\n";
        let locations = mounted_roots(info);
        assert_eq!(locations.iter().map(|(_, label, _)| label.as_str()).collect::<Vec<_>>(), ["USB Disk", "External", "SD"]);
    }


    #[test]
    fn listing_and_deletion_wait_until_a_new_transfer_has_its_inode_lock() {
        use std::sync::mpsc;
        use std::thread;
        for directory in [false, true] {
            let s = Sandbox::new();
            let parent = s.fd();
            let filename = ".flipctl-transfer-being-created";
            let creation = lock_transfer_parent(&parent, libc::LOCK_EX).unwrap();
            // Stop the creator exactly in the formerly exposed window: the
            // entry exists, but its lifetime lock has not been installed yet.
            let entry = if directory {
                mkdir_at(&parent, filename, 0o700).unwrap()
            } else {
                open_at(&parent, filename, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL, 0o600).unwrap()
            };
            let (started_tx, started_rx) = mpsc::channel();
            let (finished_tx, finished_rx) = mpsc::channel();
            let list_path = s.0.clone();
            let list_started = started_tx.clone();
            let list_finished = finished_tx.clone();
            let listing = thread::spawn(move || {
                list_started.send(()).unwrap();
                let result = list_directory(&open_root(&list_path).unwrap());
                list_finished.send(()).unwrap();
                result
            });
            let delete_path = s.0.clone();
            let deletion = thread::spawn(move || {
                started_tx.send(()).unwrap();
                let result = delete_item(&open_root(&delete_path).unwrap(), filename, true);
                finished_tx.send(()).unwrap();
                result
            });
            for _ in 0..2 { started_rx.recv_timeout(Duration::from_secs(5)).unwrap(); }
            assert!(matches!(finished_rx.recv_timeout(Duration::from_millis(100)), Err(mpsc::RecvTimeoutError::Timeout)));
            lock_transfer(&entry).unwrap();
            drop(creation);
            let listed = listing.join().unwrap().unwrap();
            assert_eq!(listed["entries"][0]["active"], true);
            assert!(matches!(deletion.join().unwrap(), Err(error) if error.kind() == io::ErrorKind::AlreadyExists));
            assert!(s.0.join(filename).exists());
            drop(entry);
            delete_item(&parent, filename, true).unwrap();
            assert!(!s.0.join(filename).exists());
        }
    }


    #[test]
    fn confirmed_upload_replaces_atomically_and_preserves_ordinary_permissions() {
        let s = Sandbox::new();
        let dir = s.fd();
        fs::write(s.0.join("existing"), b"original").unwrap();
        fs::set_permissions(s.0.join("existing"), fs::Permissions::from_mode(0o751)).unwrap();
        fs::hard_link(s.0.join("existing"), s.0.join("other-name")).unwrap();
        let mut reader = File::open(s.0.join("existing")).unwrap();
        let version = upload_version(&upload_destination(&dir, "existing").unwrap().unwrap());
        {
            let mut temp = Temp::new(&dir).unwrap();
            temp.file.write_all(b"complete new upload").unwrap();
            assert_eq!(fs::read(s.0.join("existing")).unwrap(), b"original");
            temp.replace("existing", &version).unwrap();
        }
        let mut old = String::new();
        reader.read_to_string(&mut old).unwrap();
        assert_eq!(old, "original");
        assert_eq!(fs::read(s.0.join("other-name")).unwrap(), b"original");
        assert_eq!(fs::read(s.0.join("existing")).unwrap(), b"complete new upload");
        assert_eq!(fs::metadata(s.0.join("existing")).unwrap().mode() & 0o7777, 0o751);
        assert_eq!(fs::read_dir(&s.0).unwrap().count(), 2);
    }

    #[test]
    fn stale_confirmation_and_aborted_replacement_leave_the_current_file_intact() {
        let s = Sandbox::new();
        let dir = s.fd();
        fs::write(s.0.join("existing"), b"old").unwrap();
        let version = upload_version(&upload_destination(&dir, "existing").unwrap().unwrap());
        {
            let mut temp = Temp::new(&dir).unwrap();
            temp.file.write_all(b"partial upload").unwrap();
        }
        assert_eq!(fs::read(s.0.join("existing")).unwrap(), b"old");
        fs::write(s.0.join("existing"), b"changed by another request").unwrap();
        {
            let mut temp = Temp::new(&dir).unwrap();
            temp.file.write_all(b"do not publish").unwrap();
            assert!(matches!(temp.replace("existing", &version), Err(error) if error.kind() == io::ErrorKind::AlreadyExists));
        }
        assert_eq!(fs::read(s.0.join("existing")).unwrap(), b"changed by another request");
        assert_eq!(fs::read_dir(&s.0).unwrap().count(), 1);
    }

    #[test]
    fn replacement_never_follows_links_or_replaces_folders_or_special_files() {
        let s = Sandbox::new();
        let dir = s.fd();
        fs::write(s.0.join("outside"), b"untouched").unwrap();
        fs::create_dir(s.0.join("folder")).unwrap();
        symlink(s.0.join("outside"), s.0.join("link")).unwrap();
        let fifo = cstr(s.0.join("fifo").to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        for filename in ["folder", "link", "fifo"] {
            assert!(upload_destination(&dir, filename).is_err());
            let mut temp = Temp::new(&dir).unwrap();
            temp.file.write_all(b"new").unwrap();
            assert!(temp.replace(filename, "unconfirmed").is_err());
        }
        assert_eq!(fs::read(s.0.join("outside")).unwrap(), b"untouched");
        assert!(upload_destination(&dir, "missing").unwrap().is_none());
        assert!(upload_destination(&dir, "../outside").is_err());
        assert_eq!(fs::read_dir(&s.0).unwrap().count(), 4);
    }
}
