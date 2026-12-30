CREATE TABLE IF NOT EXISTS identities(
 id TEXT PRIMARY KEY, handle TEXT UNIQUE NOT NULL, endpoint TEXT UNIQUE NOT NULL,
 revision INTEGER NOT NULL DEFAULT 1, created INTEGER NOT NULL DEFAULT(unixepoch()));
CREATE TABLE IF NOT EXISTS transfer_offers(
 destination TEXT PRIMARY KEY, identity_id TEXT NOT NULL, revision INTEGER NOT NULL,
 proof BLOB NOT NULL, expires INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS moves(
 identity_id TEXT NOT NULL, revision INTEGER NOT NULL, endpoint TEXT NOT NULL,
 stamp INTEGER NOT NULL DEFAULT(unixepoch()), PRIMARY KEY(identity_id,revision));
CREATE TABLE IF NOT EXISTS permissions(
 owner TEXT NOT NULL, peer TEXT NOT NULL, state TEXT NOT NULL CHECK(state IN ('allow','block')),
 PRIMARY KEY(owner,peer));
CREATE INDEX IF NOT EXISTS permissions_by_peer ON permissions(peer,owner);
CREATE TABLE IF NOT EXISTS letters(
 seq INTEGER PRIMARY KEY AUTOINCREMENT, sender TEXT NOT NULL, recipient TEXT NOT NULL,
 event TEXT NOT NULL, body TEXT NOT NULL, stamp INTEGER NOT NULL DEFAULT(unixepoch()),
 state TEXT NOT NULL DEFAULT 'sent', UNIQUE(sender,event));
CREATE INDEX IF NOT EXISTS conversation ON letters(sender,recipient,seq);
CREATE TRIGGER IF NOT EXISTS retire_identity AFTER UPDATE OF retired ON accounts
WHEN NEW.retired IS NOT NULL BEGIN
 DELETE FROM transfer_offers WHERE destination=NEW.address OR identity_id IN (SELECT id FROM identities WHERE endpoint=NEW.address);
 DELETE FROM permissions WHERE owner IN (SELECT id FROM identities WHERE endpoint=NEW.address) OR peer IN (SELECT id FROM identities WHERE endpoint=NEW.address);
 UPDATE letters SET state='cancelled' WHERE state='sent' AND (sender IN (SELECT id FROM identities WHERE endpoint=NEW.address) OR recipient IN (SELECT id FROM identities WHERE endpoint=NEW.address));
END;
-- Only one unreleased first message per pair. These triggers also cover
-- explicit v1 requests, account retirement and provider revocation.
CREATE UNIQUE INDEX IF NOT EXISTS one_waiting ON letters(sender,recipient) WHERE state='waiting';
CREATE TRIGGER IF NOT EXISTS accept_first AFTER INSERT ON permissions
WHEN NEW.state='allow' AND EXISTS(SELECT 1 FROM permissions WHERE owner=NEW.peer AND peer=NEW.owner AND state='allow')
BEGIN
 UPDATE letters SET state='sent' WHERE state='waiting' AND sender=NEW.peer AND recipient=NEW.owner;
END;
CREATE TRIGGER IF NOT EXISTS withdraw_first AFTER DELETE ON permissions
BEGIN
 UPDATE letters SET state='cancelled' WHERE state='waiting' AND sender=OLD.owner AND recipient=OLD.peer;
END;
