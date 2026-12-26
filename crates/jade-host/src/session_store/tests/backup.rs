//! The copy that the host makes before it migrates a database (T-0234).

use super::support::create_older_database;
use crate::session_store::SessionStore;
use crate::session_store::StoreError;
use crate::session_store::backup;
use rusqlite::Connection;
use std::env;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::process::Child;
use std::process::Command;
use std::process::Stdio;
use std::thread;
use std::time::Duration;
use std::time::Instant;
use tempfile::TempDir;

/// The database that [`opens_the_database_that_it_is_given`] opens.
const DATABASE_VARIABLE: &str = "JADE_TEST_DATABASE";

/// A folder with a database that an older host left, at `version`.
fn older_database(version: i64) -> (TempDir, PathBuf) {
	let directory = tempfile::tempdir().expect("a temporary folder");
	let path = directory.path().join("sessions.sqlite");

	create_older_database(&path, version);

	return (directory, path);
}

fn connect(path: &Path) -> Connection {
	return Connection::open(path).expect("the database opens");
}

fn version_of(connection: &Connection) -> i64 {
	return connection
		.pragma_query_value(None, "user_version", |row| return row.get(0))
		.expect("the version reads");
}

fn count_settings(connection: &Connection) -> i64 {
	return connection
		.query_row("SELECT count(*) FROM settings", [], |row| return row.get(0))
		.expect("the settings read");
}

/// Writes `count` settings of `length` characters.
fn write_settings(connection: &Connection, count: i64, length: i64) {
	connection
		.execute(
			"WITH RECURSIVE numbers (number) AS (SELECT 1 UNION ALL SELECT number + 1 FROM numbers WHERE number < ?1)
			INSERT INTO settings SELECT 'pi', number, hex(randomblob(?2 / 2)) FROM numbers",
			[count, length],
		)
		.expect("the settings are written");
}

/// The names in the folder of the copies, in order. There are none without it.
fn names(database: &Path) -> Vec<String> {
	let Ok(entries) = fs::read_dir(database.with_file_name("backups")) else {
		return Vec::new();
	};

	let mut names: Vec<_> = entries
		.map(|entry| return entry.expect("the entry reads").file_name().to_string_lossy().into_owned())
		.collect();

	names.sort();

	return names;
}

fn open_error(path: &Path) -> StoreError {
	return SessionStore::open(path).err().expect("the store does not open");
}

#[test]
fn a_new_database_and_one_of_this_host_are_not_copied() {
	let directory = tempfile::tempdir().expect("a temporary folder");
	let path = directory.path().join("sessions.sqlite");

	drop(SessionStore::open(&path).expect("the store opens"));
	drop(SessionStore::open(&path).expect("the store opens again"));

	assert!(!path.with_file_name("backups").exists());
}

#[test]
fn the_copy_has_the_writes_that_only_the_journal_holds() {
	let (_directory, path) = older_database(10);

	// The journal goes into the database when the last connection closes, which a host that is killed never does.
	let killed = connect(&path);
	write_settings(&killed, 3, 10);

	let alone = path.with_file_name("alone.sqlite");
	fs::copy(&path, &alone).expect("the file is copied without its journal");

	assert_eq!(count_settings(&connect(&alone)), 0, "the writes are only in the journal");

	drop(SessionStore::open(&path).expect("the store migrates"));

	let copy = connect(&path.with_file_name("backups").join("000001-version-10.sqlite"));

	assert_eq!((version_of(&copy), count_settings(&copy)), (10, 3));
	assert!(version_of(&killed) > 10);
	assert_eq!(count_settings(&killed), 3);
}

#[test]
fn what_is_left_of_a_copy_that_was_cut_is_no_copy() {
	let (_directory, path) = older_database(10);
	let folder = path.with_file_name("backups");

	fs::create_dir(&folder).expect("the folder is made");
	fs::write(folder.join("unfinished.sqlite"), "SQLite format 3").expect("a part of a copy");
	fs::write(folder.join("unfinished.sqlite-journal"), "a journal").expect("its journal");

	drop(SessionStore::open(&path).expect("the store migrates"));

	assert_eq!(names(&path), ["000001-version-10.sqlite"]);
	assert_eq!(version_of(&connect(&folder.join("000001-version-10.sqlite"))), 10);
}

#[test]
fn a_migration_that_fails_changes_nothing_and_names_the_copy() {
	let (_directory, path) = older_database(8);

	// Version 11 adds this column, after versions 9 and 10 have made their changes.
	connect(&path)
		.execute_batch("ALTER TABLE sessions ADD COLUMN asked_turn TEXT;")
		.expect("the column is added");

	for sequence in 1..=5 {
		let error = open_error(&path);
		let copy = path.with_file_name("backups").join(format!("{sequence:06}-version-8.sqlite"));

		assert!(matches!(error, StoreError::Migration { version: 8, .. }), "{error}");
		assert!(error.to_string().contains(&copy.display().to_string()), "{error}");

		// The copies of other versions keep their places, however often the host starts.
		assert_eq!(names(&path), [format!("{sequence:06}-version-8.sqlite")]);
	}

	let connection = connect(&path);

	assert_eq!(version_of(&connection), 8);
	assert!(connection.prepare("SELECT parent FROM sessions").is_err(), "version 9 is taken back too");

	connection
		.execute_batch("ALTER TABLE sessions DROP COLUMN asked_turn;")
		.expect("the column goes");

	drop(connection);

	SessionStore::open(&path).expect("the next start migrates");
}

#[test]
fn a_database_that_cannot_be_copied_is_not_migrated() {
	let (_directory, path) = older_database(10);
	let folder = path.with_file_name("backups");

	fs::write(&folder, "no folder").expect("a file is in the way");

	let error = open_error(&path);

	assert!(matches!(error, StoreError::Copy { version: 10, .. }), "{error}");
	assert!(error.to_string().contains("could not be copied"), "{error}");
	assert_eq!(version_of(&connect(&path)), 10);

	fs::remove_file(&folder).expect("the file goes");
	SessionStore::open(&path).expect("the next start migrates");
}

#[test]
fn the_last_three_copies_stay_and_one_of_each_version() {
	let (_directory, path) = older_database(4);
	let connection = connect(&path);

	for version in [4, 5, 6, 6, 7, 5] {
		backup::create(&connection, &path, version).expect("the database is copied");
	}

	// The person went back to version 5 and then came again, so its copy is the newest one.
	assert_eq!(names(&path), ["000004-version-6.sqlite", "000005-version-7.sqlite", "000006-version-5.sqlite"]);
}

#[test]
fn a_database_of_a_newer_host_names_the_copy_that_this_one_can_open() {
	let (_directory, path) = older_database(10);

	drop(SessionStore::open(&path).expect("the store migrates"));

	let connection = connect(&path);
	backup::create(&connection, &path, 98).expect("a newer host copies the database");
	connection.pragma_update(None, "user_version", 99).expect("and migrates it");

	let error = open_error(&path).to_string();
	let copy = path.with_file_name("backups").join("000001-version-10.sqlite");

	assert!(error.contains(&copy.display().to_string()), "{error}");

	fs::remove_file(copy).expect("the copy goes");

	assert!(!open_error(&path).to_string().contains("copy"), "no copy that this host can open is left");
}

/// Kills a host while it copies the database, and right after that while it migrates
/// it. Whatever has the name of a copy is whole, and the next start goes on.
#[test]
fn a_host_that_is_killed_leaves_whole_copies_and_a_database_that_opens() {
	const ROWS: i64 = 40;

	let (_directory, path) = older_database(10);
	let folder = path.with_file_name("backups");

	write_settings(&connect(&path), ROWS, 400_000);

	for round in 0..12 {
		let mut host = start_host(&path);
		let seen = if round % 2 == 0 { "unfinished.sqlite" } else { "-version-10.sqlite" };

		wait_for(&mut host, || return names(&path).iter().any(|name| return name.ends_with(seen)));
		thread::sleep(Duration::from_millis(round));
		host.kill().expect("the host is killed");
		host.wait().expect("the host ends");

		for name in names(&path).iter().filter(|name| return name.contains("-version-")) {
			let copy = connect(&folder.join(name));
			let state: String = copy
				.query_row("PRAGMA integrity_check", [], |row| return row.get(0))
				.expect("the copy reads");

			assert_eq!((state.as_str(), version_of(&copy), count_settings(&copy)), ("ok", 10, ROWS), "{name}");
		}

		assert_eq!(count_settings(&connect(&path)), ROWS);

		// Goes back to the older version, as a person does, once a host came through.
		if version_of(&connect(&path)) > 10 {
			let copy = folder.join(names(&path).pop().expect("a copy"));

			fs::rename(copy, &path).expect("the copy takes the place of the database");
		}

		// The next round waits for a copy of its own.
		let _ = fs::remove_dir_all(&folder);
	}

	SessionStore::open(&path).expect("the next start migrates");
	assert_eq!(count_settings(&connect(&path)), ROWS);
}

/// A host in a process of its own, which only opens its database.
fn start_host(database: &Path) -> Child {
	return Command::new(env::current_exe().expect("the path of the tests"))
		.args(["--exact", "--ignored", "session_store::tests::backup::opens_the_database_that_it_is_given"])
		.env(DATABASE_VARIABLE, database)
		.stdout(Stdio::null())
		.stderr(Stdio::null())
		.spawn()
		.expect("the host starts");
}

/// Waits until `is_reached`, or until the host ended.
fn wait_for(host: &mut Child, is_reached: impl Fn() -> bool) {
	let started = Instant::now();

	while !is_reached() && host.try_wait().expect("the host can be asked").is_none() {
		assert!(started.elapsed() < Duration::from_secs(60), "the host does nothing");
		thread::sleep(Duration::from_micros(200));
	}
}

#[test]
#[ignore = "a_host_that_is_killed_leaves_whole_copies_and_a_database_that_opens runs it as a process"]
fn opens_the_database_that_it_is_given() {
	if let Some(path) = env::var_os(DATABASE_VARIABLE) {
		SessionStore::open(Path::new(&path)).expect("the store migrates");
	}
}
