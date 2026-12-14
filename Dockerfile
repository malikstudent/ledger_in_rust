FROM rust:1-slim AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY migrations ./migrations
RUN cargo build --release --bin ledger_in_rust

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --no-create-home --shell /usr/sbin/nologin ledger
COPY --from=build /src/target/release/ledger_in_rust /usr/local/bin/node
USER 10001:10001
EXPOSE 8000 6000
STOPSIGNAL SIGTERM
ENTRYPOINT ["/usr/local/bin/node"]
