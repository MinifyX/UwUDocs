# syntax=docker/dockerfile:1.7
FROM rust:1-slim-trixie AS build
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    touch crates/*/src/lib.rs crates/*/src/main.rs; \
    cargo build --release --locked -p uwudocs-server \
 && cp target/release/uwudocs-server /usr/local/bin/uwudocs-server

FROM debian:trixie-slim AS prep
COPY --from=build /usr/local/bin/uwudocs-server /usr/local/bin/uwudocs-server
RUN chmod 755 /usr/local/bin/uwudocs-server && install -d -o 10001 -g 10001 /data

# Distroless: no shell, no package manager. Same base as UwUMail Server.
FROM gcr.io/distroless/cc-debian13@sha256:d3060f1f46d2e4b2e11b5dfc1244df4402ec9f3e3cc2ecca5eae6bd1ee76890a
COPY --from=prep /usr/local/bin/uwudocs-server /usr/local/bin/uwudocs-server
COPY --from=prep --chown=10001:10001 /data /data
USER 10001:10001
ENV UWUDOCS_DATA_DIR=/data HOME=/data
VOLUME /data
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=10s --start-period=10s CMD ["/usr/local/bin/uwudocs-server", "health"]
ENTRYPOINT ["/usr/local/bin/uwudocs-server"]
CMD ["serve"]
