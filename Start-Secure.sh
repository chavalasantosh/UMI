#!/bin/sh
set -eu
cd "$(dirname "$0")"
cargo build --locked --bin provider --bin harbor --bin switch
exec cargo run --locked --example secure_pair
