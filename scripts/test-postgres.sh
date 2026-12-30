#!/usr/bin/env bash
# Disposable loopback-only PostgreSQL instance. Run in an isolated CI environment.
set -euo pipefail
cd "$(dirname "$0")/.."
base=$(mktemp -d)
export UMI_PG_PORT="${TEST_PORT:-55439}" UMI_PG_DB=postgres UMI_PG_USER=umi_ci
[[ "$UMI_PG_PORT" =~ ^[0-9]+$ ]] || exit 2
unset UMI_STORAGE
umask 077
od -An -N32 -tx1 /dev/urandom | tr -d ' \n' > "$base/pass"
export UMI_PG_PASSWORD="$(cat "$base/pass")"
[[ ${#UMI_PG_PASSWORD} == 64 ]]
cleanup() {
 if [[ -f "$base/data/postmaster.pid" ]]; then
   pg_ctl -D "$base/data" -m fast -w stop || return
 fi
 rm -rf "$base"
}
trap cleanup EXIT
initdb -D "$base/data" -U "$UMI_PG_USER" --pwfile="$base/pass" -A scram-sha-256 --no-locale -E UTF8 > "$base/init.log"
pg_ctl -D "$base/data" -l "$base/server.log" -o "-h 127.0.0.1 -p $UMI_PG_PORT -k ''" -w start
export UMI_TEST_POSTGRES=1
cargo test --locked --test postgres -- --ignored --nocapture
pg_ctl -D "$base/data" -l "$base/server.log" -m fast -w restart
audit=$(UMI_STORAGE=postgres UMI_AUDIENCE=pg-test cargo run --quiet --locked --bin switch -- audit)
[[ "$audit" == *revoke* ]]
echo "PostgreSQL restart preserved the provider audit log."
