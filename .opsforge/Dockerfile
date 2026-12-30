# syntax=docker/dockerfile:1
ARG RUST_IMAGE=rust:1.80-alpine
FROM ${RUST_IMAGE} AS builder
WORKDIR /build
COPY Cargo.toml Cargo.lock* ./
RUN mkdir -p src && echo 'fn main() {}' > src/main.rs && cargo build --release || true
COPY . .
RUN find src -name '*.rs' -exec touch {} + && cargo build --release && (cp target/release/umi /build/app 2>/dev/null || cp target/release/$(cargo metadata --no-deps --format-version 1 2>/dev/null | grep -o '"name":"[^"]*"' | head -1 | cut -d '"' -f4 || echo app) /build/app 2>/dev/null || (find target/release -maxdepth 1 -type f -executable | head -1 | xargs -I {} cp {} /build/app))

FROM alpine:3.20 AS runtime
RUN apk add --no-cache ca-certificates && addgroup -S -g 10001 app && adduser -S -u 10001 -G app app
WORKDIR /app
COPY --from=builder --chown=10001:10001 /build/app /app/app
USER 10001:10001
STOPSIGNAL SIGTERM
EXPOSE 8080
CMD ["/app/app"]
