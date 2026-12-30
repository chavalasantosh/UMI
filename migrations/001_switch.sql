-- One dedicated database per network. Run by the switch inside a transaction.
CREATE SCHEMA IF NOT EXISTS umi;
CREATE TABLE IF NOT EXISTS umi.instance (
 singleton BOOLEAN PRIMARY KEY DEFAULT true CHECK(singleton),
 audience TEXT NOT NULL, version INTEGER NOT NULL CHECK(version=1)
);
CREATE TABLE IF NOT EXISTS umi.keys (
 provider TEXT NOT NULL, pk BYTEA PRIMARY KEY CHECK(octet_length(pk)=32),
 state TEXT NOT NULL CHECK(state IN ('pending','active','retired'))
);
CREATE UNIQUE INDEX IF NOT EXISTS current_keys ON umi.keys(provider,state) WHERE state <> 'retired';
CREATE TABLE IF NOT EXISTS umi.audit (
 seq BIGSERIAL PRIMARY KEY, provider TEXT NOT NULL, action TEXT NOT NULL,
 at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()
);
CREATE TABLE IF NOT EXISTS umi.nonces (
 provider TEXT NOT NULL, nonce TEXT NOT NULL, expires BIGINT NOT NULL, PRIMARY KEY(provider,nonce)
);
CREATE INDEX IF NOT EXISTS expiry ON umi.nonces(expires);
CREATE TABLE IF NOT EXISTS umi.accounts (
 address TEXT PRIMARY KEY, provider TEXT NOT NULL, id TEXT UNIQUE NOT NULL, retired BOOLEAN NOT NULL DEFAULT false
);
CREATE INDEX IF NOT EXISTS providers ON umi.accounts(provider);
CREATE TABLE IF NOT EXISTS umi.grants (
 owner TEXT REFERENCES umi.accounts(address), peer TEXT REFERENCES umi.accounts(address),
 version TEXT NOT NULL, PRIMARY KEY(owner,peer), CHECK(owner<>peer)
);
CREATE INDEX IF NOT EXISTS reverse_grants ON umi.grants(peer,owner);
CREATE TABLE IF NOT EXISTS umi.mailbox (
 seq BIGSERIAL PRIMARY KEY, origin TEXT NOT NULL REFERENCES umi.accounts(address),
 target TEXT NOT NULL REFERENCES umi.accounts(address), id TEXT NOT NULL, body TEXT NOT NULL,
 state TEXT NOT NULL DEFAULT 'pending' CHECK(state IN ('pending','accepted','cancelled')),
 UNIQUE(origin,id)
);
CREATE INDEX IF NOT EXISTS pending ON umi.mailbox(target,seq) WHERE state='pending';
