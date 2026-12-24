PRAGMA foreign_keys=OFF;
BEGIN TRANSACTION;
CREATE TABLE sessions (
	identifier TEXT PRIMARY KEY NOT NULL,
	agent TEXT NOT NULL,
	agent_session TEXT,
	project TEXT NOT NULL,
	plugin TEXT NOT NULL,
	folder BLOB NOT NULL,
	title TEXT,
	state TEXT NOT NULL,
	error TEXT,
	created_at INTEGER NOT NULL,
	updated_at INTEGER NOT NULL
, lines_added INTEGER NOT NULL DEFAULT 0, lines_removed INTEGER NOT NULL DEFAULT 0) STRICT;
INSERT INTO sessions VALUES('79a56f9dee6e6659866462f7d30fc93f','pi',NULL,'bc636df56bc0a327caa4065633de84cb','pi',x'2f707269766174652f746d702f6a744f4251547a592f6e6f746573',NULL,'settled',NULL,1798072418890,1798072418900,0,0);
INSERT INTO sessions VALUES('6e148f81e928203d63ad8f898ce9db5b','pi',NULL,'e234d02ea7182ddd0a5c7ea2f487155f','pi',x'2f707269766174652f746d702f6a744f4251547a592f6a616465',NULL,'active',NULL,1798072418894,1798072418900,0,0);
CREATE TABLE caches (
	session TEXT PRIMARY KEY NOT NULL REFERENCES sessions (identifier) ON DELETE CASCADE,
	sequence INTEGER NOT NULL,
	extras TEXT NOT NULL
) STRICT;
INSERT INTO caches VALUES('79a56f9dee6e6659866462f7d30fc93f',5,'{"plan":{"entries":[]},"configurationOptions":[],"slashCommands":[],"usage":{},"turn":{"state":"idle","stopReason":"hostStopped"},"turnTimes":[{"prompt":"06260a9e6aa1e45e33092f0600bc0844","startedAt":1798072418893,"endedAt":1798072418900}]}');
INSERT INTO caches VALUES('6e148f81e928203d63ad8f898ce9db5b',5,'{"plan":{"entries":[]},"configurationOptions":[],"slashCommands":[],"usage":{},"turn":{"state":"idle","stopReason":"hostStopped"},"turnTimes":[{"prompt":"d157bbb04c82fc26fa93bc924fd2647b","startedAt":1798072418895,"endedAt":1798072418900}]}');
CREATE TABLE transcript_entries (
	session TEXT NOT NULL REFERENCES sessions (identifier) ON DELETE CASCADE,
	position INTEGER NOT NULL,
	entry TEXT NOT NULL,
	PRIMARY KEY (session, position)
) STRICT, WITHOUT ROWID;
INSERT INTO transcript_entries VALUES('6e148f81e928203d63ad8f898ce9db5b',0,'{"type":"message","identifier":"d157bbb04c82fc26fa93bc924fd2647b","role":"user","content":[{"type":"text","text":"Work"}]}');
INSERT INTO transcript_entries VALUES('79a56f9dee6e6659866462f7d30fc93f',0,'{"type":"message","identifier":"06260a9e6aa1e45e33092f0600bc0844","role":"user","content":[{"type":"text","text":"Work"}]}');
CREATE TABLE updates (
	session TEXT NOT NULL REFERENCES sessions (identifier) ON DELETE CASCADE,
	sequence INTEGER NOT NULL,
	payload TEXT NOT NULL,
	PRIMARY KEY (session, sequence)
) STRICT, WITHOUT ROWID;
INSERT INTO updates VALUES('6e148f81e928203d63ad8f898ce9db5b',1,'{"content":[{"text":"Work","type":"text"}],"kind":"session/message","message":"d157bbb04c82fc26fa93bc924fd2647b","role":"user","session":"6e148f81e928203d63ad8f898ce9db5b"}');
INSERT INTO updates VALUES('6e148f81e928203d63ad8f898ce9db5b',2,'{"kind":"session/turn","session":"6e148f81e928203d63ad8f898ce9db5b","state":"running","times":{"prompt":"d157bbb04c82fc26fa93bc924fd2647b","startedAt":1798072418895}}');
INSERT INTO updates VALUES('6e148f81e928203d63ad8f898ce9db5b',3,'{"kind":"session/details","session":"6e148f81e928203d63ad8f898ce9db5b","state":"working","updatedAt":1798072418895}');
INSERT INTO updates VALUES('6e148f81e928203d63ad8f898ce9db5b',4,'{"kind":"session/turn","session":"6e148f81e928203d63ad8f898ce9db5b","state":"idle","stopReason":"hostStopped","times":{"endedAt":1798072418900,"prompt":"d157bbb04c82fc26fa93bc924fd2647b","startedAt":1798072418895}}');
INSERT INTO updates VALUES('6e148f81e928203d63ad8f898ce9db5b',5,'{"kind":"session/details","session":"6e148f81e928203d63ad8f898ce9db5b","state":"active","updatedAt":1798072418900}');
INSERT INTO updates VALUES('79a56f9dee6e6659866462f7d30fc93f',1,'{"content":[{"text":"Work","type":"text"}],"kind":"session/message","message":"06260a9e6aa1e45e33092f0600bc0844","role":"user","session":"79a56f9dee6e6659866462f7d30fc93f"}');
INSERT INTO updates VALUES('79a56f9dee6e6659866462f7d30fc93f',2,'{"kind":"session/turn","session":"79a56f9dee6e6659866462f7d30fc93f","state":"running","times":{"prompt":"06260a9e6aa1e45e33092f0600bc0844","startedAt":1798072418893}}');
INSERT INTO updates VALUES('79a56f9dee6e6659866462f7d30fc93f',3,'{"kind":"session/details","session":"79a56f9dee6e6659866462f7d30fc93f","state":"working","updatedAt":1798072418893}');
INSERT INTO updates VALUES('79a56f9dee6e6659866462f7d30fc93f',4,'{"kind":"session/turn","session":"79a56f9dee6e6659866462f7d30fc93f","state":"idle","stopReason":"hostStopped","times":{"endedAt":1798072418900,"prompt":"06260a9e6aa1e45e33092f0600bc0844","startedAt":1798072418893}}');
INSERT INTO updates VALUES('79a56f9dee6e6659866462f7d30fc93f',5,'{"kind":"session/details","session":"79a56f9dee6e6659866462f7d30fc93f","state":"settled","updatedAt":1798072418900}');
CREATE TABLE projects (
	identifier TEXT PRIMARY KEY NOT NULL,
	name TEXT NOT NULL,
	folder BLOB NOT NULL UNIQUE,
	created_at INTEGER NOT NULL
) STRICT;
INSERT INTO projects VALUES('bc636df56bc0a327caa4065633de84cb','notes',x'2f707269766174652f746d702f6a744f4251547a592f6e6f746573',1798072418889);
INSERT INTO projects VALUES('e234d02ea7182ddd0a5c7ea2f487155f','jade',x'2f707269766174652f746d702f6a744f4251547a592f6a616465',1798072418894);
CREATE TABLE requests (
	session TEXT NOT NULL REFERENCES sessions (identifier) ON DELETE CASCADE,
	kind TEXT NOT NULL,
	identifier TEXT NOT NULL,
	position INTEGER NOT NULL,
	status TEXT NOT NULL,
	ask TEXT NOT NULL,
	PRIMARY KEY (session, kind, identifier)
) STRICT, WITHOUT ROWID;
CREATE TABLE settings (
	plugin TEXT NOT NULL,
	key TEXT NOT NULL,
	value TEXT NOT NULL,
	PRIMARY KEY (plugin, key)
) STRICT, WITHOUT ROWID;
COMMIT;
PRAGMA user_version = 5;
