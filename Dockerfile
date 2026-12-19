FROM rust:1.89-slim-bookworm AS build
RUN --mount=type=bind,target=/src \
    --mount=type=secret,id=ca_bundle,target=/etc/ssl/certs/ca-certificates.crt \
    cargo build --manifest-path /src/Cargo.toml --target-dir /build --release --locked --bin rust-kv-database

FROM debian:bookworm-slim
COPY --from=build /build/release/rust-kv-database /usr/local/bin/
RUN mkdir /data && chown 10001:10001 /data
WORKDIR /data
USER 10001:10001
ENTRYPOINT ["rust-kv-database"]