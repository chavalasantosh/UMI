#!/bin/sh
set -eu
cd "$(dirname "$0")"
cargo build --locked --bin switch --bin provider --bin harbor --bin messenger
exec cargo run --locked --bin messenger
