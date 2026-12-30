PRAGMA journal_mode=WAL;
PRAGMA synchronous=FULL;
PRAGMA secure_delete=ON;
CREATE TABLE IF NOT EXISTS people(
 address TEXT PRIMARY KEY, domain TEXT NOT NULL, label TEXT NOT NULL, bio TEXT NOT NULL DEFAULT '',
 listed INTEGER NOT NULL DEFAULT 0, salt BLOB NOT NULL, verifier BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS contacts(
 owner TEXT NOT NULL, peer TEXT NOT NULL, state TEXT NOT NULL, pinned INTEGER NOT NULL DEFAULT 0,
 draft TEXT NOT NULL DEFAULT '', PRIMARY KEY(owner,peer));
CREATE TABLE IF NOT EXISTS messages(
 row INTEGER PRIMARY KEY, owner TEXT NOT NULL, peer TEXT NOT NULL, origin TEXT NOT NULL,
 event TEXT NOT NULL, body TEXT NOT NULL, seq INTEGER, ticket INTEGER, status TEXT NOT NULL,
 stamp INTEGER NOT NULL DEFAULT(unixepoch()), unread INTEGER NOT NULL DEFAULT 0, star INTEGER NOT NULL DEFAULT 0,
 checked INTEGER NOT NULL DEFAULT 0, UNIQUE(owner,origin,event), UNIQUE(owner,seq));
CREATE INDEX IF NOT EXISTS by_peer ON messages(owner,peer,row);
CREATE INDEX IF NOT EXISTS by_status ON messages(owner,status,checked);
CREATE TABLE IF NOT EXISTS interrupted(
 owner TEXT NOT NULL,peer TEXT NOT NULL,fallback TEXT NOT NULL,PRIMARY KEY(owner,peer));
