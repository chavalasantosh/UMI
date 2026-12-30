CREATE TABLE IF NOT EXISTS route (
 singleton INTEGER PRIMARY KEY CHECK(singleton=1),
 incoming TEXT NOT NULL DEFAULT '',
 outgoing TEXT NOT NULL DEFAULT '',
 code TEXT NOT NULL DEFAULT '',
 expires INTEGER NOT NULL DEFAULT 0,
 epoch INTEGER NOT NULL DEFAULT 0
);
INSERT OR IGNORE INTO route(singleton) VALUES(1);
CREATE TABLE IF NOT EXISTS messages (
 seq INTEGER PRIMARY KEY AUTOINCREMENT,
 sender TEXT NOT NULL,
 id TEXT NOT NULL,
 body TEXT NOT NULL,
 state TEXT NOT NULL CHECK(state IN ('queued','accepted','received','rejected','cancelled')),
 created INTEGER NOT NULL DEFAULT(unixepoch()),
 attempt INTEGER NOT NULL DEFAULT 0,
 next_try INTEGER NOT NULL DEFAULT 0,
 UNIQUE(sender,id)
);
CREATE INDEX IF NOT EXISTS outbox ON messages(seq) WHERE state='queued';

CREATE TABLE IF NOT EXISTS telegram (
 singleton INTEGER PRIMARY KEY CHECK(singleton=1),
 bot INTEGER, chat INTEGER, code TEXT, expires INTEGER, cursor INTEGER DEFAULT 0
);
INSERT OR IGNORE INTO telegram(singleton) VALUES(1);

CREATE TABLE IF NOT EXISTS tg_queue (
 seq INTEGER PRIMARY KEY,
 chat INTEGER NOT NULL,
 retry_at INTEGER NOT NULL DEFAULT 0,
 attempts INTEGER NOT NULL DEFAULT 0
);
CREATE TRIGGER IF NOT EXISTS telegram_enqueue AFTER INSERT ON messages
WHEN NEW.state='received'
BEGIN
 INSERT INTO tg_queue(seq,chat)
 SELECT NEW.seq,chat FROM telegram WHERE chat IS NOT NULL;
END;
CREATE TRIGGER IF NOT EXISTS telegram_reset AFTER UPDATE OF outgoing ON route
WHEN NEW.outgoing=''
BEGIN
 UPDATE telegram SET code=NULL,chat=NULL;
END;
CREATE TRIGGER IF NOT EXISTS telegram_detach AFTER UPDATE OF chat ON telegram
WHEN NEW.chat IS NULL
BEGIN
 DELETE FROM tg_queue;
 UPDATE messages SET state='cancelled' WHERE state='queued' AND id LIKE 'tg-%';
END;
