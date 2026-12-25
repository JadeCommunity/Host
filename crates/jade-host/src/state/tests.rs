use super::BACKUP_COUNT;
use super::CURRENT_VERSION;
use super::DEFAULT_PROFILE;
use super::DIRECTORY_MODE;
use super::HostLock;
use super::LOCK_FILE_NAME;
use super::Migration;
use super::RotatingLog;
use super::StateDirectory;
use super::StateError;
use super::backup;
use super::version;
use std::error::Error;
use std::fs;
use std::fs::File;
use std::io;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Child;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

type TestResult = Result<(), Box<dyn Error>>;

fn append_marker(directory: &Path, marker: &str) -> io::Result<()> {
	for path in [directory.join("host.sqlite"), directory.join("profiles/Default/profile.sqlite")] {
		let mut content = fs::read_to_string(&path).unwrap_or_default();
		content.push_str(marker);
		fs::write(path, content)?;
	}

	return Ok(());
}

fn migrate_one(directory: &Path) -> io::Result<()> {
	return append_marker(directory, "1->2;");
}

fn migrate_two(directory: &Path) -> io::Result<()> {
	return append_marker(directory, "2->3;");
}

// The signature is the one of `Migration::apply`.
#[allow(clippy::unnecessary_wraps)]
fn do_nothing(_: &Path) -> io::Result<()> {
	return Ok(());
}

fn fail(_: &Path) -> io::Result<()> {
	return Err(io::Error::other("broken"));
}

const MIGRATIONS: &[Migration] =
	&[Migration { from: 1, apply: migrate_one }, Migration { from: 2, apply: migrate_two }];

#[test]
fn creates_the_directory_when_missing() -> TestResult {
	let root = tempfile::tempdir()?;
	let path = root.path().join("state");

	let state = StateDirectory::open(&path)?;

	assert_eq!(version::read(state.path())?, Some(CURRENT_VERSION));
	assert_eq!(fs::read_to_string(path.join("version"))?, "1\n");
	assert!(path.join("logs").is_dir());
	assert!(path.join("profiles/Default").is_dir());
	assert_eq!(backup::list(state.path())?.len(), 0);

	return Ok(());
}

fn mode_of(path: &Path) -> io::Result<u32> {
	return Ok(fs::metadata(path)?.permissions().mode() & 0o777);
}

#[test]
fn a_new_directory_is_private_to_the_user() -> TestResult {
	let root = tempfile::tempdir()?;
	let path = root.path().join("state");

	StateDirectory::open(&path)?;

	assert_eq!(mode_of(&path)?, 0o700);

	return Ok(());
}

#[test]
fn a_directory_with_a_wider_mode_is_tightened() -> TestResult {
	let root = tempfile::tempdir()?;
	let path = root.path().join("state");
	StateDirectory::open(&path)?;
	fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;

	StateDirectory::open(&path)?;

	assert_eq!(mode_of(&path)?, 0o700);

	return Ok(());
}

#[test]
fn an_existing_empty_directory_with_a_wider_mode_is_tightened() -> TestResult {
	let root = tempfile::tempdir()?;
	let path = root.path().join("state");
	fs::create_dir(&path)?;
	fs::set_permissions(&path, fs::Permissions::from_mode(0o777))?;

	StateDirectory::open(&path)?;

	assert_eq!(mode_of(&path)?, 0o700);

	return Ok(());
}

#[test]
fn opening_twice_changes_nothing() -> TestResult {
	let root = tempfile::tempdir()?;

	StateDirectory::open(root.path())?;
	let state = StateDirectory::open(root.path())?;

	assert_eq!(version::read(state.path())?, Some(CURRENT_VERSION));
	assert_eq!(backup::list(state.path())?.len(), 0);

	return Ok(());
}

#[test]
fn migrates_an_older_directory_and_copies_the_databases() -> TestResult {
	let root = tempfile::tempdir()?;
	StateDirectory::open_with(root.path(), 1, &[])?;
	fs::write(root.path().join("host.sqlite"), "host;")?;
	fs::write(root.path().join("profiles/Default/profile.sqlite"), "profile;")?;

	let state = StateDirectory::open_with(root.path(), 3, MIGRATIONS)?;

	assert_eq!(version::read(state.path())?, Some(3));
	assert_eq!(fs::read_to_string(root.path().join("host.sqlite"))?, "host;1->2;2->3;");

	let backups = backup::list(state.path())?;

	assert_eq!(backups.len(), 1);
	assert_eq!(fs::read_to_string(backups[0].join("host.sqlite"))?, "host;");
	assert_eq!(fs::read_to_string(backups[0].join("profiles/Default/profile.sqlite"))?, "profile;");
	assert_eq!(fs::read_to_string(backups[0].join("version"))?, "1\n");

	return Ok(());
}

#[test]
fn a_migration_does_not_copy_what_agents_keep_in_the_folders_of_sessions() -> TestResult {
	let root = tempfile::tempdir()?;
	let state = StateDirectory::open_with(root.path(), 1, &[])?;
	let folder = state.session_folders(DEFAULT_PROFILE)?.join("a-session");

	fs::create_dir_all(&folder)?;
	fs::write(folder.join("project.sqlite"), "of the agent;")?;

	let state = StateDirectory::open_with(root.path(), 3, MIGRATIONS)?;
	let copy = &backup::list(state.path())?[0];

	assert!(copy.join("version").is_file());
	assert!(!copy.join("profiles/Default/session-folders").exists());
	assert_eq!(fs::read_to_string(folder.join("project.sqlite"))?, "of the agent;");

	return Ok(());
}

#[test]
fn the_folders_of_sessions_have_a_resolved_path() -> TestResult {
	let root = tempfile::tempdir()?;
	let link = root.path().join("link");

	fs::create_dir(root.path().join("state"))?;
	symlink(root.path().join("state"), &link)?;

	let folders = StateDirectory::open(&link)?.session_folders(DEFAULT_PROFILE)?;

	assert_eq!(folders, root.path().canonicalize()?.join("state/profiles/Default/session-folders"));

	return Ok(());
}

#[test]
fn keeps_at_most_three_copies() -> TestResult {
	let root = tempfile::tempdir()?;
	let migrations: Vec<Migration> = (1..=6).map(|from| Migration { from, apply: do_nothing }).collect();
	StateDirectory::open_with(root.path(), 1, &[])?;

	for version in 2..=7 {
		StateDirectory::open_with(root.path(), version, &migrations)?;
	}

	let backups = backup::list(StateDirectory::open_with(root.path(), 7, &migrations)?.path())?;

	assert_eq!(backups.len(), BACKUP_COUNT);
	assert!(backups[0].ends_with("000004-version-4"), "{backups:?}");
	assert!(backups[2].ends_with("000006-version-6"), "{backups:?}");

	return Ok(());
}

#[test]
fn refuses_a_newer_directory_and_changes_nothing() -> TestResult {
	let root = tempfile::tempdir()?;
	fs::write(root.path().join("version"), "9\n")?;

	let error = StateDirectory::open(root.path()).unwrap_err();

	assert!(matches!(error, StateError::NewerDirectory { found: 9, supported: 1, .. }));

	let message = error.to_string();

	assert!(message.contains('9') && message.contains('1'), "{message}");
	assert_eq!(fs::read_dir(root.path())?.count(), 1);
	assert_eq!(fs::read_to_string(root.path().join("version"))?, "9\n");

	return Ok(());
}

#[test]
fn failed_migration_keeps_the_old_version_and_the_copy() -> TestResult {
	let root = tempfile::tempdir()?;
	StateDirectory::open_with(root.path(), 1, &[])?;
	fs::write(root.path().join("host.sqlite"), "host;")?;

	let error = StateDirectory::open_with(root.path(), 2, &[Migration { from: 1, apply: fail }]).unwrap_err();

	assert!(matches!(error, StateError::Migration { from: 1, .. }));
	assert_eq!(fs::read_to_string(root.path().join("version"))?, "1\n");

	let state = StateDirectory::open_with(root.path(), 1, &[])?;

	assert_eq!(backup::list(state.path())?.len(), 1);

	return Ok(());
}

#[test]
fn missing_migration_is_an_error() -> TestResult {
	let root = tempfile::tempdir()?;
	StateDirectory::open_with(root.path(), 1, &[])?;

	let error = StateDirectory::open_with(root.path(), 2, &[]).unwrap_err();

	assert!(matches!(error, StateError::MissingMigration { from: 1 }));

	return Ok(());
}

#[test]
fn rejects_an_invalid_version_file() -> TestResult {
	let root = tempfile::tempdir()?;
	fs::write(root.path().join("version"), "abc")?;

	let error = StateDirectory::open(root.path()).unwrap_err();

	assert!(matches!(error, StateError::InvalidVersion { .. }));

	return Ok(());
}

#[test]
fn log_rotates_at_the_size_limit_and_drops_the_oldest() -> TestResult {
	let root = tempfile::tempdir()?;
	let mut log = RotatingLog::open(root.path().join("jade.log"), 10, 2)?;

	for line in ["aaaaaaaa\n", "bbbbbbbb\n", "cccccccc\n", "dddddddd\n"] {
		log.write_all(line.as_bytes())?;
	}

	log.flush()?;

	let read = |name: &str| fs::read_to_string(root.path().join(name));

	assert_eq!(read("jade.log")?, "dddddddd\n");
	assert_eq!(read("jade.log.1")?, "cccccccc\n");
	assert_eq!(read("jade.log.2")?, "bbbbbbbb\n");
	assert!(!root.path().join("jade.log.3").exists());

	return Ok(());
}

#[test]
fn log_continues_a_file_from_an_earlier_run() -> TestResult {
	let root = tempfile::tempdir()?;
	let path = root.path().join("jade.log");
	fs::write(&path, "123456789")?;

	let mut log = RotatingLog::open(&path, 10, 1)?;
	log.write_all(b"abc\n")?;

	assert_eq!(fs::read_to_string(root.path().join("jade.log.1"))?, "123456789");
	assert_eq!(fs::read_to_string(&path)?, "abc\n");

	return Ok(());
}

#[test]
fn lock_is_reported_as_held_only_while_a_host_has_it() -> TestResult {
	let root = tempfile::tempdir()?;
	let directory = root.path().join("state");

	assert!(!HostLock::is_held(&directory)?, "a missing directory has no host");

	let lock = HostLock::acquire(&directory)?;

	assert!(HostLock::is_held(&directory)?);

	drop(lock);

	assert!(!HostLock::is_held(&directory)?, "a lock file without a lock has no host");

	return Ok(());
}

#[test]
fn lock_is_held_by_one_host_at_a_time() -> TestResult {
	let root = tempfile::tempdir()?;
	let directory = root.path().join("state");

	let first = HostLock::acquire(&directory)?;

	assert!(matches!(HostLock::acquire(&directory), Err(StateError::HostRunning { .. })));

	drop(first);

	HostLock::acquire(&directory)?;

	return Ok(());
}

/// Takes the shared lock that `HostLock::is_held` takes for an instant, and
/// keeps it until the file is dropped.
fn hold_like_a_status_check(directory: &Path) -> io::Result<File> {
	let file = File::open(directory.join(LOCK_FILE_NAME))?;

	file.lock_shared()?;

	return Ok(file);
}

#[test]
fn lock_waits_for_a_status_check_that_holds_it() -> TestResult {
	const CHECK_DURATION: Duration = Duration::from_millis(200);

	let root = tempfile::tempdir()?;
	let directory = root.path().join("state");

	drop(HostLock::acquire(&directory)?);

	let check = hold_like_a_status_check(&directory)?;

	let end_of_check = thread::spawn(move || {
		thread::sleep(CHECK_DURATION);
		drop(check);
	});

	let lock = HostLock::acquire(&directory);

	end_of_check.join().map_err(|_| return "the status check panicked")?;

	assert!(lock.is_ok(), "the host gave up while a status check held the lock: {lock:?}");

	return Ok(());
}

#[test]
fn lock_is_taken_while_status_checks_run() -> TestResult {
	const STARTS: usize = 1000;

	let root = tempfile::tempdir()?;
	let directory = root.path().join("state");

	drop(HostLock::acquire(&directory)?);

	let checking = Arc::new(AtomicBool::new(true));

	let checks = {
		let directory = directory.clone();
		let checking = Arc::clone(&checking);

		thread::spawn(move || -> Result<(), StateError> {
			while checking.load(Ordering::Relaxed) {
				HostLock::is_held(&directory)?;
			}

			return Ok(());
		})
	};

	let failures: Vec<StateError> = (0..STARTS).filter_map(|_| return HostLock::acquire(&directory).err()).collect();

	checking.store(false, Ordering::Relaxed);
	checks.join().map_err(|_| return "the status checks panicked")??;

	assert!(
		failures.is_empty(),
		"{} of {STARTS} starts gave up while status checks ran, the first with: {:?}",
		failures.len(),
		failures.first()
	);

	return Ok(());
}

/// A host runs agents and plugin programs, so another thread of its process
/// may start a program at the moment a lock is dropped.
#[test]
fn lock_is_taken_while_programs_start() -> TestResult {
	const STARTS: usize = 5000;

	let root = tempfile::tempdir()?;
	let directory = root.path().join("state");

	let starting = Arc::new(AtomicBool::new(true));

	let programs = {
		let starting = Arc::clone(&starting);

		thread::spawn(move || -> io::Result<()> {
			while starting.load(Ordering::Relaxed) {
				Command::new("true").status()?;
			}

			return Ok(());
		})
	};

	let failures: Vec<StateError> = (0..STARTS).filter_map(|_| return HostLock::acquire(&directory).err()).collect();

	starting.store(false, Ordering::Relaxed);
	programs.join().map_err(|_| return "the program starts panicked")??;

	assert!(
		failures.is_empty(),
		"{} of {STARTS} starts gave up while programs started, the first with: {:?}",
		failures.len(),
		failures.first()
	);

	return Ok(());
}

/// Leaves the lock as a host does that was killed while it started a program: the
/// process of that program has a copy of the open file, until it runs the program
/// and the copy closes. Here the program itself has it, for `duration`.
fn leave_a_copy_behind(directory: &Path, duration: Duration) -> io::Result<Child> {
	let mut killed = Command::new("true").spawn()?;
	killed.wait()?;

	fs::create_dir_all(directory)?;

	let mut file = File::create(directory.join(LOCK_FILE_NAME))?;
	file.lock()?;
	write!(file, "{}", killed.id())?;

	return Command::new("sleep")
		.arg(duration.as_secs_f64().to_string())
		.stdin(file)
		.spawn();
}

#[test]
fn lock_waits_for_a_program_that_a_killed_host_was_about_to_run() -> TestResult {
	let root = tempfile::tempdir()?;
	let directory = root.path().join("state");
	let mut program = leave_a_copy_behind(&directory, Duration::from_millis(300))?;

	assert!(HostLock::is_held(&directory)?, "the copy has the lock of the host");

	let lock = HostLock::acquire(&directory);
	let ended = program.try_wait()?.is_some();

	program.wait()?;

	assert!(lock.is_ok(), "the next host gave up: {lock:?}");
	assert!(ended, "it waited for the copy to close");

	return Ok(());
}

#[test]
fn lock_gives_up_on_a_shared_lock_that_stays() -> TestResult {
	let root = tempfile::tempdir()?;
	let directory = root.path().join("state");

	drop(HostLock::acquire(&directory)?);

	let _shared = hold_like_a_status_check(&directory)?;
	let lock = HostLock::acquire(&directory);

	assert!(matches!(lock, Err(StateError::SharedLockHeld { .. })), "{lock:?}");

	return Ok(());
}

#[test]
fn lock_creates_a_private_directory() -> TestResult {
	let root = tempfile::tempdir()?;
	let directory = root.path().join("state");

	let _lock = HostLock::acquire(&directory)?;

	assert_eq!(fs::metadata(&directory)?.permissions().mode() & 0o777, DIRECTORY_MODE);

	return Ok(());
}

#[test]
fn directory_opens_while_the_lock_is_held() -> TestResult {
	let root = tempfile::tempdir()?;
	let directory = root.path().join("state");

	let _lock = HostLock::acquire(&directory)?;

	assert_eq!(version::read(StateDirectory::open(&directory)?.path())?, Some(CURRENT_VERSION));

	return Ok(());
}

#[test]
fn log_rejects_zero_limits() -> TestResult {
	let root = tempfile::tempdir()?;

	assert!(RotatingLog::open(root.path().join("a.log"), 0, 1).is_err());
	assert!(RotatingLog::open(root.path().join("b.log"), 1, 0).is_err());

	return Ok(());
}
